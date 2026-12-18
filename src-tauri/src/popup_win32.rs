use crate::detection::classifier::ScreenRect;

#[derive(Debug, Clone, Copy)]
pub struct AnchorSource {
    pub caret_rect: Option<ScreenRect>,
    pub element_rect: Option<ScreenRect>,
    pub cursor_x: i32,
    pub cursor_y: i32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PopupPlacement {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub logical_width: f64,
    pub logical_height: f64,
    pub monitor_scale: f64,
    pub flipped_x: bool,
    pub flipped_y: bool,
}

/// Computes Per-Monitor DPI v2 physical popup bounds (`caret_rect -> element_rect -> cursor`)
/// clamped inside `work_rect` so small screens (`1280x720 @ 150%`) and 4 corners never clip.
#[must_use]
#[allow(clippy::cast_possible_truncation)]
pub fn compute_popup_rect(
    anchor: AnchorSource,
    work_rect: ScreenRect,
    scale_factor: f64,
    desired_logical_w: f64,
    desired_logical_h: f64,
) -> PopupPlacement {
    compute_popup_rect_with_bounds(
        anchor,
        work_rect,
        scale_factor,
        desired_logical_w,
        desired_logical_h,
        (280.0, 320.0),
    )
}

/// Returns canonical `(logical_width, logical_height)` for popup size presets (`sm`, `md`, `lg`).
#[must_use]
pub fn popup_dimensions_for_size(size: &str) -> (f64, f64) {
    match size.trim() {
        "sm" => (340.0, 410.0),
        "lg" => (480.0, 600.0),
        _ => (384.0, 490.0),
    }
}

/// Resolves popup `(logical_width, logical_height)`, honoring persisted custom dimensions if set.
#[must_use]
pub fn resolve_popup_dimensions(
    size: &str,
    custom_w: Option<f64>,
    custom_h: Option<f64>,
) -> (f64, f64) {
    let (base_w, base_h) = popup_dimensions_for_size(size);
    let w = custom_w
        .filter(|v| v.is_finite())
        .map_or(base_w, |v| v.clamp(300.0, 760.0));
    let h = custom_h
        .filter(|v| v.is_finite())
        .map_or(base_h, |v| v.clamp(320.0, 860.0));
    (w, h)
}

#[must_use]
#[allow(clippy::cast_possible_truncation)]
fn resolve_clamped_popup_size(
    work_rect: ScreenRect,
    scale_factor: f64,
    desired_logical_w: f64,
    desired_logical_h: f64,
    min_logical: (f64, f64),
) -> (f64, f64, i32, i32, f64) {
    let scale = scale_factor.clamp(1.0, 4.0);
    let work_w = f64::from((work_rect.right - work_rect.left).max(320));
    let work_h = f64::from((work_rect.bottom - work_rect.top).max(240));

    let max_cap_w = if desired_logical_w > 420.0 {
        desired_logical_w.min(760.0)
    } else {
        420.0
    };
    let max_cap_h = if desired_logical_h > 520.0 {
        desired_logical_h.min(860.0)
    } else {
        520.0
    };
    let max_log_w = ((work_w / scale) * 0.90).clamp(min_logical.0, max_cap_w);
    let max_log_h = ((work_h / scale) * 0.88).clamp(min_logical.1, max_cap_h);
    let log_w = desired_logical_w.clamp(min_logical.0, max_log_w);
    let log_h = desired_logical_h.clamp(min_logical.1, max_log_h);

    let phys_w = (log_w * scale).round() as i32;
    let phys_h = (log_h * scale).round() as i32;
    (log_w, log_h, phys_w, phys_h, scale)
}

#[must_use]
#[allow(clippy::cast_possible_truncation)]
pub fn compute_pinned_popup_rect(
    pinned_x: i32,
    pinned_y: i32,
    work_rect: ScreenRect,
    scale_factor: f64,
    desired_logical_w: f64,
    desired_logical_h: f64,
) -> PopupPlacement {
    let (log_w, log_h, phys_w, phys_h, scale) = resolve_clamped_popup_size(
        work_rect,
        scale_factor,
        desired_logical_w,
        desired_logical_h,
        (300.0, 320.0),
    );
    let pad = (8.0 * scale).round() as i32;
    let max_x = (work_rect.right - phys_w - pad).max(work_rect.left + pad);
    let max_y = (work_rect.bottom - phys_h - pad).max(work_rect.top + pad);
    PopupPlacement {
        x: pinned_x.clamp(work_rect.left + pad, max_x),
        y: pinned_y.clamp(work_rect.top + pad, max_y),
        width: phys_w,
        height: phys_h,
        logical_width: log_w,
        logical_height: log_h,
        monitor_scale: scale,
        flipped_x: false,
        flipped_y: false,
    }
}

#[must_use]
#[allow(clippy::cast_possible_truncation)]
pub fn compute_popup_rect_with_bounds(
    anchor: AnchorSource,
    work_rect: ScreenRect,
    scale_factor: f64,
    desired_logical_w: f64,
    desired_logical_h: f64,
    min_logical: (f64, f64),
) -> PopupPlacement {
    let (log_w, log_h, phys_w, phys_h, scale) = resolve_clamped_popup_size(
        work_rect,
        scale_factor,
        desired_logical_w,
        desired_logical_h,
        min_logical,
    );
    let pad = (8.0 * scale).round() as i32;
    let gap = (8.0 * scale).round() as i32;

    let anchor_rect = anchor
        .caret_rect
        .or(anchor.element_rect)
        .unwrap_or(ScreenRect {
            left: anchor.cursor_x,
            top: anchor.cursor_y,
            right: anchor.cursor_x + 2,
            bottom: anchor.cursor_y + 16,
        });

    let mut x = anchor_rect.left;
    let mut flipped_x = false;
    if x + phys_w + pad > work_rect.right {
        let left_candidate = anchor_rect.right - phys_w;
        if left_candidate >= work_rect.left + pad {
            x = left_candidate;
        } else {
            x = work_rect.right - phys_w - pad;
        }
        flipped_x = true;
    }
    x = x.clamp(
        work_rect.left + pad,
        (work_rect.right - phys_w - pad).max(work_rect.left + pad),
    );

    let mut y = anchor_rect.bottom + gap;
    let mut flipped_y = false;
    if y + phys_h + pad > work_rect.bottom {
        let above_candidate = anchor_rect.top - phys_h - gap;
        if above_candidate >= work_rect.top + pad {
            y = above_candidate;
        } else {
            y = work_rect.bottom - phys_h - pad;
        }
        flipped_y = true;
    }
    y = y.clamp(
        work_rect.top + pad,
        (work_rect.bottom - phys_h - pad).max(work_rect.top + pad),
    );

    PopupPlacement {
        x,
        y,
        width: phys_w,
        height: phys_h,
        logical_width: log_w,
        logical_height: log_h,
        monitor_scale: scale,
        flipped_x,
        flipped_y,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopupKeyAction {
    Escape,
    FocusSearch,
    TogglePrivacyBlur,
    ArrowUp,
    ArrowDown,
    ResizeShorter,
    ResizeTaller,
    PrevCategory,
    NextCategory,
    SwitchTab,
    CopySelected,
    QuickEditSelected,
    JumpCategory {
        index: usize,
    },
    ShiftArrowUp,
    ShiftArrowDown,
    Home,
    End,
    Back,
    TogglePeek,
    TogglePinSelected,
    TrashSelected,
    SaveClipAsNote,
    PasteAllBlocks,
    StartTabChain,
    Confirm {
        plain_text_only: bool,
        with_enter: bool,
    },
    PasteSlot {
        slot_index: usize,
        plain_text_only: bool,
        with_enter: bool,
    },
}

#[must_use]
const fn classify_slot_key(vk: u32, shift_held: bool, ctrl_held: bool) -> Option<PopupKeyAction> {
    let slot_index = match vk {
        0x31..=0x39 => (vk - 0x31) as usize,
        0x61..=0x69 => (vk - 0x61) as usize,
        _ => return None,
    };
    Some(PopupKeyAction::PasteSlot {
        slot_index,
        plain_text_only: shift_held,
        with_enter: ctrl_held,
    })
}

/// Classifies keys pressed while the non-activating popup is visible.
/// Shared base used by both `MiniPopup` and `SnippetPicker`.
#[must_use]
pub fn classify_popup_key(
    vk: u32,
    shift_held: bool,
    ctrl_alt_win_held: bool,
    search_focus_active: bool,
) -> Option<PopupKeyAction> {
    if search_focus_active || ctrl_alt_win_held {
        return None;
    }
    match vk {
        0x1B => Some(PopupKeyAction::Escape),
        0x6F => Some(PopupKeyAction::FocusSearch),
        0xBF if !shift_held => Some(PopupKeyAction::FocusSearch),
        _ => classify_slot_key(vk, shift_held, false),
    }
}

/// Classifies keys for the Snippet Picker (`ArrowUp`/`ArrowDown`/`Enter`/`1..9`/`Esc`/`Alt+B`).
/// When `prompt_focus_active` is true (`{{girdi:...}}` input has focus), only `Esc` & `Alt+B`
/// are intercepted so typing digits/Enter inside prompt inputs works naturally.
#[allow(clippy::fn_params_excessive_bools)]
#[must_use]
pub fn classify_picker_key_with_mods(
    vk: u32,
    shift_held: bool,
    ctrl_held: bool,
    alt_held: bool,
    win_held: bool,
    prompt_focus_active: bool,
) -> Option<PopupKeyAction> {
    if vk == 0x42 && alt_held && !ctrl_held && !shift_held && !win_held {
        return Some(PopupKeyAction::TogglePrivacyBlur);
    }
    if vk == 0x1B && !ctrl_held && !alt_held && !win_held {
        return Some(PopupKeyAction::Escape);
    }
    if prompt_focus_active || ctrl_held || alt_held || win_held {
        return None;
    }
    match vk {
        0x26 if shift_held => Some(PopupKeyAction::ShiftArrowUp),
        0x28 if shift_held => Some(PopupKeyAction::ShiftArrowDown),
        0x26 => Some(PopupKeyAction::ArrowUp),
        0x28 => Some(PopupKeyAction::ArrowDown),
        0x71 if !shift_held => Some(PopupKeyAction::QuickEditSelected),
        0x0D => Some(PopupKeyAction::Confirm {
            plain_text_only: shift_held,
            with_enter: false,
        }),
        _ => classify_popup_key(vk, shift_held, false, false),
    }
}

/// Classifies keys for the non-activating `MiniPopup` (FAZ-34 + FAZ-37).
/// - `Alt+B`: toggle privacy blur even when search box is focused
/// - `Ctrl+1..9`: instant paste+Enter slot even while typing in search box
/// - Unfocused mode (`search_focus_active == false`): `1..9` (+Shift=plain), `ArrowUp/Down`,
///   `ArrowLeft/Right` (category switch), `Home/End`, `Backspace` (back),
///   `Space` (peek), `P` (pin), `Delete` (trash), `Ctrl+S`/`Ctrl+N` (save clip as note),
///   `Enter` (+Shift=plain, +Ctrl=autoEnter, +Alt=pasteAll, +Ctrl+Shift=tabChain)
#[allow(clippy::fn_params_excessive_bools)]
#[must_use]
pub fn classify_popup_key_with_mods(
    vk: u32,
    shift_held: bool,
    ctrl_held: bool,
    alt_held: bool,
    win_held: bool,
    search_focus_active: bool,
) -> Option<PopupKeyAction> {
    if vk == 0x42 && alt_held && !ctrl_held && !shift_held && !win_held {
        return Some(PopupKeyAction::TogglePrivacyBlur);
    }
    if vk == 0x0D && alt_held && !ctrl_held && !shift_held && !win_held && !search_focus_active {
        return Some(PopupKeyAction::PasteAllBlocks);
    }
    if alt_held && !ctrl_held && !shift_held && !win_held && !search_focus_active {
        if let Some(PopupKeyAction::PasteSlot { slot_index, .. }) =
            classify_slot_key(vk, false, false)
        {
            return Some(PopupKeyAction::JumpCategory { index: slot_index });
        }
    }
    if alt_held || win_held {
        return None;
    }
    if ctrl_held {
        if let Some(slot) = classify_slot_key(vk, shift_held, true) {
            return Some(slot);
        }
        if !search_focus_active && vk == 0x0D {
            if shift_held {
                return Some(PopupKeyAction::StartTabChain);
            }
            return Some(PopupKeyAction::Confirm {
                plain_text_only: false,
                with_enter: true,
            });
        }
        if !search_focus_active && !shift_held && (vk == 0x53 || vk == 0x4E) {
            return Some(PopupKeyAction::SaveClipAsNote);
        }
        if !search_focus_active && !shift_held && vk == 0x43 {
            return Some(PopupKeyAction::CopySelected);
        }
        if !search_focus_active && !shift_held && vk == 0x26 {
            return Some(PopupKeyAction::ResizeShorter);
        }
        if !search_focus_active && !shift_held && vk == 0x28 {
            return Some(PopupKeyAction::ResizeTaller);
        }
        return None;
    }
    if search_focus_active {
        return None;
    }
    match vk {
        0x26 if shift_held => Some(PopupKeyAction::ShiftArrowUp),
        0x28 if shift_held => Some(PopupKeyAction::ShiftArrowDown),
        0x26 => Some(PopupKeyAction::ArrowUp),
        0x28 => Some(PopupKeyAction::ArrowDown),
        0x71 if !shift_held => Some(PopupKeyAction::QuickEditSelected),
        0x25 => Some(PopupKeyAction::PrevCategory),
        0x27 => Some(PopupKeyAction::NextCategory),
        0x09 if !shift_held => Some(PopupKeyAction::SwitchTab),
        0x24 => Some(PopupKeyAction::Home),
        0x23 => Some(PopupKeyAction::End),
        0x08 => Some(PopupKeyAction::Back),
        0x20 if !shift_held => Some(PopupKeyAction::TogglePeek),
        0x50 if !shift_held => Some(PopupKeyAction::TogglePinSelected),
        0x2E if !shift_held => Some(PopupKeyAction::TrashSelected),
        0x0D => Some(PopupKeyAction::Confirm {
            plain_text_only: shift_held,
            with_enter: false,
        }),
        _ => classify_popup_key(vk, shift_held, false, false),
    }
}

#[cfg(target_os = "windows")]
mod win32_impl {
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, mpsc};
    use std::thread::{self, JoinHandle};
    use std::time::{SystemTime, UNIX_EPOCH};

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    };
    use windows_sys::Win32::UI::Shell::{
        DefSubclassProc, GetWindowSubclass, RemoveWindowSubclass, SetWindowSubclass,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, CallNextHookEx, DispatchMessageW, EnumChildWindows, GWL_EXSTYLE,
        GetClassNameW, GetForegroundWindow, GetMessageW, GetWindowLongPtrW,
        GetWindowThreadProcessId, HHOOK, HWND_TOPMOST, IsIconic, IsWindow, IsWindowVisible,
        KBDLLHOOKSTRUCT, LLKHF_INJECTED, LWA_ALPHA, MA_NOACTIVATE, MSG, PM_NOREMOVE, PeekMessageW,
        PostThreadMessageW, SW_SHOW, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetForegroundWindow,
        SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, SetWindowsHookExW, ShowWindow,
        TranslateMessage, UnhookWindowsHookEx, WA_INACTIVE, WH_KEYBOARD_LL, WM_ACTIVATE,
        WM_KEYDOWN, WM_KEYUP, WM_MOUSEACTIVATE, WM_NCDESTROY, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
        WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    };

    use super::{
        AnchorSource, PopupKeyAction, PopupPlacement, classify_picker_key_with_mods,
        classify_popup_key_with_mods, compute_popup_rect, compute_popup_rect_with_bounds,
    };
    use crate::detection::classifier::ScreenRect;
    use crate::paste::injector::{ensure_target_foreground, resolve_root_hwnd};

    const POPUP_SUBCLASS_ID: usize = 0x5041_0301;
    const POPUP_CHILD_SUBCLASS_ID: usize = 0x5041_0302;
    const OUTSIDE_DISMISS_GRACE_MS: u64 = 250;

    fn now_epoch_ms() -> u64 {
        u64::try_from(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_millis()),
        )
        .unwrap_or(0)
    }

    pub struct PopupRuntimeGuard {
        pub target_hwnd: AtomicIsize,
        pub search_focus_active: AtomicBool,
        pub ghost_peek_active: AtomicBool,
        pub sticky_open: AtomicBool,
        pub visible: AtomicBool,
        pub shown_at_ms: AtomicU64,
        pub subclassed_hwnd: AtomicIsize,
        pub popup_rect: Mutex<ScreenRect>,
    }

    impl Default for PopupRuntimeGuard {
        fn default() -> Self {
            Self {
                target_hwnd: AtomicIsize::new(0),
                search_focus_active: AtomicBool::new(false),
                ghost_peek_active: AtomicBool::new(false),
                sticky_open: AtomicBool::new(false),
                visible: AtomicBool::new(false),
                shown_at_ms: AtomicU64::new(0),
                subclassed_hwnd: AtomicIsize::new(0),
                popup_rect: Mutex::new(ScreenRect {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                }),
            }
        }
    }

    impl PopupRuntimeGuard {
        pub fn mark_hidden(&self) {
            self.visible.store(false, Ordering::Release);
            self.search_focus_active.store(false, Ordering::Release);
            self.ghost_peek_active.store(false, Ordering::Release);
            self.sticky_open.store(false, Ordering::Release);
        }

        #[must_use]
        pub fn should_dismiss_on_pointer_down(&self, x: i32, y: i32) -> bool {
            if !self.visible.load(Ordering::Acquire) || self.sticky_open.load(Ordering::Acquire) {
                return false;
            }
            let elapsed = now_epoch_ms().saturating_sub(self.shown_at_ms.load(Ordering::Acquire));
            if elapsed < OUTSIDE_DISMISS_GRACE_MS {
                return false;
            }
            let Ok(rect) = self.popup_rect.lock() else {
                return false;
            };
            x < rect.left || x >= rect.right || y < rect.top || y >= rect.bottom
        }

        #[must_use]
        pub fn should_dismiss_on_foreground_change(
            &self,
            new_fg_hwnd: isize,
            popup_hwnd: isize,
        ) -> bool {
            if !self.visible.load(Ordering::Acquire)
                || self.sticky_open.load(Ordering::Acquire)
                || new_fg_hwnd == 0
            {
                return false;
            }
            let root_fg = resolve_root_hwnd(new_fg_hwnd);
            if popup_hwnd != 0 && (new_fg_hwnd == popup_hwnd || root_fg == popup_hwnd) {
                return false;
            }
            let elapsed = now_epoch_ms().saturating_sub(self.shown_at_ms.load(Ordering::Acquire));
            if elapsed < OUTSIDE_DISMISS_GRACE_MS {
                return false;
            }
            if self.search_focus_active.load(Ordering::Acquire) {
                return true;
            }
            let target_root = resolve_root_hwnd(self.target_hwnd.load(Ordering::Acquire));
            target_root != 0 && root_fg != 0 && root_fg != target_root
        }
    }

    #[allow(unsafe_code)]
    unsafe extern "system" fn popup_subclass_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        uid_subclass: usize,
        dw_ref_data: usize,
    ) -> LRESULT {
        let state_ptr = dw_ref_data as *const PopupRuntimeGuard;
        if msg == WM_MOUSEACTIVATE && !state_ptr.is_null() {
            let guard = unsafe { &*state_ptr };
            if !guard.search_focus_active.load(Ordering::Acquire) {
                return LRESULT::try_from(MA_NOACTIVATE).unwrap_or(3);
            }
        } else if msg == WM_ACTIVATE && !state_ptr.is_null() {
            let guard = unsafe { &*state_ptr };
            let active_state = u32::try_from(wparam & 0xFFFF).unwrap_or(0);
            if active_state != WA_INACTIVE && !guard.search_focus_active.load(Ordering::Acquire) {
                let target_root = resolve_root_hwnd(guard.target_hwnd.load(Ordering::Acquire));
                if target_root != 0 {
                    let target = target_root as HWND;
                    if unsafe { IsWindow(target) } != 0 {
                        let _ = unsafe { SetForegroundWindow(target) };
                    }
                }
            }
        } else if msg == WM_NCDESTROY {
            let _ = unsafe { RemoveWindowSubclass(hwnd, Some(popup_subclass_proc), uid_subclass) };
            if !state_ptr.is_null() {
                unsafe {
                    let guard = &*state_ptr;
                    let _ = guard.subclassed_hwnd.compare_exchange(
                        hwnd as isize,
                        0,
                        Ordering::AcqRel,
                        Ordering::Acquire,
                    );
                    Arc::decrement_strong_count(state_ptr);
                }
            }
        }
        unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
    }

    #[allow(unsafe_code)]
    unsafe extern "system" fn popup_child_subclass_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        uid_subclass: usize,
        dw_ref_data: usize,
    ) -> LRESULT {
        let state_ptr = dw_ref_data as *const PopupRuntimeGuard;
        if msg == WM_MOUSEACTIVATE && !state_ptr.is_null() {
            let guard = unsafe { &*state_ptr };
            if !guard.search_focus_active.load(Ordering::Acquire) {
                return LRESULT::try_from(MA_NOACTIVATE).unwrap_or(3);
            }
        } else if msg == WM_NCDESTROY {
            let _ = unsafe {
                RemoveWindowSubclass(hwnd, Some(popup_child_subclass_proc), uid_subclass)
            };
            if !state_ptr.is_null() {
                unsafe {
                    Arc::decrement_strong_count(state_ptr);
                }
            }
        }
        unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
    }

    #[allow(unsafe_code)]
    unsafe extern "system" fn enum_attach_child_noactivate(child: HWND, lparam: LPARAM) -> i32 {
        let guard_ptr = lparam as *const PopupRuntimeGuard;
        if guard_ptr.is_null() {
            return 0;
        }
        let mut cls = [0_u16; 64];
        let len =
            usize::try_from(unsafe { GetClassNameW(child, cls.as_mut_ptr(), 64) }).unwrap_or(0);
        let name = String::from_utf16_lossy(&cls[..len]);
        if name.starts_with("Chrome_WidgetWin") || name == "Chrome_RenderWidgetHostHWND" {
            let mut existing = 0_usize;
            let already = unsafe {
                GetWindowSubclass(
                    child,
                    Some(popup_child_subclass_proc),
                    POPUP_CHILD_SUBCLASS_ID,
                    &raw mut existing,
                )
            } != 0;
            if !already {
                let raw = unsafe {
                    Arc::increment_strong_count(guard_ptr);
                    guard_ptr as usize
                };
                if unsafe {
                    SetWindowSubclass(
                        child,
                        Some(popup_child_subclass_proc),
                        POPUP_CHILD_SUBCLASS_ID,
                        raw,
                    )
                } == 0
                {
                    unsafe {
                        Arc::decrement_strong_count(guard_ptr);
                    }
                }
            }
        }
        1
    }

    fn apply_noactivate_exstyle(h: HWND, noactivate: bool) {
        #[allow(unsafe_code)]
        unsafe {
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
            let noactivate_bit = isize::try_from(WS_EX_NOACTIVATE).unwrap_or(0);
            let base = (ex & !isize::try_from(WS_EX_APPWINDOW).unwrap_or(0))
                | isize::try_from(WS_EX_TOPMOST | WS_EX_TOOLWINDOW).unwrap_or(0);
            let desired = if noactivate {
                base | noactivate_bit
            } else {
                base & !noactivate_bit
            };
            if ex != desired {
                SetWindowLongPtrW(h, GWL_EXSTYLE, desired);
                SetWindowPos(
                    h,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }
    }

    pub fn install_noactivate_chrome(hwnd: isize, guard: &Arc<PopupRuntimeGuard>) {
        if hwnd == 0 {
            return;
        }
        let h = hwnd as HWND;
        let noactivate = !guard.search_focus_active.load(Ordering::Acquire);
        apply_noactivate_exstyle(h, noactivate);

        #[allow(unsafe_code)]
        unsafe {
            let prev = guard.subclassed_hwnd.load(Ordering::Acquire);
            if prev != hwnd
                && guard
                    .subclassed_hwnd
                    .compare_exchange(prev, hwnd, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
            {
                let raw = Arc::into_raw(Arc::clone(guard));
                if SetWindowSubclass(
                    h,
                    Some(popup_subclass_proc),
                    POPUP_SUBCLASS_ID,
                    raw as usize,
                ) == 0
                {
                    let _ = guard.subclassed_hwnd.compare_exchange(
                        hwnd,
                        0,
                        Ordering::AcqRel,
                        Ordering::Acquire,
                    );
                    Arc::decrement_strong_count(raw);
                }
            }
            let _ = EnumChildWindows(
                h,
                Some(enum_attach_child_noactivate),
                Arc::as_ptr(guard) as LPARAM,
            );
        }
    }

    #[must_use]
    pub fn resolve_monitor_work_and_scale(x: i32, y: i32) -> (ScreenRect, f64) {
        #[allow(unsafe_code)]
        unsafe {
            let mon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: u32::try_from(std::mem::size_of::<MONITORINFO>()).unwrap_or(40),
                ..std::mem::zeroed()
            };
            let work = if !mon.is_null() && GetMonitorInfoW(mon, &raw mut mi) != 0 {
                let r: RECT = mi.rcWork;
                ScreenRect {
                    left: r.left,
                    top: r.top,
                    right: r.right,
                    bottom: r.bottom,
                }
            } else {
                ScreenRect {
                    left: 0,
                    top: 0,
                    right: 1920,
                    bottom: 1040,
                }
            };
            let mut dpi_x = 96_u32;
            let mut dpi_y = 96_u32;
            let scale = if !mon.is_null()
                && GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &raw mut dpi_x, &raw mut dpi_y) == 0
                && dpi_x >= 96
            {
                f64::from(dpi_x) / 96.0
            } else {
                1.0
            };
            (work, scale)
        }
    }

    #[must_use]
    #[allow(clippy::cast_possible_truncation)]
    pub fn compute_hud_bounds(anchor_x: i32, anchor_y: i32) -> (i32, i32, i32, i32, f64) {
        compute_hud_bounds_for_height(anchor_x, anchor_y, 148.0)
    }

    #[must_use]
    #[allow(clippy::cast_possible_truncation)]
    pub fn compute_hud_bounds_for_height(
        anchor_x: i32,
        anchor_y: i32,
        requested_log_h: f64,
    ) -> (i32, i32, i32, i32, f64) {
        let (work, scale) = resolve_monitor_work_and_scale(anchor_x, anchor_y);
        let work_w = (work.right - work.left).max(320);
        let work_h = (work.bottom - work.top).max(240);
        let max_log_w = ((f64::from(work_w) / scale).floor() - 16.0).clamp(240.0, 316.0);
        let max_log_h = ((f64::from(work_h) / scale).floor() - 24.0).clamp(110.0, 460.0);
        let log_w = 312.0_f64.clamp(240.0, max_log_w);
        let log_h = requested_log_h.clamp(84.0, max_log_h);
        let phys_w = (log_w * scale).round() as i32;
        let phys_h = (log_h * scale).round() as i32;
        let pad = (10.0 * scale).round() as i32;
        let x = (work.right - phys_w - pad).max(work.left + pad);
        let y = (work.bottom - phys_h - pad).max(work.top + pad);
        (x, y, phys_w, phys_h, scale)
    }

    pub fn resize_hud_noactivate(hwnd: isize, anchor_x: i32, anchor_y: i32, requested_log_h: f64) {
        if hwnd == 0 {
            return;
        }
        let (x, y, w, h, _) = compute_hud_bounds_for_height(anchor_x, anchor_y, requested_log_h);
        let raw = hwnd as HWND;
        #[allow(unsafe_code)]
        unsafe {
            let _ = SetWindowPos(raw, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_NOZORDER);
        }
    }

    pub fn position_and_show_hud_noactivate(
        hwnd: isize,
        anchor_x: i32,
        anchor_y: i32,
        target_hwnd: isize,
        guard: &PopupRuntimeGuard,
    ) {
        let (x, y, w, h, _) = compute_hud_bounds(anchor_x, anchor_y);
        guard.target_hwnd.store(target_hwnd, Ordering::Release);
        guard.search_focus_active.store(false, Ordering::Release);
        guard.visible.store(true, Ordering::Release);
        if hwnd != 0 {
            let raw = hwnd as HWND;
            apply_noactivate_exstyle(raw, true);
            #[allow(unsafe_code)]
            unsafe {
                let _ = SetWindowPos(
                    raw,
                    HWND_TOPMOST,
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                let _ = ShowWindow(raw, SW_SHOWNOACTIVATE);
            }
        }
    }

    pub fn position_and_show_picker_noactivate(
        hwnd: isize,
        anchor: AnchorSource,
        target_hwnd: isize,
        desired_log_h: f64,
        guard: &PopupRuntimeGuard,
    ) -> PopupPlacement {
        let anchor_rect = anchor.caret_rect.or(anchor.element_rect);
        let probe_x = anchor_rect.map_or(anchor.cursor_x, |r| i32::midpoint(r.left, r.right));
        let probe_y = anchor_rect.map_or(anchor.cursor_y, |r| i32::midpoint(r.top, r.bottom));
        let (work, scale) = resolve_monitor_work_and_scale(probe_x, probe_y);
        let placement = compute_popup_rect_with_bounds(
            anchor,
            work,
            scale,
            316.0,
            desired_log_h.clamp(120.0, 420.0),
            (240.0, 120.0),
        );

        guard.target_hwnd.store(target_hwnd, Ordering::Release);
        guard.search_focus_active.store(false, Ordering::Release);
        if let Ok(mut r) = guard.popup_rect.lock() {
            *r = ScreenRect {
                left: placement.x,
                top: placement.y,
                right: placement.x + placement.width,
                bottom: placement.y + placement.height,
            };
        }
        guard.shown_at_ms.store(now_epoch_ms(), Ordering::Release);
        guard.visible.store(true, Ordering::Release);

        if hwnd != 0 {
            let h = hwnd as HWND;
            apply_noactivate_exstyle(h, true);
            #[allow(unsafe_code)]
            unsafe {
                let _ = SetWindowPos(
                    h,
                    HWND_TOPMOST,
                    placement.x,
                    placement.y,
                    placement.width,
                    placement.height,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            }
        }
        placement
    }

    pub fn resize_picker_noactivate(
        hwnd: isize,
        anchor: AnchorSource,
        requested_log_h: f64,
        guard: &PopupRuntimeGuard,
    ) {
        if hwnd == 0 || !guard.visible.load(Ordering::Acquire) {
            return;
        }
        let anchor_rect = anchor.caret_rect.or(anchor.element_rect);
        let probe_x = anchor_rect.map_or(anchor.cursor_x, |r| i32::midpoint(r.left, r.right));
        let probe_y = anchor_rect.map_or(anchor.cursor_y, |r| i32::midpoint(r.top, r.bottom));
        let (work, scale) = resolve_monitor_work_and_scale(probe_x, probe_y);
        let placement = compute_popup_rect_with_bounds(
            anchor,
            work,
            scale,
            316.0,
            requested_log_h.clamp(120.0, 420.0),
            (240.0, 120.0),
        );
        if let Ok(mut r) = guard.popup_rect.lock() {
            *r = ScreenRect {
                left: placement.x,
                top: placement.y,
                right: placement.x + placement.width,
                bottom: placement.y + placement.height,
            };
        }
        let raw = hwnd as HWND;
        #[allow(unsafe_code)]
        unsafe {
            let _ = SetWindowPos(
                raw,
                HWND_TOPMOST,
                placement.x,
                placement.y,
                placement.width,
                placement.height,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
    }

    pub fn position_and_show_noactivate_sized(
        hwnd: isize,
        anchor: AnchorSource,
        target_hwnd: isize,
        guard: &PopupRuntimeGuard,
        desired_w: f64,
        desired_h: f64,
        pinned_pos: Option<(i32, i32)>,
    ) -> PopupPlacement {
        let placement = if let Some((px, py)) = pinned_pos {
            let (work, scale) = resolve_monitor_work_and_scale(px + 20, py + 20);
            super::compute_pinned_popup_rect(px, py, work, scale, desired_w, desired_h)
        } else {
            let anchor_rect = anchor.caret_rect.or(anchor.element_rect);
            let probe_x = anchor_rect.map_or(anchor.cursor_x, |r| i32::midpoint(r.left, r.right));
            let probe_y = anchor_rect.map_or(anchor.cursor_y, |r| i32::midpoint(r.top, r.bottom));
            let (work, scale) = resolve_monitor_work_and_scale(probe_x, probe_y);
            compute_popup_rect(anchor, work, scale, desired_w, desired_h)
        };

        guard.target_hwnd.store(target_hwnd, Ordering::Release);
        guard.search_focus_active.store(false, Ordering::Release);
        if let Ok(mut r) = guard.popup_rect.lock() {
            *r = ScreenRect {
                left: placement.x,
                top: placement.y,
                right: placement.x + placement.width,
                bottom: placement.y + placement.height,
            };
        }
        guard.shown_at_ms.store(now_epoch_ms(), Ordering::Release);
        guard.visible.store(true, Ordering::Release);

        if hwnd != 0 {
            let h = hwnd as HWND;
            apply_noactivate_exstyle(h, true);
            #[allow(unsafe_code)]
            unsafe {
                let _ = SetWindowPos(
                    h,
                    HWND_TOPMOST,
                    placement.x,
                    placement.y,
                    placement.width,
                    placement.height,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            }
        }
        placement
    }

    #[allow(clippy::cast_possible_truncation)]
    pub fn resize_popup_noactivate(
        hwnd: isize,
        desired_w: f64,
        desired_h: f64,
        guard: &PopupRuntimeGuard,
    ) {
        if hwnd == 0 {
            return;
        }
        let cur = guard.popup_rect.lock().map_or(
            ScreenRect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            |r| *r,
        );
        let probe_x = if cur.right > cur.left {
            i32::midpoint(cur.left, cur.right)
        } else {
            crate::input::system_guard::physical_cursor_pos().0
        };
        let probe_y = if cur.bottom > cur.top {
            i32::midpoint(cur.top, cur.bottom)
        } else {
            crate::input::system_guard::physical_cursor_pos().1
        };
        let (work, scale) = resolve_monitor_work_and_scale(probe_x, probe_y);
        let s = scale.clamp(1.0, 4.0);
        let work_w = f64::from((work.right - work.left).max(320));
        let work_h = f64::from((work.bottom - work.top).max(240));
        let max_log_w = ((work_w / s) * 0.90).clamp(280.0, desired_w.clamp(420.0, 760.0));
        let max_log_h = ((work_h / s) * 0.88).clamp(320.0, desired_h.clamp(520.0, 860.0));
        let phys_w = (desired_w.clamp(280.0, max_log_w) * s).round() as i32;
        let phys_h = (desired_h.clamp(320.0, max_log_h) * s).round() as i32;
        let pad = (8.0 * s).round() as i32;
        let x = if cur.right > cur.left {
            cur.left
                .clamp(work.left + pad, (work.right - phys_w - pad).max(work.left + pad))
        } else {
            work.left + ((work.right - work.left - phys_w) / 2)
        };
        let y = if cur.bottom > cur.top {
            cur.top
                .clamp(work.top + pad, (work.bottom - phys_h - pad).max(work.top + pad))
        } else {
            work.top + ((work.bottom - work.top - phys_h) / 2)
        };
        if let Ok(mut r) = guard.popup_rect.lock() {
            *r = ScreenRect {
                left: x,
                top: y,
                right: x + phys_w,
                bottom: y + phys_h,
            };
        }
        let h = hwnd as HWND;
        #[allow(unsafe_code)]
        unsafe {
            let _ = SetWindowPos(
                h,
                HWND_TOPMOST,
                x,
                y,
                phys_w,
                phys_h,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
    }

    #[allow(clippy::cast_possible_truncation)]
    pub fn move_popup_noactivate_delta(
        hwnd: isize,
        dx_phys: i32,
        dy_phys: i32,
        guard: &PopupRuntimeGuard,
    ) {
        if hwnd == 0 || (dx_phys == 0 && dy_phys == 0) {
            return;
        }
        let h = hwnd as HWND;
        let mut rect = RECT::default();
        #[allow(unsafe_code)]
        let got_rect = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect(h, &raw mut rect) != 0 };
        let cur = if got_rect && rect.right > rect.left && rect.bottom > rect.top {
            ScreenRect {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            }
        } else if let Ok(r) = guard.popup_rect.lock() {
            *r
        } else {
            return;
        };
        let w = (cur.right - cur.left).max(280);
        let h_px = (cur.bottom - cur.top).max(300);
        let raw_x = cur.left + dx_phys;
        let raw_y = cur.top + dy_phys;
        let (work, scale) = resolve_monitor_work_and_scale(raw_x + w / 2, raw_y + 20);
        let pad = (8.0 * scale).round() as i32;
        let max_x = (work.right - w - pad).max(work.left + pad);
        let max_y = (work.bottom - h_px - pad).max(work.top + pad);
        let x = raw_x.clamp(work.left + pad, max_x);
        let y = raw_y.clamp(work.top + pad, max_y);
        if let Ok(mut r) = guard.popup_rect.lock() {
            *r = ScreenRect {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h_px,
            };
        }
        #[allow(unsafe_code)]
        unsafe {
            let _ = SetWindowPos(
                h,
                HWND_TOPMOST,
                x,
                y,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER,
            );
        }
    }

    #[must_use]
    pub fn is_hwnd_visible_and_unminimized(hwnd: isize) -> bool {
        if hwnd == 0 {
            return false;
        }
        let h = hwnd as HWND;
        #[allow(unsafe_code)]
        unsafe {
            IsWindow(h) != 0 && IsWindowVisible(h) != 0 && IsIconic(h) == 0
        }
    }

    #[must_use]
    pub fn is_hwnd_foreground_or_child(hwnd: isize) -> bool {
        if hwnd == 0 {
            return false;
        }
        #[allow(unsafe_code)]
        let fg = unsafe { GetForegroundWindow() } as isize;
        if fg == 0 {
            return false;
        }
        fg == hwnd || resolve_root_hwnd(fg) == resolve_root_hwnd(hwnd)
    }

    pub fn set_search_focus_mode(hwnd: isize, guard: &PopupRuntimeGuard, enabled: bool) {
        if enabled {
            // Reset grace window when transitioning to keyboard focus so focus bounce never auto-hides popup.
            guard.shown_at_ms.store(now_epoch_ms(), Ordering::Release);
        }
        guard.search_focus_active.store(enabled, Ordering::Release);
        if hwnd == 0 {
            return;
        }
        let h = hwnd as HWND;
        #[allow(unsafe_code)]
        unsafe {
            if enabled {
                apply_noactivate_exstyle(h, false);
                let _ = ShowWindow(h, SW_SHOW);
                let _ = SetWindowPos(
                    h,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                );
                let fg = GetForegroundWindow();
                let cur_tid = GetCurrentThreadId();
                let win_tid = GetWindowThreadProcessId(h, std::ptr::null_mut());
                let fg_tid = if fg.is_null() {
                    0
                } else {
                    GetWindowThreadProcessId(fg, std::ptr::null_mut())
                };
                let attached_cur =
                    fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, 1) != 0;
                let attached_win = win_tid != 0
                    && win_tid != cur_tid
                    && fg_tid != 0
                    && fg_tid != win_tid
                    && AttachThreadInput(win_tid, fg_tid, 1) != 0;
                let _ = BringWindowToTop(h);
                let _ = SetForegroundWindow(h);
                if attached_win {
                    let _ = AttachThreadInput(win_tid, fg_tid, 0);
                }
                if attached_cur {
                    let _ = AttachThreadInput(cur_tid, fg_tid, 0);
                }
            } else {
                apply_noactivate_exstyle(h, true);
                let target = resolve_root_hwnd(guard.target_hwnd.load(Ordering::Acquire));
                if target != 0 {
                    let _ = ensure_target_foreground(target);
                }
            }
        }
    }

    pub fn set_ghost_peek_mode(hwnd: isize, guard: &PopupRuntimeGuard, enabled: bool) {
        guard.ghost_peek_active.store(enabled, Ordering::Release);
        if hwnd == 0 {
            return;
        }
        let h = hwnd as HWND;
        #[allow(unsafe_code)]
        unsafe {
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
            let layered_bit = isize::try_from(WS_EX_LAYERED).unwrap_or(0);
            if enabled {
                if (ex & layered_bit) == 0 {
                    SetWindowLongPtrW(h, GWL_EXSTYLE, ex | layered_bit);
                    SetWindowPos(
                        h,
                        std::ptr::null_mut(),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                    );
                }
                let _ = SetLayeredWindowAttributes(h, 0, 88, LWA_ALPHA);
            } else if (ex & layered_bit) != 0 {
                let _ = SetLayeredWindowAttributes(h, 0, 255, LWA_ALPHA);
            }
        }
    }

    struct KbdHookTls {
        hook: HHOOK,
        guard: Arc<PopupRuntimeGuard>,
        action_tx: mpsc::Sender<PopupKeyAction>,
        picker_mode: bool,
        suppressed_vks: [bool; 256],
    }

    thread_local! {
        static KBD_HOOK_TLS: RefCell<Option<KbdHookTls>> = const { RefCell::new(None) };
    }

    #[allow(unsafe_code)]
    unsafe extern "system" fn popup_kbd_hook_proc(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if code < 0 {
            return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
        }
        let kb = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        if (kb.flags & LLKHF_INJECTED) != 0 {
            return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
        }
        let msg = u32::try_from(wparam).unwrap_or(0);
        let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
        let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
        if !is_down && !is_up {
            return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
        }

        let vk = kb.vkCode;
        let vk_idx = usize::try_from(vk).unwrap_or(usize::MAX);
        let mut swallow = false;

        KBD_HOOK_TLS.with(|slot| {
            let Ok(mut borrow) = slot.try_borrow_mut() else {
                return;
            };
            let Some(tls) = borrow.as_mut() else {
                return;
            };

            if is_up {
                if vk_idx < tls.suppressed_vks.len() && tls.suppressed_vks[vk_idx] {
                    tls.suppressed_vks[vk_idx] = false;
                    swallow = true;
                }
                return;
            }

            if !tls.guard.visible.load(Ordering::Acquire) {
                return;
            }
            let search_active = tls.guard.search_focus_active.load(Ordering::Acquire);
            let shift_held = unsafe { GetAsyncKeyState(i32::from(VK_SHIFT)) } < 0;
            let ctrl_held = unsafe { GetAsyncKeyState(i32::from(VK_CONTROL)) } < 0;
            let alt_held = unsafe { GetAsyncKeyState(i32::from(VK_MENU)) } < 0;
            let win_held = unsafe {
                GetAsyncKeyState(i32::from(VK_LWIN)) < 0
                    || GetAsyncKeyState(i32::from(VK_RWIN)) < 0
            };
            let action = if tls.picker_mode {
                classify_picker_key_with_mods(
                    vk,
                    shift_held,
                    ctrl_held,
                    alt_held,
                    win_held,
                    search_active,
                )
            } else {
                classify_popup_key_with_mods(
                    vk,
                    shift_held,
                    ctrl_held,
                    alt_held,
                    win_held,
                    search_active,
                )
            };
            if let Some(action) = action {
                if vk_idx < tls.suppressed_vks.len() {
                    tls.suppressed_vks[vk_idx] = true;
                }
                let _ = tls.action_tx.send(action);
                swallow = true;
            }
        });

        if swallow {
            1
        } else {
            unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
        }
    }

    struct KbdThreadHandle {
        thread_id: u32,
        join: Option<JoinHandle<()>>,
        action_join: Option<JoinHandle<()>>,
    }

    /// Popup-scoped on-demand `WH_KEYBOARD_LL` interceptor: active ONLY while popup is shown (`0` hooks when hidden).
    #[derive(Default)]
    pub struct PopupKeyInterceptor {
        active: Mutex<Option<KbdThreadHandle>>,
    }

    impl PopupKeyInterceptor {
        pub fn arm(
            &self,
            guard: Arc<PopupRuntimeGuard>,
            on_action: Arc<dyn Fn(PopupKeyAction) + Send + Sync>,
        ) {
            self.arm_with_mode(guard, on_action, false);
        }

        pub fn arm_picker(
            &self,
            guard: Arc<PopupRuntimeGuard>,
            on_action: Arc<dyn Fn(PopupKeyAction) + Send + Sync>,
        ) {
            self.arm_with_mode(guard, on_action, true);
        }

        fn arm_with_mode(
            &self,
            guard: Arc<PopupRuntimeGuard>,
            on_action: Arc<dyn Fn(PopupKeyAction) + Send + Sync>,
            picker_mode: bool,
        ) {
            let mut slot = self
                .active
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if slot.is_some() {
                return;
            }
            let (action_tx, action_rx) = mpsc::channel::<PopupKeyAction>();
            let Ok(action_join) = thread::Builder::new()
                .name("panom-popup-action".to_owned())
                .spawn(move || {
                    while let Ok(act) = action_rx.recv() {
                        on_action(act);
                    }
                })
            else {
                return;
            };
            let (ready_tx, ready_rx) = mpsc::sync_channel::<u32>(1);
            let Ok(join) = thread::Builder::new()
                .name("panom-popup-kbd".to_owned())
                .spawn(move || {
                    #[allow(unsafe_code)]
                    unsafe {
                        let tid = GetCurrentThreadId();
                        let mut msg: MSG = std::mem::zeroed();
                        let _ = PeekMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);

                        let hmod = GetModuleHandleW(std::ptr::null());
                        let hook =
                            SetWindowsHookExW(WH_KEYBOARD_LL, Some(popup_kbd_hook_proc), hmod, 0);
                        KBD_HOOK_TLS.with(|tls| {
                            *tls.borrow_mut() = Some(KbdHookTls {
                                hook,
                                guard,
                                action_tx,
                                picker_mode,
                                suppressed_vks: [false; 256],
                            });
                        });
                        let _ = ready_tx.send(if hook.is_null() { 0 } else { tid });

                        if hook.is_null() {
                            KBD_HOOK_TLS.with(|tls| {
                                *tls.borrow_mut() = None;
                            });
                            return;
                        }

                        while GetMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                            let _ = TranslateMessage(&raw const msg);
                            DispatchMessageW(&raw const msg);
                        }

                        KBD_HOOK_TLS.with(|tls| {
                            if let Some(state) = tls.borrow_mut().take()
                                && !state.hook.is_null()
                            {
                                let _ = UnhookWindowsHookEx(state.hook);
                            }
                        });
                    }
                })
            else {
                let _ = action_join.join();
                return;
            };

            let tid = ready_rx.recv().unwrap_or(0);
            if tid == 0 {
                let _ = join.join();
                let _ = action_join.join();
                return;
            }
            *slot = Some(KbdThreadHandle {
                thread_id: tid,
                join: Some(join),
                action_join: Some(action_join),
            });
        }

        pub fn disarm(&self) {
            let handle = self
                .active
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
            if let Some(mut h) = handle {
                #[allow(unsafe_code)]
                unsafe {
                    let _ = PostThreadMessageW(h.thread_id, WM_QUIT, 0, 0);
                }
                if let Some(j) = h.join.take() {
                    let _ = j.join();
                }
                if let Some(aj) = h.action_join.take()
                    && aj.thread().id() != std::thread::current().id()
                {
                    let _ = aj.join();
                }
            }
        }

        #[cfg(test)]
        #[must_use]
        pub fn is_armed(&self) -> bool {
            self.active.lock().is_ok_and(|g| g.is_some())
        }
    }

    impl Drop for PopupKeyInterceptor {
        fn drop(&mut self) {
            self.disarm();
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod win32_impl {
    use std::sync::Arc;

    use super::{AnchorSource, PopupKeyAction, PopupPlacement, compute_popup_rect};
    use crate::detection::classifier::ScreenRect;

    #[derive(Default)]
    pub struct PopupRuntimeGuard;

    impl PopupRuntimeGuard {
        pub const fn mark_hidden(&self) {}

        #[must_use]
        pub const fn should_dismiss_on_pointer_down(&self, _x: i32, _y: i32) -> bool {
            false
        }

        #[must_use]
        pub const fn should_dismiss_on_foreground_change(
            &self,
            _new_fg_hwnd: isize,
            _popup_hwnd: isize,
        ) -> bool {
            false
        }
    }

    pub const fn install_noactivate_chrome(_hwnd: isize, _guard: &Arc<PopupRuntimeGuard>) {}

    #[must_use]
    pub const fn compute_hud_bounds(_anchor_x: i32, _anchor_y: i32) -> (i32, i32, i32, i32, f64) {
        (16, 16, 312, 148, 1.0)
    }

    #[must_use]
    pub const fn compute_hud_bounds_for_height(
        _anchor_x: i32,
        _anchor_y: i32,
        _requested_log_h: f64,
    ) -> (i32, i32, i32, i32, f64) {
        (16, 16, 312, 148, 1.0)
    }

    pub const fn position_and_show_picker_noactivate(
        _hwnd: isize,
        anchor: AnchorSource,
        _target_hwnd: isize,
        desired_log_h: f64,
        _guard: &PopupRuntimeGuard,
    ) -> PopupPlacement {
        compute_popup_rect_with_bounds(
            anchor,
            ScreenRect {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1040,
            },
            1.0,
            316.0,
            desired_log_h,
            (240.0, 120.0),
        )
    }

    pub const fn resize_picker_noactivate(
        _hwnd: isize,
        _anchor: AnchorSource,
        _requested_log_h: f64,
        _guard: &PopupRuntimeGuard,
    ) {
    }

    pub const fn position_and_show_hud_noactivate(
        _hwnd: isize,
        _anchor_x: i32,
        _anchor_y: i32,
        _target_hwnd: isize,
        _guard: &PopupRuntimeGuard,
    ) {
    }

    pub const fn resize_hud_noactivate(
        _hwnd: isize,
        _anchor_x: i32,
        _anchor_y: i32,
        _requested_log_h: f64,
    ) {
    }

    pub fn position_and_show_picker_noactivate(
        hwnd: isize,
        anchor: AnchorSource,
        target_hwnd: isize,
        desired_log_h: f64,
        guard: &PopupRuntimeGuard,
    ) -> PopupPlacement {
        let anchor_rect = anchor.caret_rect.or(anchor.element_rect);
        let probe_x = anchor_rect.map_or(anchor.cursor_x, |r| i32::midpoint(r.left, r.right));
        let probe_y = anchor_rect.map_or(anchor.cursor_y, |r| i32::midpoint(r.top, r.bottom));
        let (work, scale) = resolve_monitor_work_and_scale(probe_x, probe_y);
        let placement = compute_popup_rect_with_bounds(
            anchor,
            work,
            scale,
            316.0,
            desired_log_h.clamp(120.0, 420.0),
            (240.0, 120.0),
        );

        guard.target_hwnd.store(target_hwnd, Ordering::Release);
        guard.search_focus_active.store(false, Ordering::Release);
        if let Ok(mut r) = guard.popup_rect.lock() {
            *r = ScreenRect {
                left: placement.x,
                top: placement.y,
                right: placement.x + placement.width,
                bottom: placement.y + placement.height,
            };
        }
        guard.shown_at_ms.store(now_epoch_ms(), Ordering::Release);
        guard.visible.store(true, Ordering::Release);

        if hwnd != 0 {
            let h = hwnd as HWND;
            apply_noactivate_exstyle(h, true);
            #[allow(unsafe_code)]
            unsafe {
                let _ = SetWindowPos(
                    h,
                    HWND_TOPMOST,
                    placement.x,
                    placement.y,
                    placement.width,
                    placement.height,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            }
        }
        placement
    }

    pub fn resize_picker_noactivate(
        hwnd: isize,
        anchor: AnchorSource,
        requested_log_h: f64,
        guard: &PopupRuntimeGuard,
    ) {
        if hwnd == 0 || !guard.visible.load(Ordering::Acquire) {
            return;
        }
        let anchor_rect = anchor.caret_rect.or(anchor.element_rect);
        let probe_x = anchor_rect.map_or(anchor.cursor_x, |r| i32::midpoint(r.left, r.right));
        let probe_y = anchor_rect.map_or(anchor.cursor_y, |r| i32::midpoint(r.top, r.bottom));
        let (work, scale) = resolve_monitor_work_and_scale(probe_x, probe_y);
        let placement = compute_popup_rect_with_bounds(
            anchor,
            work,
            scale,
            316.0,
            requested_log_h.clamp(120.0, 420.0),
            (240.0, 120.0),
        );
        if let Ok(mut r) = guard.popup_rect.lock() {
            *r = ScreenRect {
                left: placement.x,
                top: placement.y,
                right: placement.x + placement.width,
                bottom: placement.y + placement.height,
            };
        }
        let raw = hwnd as HWND;
        #[allow(unsafe_code)]
        unsafe {
            let _ = SetWindowPos(
                raw,
                HWND_TOPMOST,
                placement.x,
                placement.y,
                placement.width,
                placement.height,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
    }

    pub fn position_and_show_noactivate_sized(
        _hwnd: isize,
        anchor: AnchorSource,
        _target_hwnd: isize,
        _guard: &PopupRuntimeGuard,
        desired_w: f64,
        desired_h: f64,
        pinned_pos: Option<(i32, i32)>,
    ) -> PopupPlacement {
        let work = ScreenRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        if let Some((px, py)) = pinned_pos {
            compute_pinned_popup_rect(px, py, work, 1.0, desired_w, desired_h)
        } else {
            compute_popup_rect(anchor, work, 1.0, desired_w, desired_h)
        }
    }

    pub const fn resize_popup_noactivate(
        _hwnd: isize,
        _desired_w: f64,
        _desired_h: f64,
        _guard: &PopupRuntimeGuard,
    ) {
    }

    pub const fn move_popup_noactivate_delta(
        _hwnd: isize,
        _dx_phys: i32,
        _dy_phys: i32,
        _guard: &PopupRuntimeGuard,
    ) {
    }

    #[must_use]
    pub const fn is_hwnd_visible_and_unminimized(_hwnd: isize) -> bool {
        false
    }

    #[must_use]
    pub const fn is_hwnd_foreground_or_child(_hwnd: isize) -> bool {
        false
    }

    pub const fn set_search_focus_mode(_hwnd: isize, _guard: &PopupRuntimeGuard, _enabled: bool) {}

    pub const fn set_ghost_peek_mode(_hwnd: isize, _guard: &PopupRuntimeGuard, _enabled: bool) {}

    #[derive(Default)]
    pub struct PopupKeyInterceptor;

    impl PopupKeyInterceptor {
        pub fn arm(
            &self,
            _guard: Arc<PopupRuntimeGuard>,
            _on_action: Arc<dyn Fn(PopupKeyAction) + Send + Sync>,
        ) {
        }

        pub fn arm_picker(
            &self,
            _guard: Arc<PopupRuntimeGuard>,
            _on_action: Arc<dyn Fn(PopupKeyAction) + Send + Sync>,
        ) {
        }

        pub const fn disarm(&self) {}
    }
}

pub use win32_impl::{
    PopupKeyInterceptor, PopupRuntimeGuard, compute_hud_bounds, install_noactivate_chrome,
    is_hwnd_foreground_or_child, is_hwnd_visible_and_unminimized,
    position_and_show_hud_noactivate, position_and_show_noactivate_sized,
    position_and_show_picker_noactivate, resize_hud_noactivate, resize_picker_noactivate,
    resize_popup_noactivate, move_popup_noactivate_delta, resolve_monitor_work_and_scale,
    set_ghost_peek_mode, set_search_focus_mode,
};
#[cfg(test)]
pub use win32_impl::compute_hud_bounds_for_height;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_popup_rect_prioritizes_caret_prevents_overflow_and_clamps_small_screens() {
        let work_150 = ScreenRect {
            left: 1920,
            top: 0,
            right: 1920 + 1920,
            bottom: 1020,
        };
        // Bottom-right corner on 150% secondary monitor with caret
        let corner = compute_popup_rect(
            AnchorSource {
                caret_rect: Some(ScreenRect {
                    left: 3760,
                    top: 960,
                    right: 3762,
                    bottom: 984,
                }),
                element_rect: None,
                cursor_x: 10,
                cursor_y: 10,
            },
            work_150,
            1.5,
            384.0,
            490.0,
        );
        assert!(corner.flipped_x);
        assert!(corner.flipped_y);
        assert!(corner.x >= work_150.left);
        assert!(corner.y >= work_150.top);
        assert!(corner.x + corner.width <= work_150.right);
        assert!(corner.y + corner.height <= work_150.bottom);
        // Must sit cleanly above the caret rather than overlapping it
        assert!(corner.y + corner.height <= 960);

        // Compact screen (1280x720 @ 150% = 853x480 logical): clamps height below 480 logical
        let compact = compute_popup_rect(
            AnchorSource {
                caret_rect: None,
                element_rect: None,
                cursor_x: 200,
                cursor_y: 200,
            },
            ScreenRect {
                left: 0,
                top: 0,
                right: 1280,
                bottom: 680,
            },
            1.5,
            400.0,
            520.0,
        );
        assert!(compact.height <= 680);
        assert!(compact.logical_height < 480.0);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn real_win32_hwnd_noactivate_subclass_ghost_peek_and_destroy_reset() {
        use std::sync::Arc;
        use std::sync::atomic::Ordering;

        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, GWL_EXSTYLE, GetWindowLongPtrW, MA_NOACTIVATE,
            SendMessageW, WM_MOUSEACTIVATE, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
            WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
        };

        let class_name: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let title: Vec<u16> = "panom-test-popup\0".encode_utf16().collect();
        #[allow(unsafe_code)]
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                10,
                10,
                320,
                320,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null(), "CreateWindowExW STATIC popup failed");
        let raw_hwnd = hwnd as isize;
        let guard = Arc::new(PopupRuntimeGuard::default());

        install_noactivate_chrome(raw_hwnd, &guard);
        assert_eq!(guard.subclassed_hwnd.load(Ordering::Acquire), raw_hwnd);

        #[allow(unsafe_code)]
        let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
        let ex_u = usize::try_from(ex).unwrap_or(0);
        assert_ne!(ex_u & usize::try_from(WS_EX_NOACTIVATE).unwrap_or(0), 0);
        assert_ne!(ex_u & usize::try_from(WS_EX_TOOLWINDOW).unwrap_or(0), 0);
        assert_ne!(ex_u & usize::try_from(WS_EX_TOPMOST).unwrap_or(0), 0);
        assert_eq!(ex_u & usize::try_from(WS_EX_APPWINDOW).unwrap_or(0), 0);

        // WM_MOUSEACTIVATE returns MA_NOACTIVATE when not in search focus mode
        #[allow(unsafe_code)]
        let ma = unsafe { SendMessageW(hwnd, WM_MOUSEACTIVATE, 0, 0) };
        assert_eq!(ma, isize::try_from(MA_NOACTIVATE).unwrap_or(3));

        // Ghost peek adds WS_EX_LAYERED
        set_ghost_peek_mode(raw_hwnd, &guard, true);
        assert!(guard.ghost_peek_active.load(Ordering::Acquire));
        #[allow(unsafe_code)]
        let ex_ghost =
            usize::try_from(unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) }).unwrap_or(0);
        assert_ne!(ex_ghost & usize::try_from(WS_EX_LAYERED).unwrap_or(0), 0);
        set_ghost_peek_mode(raw_hwnd, &guard, false);
        assert!(!guard.ghost_peek_active.load(Ordering::Acquire));

        // Search focus temporarily strips WS_EX_NOACTIVATE, then restores it when disabled
        set_search_focus_mode(raw_hwnd, &guard, true);
        assert!(guard.search_focus_active.load(Ordering::Acquire));
        #[allow(unsafe_code)]
        let ex_search =
            usize::try_from(unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) }).unwrap_or(0);
        assert_eq!(
            ex_search & usize::try_from(WS_EX_NOACTIVATE).unwrap_or(0),
            0
        );
        set_search_focus_mode(raw_hwnd, &guard, false);
        assert!(!guard.search_focus_active.load(Ordering::Acquire));
        #[allow(unsafe_code)]
        let ex_restored =
            usize::try_from(unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) }).unwrap_or(0);
        assert_ne!(
            ex_restored & usize::try_from(WS_EX_NOACTIVATE).unwrap_or(0),
            0
        );

        // WM_NCDESTROY automatically clears subclassed_hwnd so future recreated HWND re-hooks cleanly
        #[allow(unsafe_code)]
        let destroyed = unsafe { DestroyWindow(hwnd) };
        assert_ne!(destroyed, 0);
        assert_eq!(guard.subclassed_hwnd.load(Ordering::Acquire), 0);
    }

    #[test]
    fn classifies_popup_keys_and_arms_disarms_win32_kbd_interceptor_cleanly() {
        assert_eq!(
            classify_popup_key(0x1B, false, false, false),
            Some(PopupKeyAction::Escape)
        );
        assert_eq!(
            classify_popup_key(0xBF, false, false, false),
            Some(PopupKeyAction::FocusSearch)
        );
        assert_eq!(
            classify_popup_key(0x6F, false, false, false),
            Some(PopupKeyAction::FocusSearch)
        );
        assert_eq!(classify_popup_key(0xBF, true, false, false), None);
        assert_eq!(
            classify_popup_key(0x31, false, false, false),
            Some(PopupKeyAction::PasteSlot {
                slot_index: 0,
                plain_text_only: false,
                with_enter: false
            })
        );
        assert_eq!(
            classify_popup_key(0x69, true, false, false),
            Some(PopupKeyAction::PasteSlot {
                slot_index: 8,
                plain_text_only: true,
                with_enter: false
            })
        );
        // Suppressed when search focus or Ctrl/Alt/Win modifiers are active in legacy base helper
        assert_eq!(classify_popup_key(0x31, false, false, true), None);
        assert_eq!(classify_popup_key(0x1B, false, true, false), None);

        // FAZ-34 & FAZ-37: Ctrl+1..9 triggers PasteSlot+with_enter even with search focus active,
        // and unfocused ArrowUp/ArrowDown/Home/End/Back/Enter classify cleanly
        assert_eq!(
            classify_popup_key_with_mods(0x32, false, true, false, false, true),
            Some(PopupKeyAction::PasteSlot {
                slot_index: 1,
                plain_text_only: false,
                with_enter: true
            })
        );
        assert_eq!(
            classify_popup_key_with_mods(0x28, false, false, false, false, false),
            Some(PopupKeyAction::ArrowDown)
        );
        assert_eq!(
            classify_popup_key_with_mods(0x26, false, false, false, false, false),
            Some(PopupKeyAction::ArrowUp)
        );
        assert_eq!(
            classify_popup_key_with_mods(0x24, false, false, false, false, false),
            Some(PopupKeyAction::Home)
        );
        assert_eq!(
            classify_popup_key_with_mods(0x23, false, false, false, false, false),
            Some(PopupKeyAction::End)
        );
        assert_eq!(
            classify_popup_key_with_mods(0x25, false, false, false, false, false),
            Some(PopupKeyAction::PrevCategory)
        );
        assert_eq!(
            classify_popup_key_with_mods(0x27, false, false, false, false, false),
            Some(PopupKeyAction::NextCategory)
        );
        assert_eq!(
            classify_popup_key_with_mods(0x08, false, false, false, false, false),
            Some(PopupKeyAction::Back)
        );
        assert_eq!(
            classify_popup_key_with_mods(0x20, false, false, false, false, false),
            Some(PopupKeyAction::TogglePeek)
        );
        assert_eq!(
            classify_popup_key_with_mods(0x50, false, false, false, false, false),
            Some(PopupKeyAction::TogglePinSelected)
        );
        assert_eq!(
            classify_popup_key_with_mods(0x2E, false, false, false, false, false),
            Some(PopupKeyAction::TrashSelected)
        );
        assert_eq!(
            classify_popup_key_with_mods(0x53, false, true, false, false, false),
            Some(PopupKeyAction::SaveClipAsNote)
        );
        assert_eq!(
            classify_popup_key_with_mods(0x43, false, true, false, false, false),
            Some(PopupKeyAction::CopySelected)
        );
        assert_eq!(
            classify_popup_key_with_mods(0x09, false, false, false, false, false),
            Some(PopupKeyAction::SwitchTab)
        );
        assert_eq!(
            classify_popup_key_with_mods(0x71, false, false, false, false, false),
            Some(PopupKeyAction::QuickEditSelected)
        );
        assert_eq!(
            classify_popup_key_with_mods(0x32, false, false, true, false, false),
            Some(PopupKeyAction::JumpCategory { index: 1 })
        );
        assert_eq!(
            classify_popup_key_with_mods(0x28, true, false, false, false, false),
            Some(PopupKeyAction::ShiftArrowDown)
        );
        assert_eq!(
            classify_popup_key_with_mods(0x26, true, false, false, false, false),
            Some(PopupKeyAction::ShiftArrowUp)
        );
        assert_eq!(
            classify_popup_key_with_mods(0x0D, false, false, true, false, false),
            Some(PopupKeyAction::PasteAllBlocks)
        );
        assert_eq!(
            classify_popup_key_with_mods(0x0D, true, true, false, false, false),
            Some(PopupKeyAction::StartTabChain)
        );
        assert_eq!(
            classify_popup_key_with_mods(0x0D, false, true, false, false, false),
            Some(PopupKeyAction::Confirm {
                plain_text_only: false,
                with_enter: true
            })
        );
        assert_eq!(
            classify_popup_key_with_mods(0x28, false, false, false, false, true),
            None
        );

        // Popup-scoped Alt+B toggles Privacy Blur even in search focus, while Ctrl+Alt+B / Alt+Shift+B do not
        assert_eq!(
            classify_popup_key_with_mods(0x42, false, false, true, false, false),
            Some(PopupKeyAction::TogglePrivacyBlur)
        );
        assert_eq!(
            classify_popup_key_with_mods(0x42, false, false, true, false, true),
            Some(PopupKeyAction::TogglePrivacyBlur)
        );
        assert_eq!(
            classify_popup_key_with_mods(0x42, false, true, true, false, false),
            None
        );
        assert_eq!(
            classify_popup_key_with_mods(0x42, true, false, true, false, false),
            None
        );

        #[cfg(target_os = "windows")]
        {
            use std::sync::Arc;
            let guard = Arc::new(PopupRuntimeGuard::default());
            let kbd = PopupKeyInterceptor::default();
            assert!(!kbd.is_armed());
            kbd.arm(guard, Arc::new(|_| {}));
            assert!(kbd.is_armed());
            kbd.disarm();
            assert!(!kbd.is_armed());
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn real_win32_child_hwnd_noactivate_and_dynamic_hud_resize() {
        use std::sync::Arc;

        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, GetWindowRect, MA_NOACTIVATE, SendMessageW,
            WM_MOUSEACTIVATE, WS_CHILD, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
            WS_POPUP,
        };

        let class_name: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let title: Vec<u16> = "PanomHudChildTest\0".encode_utf16().collect();
        #[allow(unsafe_code)]
        let parent = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                10,
                10,
                312,
                148,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!parent.is_null(), "parent HUD HWND must be created");
        #[allow(unsafe_code)]
        let child = unsafe {
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_CHILD,
                0,
                0,
                300,
                100,
                parent,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!child.is_null(), "child WebView stand-in HWND must be created");

        let raw_parent = parent as isize;
        let guard = Arc::new(PopupRuntimeGuard::default());
        install_noactivate_chrome(raw_parent, &guard);

        // Both parent and EnumChildWindows-subclassed child return MA_NOACTIVATE
        #[allow(unsafe_code)]
        let ma_parent = unsafe { SendMessageW(parent, WM_MOUSEACTIVATE, 0, 0) };
        #[allow(unsafe_code)]
        let ma_child = unsafe { SendMessageW(child, WM_MOUSEACTIVATE, 0, 0) };
        let expected_ma = isize::try_from(MA_NOACTIVATE).unwrap_or(3);
        assert_eq!(ma_parent, expected_ma);
        assert_eq!(ma_child, expected_ma);

        // Dynamic resize moves/resizes real HWND via SetWindowPos(SWP_NOACTIVATE)
        resize_hud_noactivate(raw_parent, 0, 0, 110.0);
        let mut rect_small = RECT::default();
        #[allow(unsafe_code)]
        unsafe {
            assert_ne!(GetWindowRect(parent, &raw mut rect_small), 0);
        }
        resize_hud_noactivate(raw_parent, 0, 0, 290.0);
        let mut rect_tall = RECT::default();
        #[allow(unsafe_code)]
        unsafe {
            assert_ne!(GetWindowRect(parent, &raw mut rect_tall), 0);
            let _ = DestroyWindow(parent);
        }
        assert!(rect_tall.bottom - rect_tall.top > rect_small.bottom - rect_small.top);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn foreground_change_within_grace_window_does_not_dismiss_even_with_search_focus() {
        let guard = PopupRuntimeGuard::default();
        guard.visible.store(true, std::sync::atomic::Ordering::Release);
        guard.search_focus_active.store(true, std::sync::atomic::Ordering::Release);
        let now_ms = u64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis()),
        )
        .unwrap_or(0);
        guard.shown_at_ms.store(now_ms, std::sync::atomic::Ordering::Release);

        // Simulated foreground bounce 0ms after opening must NOT auto-hide popup
        assert!(!guard.should_dismiss_on_foreground_change(0x1234, 0x5678));

        // After grace window expires (> 250ms), focus moving outside CAN dismiss
        guard
            .shown_at_ms
            .store(now_ms.saturating_sub(1_000), std::sync::atomic::Ordering::Release);
        assert!(guard.should_dismiss_on_foreground_change(0x1234, 0x5678));

        // Sticky mode keeps popup open on outside pointer & foreground changes until hidden
        guard.sticky_open.store(true, std::sync::atomic::Ordering::Release);
        assert!(!guard.should_dismiss_on_foreground_change(0x1234, 0x5678));
        assert!(!guard.should_dismiss_on_pointer_down(-999, -999));

        guard.mark_hidden();
        assert!(!guard.sticky_open.load(std::sync::atomic::Ordering::Acquire));
    }

    #[test]
    fn resolve_popup_dimensions_honors_custom_bounds_and_falls_back_to_presets() {
        assert_eq!(super::resolve_popup_dimensions("sm", None, None), (340.0, 410.0));
        assert_eq!(super::resolve_popup_dimensions("md", None, None), (384.0, 490.0));
        assert_eq!(super::resolve_popup_dimensions("lg", None, None), (480.0, 600.0));
        assert_eq!(
            super::resolve_popup_dimensions("md", Some(455.0), Some(670.0)),
            (455.0, 670.0)
        );
        // Clamps out-of-range and ignores NaN
        assert_eq!(
            super::resolve_popup_dimensions("md", Some(120.0), Some(1500.0)),
            (300.0, 860.0)
        );
        assert_eq!(
            super::resolve_popup_dimensions("sm", Some(f64::NAN), None),
            (340.0, 410.0)
        );
    }

    #[test]
    fn classify_popup_key_supports_ctrl_arrow_resize() {
        assert_eq!(
            super::classify_popup_key_with_mods(0x26, false, true, false, false, false),
            Some(super::PopupKeyAction::ResizeShorter)
        );
        assert_eq!(
            super::classify_popup_key_with_mods(0x28, false, true, false, false, false),
            Some(super::PopupKeyAction::ResizeTaller)
        );
        // Does not intercept when search box is focused
        assert_eq!(
            super::classify_popup_key_with_mods(0x28, false, true, false, false, true),
            None
        );
    }

    #[test]
    fn compute_pinned_popup_rect_clamps_to_work_area() {
        let work = super::ScreenRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        let in_bounds = super::compute_pinned_popup_rect(250, 140, work, 1.0, 384.0, 490.0);
        assert_eq!((in_bounds.x, in_bounds.y), (250, 140));
        let off_screen = super::compute_pinned_popup_rect(1890, 990, work, 1.0, 384.0, 490.0);
        assert!(off_screen.x + off_screen.width <= work.right - 8);
        assert!(off_screen.y + off_screen.height <= work.bottom - 8);
    }
}
