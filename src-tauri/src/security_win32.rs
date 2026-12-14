use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::{PanomError, PanomResult};
use crate::storage::hello_crypto::HelloHardwareInfo;

pub const SECURITY_CONFIG_FILENAME: &str = "security.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShieldMode {
    #[default]
    Always,
    WhenVaultOrSecret,
    AutoMeeting,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HelloReauthPolicy {
    Always,
    Per30Mins,
    #[default]
    Session,
}

fn default_true() -> bool {
    true
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SecurityConfig {
    pub shield_mode: ShieldMode,
    #[serde(default = "default_true")]
    pub hide_locked_counts_when_locked: bool,
    pub start_popup_blurred: bool,
    #[serde(default = "default_true")]
    pub use_system_idle_lock: bool,
    pub hello_enabled: bool,
    pub hello_reauth_policy: HelloReauthPolicy,
    #[serde(default)]
    pub panic_clear_win_history: bool,
    #[serde(default)]
    pub auto_lock_vault_on_meeting: bool,
}

impl Default for SecurityConfig {
    fn default() -> Self {
        Self {
            shield_mode: ShieldMode::WhenVaultOrSecret,
            hide_locked_counts_when_locked: true,
            start_popup_blurred: false,
            use_system_idle_lock: true,
            hello_enabled: false,
            hello_reauth_policy: HelloReauthPolicy::Session,
            panic_clear_win_history: false,
            auto_lock_vault_on_meeting: false,
        }
    }
}

impl SecurityConfig {
    #[must_use]
    pub const fn validated(self) -> Self {
        self
    }

    #[must_use]
    pub fn load_from_dir(config_dir: &Path) -> Self {
        let path = config_dir.join(SECURITY_CONFIG_FILENAME);
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str::<Self>(&raw).map_or_else(|_| Self::default(), Self::validated)
    }

    pub fn save_to_dir(&self, config_dir: &Path) -> PanomResult<()> {
        fs::create_dir_all(config_dir).map_err(PanomError::Io)?;
        let path = config_dir.join(SECURITY_CONFIG_FILENAME);
        let tmp = config_dir.join(format!(
            "{SECURITY_CONFIG_FILENAME}.{}.tmp",
            uuid::Uuid::now_v7().simple()
        ));
        let json = serde_json::to_string_pretty(&self.clone().validated())
            .map_err(|e| PanomError::Config(format!("Güvenlik ayarı serileştirme hatası: {e}")))?;
        fs::write(&tmp, json).map_err(PanomError::Io)?;
        if fs::rename(&tmp, &path).is_err() {
            let _ = fs::remove_file(&path);
            fs::rename(&tmp, &path).map_err(|e| {
                let _ = fs::remove_file(&tmp);
                PanomError::Io(e)
            })?;
        }
        Ok(())
    }
}

/// Lock-free runtime state for `Alt+B` Privacy Blur ("Shoulder-Surf Shield").
#[derive(Default)]
pub struct PrivacyBlurState {
    pub active: AtomicBool,
}

impl PrivacyBlurState {
    pub fn set(&self, v: bool) -> bool {
        self.active.swap(v, Ordering::AcqRel)
    }

    pub fn toggle(&self) -> bool {
        let prev = self.active.fetch_xor(true, Ordering::AcqRel);
        !prev
    }

    #[must_use]
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultProtectionCounts {
    pub locked_folders: usize,
    pub locked_notes: usize,
    pub locked_blocks: usize,
    pub locked_clips: usize,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityStateSnapshot {
    pub config: SecurityConfig,
    pub privacy_blur_active: bool,
    pub shield_effective_active: bool,
    pub shield_os_applied_ok: bool,
    pub monitor_fallback_used: bool,
    pub windows_build: u32,
    pub active_meeting_apps: Vec<String>,
    pub system_idle_secs: u64,
    pub hello_hardware: HelloHardwareInfo,
    pub hello_configured_backing: Option<String>,
    pub hello_ui_policy_enforced: bool,
    pub hotkey_privacy_blur_registered: bool,
    pub hotkey_panic_lock_registered: bool,
    pub last_hello_verified_age_secs: Option<u64>,
    pub protection_counts: VaultProtectionCounts,
}

/// Reads Windows system-wide keyboard/mouse idle time via Win32 `GetLastInputInfo`.
/// Zero background threads and zero polling overhead (~1 µs per call). Returns `None` if unavailable.
#[must_use]
pub fn system_idle_duration() -> Option<Duration> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::System::SystemInformation::GetTickCount;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

        #[allow(unsafe_code)]
        unsafe {
            let mut lii = LASTINPUTINFO {
                cbSize: u32::try_from(std::mem::size_of::<LASTINPUTINFO>()).unwrap_or(8),
                dwTime: 0,
            };
            if GetLastInputInfo(&raw mut lii) != 0 {
                let now_ticks = GetTickCount();
                let elapsed_ms = now_ticks.wrapping_sub(lii.dwTime);
                return Some(Duration::from_millis(u64::from(elapsed_ms)));
            }
        }
        None
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

const ALWAYS_CAPTURE_PROCESSES: &[&str] = &[
    "obs64.exe",
    "obs32.exe",
    "obs.exe",
    "streamlabs obs.exe",
    "loom.exe",
    "camtasia.exe",
    "camtasiastudio.exe",
    "sharex.exe",
    "snippingtool.exe",
    "screenclippinghost.exe",
    "anydesk.exe",
    "teamviewer.exe",
    "mstsc.exe",
    "quickassist.exe",
    "rustdesk.exe",
    "gamebar.exe",
    "webexmta.exe",
    "ciscowebexstart.exe",
];

const VISIBLE_WINDOW_MEETING_PROCESSES: &[&str] = &[
    "zoom.exe",
    "teams.exe",
    "ms-teams.exe",
    "discord.exe",
    "slack.exe",
    "ptoneclk.exe",
];

const BROWSER_PROCESSES: &[&str] = &[
    "chrome.exe",
    "msedge.exe",
    "firefox.exe",
    "brave.exe",
    "opera.exe",
    "vivaldi.exe",
    "arc.exe",
];

#[must_use]
pub fn is_known_meeting_process(name: &str) -> bool {
    let base = name
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(name)
        .trim()
        .to_ascii_lowercase();
    ALWAYS_CAPTURE_PROCESSES.contains(&base.as_str())
        || VISIBLE_WINDOW_MEETING_PROCESSES.contains(&base.as_str())
}

#[cfg(target_os = "windows")]
struct VisibleMeetingScanState {
    pid_to_exe: std::collections::HashMap<u32, String>,
    active_hits: Vec<String>,
    seen: std::collections::HashSet<String>,
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
unsafe extern "system" fn enum_visible_meeting_cb(
    hwnd: windows_sys::Win32::Foundation::HWND,
    lparam: windows_sys::Win32::Foundation::LPARAM,
) -> i32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    };
    if unsafe { IsWindowVisible(hwnd) } == 0 || unsafe { IsIconic(hwnd) } != 0 {
        return 1;
    }
    let mut pid = 0_u32;
    unsafe { GetWindowThreadProcessId(hwnd, &raw mut pid) };
    let state = unsafe { &mut *(lparam as *mut VisibleMeetingScanState) };
    let Some(exe) = state.pid_to_exe.get(&pid).cloned() else {
        return 1;
    };
    if VISIBLE_WINDOW_MEETING_PROCESSES.contains(&exe.as_str()) {
        if state.seen.insert(exe.clone()) {
            state.active_hits.push(exe);
        }
        return 1;
    }
    if BROWSER_PROCESSES.contains(&exe.as_str()) {
        let len = unsafe { GetWindowTextLengthW(hwnd) };
        if len > 0 {
            let mut buf = vec![0_u16; usize::try_from(len).unwrap_or(0) + 1];
            let got = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), len + 1) };
            if got > 0 {
                let title = String::from_utf16_lossy(
                    &buf[..usize::try_from(got).unwrap_or(0)],
                )
                .to_ascii_lowercase();
                let label = if title.contains("google meet") || title.contains("meet - ") {
                    Some(format!("{exe} (Meet)"))
                } else if title.contains("zoom meeting") || title.contains("zoom webinar") {
                    Some(format!("{exe} (Zoom)"))
                } else if title.contains("microsoft teams") {
                    Some(format!("{exe} (Teams)"))
                } else {
                    None
                };
                if let Some(hit) = label
                    && state.seen.insert(hit.clone())
                {
                    state.active_hits.push(hit);
                }
            }
        }
    }
    1
}

/// Scans running processes ONCE (only while a Panom window is open/evaluated; 0% idle background CPU)
/// to detect screen-sharing / conference apps for `ShieldMode::AutoMeeting`.
#[must_use]
pub fn detect_running_meeting_apps() -> Vec<String> {
    #[cfg(target_os = "windows")]
    {
        use std::collections::{HashMap, HashSet};
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE, LPARAM};
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::EnumWindows;

        let mut found = Vec::new();
        #[allow(unsafe_code)]
        unsafe {
            let mut scan = VisibleMeetingScanState {
                pid_to_exe: HashMap::new(),
                active_hits: Vec::new(),
                seen: HashSet::new(),
            };
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE || snap.is_null() {
                return found;
            }
            let mut pe = std::mem::zeroed::<PROCESSENTRY32W>();
            pe.dwSize = u32::try_from(std::mem::size_of::<PROCESSENTRY32W>()).unwrap_or(568);
            if Process32FirstW(snap, &raw mut pe) != 0 {
                loop {
                    let end = pe
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(pe.szExeFile.len());
                    let exe = String::from_utf16_lossy(&pe.szExeFile[..end])
                        .trim()
                        .to_ascii_lowercase();
                    if ALWAYS_CAPTURE_PROCESSES.contains(&exe.as_str()) {
                        if scan.seen.insert(exe.clone()) {
                            scan.active_hits.push(exe);
                        }
                    } else if VISIBLE_WINDOW_MEETING_PROCESSES.contains(&exe.as_str())
                        || BROWSER_PROCESSES.contains(&exe.as_str())
                    {
                        scan.pid_to_exe.insert(pe.th32ProcessID, exe);
                    }
                    if Process32NextW(snap, &raw mut pe) == 0 {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
            if !scan.pid_to_exe.is_empty() {
                let _ = EnumWindows(Some(enum_visible_meeting_cb), (&raw mut scan) as LPARAM);
            }
            found = scan.active_hits;
        }
        found
    }
    #[cfg(not(target_os = "windows"))]
    {
        Vec::new()
    }
}

/// Computes whether a Panom window should currently enable `WDA_EXCLUDEFROMCAPTURE`
/// under `SecurityConfig` and runtime vault/meeting state.
#[must_use]
pub fn should_enable_window_shield(
    mode: ShieldMode,
    vault_unlocked: bool,
    has_sensitive_visible: bool,
    meeting_apps_running: bool,
) -> bool {
    match mode {
        ShieldMode::Always => true,
        ShieldMode::WhenVaultOrSecret => vault_unlocked || has_sensitive_visible,
        ShieldMode::AutoMeeting => meeting_apps_running || vault_unlocked,
        ShieldMode::Off => false,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;
    use crate::win32_backdrop::effective_capture_affinity_for_build;

    #[test]
    fn security_config_persists_clamps_and_recovers_corrupt_json() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("panom_sec_cfg_{stamp}"));
        let cfg = SecurityConfig {
            shield_mode: ShieldMode::AutoMeeting,
            hide_locked_counts_when_locked: false,
            start_popup_blurred: true,
            use_system_idle_lock: true,
            hello_enabled: true,
            hello_reauth_policy: HelloReauthPolicy::Always,
            panic_clear_win_history: true,
            auto_lock_vault_on_meeting: true,
        };
        cfg.save_to_dir(&dir).expect("save security config");
        let loaded = SecurityConfig::load_from_dir(&dir);
        assert_eq!(loaded, cfg);

        fs::write(dir.join(SECURITY_CONFIG_FILENAME), "{invalid-json").expect("write corrupt");
        assert_eq!(SecurityConfig::load_from_dir(&dir), SecurityConfig::default());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn meeting_radar_shield_policies_and_build_fallback_work() {
        assert!(is_known_meeting_process("obs64.exe"));
        assert!(is_known_meeting_process("C:\\Users\\x\\AppData\\Local\\Discord\\Discord.exe"));
        assert!(!is_known_meeting_process("notepad.exe"));

        assert!(should_enable_window_shield(ShieldMode::Always, false, false, false));
        assert!(!should_enable_window_shield(ShieldMode::WhenVaultOrSecret, false, false, true));
        assert!(should_enable_window_shield(ShieldMode::WhenVaultOrSecret, true, false, false));
        assert!(should_enable_window_shield(ShieldMode::WhenVaultOrSecret, false, true, false));
        assert!(should_enable_window_shield(ShieldMode::AutoMeeting, false, false, true));
        assert!(!should_enable_window_shield(ShieldMode::AutoMeeting, false, false, false));
        assert!(!should_enable_window_shield(ShieldMode::Off, true, true, true));

        assert_eq!(effective_capture_affinity_for_build(true, 26100), (0x11, false));
        assert_eq!(effective_capture_affinity_for_build(true, 18363), (0x01, true));
        assert_eq!(effective_capture_affinity_for_build(false, 18363), (0, false));

        // Verify GetLastInputInfo + process scan do not panic
        let _ = system_idle_duration();
        let _ = detect_running_meeting_apps();

        let blur = PrivacyBlurState::default();
        assert!(!blur.is_active());
        assert!(blur.toggle());
        assert!(blur.is_active());
        assert!(!blur.toggle());
        assert!(!blur.is_active());
    }
}
