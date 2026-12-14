use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

#[cfg(target_os = "windows")]
use std::ffi::OsStr;
#[cfg(target_os = "windows")]
use std::os::windows::ffi::OsStrExt;

/// Visual state reflected on the 32x32 RGBA system tray icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayBadgeState {
    Active,
    VaultUnlocked,
    PrivacyBlur,
    Paused,
    SyncConnected,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedLaunchFlags {
    pub minimized: bool,
    pub show_studio: bool,
    pub show_popup: bool,
    pub disable_gpu: bool,
}

/// Parses process arguments deterministically (including `--minimized` silent tray startup).
#[must_use]
pub fn parse_launch_flags<I, S>(args: I) -> ParsedLaunchFlags
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut minimized = false;
    let mut show_studio = false;
    let mut show_popup = false;
    let mut disable_gpu = false;

    for arg in args {
        match arg.as_ref().trim() {
            "--minimized" | "--tray" => minimized = true,
            "--show-studio" => show_studio = true,
            "--show-popup" => show_popup = true,
            "--safe-mode" | "--disable-gpu" => disable_gpu = true,
            _ => {}
        }
    }

    if !minimized && !show_popup {
        show_studio = true;
    }

    if minimized {
        show_studio = false;
        show_popup = false;
    }

    ParsedLaunchFlags {
        minimized,
        show_studio,
        show_popup,
        disable_gpu,
    }
}

/// Formats the `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` command string with `--minimized`.
#[must_use]
pub fn format_autostart_command(exe_path: &str) -> String {
    let trimmed = exe_path.trim().trim_matches('"');
    format!("\"{trimmed}\" --minimized")
}

/// Composites a 32x32 RGBA status badge onto the bottom-right corner of the tray icon in RAM (0 disk I/O).
#[must_use]
pub fn composite_tray_icon_rgba(base_rgba: &[u8], width: u32, height: u32, state: TrayBadgeState) -> Vec<u8> {
    let expected = (width as usize).saturating_mul(height as usize).saturating_mul(4);
    let mut out = if base_rgba.len() == expected && expected > 0 {
        base_rgba.to_vec()
    } else {
        vec![0u8; 32 * 32 * 4]
    };
    let w = if base_rgba.len() == expected && width > 0 { width } else { 32 };
    let h = if base_rgba.len() == expected && height > 0 { height } else { 32 };

    if state == TrayBadgeState::Paused {
        for px in out.as_chunks_mut::<4>().0 {
            let lum = u16::midpoint(u16::from(px[0]), u16::midpoint(u16::from(px[1]), u16::from(px[2])));
            let gray = u8::try_from(lum).unwrap_or(140);
            px[0] = gray;
            px[1] = gray;
            px[2] = gray;
            px[3] = (px[3] / 4).saturating_mul(3);
        }
    }

    let badge_color: Option<[u8; 4]> = match state {
        TrayBadgeState::Active => None,
        TrayBadgeState::VaultUnlocked => Some([34, 197, 94, 255]),
        TrayBadgeState::PrivacyBlur => Some([168, 85, 247, 255]),
        TrayBadgeState::Paused => Some([245, 158, 11, 255]),
        TrayBadgeState::SyncConnected => Some([59, 130, 246, 255]),
    };

    if let Some([br, bg, bb, ba]) = badge_color {
        let cx = i32::try_from(w).unwrap_or(32) - 7;
        let cy = i32::try_from(h).unwrap_or(32) - 7;
        let radius_outer_sq = 36_i32;
        let radius_inner_sq = 20_i32;

        for y in 0..i32::try_from(h).unwrap_or(32) {
            for x in 0..i32::try_from(w).unwrap_or(32) {
                let dx = x - cx;
                let dy = y - cy;
                let dist_sq = dx * dx + dy * dy;
                if dist_sq <= radius_outer_sq {
                    let idx = (usize::try_from(y).unwrap_or(0) * usize::try_from(w).unwrap_or(32)
                        + usize::try_from(x).unwrap_or(0))
                        * 4;
                    if idx + 3 < out.len() {
                        if dist_sq <= radius_inner_sq {
                            out[idx] = br;
                            out[idx + 1] = bg;
                            out[idx + 2] = bb;
                            out[idx + 3] = ba;
                        } else {
                            out[idx] = 18;
                            out[idx + 1] = 22;
                            out[idx + 2] = 30;
                            out[idx + 3] = 245;
                        }
                    }
                }
            }
        }
    }

    out
}

#[cfg(target_os = "windows")]
fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(target_os = "windows")]
const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
#[cfg(target_os = "windows")]
const STARTUP_APPROVED_SUBKEY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";
#[cfg(target_os = "windows")]
const RUN_VALUE_NAME: &str = "PanomWindows";

/// Reads `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\PanomWindows` and `StartupApproved\Run` without extra crates.
#[must_use]
pub fn is_windows_autostart_enabled() -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::FreeLibrary;
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};

        type RegOpenKeyExWFn = unsafe extern "system" fn(
            isize,
            *const u16,
            u32,
            u32,
            *mut isize,
        ) -> i32;
        type RegQueryValueExWFn = unsafe extern "system" fn(
            isize,
            *const u16,
            *const u32,
            *mut u32,
            *mut u8,
            *mut u32,
        ) -> i32;
        type RegCloseKeyFn = unsafe extern "system" fn(isize) -> i32;

        const HKEY_CURRENT_USER: isize = -0x7FFF_FFFF_isize; // 0x80000001
        const KEY_READ: u32 = 0x0002_0019;

        #[allow(unsafe_code)]
        unsafe {
            let hmod = LoadLibraryA(c"advapi32.dll".as_ptr().cast());
            if hmod.is_null() {
                return false;
            }
            let (Some(p_open), Some(p_query), Some(p_close)) = (
                GetProcAddress(hmod, c"RegOpenKeyExW".as_ptr().cast()),
                GetProcAddress(hmod, c"RegQueryValueExW".as_ptr().cast()),
                GetProcAddress(hmod, c"RegCloseKey".as_ptr().cast()),
            ) else {
                let _ = FreeLibrary(hmod);
                return false;
            };
            let reg_open: RegOpenKeyExWFn = std::mem::transmute(p_open);
            let reg_query: RegQueryValueExWFn = std::mem::transmute(p_query);
            let reg_close: RegCloseKeyFn = std::mem::transmute(p_close);

            let subkey = to_wide_null(RUN_SUBKEY);
            let val_name = to_wide_null(RUN_VALUE_NAME);
            let mut hkey: isize = 0;
            if reg_open(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &raw mut hkey) != 0 {
                let _ = FreeLibrary(hmod);
                return false;
            }
            let mut size: u32 = 0;
            let rc = reg_query(
                hkey,
                val_name.as_ptr(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &raw mut size,
            );
            let _ = reg_close(hkey);
            if rc != 0 || size == 0 {
                let _ = FreeLibrary(hmod);
                return false;
            }

            // Also verify Task Manager StartupApproved\Run state when present (byte 0: 0x02/0x06 enabled, 0x03 disabled).
            let approved_subkey = to_wide_null(STARTUP_APPROVED_SUBKEY);
            let mut hkey_app: isize = 0;
            let mut enabled = true;
            if reg_open(
                HKEY_CURRENT_USER,
                approved_subkey.as_ptr(),
                0,
                KEY_READ,
                &raw mut hkey_app,
            ) == 0
            {
                let mut buf = [0u8; 16];
                let mut buf_len = u32::try_from(buf.len()).unwrap_or(16);
                if reg_query(
                    hkey_app,
                    val_name.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    buf.as_mut_ptr(),
                    &raw mut buf_len,
                ) == 0
                    && buf_len > 0
                {
                    enabled = matches!(buf[0], 0x02 | 0x06);
                }
                let _ = reg_close(hkey_app);
            }
            let _ = FreeLibrary(hmod);
            enabled
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

pub fn set_windows_autostart(enabled: bool) -> Result<(), String> {
    if cfg!(test) {
        return Ok(());
    }
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::FreeLibrary;
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};

        type RegOpenKeyExWFn = unsafe extern "system" fn(
            isize,
            *const u16,
            u32,
            u32,
            *mut isize,
        ) -> i32;
        type RegSetValueExWFn = unsafe extern "system" fn(
            isize,
            *const u16,
            u32,
            u32,
            *const u8,
            u32,
        ) -> i32;
        type RegDeleteValueWFn = unsafe extern "system" fn(isize, *const u16) -> i32;
        type RegCloseKeyFn = unsafe extern "system" fn(isize) -> i32;

        const HKEY_CURRENT_USER: isize = -0x7FFF_FFFF_isize; // 0x80000001
        const KEY_SET_VALUE: u32 = 0x0002;
        const REG_SZ: u32 = 1;

        let exe_path = std::env::current_exe()
            .map_err(|e| format!("EXE yolu alınamadı: {e}"))?
            .to_string_lossy()
            .into_owned();
        let cmd = format_autostart_command(&exe_path);
        let cmd_wide = to_wide_null(&cmd);
        let subkey = to_wide_null(RUN_SUBKEY);
        let val_name = to_wide_null(RUN_VALUE_NAME);

        #[allow(unsafe_code)]
        unsafe {
            let hmod = LoadLibraryA(c"advapi32.dll".as_ptr().cast());
            if hmod.is_null() {
                return Err("advapi32.dll yüklenemedi".to_owned());
            }
            let (Some(p_open), Some(p_set), Some(p_del), Some(p_close)) = (
                GetProcAddress(hmod, c"RegOpenKeyExW".as_ptr().cast()),
                GetProcAddress(hmod, c"RegSetValueExW".as_ptr().cast()),
                GetProcAddress(hmod, c"RegDeleteValueW".as_ptr().cast()),
                GetProcAddress(hmod, c"RegCloseKey".as_ptr().cast()),
            ) else {
                let _ = FreeLibrary(hmod);
                return Err("Registry API sembolleri bulunamadı".to_owned());
            };
            let reg_open: RegOpenKeyExWFn = std::mem::transmute(p_open);
            let reg_set: RegSetValueExWFn = std::mem::transmute(p_set);
            let reg_del: RegDeleteValueWFn = std::mem::transmute(p_del);
            let reg_close: RegCloseKeyFn = std::mem::transmute(p_close);

            let mut hkey: isize = 0;
            let rc_open = reg_open(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                KEY_SET_VALUE,
                &raw mut hkey,
            );
            if rc_open != 0 {
                let _ = FreeLibrary(hmod);
                return Err(format!("Registry Run anahtarı açılamadı (kod={rc_open})"));
            }
            let rc = if enabled {
                let byte_len = u32::try_from(cmd_wide.len().saturating_mul(2)).unwrap_or(0);
                reg_set(
                    hkey,
                    val_name.as_ptr(),
                    0,
                    REG_SZ,
                    cmd_wide.as_ptr().cast(),
                    byte_len,
                )
            } else {
                let d = reg_del(hkey, val_name.as_ptr());
                if d == 2 { 0 } else { d }
            };
            let _ = reg_close(hkey);
            let _ = FreeLibrary(hmod);
            if rc != 0 {
                return Err(format!("Otomatik başlangıç kaydı güncellenemedi (kod={rc})"));
            }
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = enabled;
        Ok(())
    }
}

static TASKBAR_WATCHER_STARTED: OnceLock<()> = OnceLock::new();

/// Trims unused working-set pages back to Windows when popup/WebView enters low-RAM suspend.
pub fn trim_process_working_set() {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::FreeLibrary;
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};
        use windows_sys::Win32::System::Threading::GetCurrentProcess;

        type SetProcessWorkingSetSizeExFn =
            unsafe extern "system" fn(isize, usize, usize, u32) -> i32;

        #[allow(unsafe_code)]
        unsafe {
            let hmod = LoadLibraryA(c"kernel32.dll".as_ptr().cast());
            if !hmod.is_null() {
                if let Some(p_trim) =
                    GetProcAddress(hmod, c"SetProcessWorkingSetSizeEx".as_ptr().cast())
                {
                    let trim_fn: SetProcessWorkingSetSizeExFn = std::mem::transmute(p_trim);
                    let proc_h = GetCurrentProcess();
                    if trim_fn(proc_h as isize, usize::MAX, usize::MAX, 0) == 0 {
                        tracing::warn!("SetProcessWorkingSetSizeEx working-set trim returned 0");
                    }
                }
                let _ = FreeLibrary(hmod);
            }
        }
    }
}

/// Queries current process `(working_set_mb, private_mb)` via `K32GetProcessMemoryInfo` (zero new crates).
#[must_use]
pub fn query_process_memory_mb() -> (f64, f64) {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::FreeLibrary;
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};
        use windows_sys::Win32::System::Threading::GetCurrentProcess;

        #[repr(C)]
        struct ProcessMemoryCountersEx {
            cb: u32,
            page_fault_count: u32,
            peak_working_set_size: usize,
            working_set_size: usize,
            quota_peak_paged_pool_usage: usize,
            quota_paged_pool_usage: usize,
            quota_peak_non_paged_pool_usage: usize,
            quota_non_paged_pool_usage: usize,
            pagefile_usage: usize,
            peak_pagefile_usage: usize,
            private_usage: usize,
        }

        type GetProcessMemoryInfoFn =
            unsafe extern "system" fn(isize, *mut ProcessMemoryCountersEx, u32) -> i32;

        #[allow(unsafe_code)]
        unsafe {
            let hmod = LoadLibraryA(c"kernel32.dll".as_ptr().cast());
            if hmod.is_null() {
                return (0.0, 0.0);
            }
            let Some(p_mem) = GetProcAddress(hmod, c"K32GetProcessMemoryInfo".as_ptr().cast())
            else {
                let _ = FreeLibrary(hmod);
                return (0.0, 0.0);
            };
            let get_mem: GetProcessMemoryInfoFn = std::mem::transmute(p_mem);
            let mut counters = std::mem::zeroed::<ProcessMemoryCountersEx>();
            counters.cb = u32::try_from(std::mem::size_of::<ProcessMemoryCountersEx>()).unwrap_or(0);
            let ok = get_mem(GetCurrentProcess() as isize, &raw mut counters, counters.cb) != 0;
            let _ = FreeLibrary(hmod);
            if ok {
                #[allow(clippy::cast_precision_loss)]
                let ws_mb = counters.working_set_size as f64 / (1024.0 * 1024.0);
                #[allow(clippy::cast_precision_loss)]
                let priv_mb = counters.private_usage as f64 / (1024.0 * 1024.0);
                return ((ws_mb * 100.0).round() / 100.0, (priv_mb * 100.0).round() / 100.0);
            }
            (0.0, 0.0)
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        (0.0, 0.0)
    }
}

/// Spawns a tiny hidden Win32 message-only listener for `TaskbarCreated` so Explorer restarts restore the tray icon.
pub fn ensure_taskbar_created_watcher(app: tauri::AppHandle) {
    TASKBAR_WATCHER_STARTED.get_or_init(|| {
        let stop = Arc::new(AtomicBool::new(false));
        #[cfg(target_os = "windows")]
        let _ = std::thread::Builder::new()
            .name("panom-taskbar-watch".to_owned())
            .spawn(move || {
                run_taskbar_created_loop(app, &stop);
            });
        #[cfg(not(target_os = "windows"))]
        let _ = (app, stop);
    });
}

#[cfg(target_os = "windows")]
fn run_taskbar_created_loop(app: tauri::AppHandle, stop: &AtomicBool) {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG, RegisterClassW,
        RegisterWindowMessageW, TranslateMessage, WNDCLASSW, WS_POPUP,
    };

    static TASKBAR_MSG_ID: OnceLock<u32> = OnceLock::new();
    static APP_HOLDER: OnceLock<std::sync::Mutex<Option<tauri::AppHandle>>> = OnceLock::new();

    if let Ok(mut g) = APP_HOLDER.get_or_init(|| std::sync::Mutex::new(None)).lock() {
        *g = Some(app);
    }

    #[allow(unsafe_code, clippy::items_after_statements)]
    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if let Some(&tb_msg) = TASKBAR_MSG_ID.get()
            && tb_msg != 0
            && msg == tb_msg
            && let Some(holder) = APP_HOLDER.get()
            && let Ok(g) = holder.lock()
            && let Some(app_handle) = g.as_ref()
        {
            crate::recreate_tray_on_taskbar_reset(app_handle);
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    #[allow(unsafe_code)]
    unsafe {
        let msg_name = to_wide_null("TaskbarCreated");
        let tb_id = RegisterWindowMessageW(msg_name.as_ptr());
        let _ = TASKBAR_MSG_ID.set(tb_id);

        let class_name = to_wide_null("PanomTaskbarWatcherClass");
        let hinstance = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance,
            lpszClassName: class_name.as_ptr(),
            ..std::mem::zeroed()
        };
        let _ = RegisterClassW(&raw const wc);
        // Must be a hidden top-level WS_POPUP window (NOT HWND_MESSAGE) to receive HWND_BROADCAST TaskbarCreated.
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            class_name.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return;
        }
        let mut msg = std::mem::zeroed::<MSG>();
        while !stop.load(Ordering::Acquire) && GetMessageW(&raw mut msg, hwnd, 0, 0) > 0 {
            let _ = TranslateMessage(&raw const msg);
            DispatchMessageW(&raw const msg);
        }
    }
}

/// Returns the user's primary Windows OS display/UI language tag (e.g. `"tr-TR"`, `"en-US"`).
#[must_use]
pub fn get_windows_user_locale() -> String {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Globalization::{
            GetUserDefaultLocaleName, GetUserPreferredUILanguages, MUI_LANGUAGE_NAME,
        };
        use windows::core::PWSTR;

        #[allow(unsafe_code)]
        unsafe {
            let mut num_langs = 0u32;
            let mut buf_len = 0u32;
            if GetUserPreferredUILanguages(
                MUI_LANGUAGE_NAME,
                &raw mut num_langs,
                None,
                &raw mut buf_len,
            )
            .is_ok()
                && buf_len > 1
            {
                let mut buf = vec![0u16; buf_len as usize];
                if GetUserPreferredUILanguages(
                    MUI_LANGUAGE_NAME,
                    &raw mut num_langs,
                    Some(PWSTR(buf.as_mut_ptr())),
                    &raw mut buf_len,
                )
                .is_ok()
                {
                    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                    let tag = String::from_utf16_lossy(&buf[..end]).trim().to_owned();
                    if !tag.is_empty() {
                        return tag;
                    }
                }
            }

            let mut loc_buf = [0u16; 85];
            let len = GetUserDefaultLocaleName(&mut loc_buf);
            if let Ok(len_usize) = usize::try_from(len)
                && len_usize > 1
            {
                let slice = &loc_buf[..len_usize.saturating_sub(1)];
                let tag = String::from_utf16_lossy(slice).trim().to_owned();
                if !tag.is_empty() {
                    return tag;
                }
            }
        }
        "en-US".to_owned()
    }
    #[cfg(not(target_os = "windows"))]
    {
        "en-US".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_launch_flags_handles_minimized_and_overrides_show() {
        let default_launch = parse_launch_flags(["panom.exe"]);
        assert!(!default_launch.minimized);
        assert!(default_launch.show_studio);
        assert!(!default_launch.show_popup);

        let flags = parse_launch_flags(["panom.exe", "--show-studio", "--minimized"]);
        assert!(flags.minimized);
        assert!(!flags.show_studio);
        assert!(!flags.show_popup);

        let cmd = format_autostart_command(r"C:\Program Files\Panom\panom-windows.exe");
        assert_eq!(
            cmd,
            "\"C:\\Program Files\\Panom\\panom-windows.exe\" --minimized"
        );
    }

    #[test]
    fn composite_tray_icon_rgba_draws_distinct_status_badges() {
        let base = vec![200u8; 32 * 32 * 4];
        let active = composite_tray_icon_rgba(&base, 32, 32, TrayBadgeState::Active);
        let vault = composite_tray_icon_rgba(&base, 32, 32, TrayBadgeState::VaultUnlocked);
        let paused = composite_tray_icon_rgba(&base, 32, 32, TrayBadgeState::Paused);
        let blur = composite_tray_icon_rgba(&base, 32, 32, TrayBadgeState::PrivacyBlur);
        let sync = composite_tray_icon_rgba(&base, 32, 32, TrayBadgeState::SyncConnected);

        assert_eq!(active.len(), 32 * 32 * 4);
        assert_ne!(vault, active);
        assert_ne!(paused, active);
        assert_ne!(blur, active);
        assert_ne!(sync, active);
        assert_ne!(vault, blur);
    }

    #[test]
    fn windows_user_locale_returns_non_empty_tag() {
        let tag = get_windows_user_locale();
        assert_ne!(tag.trim(), "");
    }
}
