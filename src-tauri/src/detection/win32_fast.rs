use super::classifier::{FieldKind, ScreenRect};

/// Result of zero-COM Layer 0 + Layer 1 Win32 fast probe (`< 0.15 ms`).
#[derive(Debug, Clone)]
pub enum FastProbeOutcome {
    RejectShell {
        hwnd: isize,
        process_name: Option<String>,
        window_title: Option<String>,
        reason: String,
    },
    RejectSelfWindow,
    AcceptNativeEdit {
        hwnd: isize,
        process_name: Option<String>,
        window_title: Option<String>,
        is_password: bool,
        field_kind: FieldKind,
        caret_rect: Option<ScreenRect>,
        reason: String,
    },
    RejectReadOnlyNativeEdit {
        hwnd: isize,
        process_name: Option<String>,
        window_title: Option<String>,
        reason: String,
    },
    NeedsUia {
        process_name: Option<String>,
        window_class: String,
        window_title: Option<String>,
        hwnd: isize,
    },
}

#[cfg(target_os = "windows")]
mod win32_impl {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GA_ROOT, GUITHREADINFO, GWL_STYLE, GetAncestor, GetClassNameW, GetForegroundWindow,
        GetGUIThreadInfo, GetWindowLongW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
        WindowFromPoint,
    };

    use super::super::classifier::{FieldKind, ScreenRect, is_shell_window_class};
    use super::FastProbeOutcome;
    use crate::input::system_guard::query_process_info_by_pid;
    use crate::logging::PrivacySanitizer;

    const ES_PASSWORD: u32 = 0x0020;
    const ES_READONLY: u32 = 0x0800;

    fn class_name_of(hwnd: HWND) -> String {
        let mut buf = [0u16; 128];
        #[allow(unsafe_code)]
        let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), 128) };
        if len <= 0 {
            return String::new();
        }
        let n = usize::try_from(len).unwrap_or(0).min(buf.len());
        OsString::from_wide(&buf[..n])
            .to_string_lossy()
            .into_owned()
    }

    fn sanitized_window_title(hwnd: HWND, same_proc_other_thread: bool) -> Option<String> {
        if hwnd.is_null() || same_proc_other_thread {
            return None;
        }
        let mut buf = [0u16; 160];
        #[allow(unsafe_code)]
        let raw_len = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), 160) };
        if raw_len <= 0 {
            return None;
        }
        let len = usize::try_from(raw_len).unwrap_or(0).min(buf.len());
        let raw = OsString::from_wide(&buf[..len])
            .to_string_lossy()
            .into_owned();
        let trimmed: String = PrivacySanitizer::global()
            .sanitize(raw.trim())
            .chars()
            .take(128)
            .collect();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    }

    pub(crate) fn point_in_hwnd_rect(hwnd: HWND, x: i32, y: i32) -> bool {
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        #[allow(unsafe_code)]
        let ok = unsafe { GetWindowRect(hwnd, &raw mut r) };
        ok != 0 && x >= r.left && x < r.right && y >= r.top && y < r.bottom
    }

    pub(crate) fn is_classic_edit_class(cls: &str) -> bool {
        cls.eq_ignore_ascii_case("Edit")
            || cls.eq_ignore_ascii_case("RICHEDIT50W")
            || cls.eq_ignore_ascii_case("RichEdit20W")
            || cls.eq_ignore_ascii_case("RichEdit20A")
            || cls.eq_ignore_ascii_case("RichEditD2DPT")
            || cls.eq_ignore_ascii_case("Scintilla")
    }

    fn query_gui_caret(tid: u32) -> (Option<HWND>, Option<ScreenRect>) {
        let mut gti = GUITHREADINFO {
            cbSize: u32::try_from(std::mem::size_of::<GUITHREADINFO>()).unwrap_or(72),
            ..Default::default()
        };
        #[allow(unsafe_code)]
        let ok = unsafe { GetGUIThreadInfo(tid, &raw mut gti) };
        if ok == 0 {
            return (None, None);
        }

        let focus_hwnd = if !gti.hwndCaret.is_null() {
            Some(gti.hwndCaret)
        } else if !gti.hwndFocus.is_null() {
            Some(gti.hwndFocus)
        } else {
            None
        };

        let caret_rect = if !gti.hwndCaret.is_null()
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
            #[allow(unsafe_code)]
            let mapped = unsafe {
                ClientToScreen(gti.hwndCaret, &raw mut tl) != 0
                    && ClientToScreen(gti.hwndCaret, &raw mut br) != 0
            };
            if mapped {
                Some(ScreenRect {
                    left: tl.x,
                    top: tl.y,
                    right: br.x,
                    bottom: br.y,
                })
            } else {
                let r: RECT = gti.rcCaret;
                Some(ScreenRect {
                    left: r.left,
                    top: r.top,
                    right: r.right,
                    bottom: r.bottom,
                })
            }
        } else {
            None
        };

        (focus_hwnd, caret_rect)
    }

    pub(crate) fn evaluate_native_edit_hwnd(
        hwnd: HWND,
        cls: &str,
        process_name: Option<String>,
        window_title: Option<String>,
        caret_rect: Option<ScreenRect>,
        from_caret: bool,
    ) -> FastProbeOutcome {
        #[allow(unsafe_code)]
        let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) }.cast_unsigned();
        if (style & ES_READONLY) != 0 {
            return FastProbeOutcome::RejectReadOnlyNativeEdit {
                hwnd: hwnd as isize,
                process_name,
                window_title,
                reason: "Katman-1 ret: Klasik Win32 Edit salt-okunur (ES_READONLY)".to_owned(),
            };
        }
        let is_password = (style & ES_PASSWORD) != 0;
        let field_kind = if is_password {
            FieldKind::Password
        } else if cls.eq_ignore_ascii_case("Scintilla") {
            FieldKind::CodeEditor
        } else if cls.to_ascii_lowercase().contains("richedit") {
            FieldKind::RichText
        } else {
            FieldKind::PlainText
        };
        let reason = if from_caret {
            "Katman-1 hızlı kabul: Aktif Win32 caret penceresi"
        } else {
            "Katman-1 hızlı kabul (<0.15 ms): Doğal Win32 Edit/RichEdit"
        };
        FastProbeOutcome::AcceptNativeEdit {
            hwnd: hwnd as isize,
            process_name,
            window_title,
            is_password,
            field_kind,
            caret_rect,
            reason: reason.to_owned(),
        }
    }

    /// Runs Layer 0 + Layer 1 Win32 fast probe without any COM overhead.
    #[must_use]
    pub fn probe_fast(x: i32, y: i32, allow_self_window: bool) -> FastProbeOutcome {
        #[allow(unsafe_code)]
        let hwnd = unsafe { WindowFromPoint(POINT { x, y }) };
        if hwnd.is_null() {
            return FastProbeOutcome::NeedsUia {
                process_name: None,
                window_class: String::new(),
                window_title: None,
                hwnd: 0,
            };
        }

        #[allow(unsafe_code)]
        let root_hwnd = unsafe { GetAncestor(hwnd, GA_ROOT) };
        let leaf_class = class_name_of(hwnd);
        let root_class = if root_hwnd.is_null() {
            String::new()
        } else {
            class_name_of(root_hwnd)
        };
        let mut pid: u32 = 0;
        #[allow(unsafe_code)]
        let tid = unsafe { GetWindowThreadProcessId(hwnd, &raw mut pid) };
        let (process_name, _) = query_process_info_by_pid(pid);

        #[allow(unsafe_code)]
        let self_pid = unsafe { GetCurrentProcessId() };
        if !allow_self_window && pid != 0 && pid == self_pid {
            return FastProbeOutcome::RejectSelfWindow;
        }

        #[allow(unsafe_code)]
        let same_proc_other_thread =
            pid != 0 && pid == self_pid && tid != 0 && tid != unsafe { GetCurrentThreadId() };
        let title_hwnd = if root_hwnd.is_null() { hwnd } else { root_hwnd };
        let window_title = sanitized_window_title(title_hwnd, same_proc_other_thread);

        if is_shell_window_class(&leaf_class) || is_shell_window_class(&root_class) {
            return FastProbeOutcome::RejectShell {
                hwnd: hwnd as isize,
                process_name,
                window_title,
                reason: "Katman-0 hızlı ret: Masaüstü / Görev Çubuğu kabuğu".to_owned(),
            };
        }

        if is_classic_edit_class(&leaf_class) {
            let (_, caret_rect) = if tid != 0 {
                query_gui_caret(tid)
            } else {
                (None, None)
            };
            return evaluate_native_edit_hwnd(
                hwnd,
                &leaf_class,
                process_name,
                window_title,
                caret_rect,
                false,
            );
        }

        if tid != 0 {
            let (caret_hwnd_opt, caret_rect) = query_gui_caret(tid);
            if let Some(caret_hwnd) = caret_hwnd_opt
                && point_in_hwnd_rect(caret_hwnd, x, y)
            {
                let caret_cls = class_name_of(caret_hwnd);
                if is_classic_edit_class(&caret_cls) {
                    return evaluate_native_edit_hwnd(
                        caret_hwnd,
                        &caret_cls,
                        process_name,
                        window_title,
                        caret_rect,
                        true,
                    );
                }
            }
        }

        FastProbeOutcome::NeedsUia {
            process_name,
            window_class: leaf_class,
            window_title,
            hwnd: hwnd as isize,
        }
    }

    /// Runs Layer 0 + Layer 1 fast probe against the current foreground/focused control (`Alt+V` path).
    #[must_use]
    pub fn probe_focused_fast(allow_self_window: bool) -> FastProbeOutcome {
        #[allow(unsafe_code)]
        let fg_hwnd = unsafe { GetForegroundWindow() };
        if fg_hwnd.is_null() {
            return FastProbeOutcome::NeedsUia {
                process_name: None,
                window_class: String::new(),
                window_title: None,
                hwnd: 0,
            };
        }

        #[allow(unsafe_code)]
        let root_hwnd = unsafe { GetAncestor(fg_hwnd, GA_ROOT) };
        let effective_root = if root_hwnd.is_null() {
            fg_hwnd
        } else {
            root_hwnd
        };
        let root_class = class_name_of(effective_root);
        let mut pid: u32 = 0;
        #[allow(unsafe_code)]
        let tid = unsafe { GetWindowThreadProcessId(effective_root, &raw mut pid) };
        let (process_name, _) = query_process_info_by_pid(pid);

        #[allow(unsafe_code)]
        let self_pid = unsafe { GetCurrentProcessId() };
        if !allow_self_window && pid != 0 && pid == self_pid {
            return FastProbeOutcome::RejectSelfWindow;
        }

        #[allow(unsafe_code)]
        let same_proc_other_thread =
            pid != 0 && pid == self_pid && tid != 0 && tid != unsafe { GetCurrentThreadId() };
        let window_title = sanitized_window_title(effective_root, same_proc_other_thread);

        if is_shell_window_class(&root_class) {
            return FastProbeOutcome::RejectShell {
                hwnd: effective_root as isize,
                process_name,
                window_title,
                reason: "Katman-0 hızlı ret: Masaüstü / Görev Çubuğu kabuğu".to_owned(),
            };
        }

        if tid != 0 {
            let (focus_hwnd_opt, caret_rect) = query_gui_caret(tid);
            if let Some(fhwnd) = focus_hwnd_opt {
                let fcls = class_name_of(fhwnd);
                if is_classic_edit_class(&fcls) {
                    return evaluate_native_edit_hwnd(
                        fhwnd,
                        &fcls,
                        process_name,
                        window_title,
                        caret_rect,
                        true,
                    );
                }
                return FastProbeOutcome::NeedsUia {
                    process_name,
                    window_class: if fcls.is_empty() { root_class } else { fcls },
                    window_title,
                    hwnd: fhwnd as isize,
                };
            }
        }

        FastProbeOutcome::NeedsUia {
            process_name,
            window_class: root_class,
            window_title,
            hwnd: effective_root as isize,
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
            TranslateMessage, WS_CHILD, WS_EX_NOACTIVATE, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
        };

        #[allow(unsafe_code)]
        unsafe fn spawn_child_edit(
            hinst: windows_sys::Win32::Foundation::HMODULE,
            parent: HWND,
            y: i32,
            extra_style: u32,
        ) -> HWND {
            let edit_cls: Vec<u16> = "EDIT\0".encode_utf16().collect();
            unsafe {
                CreateWindowExW(
                    0,
                    edit_cls.as_ptr(),
                    std::ptr::null(),
                    WS_CHILD | extra_style,
                    10,
                    y,
                    180,
                    28,
                    parent,
                    std::ptr::null_mut(),
                    hinst,
                    std::ptr::null(),
                )
            }
        }

        #[test]
        fn real_win32_edit_bounds_readonly_and_password_checks_work() {
            let popup_cls: Vec<u16> = "STATIC\0".encode_utf16().collect();
            #[allow(unsafe_code)]
            unsafe {
                let hinst = GetModuleHandleW(std::ptr::null());
                let parent = CreateWindowExW(
                    0,
                    popup_cls.as_ptr(),
                    std::ptr::null(),
                    WS_POPUP,
                    100,
                    100,
                    300,
                    200,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    hinst,
                    std::ptr::null(),
                );
                assert!(!parent.is_null());

                let ed_norm = spawn_child_edit(hinst, parent, 10, 0);
                let ed_pwd = spawn_child_edit(hinst, parent, 48, ES_PASSWORD);
                let ed_ro = spawn_child_edit(hinst, parent, 86, ES_READONLY);

                assert!(point_in_hwnd_rect(ed_norm, 120, 120));
                assert!(!point_in_hwnd_rect(ed_norm, 350, 250));

                assert!(matches!(
                    evaluate_native_edit_hwnd(
                        ed_norm,
                        "EDIT",
                        Some("notepad.exe".into()),
                        None,
                        None,
                        false
                    ),
                    FastProbeOutcome::AcceptNativeEdit {
                        is_password: false,
                        field_kind: FieldKind::PlainText,
                        ..
                    }
                ));
                assert!(matches!(
                    evaluate_native_edit_hwnd(
                        ed_pwd,
                        "EDIT",
                        Some("app.exe".into()),
                        None,
                        None,
                        false
                    ),
                    FastProbeOutcome::AcceptNativeEdit {
                        is_password: true,
                        field_kind: FieldKind::Password,
                        ..
                    }
                ));
                assert!(matches!(
                    evaluate_native_edit_hwnd(
                        ed_ro,
                        "EDIT",
                        Some("notepad.exe".into()),
                        None,
                        None,
                        false
                    ),
                    FastProbeOutcome::RejectReadOnlyNativeEdit { .. }
                ));

                let _ = DestroyWindow(parent);
            }
        }

        #[test]
        fn visible_win32_edit_end_to_end_probe_fast_accepts_and_rejects_readonly() {
            let _lock = crate::detection::WIN32_VISIBLE_TEST_LOCK
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let popup_cls: Vec<u16> = "STATIC\0".encode_utf16().collect();
            let edit_cls: Vec<u16> = "EDIT\0".encode_utf16().collect();
            #[allow(unsafe_code)]
            unsafe {
                let hinst = GetModuleHandleW(std::ptr::null());
                let parent = CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                    popup_cls.as_ptr(),
                    std::ptr::null(),
                    WS_POPUP | WS_VISIBLE,
                    40,
                    40,
                    240,
                    140,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    hinst,
                    std::ptr::null(),
                );
                assert!(!parent.is_null());

                let ed_norm = CreateWindowExW(
                    0,
                    edit_cls.as_ptr(),
                    std::ptr::null(),
                    WS_CHILD | WS_VISIBLE,
                    12,
                    12,
                    200,
                    32,
                    parent,
                    std::ptr::null_mut(),
                    hinst,
                    std::ptr::null(),
                );
                let ed_ro = CreateWindowExW(
                    0,
                    edit_cls.as_ptr(),
                    std::ptr::null(),
                    WS_CHILD | WS_VISIBLE | ES_READONLY,
                    12,
                    56,
                    200,
                    32,
                    parent,
                    std::ptr::null_mut(),
                    hinst,
                    std::ptr::null(),
                );
                assert!(!ed_norm.is_null());
                assert!(!ed_ro.is_null());

                let mut msg = std::mem::zeroed::<MSG>();
                while PeekMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    let _ = TranslateMessage(&raw const msg);
                    DispatchMessageW(&raw const msg);
                }

                let mut r_norm = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                let mut r_ro = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                assert_ne!(GetWindowRect(ed_norm, &raw mut r_norm), 0);
                assert_ne!(GetWindowRect(ed_ro, &raw mut r_ro), 0);

                let out_norm = probe_fast(
                    i32::midpoint(r_norm.left, r_norm.right),
                    i32::midpoint(r_norm.top, r_norm.bottom),
                    true,
                );
                assert!(
                    matches!(
                        out_norm,
                        FastProbeOutcome::AcceptNativeEdit {
                            is_password: false,
                            ..
                        }
                    ),
                    "expected AcceptNativeEdit from probe_fast, got {out_norm:?}"
                );

                let out_ro = probe_fast(
                    i32::midpoint(r_ro.left, r_ro.right),
                    i32::midpoint(r_ro.top, r_ro.bottom),
                    true,
                );
                assert!(
                    matches!(out_ro, FastProbeOutcome::RejectReadOnlyNativeEdit { .. }),
                    "expected RejectReadOnlyNativeEdit from probe_fast, got {out_ro:?}"
                );

                let _ = DestroyWindow(parent);
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod win32_impl {
    use super::FastProbeOutcome;

    #[must_use]
    pub const fn probe_fast(_x: i32, _y: i32, _allow_self_window: bool) -> FastProbeOutcome {
        FastProbeOutcome::NeedsUia {
            process_name: None,
            window_class: String::new(),
            window_title: None,
            hwnd: 0,
        }
    }

    #[must_use]
    pub const fn probe_focused_fast(_allow_self_window: bool) -> FastProbeOutcome {
        FastProbeOutcome::NeedsUia {
            process_name: None,
            window_class: String::new(),
            window_title: None,
            hwnd: 0,
        }
    }
}

pub use win32_impl::{probe_fast, probe_focused_fast};
