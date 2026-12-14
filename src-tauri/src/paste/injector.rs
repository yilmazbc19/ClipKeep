use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PasteMethod {
    UnicodeDirect,
    ClipboardCtrlV,
    ClipboardCtrlShiftV,
    ClipboardShiftInsert,
    ClipboardOnlyUipi,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PasteSuffix {
    None,
    Enter,
    Tab,
}

#[must_use]
pub fn is_native_edit_hint(control_type_id: i32, adapter_id: Option<&str>) -> bool {
    adapter_id == Some("win32_native_edit") || control_type_id == 50004
}

/// Builds `(wScan, extra_flags)` sequence for `KEYEVENTF_UNICODE`, pairing non-BMP surrogate units
/// (`[HighDown, LowDown, LowUp, HighUp]`) per Windows `SendInput` requirements.
#[must_use]
pub fn build_unicode_key_pairs(text: &str) -> Vec<(u16, u32)> {
    const KEYUP_BIT: u32 = 0x0002;
    const UNICODE_BIT: u32 = 0x0004;
    let mut out = Vec::with_capacity(text.len().saturating_mul(2));
    let mut buf = [0_u16; 2];
    for ch in text.chars() {
        let encoded = ch.encode_utf16(&mut buf);
        if encoded.len() == 2 {
            let hi = encoded[0];
            let lo = encoded[1];
            out.push((hi, UNICODE_BIT));
            out.push((lo, UNICODE_BIT));
            out.push((lo, UNICODE_BIT | KEYUP_BIT));
            out.push((hi, UNICODE_BIT | KEYUP_BIT));
        } else if let Some(&unit) = encoded.first() {
            out.push((unit, UNICODE_BIT));
            out.push((unit, UNICODE_BIT | KEYUP_BIT));
        }
    }
    buf = [0_u16; 2];
    let _ = buf;
    out
}

/// Resolves the optimal, safest injection strategy for the target application and payload.
#[must_use]
pub fn resolve_paste_method(
    target_process: Option<&str>,
    control_type_id: i32,
    adapter_id: Option<&str>,
    text: &str,
    uipi_elevated: bool,
    prefer_unicode_short: bool,
    unicode_max_chars: usize,
) -> PasteMethod {
    if uipi_elevated {
        return PasteMethod::ClipboardOnlyUipi;
    }

    let proc_lower = target_process.unwrap_or_default().to_ascii_lowercase();
    let is_linux_style_term = matches!(
        proc_lower.as_str(),
        "mintty.exe" | "wezterm-gui.exe" | "alacritty.exe" | "kitty.exe"
    );
    if is_linux_style_term {
        return PasteMethod::ClipboardShiftInsert;
    }
    if matches!(proc_lower.as_str(), "windowsterminal.exe" | "wt.exe") {
        return PasteMethod::ClipboardCtrlShiftV;
    }

    let char_count = text.chars().count();
    let is_short_printable_ascii = char_count > 0
        && char_count <= unicode_max_chars
        && !text.contains(['\r', '\n', '\t'])
        && text.chars().all(|c| c.is_ascii_graphic() || c == ' ');

    if prefer_unicode_short
        && is_short_printable_ascii
        && (adapter_id == Some("win32_native_edit")
            || char_count <= 16 && is_native_edit_hint(control_type_id, adapter_id))
    {
        return PasteMethod::UnicodeDirect;
    }

    PasteMethod::ClipboardCtrlV
}

/// Applies an optional per-application `app_rules` override on top of `resolve_paste_method`.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn resolve_paste_method_with_rule(
    rule: Option<crate::storage::profiles::PasteRuleMethod>,
    target_process: Option<&str>,
    control_type_id: i32,
    adapter_id: Option<&str>,
    text: &str,
    uipi_elevated: bool,
    prefer_unicode_short: bool,
    unicode_max_chars: usize,
) -> PasteMethod {
    if uipi_elevated {
        return PasteMethod::ClipboardOnlyUipi;
    }
    match rule.unwrap_or(crate::storage::profiles::PasteRuleMethod::Auto) {
        crate::storage::profiles::PasteRuleMethod::Auto => resolve_paste_method(
            target_process,
            control_type_id,
            adapter_id,
            text,
            uipi_elevated,
            prefer_unicode_short,
            unicode_max_chars,
        ),
        crate::storage::profiles::PasteRuleMethod::CtrlV => PasteMethod::ClipboardCtrlV,
        crate::storage::profiles::PasteRuleMethod::CtrlShiftV => PasteMethod::ClipboardCtrlShiftV,
        crate::storage::profiles::PasteRuleMethod::ShiftInsert => PasteMethod::ClipboardShiftInsert,
        crate::storage::profiles::PasteRuleMethod::TypeUnicode
        | crate::storage::profiles::PasteRuleMethod::UiaValue => {
            if text.is_empty() {
                PasteMethod::ClipboardCtrlV
            } else {
                PasteMethod::UnicodeDirect
            }
        }
    }
}

#[cfg(target_os = "windows")]
mod win32_impl {
    use std::thread;
    use std::time::Duration;

    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
        KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_INSERT,
        VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RETURN, VK_RMENU,
        VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_TAB,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GA_ROOT, GetAncestor, GetForegroundWindow, GetWindowThreadProcessId, IsWindow,
        SetForegroundWindow,
    };

    use super::{PasteMethod, PasteSuffix, build_unicode_key_pairs};
    use crate::input::PANOM_SYNTHETIC_TAG;
    use crate::input::system_guard::query_process_info_by_pid;

    const VK_V: VIRTUAL_KEY = 0x56;

    fn make_key_input(vk: VIRTUAL_KEY, scan: u16, flags: u32) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: scan,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: PANOM_SYNTHETIC_TAG,
                },
            },
        }
    }

    /// Resolves any child control `HWND` to its top-level root window (`GA_ROOT`).
    #[must_use]
    pub fn resolve_root_hwnd(hwnd: isize) -> isize {
        if hwnd == 0 {
            return 0;
        }
        let raw = hwnd as HWND;
        #[allow(unsafe_code)]
        unsafe {
            if IsWindow(raw) == 0 {
                return 0;
            }
            let root = GetAncestor(raw, GA_ROOT);
            if root.is_null() { hwnd } else { root as isize }
        }
    }

    #[must_use]
    pub fn is_hwnd_elevated(hwnd: isize) -> bool {
        let root_hwnd = resolve_root_hwnd(hwnd);
        if root_hwnd == 0 {
            return false;
        }
        let mut pid = 0_u32;
        #[allow(unsafe_code)]
        let _ = unsafe { GetWindowThreadProcessId(root_hwnd as HWND, &raw mut pid) };
        if pid == 0 {
            return false;
        }
        let (_, elevated) = query_process_info_by_pid(pid);
        elevated
    }

    /// Ensures the top-level root of `target_hwnd` holds active input focus before `SendInput` fires.
    pub fn ensure_target_foreground(target_hwnd: isize) -> bool {
        if target_hwnd == 0 {
            return true;
        }
        let root_hwnd = resolve_root_hwnd(target_hwnd);
        if root_hwnd == 0 {
            return false;
        }
        let target = root_hwnd as HWND;
        #[allow(unsafe_code)]
        unsafe {
            let fg = GetForegroundWindow();
            if fg == target || resolve_root_hwnd(fg as isize) == root_hwnd {
                return true;
            }

            let cur_tid = GetCurrentThreadId();
            let fg_tid = if fg.is_null() {
                0
            } else {
                GetWindowThreadProcessId(fg, std::ptr::null_mut())
            };
            let target_tid = GetWindowThreadProcessId(target, std::ptr::null_mut());

            let attached_fg =
                fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, 1) != 0;
            let attached_target = target_tid != 0
                && target_tid != cur_tid
                && target_tid != fg_tid
                && AttachThreadInput(cur_tid, target_tid, 1) != 0;

            let _ = SetForegroundWindow(target);

            if attached_target {
                let _ = AttachThreadInput(cur_tid, target_tid, 0);
            }
            if attached_fg {
                let _ = AttachThreadInput(cur_tid, fg_tid, 0);
            }

            for _attempt in 0..4 {
                thread::sleep(Duration::from_millis(15));
                let now_fg = GetForegroundWindow();
                if now_fg == target || resolve_root_hwnd(now_fg as isize) == root_hwnd {
                    return true;
                }
                let _ = SetForegroundWindow(target);
            }
            let now_fg = GetForegroundWindow();
            now_fg == target || resolve_root_hwnd(now_fg as isize) == root_hwnd
        }
    }

    fn append_stuck_modifier_releases(out: &mut Vec<INPUT>) {
        let keys: &[(VIRTUAL_KEY, u32)] = &[
            (VK_CONTROL, 0),
            (VK_LCONTROL, 0),
            (VK_RCONTROL, KEYEVENTF_EXTENDEDKEY),
            (VK_SHIFT, 0),
            (VK_LSHIFT, 0),
            (VK_RSHIFT, 0),
            (VK_MENU, 0),
            (VK_LMENU, 0),
            (VK_RMENU, KEYEVENTF_EXTENDEDKEY),
            (VK_LWIN, KEYEVENTF_EXTENDEDKEY),
            (VK_RWIN, KEYEVENTF_EXTENDEDKEY),
            (VK_V, 0),
        ];
        for &(vk, extra_flag) in keys {
            #[allow(unsafe_code)]
            let held = unsafe { GetAsyncKeyState(i32::from(vk)) } < 0;
            if held {
                out.push(make_key_input(vk, 0, KEYEVENTF_KEYUP | extra_flag));
            }
        }
    }

    fn append_suffix(out: &mut Vec<INPUT>, suffix: PasteSuffix) {
        let vk = match suffix {
            PasteSuffix::None => return,
            PasteSuffix::Enter => VK_RETURN,
            PasteSuffix::Tab => VK_TAB,
        };
        out.push(make_key_input(vk, 0, 0));
        out.push(make_key_input(vk, 0, KEYEVENTF_KEYUP));
    }

    fn send_batch(inputs: &[INPUT]) -> Result<(), String> {
        if inputs.is_empty() {
            return Ok(());
        }
        let size = i32::try_from(std::mem::size_of::<INPUT>()).unwrap_or(40);
        let count = u32::try_from(inputs.len()).unwrap_or(u32::MAX);
        #[allow(unsafe_code)]
        let sent = unsafe { SendInput(count, inputs.as_ptr(), size) };
        if sent == 0 {
            Err(format!(
                "SendInput engellendi (UIPI/odak kısıtı: {})",
                std::io::Error::last_os_error()
            ))
        } else if sent < count {
            Err(format!("SendInput kısmi gönderildi ({sent}/{count})"))
        } else {
            Ok(())
        }
    }

    /// Sends `Ctrl+<vk_letter>` cleanly after releasing stuck Alt/Shift/Win modifiers, tagged with `PANOM_SYNTHETIC_TAG`.
    pub(crate) fn send_ctrl_key_chord(vk_letter: u16) -> Result<(), String> {
        let mut inputs = Vec::with_capacity(16);
        append_stuck_modifier_releases(&mut inputs);
        inputs.push(make_key_input(VK_CONTROL, 0, 0));
        inputs.push(make_key_input(vk_letter, 0, 0));
        inputs.push(make_key_input(vk_letter, 0, KEYEVENTF_KEYUP));
        inputs.push(make_key_input(VK_CONTROL, 0, KEYEVENTF_KEYUP));
        send_batch(&inputs)
    }

    pub fn inject_shortcut_paste(method: PasteMethod, suffix: PasteSuffix) -> Result<(), String> {
        let mut inputs = Vec::with_capacity(16);
        append_stuck_modifier_releases(&mut inputs);

        match method {
            PasteMethod::ClipboardCtrlV => {
                inputs.push(make_key_input(VK_CONTROL, 0, 0));
                inputs.push(make_key_input(VK_V, 0, 0));
                inputs.push(make_key_input(VK_V, 0, KEYEVENTF_KEYUP));
                inputs.push(make_key_input(VK_CONTROL, 0, KEYEVENTF_KEYUP));
            }
            PasteMethod::ClipboardCtrlShiftV => {
                inputs.push(make_key_input(VK_CONTROL, 0, 0));
                inputs.push(make_key_input(VK_SHIFT, 0, 0));
                inputs.push(make_key_input(VK_V, 0, 0));
                inputs.push(make_key_input(VK_V, 0, KEYEVENTF_KEYUP));
                inputs.push(make_key_input(VK_SHIFT, 0, KEYEVENTF_KEYUP));
                inputs.push(make_key_input(VK_CONTROL, 0, KEYEVENTF_KEYUP));
            }
            PasteMethod::ClipboardShiftInsert => {
                inputs.push(make_key_input(VK_SHIFT, 0, 0));
                inputs.push(make_key_input(VK_INSERT, 0, KEYEVENTF_EXTENDEDKEY));
                inputs.push(make_key_input(
                    VK_INSERT,
                    0,
                    KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP,
                ));
                inputs.push(make_key_input(VK_SHIFT, 0, KEYEVENTF_KEYUP));
            }
            PasteMethod::UnicodeDirect | PasteMethod::ClipboardOnlyUipi => {
                return Ok(());
            }
        }

        append_suffix(&mut inputs, suffix);
        send_batch(&inputs)
    }

    pub fn inject_unicode_direct(text: &str, suffix: PasteSuffix) -> Result<(), String> {
        let mut pairs = build_unicode_key_pairs(text);
        let mut inputs = Vec::with_capacity(pairs.len() + 12);
        append_stuck_modifier_releases(&mut inputs);
        for &(unit, flags) in &pairs {
            inputs.push(make_key_input(0, unit, flags));
        }
        append_suffix(&mut inputs, suffix);
        let res = send_batch(&inputs);
        // Zeroize synthetic scan codes & temporary buffer holding typed secrets
        pairs.fill((0, 0));
        inputs.fill(INPUT::default());
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
        res
    }
}

#[cfg(not(target_os = "windows"))]
mod win32_impl {
    use super::{PasteMethod, PasteSuffix};

    #[must_use]
    pub const fn resolve_root_hwnd(hwnd: isize) -> isize {
        hwnd
    }

    #[must_use]
    pub const fn is_hwnd_elevated(_hwnd: isize) -> bool {
        false
    }

    #[must_use]
    pub const fn ensure_target_foreground(_target_hwnd: isize) -> bool {
        false
    }

    pub(crate) fn send_ctrl_key_chord(_vk_letter: u16) -> Result<(), String> {
        Err("SendInput yalnızca Windows ortamında etkindir".to_owned())
    }

    pub fn inject_shortcut_paste(_method: PasteMethod, _suffix: PasteSuffix) -> Result<(), String> {
        Err("SendInput yalnızca Windows ortamında etkindir".to_owned())
    }

    pub fn inject_unicode_direct(_text: &str, _suffix: PasteSuffix) -> Result<(), String> {
        Err("SendInput yalnızca Windows ortamında etkindir".to_owned())
    }
}

pub(crate) use win32_impl::send_ctrl_key_chord;
pub use win32_impl::{
    ensure_target_foreground, inject_shortcut_paste, inject_unicode_direct, is_hwnd_elevated,
    resolve_root_hwnd,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_hybrid_unicode_terminal_and_uipi_strategies_accurately() {
        assert_eq!(
            resolve_paste_method(Some("AdminTool.exe"), 50004, None, "123456", true, true, 32),
            PasteMethod::ClipboardOnlyUipi
        );

        assert_eq!(
            resolve_paste_method(Some("mintty.exe"), 50033, None, "ls -la", false, true, 32),
            PasteMethod::ClipboardShiftInsert
        );

        assert_eq!(
            resolve_paste_method(
                Some("WindowsTerminal.exe"),
                50033,
                None,
                "echo ok",
                false,
                true,
                32
            ),
            PasteMethod::ClipboardCtrlShiftV
        );

        // Short OTP into an Edit field -> zero-clipboard UnicodeDirect
        assert_eq!(
            resolve_paste_method(
                Some("notepad.exe"),
                50004,
                Some("win32_native_edit"),
                "482910",
                false,
                true,
                32
            ),
            PasteMethod::UnicodeDirect
        );

        // Long/multiline block in Chrome -> ClipboardCtrlV
        assert_eq!(
            resolve_paste_method(
                Some("chrome.exe"),
                50030,
                None,
                "Satır 1\nSatır 2",
                false,
                true,
                32
            ),
            PasteMethod::ClipboardCtrlV
        );

        // AppRule override takes precedence unless UIPI elevated
        assert_eq!(
            resolve_paste_method_with_rule(
                Some(crate::storage::profiles::PasteRuleMethod::CtrlShiftV),
                Some("custom-term.exe"),
                50030,
                None,
                "hello",
                false,
                false,
                16,
            ),
            PasteMethod::ClipboardCtrlShiftV
        );
        assert_eq!(
            resolve_paste_method_with_rule(
                Some(crate::storage::profiles::PasteRuleMethod::CtrlShiftV),
                Some("admin-term.exe"),
                50030,
                None,
                "hello",
                true,
                false,
                16,
            ),
            PasteMethod::ClipboardOnlyUipi
        );
    }
}
