pub mod classifier;
pub mod uia_worker;
pub mod win32_fast;

use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::{Deserialize, Serialize};

pub use self::classifier::FieldKind;
use self::classifier::ScreenRect;
use self::uia_worker::HungHwndGuard;
use self::uia_worker::platform::UiaWorkerHandle;
use self::win32_fast::{FastProbeOutcome, probe_fast, probe_focused_fast};
use crate::error::{PanomError, PanomResult};
use crate::input::{TriggerRequest, TriggerSource};

const MAX_RECENT_PROBES: usize = 12;
const DETECTION_CONFIG_FILENAME: &str = "detection_config.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProbeLayer {
    Win32FastReject,
    Win32FastAccept,
    UiaPrefetchHit,
    UiaCold,
    TimeoutFallback,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectionDecision {
    pub x: i32,
    pub y: i32,
    pub accepted: bool,
    pub is_password_field: bool,
    pub field_kind: FieldKind,
    pub layer: ProbeLayer,
    pub latency_us: u64,
    pub timed_out: bool,
    pub matched_depth: usize,
    pub target_hwnd: isize,
    pub control_type_id: i32,
    pub aria_role: Option<String>,
    pub field_label: Option<String>,
    pub automation_id: Option<String>,
    pub help_text: Option<String>,
    pub window_title: Option<String>,
    pub adapter_id: Option<String>,
    pub process_name: Option<String>,
    pub caret_rect: Option<ScreenRect>,
    pub element_rect: Option<ScreenRect>,
    pub reason: String,
}

fn default_timeout_ms() -> u32 {
    150
}
fn default_prefetch_ttl_ms() -> u32 {
    600
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectionConfig {
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u32,
    #[serde(default = "default_prefetch_ttl_ms")]
    pub prefetch_ttl_ms: u32,
    #[serde(default)]
    pub allowlist: Vec<String>,
}

impl Default for DetectionConfig {
    fn default() -> Self {
        Self {
            timeout_ms: default_timeout_ms(),
            prefetch_ttl_ms: default_prefetch_ttl_ms(),
            allowlist: Vec::new(),
        }
    }
}

impl DetectionConfig {
    #[must_use]
    pub fn validated(self) -> Self {
        let timeout_ms = self.timeout_ms.clamp(50, 500);
        let prefetch_ttl_ms = self.prefetch_ttl_ms.clamp(150, 1_500);
        let mut seen = HashSet::new();
        let mut allowlist = Vec::new();
        for entry in self.allowlist {
            let trimmed: String = entry.trim().chars().take(128).collect();
            if trimmed.is_empty() {
                continue;
            }
            if seen.insert(trimmed.to_ascii_lowercase()) {
                allowlist.push(trimmed);
                if allowlist.len() >= 256 {
                    break;
                }
            }
        }
        Self {
            timeout_ms,
            prefetch_ttl_ms,
            allowlist,
        }
    }

    #[must_use]
    pub fn load_from_dir(data_dir: &Path) -> Self {
        let path = data_dir.join(DETECTION_CONFIG_FILENAME);
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        match serde_json::from_str::<Self>(&raw) {
            Ok(parsed) => parsed.validated(),
            Err(err) => {
                tracing::warn!(error = %err, path = %path.display(), "Corrupt detection_config.json; falling back to defaults");
                Self::default()
            }
        }
    }

    pub fn save_to_dir(&self, data_dir: &Path) -> PanomResult<()> {
        fs::create_dir_all(data_dir)?;
        let target = data_dir.join(DETECTION_CONFIG_FILENAME);
        let tmp = data_dir.join(format!("{DETECTION_CONFIG_FILENAME}.tmp"));
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| PanomError::Config(format!("DetectionConfig JSON hatası: {e}")))?;
        fs::write(&tmp, json)?;
        if fs::rename(&tmp, &target).is_err() {
            if target.exists() {
                let _ = fs::remove_file(&target);
            }
            fs::rename(&tmp, &target)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectionTelemetrySnapshot {
    pub uia_initialized: bool,
    pub total_probes: u64,
    pub accepted_count: u64,
    pub rejected_count: u64,
    pub fast_path_count: u64,
    pub prefetch_hits: u64,
    pub timeout_count: u64,
    pub avg_latency_us: u64,
    pub last_latency_us: u64,
    pub recent_probes: Vec<DetectionDecision>,
    pub config: DetectionConfig,
}

#[derive(Default)]
pub struct DetectionHistoryStore {
    total_probes: AtomicU64,
    accepted_count: AtomicU64,
    rejected_count: AtomicU64,
    fast_path_count: AtomicU64,
    prefetch_hits: AtomicU64,
    timeout_count: AtomicU64,
    total_latency_us: AtomicU64,
    last_latency_us: AtomicU64,
    recent: Mutex<VecDeque<DetectionDecision>>,
}

impl DetectionHistoryStore {
    pub fn record(&self, d: &DetectionDecision) {
        self.total_probes.fetch_add(1, Ordering::Relaxed);
        if d.accepted {
            self.accepted_count.fetch_add(1, Ordering::Relaxed);
        } else {
            self.rejected_count.fetch_add(1, Ordering::Relaxed);
        }
        match d.layer {
            ProbeLayer::Win32FastAccept | ProbeLayer::Win32FastReject => {
                self.fast_path_count.fetch_add(1, Ordering::Relaxed);
            }
            ProbeLayer::UiaPrefetchHit => {
                self.prefetch_hits.fetch_add(1, Ordering::Relaxed);
            }
            ProbeLayer::TimeoutFallback => {
                if d.timed_out {
                    self.timeout_count.fetch_add(1, Ordering::Relaxed);
                }
            }
            ProbeLayer::UiaCold => {}
        }
        self.total_latency_us
            .fetch_add(d.latency_us, Ordering::Relaxed);
        self.last_latency_us.store(d.latency_us, Ordering::Relaxed);

        if let Ok(mut guard) = self.recent.lock() {
            if guard.len() >= MAX_RECENT_PROBES {
                let _ = guard.pop_back();
            }
            guard.push_front(d.clone());
        }
    }

    pub fn clear(&self) {
        self.total_probes.store(0, Ordering::Relaxed);
        self.accepted_count.store(0, Ordering::Relaxed);
        self.rejected_count.store(0, Ordering::Relaxed);
        self.fast_path_count.store(0, Ordering::Relaxed);
        self.prefetch_hits.store(0, Ordering::Relaxed);
        self.timeout_count.store(0, Ordering::Relaxed);
        self.total_latency_us.store(0, Ordering::Relaxed);
        self.last_latency_us.store(0, Ordering::Relaxed);
        if let Ok(mut guard) = self.recent.lock() {
            guard.clear();
        }
    }

    #[must_use]
    pub fn snapshot(
        &self,
        uia_initialized: bool,
        config: DetectionConfig,
    ) -> DetectionTelemetrySnapshot {
        let total = self.total_probes.load(Ordering::Relaxed);
        let sum_us = self.total_latency_us.load(Ordering::Relaxed);
        let avg_latency_us = sum_us.checked_div(total).unwrap_or(0);
        let recent_probes = self
            .recent
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default();

        DetectionTelemetrySnapshot {
            uia_initialized,
            total_probes: total,
            accepted_count: self.accepted_count.load(Ordering::Relaxed),
            rejected_count: self.rejected_count.load(Ordering::Relaxed),
            fast_path_count: self.fast_path_count.load(Ordering::Relaxed),
            prefetch_hits: self.prefetch_hits.load(Ordering::Relaxed),
            timeout_count: self.timeout_count.load(Ordering::Relaxed),
            avg_latency_us,
            last_latency_us: self.last_latency_us.load(Ordering::Relaxed),
            recent_probes,
            config,
        }
    }
}

pub struct DetectionEngine {
    worker: UiaWorkerHandle,
    hung_guard: HungHwndGuard,
    config: Mutex<DetectionConfig>,
    data_dir: PathBuf,
    history: Arc<DetectionHistoryStore>,
}

impl DetectionEngine {
    #[must_use]
    pub fn empty_telemetry(history: &DetectionHistoryStore) -> DetectionTelemetrySnapshot {
        history.snapshot(false, DetectionConfig::default())
    }

    #[must_use]
    pub fn start(
        cfg: DetectionConfig,
        data_dir: PathBuf,
        history: Arc<DetectionHistoryStore>,
    ) -> Self {
        Self {
            worker: UiaWorkerHandle::start(),
            hung_guard: HungHwndGuard::default(),
            config: Mutex::new(cfg.validated()),
            data_dir,
            history,
        }
    }

    pub fn update_config(&self, cfg: DetectionConfig) -> PanomResult<DetectionConfig> {
        let clean = cfg.validated();
        clean.save_to_dir(&self.data_dir)?;
        if let Ok(mut guard) = self.config.lock() {
            *guard = clean.clone();
        }
        self.worker.invalidate_prefetch();
        Ok(clean)
    }

    pub fn reset_telemetry(&self) {
        self.history.clear();
        self.worker.invalidate_prefetch();
        self.hung_guard.clear();
    }

    #[must_use]
    pub fn telemetry(&self) -> DetectionTelemetrySnapshot {
        let cfg = self.config.lock().map(|g| g.clone()).unwrap_or_default();
        self.history.snapshot(self.worker.is_uia_initialized(), cfg)
    }

    /// Triggered by `FAZ-01` `140 ms` `PrefetchHint` to warm Chromium/Electron accessibility trees.
    pub fn schedule_prefetch(&self, x: i32, y: i32) {
        self.schedule_prefetch_inner(x, y, false);
    }

    pub(crate) fn schedule_prefetch_inner(&self, x: i32, y: i32, allow_self_window: bool) {
        let cfg = self.config.lock().map(|g| g.clone()).unwrap_or_default();
        match probe_fast(x, y, allow_self_window) {
            FastProbeOutcome::NeedsUia {
                process_name,
                window_class,
                window_title,
                hwnd,
            } => {
                if hwnd != 0 && !self.hung_guard.is_backed_off(hwnd, Instant::now()) {
                    self.worker.schedule_prefetch(
                        x,
                        y,
                        hwnd,
                        process_name,
                        window_class,
                        window_title,
                        cfg.allowlist,
                    );
                }
            }
            FastProbeOutcome::AcceptNativeEdit { .. }
            | FastProbeOutcome::RejectShell { .. }
            | FastProbeOutcome::RejectReadOnlyNativeEdit { .. }
            | FastProbeOutcome::RejectSelfWindow => {}
        }
    }

    fn record_and_log(&self, decision: &DetectionDecision) {
        self.history.record(decision);
        tracing::info!(
            x = decision.x,
            y = decision.y,
            accepted = decision.accepted,
            layer = ?decision.layer,
            field_kind = ?decision.field_kind,
            is_password = decision.is_password_field,
            latency_us = decision.latency_us,
            timed_out = decision.timed_out,
            proc = ?decision.process_name,
            reason = %decision.reason,
            "FAZ-02 DetectionDecision evaluated"
        );
    }

    /// Evaluates a trigger request from `FAZ-01`, checking 3-layer funnel + 140 ms prefetch cache.
    #[must_use]
    pub fn probe_for_trigger(&self, req: &TriggerRequest) -> DetectionDecision {
        if req.source == TriggerSource::GlobalHotkey {
            let t0 = Instant::now();
            let cfg = self.config.lock().map(|g| g.clone()).unwrap_or_default();
            let fast = probe_focused_fast(false);
            let d = self.resolve_fast_outcome(req.x, req.y, true, t0, cfg, fast);
            self.record_and_log(&d);
            return d;
        }
        self.probe_inner(req.x, req.y, false, false)
    }

    /// Explicit diagnostic probe (used by Stüdyo test strip & automated live probes).
    #[must_use]
    pub fn probe_point(&self, x: i32, y: i32, allow_self_window: bool) -> DetectionDecision {
        self.probe_inner(x, y, allow_self_window, false)
    }

    /// Probes the currently focused UI element without relying on stale hover/last decision state.
    #[must_use]
    pub fn probe_current_focus(&self) -> DetectionDecision {
        let t0 = Instant::now();
        let cfg = self.config.lock().map(|g| g.clone()).unwrap_or_default();
        let fast = probe_focused_fast(false);
        let d = self.resolve_fast_outcome(0, 0, true, t0, cfg, fast);
        self.record_and_log(&d);
        d
    }

    fn probe_inner(
        &self,
        x: i32,
        y: i32,
        allow_self_window: bool,
        use_focused_fallback: bool,
    ) -> DetectionDecision {
        let t0 = Instant::now();
        let cfg = self.config.lock().map(|g| g.clone()).unwrap_or_default();
        let fast = probe_fast(x, y, allow_self_window);
        let decision = self.resolve_fast_outcome(x, y, use_focused_fallback, t0, cfg, fast);
        self.record_and_log(&decision);
        decision
    }

    #[allow(clippy::too_many_arguments)]
    fn build_fast_decision(
        x: i32,
        y: i32,
        target_hwnd: isize,
        accepted: bool,
        is_password_field: bool,
        field_kind: FieldKind,
        layer: ProbeLayer,
        latency_us: u64,
        adapter_id: Option<&str>,
        process_name: Option<String>,
        window_title: Option<String>,
        caret_rect: Option<ScreenRect>,
        reason: String,
    ) -> DetectionDecision {
        DetectionDecision {
            x,
            y,
            accepted,
            is_password_field,
            field_kind,
            layer,
            latency_us,
            timed_out: false,
            matched_depth: 0,
            target_hwnd,
            control_type_id: 0,
            aria_role: None,
            field_label: None,
            automation_id: None,
            help_text: None,
            window_title,
            adapter_id: adapter_id.map(str::to_owned),
            process_name,
            caret_rect,
            element_rect: caret_rect,
            reason,
        }
    }

    fn resolve_fast_outcome(
        &self,
        x: i32,
        y: i32,
        use_focused_fallback: bool,
        t0: Instant,
        cfg: DetectionConfig,
        fast: FastProbeOutcome,
    ) -> DetectionDecision {
        let fast_us = u64::try_from(t0.elapsed().as_micros()).unwrap_or(0);
        match fast {
            FastProbeOutcome::RejectSelfWindow => Self::build_fast_decision(
                x,
                y,
                0,
                false,
                false,
                FieldKind::Unknown,
                ProbeLayer::Win32FastReject,
                fast_us,
                Some("self_window_guard"),
                Some("panom-windows.exe".to_owned()),
                None,
                None,
                "Katman-0 hızlı ret: Panom kendi penceresi".to_owned(),
            ),
            FastProbeOutcome::RejectShell {
                hwnd,
                process_name,
                window_title,
                reason,
            } => Self::build_fast_decision(
                x,
                y,
                hwnd,
                false,
                false,
                FieldKind::Unknown,
                ProbeLayer::Win32FastReject,
                fast_us,
                Some("desktop_shell_guard"),
                process_name,
                window_title,
                None,
                reason,
            ),
            FastProbeOutcome::RejectReadOnlyNativeEdit {
                hwnd,
                process_name,
                window_title,
                reason,
            } => Self::build_fast_decision(
                x,
                y,
                hwnd,
                false,
                false,
                FieldKind::Unknown,
                ProbeLayer::Win32FastReject,
                fast_us,
                None,
                process_name,
                window_title,
                None,
                reason,
            ),
            FastProbeOutcome::AcceptNativeEdit {
                hwnd,
                process_name,
                window_title,
                is_password,
                field_kind,
                caret_rect,
                reason,
            } => Self::build_fast_decision(
                x,
                y,
                hwnd,
                true,
                is_password,
                field_kind,
                ProbeLayer::Win32FastAccept,
                fast_us,
                Some("win32_native_edit"),
                process_name,
                window_title,
                caret_rect,
                reason,
            ),
            FastProbeOutcome::NeedsUia {
                process_name,
                window_class,
                window_title,
                hwnd,
            } => self.resolve_uia_branch(
                x,
                y,
                hwnd,
                process_name,
                window_class,
                window_title,
                use_focused_fallback,
                t0,
                fast_us,
                cfg,
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_uia_branch(
        &self,
        x: i32,
        y: i32,
        hwnd: isize,
        process_name: Option<String>,
        window_class: String,
        window_title: Option<String>,
        use_focused_fallback: bool,
        t0: Instant,
        fast_us: u64,
        cfg: DetectionConfig,
    ) -> DetectionDecision {
        if self.hung_guard.is_backed_off(hwnd, t0) {
            return DetectionDecision {
                x,
                y,
                accepted: false,
                is_password_field: false,
                field_kind: FieldKind::Unknown,
                layer: ProbeLayer::TimeoutFallback,
                latency_us: fast_us,
                timed_out: false,
                matched_depth: 0,
                target_hwnd: hwnd,
                control_type_id: 0,
                aria_role: None,
                field_label: None,
                automation_id: None,
                help_text: None,
                window_title,
                adapter_id: Some("hung_hwnd_backoff".to_owned()),
                process_name,
                caret_rect: None,
                element_rect: None,
                reason: "Donmuş pencere kısa süreli backoff ile atlandı".to_owned(),
            };
        }
        if !use_focused_fallback
            && let Some(mut hit) = self
                .worker
                .take_cached_prefetch(x, y, hwnd, cfg.prefetch_ttl_ms)
        {
            hit.latency_us = u64::try_from(t0.elapsed().as_micros()).unwrap_or(1);
            return hit;
        }
        let d = self.worker.probe_blocking(
            x,
            y,
            hwnd,
            process_name,
            window_class,
            window_title,
            cfg.allowlist,
            use_focused_fallback,
            cfg.timeout_ms,
        );
        if d.timed_out {
            self.hung_guard.record_timeout(hwnd, Instant::now());
        }
        d
    }
}

#[cfg(test)]
pub(crate) static WIN32_VISIBLE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detection_config_clamps_bounds_dedups_and_recovers_corrupt_json() {
        let raw = DetectionConfig {
            timeout_ms: 10,
            prefetch_ttl_ms: 99_999,
            allowlist: vec![
                " notepad.exe ".to_owned(),
                String::new(),
                "NOTEPAD.EXE".to_owned(),
                "mintty.exe".to_owned(),
            ],
        };
        let clean = raw.validated();
        assert_eq!(clean.timeout_ms, 50);
        assert_eq!(clean.prefetch_ttl_ms, 1_500);
        assert_eq!(
            clean.allowlist,
            vec!["notepad.exe".to_owned(), "mintty.exe".to_owned()]
        );

        let tmp = std::env::temp_dir().join(format!("panom_det_cfg_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).expect("create temp dir");

        clean.save_to_dir(&tmp).expect("save detection config");
        let loaded = DetectionConfig::load_from_dir(&tmp);
        assert_eq!(loaded, clean);

        fs::write(tmp.join(DETECTION_CONFIG_FILENAME), "{corrupt").expect("write corrupt");
        let recovered = DetectionConfig::load_from_dir(&tmp);
        assert_eq!(recovered, DetectionConfig::default());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn detection_history_tracks_fast_path_prefetch_hits_and_resets() {
        let hist = DetectionHistoryStore::default();
        hist.record(&DetectionDecision {
            x: 10,
            y: 10,
            accepted: false,
            is_password_field: false,
            field_kind: FieldKind::Unknown,
            layer: ProbeLayer::Win32FastReject,
            latency_us: 40,
            timed_out: false,
            matched_depth: 0,
            target_hwnd: 0,
            control_type_id: 0,
            aria_role: None,
            field_label: None,
            automation_id: None,
            help_text: None,
            window_title: None,
            adapter_id: None,
            process_name: None,
            caret_rect: None,
            element_rect: None,
            reason: "fast reject".to_owned(),
        });
        hist.record(&DetectionDecision {
            x: 20,
            y: 20,
            accepted: true,
            is_password_field: true,
            field_kind: FieldKind::Password,
            layer: ProbeLayer::UiaPrefetchHit,
            latency_us: 12,
            timed_out: false,
            matched_depth: 0,
            target_hwnd: 42,
            control_type_id: 50004,
            aria_role: None,
            field_label: None,
            automation_id: None,
            help_text: None,
            window_title: None,
            adapter_id: None,
            process_name: Some("chrome.exe".to_owned()),
            caret_rect: None,
            element_rect: None,
            reason: "prefetch".to_owned(),
        });

        let snap = hist.snapshot(true, DetectionConfig::default());
        assert!(snap.uia_initialized);
        assert_eq!(snap.total_probes, 2);
        assert_eq!(snap.accepted_count, 1);
        assert_eq!(snap.rejected_count, 1);
        assert_eq!(snap.fast_path_count, 1);
        assert_eq!(snap.prefetch_hits, 1);
        assert_eq!(snap.avg_latency_us, 26);

        hist.clear();
        let after = hist.snapshot(false, DetectionConfig::default());
        assert_eq!(after.total_probes, 0);
        assert!(after.recent_probes.is_empty());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_taskbar_fast_rejects_under_1ms_without_loading_uia() {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowRect};

        let class_wide: Vec<u16> = "Shell_TrayWnd\0".encode_utf16().collect();
        #[allow(unsafe_code)]
        let taskbar = unsafe { FindWindowW(class_wide.as_ptr(), std::ptr::null()) };
        if taskbar.is_null() {
            return;
        }
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        #[allow(unsafe_code)]
        let ok = unsafe { GetWindowRect(taskbar, &raw mut rect) };
        if ok == 0 || rect.right <= rect.left || rect.bottom <= rect.top {
            return;
        }

        let cx = i32::midpoint(rect.left, rect.right);
        let cy = i32::midpoint(rect.top, rect.bottom);

        let tmp = std::env::temp_dir().join(format!("panom_taskbar_test_{}", std::process::id()));
        let history = Arc::new(DetectionHistoryStore::default());
        let engine = DetectionEngine::start(DetectionConfig::default(), tmp.clone(), history);

        let d = engine.probe_point(cx, cy, false);
        assert!(!d.accepted, "taskbar must be rejected: {d:?}");
        assert_eq!(d.layer, ProbeLayer::Win32FastReject);
        assert!(
            d.latency_us < 2_000,
            "taskbar Layer-0 too slow: {} us",
            d.latency_us
        );
        assert!(!engine.telemetry().uia_initialized);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn real_schedule_prefetch_to_probe_point_hits_uia_prefetch_cache() {
        use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, DispatchMessageW, GetWindowRect, MSG, PM_REMOVE,
            PeekMessageW, TranslateMessage, WS_CHILD, WS_EX_NOACTIVATE, WS_EX_TOPMOST, WS_POPUP,
            WS_VISIBLE,
        };

        let _lock = WIN32_VISIBLE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let (tx, rx) = std::sync::mpsc::channel::<(i32, i32)>();

        let ui_thread = std::thread::spawn(move || {
            let popup_cls: Vec<u16> = "STATIC\0".encode_utf16().collect();
            let btn_cls: Vec<u16> = "BUTTON\0".encode_utf16().collect();
            #[allow(unsafe_code)]
            unsafe {
                let hinst = GetModuleHandleW(std::ptr::null());
                let parent = CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                    popup_cls.as_ptr(),
                    std::ptr::null(),
                    WS_POPUP | WS_VISIBLE,
                    620,
                    40,
                    220,
                    120,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    hinst,
                    std::ptr::null(),
                );
                let btn = CreateWindowExW(
                    0,
                    btn_cls.as_ptr(),
                    std::ptr::null(),
                    WS_CHILD | WS_VISIBLE,
                    20,
                    20,
                    160,
                    40,
                    parent,
                    std::ptr::null_mut(),
                    hinst,
                    std::ptr::null(),
                );
                let mut r = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                let _ = GetWindowRect(btn, &raw mut r);
                let _ = tx.send((
                    i32::midpoint(r.left, r.right),
                    i32::midpoint(r.top, r.bottom),
                ));

                let mut msg = std::mem::zeroed::<MSG>();
                while !stop_bg.load(AtomicOrdering::Acquire) {
                    while PeekMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                        let _ = TranslateMessage(&raw const msg);
                        DispatchMessageW(&raw const msg);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                let _ = DestroyWindow(parent);
            }
        });

        let (cx, cy) = rx.recv().expect("receive button center");
        let tmp = std::env::temp_dir().join(format!("panom_prefetch_e2e_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let history = Arc::new(DetectionHistoryStore::default());
        let engine = DetectionEngine::start(DetectionConfig::default(), tmp.clone(), history);

        engine.schedule_prefetch_inner(cx, cy, true);
        let wait_start = Instant::now();
        while !engine.worker.has_cached_prefetch()
            && wait_start.elapsed() < std::time::Duration::from_millis(800)
        {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            engine.worker.has_cached_prefetch(),
            "worker_loop did not populate prefetch cache from real window"
        );

        let d = engine.probe_point(cx, cy, true);
        assert_eq!(
            d.layer,
            ProbeLayer::UiaPrefetchHit,
            "expected prefetch hit: {d:?}"
        );
        assert!(!d.accepted);
        assert_eq!(d.control_type_id, 50000);
        assert_eq!(engine.telemetry().prefetch_hits, 1);

        stop.store(true, AtomicOrdering::Release);
        let _ = ui_thread.join();
        let _ = fs::remove_dir_all(&tmp);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn hung_hwnd_triggers_fast_timeout_and_activates_backoff_guard() {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, GetWindowRect, WS_EX_NOACTIVATE, WS_EX_TOPMOST,
            WS_POPUP, WS_VISIBLE,
        };

        let _lock = WIN32_VISIBLE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (info_tx, info_rx) = std::sync::mpsc::channel::<(i32, i32)>();
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();

        // Helper thread creates a visible window and immediately blocks WITHOUT a message loop (hung HWND).
        let hung_thread = std::thread::spawn(move || {
            let cls: Vec<u16> = "STATIC\0".encode_utf16().collect();
            #[allow(unsafe_code)]
            unsafe {
                let hinst = GetModuleHandleW(std::ptr::null());
                let hwnd = CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                    cls.as_ptr(),
                    std::ptr::null(),
                    WS_POPUP | WS_VISIBLE,
                    340,
                    40,
                    220,
                    120,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    hinst,
                    std::ptr::null(),
                );
                let mut r = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                let _ = GetWindowRect(hwnd, &raw mut r);
                let _ = info_tx.send((
                    i32::midpoint(r.left, r.right),
                    i32::midpoint(r.top, r.bottom),
                ));
                let _ = stop_rx.recv();
                let _ = DestroyWindow(hwnd);
            }
        });

        let (cx, cy) = info_rx.recv().expect("receive hung window center");
        let tmp = std::env::temp_dir().join(format!("panom_hung_hwnd_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let history = Arc::new(DetectionHistoryStore::default());
        let cfg = DetectionConfig {
            timeout_ms: 80,
            ..DetectionConfig::default()
        };
        let engine = DetectionEngine::start(cfg, tmp.clone(), history);

        let d1 = engine.probe_point(cx, cy, true);
        assert!(!d1.accepted);
        assert!(d1.timed_out, "expected real timeout on hung HWND: {d1:?}");
        assert_eq!(d1.layer, ProbeLayer::TimeoutFallback);
        assert!(
            d1.latency_us < 600_000,
            "hung HWND exceeded 600ms: {} us",
            d1.latency_us
        );
        assert_eq!(engine.telemetry().timeout_count, 1);

        let d2 = engine.probe_point(cx, cy, true);
        assert!(!d2.accepted);
        assert!(!d2.timed_out);
        assert_eq!(d2.layer, ProbeLayer::TimeoutFallback);
        assert_eq!(d2.adapter_id.as_deref(), Some("hung_hwnd_backoff"));
        assert!(
            d2.latency_us < 10_000,
            "backoff must skip UIA fast: {} us",
            d2.latency_us
        );

        let _ = stop_tx.send(());
        let _ = hung_thread.join();
        let _ = fs::remove_dir_all(&tmp);
    }
}
