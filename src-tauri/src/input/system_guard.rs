use super::SuppressionReason;

/// Context gathered when a trigger is evaluated against fullscreen state, app blacklist, and UIPI elevation.
#[derive(Debug, Clone)]
pub struct ForegroundContext {
    pub process_name: Option<String>,
    pub uipi_elevated: bool,
    pub suppression: Option<SuppressionReason>,
}

/// Checks blacklist (`app_rules`) case-insensitively on executable basename (`notepad.exe`).
#[must_use]
pub fn is_process_blacklisted(process_name: Option<&str>, blacklist: &[String]) -> bool {
    let Some(name) = process_name else {
        return false;
    };
    blacklist
        .iter()
        .any(|rule| !rule.trim().is_empty() && rule.trim().eq_ignore_ascii_case(name))
}

#[cfg(target_os = "windows")]
mod win32_impl {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::path::Path;

    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER, HANDLE, POINT};
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
    use windows_sys::Win32::Security::{
        GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_SHIFT};
    use windows_sys::Win32::UI::Shell::{
        QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
        SHQueryUserNotificationState,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetPhysicalCursorPos, GetSystemMetrics, GetWindowThreadProcessId,
        SM_SWAPBUTTON,
    };
    #[cfg(test)]
    use windows_sys::Win32::UI::WindowsAndMessaging::SM_REMOTESESSION;

    use super::{ForegroundContext, is_process_blacklisted};
    use crate::input::SuppressionReason;

    #[must_use]
    pub fn query_dpi_at_point(x: i32, y: i32) -> u32 {
        #[allow(unsafe_code)]
        unsafe {
            let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
            if monitor.is_null() {
                return 96;
            }
            let mut dpi_x: u32 = 96;
            let mut dpi_y: u32 = 96;
            if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &raw mut dpi_x, &raw mut dpi_y) == 0
                && dpi_x >= 96
            {
                dpi_x
            } else {
                96
            }
        }
    }

    #[must_use]
    pub fn physical_cursor_pos() -> (i32, i32) {
        let mut pt = POINT { x: 0, y: 0 };
        #[allow(unsafe_code)]
        unsafe {
            let _ = GetPhysicalCursorPos(&raw mut pt);
        }
        (pt.x, pt.y)
    }

    #[must_use]
    pub fn is_primary_button_swapped() -> bool {
        #[allow(unsafe_code)]
        unsafe {
            GetSystemMetrics(SM_SWAPBUTTON) != 0
        }
    }

    #[cfg(test)]
    #[must_use]
    pub fn is_remote_session() -> bool {
        #[allow(unsafe_code)]
        unsafe {
            GetSystemMetrics(SM_REMOTESESSION) != 0
        }
    }

    #[must_use]
    pub fn is_ctrl_or_shift_held() -> bool {
        #[allow(unsafe_code)]
        unsafe {
            GetAsyncKeyState(i32::from(VK_CONTROL)) < 0 || GetAsyncKeyState(i32::from(VK_SHIFT)) < 0
        }
    }

    #[must_use]
    pub fn is_fullscreen_or_busy() -> Option<SuppressionReason> {
        let mut state: i32 = 0;
        #[allow(unsafe_code)]
        let hr = unsafe { SHQueryUserNotificationState(&raw mut state) };
        if hr != 0 {
            return None;
        }
        if state == QUNS_RUNNING_D3D_FULL_SCREEN {
            Some(SuppressionReason::FullscreenGame)
        } else if state == QUNS_PRESENTATION_MODE {
            Some(SuppressionReason::PresentationMode)
        } else if state == QUNS_BUSY {
            Some(SuppressionReason::BusyNotificationState)
        } else {
            None
        }
    }

    #[must_use]
    pub fn inspect_foreground(blacklist: &[String]) -> ForegroundContext {
        // Gather process name and UIPI status first so blacklist/elevation are never masked by QUNS_BUSY.
        let (process_name, uipi_elevated) = query_foreground_process();
        let blacklisted = is_process_blacklisted(process_name.as_deref(), blacklist);
        let notif_reason = is_fullscreen_or_busy();

        let suppression = if blacklisted {
            Some(SuppressionReason::BlacklistedApp)
        } else if matches!(notif_reason, Some(SuppressionReason::FullscreenGame)) {
            Some(SuppressionReason::FullscreenGame)
        } else {
            notif_reason
        };

        ForegroundContext {
            process_name,
            uipi_elevated,
            suppression,
        }
    }

    pub(crate) fn query_process_info_by_pid(pid: u32) -> (Option<String>, bool) {
        if pid == 0 {
            return (None, false);
        }

        #[allow(unsafe_code)]
        let hproc: HANDLE = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if hproc.is_null() {
            // Protected / higher-privilege system process often blocks even limited query.
            return (None, true);
        }

        let process_name = query_exe_basename(hproc);
        let uipi_elevated = query_process_elevated(hproc);

        #[allow(unsafe_code)]
        unsafe {
            let _ = CloseHandle(hproc);
        }
        (process_name, uipi_elevated)
    }

    fn query_foreground_process() -> (Option<String>, bool) {
        #[allow(unsafe_code)]
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.is_null() {
            return (None, false);
        }

        let mut pid: u32 = 0;
        #[allow(unsafe_code)]
        unsafe {
            GetWindowThreadProcessId(hwnd, &raw mut pid);
        }
        query_process_info_by_pid(pid)
    }

    fn query_exe_basename(hproc: HANDLE) -> Option<String> {
        let mut cap: usize = 512;
        while cap <= 4096 {
            let mut buf = vec![0u16; cap];
            let mut len = u32::try_from(buf.len()).unwrap_or(4096);
            #[allow(unsafe_code)]
            let ok =
                unsafe { QueryFullProcessImageNameW(hproc, 0, buf.as_mut_ptr(), &raw mut len) };
            if ok != 0 && len > 0 {
                let path_os = OsString::from_wide(&buf[..len as usize]);
                return Path::new(&path_os)
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned());
            }
            if std::io::Error::last_os_error().raw_os_error()
                == Some(i32::try_from(ERROR_INSUFFICIENT_BUFFER).unwrap_or(122))
            {
                cap *= 2;
            } else {
                break;
            }
        }
        None
    }

    fn query_process_elevated(hproc: HANDLE) -> bool {
        let mut token: HANDLE = std::ptr::null_mut();
        #[allow(unsafe_code)]
        let ok = unsafe { OpenProcessToken(hproc, TOKEN_QUERY, &raw mut token) };
        if ok == 0 || token.is_null() {
            // Failing to open token from standard user typically indicates higher integrity (UIPI).
            return true;
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut ret_len: u32 = 0;
        let sz = u32::try_from(std::mem::size_of::<TOKEN_ELEVATION>()).unwrap_or(4);
        #[allow(unsafe_code)]
        let info_ok = unsafe {
            GetTokenInformation(
                token,
                TokenElevation,
                (&raw mut elevation).cast(),
                sz,
                &raw mut ret_len,
            )
        };
        #[allow(unsafe_code)]
        unsafe {
            let _ = CloseHandle(token);
        }
        info_ok != 0 && elevation.TokenIsElevated != 0
    }
}

#[cfg(not(target_os = "windows"))]
mod win32_impl {
    use super::{ForegroundContext, is_process_blacklisted};
    use crate::input::SuppressionReason;

    #[must_use]
    pub const fn query_dpi_at_point(_x: i32, _y: i32) -> u32 {
        96
    }

    #[must_use]
    pub const fn physical_cursor_pos() -> (i32, i32) {
        (0, 0)
    }

    #[must_use]
    pub const fn is_primary_button_swapped() -> bool {
        false
    }

    #[cfg(test)]
    #[must_use]
    pub const fn is_remote_session() -> bool {
        false
    }

    #[must_use]
    pub const fn is_ctrl_or_shift_held() -> bool {
        false
    }

    #[must_use]
    pub fn inspect_foreground(blacklist: &[String]) -> ForegroundContext {
        let _ = is_process_blacklisted(None, blacklist);
        ForegroundContext {
            process_name: None,
            uipi_elevated: false,
            suppression: None,
        }
    }

    #[must_use]
    pub const fn is_fullscreen_or_busy() -> Option<SuppressionReason> {
        None
    }

    #[must_use]
    pub const fn query_process_info_by_pid(_pid: u32) -> (Option<String>, bool) {
        (None, false)
    }
}

pub(crate) use win32_impl::query_process_info_by_pid;
#[cfg(test)]
pub use win32_impl::is_remote_session;
pub use win32_impl::{
    inspect_foreground, is_ctrl_or_shift_held, is_fullscreen_or_busy, is_primary_button_swapped,
    physical_cursor_pos, query_dpi_at_point,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blacklist_matches_case_insensitive_basename() {
        let rules = vec!["Valorant.exe".to_owned(), "keepassxc.exe".to_owned()];
        assert!(is_process_blacklisted(Some("valorant.EXE"), &rules));
        assert!(is_process_blacklisted(Some("KeePassXC.exe"), &rules));
        assert!(!is_process_blacklisted(Some("notepad.exe"), &rules));
        assert!(!is_process_blacklisted(None, &rules));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_dpi_swap_remote_and_foreground_queries_succeed() {
        let dpi = query_dpi_at_point(-1920, -400);
        assert!(dpi >= 96);
        let _ = physical_cursor_pos();
        let _ = is_primary_button_swapped();
        let _ = is_remote_session();
        let _ = inspect_foreground(&[]);
    }
}
