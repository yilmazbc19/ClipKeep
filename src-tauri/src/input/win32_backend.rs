use super::latency::LatencySnapshot;

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy)]
pub struct EngineStatus {
    pub raw_input_active: bool,
    pub hook_active: bool,
    pub hook_suspended_for_app: bool,
    pub hotkey_alt_v_registered: bool,
    pub hotkey_ctrl_shift_space_registered: bool,
    pub hotkey_privacy_blur_registered: bool,
    pub hotkey_panic_lock_registered: bool,
    pub hotkey_ocr_registered: bool,
    pub hotkey_quick_actions_registered: bool,
    pub quick_actions_feature_enabled: bool,
    pub hotkey_queue_next_registered: bool,
    pub hotkey_quick_capture_registered: bool,
    pub hotkey_repeat_last_registered: bool,
    pub latency: LatencySnapshot,
}

#[cfg(target_os = "windows")]
pub mod platform {
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{HANDLE, HMODULE, HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Power::{
        HPOWERNOTIFY, POWERBROADCAST_SETTING, RegisterPowerSettingNotification,
        RegisterSuspendResumeNotification, UnregisterPowerSettingNotification,
        UnregisterSuspendResumeNotification,
    };
    use windows_sys::Win32::System::RemoteDesktop::{
        NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
    };
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey,
        UnregisterHotKey, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    };
    use windows_sys::Win32::UI::Input::{
        GetRawInputBuffer, GetRawInputData, GetRawInputDeviceInfoW, HRAWINPUT, RAWINPUTDEVICE,
        RAWINPUTHEADER, RAWMOUSE, RID_DEVICE_INFO, RID_HEADER, RID_INPUT, RIDEV_INPUTSINK,
        RIDI_DEVICEINFO, RIM_TYPEHID, RIM_TYPEMOUSE, RegisterRawInputDevices,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, CreateWindowExW, DEVICE_NOTIFY_WINDOW_HANDLE, DefWindowProcW,
        DestroyWindow, DispatchMessageW, EVENT_SYSTEM_FOREGROUND, GetMessageW, HHOOK,
        KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG, MSLLHOOKSTRUCT, PBT_APMRESUMEAUTOMATIC,
        PBT_APMSUSPEND, PBT_POWERSETTINGCHANGE, PM_NOREMOVE, PeekMessageW, PostMessageW,
        PostThreadMessageW, RI_MOUSE_BUTTON_4_DOWN, RI_MOUSE_BUTTON_5_DOWN,
        RI_MOUSE_LEFT_BUTTON_DOWN, RI_MOUSE_LEFT_BUTTON_UP, RI_MOUSE_MIDDLE_BUTTON_DOWN,
        RI_MOUSE_MIDDLE_BUTTON_UP, RI_MOUSE_RIGHT_BUTTON_DOWN, RI_MOUSE_RIGHT_BUTTON_UP,
        RI_MOUSE_WHEEL, RegisterClassW, SMTO_ABORTIFHUNG, SMTO_NORMAL, SendMessageTimeoutW,
        SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL,
        WINEVENT_OUTOFCONTEXT, WM_APP, WM_CLOSE, WM_HOTKEY, WM_INPUT, WM_INPUT_DEVICE_CHANGE,
        WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP,
        WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_POWERBROADCAST, WM_QUIT, WM_RBUTTONDOWN, WM_RBUTTONUP,
        WM_SYSKEYDOWN, WM_SYSKEYUP, WM_WTSSESSION_CHANGE, WM_XBUTTONDOWN, WNDCLASSW,
        WTS_CONSOLE_CONNECT, WTS_CONSOLE_DISCONNECT, WTS_REMOTE_CONNECT, WTS_REMOTE_DISCONNECT,
        WTS_SESSION_LOCK, WTS_SESSION_UNLOCK, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    };

    use super::super::latency::LatencyTracker;
    use super::super::spsc::{SpscConsumer, SpscProducer, SpscRing, WakeSignal};
    use super::super::state_machine::{
        HookEventKind, HookInputEvent, MachineAction, TriggerPipeline,
    };
    use super::super::system_guard::{
        inspect_foreground, is_ctrl_or_shift_held, is_primary_button_swapped,
        physical_cursor_pos, query_dpi_at_point,
    };
    use super::super::{
        BenchmarkResult, InputCaptureMode, InputConfig, InputPointerKind, PANOM_SYNTHETIC_TAG,
        SuppressionReason, TriggerRequest, TriggerSink,
    };
    use super::EngineStatus;

    const MI_WP_SIGNATURE_MASK: usize = 0xFFFF_FF00;
    const MI_WP_SIGNATURE: usize = 0xFF51_5700;
    const MI_WP_PEN_MASK: usize = 0x80;
    const HOTKEY_ALT_V_ID: i32 = 0x5041;
    const HOTKEY_ALT_SHIFT_O_ID: i32 = 0x5043;
    const HOTKEY_ALT_SHIFT_T_ID: i32 = 0x5044;
    const HOTKEY_PRIVACY_BLUR_ID: i32 = 0x5045;
    const HOTKEY_PANIC_LOCK_ID: i32 = 0x5046;
    const HOTKEY_QUEUE_NEXT_ID: i32 = 0x5047;
    const HOTKEY_QUICK_CAPTURE_ID: i32 = 0x5049;
    const HOTKEY_REPEAT_LAST_ID: i32 = 0x504A;
    const HOTKEY_REPEAT_LAST_PLAIN_ID: i32 = 0x504B;
    const HOTKEY_QUICK_SLOT_1_ID: i32 = 0x504C;
    const HOTKEY_QUICK_SLOT_2_ID: i32 = 0x504D;
    const HOTKEY_QUICK_SLOT_3_ID: i32 = 0x504E;
    const WM_APP_SYNC_HOOK: u32 = WM_APP + 1;
    const WM_APP_STOP: u32 = WM_APP + 2;
    const WM_APP_SYNC_QUICK_HOTKEY: u32 = WM_APP + 3;
    const WM_APP_SYNC_HOTKEYS: u32 = WM_APP + 4;
    const WATCHDOG_MISSED_CLICKS_THRESHOLD: u32 = 5;
    const WATCHDOG_HOOK_RACE_WINDOW_MS: u64 = 150;
    const HOTKEY_DEDUP_MS: u64 = 200;

    #[must_use]
    pub(crate) const fn should_count_missed_hook_click(elapsed_since_hook_ms: u64) -> bool {
        elapsed_since_hook_ms > WATCHDOG_HOOK_RACE_WINDOW_MS
    }

    pub(crate) fn evaluate_watchdog_on_primary_down(
        pending_raw_click_ms: &AtomicU64,
        missed_hook_clicks: &AtomicU32,
        now_ms: u64,
    ) -> bool {
        let prev_pending = pending_raw_click_ms.swap(now_ms.max(1), Ordering::AcqRel);
        if prev_pending != 0
            && should_count_missed_hook_click(now_ms.saturating_sub(prev_pending))
        {
            let missed = missed_hook_clicks
                .fetch_add(1, Ordering::Relaxed)
                .saturating_add(1);
            if missed >= WATCHDOG_MISSED_CLICKS_THRESHOLD {
                missed_hook_clicks.store(0, Ordering::Relaxed);
                pending_raw_click_ms.store(0, Ordering::Release);
                return true;
            }
        }
        false
    }
    const HOTKEY_MOD_ALT_BIT: u32 = 0x0100;
    const HOTKEY_MOD_CTRL_BIT: u32 = 0x0200;
    const HOTKEY_MOD_SHIFT_BIT: u32 = 0x0400;

    #[must_use]
    pub(crate) const fn pack_popup_hotkey(mods: u32, vk: u32) -> u32 {
        let mut packed = vk & 0xFF;
        if (mods & MOD_ALT) != 0 {
            packed |= HOTKEY_MOD_ALT_BIT;
        }
        if (mods & MOD_CONTROL) != 0 {
            packed |= HOTKEY_MOD_CTRL_BIT;
        }
        if (mods & MOD_SHIFT) != 0 {
            packed |= HOTKEY_MOD_SHIFT_BIT;
        }
        packed
    }

    #[allow(clippy::fn_params_excessive_bools)]
    #[must_use]
    pub(crate) const fn match_packed_hotkey(
        packed: u32,
        vk: u32,
        ctrl: bool,
        alt: bool,
        shift: bool,
        win: bool,
    ) -> bool {
        if win || packed == 0 {
            return false;
        }
        let target_vk = packed & 0xFF;
        if vk != target_vk {
            return false;
        }
        let want_alt = (packed & HOTKEY_MOD_ALT_BIT) != 0;
        let want_ctrl = (packed & HOTKEY_MOD_CTRL_BIT) != 0;
        let want_shift = (packed & HOTKEY_MOD_SHIFT_BIT) != 0;
        alt == want_alt && ctrl == want_ctrl && shift == want_shift
    }
    static GUID_CONSOLE_DISPLAY_STATE: windows_sys::core::GUID =
        windows_sys::core::GUID::from_u128(0x6fe69556_704a_47a0_8f24_c28d936fda47);

    #[must_use]
    const fn guid_eq(a: &windows_sys::core::GUID, b: &windows_sys::core::GUID) -> bool {
        a.data1 == b.data1
            && a.data2 == b.data2
            && a.data3 == b.data3
            && a.data4[0] == b.data4[0]
            && a.data4[1] == b.data4[1]
            && a.data4[2] == b.data4[2]
            && a.data4[3] == b.data4[3]
            && a.data4[4] == b.data4[4]
            && a.data4[5] == b.data4[5]
            && a.data4[6] == b.data4[6]
            && a.data4[7] == b.data4[7]
    }

    static ENGINE_RUNNING: AtomicBool = AtomicBool::new(false);

    struct RuntimeShared {
        wake: WakeSignal,
        latency: LatencyTracker,
        left_active: AtomicBool,
        right_active: AtomicBool,
        release_guard_armed: AtomicBool,
        running: AtomicBool,
        raw_input_active: AtomicBool,
        hook_active: AtomicBool,
        hook_suspended_for_app: AtomicBool,
        hotkey_alt_v_ok: AtomicBool,
        hotkey_only_popup: AtomicBool,
        hotkey_kbd_fallback_ok: AtomicBool,
        popup_hotkey_packed: AtomicU32,
        boot_instant: Instant,
        last_hotkey_fire_ms: AtomicU64,
        hotkey_privacy_blur_ok: AtomicBool,
        hotkey_panic_lock_ok: AtomicBool,
        hotkey_ocr_ok: AtomicBool,
        quick_actions_hotkey_enabled: AtomicBool,
        quick_actions_hotkey_registered: AtomicBool,
        hotkey_queue_next_ok: AtomicBool,
        hotkey_quick_capture_ok: AtomicBool,
        hotkey_repeat_last_ok: AtomicBool,
        alt_right_enabled: AtomicBool,
        suppress_alt_right_menu: AtomicBool,
        capture_mode: AtomicU32,
        missed_hook_clicks: AtomicU32,
        pending_raw_click_ms: AtomicU64,
        config: Mutex<InputConfig>,
        sink: Arc<dyn TriggerSink>,
    }

    #[allow(clippy::struct_excessive_bools)]
    struct HookThreadLocal {
        rt: Arc<RuntimeShared>,
        tx: SpscProducer<HookInputEvent, 512>,
        hwnd: HWND,
        hmod: HMODULE,
        hook: HHOOK,
        kbd_hook: HHOOK,
        suppressed_hotkey_vk: Option<u32>,
        hotkey_down_latch: bool,
        power_notify: HPOWERNOTIFY,
        display_power_notify: HPOWERNOTIFY,
        win_event_hook: HWINEVENTHOOK,
        wts_registered: bool,
        app_suspended: bool,
        suppress_next_secondary_up: bool,
        hid_cache: [Option<(isize, InputPointerKind)>; 8],
        hid_cache_cursor: usize,
        last_hid_pointer: Option<(InputPointerKind, Instant)>,
    }

    thread_local! {
        static HOOK_TLS: RefCell<Option<HookThreadLocal>> = const { RefCell::new(None) };
    }

    #[repr(C, align(8))]
    struct AlignedRawBatch([u8; 4096]);

    #[repr(C, align(8))]
    struct AlignedSingleRaw([u8; 256]);

    #[derive(Clone, Copy)]
    enum DecodedRawPacket {
        Mouse(RAWINPUTHEADER, RAWMOUSE),
        Hid(RAWINPUTHEADER),
    }

    #[inline]
    fn classify_extra_info(extra: usize) -> InputPointerKind {
        if (extra & MI_WP_SIGNATURE_MASK) == MI_WP_SIGNATURE {
            if (extra & MI_WP_PEN_MASK) != 0 {
                InputPointerKind::Touch
            } else {
                InputPointerKind::Pen
            }
        } else {
            InputPointerKind::Mouse
        }
    }

    #[inline]
    fn classify_pointer_with_hid_hint(
        extra: usize,
        last_hid: Option<(InputPointerKind, Instant)>,
        now: Instant,
    ) -> InputPointerKind {
        let from_extra = classify_extra_info(extra);
        if from_extra != InputPointerKind::Mouse {
            return from_extra;
        }
        if let Some((kind, seen_at)) = last_hid
            && now.saturating_duration_since(seen_at) <= Duration::from_millis(50)
        {
            return kind;
        }
        InputPointerKind::Mouse
    }

    #[derive(Clone, Copy)]
    enum SecondaryEdge {
        Down,
        Up,
        Other,
    }

    #[inline]
    const fn evaluate_secondary_suppression(
        suppress_next_up: &mut bool,
        edge: SecondaryEdge,
        allow_suppress: bool,
        alt_held: bool,
    ) -> bool {
        match edge {
            SecondaryEdge::Down if allow_suppress && alt_held => {
                *suppress_next_up = true;
                true
            }
            SecondaryEdge::Up if *suppress_next_up => {
                *suppress_next_up = false;
                true
            }
            _ => false,
        }
    }

    fn parse_single_raw_packet(slice: &[u8]) -> Option<(DecodedRawPacket, usize)> {
        let header_size = std::mem::size_of::<RAWINPUTHEADER>();
        let mouse_size = std::mem::size_of::<RAWMOUSE>();
        if slice.len() < header_size {
            return None;
        }
        #[allow(unsafe_code)]
        let header = unsafe { std::ptr::read_unaligned(slice.as_ptr().cast::<RAWINPUTHEADER>()) };
        let pkt_size = usize::try_from(header.dwSize).ok()?;
        if pkt_size < header_size || pkt_size > slice.len() {
            return None;
        }
        let decoded = if header.dwType == RIM_TYPEMOUSE {
            if pkt_size < header_size + mouse_size || slice.len() < header_size + mouse_size {
                return None;
            }
            #[allow(unsafe_code)]
            let mouse = unsafe {
                std::ptr::read_unaligned(slice.as_ptr().add(header_size).cast::<RAWMOUSE>())
            };
            Some(DecodedRawPacket::Mouse(header, mouse))
        } else if header.dwType == RIM_TYPEHID {
            Some(DecodedRawPacket::Hid(header))
        } else {
            None
        };
        decoded.map(|pkt| (pkt, pkt_size))
    }

    fn parse_raw_input_batch(buf: &[u8], count: u32, mut on_packet: impl FnMut(DecodedRawPacket)) {
        let header_size = std::mem::size_of::<RAWINPUTHEADER>();
        let align = std::mem::align_of::<usize>();
        let mut offset = 0usize;
        for _ in 0..count {
            if offset.saturating_add(header_size) > buf.len() {
                break;
            }
            #[allow(unsafe_code)]
            let header = unsafe {
                std::ptr::read_unaligned(buf.as_ptr().add(offset).cast::<RAWINPUTHEADER>())
            };
            let Ok(pkt_size) = usize::try_from(header.dwSize) else {
                break;
            };
            if pkt_size < header_size || offset.saturating_add(pkt_size) > buf.len() {
                break;
            }
            if let Some((pkt, _)) = parse_single_raw_packet(&buf[offset..offset + pkt_size]) {
                on_packet(pkt);
            }
            let aligned = (pkt_size + align - 1) & !(align - 1);
            offset = offset.saturating_add(aligned);
        }
    }

    const fn encode_mode(mode: InputCaptureMode) -> u32 {
        match mode {
            InputCaptureMode::HybridRawFirst => 0,
            InputCaptureMode::RawInputOnly => 1,
            InputCaptureMode::HookOnly => 2,
        }
    }

    const fn decode_mode(val: u32) -> InputCaptureMode {
        match val {
            1 => InputCaptureMode::RawInputOnly,
            2 => InputCaptureMode::HookOnly,
            _ => InputCaptureMode::HybridRawFirst,
        }
    }

    #[allow(clippy::fn_params_excessive_bools)]
    const fn desired_hook_installed(
        mode: InputCaptureMode,
        _alt_right_enabled: bool,
        _suppress_alt_right: bool,
        app_suspended: bool,
        hotkey_only_popup: bool,
    ) -> bool {
        if hotkey_only_popup || app_suspended {
            return false;
        }
        match mode {
            InputCaptureMode::RawInputOnly => false,
            InputCaptureMode::HookOnly | InputCaptureMode::HybridRawFirst => true,
        }
    }

    #[inline]
    fn push_tls_event(ctx: &mut HookThreadLocal, ev: HookInputEvent) {
        if ctx.tx.push(ev) {
            ctx.rt.wake.notify();
        } else {
            ctx.rt.latency.record_ring_overflow();
        }
    }

    #[allow(unsafe_code)]
    unsafe extern "system" fn low_level_mouse_proc(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if code < 0 {
            return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
        }

        let mut suppress = false;
        HOOK_TLS.with(|slot| {
            let Ok(mut borrow) = slot.try_borrow_mut() else {
                return;
            };
            let Some(ctx) = borrow.as_mut() else {
                return;
            };
            let msg = u32::try_from(wparam).unwrap_or(0);
            if ctx.rt.hotkey_only_popup.load(Ordering::Relaxed) {
            return;
        }

        let mode = decode_mode(ctx.rt.capture_mode.load(Ordering::Relaxed));

            // 1 ns Idle fast-path
            if msg == WM_MOUSEMOVE
                && !ctx.rt.left_active.load(Ordering::Relaxed)
                && !ctx.rt.right_active.load(Ordering::Relaxed)
            {
                if mode == InputCaptureMode::HookOnly {
                    ctx.rt.latency.record_idle_move_drop();
                }
                return;
            }

            let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
            if info.dwExtraInfo == PANOM_SYNTHETIC_TAG {
                return;
            }

            let swapped = is_primary_button_swapped();
            let primary_down_msg = if swapped {
                WM_RBUTTONDOWN
            } else {
                WM_LBUTTONDOWN
            };
            let primary_up_msg = if swapped { WM_RBUTTONUP } else { WM_LBUTTONUP };
            let secondary_down_msg = if swapped {
                WM_LBUTTONDOWN
            } else {
                WM_RBUTTONDOWN
            };
            let secondary_up_msg = if swapped { WM_LBUTTONUP } else { WM_RBUTTONUP };

            if msg == primary_down_msg {
                ctx.rt.pending_raw_click_ms.store(0, Ordering::Release);
                ctx.rt.missed_hook_clicks.store(0, Ordering::Relaxed);
                ctx.rt.release_guard_armed.store(false, Ordering::Release);
                ctx.suppress_next_secondary_up = false;
                ctx.rt.sink.on_physical_pointer_abort();
            } else if msg == secondary_down_msg {
                ctx.rt.release_guard_armed.store(false, Ordering::Release);
                ctx.rt.sink.on_physical_pointer_abort();
            } else if msg == WM_MBUTTONDOWN {
                ctx.rt.sink.on_physical_pointer_abort();
            }

            // Never double-count events when Raw Input is active.
            if mode == InputCaptureMode::RawInputOnly {
                return;
            }

            let allow_alt_right_suppress = !ctx.app_suspended
                && ctx.rt.alt_right_enabled.load(Ordering::Relaxed)
                && ctx.rt.suppress_alt_right_menu.load(Ordering::Relaxed);
            let edge = if msg == secondary_down_msg {
                SecondaryEdge::Down
            } else if msg == secondary_up_msg {
                SecondaryEdge::Up
            } else {
                SecondaryEdge::Other
            };
            let alt_held = if matches!(edge, SecondaryEdge::Down) && allow_alt_right_suppress {
                unsafe { GetAsyncKeyState(i32::from(VK_MENU)) < 0 }
            } else {
                false
            };

            // HybridRawFirst & HookOnly both use WH_MOUSE_LL when hook is installed (Raw Input yields via hook_active).
            let start = Instant::now();
            if (msg == primary_up_msg || msg == secondary_up_msg)
                && ctx.rt.release_guard_armed.swap(false, Ordering::AcqRel)
            {
                suppress = true;
            }
            process_hook_only_message(ctx, msg, info, swapped, start);
            if evaluate_secondary_suppression(
                &mut ctx.suppress_next_secondary_up,
                edge,
                allow_alt_right_suppress,
                alt_held,
            ) {
                suppress = true;
            }
            let elapsed = u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX);
            ctx.rt.latency.record_callback_ns(elapsed);
        });

        if suppress {
            return 1;
        }
        unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
    }

    #[allow(unsafe_code)]
    fn process_hook_only_message(
        ctx: &mut HookThreadLocal,
        msg: u32,
        info: &MSLLHOOKSTRUCT,
        swapped: bool,
        start: Instant,
    ) {
        let primary_down = if swapped {
            WM_RBUTTONDOWN
        } else {
            WM_LBUTTONDOWN
        };
        let primary_up = if swapped { WM_RBUTTONUP } else { WM_LBUTTONUP };
        let secondary_down = if swapped {
            WM_LBUTTONDOWN
        } else {
            WM_RBUTTONDOWN
        };
        let secondary_up = if swapped {
            WM_LBUTTONUP
        } else {
            WM_RBUTTONUP
        };

        let pointer =
            classify_pointer_with_hid_hint(info.dwExtraInfo, ctx.last_hid_pointer, start);
        let (x, y) = (info.pt.x, info.pt.y);

        let (kind, modifiers_blocked) = if msg == primary_down {
            ctx.rt.left_active.store(true, Ordering::Relaxed);
            (Some(HookEventKind::LeftDown), is_ctrl_or_shift_held())
        } else if msg == primary_up {
            ctx.rt.left_active.store(false, Ordering::Relaxed);
            (Some(HookEventKind::LeftUp), false)
        } else if msg == WM_MOUSEMOVE {
            (Some(HookEventKind::MoveAbsolute), false)
        } else if msg == secondary_down {
            ctx.rt.right_active.store(true, Ordering::Relaxed);
            let alt = unsafe { GetAsyncKeyState(i32::from(VK_MENU)) < 0 };
            (Some(HookEventKind::RightDown { alt_held: alt }), is_ctrl_or_shift_held())
        } else if msg == secondary_up {
            ctx.rt.right_active.store(false, Ordering::Relaxed);
            (Some(HookEventKind::RightUp), false)
        } else if msg == WM_MBUTTONDOWN {
            (Some(HookEventKind::MiddleDown), false)
        } else if msg == WM_MBUTTONUP {
            (Some(HookEventKind::MiddleUp), false)
        } else if msg == WM_MOUSEWHEEL {
            (Some(HookEventKind::Wheel), false)
        } else if msg == WM_XBUTTONDOWN {
            let btn = u16::try_from((info.mouseData >> 16) & 0xFFFF).unwrap_or(0);
            (Some(HookEventKind::XButtonDown { button: btn }), false)
        } else {
            (None, false)
        };

        if let Some(kind) = kind {
            push_tls_event(
                ctx,
                HookInputEvent {
                    kind,
                    x,
                    y,
                    dpi: 0, // Resolved off-hook in worker thread
                    pointer,
                    modifiers_blocked,
                    at: start,
                },
            );
        }
    }

    #[allow(unsafe_code)]
    unsafe extern "system" fn win_event_proc(
        _hwineventhook: HWINEVENTHOOK,
        event: u32,
        hwnd: HWND,
        _idobject: i32,
        _idchild: i32,
        _ideventthread: u32,
        _dwmseventtime: u32,
    ) {
        if event != EVENT_SYSTEM_FOREGROUND {
            return;
        }
        HOOK_TLS.with(|slot| {
            let Ok(mut borrow) = slot.try_borrow_mut() else {
                return;
            };
            if let Some(ctx) = borrow.as_mut() {
                sync_app_suspension(ctx);
                unsafe { sync_hook_state(ctx) };
                push_tls_event(
                    ctx,
                    HookInputEvent {
                        kind: HookEventKind::ForegroundChanged {
                            hwnd: hwnd as isize,
                        },
                        x: 0,
                        y: 0,
                        dpi: 0,
                        pointer: InputPointerKind::Mouse,
                        modifiers_blocked: false,
                        at: Instant::now(),
                    },
                );
            }
        });
    }

    #[allow(unsafe_code, clippy::too_many_lines)]
    unsafe extern "system" fn input_sink_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let mut handled = false;
        let mut should_quit = false;

        HOOK_TLS.with(|slot| {
            let Ok(mut borrow) = slot.try_borrow_mut() else {
                return;
            };
            let Some(ctx) = borrow.as_mut() else {
                return;
            };

            match msg {
                WM_INPUT => {
                    unsafe { drain_raw_input_packets(ctx, hwnd, lparam as HRAWINPUT) };
                    handled = true;
                }
                WM_HOTKEY => {
                    let (x, y) = physical_cursor_pos();
                    if wparam == usize::try_from(HOTKEY_PANIC_LOCK_ID).unwrap_or(0) {
                        ctx.rt.sink.on_panic_lock_hotkey();
                        handled = true;
                    } else {
                        let kind = if wparam == usize::try_from(HOTKEY_ALT_SHIFT_O_ID).unwrap_or(0) {
                            Some(HookEventKind::OcrSnipHotkey)
                        } else if wparam == usize::try_from(HOTKEY_ALT_SHIFT_T_ID).unwrap_or(0) {
                            Some(HookEventKind::QuickActionsHotkey)
                        } else if wparam == usize::try_from(HOTKEY_PRIVACY_BLUR_ID).unwrap_or(0) {
                            Some(HookEventKind::PrivacyBlurHotkey)
                        } else if wparam == usize::try_from(HOTKEY_QUEUE_NEXT_ID).unwrap_or(0) {
                            Some(HookEventKind::QueuePasteNextHotkey)
                        } else if wparam == usize::try_from(HOTKEY_QUICK_CAPTURE_ID).unwrap_or(0) {
                            Some(HookEventKind::QuickCaptureHotkey)
                        } else if wparam == usize::try_from(HOTKEY_REPEAT_LAST_ID).unwrap_or(0) {
                            Some(HookEventKind::RepeatLastHotkey)
                        } else if wparam == usize::try_from(HOTKEY_REPEAT_LAST_PLAIN_ID).unwrap_or(0)
                        {
                            Some(HookEventKind::RepeatLastPlainHotkey)
                        } else if wparam == usize::try_from(HOTKEY_QUICK_SLOT_1_ID).unwrap_or(0) {
                            Some(HookEventKind::QuickSlotHotkey { slot: 0 })
                        } else if wparam == usize::try_from(HOTKEY_QUICK_SLOT_2_ID).unwrap_or(0) {
                            Some(HookEventKind::QuickSlotHotkey { slot: 1 })
                        } else if wparam == usize::try_from(HOTKEY_QUICK_SLOT_3_ID).unwrap_or(0) {
                            Some(HookEventKind::QuickSlotHotkey { slot: 2 })
                        } else if wparam == usize::try_from(HOTKEY_ALT_V_ID).unwrap_or(0) {
                            Some(HookEventKind::HotkeyForced)
                        } else {
                            None
                        };
                        if let Some(kind) = kind {
                            let should_dispatch = if matches!(kind, HookEventKind::HotkeyForced) {
                                claim_hotkey_fire_slot(&ctx.rt)
                            } else {
                                true
                            };
                            if should_dispatch {
                                push_tls_event(
                                    ctx,
                                    HookInputEvent {
                                        kind,
                                        x,
                                        y,
                                        dpi: 0,
                                        pointer: InputPointerKind::Mouse,
                                        modifiers_blocked: false,
                                        at: Instant::now(),
                                    },
                                );
                            }
                        }
                        handled = true;
                    }
                }
                WM_POWERBROADCAST
                    if wparam == usize::try_from(PBT_APMRESUMEAUTOMATIC).unwrap_or(18) =>
                {
                    handle_power_resume(ctx);
                    handled = true;
                }
                WM_POWERBROADCAST
                    if wparam == usize::try_from(PBT_APMSUSPEND).unwrap_or(4) =>
                {
                    // Synchronously zeroize Vault DEK & pending secrets BEFORE OS suspends/hibernates.
                    ctx.rt.sink.on_session_suspend_sync();
                    handled = true;
                }
                WM_POWERBROADCAST
                    if wparam == usize::try_from(PBT_POWERSETTINGCHANGE).unwrap_or(32787)
                        && lparam != 0 =>
                {
                    let pbs = unsafe { &*(lparam as *const POWERBROADCAST_SETTING) };
                    if guid_eq(&pbs.PowerSetting, &GUID_CONSOLE_DISPLAY_STATE)
                        && pbs.DataLength >= 1
                        && pbs.Data[0] == 0
                    {
                        ctx.rt.sink.on_session_lock_or_suspend();
                    }
                    handled = true;
                }
                WM_WTSSESSION_CHANGE
                    if wparam == usize::try_from(WTS_SESSION_LOCK).unwrap_or(7)
                        || wparam == usize::try_from(WTS_CONSOLE_DISCONNECT).unwrap_or(2)
                        || wparam == usize::try_from(WTS_REMOTE_DISCONNECT).unwrap_or(4) =>
                {
                    ctx.rt.sink.on_session_lock_or_suspend();
                    handled = true;
                }
                WM_WTSSESSION_CHANGE
                    if wparam == usize::try_from(WTS_SESSION_UNLOCK).unwrap_or(8)
                        || wparam == usize::try_from(WTS_CONSOLE_CONNECT).unwrap_or(1)
                        || wparam == usize::try_from(WTS_REMOTE_CONNECT).unwrap_or(3) =>
                {
                    handle_power_resume(ctx);
                    handled = true;
                }
                WM_APP_SYNC_HOOK => {
                    sync_app_suspension(ctx);
                    unsafe { sync_hook_state(ctx) };
                    handled = true;
                }
                WM_APP_SYNC_QUICK_HOTKEY => {
                    unsafe { sync_quick_actions_hotkey(ctx) };
                    handled = true;
                }
                WM_APP_SYNC_HOTKEYS => {
                    unsafe { sync_popup_hotkey(ctx) };
                    handled = true;
                }
                WM_APP_STOP => {
                    should_quit = true;
                    handled = true;
                }
                WM_CLOSE => {
                    unsafe {
                        let _ = DestroyWindow(hwnd);
                    }
                    handled = true;
                }
                _ => {}
            }
        });

        if should_quit {
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::PostQuitMessage(0);
            }
        }
        if handled {
            return 0;
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    #[allow(unsafe_code)]
    fn handle_power_resume(ctx: &mut HookThreadLocal) {
        ctx.rt.left_active.store(false, Ordering::Relaxed);
        ctx.rt.right_active.store(false, Ordering::Relaxed);
        ctx.rt.release_guard_armed.store(false, Ordering::Release);
        ctx.rt.missed_hook_clicks.store(0, Ordering::Relaxed);
        ctx.rt.pending_raw_click_ms.store(0, Ordering::Release);
        ctx.suppress_next_secondary_up = false;
        ctx.last_hid_pointer = None;
        ctx.rt.latency.record_power_resume();
        push_tls_event(
            ctx,
            HookInputEvent {
                kind: HookEventKind::PowerResume,
                x: 0,
                y: 0,
                dpi: 96,
                pointer: InputPointerKind::Mouse,
                modifiers_blocked: false,
                at: Instant::now(),
            },
        );
        unsafe {
            let _ = register_raw_devices(ctx.hwnd, &ctx.rt);
            if !ctx.hook.is_null() {
                let _ = UnhookWindowsHookEx(ctx.hook);
                ctx.hook = std::ptr::null_mut();
                ctx.rt.hook_active.store(false, Ordering::Release);
            }
            sync_hook_state(ctx);
            sync_popup_hotkey(ctx);
            sync_hotkey_kbd_hook(ctx);
        }
        tracing::info!("Power/session resume handled: Raw Input, hook state, and global hotkeys refreshed");
    }

    #[allow(unsafe_code)]
    unsafe fn drain_raw_input_packets(ctx: &mut HookThreadLocal, hwnd: HWND, hraw: HRAWINPUT) {
        let mut single_buf = AlignedSingleRaw([0u8; 256]);
        let mut size = u32::try_from(single_buf.0.len()).unwrap_or(256);
        let header_size = u32::try_from(std::mem::size_of::<RAWINPUTHEADER>()).unwrap_or(24);

        let copied = unsafe {
            GetRawInputData(
                hraw,
                RID_INPUT,
                single_buf.0.as_mut_ptr().cast(),
                &raw mut size,
                header_size,
            )
        };
        if copied == u32::MAX {
            let mut hdr = RAWINPUTHEADER::default();
            let mut hdr_sz = header_size;
            let hdr_copied = unsafe {
                GetRawInputData(
                    hraw,
                    RID_HEADER,
                    (&raw mut hdr).cast(),
                    &raw mut hdr_sz,
                    header_size,
                )
            };
            if hdr_copied != u32::MAX && hdr.dwType == RIM_TYPEHID {
                handle_decoded_packet(ctx, DecodedRawPacket::Hid(hdr));
            }
        } else {
            let len = usize::try_from(copied).unwrap_or(0).min(single_buf.0.len());
            if let Some((pkt, _)) = parse_single_raw_packet(&single_buf.0[..len]) {
                handle_decoded_packet(ctx, pkt);
            }
        }

        // Batch-drain remaining packets with GetRawInputBuffer unless WM_INPUT_DEVICE_CHANGE is pending
        let mut dev_msg = unsafe { std::mem::zeroed::<MSG>() };
        if unsafe {
            PeekMessageW(
                &raw mut dev_msg,
                hwnd,
                WM_INPUT_DEVICE_CHANGE,
                WM_INPUT_DEVICE_CHANGE,
                PM_NOREMOVE,
            )
        } != 0
        {
            return;
        }

        let mut batch = AlignedRawBatch([0u8; 4096]);
        let mut buf_bytes = u32::try_from(batch.0.len()).unwrap_or(4096);
        let count = unsafe {
            GetRawInputBuffer(batch.0.as_mut_ptr().cast(), &raw mut buf_bytes, header_size)
        };
        if count == 0 || count == u32::MAX {
            return;
        }

        let total = usize::try_from(buf_bytes).unwrap_or(0).min(batch.0.len());
        parse_raw_input_batch(&batch.0[..total], count, |pkt| {
            handle_decoded_packet(ctx, pkt);
        });
    }

    #[allow(unsafe_code)]
    fn resolve_hid_digitizer_kind(
        ctx: &mut HookThreadLocal,
        device: HANDLE,
    ) -> Option<InputPointerKind> {
        if device.is_null() {
            return None;
        }
        let key = device as isize;
        for entry in ctx.hid_cache.iter().flatten() {
            if entry.0 == key {
                return Some(entry.1);
            }
        }

        let mut info = RID_DEVICE_INFO {
            cbSize: u32::try_from(std::mem::size_of::<RID_DEVICE_INFO>()).unwrap_or(32),
            ..Default::default()
        };
        let mut size = info.cbSize;
        let res = unsafe {
            GetRawInputDeviceInfoW(
                device,
                RIDI_DEVICEINFO,
                (&raw mut info).cast(),
                &raw mut size,
            )
        };
        if res == u32::MAX || info.dwType != RIM_TYPEHID {
            return None;
        }
        let hid = unsafe { info.Anonymous.hid };
        if hid.usUsagePage != 0x0D {
            return None;
        }
        let kind = match hid.usUsage {
            0x04 => InputPointerKind::Touch,
            0x02 => InputPointerKind::Pen,
            _ => return None,
        };
        let slot = ctx.hid_cache_cursor % ctx.hid_cache.len();
        ctx.hid_cache[slot] = Some((key, kind));
        ctx.hid_cache_cursor = ctx.hid_cache_cursor.wrapping_add(1);
        Some(kind)
    }

    #[allow(unsafe_code)]
    fn handle_decoded_packet(ctx: &mut HookThreadLocal, pkt: DecodedRawPacket) {
        let (_header, mouse) = match pkt {
            DecodedRawPacket::Hid(header) => {
                if let Some(kind) = resolve_hid_digitizer_kind(ctx, header.hDevice) {
                    ctx.last_hid_pointer = Some((kind, Instant::now()));
                }
                return;
            }
            DecodedRawPacket::Mouse(header, mouse) => (header, mouse),
        };

        let start = Instant::now();
        let extra = usize::try_from(mouse.ulExtraInformation).unwrap_or(0);
        if extra == PANOM_SYNTHETIC_TAG {
            return;
        }

        let btn_flags = u32::from(unsafe { mouse.Anonymous.Anonymous.usButtonFlags });
        let swapped = is_primary_button_swapped();
        let primary_down_flag = if swapped {
            RI_MOUSE_RIGHT_BUTTON_DOWN
        } else {
            RI_MOUSE_LEFT_BUTTON_DOWN
        };
        let primary_up_flag = if swapped {
            RI_MOUSE_RIGHT_BUTTON_UP
        } else {
            RI_MOUSE_LEFT_BUTTON_UP
        };

        let primary_down = (btn_flags & primary_down_flag) != 0;
        let primary_up = (btn_flags & primary_up_flag) != 0;
        if primary_down {
            ctx.rt.sink.on_physical_pointer_abort();
        }

        // Correlated watchdog: only count missed clicks when an earlier Raw Input primary-down
        // remained unacknowledged by WH_MOUSE_LL beyond the 150ms scheduling race window.
        if primary_down && ctx.rt.hook_active.load(Ordering::Relaxed) {
            let now_ms = u64::try_from(ctx.rt.boot_instant.elapsed().as_millis()).unwrap_or(0);
            if evaluate_watchdog_on_primary_down(
                &ctx.rt.pending_raw_click_ms,
                &ctx.rt.missed_hook_clicks,
                now_ms,
            ) {
                unsafe { reinstall_hook_in_tls(ctx) };
            }
        }

        if ctx.rt.hotkey_only_popup.load(Ordering::Relaxed) {
            return;
        }

        let mode = decode_mode(ctx.rt.capture_mode.load(Ordering::Relaxed));
        if mode == InputCaptureMode::HookOnly
            || (mode == InputCaptureMode::HybridRawFirst
                && ctx.rt.hook_active.load(Ordering::Acquire))
        {
            return;
        }

        let secondary_down_flag = if swapped {
            RI_MOUSE_LEFT_BUTTON_DOWN
        } else {
            RI_MOUSE_RIGHT_BUTTON_DOWN
        };
        let secondary_up_flag = if swapped {
            RI_MOUSE_LEFT_BUTTON_UP
        } else {
            RI_MOUSE_RIGHT_BUTTON_UP
        };
        let other_btn = (btn_flags
            & (secondary_down_flag
                | secondary_up_flag
                | RI_MOUSE_MIDDLE_BUTTON_DOWN
                | RI_MOUSE_MIDDLE_BUTTON_UP
                | RI_MOUSE_BUTTON_4_DOWN
                | RI_MOUSE_BUTTON_5_DOWN
                | RI_MOUSE_WHEEL))
            != 0;
        let moved = mouse.lLastX != 0 || mouse.lLastY != 0;

        if !primary_down
            && !primary_up
            && !other_btn
            && !ctx.rt.left_active.load(Ordering::Relaxed)
            && !ctx.rt.right_active.load(Ordering::Relaxed)
        {
            ctx.rt.latency.record_idle_move_drop();
            return;
        }

        let pointer = classify_pointer_with_hid_hint(extra, ctx.last_hid_pointer, start);
        let pkt = RawDispatchCtx {
            btn_flags,
            primary_down,
            primary_up,
            secondary_down_flag,
            secondary_up_flag,
            moved,
            pointer,
            start,
        };
        dispatch_raw_primary(ctx, pkt);
        dispatch_raw_secondary(ctx, pkt);

        let elapsed = u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX);
        ctx.rt.latency.record_callback_ns(elapsed);
    }

    #[derive(Clone, Copy)]
    struct RawDispatchCtx {
        btn_flags: u32,
        primary_down: bool,
        primary_up: bool,
        secondary_down_flag: u32,
        secondary_up_flag: u32,
        moved: bool,
        pointer: InputPointerKind,
        start: Instant,
    }

    fn dispatch_raw_primary(ctx: &mut HookThreadLocal, pkt: RawDispatchCtx) {
        // Independent sequential `if` blocks handle combined DOWN + MOVE + UP in the same packet cleanly.
        if pkt.primary_down {
            ctx.rt.left_active.store(true, Ordering::Relaxed);
            ctx.rt.release_guard_armed.store(false, Ordering::Release);
            let (x, y) = physical_cursor_pos();
            push_tls_event(
                ctx,
                HookInputEvent {
                    kind: HookEventKind::LeftDown,
                    x,
                    y,
                    dpi: 0,
                    pointer: pkt.pointer,
                    modifiers_blocked: is_ctrl_or_shift_held(),
                    at: pkt.start,
                },
            );
        }
        if pkt.moved && !pkt.primary_down && ctx.rt.left_active.load(Ordering::Relaxed) {
            let (x, y) = physical_cursor_pos();
            push_tls_event(
                ctx,
                HookInputEvent {
                    kind: HookEventKind::MoveAbsolute,
                    x,
                    y,
                    dpi: 0,
                    pointer: pkt.pointer,
                    modifiers_blocked: false,
                    at: pkt.start,
                },
            );
        }
        if pkt.primary_up {
            ctx.rt.left_active.store(false, Ordering::Relaxed);
            push_tls_event(
                ctx,
                HookInputEvent {
                    kind: HookEventKind::LeftUp,
                    x: 0,
                    y: 0,
                    dpi: 96,
                    pointer: pkt.pointer,
                    modifiers_blocked: false,
                    at: pkt.start,
                },
            );
        }
    }

    #[allow(unsafe_code, clippy::too_many_lines)]
    fn dispatch_raw_secondary(ctx: &mut HookThreadLocal, pkt: RawDispatchCtx) {
        if (pkt.btn_flags & pkt.secondary_down_flag) != 0 {
            ctx.rt.right_active.store(true, Ordering::Relaxed);
            ctx.rt.release_guard_armed.store(false, Ordering::Release);
            let alt_held = unsafe { GetAsyncKeyState(i32::from(VK_MENU)) < 0 };
            let (x, y) = physical_cursor_pos();
            push_tls_event(
                ctx,
                HookInputEvent {
                    kind: HookEventKind::RightDown { alt_held },
                    x,
                    y,
                    dpi: 0,
                    pointer: pkt.pointer,
                    modifiers_blocked: is_ctrl_or_shift_held(),
                    at: pkt.start,
                },
            );
        }
        if pkt.moved
            && (pkt.btn_flags & pkt.secondary_down_flag) == 0
            && !ctx.rt.left_active.load(Ordering::Relaxed)
            && ctx.rt.right_active.load(Ordering::Relaxed)
        {
            let (x, y) = physical_cursor_pos();
            push_tls_event(
                ctx,
                HookInputEvent {
                    kind: HookEventKind::MoveAbsolute,
                    x,
                    y,
                    dpi: 0,
                    pointer: pkt.pointer,
                    modifiers_blocked: false,
                    at: pkt.start,
                },
            );
        }
        if (pkt.btn_flags & pkt.secondary_up_flag) != 0 {
            ctx.rt.right_active.store(false, Ordering::Relaxed);
            push_tls_event(
                ctx,
                HookInputEvent {
                    kind: HookEventKind::RightUp,
                    x: 0,
                    y: 0,
                    dpi: 96,
                    pointer: pkt.pointer,
                    modifiers_blocked: false,
                    at: pkt.start,
                },
            );
        }
        if (pkt.btn_flags & RI_MOUSE_MIDDLE_BUTTON_DOWN) != 0 {
            let (x, y) = physical_cursor_pos();
            push_tls_event(
                ctx,
                HookInputEvent {
                    kind: HookEventKind::MiddleDown,
                    x,
                    y,
                    dpi: 0,
                    pointer: pkt.pointer,
                    modifiers_blocked: false,
                    at: pkt.start,
                },
            );
        }
        if (pkt.btn_flags & RI_MOUSE_MIDDLE_BUTTON_UP) != 0 {
            push_tls_event(
                ctx,
                HookInputEvent {
                    kind: HookEventKind::MiddleUp,
                    x: 0,
                    y: 0,
                    dpi: 96,
                    pointer: pkt.pointer,
                    modifiers_blocked: false,
                    at: pkt.start,
                },
            );
        }
        if (pkt.btn_flags & RI_MOUSE_BUTTON_4_DOWN) != 0 {
            let (x, y) = physical_cursor_pos();
            push_tls_event(
                ctx,
                HookInputEvent {
                    kind: HookEventKind::XButtonDown { button: 1 },
                    x,
                    y,
                    dpi: 0,
                    pointer: pkt.pointer,
                    modifiers_blocked: false,
                    at: pkt.start,
                },
            );
        }
        if (pkt.btn_flags & RI_MOUSE_BUTTON_5_DOWN) != 0 {
            let (x, y) = physical_cursor_pos();
            push_tls_event(
                ctx,
                HookInputEvent {
                    kind: HookEventKind::XButtonDown { button: 2 },
                    x,
                    y,
                    dpi: 0,
                    pointer: pkt.pointer,
                    modifiers_blocked: false,
                    at: pkt.start,
                },
            );
        }
        if (pkt.btn_flags & RI_MOUSE_WHEEL) != 0 {
            push_tls_event(
                ctx,
                HookInputEvent {
                    kind: HookEventKind::Wheel,
                    x: 0,
                    y: 0,
                    dpi: 96,
                    pointer: pkt.pointer,
                    modifiers_blocked: false,
                    at: pkt.start,
                },
            );
        }
    }

    fn sync_app_suspension(ctx: &mut HookThreadLocal) {
        let blacklist = ctx
            .rt
            .config
            .lock()
            .map(|c| c.blacklist.clone())
            .unwrap_or_default();
        let fg = inspect_foreground(&blacklist);
        let suspend = matches!(
            fg.suppression,
            Some(SuppressionReason::BlacklistedApp | SuppressionReason::FullscreenGame)
        );
        ctx.app_suspended = suspend;
        ctx.rt
            .hook_suspended_for_app
            .store(suspend, Ordering::Release);
    }

    #[allow(unsafe_code)]
    unsafe fn sync_hook_state(ctx: &mut HookThreadLocal) {
        let want = desired_hook_installed(
            decode_mode(ctx.rt.capture_mode.load(Ordering::Relaxed)),
            ctx.rt.alt_right_enabled.load(Ordering::Relaxed),
            ctx.rt.suppress_alt_right_menu.load(Ordering::Relaxed),
            ctx.app_suspended,
            ctx.rt.hotkey_only_popup.load(Ordering::Relaxed),
        );

        if want && ctx.hook.is_null() {
            let h =
                unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(low_level_mouse_proc), ctx.hmod, 0) };
            ctx.hook = h;
            ctx.rt.hook_active.store(!h.is_null(), Ordering::Release);
            ctx.rt.missed_hook_clicks.store(0, Ordering::Relaxed);
            ctx.rt.pending_raw_click_ms.store(0, Ordering::Release);
            if h.is_null() {
                let err = std::io::Error::last_os_error();
                tracing::warn!(error = %err, "WH_MOUSE_LL install failed");
            } else {
                tracing::info!("WH_MOUSE_LL dynamically installed");
            }
        } else if !want && !ctx.hook.is_null() {
            unsafe {
                let _ = UnhookWindowsHookEx(ctx.hook);
            }
            ctx.hook = std::ptr::null_mut();
            ctx.rt.hook_active.store(false, Ordering::Release);
            ctx.rt.missed_hook_clicks.store(0, Ordering::Relaxed);
            ctx.rt.pending_raw_click_ms.store(0, Ordering::Release);
            ctx.suppress_next_secondary_up = false;
            tracing::info!("WH_MOUSE_LL dynamically removed");
        }
    }

    #[allow(unsafe_code)]
    unsafe fn sync_quick_actions_hotkey(ctx: &mut HookThreadLocal) {
        unsafe { sync_secondary_hotkeys_on_hwnd(ctx.hwnd, &ctx.rt) };
    }

    fn claim_hotkey_fire_slot(rt: &RuntimeShared) -> bool {
        let now_ms = u64::try_from(rt.boot_instant.elapsed().as_millis()).unwrap_or(0).max(1);
        let prev = rt.last_hotkey_fire_ms.load(Ordering::Acquire);
        if prev != 0 && now_ms.saturating_sub(prev) < HOTKEY_DEDUP_MS {
            return false;
        }
        rt.last_hotkey_fire_ms
            .compare_exchange(prev, now_ms, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    #[allow(unsafe_code)]
    unsafe extern "system" fn low_level_hotkey_kbd_proc(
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

        let mut swallow = false;
        HOOK_TLS.with(|slot| {
            let Ok(mut borrow) = slot.try_borrow_mut() else {
                return;
            };
            let Some(ctx) = borrow.as_mut() else {
                return;
            };

            let vk = kb.vkCode;
            if is_up {
                if ctx.suppressed_hotkey_vk == Some(vk) {
                    ctx.suppressed_hotkey_vk = None;
                    ctx.hotkey_down_latch = false;
                    swallow = true;
                } else {
                    let packed = ctx.rt.popup_hotkey_packed.load(Ordering::Acquire);
                    if vk == (packed & 0xFF) {
                        ctx.hotkey_down_latch = false;
                    }
                }
                return;
            }

            let packed = ctx.rt.popup_hotkey_packed.load(Ordering::Acquire);
            if packed == 0 {
                return;
            }
            let alt_held = unsafe { GetAsyncKeyState(i32::from(VK_MENU)) } < 0 || (kb.flags & 0x20) != 0;
            let ctrl_held = unsafe { GetAsyncKeyState(i32::from(VK_CONTROL)) } < 0;
            let shift_held = unsafe { GetAsyncKeyState(i32::from(VK_SHIFT)) } < 0;
            let win_held = unsafe {
                GetAsyncKeyState(i32::from(VK_LWIN)) < 0 || GetAsyncKeyState(i32::from(VK_RWIN)) < 0
            };

            let matches_primary =
                match_packed_hotkey(packed, vk, ctrl_held, alt_held, shift_held, win_held);
            if !matches_primary {
                return;
            }

            if ctx.rt.hotkey_alt_v_ok.load(Ordering::Acquire) {
                // RegisterHotKey owns OS hotkey interception (including over elevated UIPI windows).
                return;
            }

            if ctx.hotkey_down_latch {
                swallow = true;
                return;
            }
            ctx.hotkey_down_latch = true;
            ctx.suppressed_hotkey_vk = Some(vk);
            swallow = true;
            if claim_hotkey_fire_slot(&ctx.rt) {
                let (x, y) = physical_cursor_pos();
                push_tls_event(
                    ctx,
                    HookInputEvent {
                        kind: HookEventKind::HotkeyForced,
                        x,
                        y,
                        dpi: 0,
                        pointer: InputPointerKind::Mouse,
                        modifiers_blocked: false,
                        at: Instant::now(),
                    },
                );
            }
        });

        if swallow {
            1
        } else {
            unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
        }
    }

    #[allow(unsafe_code)]
    unsafe fn sync_hotkey_kbd_hook(ctx: &mut HookThreadLocal) {
        let need_fallback = !ctx.rt.hotkey_alt_v_ok.load(Ordering::Acquire)
            && ctx.rt.popup_hotkey_packed.load(Ordering::Acquire) != 0;
        if need_fallback && ctx.kbd_hook.is_null() {
            let h = unsafe {
                SetWindowsHookExW(WH_KEYBOARD_LL, Some(low_level_hotkey_kbd_proc), ctx.hmod, 0)
            };
            ctx.kbd_hook = h;
            ctx.rt
                .hotkey_kbd_fallback_ok
                .store(!h.is_null(), Ordering::Release);
            if h.is_null() {
                tracing::warn!(
                    error = %std::io::Error::last_os_error(),
                    "WH_KEYBOARD_LL hotkey fallback install failed"
                );
            }
        } else if !need_fallback && !ctx.kbd_hook.is_null() {
            unsafe {
                let _ = UnhookWindowsHookEx(ctx.kbd_hook);
            }
            ctx.kbd_hook = std::ptr::null_mut();
            ctx.rt
                .hotkey_kbd_fallback_ok
                .store(false, Ordering::Release);
            ctx.suppressed_hotkey_vk = None;
            ctx.hotkey_down_latch = false;
        }
    }

    #[allow(unsafe_code)]
    unsafe fn sync_popup_hotkey_on_hwnd(hwnd: HWND, rt: &RuntimeShared) {
        let binding = rt
            .config
            .lock()
            .map(|c| c.popup_hotkey.clone())
            .unwrap_or_default()
            .sanitized();
        unsafe {
            let _ = UnregisterHotKey(hwnd, HOTKEY_ALT_V_ID);
        }
        let primary_ok = if let Some((mods, vk)) = binding.to_win32_mod_vk() {
            rt.popup_hotkey_packed
                .store(pack_popup_hotkey(mods, vk), Ordering::Release);
            let ok = unsafe { RegisterHotKey(hwnd, HOTKEY_ALT_V_ID, mods, vk) } != 0;
            if !ok {
                tracing::warn!(
                    hotkey = %binding.display_label(),
                    error = %std::io::Error::last_os_error(),
                    "RegisterHotKey(custom popup hotkey) unavailable; relying on WH_KEYBOARD_LL fallback"
                );
            }
            ok
        } else {
            rt.popup_hotkey_packed.store(0, Ordering::Release);
            false
        };
        rt.hotkey_alt_v_ok.store(primary_ok, Ordering::Release);
    }

    #[allow(unsafe_code)]
    unsafe fn sync_secondary_hotkey_slot(
        hwnd: HWND,
        hotkey_id: i32,
        mods: u32,
        vk: u32,
        enabled: bool,
        ok_flag: &AtomicBool,
        label: &str,
    ) {
        let _ = unsafe { UnregisterHotKey(hwnd, hotkey_id) };
        if !enabled {
            ok_flag.store(false, Ordering::Release);
            return;
        }
        let ok = unsafe { RegisterHotKey(hwnd, hotkey_id, mods | MOD_NOREPEAT, vk) } != 0;
        ok_flag.store(ok, Ordering::Release);
        if !ok {
            tracing::warn!(
                hotkey = label,
                error = %std::io::Error::last_os_error(),
                "Secondary global hotkey unavailable"
            );
        }
    }

    #[allow(unsafe_code)]
    unsafe fn sync_secondary_hotkeys_on_hwnd(hwnd: HWND, rt: &RuntimeShared) {
        let cfg = rt.config.lock().map(|c| c.clone()).unwrap_or_default();
        let qa_enabled =
            cfg.quick_actions_hotkey_enabled && rt.quick_actions_hotkey_enabled.load(Ordering::Acquire);
        let slots = [
            (
                HOTKEY_ALT_SHIFT_O_ID,
                MOD_ALT | MOD_SHIFT,
                u32::from(b'O'),
                cfg.ocr_hotkey_enabled,
                &rt.hotkey_ocr_ok,
                "Alt+Shift+O",
            ),
            (
                HOTKEY_ALT_SHIFT_T_ID,
                MOD_ALT | MOD_SHIFT,
                u32::from(b'T'),
                qa_enabled,
                &rt.quick_actions_hotkey_registered,
                "Alt+Shift+T",
            ),
            (
                HOTKEY_PRIVACY_BLUR_ID,
                MOD_ALT | MOD_SHIFT,
                u32::from(b'B'),
                cfg.privacy_blur_hotkey_enabled,
                &rt.hotkey_privacy_blur_ok,
                "Alt+Shift+B",
            ),
            (
                HOTKEY_PANIC_LOCK_ID,
                MOD_ALT | MOD_SHIFT,
                u32::from(b'L'),
                cfg.panic_lock_hotkey_enabled,
                &rt.hotkey_panic_lock_ok,
                "Alt+Shift+L",
            ),
            (
                HOTKEY_QUEUE_NEXT_ID,
                MOD_CONTROL | MOD_ALT,
                u32::from(b'V'),
                cfg.queue_next_hotkey_enabled,
                &rt.hotkey_queue_next_ok,
                "Ctrl+Alt+V",
            ),
            (
                HOTKEY_QUICK_CAPTURE_ID,
                MOD_CONTROL | MOD_ALT,
                u32::from(b'N'),
                cfg.quick_capture_hotkey_enabled,
                &rt.hotkey_quick_capture_ok,
                "Ctrl+Alt+N",
            ),
            (
                HOTKEY_REPEAT_LAST_ID,
                MOD_CONTROL | MOD_ALT,
                u32::from(b'R'),
                cfg.repeat_last_hotkey_enabled,
                &rt.hotkey_repeat_last_ok,
                "Ctrl+Alt+R",
            ),
            (
                HOTKEY_REPEAT_LAST_PLAIN_ID,
                MOD_CONTROL | MOD_ALT | MOD_SHIFT,
                u32::from(b'R'),
                cfg.repeat_last_hotkey_enabled,
                &rt.hotkey_repeat_last_ok,
                "Ctrl+Alt+Shift+R",
            ),
        ];
        for (id, mods, vk, enabled, flag, label) in slots {
            unsafe {
                sync_secondary_hotkey_slot(hwnd, id, mods, vk, enabled, flag, label);
            }
        }
        for (id, vk) in [
            (HOTKEY_QUICK_SLOT_1_ID, 0x31_u32),
            (HOTKEY_QUICK_SLOT_2_ID, 0x32_u32),
            (HOTKEY_QUICK_SLOT_3_ID, 0x33_u32),
        ] {
            unsafe {
                let _ = RegisterHotKey(hwnd, id, MOD_CONTROL | MOD_ALT, vk);
            }
        }
    }

    #[allow(unsafe_code)]
    unsafe fn sync_popup_hotkey(ctx: &mut HookThreadLocal) {
        unsafe {
            sync_popup_hotkey_on_hwnd(ctx.hwnd, &ctx.rt);
            sync_hotkey_kbd_hook(ctx);
            sync_secondary_hotkeys_on_hwnd(ctx.hwnd, &ctx.rt);
        }
    }

    #[allow(unsafe_code)]
    unsafe fn reinstall_hook_in_tls(ctx: &mut HookThreadLocal) {
        if !ctx.hook.is_null() {
            unsafe {
                let _ = UnhookWindowsHookEx(ctx.hook);
            }
            ctx.hook = std::ptr::null_mut();
        }
        unsafe { sync_hook_state(ctx) };
        ctx.rt.latency.record_hook_reinstall();
        tracing::warn!("WH_MOUSE_LL silent timeout detected via Raw Input; hook reinstalled");
    }

    #[allow(unsafe_code)]
    unsafe fn register_raw_devices(hwnd: HWND, rt: &RuntimeShared) -> bool {
        let mouse_dev = RAWINPUTDEVICE {
            usUsagePage: 0x01,
            usUsage: 0x02,
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        };
        let sz = u32::try_from(std::mem::size_of::<RAWINPUTDEVICE>()).unwrap_or(16);
        let ok = unsafe { RegisterRawInputDevices(&raw const mouse_dev, 1, sz) } != 0;
        rt.raw_input_active.store(ok, Ordering::Release);

        // Best-effort digitizer (Touchscreen + Pen) registration; harmless on non-touch desktops
        let digitizers = [
            RAWINPUTDEVICE {
                usUsagePage: 0x0D,
                usUsage: 0x04,
                dwFlags: RIDEV_INPUTSINK,
                hwndTarget: hwnd,
            },
            RAWINPUTDEVICE {
                usUsagePage: 0x0D,
                usUsage: 0x02,
                dwFlags: RIDEV_INPUTSINK,
                hwndTarget: hwnd,
            },
        ];
        let _ = unsafe { RegisterRawInputDevices(digitizers.as_ptr(), 2, sz) };
        ok
    }

    pub struct Win32Engine {
        rt: Arc<RuntimeShared>,
        hwnd_raw: AtomicIsize,
        hook_thread_id: AtomicU32,
        hook_join: Mutex<Option<JoinHandle<()>>>,
        sm_join: Mutex<Option<JoinHandle<()>>>,
    }

    impl Win32Engine {
        pub fn start(initial_cfg: &InputConfig, sink: Arc<dyn TriggerSink>) -> Option<Self> {
            if ENGINE_RUNNING
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                tracing::warn!("Win32Engine already running; refusing duplicate start");
                return None;
            }

            let ring = Arc::new(SpscRing::<HookInputEvent, 512>::new());
            let (tx, rx) = ring.split();

            let rt = Arc::new(RuntimeShared {
                wake: WakeSignal::new(),
                latency: LatencyTracker::new(),
                left_active: AtomicBool::new(false),
                right_active: AtomicBool::new(false),
                release_guard_armed: AtomicBool::new(false),
                running: AtomicBool::new(true),
                raw_input_active: AtomicBool::new(false),
                hook_active: AtomicBool::new(false),
                hook_suspended_for_app: AtomicBool::new(false),
                hotkey_alt_v_ok: AtomicBool::new(false),
                hotkey_only_popup: AtomicBool::new(initial_cfg.hotkey_only_popup),
                hotkey_kbd_fallback_ok: AtomicBool::new(false),
                popup_hotkey_packed: AtomicU32::new(0),
                boot_instant: Instant::now(),
                last_hotkey_fire_ms: AtomicU64::new(0),
                hotkey_privacy_blur_ok: AtomicBool::new(false),
                hotkey_panic_lock_ok: AtomicBool::new(false),
                hotkey_ocr_ok: AtomicBool::new(false),
                quick_actions_hotkey_enabled: AtomicBool::new(initial_cfg.quick_actions_hotkey_enabled),
                quick_actions_hotkey_registered: AtomicBool::new(false),
                hotkey_queue_next_ok: AtomicBool::new(false),
                hotkey_quick_capture_ok: AtomicBool::new(false),
                hotkey_repeat_last_ok: AtomicBool::new(false),
                alt_right_enabled: AtomicBool::new(initial_cfg.alt_right_click),
                suppress_alt_right_menu: AtomicBool::new(initial_cfg.suppress_alt_right_menu),
                capture_mode: AtomicU32::new(encode_mode(initial_cfg.capture_mode)),
                missed_hook_clicks: AtomicU32::new(0),
                pending_raw_click_ms: AtomicU64::new(0),
                config: Mutex::new(initial_cfg.clone()),
                sink: Arc::clone(&sink),
            });

            let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<(u32, isize)>(1);
            let rt_hook = Arc::clone(&rt);
            let Ok(hook_join) = std::thread::Builder::new()
                .name("panom-mouse-hook".into())
                .spawn(move || {
                    run_hook_and_raw_loop(&rt_hook, tx, &ready_tx);
                })
            else {
                ENGINE_RUNNING.store(false, Ordering::Release);
                return None;
            };

            let Ok((tid, hwnd_isize)) = ready_rx.recv() else {
                rt.running.store(false, Ordering::Release);
                let _ = hook_join.join();
                ENGINE_RUNNING.store(false, Ordering::Release);
                return None;
            };
            if hwnd_isize == 0 {
                rt.running.store(false, Ordering::Release);
                let _ = hook_join.join();
                ENGINE_RUNNING.store(false, Ordering::Release);
                return None;
            }

            let rt_sm = Arc::clone(&rt);
            let Ok(sm_join) = std::thread::Builder::new()
                .name("panom-trigger-sm".into())
                .spawn(move || {
                    run_state_machine_loop(&rt_sm, rx, &sink);
                })
            else {
                rt.running.store(false, Ordering::Release);
                #[allow(unsafe_code)]
                unsafe {
                    let _ = PostMessageW(hwnd_isize as HWND, WM_APP_STOP, 0, 0);
                }
                let _ = hook_join.join();
                ENGINE_RUNNING.store(false, Ordering::Release);
                return None;
            };

            Some(Self {
                rt,
                hwnd_raw: AtomicIsize::new(hwnd_isize),
                hook_thread_id: AtomicU32::new(tid),
                hook_join: Mutex::new(Some(hook_join)),
                sm_join: Mutex::new(Some(sm_join)),
            })
        }

        pub fn update_config(&self, cfg: InputConfig) {
            self.rt
                .alt_right_enabled
                .store(cfg.alt_right_click, Ordering::Release);
            self.rt
                .suppress_alt_right_menu
                .store(cfg.suppress_alt_right_menu, Ordering::Release);
            self.rt
                .quick_actions_hotkey_enabled
                .store(cfg.quick_actions_hotkey_enabled, Ordering::Release);
            self.rt
                .hotkey_only_popup
                .store(cfg.hotkey_only_popup, Ordering::Release);
            self.rt
                .capture_mode
                .store(encode_mode(cfg.capture_mode), Ordering::Release);
            if let Ok(mut guard) = self.rt.config.lock() {
                *guard = cfg;
            }
            let hwnd_val = self.hwnd_raw.load(Ordering::Acquire);
            if hwnd_val != 0 {
                let mut sync_result: usize = 0;
                #[allow(unsafe_code)]
                unsafe {
                    let _ = SendMessageTimeoutW(
                        hwnd_val as HWND,
                        WM_APP_SYNC_HOOK,
                        0,
                        0,
                        SMTO_ABORTIFHUNG | SMTO_NORMAL,
                        500,
                        &raw mut sync_result,
                    );
                    let _ = SendMessageTimeoutW(
                        hwnd_val as HWND,
                        WM_APP_SYNC_HOTKEYS,
                        0,
                        0,
                        SMTO_ABORTIFHUNG | SMTO_NORMAL,
                        500,
                        &raw mut sync_result,
                    );
                }
            }
            self.rt.wake.notify();
        }

        pub fn reset_telemetry(&self) {
            self.rt.latency.reset();
        }

        pub fn disarm_release_guard(&self) {
            self.rt.release_guard_armed.store(false, Ordering::Release);
        }

        pub fn set_quick_actions_hotkey_enabled(&self, enabled: bool) {
            self.rt
                .quick_actions_hotkey_enabled
                .store(enabled, Ordering::Release);
            let hwnd_val = self.hwnd_raw.load(Ordering::Acquire);
            if hwnd_val != 0 {
                let mut sync_result: usize = 0;
                #[allow(unsafe_code)]
                unsafe {
                    let _ = SendMessageTimeoutW(
                        hwnd_val as HWND,
                        WM_APP_SYNC_QUICK_HOTKEY,
                        0,
                        0,
                        SMTO_ABORTIFHUNG | SMTO_NORMAL,
                        500,
                        &raw mut sync_result,
                    );
                }
            }
        }

        #[must_use]
        pub fn status(&self) -> EngineStatus {
            EngineStatus {
                raw_input_active: self.rt.raw_input_active.load(Ordering::Relaxed),
                hook_active: self.rt.hook_active.load(Ordering::Relaxed),
                hook_suspended_for_app: self.rt.hook_suspended_for_app.load(Ordering::Relaxed),
                hotkey_alt_v_registered: self.rt.hotkey_alt_v_ok.load(Ordering::Relaxed)
                    || self.rt.hotkey_kbd_fallback_ok.load(Ordering::Relaxed),
                hotkey_ctrl_shift_space_registered: false,
                hotkey_privacy_blur_registered: self
                    .rt
                    .hotkey_privacy_blur_ok
                    .load(Ordering::Relaxed),
                hotkey_panic_lock_registered: self
                    .rt
                    .hotkey_panic_lock_ok
                    .load(Ordering::Relaxed),
                hotkey_ocr_registered: self.rt.hotkey_ocr_ok.load(Ordering::Relaxed),
                hotkey_quick_actions_registered: self
                    .rt
                    .quick_actions_hotkey_registered
                    .load(Ordering::Relaxed),
                quick_actions_feature_enabled: self
                    .rt
                    .quick_actions_hotkey_enabled
                    .load(Ordering::Relaxed),
                hotkey_queue_next_registered: self
                    .rt
                    .hotkey_queue_next_ok
                    .load(Ordering::Relaxed),
                hotkey_quick_capture_registered: self
                    .rt
                    .hotkey_quick_capture_ok
                    .load(Ordering::Relaxed),
                hotkey_repeat_last_registered: self
                    .rt
                    .hotkey_repeat_last_ok
                    .load(Ordering::Relaxed),
                latency: self.rt.latency.snapshot(),
            }
        }

        #[cfg(test)]
        #[must_use]
        pub(crate) fn sink_hwnd_raw(&self) -> isize {
            self.hwnd_raw.load(Ordering::Acquire)
        }
    }

    impl Drop for Win32Engine {
        fn drop(&mut self) {
            self.rt.running.store(false, Ordering::Release);
            self.rt.wake.notify();
            let hwnd_val = self.hwnd_raw.swap(0, Ordering::AcqRel);
            if hwnd_val != 0 {
                #[allow(unsafe_code)]
                unsafe {
                    let _ = PostMessageW(hwnd_val as HWND, WM_APP_STOP, 0, 0);
                }
            } else {
                let tid = self.hook_thread_id.load(Ordering::Acquire);
                if tid != 0 {
                    #[allow(unsafe_code)]
                    unsafe {
                        let _ = PostThreadMessageW(tid, WM_QUIT, 0, 0);
                    }
                }
            }

            if let Ok(mut j) = self.hook_join.lock()
                && let Some(h) = j.take()
            {
                let _ = h.join();
            }
            if let Ok(mut j) = self.sm_join.lock()
                && let Some(h) = j.take()
            {
                let _ = h.join();
            }
            ENGINE_RUNNING.store(false, Ordering::Release);
        }
    }

    #[allow(unsafe_code)]
    unsafe fn create_sink_window(hmod: HMODULE) -> HWND {
        unsafe {
            let mut class_name: Vec<u16> = "PanomInputSinkWindow\0".encode_utf16().collect();
            let wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(input_sink_wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hmod,
                hIcon: std::ptr::null_mut(),
                hCursor: std::ptr::null_mut(),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class_name.as_mut_ptr(),
            };
            let _ = RegisterClassW(&raw const wc);
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class_name.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hmod,
                std::ptr::null(),
            )
        }
    }

    #[allow(unsafe_code, clippy::too_many_lines)]
    fn run_hook_and_raw_loop(
        rt: &Arc<RuntimeShared>,
        tx: SpscProducer<HookInputEvent, 512>,
        ready_tx: &std::sync::mpsc::SyncSender<(u32, isize)>,
    ) {
        unsafe {
            let tid = GetCurrentThreadId();
            let hmod = GetModuleHandleW(std::ptr::null());
            let hwnd = create_sink_window(hmod);

            if hwnd.is_null() {
                let _ = ready_tx.send((tid, 0));
                return;
            }

            let raw_ok = register_raw_devices(hwnd, rt);
            if raw_ok {
                tracing::info!("Raw Input background mouse sink registered");
            } else {
                tracing::warn!(error = %std::io::Error::last_os_error(), "RegisterRawInputDevices failed");
            }

            sync_popup_hotkey_on_hwnd(hwnd, rt);
            sync_secondary_hotkeys_on_hwnd(hwnd, rt);

            let power_notify = RegisterSuspendResumeNotification(hwnd, DEVICE_NOTIFY_WINDOW_HANDLE);
            if power_notify == 0 {
                tracing::warn!(
                    error = %std::io::Error::last_os_error(),
                    "RegisterSuspendResumeNotification failed; suspend lock fallback via WTS only"
                );
            }
            let display_power_notify = RegisterPowerSettingNotification(
                hwnd.cast(),
                &raw const GUID_CONSOLE_DISPLAY_STATE,
                DEVICE_NOTIFY_WINDOW_HANDLE,
            );
            if display_power_notify == 0 {
                tracing::warn!(
                    error = %std::io::Error::last_os_error(),
                    "RegisterPowerSettingNotification(GUID_CONSOLE_DISPLAY_STATE) failed"
                );
            }
            let wts_registered = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) != 0;
            if !wts_registered {
                tracing::warn!(
                    error = %std::io::Error::last_os_error(),
                    "WTSRegisterSessionNotification failed; Win+L lock notifications unavailable"
                );
            }
            let win_event_hook = SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                std::ptr::null_mut(),
                Some(win_event_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            );

            let mut tls = HookThreadLocal {
                rt: Arc::clone(rt),
                tx,
                hwnd,
                hmod,
                hook: std::ptr::null_mut(),
                kbd_hook: std::ptr::null_mut(),
                suppressed_hotkey_vk: None,
                hotkey_down_latch: false,
                power_notify,
                display_power_notify,
                win_event_hook,
                wts_registered,
                app_suspended: false,
                suppress_next_secondary_up: false,
                hid_cache: [None; 8],
                hid_cache_cursor: 0,
                last_hid_pointer: None,
            };
            sync_app_suspension(&mut tls);
            sync_hook_state(&mut tls);
            sync_hotkey_kbd_hook(&mut tls);

            HOOK_TLS.with(|slot| {
                *slot.borrow_mut() = Some(tls);
            });
            let _ = ready_tx.send((tid, hwnd as isize));

            let mut msg = std::mem::zeroed::<MSG>();
            while rt.running.load(Ordering::Acquire)
                && GetMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0) > 0
            {
                let _ = TranslateMessage(&raw const msg);
                DispatchMessageW(&raw const msg);
            }

            HOOK_TLS.with(|slot| {
                if let Some(mut ctx) = slot.borrow_mut().take() {
                    if !ctx.hook.is_null() {
                        let _ = UnhookWindowsHookEx(ctx.hook);
                        ctx.hook = std::ptr::null_mut();
                        ctx.rt.hook_active.store(false, Ordering::Release);
                    }
                    if !ctx.kbd_hook.is_null() {
                        let _ = UnhookWindowsHookEx(ctx.kbd_hook);
                        ctx.kbd_hook = std::ptr::null_mut();
                        ctx.rt.hotkey_kbd_fallback_ok.store(false, Ordering::Release);
                    }
                    if !ctx.win_event_hook.is_null() {
                        let _ = UnhookWinEvent(ctx.win_event_hook);
                    }
                    if ctx.power_notify != 0 {
                        let _ = UnregisterSuspendResumeNotification(ctx.power_notify);
                    }
                    if ctx.display_power_notify != 0 {
                        let _ = UnregisterPowerSettingNotification(ctx.display_power_notify);
                    }
                    if ctx.wts_registered {
                        let _ = WTSUnRegisterSessionNotification(ctx.hwnd);
                    }
                    let _ = UnregisterHotKey(ctx.hwnd, HOTKEY_ALT_V_ID);
                    let _ = UnregisterHotKey(ctx.hwnd, HOTKEY_ALT_SHIFT_O_ID);
                    let _ = UnregisterHotKey(ctx.hwnd, HOTKEY_ALT_SHIFT_T_ID);
                    let _ = UnregisterHotKey(ctx.hwnd, HOTKEY_PRIVACY_BLUR_ID);
                    let _ = UnregisterHotKey(ctx.hwnd, HOTKEY_PANIC_LOCK_ID);
                    let _ = UnregisterHotKey(ctx.hwnd, HOTKEY_QUEUE_NEXT_ID);
                    let _ = UnregisterHotKey(ctx.hwnd, HOTKEY_QUICK_CAPTURE_ID);
                    let _ = UnregisterHotKey(ctx.hwnd, HOTKEY_REPEAT_LAST_ID);
                    let _ = UnregisterHotKey(ctx.hwnd, HOTKEY_REPEAT_LAST_PLAIN_ID);
                    let _ = UnregisterHotKey(ctx.hwnd, HOTKEY_QUICK_SLOT_1_ID);
                    let _ = UnregisterHotKey(ctx.hwnd, HOTKEY_QUICK_SLOT_2_ID);
                    let _ = UnregisterHotKey(ctx.hwnd, HOTKEY_QUICK_SLOT_3_ID);
                    let _ = DestroyWindow(ctx.hwnd);
                }
            });
            rt.raw_input_active.store(false, Ordering::Release);
        }
    }

    fn run_state_machine_loop(
        rt: &RuntimeShared,
        mut rx: SpscConsumer<HookInputEvent, 512>,
        sink: &Arc<dyn TriggerSink>,
    ) {
        let initial_cfg = rt.config.lock().map(|c| c.clone()).unwrap_or_default();
        let mut active_cfg = initial_cfg;
        let mut pipeline = TriggerPipeline::default_providers();

        while rt.running.load(Ordering::Acquire) {
            if let Ok(latest) = rt.config.try_lock()
                && *latest != active_cfg
            {
                active_cfg = latest.clone();
            }

            while let Some(mut ev) = rx.pop() {
                if ev.dpi == 0
                    && matches!(
                        ev.kind,
                        HookEventKind::LeftDown
                            | HookEventKind::RightDown { .. }
                            | HookEventKind::MiddleDown
                            | HookEventKind::XButtonDown { .. }
                            | HookEventKind::HotkeyForced
                    )
                {
                    ev.dpi = query_dpi_at_point(ev.x, ev.y);
                }
                if matches!(
                    ev.kind,
                    HookEventKind::LeftDown
                        | HookEventKind::RightDown { .. }
                        | HookEventKind::MiddleDown
                        | HookEventKind::XButtonDown { .. }
                ) {
                    sink.on_pointer_down(ev.x, ev.y);
                } else if let HookEventKind::ForegroundChanged { hwnd } = ev.kind {
                    sink.on_foreground_changed(hwnd);
                } else if matches!(ev.kind, HookEventKind::OcrSnipHotkey) {
                    sink.on_ocr_snip_hotkey();
                } else if matches!(ev.kind, HookEventKind::QuickActionsHotkey) {
                    sink.on_quick_actions_hotkey(ev.x, ev.y);
                } else if matches!(ev.kind, HookEventKind::PrivacyBlurHotkey) {
                    sink.on_privacy_blur_hotkey();
                } else if matches!(ev.kind, HookEventKind::QueuePasteNextHotkey) {
                    sink.on_queue_next_hotkey();
                } else if matches!(ev.kind, HookEventKind::QuickCaptureHotkey) {
                    sink.on_quick_capture_hotkey();
                } else if matches!(ev.kind, HookEventKind::RepeatLastHotkey) {
                    sink.on_repeat_last_hotkey();
                } else if matches!(ev.kind, HookEventKind::RepeatLastPlainHotkey) {
                    sink.on_repeat_last_plain_hotkey();
                } else if let HookEventKind::QuickSlotHotkey { slot } = ev.kind {
                    sink.on_quick_slot_hotkey(slot);
                }
                for action in pipeline.process_event(&ev, &active_cfg) {
                    dispatch_action(rt, &active_cfg, sink, action);
                }
            }

            let now = Instant::now();
            for action in pipeline.tick(now, &active_cfg) {
                dispatch_action(rt, &active_cfg, sink, action);
            }

            let wait_ms = pipeline.next_wait_ms(Instant::now(), &active_cfg);
            rt.wake.wait_timeout(wait_ms);
        }
    }

    fn dispatch_action(
        rt: &RuntimeShared,
        cfg: &InputConfig,
        sink: &Arc<dyn TriggerSink>,
        action: MachineAction,
    ) {
        match action {
            MachineAction::Prefetch { x, y, dpi, pointer } => sink.on_prefetch(x, y, dpi, pointer),
            MachineAction::Trigger {
                x,
                y,
                dpi,
                source,
                pointer,
                pre_heated,
                force_everywhere,
            } => {
                let fg = inspect_foreground(&cfg.blacklist);
                if source == super::super::TriggerSource::LongPress
                    && fg.suppression.is_none()
                    && rt.hook_active.load(Ordering::Acquire)
                {
                    rt.release_guard_armed.store(true, Ordering::Release);
                }
                sink.on_trigger(TriggerRequest {
                    x,
                    y,
                    dpi,
                    source,
                    pointer,
                    pre_heated,
                    force_everywhere,
                    foreground_process: fg.process_name,
                    uipi_elevated: fg.uipi_elevated,
                    suppressed_reason: fg.suppression,
                });
            }
            MachineAction::ReleaseGuardConsumed | MachineAction::ClearedByPowerResume => {
                rt.release_guard_armed.store(false, Ordering::Release);
            }
            MachineAction::CancelledDragging => {}
        }
    }

    /// Benchmarks both Idle 1ns move rejection and real SPSC + `TriggerPipeline` throughput separately.
    #[must_use]
    pub fn run_100k_benchmark(idle_iters: u64, active_iters: u64) -> BenchmarkResult {
        let tracker = LatencyTracker::new();
        let cfg = InputConfig::default();
        let (mut tx, mut rx) = Arc::new(SpscRing::<HookInputEvent, 512>::new()).split();
        let mut pipeline = TriggerPipeline::default_providers();
        let base = Instant::now();

        let idle_start = Instant::now();
        for _ in 0..idle_iters {
            tracker.record_idle_move_drop();
        }
        let idle_total_ns = u64::try_from(idle_start.elapsed().as_nanos()).unwrap_or(0);
        let idle_drop_avg_ns = idle_total_ns.checked_div(idle_iters).unwrap_or(0);

        for i in 0..active_iters {
            let t0 = Instant::now();
            let step = i % 3;
            let (kind, x) = if step == 0 {
                (HookEventKind::LeftDown, 400)
            } else if step == 1 {
                (HookEventKind::MoveAbsolute, 402)
            } else {
                (HookEventKind::LeftUp, 402)
            };
            let ev = HookInputEvent {
                kind,
                x,
                y: 300,
                dpi: 96,
                pointer: InputPointerKind::Mouse,
                modifiers_blocked: false,
                at: base,
            };
            if tx.push(ev)
                && let Some(popped) = rx.pop()
            {
                let _ = pipeline.process_event(&popped, &cfg);
            }
            let ns = u64::try_from(t0.elapsed().as_nanos()).unwrap_or(0);
            tracker.record_callback_ns(ns);
        }

        let snap = tracker.snapshot();
        BenchmarkResult {
            iterations: idle_iters + active_iters,
            idle_iterations: idle_iters,
            active_iterations: active_iters,
            idle_drop_avg_ns,
            active_pipeline_avg_ns: snap.avg_ns,
            p99_upper_us: snap.p99_upper_us,
            max_ns: snap.max_ns,
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn latency_benchmark_50k_active_spsc_pipeline_stays_far_below_1ms() {
            let res = run_100k_benchmark(50_000, 50_000);
            assert!(
                res.active_pipeline_avg_ns < 50_000,
                "active_pipeline_avg_ns too slow: {}",
                res.active_pipeline_avg_ns
            );
            assert!(
                res.p99_upper_us < 1_000,
                "p99_upper_us exceeded 1 ms: {}",
                res.p99_upper_us
            );
        }

        #[test]
        fn parse_raw_input_batch_handles_mixed_hid_and_mouse_packets_and_truncation() {
            let align = std::mem::align_of::<usize>();
            let hdr_sz = std::mem::size_of::<RAWINPUTHEADER>();
            let mouse_sz = std::mem::size_of::<RAWMOUSE>();

            // Packet 1: small HID packet (hdr_sz + 4 bytes, smaller than size_of::<RAWINPUT>())
            let pkt1_sz = hdr_sz + 4;
            let pkt1_aligned = (pkt1_sz + align - 1) & !(align - 1);

            // Packet 2: full MOUSE packet
            let pkt2_sz = hdr_sz + mouse_sz;
            let pkt2_aligned = (pkt2_sz + align - 1) & !(align - 1);

            let mut buf = vec![0u8; pkt1_aligned + pkt2_aligned + 16];

            let hdr1 = RAWINPUTHEADER {
                dwType: RIM_TYPEHID,
                dwSize: u32::try_from(pkt1_sz).expect("pkt1_sz"),
                hDevice: std::ptr::null_mut(),
                wParam: 0,
            };
            #[allow(unsafe_code)]
            unsafe {
                std::ptr::write_unaligned(buf.as_mut_ptr().cast::<RAWINPUTHEADER>(), hdr1);
            }

            let hdr2 = RAWINPUTHEADER {
                dwType: RIM_TYPEMOUSE,
                dwSize: u32::try_from(pkt2_sz).expect("pkt2_sz"),
                hDevice: std::ptr::null_mut(),
                wParam: 0,
            };
            let mouse2 = RAWMOUSE {
                lLastX: 17,
                lLastY: -9,
                ..Default::default()
            };
            #[allow(unsafe_code)]
            unsafe {
                std::ptr::write_unaligned(
                    buf.as_mut_ptr().add(pkt1_aligned).cast::<RAWINPUTHEADER>(),
                    hdr2,
                );
                std::ptr::write_unaligned(
                    buf.as_mut_ptr()
                        .add(pkt1_aligned + hdr_sz)
                        .cast::<RAWMOUSE>(),
                    mouse2,
                );
            }

            let mut seen_hid = 0usize;
            let mut seen_mouse = Vec::new();
            parse_raw_input_batch(&buf[..pkt1_aligned + pkt2_sz], 5, |pkt| match pkt {
                DecodedRawPacket::Hid(_) => seen_hid += 1,
                DecodedRawPacket::Mouse(_, m) => seen_mouse.push((m.lLastX, m.lLastY)),
            });
            assert_eq!(seen_hid, 1);
            assert_eq!(seen_mouse, vec![(17, -9)]);

            // Truncated trailing mouse packet must be ignored cleanly without UB
            let mut trunc_seen = 0usize;
            parse_raw_input_batch(&buf[..pkt1_aligned + hdr_sz + 2], 2, |_| {
                trunc_seen += 1;
            });
            assert_eq!(trunc_seen, 1);
        }

        #[test]
        fn classify_pointer_uses_mi_wp_signature_and_hid_digitizer_hint() {
            let now = Instant::now();
            assert_eq!(
                classify_pointer_with_hid_hint(MI_WP_SIGNATURE | MI_WP_PEN_MASK, None, now),
                InputPointerKind::Touch
            );
            assert_eq!(
                classify_pointer_with_hid_hint(MI_WP_SIGNATURE, None, now),
                InputPointerKind::Pen
            );
            // Fresh HID hint classifies subsequent emulated mouse packet within 50 ms
            assert_eq!(
                classify_pointer_with_hid_hint(
                    0,
                    Some((InputPointerKind::Touch, now)),
                    now + Duration::from_millis(25)
                ),
                InputPointerKind::Touch
            );
            // Stale (>50 ms) HID hint falls back to Mouse
            assert_eq!(
                classify_pointer_with_hid_hint(
                    0,
                    Some((InputPointerKind::Touch, now)),
                    now + Duration::from_millis(80)
                ),
                InputPointerKind::Mouse
            );
        }

        #[test]
        fn secondary_suppression_pairs_down_and_up_without_leaking() {
            let mut armed = false;
            // Alt+RightDown arms and suppresses both down and matching up
            assert!(evaluate_secondary_suppression(
                &mut armed,
                SecondaryEdge::Down,
                true,
                true
            ));
            assert!(armed);
            assert!(evaluate_secondary_suppression(
                &mut armed,
                SecondaryEdge::Up,
                true,
                false
            ));
            assert!(!armed);

            // Second ordinary RightUp without paired Alt+RightDown passes through
            assert!(!evaluate_secondary_suppression(
                &mut armed,
                SecondaryEdge::Up,
                true,
                false
            ));
            // Ordinary RightDown (alt_held=false) passes through
            assert!(!evaluate_secondary_suppression(
                &mut armed,
                SecondaryEdge::Down,
                true,
                false
            ));
        }

        #[test]
        fn session_lock_and_suspend_messages_immediately_lock_storage_vault() {
            use crate::input::InputPointerKind;
            use crate::paths::AppPaths;
            use crate::storage::StorageEngine;

            struct VaultLockSink {
                engine: Arc<StorageEngine>,
            }
            impl TriggerSink for VaultLockSink {
                fn on_prefetch(&self, _x: i32, _y: i32, _dpi: u32, _p: InputPointerKind) {}
                fn on_trigger(&self, _req: super::super::super::TriggerRequest) {}
                fn on_session_lock_or_suspend(&self) {
                    self.engine.lock_vault();
                }
            }

            let tmp = std::env::temp_dir().join(format!("panom_wts_lock_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&tmp);
            let paths = AppPaths::from_root(tmp.clone(), true).expect("paths");
            let storage = Arc::new(StorageEngine::open(&paths).expect("storage"));
            let _rec = storage.setup_vault("WtsSessionPass!26").expect("setup vault");
            assert!(storage.diagnostics().vault_unlocked);

            let sink: Arc<dyn TriggerSink> = Arc::new(VaultLockSink {
                engine: Arc::clone(&storage),
            });
            let engine = Win32Engine::start(&InputConfig::default(), sink).expect("start Win32Engine");
            let hwnd = engine.sink_hwnd_raw() as HWND;
            assert!(!hwnd.is_null());

            // 1. Send real WM_WTSSESSION_CHANGE(WTS_SESSION_LOCK) -> vault MUST lock immediately
            #[allow(unsafe_code)]
            let posted = unsafe {
                PostMessageW(
                    hwnd,
                    WM_WTSSESSION_CHANGE,
                    usize::try_from(WTS_SESSION_LOCK).unwrap_or(7),
                    0,
                )
            };
            assert_ne!(posted, 0);
            let deadline = Instant::now() + Duration::from_secs(2);
            while storage.diagnostics().vault_unlocked && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(
                !storage.diagnostics().vault_unlocked,
                "WTS_SESSION_LOCK did not lock vault"
            );

            // 2. Re-unlock and send real WM_POWERBROADCAST(PBT_APMSUSPEND) -> vault MUST lock again
            storage
                .unlock_vault_with_password("WtsSessionPass!26")
                .expect("re-unlock");
            assert!(storage.diagnostics().vault_unlocked);
            #[allow(unsafe_code)]
            let posted_susp = unsafe {
                PostMessageW(
                    hwnd,
                    WM_POWERBROADCAST,
                    usize::try_from(PBT_APMSUSPEND).unwrap_or(4),
                    0,
                )
            };
            assert_ne!(posted_susp, 0);
            let deadline2 = Instant::now() + Duration::from_secs(2);
            while storage.diagnostics().vault_unlocked && Instant::now() < deadline2 {
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(
                !storage.diagnostics().vault_unlocked,
                "PBT_APMSUSPEND did not lock vault"
            );

            drop(engine);
            storage.shutdown();
            drop(storage);
            let _ = std::fs::remove_dir_all(&tmp);
        }

        #[test]
        fn packed_popup_hotkey_fallback_matcher_handles_modifiers_accurately() {
            let alt_v = pack_popup_hotkey(MOD_ALT | MOD_NOREPEAT, u32::from(b'V'));
            assert!(match_packed_hotkey(alt_v, u32::from(b'V'), false, true, false, false));
            assert!(!match_packed_hotkey(alt_v, u32::from(b'V'), true, true, false, false));
            assert!(!match_packed_hotkey(alt_v, u32::from(b'V'), false, true, true, false));
            assert!(!match_packed_hotkey(alt_v, u32::from(b'V'), false, true, false, true));
            assert!(!match_packed_hotkey(alt_v, u32::from(b'C'), false, true, false, false));

            let ctrl_shift_space = pack_popup_hotkey(MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, 0x20);
            assert!(match_packed_hotkey(ctrl_shift_space, 0x20, true, false, true, false));
            assert!(!match_packed_hotkey(ctrl_shift_space, 0x20, true, true, true, false));
            assert!(!match_packed_hotkey(0, u32::from(b'V'), false, true, false, false));
        }

        #[test]
        fn faz30_watchdog_threshold_and_race_window() {
            assert_eq!(WATCHDOG_MISSED_CLICKS_THRESHOLD, 5);
            assert!(!should_count_missed_hook_click(0));
            assert!(!should_count_missed_hook_click(150));
            assert!(should_count_missed_hook_click(151));

            // Normal out-of-order click (WM_INPUT before WH_MOUSE_LL) separated by seconds
            // MUST NOT accumulate missed_hook_clicks when WH_MOUSE_LL acknowledges each click.
            let pending = AtomicU64::new(0);
            let missed = AtomicU32::new(0);
            assert!(!evaluate_watchdog_on_primary_down(&pending, &missed, 1_000));
            pending.store(0, Ordering::Release); // hook ran 2ms later
            missed.store(0, Ordering::Relaxed);
            assert!(!evaluate_watchdog_on_primary_down(&pending, &missed, 10_000));
            assert_eq!(missed.load(Ordering::Relaxed), 0);

            // Rapid <150ms burst even before ack does not increment.
            assert!(!evaluate_watchdog_on_primary_down(&pending, &missed, 10_100));
            assert_eq!(missed.load(Ordering::Relaxed), 0);

            // Genuinely unacknowledged clicks (>150ms apart) trigger reinstall on 5th miss.
            for step in 1..5 {
                let t = 20_000 + step * 500;
                assert!(!evaluate_watchdog_on_primary_down(&pending, &missed, t));
                assert_eq!(missed.load(Ordering::Relaxed), u32::try_from(step).unwrap_or(0));
            }
            assert!(evaluate_watchdog_on_primary_down(&pending, &missed, 25_000));
            assert_eq!(missed.load(Ordering::Relaxed), 0);
        }

        #[test]
        fn faz31_sync_secondary_hotkeys_honors_both_input_and_feature_flags() {
            struct NullSink;
            impl TriggerSink for NullSink {
                fn on_prefetch(&self, _x: i32, _y: i32, _dpi: u32, _p: InputPointerKind) {}
                fn on_trigger(&self, _req: TriggerRequest) {}
            }
            let cfg = InputConfig {
                quick_actions_hotkey_enabled: false,
                ..InputConfig::default()
            };
            let rt = RuntimeShared {
                wake: WakeSignal::new(),
                latency: LatencyTracker::new(),
                left_active: AtomicBool::new(false),
                right_active: AtomicBool::new(false),
                release_guard_armed: AtomicBool::new(false),
                running: AtomicBool::new(false),
                raw_input_active: AtomicBool::new(false),
                hook_active: AtomicBool::new(false),
                hook_suspended_for_app: AtomicBool::new(false),
                hotkey_alt_v_ok: AtomicBool::new(false),
                hotkey_only_popup: AtomicBool::new(true),
                hotkey_kbd_fallback_ok: AtomicBool::new(false),
                popup_hotkey_packed: AtomicU32::new(0),
                boot_instant: Instant::now(),
                last_hotkey_fire_ms: AtomicU64::new(0),
                hotkey_privacy_blur_ok: AtomicBool::new(false),
                hotkey_panic_lock_ok: AtomicBool::new(false),
                hotkey_ocr_ok: AtomicBool::new(false),
                quick_actions_hotkey_enabled: AtomicBool::new(true),
                quick_actions_hotkey_registered: AtomicBool::new(true),
                hotkey_queue_next_ok: AtomicBool::new(false),
                hotkey_quick_capture_ok: AtomicBool::new(false),
                hotkey_repeat_last_ok: AtomicBool::new(false),
                alt_right_enabled: AtomicBool::new(false),
                suppress_alt_right_menu: AtomicBool::new(false),
                capture_mode: AtomicU32::new(0),
                missed_hook_clicks: AtomicU32::new(0),
                pending_raw_click_ms: AtomicU64::new(0),
                config: Mutex::new(cfg),
                sink: Arc::new(NullSink),
            };
            // Even when Transforms feature enables quick_actions_hotkey_enabled=true, syncing with a
            // null HWND (and cfg.quick_actions_hotkey_enabled=false) must mark Alt+Shift+T unregistered.
            #[allow(unsafe_code)]
            unsafe {
                sync_secondary_hotkeys_on_hwnd(std::ptr::null_mut(), &rt);
            }
            assert!(!rt.quick_actions_hotkey_registered.load(Ordering::Acquire));
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub mod platform {
    use std::sync::Arc;

    use super::super::latency::LatencySnapshot;
    use super::super::{BenchmarkResult, InputConfig, TriggerSink};
    use super::EngineStatus;

    pub struct Win32Engine;

    impl Win32Engine {
        pub fn start(_cfg: &InputConfig, _sink: Arc<dyn TriggerSink>) -> Option<Self> {
            Some(Self)
        }

        pub fn update_config(&self, _cfg: InputConfig) {}

        pub fn reset_telemetry(&self) {}

        pub fn disarm_release_guard(&self) {}

        pub fn set_quick_actions_hotkey_enabled(&self, _enabled: bool) {}

        #[must_use]
        pub fn status(&self) -> EngineStatus {
            EngineStatus {
                raw_input_active: false,
                hook_active: false,
                hook_suspended_for_app: false,
                hotkey_alt_v_registered: false,
                hotkey_ctrl_shift_space_registered: false,
                hotkey_privacy_blur_registered: false,
                hotkey_panic_lock_registered: false,
                hotkey_ocr_registered: false,
                hotkey_quick_actions_registered: false,
                quick_actions_feature_enabled: false,
                hotkey_queue_next_registered: false,
                hotkey_quick_capture_registered: false,
                hotkey_repeat_last_registered: false,
                latency: LatencySnapshot {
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
            }
        }
    }

    #[must_use]
    pub fn run_100k_benchmark(idle_iters: u64, active_iters: u64) -> BenchmarkResult {
        BenchmarkResult {
            iterations: idle_iters + active_iters,
            idle_iterations: idle_iters,
            active_iterations: active_iters,
            idle_drop_avg_ns: 0,
            active_pipeline_avg_ns: 0,
            p99_upper_us: 0,
            max_ns: 0,
        }
    }
}
