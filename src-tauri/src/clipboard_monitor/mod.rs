pub mod classifier;
pub mod html_table;
pub mod rules;
pub mod wic_codec;
pub mod win32_listener;

#[cfg(test)]
mod tests;

use std::collections::VecDeque;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use self::classifier::{
    classify_text, default_ignored_processes, detect_secret_token, extract_url_domain,
    is_incognito_browser_window, is_process_ignored, mask_secret_preview,
};
use self::wic_codec::process_clipboard_image;
use self::win32_listener::platform::{
    ListenerHandle, capture_clipboard_payload_fast, clipboard_has_privacy_marker,
    resolve_clipboard_source, set_shared_debounce_ms,
};
use self::win32_listener::{CapturedClipboardPayload, FastCaptureOutcome};
use crate::error::{PanomError, PanomResult};
use crate::paste::clipboard_ops::{
    clear_clipboard_if_seq_matches, current_sequence_number, is_internal_clipboard_seq,
    read_clipboard_text_full, read_clipboard_text_preview,
};
use crate::storage::{DecryptedClipSummary, SaveClipInput, SaveMediaClipInput, StorageEngine};
use crate::windows_mgr;

const MONITOR_CONFIG_FILENAME: &str = "clipboard_monitor_config.json";

fn now_epoch_ms() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
    )
    .unwrap_or(0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum SecretGuardPolicy {
    #[default]
    MaskedAutoWipe,
    ZeroTraceWipeOnly,
    RecordNormally,
}

fn default_true() -> bool {
    true
}
fn default_debounce_ms() -> u32 {
    50
}
fn default_max_text_kb() -> u32 {
    2048
}
fn default_max_image_mb() -> u32 {
    25
}
fn default_secret_wipe_secs() -> u32 {
    30
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardMonitorConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_debounce_ms")]
    pub debounce_ms: u32,
    #[serde(default = "default_true")]
    pub capture_images: bool,
    #[serde(default = "default_true")]
    pub capture_files: bool,
    #[serde(default = "default_max_text_kb")]
    pub max_text_kb: u32,
    #[serde(default = "default_max_image_mb")]
    pub max_image_mb: u32,
    #[serde(default)]
    pub secret_guard_policy: SecretGuardPolicy,
    #[serde(default = "default_secret_wipe_secs")]
    pub secret_wipe_secs: u32,
    #[serde(default = "default_true")]
    pub ignore_incognito_browsers: bool,
    #[serde(default = "default_ignored_processes")]
    pub ignored_processes: Vec<String>,
    #[serde(default)]
    pub sensitive_auto_expire_mins: Option<u32>,
}

impl Default for ClipboardMonitorConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            debounce_ms: default_debounce_ms(),
            capture_images: true,
            capture_files: true,
            max_text_kb: default_max_text_kb(),
            max_image_mb: default_max_image_mb(),
            secret_guard_policy: SecretGuardPolicy::MaskedAutoWipe,
            secret_wipe_secs: default_secret_wipe_secs(),
            ignore_incognito_browsers: true,
            ignored_processes: default_ignored_processes(),
            sensitive_auto_expire_mins: None,
        }
    }
}

impl ClipboardMonitorConfig {
    #[must_use]
    pub fn validated(self) -> Self {
        let mut seen = Vec::new();
        for p in self.ignored_processes {
            let trimmed = p.trim().to_ascii_lowercase();
            if !trimmed.is_empty() && !seen.contains(&trimmed) {
                seen.push(trimmed);
            }
        }
        Self {
            enabled: self.enabled,
            debounce_ms: self.debounce_ms.clamp(20, 300),
            capture_images: self.capture_images,
            capture_files: self.capture_files,
            max_text_kb: self.max_text_kb.clamp(64, 16_384),
            max_image_mb: self.max_image_mb.clamp(2, 64),
            secret_guard_policy: self.secret_guard_policy,
            secret_wipe_secs: self.secret_wipe_secs.clamp(5, 120),
            ignore_incognito_browsers: self.ignore_incognito_browsers,
            ignored_processes: seen,
            sensitive_auto_expire_mins: self
                .sensitive_auto_expire_mins
                .filter(|&m| m > 0)
                .map(|m| m.clamp(1, 1440)),
        }
    }

    #[must_use]
    pub fn load_from_dir(data_dir: &Path) -> Self {
        let path = data_dir.join(MONITOR_CONFIG_FILENAME);
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        match serde_json::from_str::<Self>(&raw) {
            Ok(parsed) => parsed.validated(),
            Err(err) => {
                tracing::warn!(error = %err, "Corrupt clipboard_monitor_config.json; falling back to defaults");
                Self::default()
            }
        }
    }

    pub fn save_to_dir(&self, data_dir: &Path) -> PanomResult<()> {
        fs::create_dir_all(data_dir)?;
        let target = data_dir.join(MONITOR_CONFIG_FILENAME);
        let tmp = data_dir.join(format!("{MONITOR_CONFIG_FILENAME}.tmp"));
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| PanomError::Config(format!("ClipboardMonitorConfig JSON hatası: {e}")))?;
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
pub struct ClipboardMonitorTelemetrySnapshot {
    pub active: bool,
    pub paused: bool,
    pub pause_remaining_secs: Option<u64>,
    pub captured_count: u64,
    pub deduped_count: u64,
    pub skipped_privacy_marker_count: u64,
    pub skipped_process_count: u64,
    pub skipped_oversize_count: u64,
    pub secret_masked_count: u64,
    pub secret_zero_trace_count: u64,
    pub image_captured_count: u64,
    pub files_captured_count: u64,
    pub dropped_busy_count: u64,
    pub flood_throttled_count: u64,
    pub last_capture_us: u64,
    pub last_captured_type: Option<String>,
    pub last_source_app: Option<String>,
    pub config: ClipboardMonitorConfig,
}

#[derive(Default)]
pub struct MonitorStats {
    pub active: AtomicBool,
    pub paused_until_ms: AtomicI64,
    pub last_seen_seq: AtomicU32,
    pub captured_count: AtomicU64,
    pub deduped_count: AtomicU64,
    pub skipped_privacy_marker_count: AtomicU64,
    pub skipped_process_count: AtomicU64,
    pub skipped_oversize_count: AtomicU64,
    pub secret_masked_count: AtomicU64,
    pub secret_zero_trace_count: AtomicU64,
    pub image_captured_count: AtomicU64,
    pub files_captured_count: AtomicU64,
    pub dropped_busy_count: AtomicU64,
    pub flood_throttled_count: AtomicU64,
    pub last_capture_us: AtomicU64,
    pub last_captured_type: Mutex<Option<String>>,
    pub last_source_app: Mutex<Option<String>>,
}

impl MonitorStats {
    #[must_use]
    pub fn is_paused(&self) -> (bool, Option<u64>) {
        let until = self.paused_until_ms.load(Ordering::Acquire);
        if until == 0 {
            return (false, None);
        }
        if until < 0 {
            // Indefinite pause sentinel
            return (true, None);
        }
        let now = now_epoch_ms();
        if now >= until {
            self.paused_until_ms.store(0, Ordering::Release);
            return (false, None);
        }
        let rem_secs = u64::try_from((until - now + 999) / 1000).unwrap_or(0);
        (true, Some(rem_secs))
    }

    #[must_use]
    pub fn snapshot(&self, config: ClipboardMonitorConfig) -> ClipboardMonitorTelemetrySnapshot {
        let (paused, pause_remaining_secs) = self.is_paused();
        ClipboardMonitorTelemetrySnapshot {
            active: self.active.load(Ordering::Acquire),
            paused,
            pause_remaining_secs,
            captured_count: self.captured_count.load(Ordering::Relaxed),
            deduped_count: self.deduped_count.load(Ordering::Relaxed),
            skipped_privacy_marker_count: self
                .skipped_privacy_marker_count
                .load(Ordering::Relaxed),
            skipped_process_count: self.skipped_process_count.load(Ordering::Relaxed),
            skipped_oversize_count: self.skipped_oversize_count.load(Ordering::Relaxed),
            secret_masked_count: self.secret_masked_count.load(Ordering::Relaxed),
            secret_zero_trace_count: self.secret_zero_trace_count.load(Ordering::Relaxed),
            image_captured_count: self.image_captured_count.load(Ordering::Relaxed),
            files_captured_count: self.files_captured_count.load(Ordering::Relaxed),
            dropped_busy_count: self.dropped_busy_count.load(Ordering::Relaxed),
            flood_throttled_count: self.flood_throttled_count.load(Ordering::Relaxed),
            last_capture_us: self.last_capture_us.load(Ordering::Relaxed),
            last_captured_type: self
                .last_captured_type
                .lock()
                .ok()
                .and_then(|g| g.clone()),
            last_source_app: self.last_source_app.lock().ok().and_then(|g| g.clone()),
            config,
        }
    }
}

#[derive(Default)]
struct WipeQueueState {
    shutdown: bool,
    pending: Vec<(Instant, u64, u32)>,
}

/// Single-thread cancellable sequence-checked wipe scheduler (`Condvar` based, zero thread leaks).
pub(crate) struct SecretWipeScheduler {
    shared: Arc<(Mutex<WipeQueueState>, Condvar)>,
    join: Mutex<Option<thread::JoinHandle<()>>>,
}

impl SecretWipeScheduler {
    pub(crate) fn start(app_handle: Option<AppHandle>) -> Self {
        let shared = Arc::new((Mutex::new(WipeQueueState::default()), Condvar::new()));
        let worker_shared = Arc::clone(&shared);
        let join = thread::Builder::new()
            .name("panom-secret-wipe".to_owned())
            .spawn(move || {
                let (lock, cvar) = &*worker_shared;
                let mut guard = lock
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                loop {
                    if guard.shutdown {
                        break;
                    }
                    if guard.pending.is_empty() {
                        guard = cvar
                            .wait(guard)
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        continue;
                    }
                    let next_deadline = guard.pending[0].0;
                    let now = Instant::now();
                    if now < next_deadline {
                        let wait_dur = next_deadline.saturating_duration_since(now);
                        let (next_g, _) = cvar
                            .wait_timeout(guard, wait_dur)
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        guard = next_g;
                        continue;
                    }
                    let (_, _, seq) = guard.pending.remove(0);
                    drop(guard);

                    let wiped = clear_clipboard_if_seq_matches(Some(seq)).unwrap_or(false);
                    if wiped {
                        tracing::info!(
                            seq,
                            "FAZ-05 Secret Guard wiped unmodified clipboard safely"
                        );
                        if let Some(ref h) = app_handle {
                            let popup_open = h
                                .get_webview_window(windows_mgr::LABEL_POPUP)
                                .is_some_and(|w| w.is_visible().unwrap_or(false));
                            let studio_open =
                                h.get_webview_window(windows_mgr::LABEL_MANAGER).is_some();
                            if popup_open || studio_open {
                                let _ = h.emit("panom://clipboard-secret-wiped", seq);
                            }
                        }
                    }

                    guard = lock
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                }
            })
            .ok();

        Self {
            shared,
            join: Mutex::new(join),
        }
    }

    pub(crate) fn schedule(&self, seq: u32, wipe_secs: u32) {
        self.schedule_duration(seq, Duration::from_secs(u64::from(wipe_secs)));
    }

    #[cfg(test)]
    pub(crate) fn schedule_ms(&self, seq: u32, delay_ms: u64) {
        self.schedule_duration(seq, Duration::from_millis(delay_ms));
    }

    fn schedule_duration(&self, seq: u32, delay: Duration) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut guard) = lock.lock() {
            if guard.shutdown {
                return;
            }
            let deadline_epoch_ms = u64::try_from(now_epoch_ms())
                .unwrap_or(0)
                .saturating_add(u64::try_from(delay.as_millis()).unwrap_or(0));
            guard.pending.retain(|&(_, _, s)| s != seq);
            guard
                .pending
                .push((Instant::now() + delay, deadline_epoch_ms, seq));
            guard.pending.sort_by_key(|&(deadline, _, _)| deadline);
            if guard.pending.len() > 32 {
                guard.pending.truncate(32);
            }
            cvar.notify_one();
        }
    }

    #[must_use]
    pub(crate) fn next_pending_wipe(&self) -> Option<(u32, u64)> {
        let cur_seq = current_sequence_number();
        let (lock, _) = &*self.shared;
        let guard = lock.lock().ok()?;
        let now = Instant::now();
        for &(deadline, until_ms, seq) in &guard.pending {
            if seq == cur_seq && deadline > now {
                let rem = u32::try_from(deadline.saturating_duration_since(now).as_secs().max(1))
                    .unwrap_or(u32::MAX);
                return Some((rem, until_ms));
            }
        }
        None
    }

    pub(crate) fn cancel_all(&self) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut guard) = lock.lock() {
            guard.pending.clear();
            cvar.notify_all();
        }
    }

    pub(crate) fn stop(&self) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut guard) = lock.lock() {
            guard.shutdown = true;
            guard.pending.clear();
            cvar.notify_all();
        }
        if let Ok(mut j_guard) = self.join.lock()
            && let Some(j) = j_guard.take()
        {
            let _ = j.join();
        }
    }
}

impl Drop for SecretWipeScheduler {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct ClipboardMonitorEngine {
    data_dir: PathBuf,
    config: Arc<Mutex<ClipboardMonitorConfig>>,
    stats: Arc<MonitorStats>,
    wipe_scheduler: Arc<SecretWipeScheduler>,
    listener: Mutex<Option<ListenerHandle>>,
    worker_join: Mutex<Option<thread::JoinHandle<()>>>,
}

impl ClipboardMonitorEngine {
    pub fn start(
        cfg: ClipboardMonitorConfig,
        data_dir: PathBuf,
        storage: Arc<StorageEngine>,
        app_handle: Option<AppHandle>,
        ocr: Option<Arc<crate::ocr::OcrEngineManager>>,
    ) -> Self {
        let clean = cfg.validated();
        let config = Arc::new(Mutex::new(clean.clone()));
        let stats = Arc::new(MonitorStats::default());
        // Seed initial sequence number so pre-existing clipboard contents on app startup are not re-captured blindly.
        stats
            .last_seen_seq
            .store(current_sequence_number(), Ordering::Release);

        let wipe_scheduler = Arc::new(SecretWipeScheduler::start(app_handle.clone()));

        let (tx, rx) = mpsc::channel::<u32>();
        let listener = match ListenerHandle::start(clean.debounce_ms, tx) {
            Ok(h) => {
                stats.active.store(true, Ordering::Release);
                Some(h)
            }
            Err(err) => {
                tracing::error!(error = %err, "FAZ-05 Clipboard listener failed to start");
                None
            }
        };

        let cfg_ref = Arc::clone(&config);
        let stats_ref = Arc::clone(&stats);
        let wipe_ref = Arc::clone(&wipe_scheduler);
        let worker_join = thread::Builder::new()
            .name("panom-clip-worker".to_owned())
            .spawn(move || {
                #[cfg(target_os = "windows")]
                let com_guard = init_com_mta();
                let mut flood_guard = ProcessFloodGuard::default();
                while let Ok(mut seq) = rx.recv() {
                    let (src_app, _) = resolve_clipboard_source();
                    if flood_guard.should_coalesce(src_app.as_deref()) {
                        stats_ref
                            .flood_throttled_count
                            .fetch_add(1, Ordering::Relaxed);
                        thread::sleep(Duration::from_millis(350));
                        while let Ok(newer) = rx.try_recv() {
                            if newer != 0 {
                                seq = newer;
                            }
                        }
                    }
                    let cur_cfg = cfg_ref.lock().map(|g| g.clone()).unwrap_or_default();
                    process_sequence_update(
                        seq,
                        &cur_cfg,
                        &stats_ref,
                        &storage,
                        &wipe_ref,
                        app_handle.as_ref(),
                        ocr.as_ref(),
                    );
                }
                #[cfg(target_os = "windows")]
                drop(com_guard);
            })
            .ok();

        Self {
            data_dir,
            config,
            stats,
            wipe_scheduler,
            listener: Mutex::new(listener),
            worker_join: Mutex::new(worker_join),
        }
    }

    #[must_use]
    pub fn telemetry(&self) -> ClipboardMonitorTelemetrySnapshot {
        let cfg = self.config.lock().map(|g| g.clone()).unwrap_or_default();
        self.stats.snapshot(cfg)
    }

    pub fn update_config(
        &self,
        next: ClipboardMonitorConfig,
    ) -> PanomResult<ClipboardMonitorTelemetrySnapshot> {
        let clean = next.validated();
        clean.save_to_dir(&self.data_dir)?;
        set_shared_debounce_ms(clean.debounce_ms);
        if let Ok(mut guard) = self.config.lock() {
            *guard = clean.clone();
        }
        Ok(self.stats.snapshot(clean))
    }

    /// Pauses background capture for `duration_mins` (or indefinitely if `duration_mins == 0`).
    pub fn pause(&self, duration_mins: u32) -> ClipboardMonitorTelemetrySnapshot {
        let sentinel = if duration_mins == 0 {
            -1
        } else {
            now_epoch_ms().saturating_add(i64::from(duration_mins.clamp(1, 1440)) * 60_000)
        };
        self.stats.paused_until_ms.store(sentinel, Ordering::Release);
        self.telemetry()
    }

    pub fn resume(&self) -> ClipboardMonitorTelemetrySnapshot {
        // Resync last_seen_seq on resume so items copied while paused aren't retroactively captured.
        self.stats
            .last_seen_seq
            .store(current_sequence_number(), Ordering::Release);
        self.stats.paused_until_ms.store(0, Ordering::Release);
        self.telemetry()
    }

    pub fn schedule_secret_wipe(&self, seq: u32) {
        let wipe_secs = self
            .config
            .lock()
            .map_or(30, |g| g.secret_wipe_secs);
        self.wipe_scheduler.schedule(seq, wipe_secs);
    }

    #[must_use]
    pub fn pending_secret_wipe(&self) -> Option<(u32, u64)> {
        self.wipe_scheduler.next_pending_wipe()
    }

    pub fn cancel_pending_secret_wipe(&self) {
        self.wipe_scheduler.cancel_all();
    }

    pub fn stop(&self) {
        self.stats.active.store(false, Ordering::Release);
        if let Ok(mut guard) = self.listener.lock()
            && let Some(mut handle) = guard.take()
        {
            handle.stop();
        }
        if let Ok(mut guard) = self.worker_join.lock()
            && let Some(join) = guard.take()
        {
            let _ = join.join();
        }
        self.wipe_scheduler.stop();
    }
}

impl Drop for ClipboardMonitorEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(target_os = "windows")]
struct ComMtaGuard(bool);

#[cfg(target_os = "windows")]
impl Drop for ComMtaGuard {
    fn drop(&mut self) {
        if self.0 {
            #[allow(unsafe_code)]
            unsafe {
                windows::Win32::System::Com::CoUninitialize();
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn init_com_mta() -> ComMtaGuard {
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    #[allow(unsafe_code)]
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    ComMtaGuard(hr.is_ok())
}

/// Reads the live Windows clipboard preview safely for `PopupShell`, obeying Process Shield,
/// Incognito Shield, Win11/KDE/NSPasteboard privacy markers, and Secret Guard masking.
#[must_use]
pub fn read_safe_live_clipboard_preview(
    max_chars: usize,
    cfg: &ClipboardMonitorConfig,
) -> Option<(String, usize, bool)> {
    let (source_app, source_title) = resolve_clipboard_source();
    if is_process_ignored(source_app.as_deref(), &cfg.ignored_processes) {
        return None;
    }
    if cfg.ignore_incognito_browsers
        && is_incognito_browser_window(source_app.as_deref(), source_title.as_deref())
    {
        return None;
    }
    if clipboard_has_privacy_marker() {
        return None;
    }

    if let Some(full) = read_clipboard_text_full(64 * 1024).map(zeroize::Zeroizing::new) {
        let byte_len = full.len();
        let cls = classify_text(&full);
        if cls.is_secret && cfg.secret_guard_policy != SecretGuardPolicy::RecordNormally {
            let masked = cls
                .masked_preview
                .unwrap_or_else(|| "•••••• (gizli)".to_owned());
            return Some((masked, byte_len, true));
        }
        let collapsed = full.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut short: String = collapsed.chars().take(max_chars).collect();
        if collapsed.chars().count() > max_chars {
            short.push('…');
        }
        if short.is_empty() {
            return None;
        }
        return Some((short, byte_len, false));
    }

    // Oversized (> 64 KB) clipboard text fallback: check bounded preview prefix for secrets too.
    let (preview, bytes) = read_clipboard_text_preview(max_chars)?;
    if cfg.secret_guard_policy != SecretGuardPolicy::RecordNormally
        && let Some((kind, tok)) = detect_secret_token(&preview)
    {
        return Some((mask_secret_preview(tok, kind), bytes, true));
    }
    Some((preview, bytes, false))
}

#[derive(Default)]
pub(crate) struct ProcessFloodGuard {
    window: VecDeque<(String, Instant)>,
}

impl ProcessFloodGuard {
    pub(crate) fn should_coalesce(&mut self, process_name: Option<&str>) -> bool {
        self.should_coalesce_at(process_name, Instant::now())
    }

    pub(crate) fn should_coalesce_at(
        &mut self,
        process_name: Option<&str>,
        now: Instant,
    ) -> bool {
        let proc_key = process_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("unknown")
            .to_ascii_lowercase();
        while let Some((_, ts)) = self.window.front() {
            if now.saturating_duration_since(*ts) > Duration::from_secs(2) {
                self.window.pop_front();
            } else {
                break;
            }
        }
        self.window.push_back((proc_key.clone(), now));
        if self.window.len() > 64 {
            self.window.pop_front();
        }
        let burst = self.window.iter().filter(|(p, _)| *p == proc_key).count();
        burst > 6
    }
}

fn emit_clipboard_updated(app: Option<&AppHandle>, summary: &DecryptedClipSummary) {
    let Some(handle) = app else {
        return;
    };
    let popup_open = handle
        .get_webview_window(windows_mgr::LABEL_POPUP)
        .is_some_and(|w| w.is_visible().unwrap_or(false));
    let studio_open = handle
        .get_webview_window(windows_mgr::LABEL_MANAGER)
        .is_some();
    if popup_open || studio_open {
        let _ = handle.emit("panom://clipboard-updated", summary);
    }
}

#[allow(clippy::too_many_lines)]
pub(crate) fn process_sequence_update(
    seq: u32,
    cfg: &ClipboardMonitorConfig,
    stats: &MonitorStats,
    storage: &StorageEngine,
    wipe_scheduler: &SecretWipeScheduler,
    app: Option<&AppHandle>,
    ocr: Option<&Arc<crate::ocr::OcrEngineManager>>,
) {
    let t0 = std::time::Instant::now();
    if !cfg.enabled || stats.is_paused().0 || seq == 0 {
        return;
    }
    let prev = stats.last_seen_seq.swap(seq, Ordering::AcqRel);
    if prev == seq || is_internal_clipboard_seq(seq) {
        return;
    }

    let (source_app, source_title) = resolve_clipboard_source();
    if is_process_ignored(source_app.as_deref(), &cfg.ignored_processes) {
        stats.skipped_process_count.fetch_add(1, Ordering::Relaxed);
        return;
    }
    if cfg.ignore_incognito_browsers
        && is_incognito_browser_window(source_app.as_deref(), source_title.as_deref())
    {
        stats
            .skipped_privacy_marker_count
            .fetch_add(1, Ordering::Relaxed);
        return;
    }

    let max_text_bytes = usize::try_from(cfg.max_text_kb)
        .unwrap_or(2048)
        .saturating_mul(1024);
    let max_image_bytes = usize::try_from(cfg.max_image_mb)
        .unwrap_or(25)
        .saturating_mul(1024 * 1024);

    match capture_clipboard_payload_fast(
        seq,
        cfg.capture_images,
        cfg.capture_files,
        max_text_bytes,
        max_image_bytes,
        source_app.clone(),
        source_title,
    ) {
        FastCaptureOutcome::SkippedPrivacyMarker => {
            stats
                .skipped_privacy_marker_count
                .fetch_add(1, Ordering::Relaxed);
        }
        FastCaptureOutcome::SkippedOversize => {
            stats.skipped_oversize_count.fetch_add(1, Ordering::Relaxed);
        }
        FastCaptureOutcome::Busy => {
            stats.dropped_busy_count.fetch_add(1, Ordering::Relaxed);
        }
        FastCaptureOutcome::SkippedEmpty | FastCaptureOutcome::SkippedNoSupportedFormat => {}
        FastCaptureOutcome::Captured(cap) => {
            if let Ok(mut guard) = stats.last_source_app.lock() {
                (*guard).clone_from(&cap.source_app);
            }
            match cap.payload {
                CapturedClipboardPayload::Text { mut text } => {
                    let cls = classify_text(&text);
                    if cls.is_secret {
                        match cfg.secret_guard_policy {
                            SecretGuardPolicy::ZeroTraceWipeOnly => {
                                stats
                                    .secret_zero_trace_count
                                    .fetch_add(1, Ordering::Relaxed);
                                wipe_scheduler.schedule(seq, cfg.secret_wipe_secs);
                                return;
                            }
                            SecretGuardPolicy::MaskedAutoWipe => {
                                let moved_content = std::mem::take(&mut *text);
                                let db_expire_secs = cfg
                                    .sensitive_auto_expire_mins
                                    .filter(|&m| m > 0)
                                    .map_or(0, |m| m.saturating_mul(60));
                                let input = SaveClipInput {
                                    content: moved_content,
                                    content_type: cls.content_type.to_owned(),
                                    sensitivity: "masked".to_owned(),
                                    source_app: cap.source_app,
                                    source_title: cap.source_title,
                                    source_domain: None,
                                    is_pinned: false,
                                    custom_preview: cls.masked_preview,
                                    expires_in_secs: Some(db_expire_secs),
                                    local_only: true,
                                };
                                match storage.save_clipboard_item_with_status_and_table(&input, cap.html_table) {
                                    Ok((summary, deduped)) => {
                                        if !deduped {
                                            stats
                                                .secret_masked_count
                                                .fetch_add(1, Ordering::Relaxed);
                                        }
                                        record_capture_metrics(stats, deduped, &summary, t0);
                                        emit_clipboard_updated(app, &summary);
                                    }
                                    Err(err) => {
                                        tracing::warn!(error = %err, "FAZ-05 failed to save masked secret clip");
                                    }
                                }
                                wipe_scheduler.schedule(seq, cfg.secret_wipe_secs);
                                return;
                            }
                            SecretGuardPolicy::RecordNormally => {}
                        }
                    }

                    let rules = storage.list_clipboard_rules().unwrap_or_default();
                    let rule_out = rules::evaluate_clipboard_rules(
                        &rules,
                        &text,
                        cls.content_type,
                        cap.source_app.as_deref(),
                    );
                    let mut eff_local_only = cap.local_only || rule_out.mark_local_only;
                    if let Some(next_text) = rule_out.modified_text
                        && !next_text.is_empty()
                    {
                        *text = next_text;
                        if rule_out.rewrite_live_clipboard {
                            let _ = crate::paste::clipboard_ops::write_clipboard_text(&text, false);
                        }
                    }
                    let cls_after = classify_text(&text);

                    let source_domain = if cls_after.content_type == "url" {
                        extract_url_domain(&text).or_else(|| {
                            crate::context::browser_url::infer_domain_from_window_title(
                                cap.source_title.as_deref(),
                                cap.source_app.as_deref(),
                            )
                        })
                    } else {
                        crate::context::browser_url::infer_domain_from_window_title(
                            cap.source_title.as_deref(),
                            cap.source_app.as_deref(),
                        )
                    };
                    let moved_content = std::mem::take(&mut *text);
                    if let Some(a) = app
                        && let Some(app_st) = a.try_state::<crate::state::AppState>()
                    {
                        if let Some(ref switch_pid) = rule_out.switch_profile_id
                            && app_st.system_runtime.active_profile_id() != *switch_pid
                            && storage.set_active_profile_id(switch_pid).is_ok()
                        {
                            app_st.system_runtime.set_active_profile_id(switch_pid);
                            if !a.webview_windows().is_empty() {
                                let _ = a.emit("panom://profile-changed", switch_pid);
                            }
                        }
                        let eng_arc = app_st.storage_engine_handle();
                        app_st.sync_manager.notify_local_clipboard_change(
                            &moved_content,
                            cls_after.is_secret,
                            eff_local_only,
                            eng_arc.as_ref(),
                            Some(a),
                        );
                    }
                    eff_local_only = eff_local_only || cls_after.is_secret;
                    let input = SaveClipInput {
                        content: moved_content,
                        content_type: cls_after.content_type.to_owned(),
                        sensitivity: "normal".to_owned(),
                        source_app: cap.source_app,
                        source_title: cap.source_title,
                        source_domain,
                        is_pinned: false,
                        custom_preview: None,
                        expires_in_secs: None,
                        local_only: eff_local_only,
                    };
                    match storage.save_clipboard_item_with_status_and_table(&input, cap.html_table) {
                        Ok((summary, deduped)) => {
                            record_capture_metrics(stats, deduped, &summary, t0);
                            emit_clipboard_updated(app, &summary);
                        }
                        Err(err) => {
                            tracing::warn!(error = %err, "FAZ-05 failed to save captured text clip");
                        }
                    }
                }
                CapturedClipboardPayload::Image {
                    png_bytes,
                    dib_bytes,
                } => {
                    let processed = match process_clipboard_image(
                        png_bytes.as_deref(),
                        dib_bytes.as_deref(),
                        max_image_bytes,
                    ) {
                        Ok(p) => p,
                        Err(err) => {
                            tracing::warn!(error = %err, "FAZ-05 WIC image processing failed");
                            return;
                        }
                    };
                    let preview = format!(
                        "Görsel · {}×{} · {} KB",
                        processed.width,
                        processed.height,
                        (processed.png_bytes.len() / 1024).max(1)
                    );
                    let search_text = format!("gorsel resim image {}x{}", processed.width, processed.height);
                    let source_domain = crate::context::browser_url::infer_domain_from_window_title(
                        cap.source_title.as_deref(),
                        cap.source_app.as_deref(),
                    );
                    let media = SaveMediaClipInput {
                        content_type: "image".to_owned(),
                        payload_bytes: processed.png_bytes,
                        dedup_bytes: processed.pixel_fingerprint.to_vec(),
                        thumb_bytes: Some(processed.thumb_png_bytes),
                        preview,
                        search_text,
                        image_width: Some(processed.width),
                        image_height: Some(processed.height),
                        source_app: cap.source_app,
                        source_title: cap.source_title,
                        source_domain,
                        sensitivity: "normal".to_owned(),
                        expires_in_secs: None,
                        local_only: cap.local_only,
                        is_pinned: false,
                    };
                    match storage.save_media_clipboard_item(&media) {
                        Ok((summary, deduped)) => {
                            if !deduped {
                                stats.image_captured_count.fetch_add(1, Ordering::Relaxed);
                                if let Some(ocr_mgr) = ocr {
                                    let _ = ocr_mgr.enqueue_clip(summary.id.clone());
                                }
                            }
                            record_capture_metrics(stats, deduped, &summary, t0);
                            emit_clipboard_updated(app, &summary);
                        }
                        Err(err) => {
                            tracing::warn!(error = %err, "FAZ-05 failed to save captured image clip");
                        }
                    }
                }
                CapturedClipboardPayload::Files { paths } => {
                    let first_names: Vec<String> = paths
                        .iter()
                        .take(3)
                        .filter_map(|p| {
                            Path::new(p)
                                .file_name()
                                .and_then(|n| n.to_str())
                                .map(str::to_owned)
                        })
                        .collect();
                    let preview = if paths.len() == 1 {
                        format!("Dosya: {}", first_names.first().cloned().unwrap_or_default())
                    } else {
                        format!("{} dosya · {}", paths.len(), first_names.join(", "))
                    };
                    let joined = paths.join("\n");
                    let search_text: String = joined.chars().take(4096).collect();
                    let source_domain = crate::context::browser_url::infer_domain_from_window_title(
                        cap.source_title.as_deref(),
                        cap.source_app.as_deref(),
                    );
                    let media = SaveMediaClipInput {
                        content_type: "files".to_owned(),
                        payload_bytes: joined.as_bytes().to_vec(),
                        dedup_bytes: joined.as_bytes().to_vec(),
                        thumb_bytes: None,
                        preview,
                        search_text,
                        image_width: None,
                        image_height: None,
                        source_app: cap.source_app,
                        source_title: cap.source_title,
                        source_domain,
                        sensitivity: "normal".to_owned(),
                        expires_in_secs: None,
                        local_only: cap.local_only,
                        is_pinned: false,
                    };
                    match storage.save_media_clipboard_item(&media) {
                        Ok((summary, deduped)) => {
                            if !deduped {
                                stats.files_captured_count.fetch_add(1, Ordering::Relaxed);
                            }
                            record_capture_metrics(stats, deduped, &summary, t0);
                            emit_clipboard_updated(app, &summary);
                        }
                        Err(err) => {
                            tracing::warn!(error = %err, "FAZ-05 failed to save captured files clip");
                        }
                    }
                }
            }
        }
    }
}

fn record_capture_metrics(
    stats: &MonitorStats,
    deduped: bool,
    summary: &DecryptedClipSummary,
    t0: std::time::Instant,
) {
    if deduped {
        stats.deduped_count.fetch_add(1, Ordering::Relaxed);
    } else {
        stats.captured_count.fetch_add(1, Ordering::Relaxed);
    }
    let us = u64::try_from(t0.elapsed().as_micros()).unwrap_or(0);
    stats.last_capture_us.store(us, Ordering::Relaxed);
    if let Ok(mut guard) = stats.last_captured_type.lock() {
        *guard = Some(summary.content_type.clone());
    }
}
