pub mod latency;
pub mod spsc;
pub mod state_machine;
pub mod system_guard;
pub mod win32_backend;

use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use self::latency::LatencySnapshot;
use self::state_machine::TriggerPipeline;
use self::win32_backend::platform::{Win32Engine, run_100k_benchmark};
use crate::error::{PanomError, PanomResult};

const MAX_RECENT_TRIGGERS: usize = 12;
const INPUT_CONFIG_FILENAME: &str = "input_config.json";
pub const PANOM_SYNTHETIC_TAG: usize = 0x5041_4E4F;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InputCaptureMode {
    HybridRawFirst,
    RawInputOnly,
    HookOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum LongPressButtonMode {
    Both,
    RightOnly,
    LeftOnly,
    #[default]
    Disabled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyBinding {
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default = "default_true")]
    pub alt: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default = "default_hotkey_key")]
    pub key: String,
}

fn default_hotkey_key() -> String {
    "V".to_owned()
}

impl Default for HotkeyBinding {
    fn default() -> Self {
        Self {
            ctrl: false,
            alt: true,
            shift: false,
            key: default_hotkey_key(),
        }
    }
}

impl HotkeyBinding {
    #[must_use]
    pub fn normalized_key(&self) -> String {
        let trimmed = self.key.trim().to_ascii_uppercase();
        if trimmed == "SPACE" {
            return "SPACE".to_owned();
        }
        if trimmed.len() == 1 {
            let b = trimmed.as_bytes()[0];
            if b.is_ascii_alphanumeric() {
                return trimmed;
            }
        }
        "V".to_owned()
    }

    #[must_use]
    pub fn is_forbidden_os_shortcut(&self) -> bool {
        let key = self.normalized_key();
        self.ctrl
            && !self.alt
            && !self.shift
            && matches!(key.as_str(), "C" | "V" | "X" | "A" | "Z" | "S")
    }

    #[must_use]
    pub fn to_win32_mod_vk(&self) -> Option<(u32, u32)> {
        if !(self.ctrl || self.alt) || self.is_forbidden_os_shortcut() {
            return None;
        }
        let key = self.normalized_key();
        let vk = if key == "SPACE" {
            0x20_u32
        } else if key.len() == 1 {
            let b = key.as_bytes()[0];
            if b.is_ascii_uppercase() || b.is_ascii_digit() {
                u32::from(b)
            } else {
                return None;
            }
        } else {
            return None;
        };
        // Win32 MOD_ALT = 0x0001, MOD_CONTROL = 0x0002, MOD_SHIFT = 0x0004, MOD_NOREPEAT = 0x4000
        let mut mods = 0x4000_u32;
        if self.alt {
            mods |= 0x0001;
        }
        if self.ctrl {
            mods |= 0x0002;
        }
        if self.shift {
            mods |= 0x0004;
        }
        Some((mods, vk))
    }

    #[must_use]
    pub fn sanitized(self) -> Self {
        let candidate = Self {
            ctrl: self.ctrl,
            alt: self.alt,
            shift: self.shift,
            key: self.normalized_key(),
        };
        if candidate.to_win32_mod_vk().is_some() {
            candidate
        } else {
            Self::default()
        }
    }

    #[must_use]
    pub fn display_label(&self) -> String {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.alt {
            parts.push("Alt");
        }
        if self.shift {
            parts.push("Shift");
        }
        let k = self.normalized_key();
        parts.push(if k == "SPACE" { "Space" } else { k.as_str() });
        parts.join("+")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InputPointerKind {
    Mouse,
    Touch,
    Pen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TriggerSource {
    LongPress,
    MiddleClick,
    AltRightClick,
    XButton1,
    XButton2,
    GlobalHotkey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SuppressionReason {
    FullscreenGame,
    PresentationMode,
    BusyNotificationState,
    BlacklistedApp,
}

const fn default_hold_ms() -> u32 {
    0
}
const fn default_prefetch_ms() -> u32 {
    140
}
const fn default_tolerance_dip() -> u32 {
    12
}
const fn default_capture_mode() -> InputCaptureMode {
    InputCaptureMode::HybridRawFirst
}
const fn default_xbutton_instant() -> Option<u16> {
    None
}
const fn default_true() -> bool {
    true
}
fn default_blacklist() -> Vec<String> {
    vec![
        "valorant.exe".to_owned(),
        "cs2.exe".to_owned(),
        "keepassxc.exe".to_owned(),
    ]
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InputConfig {
    #[serde(default = "default_hold_ms")]
    pub hold_ms: u32,
    #[serde(default = "default_prefetch_ms")]
    pub prefetch_ms: u32,
    #[serde(default = "default_tolerance_dip")]
    pub tolerance_dip: u32,
    #[serde(default = "default_capture_mode")]
    pub capture_mode: InputCaptureMode,
    #[serde(default)]
    pub middle_click: bool,
    #[serde(default)]
    pub middle_click_hold_ms: u32,
    #[serde(default)]
    pub alt_right_click: bool,
    #[serde(default)]
    pub suppress_alt_right_menu: bool,
    #[serde(default = "default_xbutton_instant")]
    pub xbutton_instant: Option<u16>,
    #[serde(default = "default_true")]
    pub force_hotkey_everywhere: bool,
    #[serde(default = "default_true")]
    pub hotkey_only_popup: bool,
    #[serde(default)]
    pub long_press_button: LongPressButtonMode,
    #[serde(default)]
    pub popup_hotkey: HotkeyBinding,
    #[serde(default = "default_true")]
    pub ocr_hotkey_enabled: bool,
    #[serde(default = "default_true")]
    pub quick_actions_hotkey_enabled: bool,
    #[serde(default = "default_true")]
    pub privacy_blur_hotkey_enabled: bool,
    #[serde(default = "default_true")]
    pub panic_lock_hotkey_enabled: bool,
    #[serde(default = "default_true")]
    pub queue_next_hotkey_enabled: bool,
    #[serde(default = "default_true")]
    pub quick_capture_hotkey_enabled: bool,
    #[serde(default = "default_true")]
    pub repeat_last_hotkey_enabled: bool,
    #[serde(default = "default_blacklist")]
    pub blacklist: Vec<String>,
}

impl Default for InputConfig {
    fn default() -> Self {
        Self {
            hold_ms: default_hold_ms(),
            prefetch_ms: default_prefetch_ms(),
            tolerance_dip: default_tolerance_dip(),
            capture_mode: default_capture_mode(),
            middle_click: false,
            middle_click_hold_ms: 0,
            alt_right_click: false,
            suppress_alt_right_menu: false,
            xbutton_instant: default_xbutton_instant(),
            force_hotkey_everywhere: default_true(),
            hotkey_only_popup: default_true(),
            long_press_button: LongPressButtonMode::default(),
            popup_hotkey: HotkeyBinding::default(),
            ocr_hotkey_enabled: true,
            quick_actions_hotkey_enabled: true,
            privacy_blur_hotkey_enabled: true,
            panic_lock_hotkey_enabled: true,
            queue_next_hotkey_enabled: true,
            quick_capture_hotkey_enabled: true,
            repeat_last_hotkey_enabled: true,
            blacklist: default_blacklist(),
        }
    }
}

impl InputConfig {
    /// Clamps and sanitizes untrusted UI/disk config so absurd parameters cannot break timers or bloat memory.
    #[must_use]
    pub fn validated(self) -> Self {
        let hold_ms = if self.hold_ms == 0 {
            0
        } else {
            self.hold_ms.clamp(150, 3_000)
        };
        let prefetch_ms = if hold_ms == 0 {
            0
        } else {
            self.prefetch_ms.min(hold_ms.saturating_sub(20))
        };
        let tolerance_dip = self.tolerance_dip.clamp(2, 64);
        let xbutton_instant = match self.xbutton_instant {
            Some(btn @ (1 | 2)) => Some(btn),
            _ => None,
        };
        let suppress_alt_right_menu = self.alt_right_click && self.suppress_alt_right_menu;
        let middle_click_hold_ms = if !self.middle_click || self.middle_click_hold_ms == 0 {
            0
        } else {
            self.middle_click_hold_ms.clamp(150, 1_500)
        };

        let mut seen = HashSet::new();
        let mut blacklist = Vec::new();
        for entry in self.blacklist {
            let trimmed: String = entry.trim().chars().take(128).collect();
            if trimmed.is_empty() {
                continue;
            }
            let lower = trimmed.to_ascii_lowercase();
            if seen.insert(lower) {
                blacklist.push(trimmed);
                if blacklist.len() >= 256 {
                    break;
                }
            }
        }

        Self {
            hold_ms,
            prefetch_ms,
            tolerance_dip,
            capture_mode: self.capture_mode,
            middle_click: self.middle_click,
            middle_click_hold_ms,
            alt_right_click: self.alt_right_click,
            suppress_alt_right_menu,
            xbutton_instant,
            force_hotkey_everywhere: self.force_hotkey_everywhere,
            hotkey_only_popup: self.hotkey_only_popup,
            long_press_button: self.long_press_button,
            popup_hotkey: self.popup_hotkey.sanitized(),
            ocr_hotkey_enabled: self.ocr_hotkey_enabled,
            quick_actions_hotkey_enabled: self.quick_actions_hotkey_enabled,
            privacy_blur_hotkey_enabled: self.privacy_blur_hotkey_enabled,
            panic_lock_hotkey_enabled: self.panic_lock_hotkey_enabled,
            queue_next_hotkey_enabled: self.queue_next_hotkey_enabled,
            quick_capture_hotkey_enabled: self.quick_capture_hotkey_enabled,
            repeat_last_hotkey_enabled: self.repeat_last_hotkey_enabled,
            blacklist,
        }
    }

    #[must_use]
    pub fn load_from_dir(data_dir: &Path) -> Self {
        let path = data_dir.join(INPUT_CONFIG_FILENAME);
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        match serde_json::from_str::<Self>(&raw) {
            Ok(parsed) => parsed.validated(),
            Err(err) => {
                tracing::warn!(error = %err, path = %path.display(), "Corrupt input_config.json; falling back to defaults");
                Self::default()
            }
        }
    }

    pub fn save_to_dir(&self, data_dir: &Path) -> PanomResult<()> {
        fs::create_dir_all(data_dir)?;
        let target = data_dir.join(INPUT_CONFIG_FILENAME);
        let tmp = data_dir.join(format!("{INPUT_CONFIG_FILENAME}.tmp"));
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| PanomError::Config(format!("InputConfig JSON hatası: {e}")))?;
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
pub struct TriggerRequest {
    pub x: i32,
    pub y: i32,
    pub dpi: u32,
    pub source: TriggerSource,
    pub pointer: InputPointerKind,
    pub pre_heated: bool,
    pub force_everywhere: bool,
    pub foreground_process: Option<String>,
    pub uipi_elevated: bool,
    pub suppressed_reason: Option<SuppressionReason>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrefetchEvent {
    pub x: i32,
    pub y: i32,
    pub dpi: u32,
    pub pointer: InputPointerKind,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputTelemetrySnapshot {
    pub capture_mode: InputCaptureMode,
    pub raw_input_active: bool,
    pub hook_active: bool,
    pub hook_suspended_for_app: bool,
    pub hotkey_alt_v_registered: bool,
    pub hotkey_popup_registered: bool,
    pub hotkey_quick_capture_registered: bool,
    pub hotkey_ctrl_shift_space_registered: bool,
    pub hotkey_privacy_blur_registered: bool,
    pub hotkey_panic_lock_registered: bool,
    pub hotkey_ocr_registered: bool,
    pub hotkey_quick_actions_registered: bool,
    pub quick_actions_feature_enabled: bool,
    pub hotkey_queue_next_registered: bool,
    pub hotkey_repeat_last_registered: bool,
    pub active_providers: Vec<&'static str>,
    pub latency: LatencySnapshot,
    pub recent_triggers: Vec<TriggerRequest>,
    pub prefetch_count: u64,
    pub config: InputConfig,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchmarkResult {
    pub iterations: u64,
    pub idle_iterations: u64,
    pub active_iterations: u64,
    pub idle_drop_avg_ns: u64,
    pub active_pipeline_avg_ns: u64,
    pub p99_upper_us: u64,
    pub max_ns: u64,
}

pub trait TriggerSink: Send + Sync {
    fn on_prefetch(&self, x: i32, y: i32, dpi: u32, pointer: InputPointerKind);
    fn on_trigger(&self, req: TriggerRequest);
    fn on_pointer_down(&self, _x: i32, _y: i32) {}
    fn on_foreground_changed(&self, _hwnd: isize) {}
    fn on_session_lock_or_suspend(&self) {}
    fn on_session_suspend_sync(&self) {
        self.on_session_lock_or_suspend();
    }
    fn on_ocr_snip_hotkey(&self) {}
    fn on_quick_actions_hotkey(&self, _x: i32, _y: i32) {}
    fn on_privacy_blur_hotkey(&self) {}
    fn on_panic_lock_hotkey(&self) {}
    fn on_queue_next_hotkey(&self) {}
    fn on_quick_capture_hotkey(&self) {}
    fn on_repeat_last_hotkey(&self) {}
    fn on_repeat_last_plain_hotkey(&self) {}
    fn on_quick_slot_hotkey(&self, _slot: usize) {}
    fn on_physical_pointer_abort(&self) {}
}

#[derive(Default)]
pub struct TriggerHistoryStore {
    triggers: Mutex<VecDeque<TriggerRequest>>,
    prefetch_count: std::sync::atomic::AtomicU64,
}

impl TriggerHistoryStore {
    pub fn record_prefetch(&self) {
        self.prefetch_count
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn record_trigger(&self, req: TriggerRequest) {
        if let Ok(mut guard) = self.triggers.lock() {
            if guard.len() >= MAX_RECENT_TRIGGERS {
                let _ = guard.pop_back();
            }
            guard.push_front(req);
        }
    }

    pub fn clear(&self) {
        self.prefetch_count
            .store(0, std::sync::atomic::Ordering::Relaxed);
        if let Ok(mut guard) = self.triggers.lock() {
            guard.clear();
        }
    }

    #[must_use]
    pub fn snapshot(&self) -> (u64, Vec<TriggerRequest>) {
        let p = self
            .prefetch_count
            .load(std::sync::atomic::Ordering::Relaxed);
        let list = self
            .triggers
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default();
        (p, list)
    }
}

pub struct InputEngine {
    backend: Option<Win32Engine>,
    config: Mutex<InputConfig>,
    data_dir: PathBuf,
    history: Arc<TriggerHistoryStore>,
}

impl InputEngine {
    #[must_use]
    pub fn empty_telemetry(history: &TriggerHistoryStore) -> InputTelemetrySnapshot {
        let cfg = InputConfig::default();
        let pipeline = TriggerPipeline::default_providers();
        let active_providers = pipeline.active_ids(&cfg);
        let (prefetch_count, recent_triggers) = history.snapshot();
        InputTelemetrySnapshot {
            capture_mode: cfg.capture_mode,
            raw_input_active: false,
            hook_active: false,
            hook_suspended_for_app: false,
            hotkey_alt_v_registered: false,
            hotkey_popup_registered: false,
            hotkey_quick_capture_registered: false,
            hotkey_ctrl_shift_space_registered: false,
            hotkey_privacy_blur_registered: false,
            hotkey_panic_lock_registered: false,
            hotkey_ocr_registered: false,
            hotkey_quick_actions_registered: false,
            quick_actions_feature_enabled: true,
            hotkey_queue_next_registered: false,
            hotkey_repeat_last_registered: false,
            active_providers,
            latency: self::latency::LatencySnapshot {
                events_accepted: 0,
                idle_moves_dropped: 0,
                ring_overflows: 0,
                hook_reinstalls: 0,
                power_resumes: 0,
                last_ns: 0,
                avg_ns: 0,
                max_ns: 0,
                p99_upper_us: 0,
                over_1ms_count: 0,
            },
            recent_triggers,
            prefetch_count,
            config: cfg,
        }
    }

    #[must_use]
    pub fn start(
        cfg: InputConfig,
        data_dir: PathBuf,
        history: Arc<TriggerHistoryStore>,
        sink: Arc<dyn TriggerSink>,
    ) -> Self {
        let clean_cfg = cfg.validated();
        let backend = Win32Engine::start(&clean_cfg, sink);
        Self {
            backend,
            config: Mutex::new(clean_cfg),
            data_dir,
            history,
        }
    }

    pub fn update_config(&self, cfg: InputConfig) -> PanomResult<InputConfig> {
        let clean_cfg = cfg.validated();
        clean_cfg.save_to_dir(&self.data_dir)?;
        if let Ok(mut guard) = self.config.lock() {
            *guard = clean_cfg.clone();
        }
        if let Some(ref b) = self.backend {
            b.update_config(clean_cfg.clone());
        }
        Ok(clean_cfg)
    }

    pub fn reset_telemetry(&self) {
        self.history.clear();
        if let Some(ref b) = self.backend {
            b.reset_telemetry();
        }
    }

    pub fn set_quick_actions_hotkey_enabled(&self, enabled: bool) {
        if let Some(ref b) = self.backend {
            b.set_quick_actions_hotkey_enabled(enabled);
        }
    }

    pub fn disarm_release_guard(&self) {
        if let Some(ref b) = self.backend {
            b.disarm_release_guard();
        }
    }

    #[must_use]
    pub fn is_blacklisted(&self, process_name: &str) -> bool {
        let lower = process_name.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return false;
        }
        self.config
            .lock()
            .is_ok_and(|g| g.blacklist.iter().any(|b| b.eq_ignore_ascii_case(&lower)))
    }

    #[must_use]
    pub fn telemetry(&self) -> InputTelemetrySnapshot {
        let cfg = self.config.lock().map(|g| g.clone()).unwrap_or_default();
        let pipeline = TriggerPipeline::default_providers();
        let active_providers = pipeline.active_ids(&cfg);
        let status = self.backend.as_ref().map(Win32Engine::status);
        let (prefetch_count, recent_triggers) = self.history.snapshot();

        match status {
            Some(st) => InputTelemetrySnapshot {
                capture_mode: cfg.capture_mode,
                raw_input_active: st.raw_input_active,
                hook_active: st.hook_active,
                hook_suspended_for_app: st.hook_suspended_for_app,
                hotkey_alt_v_registered: st.hotkey_alt_v_registered,
                hotkey_popup_registered: st.hotkey_alt_v_registered,
                hotkey_quick_capture_registered: st.hotkey_quick_capture_registered,
                hotkey_ctrl_shift_space_registered: st.hotkey_ctrl_shift_space_registered,
                hotkey_privacy_blur_registered: st.hotkey_privacy_blur_registered,
                hotkey_panic_lock_registered: st.hotkey_panic_lock_registered,
                hotkey_ocr_registered: st.hotkey_ocr_registered,
                hotkey_quick_actions_registered: st.hotkey_quick_actions_registered,
                quick_actions_feature_enabled: st.quick_actions_feature_enabled,
                hotkey_queue_next_registered: st.hotkey_queue_next_registered,
                hotkey_repeat_last_registered: st.hotkey_repeat_last_registered,
                active_providers,
                latency: st.latency,
                recent_triggers,
                prefetch_count,
                config: cfg,
            },
            None => InputTelemetrySnapshot {
                capture_mode: cfg.capture_mode,
                raw_input_active: false,
                hook_active: false,
                hook_suspended_for_app: false,
                hotkey_alt_v_registered: false,
                hotkey_popup_registered: false,
                hotkey_quick_capture_registered: false,
                hotkey_ctrl_shift_space_registered: false,
                hotkey_privacy_blur_registered: false,
                hotkey_panic_lock_registered: false,
                hotkey_ocr_registered: false,
                hotkey_quick_actions_registered: false,
                quick_actions_feature_enabled: true,
                hotkey_queue_next_registered: false,
                hotkey_repeat_last_registered: false,
                active_providers,
                latency: self::latency::LatencySnapshot {
                    events_accepted: 0,
                    idle_moves_dropped: 0,
                    ring_overflows: 0,
                    hook_reinstalls: 0,
                    power_resumes: 0,
                    last_ns: 0,
                    avg_ns: 0,
                    max_ns: 0,
                    p99_upper_us: 0,
                    over_1ms_count: 0,
                },
                recent_triggers,
                prefetch_count,
                config: cfg,
            },
        }
    }

    #[must_use]
    pub fn benchmark_100k() -> BenchmarkResult {
        run_100k_benchmark(50_000, 50_000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_config_validation_clamps_bounds_and_preserves_zero_hold() {
        let raw = InputConfig {
            hold_ms: 0,
            prefetch_ms: 200,
            tolerance_dip: 99_999,
            capture_mode: InputCaptureMode::RawInputOnly,
            middle_click: false,
            middle_click_hold_ms: 400,
            alt_right_click: false,
            suppress_alt_right_menu: true,
            xbutton_instant: Some(99),
            force_hotkey_everywhere: true,
            long_press_button: LongPressButtonMode::Both,
            popup_hotkey: HotkeyBinding::default(),
            blacklist: vec![
                " notepad.exe ".to_owned(),
                String::new(),
                "NOTEPAD.EXE".to_owned(),
            ],
            ..InputConfig::default()
        };
        let clean = raw.validated();
        assert_eq!(clean.hold_ms, 0);
        assert_eq!(clean.prefetch_ms, 0);
        assert_eq!(clean.tolerance_dip, 64);
        assert_eq!(clean.middle_click_hold_ms, 0);
        assert!(!clean.suppress_alt_right_menu);
        assert_eq!(clean.xbutton_instant, None);
        assert_eq!(clean.blacklist, vec!["notepad.exe".to_owned()]);

        let clamped = InputConfig {
            hold_ms: 999_999,
            prefetch_ms: 5_000,
            tolerance_dip: 0,
            middle_click: true,
            middle_click_hold_ms: 9_000,
            xbutton_instant: Some(2),
            ..InputConfig::default()
        }
        .validated();
        assert_eq!(clamped.hold_ms, 3_000);
        assert_eq!(clamped.prefetch_ms, 2_980);
        assert_eq!(clamped.tolerance_dip, 2);
        assert_eq!(clamped.middle_click_hold_ms, 1_500);
        assert_eq!(clamped.xbutton_instant, Some(2));

        let min_middle = InputConfig {
            middle_click: true,
            middle_click_hold_ms: 50,
            ..InputConfig::default()
        }
        .validated();
        assert_eq!(min_middle.middle_click_hold_ms, 150);

        let zero_middle = InputConfig {
            middle_click: true,
            middle_click_hold_ms: 0,
            ..InputConfig::default()
        }
        .validated();
        assert_eq!(zero_middle.middle_click_hold_ms, 0);
    }

    #[test]
    fn input_config_saves_loads_and_recovers_from_corrupt_json() {
        let tmp = std::env::temp_dir().join(format!("panom_cfg_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).expect("create temp cfg dir");

        let cfg = InputConfig {
            hold_ms: 380,
            capture_mode: InputCaptureMode::RawInputOnly,
            xbutton_instant: Some(2),
            ..InputConfig::default()
        };
        cfg.save_to_dir(&tmp).expect("save config");

        let loaded = InputConfig::load_from_dir(&tmp);
        assert_eq!(loaded.hold_ms, 380);
        assert_eq!(loaded.capture_mode, InputCaptureMode::RawInputOnly);
        assert_eq!(loaded.xbutton_instant, Some(2));

        // Corrupt JSON gracefully falls back to defaults
        fs::write(tmp.join(INPUT_CONFIG_FILENAME), "{bad-json").expect("write corrupt");
        let recovered = InputConfig::load_from_dir(&tmp);
        assert_eq!(recovered, InputConfig::default());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn legacy_input_config_without_hotkey_only_defaults_to_strict_hotkey_only() {
        let legacy_json = r#"{"holdMs":360,"xbuttonInstant":1,"longPressButton":"both"}"#;
        let parsed: InputConfig =
            serde_json::from_str(legacy_json).expect("deserialize legacy input_config.json");
        assert!(parsed.hotkey_only_popup);
        let validated = parsed.validated();
        assert!(validated.hotkey_only_popup);
    }

    #[test]
    fn hotkey_binding_blocks_forbidden_os_shortcuts_and_accepts_safe_combos() {
        for forbidden_key in ["c", "V", "x", "A", "z", "S"] {
            let b = HotkeyBinding {
                ctrl: true,
                alt: false,
                shift: false,
                key: forbidden_key.to_owned(),
            };
            assert!(b.is_forbidden_os_shortcut(), "should block Ctrl+{forbidden_key}");
            assert!(b.to_win32_mod_vk().is_none());
            // Sanitized falls back to Alt+V
            let safe = b.sanitized();
            assert_eq!(safe, HotkeyBinding::default());
        }

        let alt_v = HotkeyBinding::default();
        assert!(!alt_v.is_forbidden_os_shortcut());
        assert_eq!(alt_v.display_label(), "Alt+V");
        assert!(alt_v.to_win32_mod_vk().is_some());

        let ctrl_shift_space = HotkeyBinding {
            ctrl: true,
            alt: false,
            shift: true,
            key: "space".to_owned(),
        };
        assert!(!ctrl_shift_space.is_forbidden_os_shortcut());
        assert_eq!(ctrl_shift_space.sanitized().display_label(), "Ctrl+Shift+Space");
    }
}
