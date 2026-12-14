use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiaFormFieldInfo {
    pub name: String,
    pub automation_id: String,
    pub help_text: String,
    pub control_type_id: i32,
    pub is_password: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutomationFlowKey {
    None,
    Tab(u8),
    ShiftTab(u8),
    Enter,
    Space,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, Default)]
pub struct FocusedEditProbe {
    pub found: bool,
    pub is_editable: bool,
    pub is_readonly: bool,
    pub is_password: bool,
    pub control_type_id: i32,
}

#[cfg(target_os = "windows")]
mod platform {
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, MutexGuard, OnceLock, mpsc};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{HWND, RPC_E_CHANGED_MODE};
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize, SAFEARRAY,
    };
    use windows::Win32::System::Ole::{
        SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetLBound, SafeArrayGetUBound,
        SafeArrayUnaccessData,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationElement,
        IUIAutomationTextPattern, IUIAutomationValuePattern, UIA_HelpTextPropertyId,
        UIA_TextPatternId, UIA_ValuePatternId,
    };
    use windows::core::{BSTR, Interface};
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
        KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT,
        VK_LWIN, VK_MENU, VK_RCONTROL, VK_RETURN, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
        VK_SPACE, VK_TAB,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, GUITHREADINFO, GetForegroundWindow, GetGUIThreadInfo,
        GetMessageW, GetWindowThreadProcessId, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG,
        PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SetWindowsHookExW, TranslateMessage,
        UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_KEYDOWN, WM_QUIT, WM_SYSKEYDOWN,
    };

    use super::{AutomationFlowKey, FocusedEditProbe, UiaFormFieldInfo};
    use crate::input::PANOM_SYNTHETIC_TAG;
    use crate::paste::injector::resolve_root_hwnd;

    fn make_key_input(vk: VIRTUAL_KEY, flags: u32) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: PANOM_SYNTHETIC_TAG,
                },
            },
        }
    }

    fn append_release_modifiers(out: &mut Vec<INPUT>) {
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
        ];
        for &(vk, extra_flag) in keys {
            #[allow(unsafe_code)]
            let held = unsafe { GetAsyncKeyState(i32::from(vk)) } < 0;
            if held {
                out.push(make_key_input(vk, KEYEVENTF_KEYUP | extra_flag));
            }
        }
    }

    #[must_use]
    pub fn current_foreground_root_hwnd() -> isize {
        #[allow(unsafe_code)]
        let fg = unsafe { GetForegroundWindow() };
        if fg.is_null() {
            0
        } else {
            resolve_root_hwnd(fg as isize)
        }
    }

    pub fn send_flow_keys(flow: AutomationFlowKey) -> Result<(), String> {
        if matches!(flow, AutomationFlowKey::None) {
            return Ok(());
        }
        let mut inputs = Vec::with_capacity(24);
        append_release_modifiers(&mut inputs);
        match flow {
            AutomationFlowKey::None => {}
            AutomationFlowKey::Tab(count) => {
                for _ in 0..count.clamp(1, 10) {
                    inputs.push(make_key_input(VK_TAB, 0));
                    inputs.push(make_key_input(VK_TAB, KEYEVENTF_KEYUP));
                }
            }
            AutomationFlowKey::ShiftTab(count) => {
                inputs.push(make_key_input(VK_SHIFT, 0));
                for _ in 0..count.clamp(1, 10) {
                    inputs.push(make_key_input(VK_TAB, 0));
                    inputs.push(make_key_input(VK_TAB, KEYEVENTF_KEYUP));
                }
                inputs.push(make_key_input(VK_SHIFT, KEYEVENTF_KEYUP));
            }
            AutomationFlowKey::Enter => {
                inputs.push(make_key_input(VK_RETURN, 0));
                inputs.push(make_key_input(VK_RETURN, KEYEVENTF_KEYUP));
            }
            AutomationFlowKey::Space => {
                inputs.push(make_key_input(VK_SPACE, 0));
                inputs.push(make_key_input(VK_SPACE, KEYEVENTF_KEYUP));
            }
        }

        let size = i32::try_from(std::mem::size_of::<INPUT>()).unwrap_or(40);
        let count = u32::try_from(inputs.len()).unwrap_or(u32::MAX);
        #[allow(unsafe_code)]
        let sent = unsafe { SendInput(count, inputs.as_ptr(), size) };
        if sent == 0 {
            Err(format!(
                "Yön tuşu enjeksiyonu engellendi: {}",
                std::io::Error::last_os_error()
            ))
        } else if sent < count {
            Err(format!("Yön tuşu kısmi gönderildi ({sent}/{count})"))
        } else {
            Ok(())
        }
    }

    #[must_use]
    pub const fn should_apply_uia_set_value(current_field_after_delete: Option<&str>) -> bool {
        matches!(current_field_after_delete, Some(s) if s.is_empty())
    }

    #[allow(unsafe_code)]
    pub fn try_set_focused_uia_value(text: &str) -> Result<bool, String> {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let did_init = hr.is_ok();
            if !did_init && hr != RPC_E_CHANGED_MODE {
                return Err(format!("UIA COM başlatılamadı: {hr:?}"));
            }

            let res = (|| -> Result<bool, String> {
                let uia: IUIAutomation =
                    CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                        .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))
                        .map_err(|e| format!("CUIAutomation oluşturulamadı: {e}"))?;

                let Ok(focused) = uia.GetFocusedElement() else {
                    return Ok(false);
                };
                if !focused
                    .CurrentIsEnabled()
                    .is_ok_and(windows_core::BOOL::as_bool)
                {
                    return Err("Odaktaki UIA alanı devre dışı".to_owned());
                }
                if focused
                    .CurrentIsPassword()
                    .is_ok_and(windows_core::BOOL::as_bool)
                {
                    return Err("Parola alanına UIA yazımı engellendi".to_owned());
                }
                let Ok(vp) =
                    focused.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                else {
                    return Ok(false);
                };
                if vp
                    .CurrentIsReadOnly()
                    .is_ok_and(windows_core::BOOL::as_bool)
                {
                    return Err("Hedef UIA alanı salt-okunur".to_owned());
                }
                // Refuse whole-field ValuePattern::SetValue if preceding/surrounding text exists
                // in the control after deleting the trigger, preventing accidental data loss.
                let Ok(existing_bstr) = vp.CurrentValue() else {
                    return Ok(false);
                };
                let existing_text = existing_bstr.to_string();
                if !should_apply_uia_set_value(Some(existing_text.as_str())) {
                    return Ok(false);
                }
                vp.SetValue(&BSTR::from(text))
                    .map_err(|e| format!("UIA ValuePattern::SetValue başarısız: {e}"))?;
                Ok(true)
            })();

            if did_init {
                CoUninitialize();
            }
            res
        }
    }

    static SNIPPET_HUNG_GUARD: OnceLock<crate::detection::uia_worker::HungHwndGuard> =
        OnceLock::new();

    #[allow(unsafe_code)]
    #[must_use]
    pub fn probe_focused_edit_state() -> FocusedEditProbe {
        probe_focused_edit_state_for_hwnd(current_foreground_root_hwnd())
    }

    #[allow(unsafe_code)]
    #[must_use]
    pub fn probe_focused_edit_state_for_hwnd(fg_hwnd: isize) -> FocusedEditProbe {
        let hung = SNIPPET_HUNG_GUARD.get_or_init(crate::detection::uia_worker::HungHwndGuard::default);
        if fg_hwnd != 0 && hung.is_backed_off(fg_hwnd, Instant::now()) {
            return FocusedEditProbe::default();
        }
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let did_init = hr.is_ok();
            if !did_init && hr != RPC_E_CHANGED_MODE {
                return FocusedEditProbe::default();
            }

            let t0 = Instant::now();
            let probe = (|| -> FocusedEditProbe {
                let Ok(uia): Result<IUIAutomation, _> =
                    CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                        .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))
                else {
                    return FocusedEditProbe::default();
                };
                if let Ok(u2) = uia.cast::<IUIAutomation2>() {
                    let _ = u2.SetConnectionTimeout(120);
                    let _ = u2.SetTransactionTimeout(150);
                }
                let Ok(focused) = uia.GetFocusedElement() else {
                    return FocusedEditProbe::default();
                };
                let ct = focused.CurrentControlType().map_or(0, |id| id.0);
                let enabled = focused
                    .CurrentIsEnabled()
                    .is_ok_and(windows_core::BOOL::as_bool);
                let is_password = focused
                    .CurrentIsPassword()
                    .is_ok_and(windows_core::BOOL::as_bool);
                let vp = focused
                    .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                    .ok();
                let is_readonly = vp
                    .as_ref()
                    .is_some_and(|v| v.CurrentIsReadOnly().is_ok_and(windows_core::BOOL::as_bool));
                let has_text_pattern = focused
                    .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
                    .is_ok();

                let non_text_control = matches!(
                    ct,
                    50000 | 50002 | 50005 | 50007 | 50009 | 50010 | 50011 | 50013 | 50019 | 50024
                );
                let editable_by_ct = matches!(ct, 50003 | 50004)
                    || (ct == 50030 && (vp.is_some() || has_text_pattern))
                    || (!non_text_control && (vp.is_some() || has_text_pattern || is_password));

                FocusedEditProbe {
                    found: true,
                    is_editable: enabled && !is_readonly && editable_by_ct,
                    is_readonly,
                    is_password,
                    control_type_id: ct,
                }
            })();

            if t0.elapsed() > Duration::from_millis(240) && fg_hwnd != 0 {
                hung.record_timeout(fg_hwnd, Instant::now());
            }
            if did_init {
                CoUninitialize();
            }
            probe
        }
    }

    #[allow(unsafe_code)]
    #[must_use]
    pub fn focused_caret_or_focus_rect(
        target_hwnd: isize,
    ) -> Option<crate::detection::classifier::ScreenRect> {
        use crate::detection::classifier::ScreenRect;

        unsafe {
            let hwnd = if target_hwnd != 0 {
                target_hwnd as windows_sys::Win32::Foundation::HWND
            } else {
                windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow()
            };
            if hwnd.is_null() {
                return None;
            }
            let tid = GetWindowThreadProcessId(hwnd, std::ptr::null_mut());
            if tid == 0 {
                return None;
            }
            let mut gti = GUITHREADINFO {
                cbSize: u32::try_from(std::mem::size_of::<GUITHREADINFO>()).unwrap_or(72),
                ..std::mem::zeroed()
            };
            if GetGUIThreadInfo(tid, &raw mut gti) == 0 {
                return None;
            }
            if !gti.hwndCaret.is_null()
                && (gti.rcCaret.right > gti.rcCaret.left || gti.rcCaret.bottom > gti.rcCaret.top)
            {
                let mut tl = POINT {
                    x: gti.rcCaret.left,
                    y: gti.rcCaret.top,
                };
                let mut br = POINT {
                    x: gti.rcCaret.right,
                    y: gti.rcCaret.bottom,
                };
                if ClientToScreen(gti.hwndCaret, &raw mut tl) != 0
                    && ClientToScreen(gti.hwndCaret, &raw mut br) != 0
                {
                    return Some(ScreenRect {
                        left: tl.x,
                        top: tl.y,
                        right: br.x.max(tl.x + 2),
                        bottom: br.y.max(tl.y + 16),
                    });
                }
            }
            if !gti.hwndFocus.is_null() {
                let mut rc = RECT::default();
                if windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect(
                    gti.hwndFocus,
                    &raw mut rc,
                ) != 0
                    && rc.right > rc.left
                    && rc.bottom > rc.top
                {
                    return Some(ScreenRect {
                        left: rc.left,
                        top: rc.top,
                        right: rc.left + 8,
                        bottom: (rc.top + 24).min(rc.bottom),
                    });
                }
            }
            None
        }
    }

    #[allow(unsafe_code)]
    #[must_use]
    pub fn focused_runtime_id_hash() -> Option<u64> {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let did_init = hr.is_ok();
            if !did_init && hr != RPC_E_CHANGED_MODE {
                return None;
            }

            let out = (|| -> Option<u64> {
                let uia: IUIAutomation =
                    CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                        .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))
                        .ok()?;
                let focused = uia.GetFocusedElement().ok()?;
                let psa: *mut SAFEARRAY = focused.GetRuntimeId().ok()?;
                if psa.is_null() {
                    return None;
                }
                let lb = SafeArrayGetLBound(psa, 1).ok();
                let ub = SafeArrayGetUBound(psa, 1).ok();
                let mut hash = 0xcbf2_9ce4_8422_2325_u64;
                if let (Some(l), Some(u)) = (lb, ub)
                    && u >= l
                {
                    let len = usize::try_from(u - l + 1).unwrap_or(0);
                    let mut data_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
                    if len > 0 && SafeArrayAccessData(psa, &raw mut data_ptr).is_ok() {
                        if !data_ptr.is_null() {
                            let ints = std::slice::from_raw_parts(data_ptr.cast::<i32>(), len);
                            for &v in ints {
                                for b in v.to_le_bytes() {
                                    hash ^= u64::from(b);
                                    hash = hash.wrapping_mul(0x0100_0000_01b3);
                                }
                            }
                        }
                        let _ = SafeArrayUnaccessData(psa);
                    }
                }
                let _ = SafeArrayDestroy(psa);
                Some(hash)
            })();

            if did_init {
                CoUninitialize();
            }
            out
        }
    }

    /// Bounded read-only scan of editable UIA controls (Edit/ComboBox/Document) inside `target_hwnd`.
    /// Never reads `UIA_ValueValuePropertyId` or passwords; only structural labels and attributes.
    #[allow(unsafe_code, clippy::too_many_lines)]
    #[must_use]
    pub fn discover_window_form_fields(
        target_hwnd: isize,
        max_fields: usize,
    ) -> Vec<UiaFormFieldInfo> {
        let mut out = Vec::new();
        if max_fields == 0 {
            return out;
        }
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let did_init = hr.is_ok();
            if !did_init && hr != RPC_E_CHANGED_MODE {
                return out;
            }

            let t0 = Instant::now();
            let _ = (|| -> Option<()> {
                let uia: IUIAutomation =
                    CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                        .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))
                        .ok()?;
                if let Ok(u2) = uia.cast::<IUIAutomation2>() {
                    let _ = u2.SetConnectionTimeout(120);
                    let _ = u2.SetTransactionTimeout(150);
                }
                let root: IUIAutomationElement = if target_hwnd != 0 {
                    uia.ElementFromHandle(HWND(target_hwnd as *mut std::ffi::c_void))
                        .ok()?
                } else {
                    uia.GetFocusedElement().ok()?
                };
                let walker = uia.ControlViewWalker().ok()?;
                let mut stack: Vec<(IUIAutomationElement, u8)> = vec![(root, 0)];
                let mut visited = 0usize;

                while let Some((el, depth)) = stack.pop() {
                    if visited >= 180
                        || out.len() >= max_fields
                        || t0.elapsed() > Duration::from_millis(180)
                    {
                        break;
                    }
                    visited += 1;

                    let ct = el.CurrentControlType().map_or(0, |id| id.0);
                    let enabled = el.CurrentIsEnabled().is_ok_and(windows_core::BOOL::as_bool);
                    let offscreen = el
                        .CurrentIsOffscreen()
                        .is_ok_and(windows_core::BOOL::as_bool);
                    if enabled && !offscreen && matches!(ct, 50003 | 50004 | 50030) {
                        let vp = el
                            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                            .ok();
                        let is_readonly = vp.as_ref().is_some_and(|v| {
                            v.CurrentIsReadOnly().is_ok_and(windows_core::BOOL::as_bool)
                        });
                        if !is_readonly && (ct != 50030 || vp.is_some()) {
                            let name = el.CurrentName().map(|b| b.to_string()).unwrap_or_default();
                            let automation_id = el
                                .CurrentAutomationId()
                                .map(|b| b.to_string())
                                .unwrap_or_default();
                            let help_text = el
                                .GetCurrentPropertyValue(UIA_HelpTextPropertyId)
                                .ok()
                                .and_then(|v| BSTR::try_from(&v).ok())
                                .map(|b| b.to_string())
                                .unwrap_or_default();
                            let is_password = el
                                .CurrentIsPassword()
                                .is_ok_and(windows_core::BOOL::as_bool);
                            if !name.trim().is_empty()
                                || !automation_id.trim().is_empty()
                                || !help_text.trim().is_empty()
                                || is_password
                            {
                                out.push(UiaFormFieldInfo {
                                    name: name.trim().to_owned(),
                                    automation_id: automation_id.trim().to_owned(),
                                    help_text: help_text.trim().to_owned(),
                                    control_type_id: ct,
                                    is_password,
                                });
                            }
                        }
                    }

                    if depth < 9 {
                        let mut children = Vec::new();
                        if let Ok(mut cur) = walker.GetFirstChildElement(&el) {
                            loop {
                                if children.len() >= 40 {
                                    break;
                                }
                                let sibling_el = walker.GetNextSiblingElement(&cur).ok();
                                children.push(cur);
                                let Some(child_el) = sibling_el else {
                                    break;
                                };
                                cur = child_el;
                            }
                        }
                        for child in children.into_iter().rev() {
                            stack.push((child, depth + 1));
                        }
                    }
                }
                Some(())
            })();

            if did_init {
                CoUninitialize();
            }
            out
        }
    }

    static ABORT_EPOCH_TARGET: AtomicIsize = AtomicIsize::new(0);
    static TAB_CHAIN_SERIAL: Mutex<()> = Mutex::new(());

    #[allow(unsafe_code)]
    unsafe extern "system" fn tab_abort_kbd_proc(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if code >= 0 && lparam != 0 {
            let msg = u32::try_from(wparam).unwrap_or(0);
            if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
                let kb = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
                let injected = (kb.flags & LLKHF_INJECTED) != 0;
                if !injected && kb.dwExtraInfo != PANOM_SYNTHETIC_TAG {
                    let ptr = ABORT_EPOCH_TARGET.load(Ordering::Acquire);
                    if ptr != 0 {
                        let epoch = unsafe { &*(ptr as *const AtomicU64) };
                        epoch.fetch_add(1, Ordering::AcqRel);
                    }
                }
            }
        }
        unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
    }

    pub struct TabChainKeyAbortGuard {
        tid: u32,
        stop: Arc<AtomicBool>,
        epoch_ptr_keepalive: Arc<AtomicU64>,
        handle: Option<JoinHandle<()>>,
        _serial_guard: MutexGuard<'static, ()>,
    }

    impl TabChainKeyAbortGuard {
        #[must_use]
        pub fn arm(abort_epoch: Arc<AtomicU64>) -> Self {
            let serial_guard = TAB_CHAIN_SERIAL
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let stop = Arc::new(AtomicBool::new(false));
            let stop_bg = Arc::clone(&stop);
            let epoch_raw = Arc::as_ptr(&abort_epoch) as isize;
            ABORT_EPOCH_TARGET.store(epoch_raw, Ordering::Release);

            let (tx, rx) = mpsc::sync_channel::<u32>(1);
            let handle = thread::Builder::new()
                .name("panom-tab-abort-hook".to_owned())
                .spawn(move || {
                    #[allow(unsafe_code)]
                    unsafe {
                        let tid = GetCurrentThreadId();
                        // Create thread message queue BEFORE sending tid so Drop's WM_QUIT never races.
                        let mut dummy = MSG::default();
                        let _ = PeekMessageW(&raw mut dummy, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
                        let hmod = GetModuleHandleW(std::ptr::null());
                        let hook: HHOOK =
                            SetWindowsHookExW(WH_KEYBOARD_LL, Some(tab_abort_kbd_proc), hmod, 0);
                        let _ = tx.send(tid);
                        if hook.is_null() {
                            return;
                        }
                        let mut msg = MSG::default();
                        while !stop_bg.load(Ordering::Acquire) {
                            let r = GetMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0);
                            if r <= 0 || msg.message == WM_QUIT {
                                break;
                            }
                            let _ = TranslateMessage(&raw const msg);
                            DispatchMessageW(&raw const msg);
                        }
                        let _ = UnhookWindowsHookEx(hook);
                    }
                })
                .ok();
            let tid = rx.recv().unwrap_or(0);
            Self {
                tid,
                stop,
                epoch_ptr_keepalive: abort_epoch,
                handle,
                _serial_guard: serial_guard,
            }
        }
    }

    impl Drop for TabChainKeyAbortGuard {
        fn drop(&mut self) {
            ABORT_EPOCH_TARGET.store(0, Ordering::Release);
            let _ = &self.epoch_ptr_keepalive;
            self.stop.store(true, Ordering::Release);
            if self.tid != 0 {
                #[allow(unsafe_code)]
                unsafe {
                    let _ = PostThreadMessageW(self.tid, WM_QUIT, 0, 0);
                }
            }
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod platform {
    use std::sync::Arc;
    use std::sync::atomic::AtomicU64;

    use super::{AutomationFlowKey, FocusedEditProbe, UiaFormFieldInfo};

    #[must_use]
    pub const fn probe_focused_edit_state() -> FocusedEditProbe {
        FocusedEditProbe {
            found: false,
            is_editable: false,
            is_readonly: false,
            is_password: false,
            control_type_id: 0,
        }
    }

    #[must_use]
    pub const fn probe_focused_edit_state_for_hwnd(_fg_hwnd: isize) -> FocusedEditProbe {
        probe_focused_edit_state()
    }

    #[must_use]
    pub const fn focused_caret_or_focus_rect(
        _target_hwnd: isize,
    ) -> Option<crate::detection::classifier::ScreenRect> {
        None
    }

    #[must_use]
    pub const fn current_foreground_root_hwnd() -> isize {
        0
    }

    pub fn send_flow_keys(_flow: AutomationFlowKey) -> Result<(), String> {
        Err("Otomasyon tuş enjeksiyonu yalnızca Windows ortamında etkindir".to_owned())
    }

    pub fn try_set_focused_uia_value(_text: &str) -> Result<bool, String> {
        Ok(false)
    }

    #[must_use]
    pub const fn focused_runtime_id_hash() -> Option<u64> {
        None
    }

    #[must_use]
    pub const fn discover_window_form_fields(
        _target_hwnd: isize,
        _max_fields: usize,
    ) -> Vec<super::UiaFormFieldInfo> {
        Vec::new()
    }

    pub struct TabChainKeyAbortGuard;

    impl TabChainKeyAbortGuard {
        #[must_use]
        pub fn arm(_abort_epoch: Arc<AtomicU64>) -> Self {
            Self
        }
    }
}

#[cfg(test)]
pub use platform::should_apply_uia_set_value;
pub use platform::{
    TabChainKeyAbortGuard, current_foreground_root_hwnd, discover_window_form_fields,
    focused_caret_or_focus_rect, focused_runtime_id_hash, probe_focused_edit_state,
    probe_focused_edit_state_for_hwnd, send_flow_keys, try_set_focused_uia_value,
};

pub fn send_select_all() -> Result<(), String> {
    crate::paste::injector::send_ctrl_key_chord(0x41)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitAbortOutcome {
    Ready,
    FocusChanged,
    UserInterrupted,
}

/// Adaptive event-driven settle: sleeps in 8 ms steps, aborting immediately on focus shift or
/// hardware input (`abort_epoch`), and returns early once UIA focused element changes after `min_dispatch_ms`.
pub fn wait_for_focus_shift_or_abort<F>(
    target_root_hwnd: isize,
    prev_runtime_hash: Option<u64>,
    min_dispatch_ms: u64,
    max_wait_ms: u64,
    should_abort: F,
) -> WaitAbortOutcome
where
    F: Fn() -> bool,
{
    let start = Instant::now();
    let max_dur = Duration::from_millis(max_wait_ms);
    let min_dur = Duration::from_millis(min_dispatch_ms);

    loop {
        if should_abort() {
            return WaitAbortOutcome::UserInterrupted;
        }
        if target_root_hwnd != 0 {
            let cur_fg = current_foreground_root_hwnd();
            if cur_fg != 0 && cur_fg != target_root_hwnd {
                return WaitAbortOutcome::FocusChanged;
            }
        }
        let elapsed = start.elapsed();
        if elapsed >= max_dur {
            return WaitAbortOutcome::Ready;
        }
        if elapsed >= min_dur
            && let Some(prev_hash) = prev_runtime_hash
            && let Some(now_hash) = focused_runtime_id_hash()
            && now_hash != prev_hash
        {
            return WaitAbortOutcome::Ready;
        }
        let rem = max_dur.saturating_sub(elapsed);
        thread::sleep(rem.min(Duration::from_millis(8)));
    }
}
