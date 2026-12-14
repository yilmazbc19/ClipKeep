use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle, Thread};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Emitter, Manager};
use zeroize::Zeroize;

use super::{
    AUTO_UNDO_WINDOW_MS, AutoUndoEntry, MatchDecision, ResolvedSnippetPayload, SnippetEngine,
    SnippetIndexState, SnippetPickerSession, TypingRing, match_buffer_suffix,
    resolve_snippet_expansion, summary_from_entry,
};
use crate::detection::classifier::ScreenRect;
use crate::error::{PanomError, PanomResult};
use crate::input::{PANOM_SYNTHETIC_TAG, SuppressionReason};
use crate::paste::PasteEngine;
use crate::paste::injector::{
    PasteMethod, PasteSuffix, ensure_target_foreground, inject_shortcut_paste,
    inject_unicode_direct, is_hwnd_elevated, resolve_paste_method,
};
use crate::popup_win32::AnchorSource;
use crate::state::AppState;
use crate::storage::{SnippetDeleteMode, SnippetPasteMode, SnippetRuntimeEntry};

const KBD_RING_CAP: usize = 256;

const MOD_SHIFT: u8 = 1 << 0;
const MOD_LCTRL: u8 = 1 << 1;
const MOD_RCTRL: u8 = 1 << 2;
const MOD_LALT: u8 = 1 << 3;
const MOD_RALT: u8 = 1 << 4;
const MOD_CAPS: u8 = 1 << 5;
const MOD_WIN: u8 = 1 << 6;
const MOD_SWALLOWED_AUTO_UNDO: u8 = 1 << 7;

#[derive(Clone)]
pub(super) struct SnippetHookCounters {
    pub hook_active: Arc<AtomicBool>,
    pub expansion_count: Arc<AtomicU64>,
    pub auto_undo_count: Arc<AtomicU64>,
    pub suppressed_password_count: Arc<AtomicU64>,
    pub suppressed_ime_count: Arc<AtomicU64>,
    pub suppressed_blacklist_count: Arc<AtomicU64>,
    pub last_latency_us: Arc<AtomicU64>,
}

#[derive(Default)]
pub(super) struct Win32SnippetHook {
    stop_flag: Option<Arc<AtomicBool>>,
    kbd_thread_id: u32,
    kbd_handle: Option<JoinHandle<()>>,
    worker_handle: Option<JoinHandle<()>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RawKbdEvent {
    vk: u16,
    scan: u16,
    mods: u8,
}

impl RawKbdEvent {
    #[must_use]
    fn pack(self) -> u64 {
        (u64::from(self.vk)) | (u64::from(self.scan) << 16) | (u64::from(self.mods) << 32)
    }

    #[must_use]
    const fn unpack(raw: u64) -> Self {
        Self {
            vk: (raw & 0xFFFF) as u16,
            scan: ((raw >> 16) & 0xFFFF) as u16,
            mods: ((raw >> 32) & 0xFF) as u8,
        }
    }
}

/// Wait-free single-producer/single-consumer ring (`WH_KEYBOARD_LL` -> worker thread).
/// Never uses locks or heap allocations inside the hook callback.
struct LockFreeKbdRing {
    slots: [AtomicU64; KBD_RING_CAP],
    head: AtomicUsize,
    tail: AtomicUsize,
}

impl LockFreeKbdRing {
    const fn new() -> Self {
        Self {
            slots: [const { AtomicU64::new(0) }; KBD_RING_CAP],
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }

    fn reset(&self) {
        self.tail.store(0, Ordering::Release);
        self.head.store(0, Ordering::Release);
    }

    fn push(&self, ev: RawKbdEvent) -> bool {
        let head = self.head.load(Ordering::Relaxed);
        let tail = self.tail.load(Ordering::Acquire);
        if head.wrapping_sub(tail) >= KBD_RING_CAP {
            return false;
        }
        let idx = head & (KBD_RING_CAP - 1);
        self.slots[idx].store(ev.pack(), Ordering::Relaxed);
        self.head.store(head.wrapping_add(1), Ordering::Release);
        true
    }

    fn pop(&self) -> Option<RawKbdEvent> {
        let tail = self.tail.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Acquire);
        if tail == head {
            return None;
        }
        let idx = tail & (KBD_RING_CAP - 1);
        let packed = self.slots[idx].load(Ordering::Relaxed);
        self.tail.store(tail.wrapping_add(1), Ordering::Release);
        Some(RawKbdEvent::unpack(packed))
    }
}

static KBD_RING: LockFreeKbdRing = LockFreeKbdRing::new();
static RING_RESET_EPOCH: AtomicU64 = AtomicU64::new(0);
static AUTO_UNDO_ARMED: AtomicBool = AtomicBool::new(false);
static AUTO_UNDO_HWND: AtomicIsize = AtomicIsize::new(0);
static AUTO_UNDO_EXPIRES_MS: AtomicU64 = AtomicU64::new(0);

#[cfg(target_os = "windows")]
static WORKER_THREAD_HANDLE: Mutex<Option<Thread>> = Mutex::new(None);
#[cfg(target_os = "windows")]
static SNIPPET_EXEC_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

#[cfg(target_os = "windows")]
fn exec_lock() -> &'static Mutex<()> {
    SNIPPET_EXEC_LOCK.get_or_init(|| Mutex::new(()))
}

#[must_use]
pub(super) fn now_epoch_ms_u64() -> u64 {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis()),
    )
    .unwrap_or(0)
}

pub fn notify_ring_reset() {
    RING_RESET_EPOCH.fetch_add(1, Ordering::AcqRel);
    sync_auto_undo_atomic(None);
}

pub(super) fn sync_auto_undo_atomic(au: Option<&AutoUndoEntry>) {
    if let Some(entry) = au {
        AUTO_UNDO_HWND.store(entry.target_hwnd, Ordering::Release);
        AUTO_UNDO_EXPIRES_MS.store(entry.expires_epoch_ms, Ordering::Release);
        AUTO_UNDO_ARMED.store(true, Ordering::Release);
    } else {
        AUTO_UNDO_ARMED.store(false, Ordering::Release);
        AUTO_UNDO_HWND.store(0, Ordering::Release);
        AUTO_UNDO_EXPIRES_MS.store(0, Ordering::Release);
    }
}

/// Builds a thread-local 256-byte virtual-key state table from hook-captured modifiers
/// (`worker` threads own no windows and otherwise get empty `GetKeyboardState` buffers).
#[must_use]
pub fn build_kbd_state_from_mods(mods: u8) -> [u8; 256] {
    let mut state = [0_u8; 256];
    if (mods & MOD_SHIFT) != 0 {
        state[0x10] = 0x80; // VK_SHIFT
        state[0xA0] = 0x80; // VK_LSHIFT
    }
    if (mods & MOD_LCTRL) != 0 {
        state[0xA2] = 0x80; // VK_LCONTROL
        state[0x11] = 0x80; // VK_CONTROL
    }
    if (mods & MOD_RCTRL) != 0 {
        state[0xA3] = 0x80; // VK_RCONTROL
        state[0x11] = 0x80; // VK_CONTROL
    }
    if (mods & MOD_LALT) != 0 {
        state[0xA4] = 0x80; // VK_LMENU
        state[0x12] = 0x80; // VK_MENU
    }
    if (mods & MOD_RALT) != 0 {
        // AltGr = RAlt (+ LControl on many ISO keyboards)
        state[0xA5] = 0x80; // VK_RMENU
        state[0x12] = 0x80; // VK_MENU
        state[0x11] = 0x80;
        state[0xA2] = 0x80;
    }
    if (mods & MOD_CAPS) != 0 {
        state[0x14] = 0x01; // VK_CAPITAL toggled
    }
    if (mods & MOD_WIN) != 0 {
        state[0x5B] = 0x80; // VK_LWIN
    }
    state
}

#[must_use]
pub const fn is_standalone_modifier_vk(vk: u16) -> bool {
    matches!(
        vk,
        0x10 | 0x11 | 0x12 | 0x14 | 0x5B | 0x5C | 0xA0 | 0xA1 | 0xA2 | 0xA3 | 0xA4 | 0xA5
    )
}

#[must_use]
pub const fn is_shortcut_modifier_held(mods: u8) -> bool {
    let has_ctrl = (mods & (MOD_LCTRL | MOD_RCTRL)) != 0;
    let right_alt = (mods & MOD_RALT) != 0;
    let left_alt = (mods & MOD_LALT) != 0;
    let has_win = (mods & MOD_WIN) != 0;
    // Allow AltGr (LCtrl+RAlt or RAlt) while skipping Ctrl shortcuts, Win shortcuts, and Left-Alt chords.
    has_win || (has_ctrl && !right_alt) || (left_alt && !right_alt)
}

#[must_use]
pub fn resolve_use_shift_left(
    delete_mode: SnippetDeleteMode,
    prefer_shift_left_in_browsers: bool,
    proc_name: Option<&str>,
) -> bool {
    match delete_mode {
        SnippetDeleteMode::ShiftLeft => true,
        SnippetDeleteMode::Backspace => false,
        SnippetDeleteMode::Auto => {
            prefer_shift_left_in_browsers && is_browser_or_electron_proc(proc_name)
        }
    }
}

#[must_use]
pub fn is_terminal_proc(proc_name: Option<&str>) -> bool {
    let Some(p) = proc_name else {
        return false;
    };
    matches!(
        p.trim().to_ascii_lowercase().as_str(),
        "windowsterminal.exe"
            | "wt.exe"
            | "cmd.exe"
            | "powershell.exe"
            | "pwsh.exe"
            | "conhost.exe"
            | "mintty.exe"
            | "alacritty.exe"
            | "wezterm-gui.exe"
            | "kitty.exe"
    )
}

impl Win32SnippetHook {
    pub fn ensure_started(
        &mut self,
        app: AppHandle,
        index: &Arc<Mutex<SnippetIndexState>>,
        counters: &SnippetHookCounters,
    ) {
        let already_alive = self.kbd_handle.as_ref().is_some_and(|h| !h.is_finished())
            && self.kbd_thread_id != 0
            && !self
                .stop_flag
                .as_ref()
                .is_some_and(|f| f.load(Ordering::Acquire));

        if already_alive {
            counters.hook_active.store(true, Ordering::Release);
            return;
        }
        if self.kbd_handle.is_some() || self.worker_handle.is_some() {
            self.stop();
        }
        #[cfg(target_os = "windows")]
        {
            self.start_win32(app, index, counters);
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (app, index, counters);
        }
    }

    pub fn stop(&mut self) {
        if let Some(flag) = self.stop_flag.take() {
            flag.store(true, Ordering::Release);
        }
        #[cfg(target_os = "windows")]
        {
            if let Ok(mut slot) = WORKER_THREAD_HANDLE.lock()
                && let Some(th) = slot.take()
            {
                th.unpark();
            }
            if self.kbd_thread_id != 0 {
                use windows_sys::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_QUIT};
                #[allow(unsafe_code)]
                unsafe {
                    let _ = PostThreadMessageW(self.kbd_thread_id, WM_QUIT, 0, 0);
                }
                self.kbd_thread_id = 0;
            }
        }
        if let Some(h) = self.kbd_handle.take() {
            let _ = h.join();
        }
        if let Some(h) = self.worker_handle.take() {
            let _ = h.join();
        }
        KBD_RING.reset();
        sync_auto_undo_atomic(None);
    }
}

impl Drop for Win32SnippetHook {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(target_os = "windows")]
impl Win32SnippetHook {
    fn start_win32(
        &mut self,
        app: AppHandle,
        index: &Arc<Mutex<SnippetIndexState>>,
        counters: &SnippetHookCounters,
    ) {
        use std::sync::mpsc::sync_channel;

        KBD_RING.reset();
        let stop_flag = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop_flag);
        let worker_index = Arc::clone(index);
        let worker_counters = counters.clone();
        let worker_handle = thread::Builder::new()
            .name("panom-snippet-worker".to_owned())
            .spawn(move || {
                run_worker_loop(&app, &worker_stop, &worker_index, &worker_counters);
            })
            .ok();

        if let Some(ref wh) = worker_handle
            && let Ok(mut slot) = WORKER_THREAD_HANDLE.lock()
        {
            *slot = Some(wh.thread().clone());
        }

        let (tid_tx, tid_rx) = sync_channel::<u32>(1);
        let kbd_stop = Arc::clone(&stop_flag);
        let hook_active = Arc::clone(&counters.hook_active);
        let worker_thread_for_hook = worker_handle.as_ref().map(|h| h.thread().clone());
        let kbd_handle = thread::Builder::new()
            .name("panom-snippet-kbd".to_owned())
            .spawn(move || {
                run_win32_kbd_hook_thread(
                    &tid_tx,
                    &kbd_stop,
                    &hook_active,
                    worker_thread_for_hook,
                );
            })
            .ok();

        let tid = tid_rx
            .recv_timeout(Duration::from_millis(1_200))
            .unwrap_or(0);
        if tid == 0 {
            stop_flag.store(true, Ordering::Release);
            counters.hook_active.store(false, Ordering::Release);
            if let Ok(mut slot) = WORKER_THREAD_HANDLE.lock()
                && let Some(th) = slot.take()
            {
                th.unpark();
            }
            if let Some(h) = kbd_handle {
                let _ = h.join();
            }
            if let Some(h) = worker_handle {
                let _ = h.join();
            }
            return;
        }
        self.stop_flag = Some(stop_flag);
        self.kbd_thread_id = tid;
        self.kbd_handle = kbd_handle;
        self.worker_handle = worker_handle;
    }
}

#[cfg(target_os = "windows")]
thread_local! {
    static HOOK_WORKER_THREAD: std::cell::RefCell<Option<Thread>> = const { std::cell::RefCell::new(None) };
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
unsafe extern "system" fn low_level_kbd_proc(
    code: i32,
    wparam: windows_sys::Win32::Foundation::WPARAM,
    lparam: windows_sys::Win32::Foundation::LPARAM,
) -> windows_sys::Win32::Foundation::LRESULT {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, GetKeyState, VK_BACK, VK_CAPITAL, VK_LCONTROL, VK_LMENU, VK_LWIN,
        VK_RCONTROL, VK_RMENU, VK_RWIN, VK_SHIFT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GA_ROOT, GetAncestor, GetForegroundWindow, KBDLLHOOKSTRUCT, LLKHF_INJECTED,
        WM_KEYDOWN, WM_SYSKEYDOWN,
    };

    if code >= 0 && lparam != 0 {
        let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        let injected = (info.flags & LLKHF_INJECTED) != 0;
        let synthetic_ours = info.dwExtraInfo == PANOM_SYNTHETIC_TAG;
        let msg = u32::try_from(wparam).unwrap_or(0);
        let is_keydown = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;

        if is_keydown && !injected && !synthetic_ours {
            let vk = u16::try_from(info.vkCode).unwrap_or(0);
            let scan = u16::try_from(info.scanCode).unwrap_or(0);

            let mut mods = 0_u8;
            if unsafe { GetAsyncKeyState(i32::from(VK_SHIFT)) } < 0 {
                mods |= MOD_SHIFT;
            }
            if unsafe { GetAsyncKeyState(i32::from(VK_LCONTROL)) } < 0 {
                mods |= MOD_LCTRL;
            }
            if unsafe { GetAsyncKeyState(i32::from(VK_RCONTROL)) } < 0 {
                mods |= MOD_RCTRL;
            }
            if unsafe { GetAsyncKeyState(i32::from(VK_LMENU)) } < 0 {
                mods |= MOD_LALT;
            }
            if unsafe { GetAsyncKeyState(i32::from(VK_RMENU)) } < 0 {
                mods |= MOD_RALT;
            }
            if (unsafe { GetKeyState(i32::from(VK_CAPITAL)) } & 1) != 0 {
                mods |= MOD_CAPS;
            }
            if unsafe { GetAsyncKeyState(i32::from(VK_LWIN)) } < 0
                || unsafe { GetAsyncKeyState(i32::from(VK_RWIN)) } < 0
            {
                mods |= MOD_WIN;
            }

            // Swallow physical VK_BACK ONLY when AutoUndo window is armed for the active root HWND.
            // Prevents the physical Backspace from erasing user text before `VK_RIGHT` re-positions
            // around `{{imleç}}`.
            let mut swallowed_undo = false;
            if vk == VK_BACK
                && !is_shortcut_modifier_held(mods)
                && (mods & (MOD_SHIFT | MOD_RALT)) == 0
                && AUTO_UNDO_ARMED.load(Ordering::Acquire)
            {
                let exp = AUTO_UNDO_EXPIRES_MS.load(Ordering::Acquire);
                let target = AUTO_UNDO_HWND.load(Ordering::Acquire);
                let fg_raw = unsafe { GetForegroundWindow() };
                let fg_root = if fg_raw.is_null() {
                    0
                } else {
                    let root = unsafe { GetAncestor(fg_raw, GA_ROOT) };
                    if root.is_null() { fg_raw as isize } else { root as isize }
                };
                if target != 0 && fg_root == target && now_epoch_ms_u64() <= exp {
                    if AUTO_UNDO_ARMED.swap(false, Ordering::AcqRel) {
                        mods |= MOD_SWALLOWED_AUTO_UNDO;
                        swallowed_undo = true;
                    }
                } else if now_epoch_ms_u64() > exp || (target != 0 && fg_root != 0 && fg_root != target) {
                    AUTO_UNDO_ARMED.store(false, Ordering::Release);
                }
            }

            if KBD_RING.push(RawKbdEvent { vk, scan, mods }) {
                HOOK_WORKER_THREAD.with(|slot| {
                    if let Some(ref th) = *slot.borrow() {
                        th.unpark();
                    }
                });
            }

            if swallowed_undo {
                return 1;
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
fn run_win32_kbd_hook_thread(
    tid_tx: &std::sync::mpsc::SyncSender<u32>,
    stop_flag: &Arc<AtomicBool>,
    hook_active: &Arc<AtomicBool>,
    worker_thread: Option<Thread>,
) {
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, SetWindowsHookExW,
        TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_USER,
    };

    HOOK_WORKER_THREAD.with(|slot| {
        *slot.borrow_mut() = worker_thread;
    });

    let mut preload = MSG::default();
    unsafe {
        let _ = PeekMessageW(&raw mut preload, std::ptr::null_mut(), WM_USER, WM_USER, PM_NOREMOVE);
    }
    let tid = unsafe { GetCurrentThreadId() };
    let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(low_level_kbd_proc), std::ptr::null_mut(), 0) };
    if hook.is_null() {
        hook_active.store(false, Ordering::Release);
        let _ = tid_tx.send(0);
        HOOK_WORKER_THREAD.with(|slot| {
            *slot.borrow_mut() = None;
        });
        return;
    }
    hook_active.store(true, Ordering::Release);
    let _ = tid_tx.send(tid);

    let mut msg = MSG::default();
    while !stop_flag.load(Ordering::Acquire) {
        let ret = unsafe { GetMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0) };
        if ret <= 0 {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&raw const msg);
            DispatchMessageW(&raw const msg);
        }
    }
    unsafe {
        let _ = UnhookWindowsHookEx(hook);
    }
    hook_active.store(false, Ordering::Release);
    HOOK_WORKER_THREAD.with(|slot| {
        *slot.borrow_mut() = None;
    });
}

#[cfg(target_os = "windows")]
#[derive(Clone)]
struct CachedFgState {
    hwnd: isize,
    title_hash: u64,
    refreshed_at: Instant,
    proc_name: Option<String>,
    window_title: Option<String>,
    elevated: bool,
    blacklisted: bool,
    fullscreen_suppressed: bool,
    domain: Option<String>,
}

#[cfg(target_os = "windows")]
#[allow(clippy::too_many_lines)]
fn run_worker_loop(
    app: &AppHandle,
    stop_flag: &Arc<AtomicBool>,
    index: &Arc<Mutex<SnippetIndexState>>,
    counters: &SnippetHookCounters,
) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyboardLayout, ToUnicodeEx, VK_BACK, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME,
        VK_INSERT, VK_LEFT, VK_NEXT, VK_PRIOR, VK_PROCESSKEY, VK_RETURN, VK_RIGHT, VK_TAB, VK_UP,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

    let mut ring = TypingRing::default();
    let mut last_hwnd = 0_isize;
    let mut last_reset_epoch = RING_RESET_EPOCH.load(Ordering::Acquire);
    let mut fg_cache: Option<CachedFgState> = None;

    loop {
        if stop_flag.load(Ordering::Acquire) {
            break;
        }
        let Some(ev) = KBD_RING.pop() else {
            thread::park_timeout(Duration::from_millis(120));
            continue;
        };

        let cur_reset = RING_RESET_EPOCH.load(Ordering::Acquire);
        if cur_reset != last_reset_epoch {
            last_reset_epoch = cur_reset;
            ring.clear();
            let mut g = index
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(mut au) = g.auto_undo.take() {
                au.original_trigger.zeroize();
            }
            sync_auto_undo_atomic(None);
        }

        let start = Instant::now();
        let fg_hwnd = crate::automation::uia_bridge::current_foreground_root_hwnd();
        if fg_hwnd != last_hwnd {
            last_hwnd = fg_hwnd;
            ring.clear();
            fg_cache = None;
            let mut g = index
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(mut au) = g.auto_undo.take() {
                au.original_trigger.zeroize();
            }
            sync_auto_undo_atomic(None);
        }
        if fg_hwnd == 0 {
            continue;
        }

        if ev.vk == VK_PROCESSKEY || is_ime_composing_cross_process(fg_hwnd) {
            counters.suppressed_ime_count.fetch_add(1, Ordering::Relaxed);
            ring.clear();
            continue;
        }

        // Clear buffer & cancel active AutoUndo on navigation/caret-moving or control commit keys.
        if matches!(
            ev.vk,
            VK_ESCAPE
                | VK_RETURN
                | VK_TAB
                | VK_LEFT
                | VK_RIGHT
                | VK_UP
                | VK_DOWN
                | VK_HOME
                | VK_END
                | VK_PRIOR
                | VK_NEXT
                | VK_DELETE
                | VK_INSERT
        ) {
            ring.clear();
            let mut g = index
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(mut au) = g.auto_undo.take() {
                au.original_trigger.zeroize();
            }
            sync_auto_undo_atomic(None);
            continue;
        }

        if ev.vk == VK_BACK {
            let swallowed_in_hook = (ev.mods & MOD_SWALLOWED_AUTO_UNDO) != 0;
            let maybe_undo = {
                let mut g = index
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(au) = g.auto_undo.take() {
                    if au.target_hwnd == fg_hwnd && Instant::now() <= au.expires_at {
                        sync_auto_undo_atomic(None);
                        Some(au)
                    } else {
                        sync_auto_undo_atomic(None);
                        None
                    }
                } else {
                    sync_auto_undo_atomic(None);
                    None
                }
            };
            if let Some(mut au) = maybe_undo {
                if execute_auto_undo_win32(&au, swallowed_in_hook).is_ok() {
                    counters.auto_undo_count.fetch_add(1, Ordering::AcqRel);
                }
                au.original_trigger.zeroize();
                ring.clear();
                continue;
            }
            ring.pop_backspace();
            continue;
        }

        if is_standalone_modifier_vk(ev.vk) {
            continue;
        }

        // Any other non-backspace key cancels active AutoUndo window cleanly.
        {
            let mut g = index
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(mut au) = g.auto_undo.take() {
                au.original_trigger.zeroize();
                sync_auto_undo_atomic(None);
            }
        }

        if is_shortcut_modifier_held(ev.mods) {
            ring.clear();
            continue;
        }

        let kbd_state = build_kbd_state_from_mods(ev.mods);
        #[allow(unsafe_code)]
        let fg_tid = unsafe { GetWindowThreadProcessId(fg_hwnd as _, std::ptr::null_mut()) };
        #[allow(unsafe_code)]
        let hkl = unsafe { GetKeyboardLayout(fg_tid) };
        let mut u16_buf = [0_u16; 4];
        // Bit 2 (`0x04`) prevents mutating OS kernel dead-key state.
        #[allow(unsafe_code)]
        let rc = unsafe {
            ToUnicodeEx(
                u32::from(ev.vk),
                u32::from(ev.scan),
                kbd_state.as_ptr(),
                u16_buf.as_mut_ptr(),
                4,
                0x04,
                hkl,
            )
        };
        if rc <= 0 {
            continue;
        }
        let count = usize::try_from(rc).unwrap_or(0).min(4);
        let decoded = String::from_utf16_lossy(&u16_buf[..count]);
        let Some(last_ch) = decoded.chars().last() else {
            continue;
        };
        if last_ch.is_control() && last_ch != ' ' {
            continue;
        }

        for ch in decoded.chars() {
            ring.push_char(ch);
        }

        let boundary_char = if matches!(last_ch, ' ' | ',' | '.' | '!' | '?') {
            Some(last_ch)
        } else {
            None
        };
        let Some(st) = app.try_state::<AppState>() else {
            continue;
        };

        // Cached per-HWND foreground & browser domain metadata (avoids OpenProcessToken / telemetry clones per keystroke).
        let cur_title = window_title_for_hwnd(fg_hwnd);
        let cur_th = hash_title(cur_title.as_deref());
        let cache_hit = fg_cache.as_ref().is_some_and(|c| {
            c.hwnd == fg_hwnd
                && c.title_hash == cur_th
                && c.refreshed_at.elapsed() < Duration::from_millis(1_500)
        });
        let fg_info = if cache_hit {
            fg_cache.clone().expect("cache hit")
        } else {
            let proc_name = process_name_for_hwnd(fg_hwnd);
            let blacklisted = proc_name
                .as_deref()
                .is_some_and(|p| st.is_input_blacklisted(p));
            let elevated = is_hwnd_elevated(fg_hwnd);
            let suppression = crate::input::system_guard::is_fullscreen_or_busy();
            let fullscreen_suppressed = matches!(
                suppression,
                Some(SuppressionReason::FullscreenGame | SuppressionReason::PresentationMode)
            );
            let domain = resolve_fresh_domain_for_hwnd(
                &st,
                fg_hwnd,
                proc_name.as_deref(),
                cur_title.as_deref(),
                false,
            );
            let fresh = CachedFgState {
                hwnd: fg_hwnd,
                title_hash: cur_th,
                refreshed_at: Instant::now(),
                proc_name,
                window_title: cur_title,
                elevated,
                blacklisted,
                fullscreen_suppressed,
                domain,
            };
            fg_cache = Some(fresh.clone());
            fresh
        };

        if fg_info.blacklisted || fg_info.fullscreen_suppressed {
            counters
                .suppressed_blacklist_count
                .fetch_add(1, Ordering::Relaxed);
            continue;
        }
        if fg_info.elevated {
            ring.clear();
            continue;
        }

        let target_proc = fg_info.proc_name.clone();
        // If browser tab title didn't identify the host directly, allow bounded Omnibox lookup ONLY when
        // we actually have a domain-scoped snippet or match candidate.
        let has_domain_scoped = {
            let g = index
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !g.config.enabled || g.entries.is_empty() {
                continue;
            }
            g.entries.iter().any(|e| !e.target_domains.is_empty())
        };
        let mut target_domain = fg_info.domain.clone();
        if target_domain.is_none()
            && has_domain_scoped
            && crate::context::browser_url::is_browser_process(target_proc.as_deref())
        {
            target_domain = resolve_fresh_domain_for_hwnd(
                &st,
                fg_hwnd,
                target_proc.as_deref(),
                fg_info.window_title.as_deref(),
                true,
            );
            if let Some(ref mut c) = fg_cache {
                c.domain.clone_from(&target_domain);
            }
        }

        let decision = {
            let g = index
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !g.config.enabled || g.entries.is_empty() {
                continue;
            }
            match_buffer_suffix(
                &ring,
                &g.trie,
                &g.entries,
                boundary_char,
                target_domain.as_deref(),
                target_proc.as_deref(),
            )
        };

        if matches!(decision, MatchDecision::None) {
            let elapsed_us = u64::try_from(start.elapsed().as_micros()).unwrap_or(0);
            counters.last_latency_us.store(elapsed_us, Ordering::Relaxed);
            continue;
        }

        // Security gates right before expansion: bounded UIA Password/ReadOnly probe + Terminal awareness.
        let probe = crate::automation::uia_bridge::probe_focused_edit_state_for_hwnd(fg_hwnd);
        if probe.is_password {
            counters
                .suppressed_password_count
                .fetch_add(1, Ordering::AcqRel);
            ring.clear();
            continue;
        }
        let terminal_pane_override =
            probe.found && probe.control_type_id == 50033 && is_terminal_proc(target_proc.as_deref());
        if probe.found && (!probe.is_editable || probe.is_readonly) && !terminal_pane_override {
            ring.clear();
            continue;
        }

        let storage_opt = st.storage_engine_handle();
        let paste_opt = st.paste_engine_handle();
        let totp_cfg = st.totp_config();
        let empty_inputs = std::collections::HashMap::new();

        match decision {
            MatchDecision::None => {}
            MatchDecision::Exact {
                delete_chars,
                entry,
                trailing_char,
            } => {
                let Ok(resolved) = resolve_snippet_expansion(
                    &entry,
                    storage_opt.as_ref(),
                    Some(&totp_cfg),
                    &empty_inputs,
                    trailing_char,
                    false,
                ) else {
                    continue;
                };
                if !resolved.unresolved_prompts.is_empty() {
                    let summary = summary_from_entry(&entry);
                    let session = SnippetPickerSession {
                        active: true,
                        trigger: (*entry.trigger).clone(),
                        delete_chars,
                        trailing_space: trailing_char == Some(' '),
                        trailing_char,
                        target_hwnd: fg_hwnd,
                        target_process: target_proc,
                        target_domain,
                        candidates: vec![summary],
                        prompt_fields: resolved.unresolved_prompts,
                        prompt_snippet_id: Some(entry.id),
                    };
                    open_picker_window(app, &st.snippet_engine_handle(), &session);
                    ring.clear();
                    continue;
                }
                let prefer_shift_left = {
                    let g = index
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    g.config.prefer_shift_left_in_browsers
                };
                let use_shift_left = resolve_use_shift_left(
                    entry.delete_mode,
                    prefer_shift_left,
                    target_proc.as_deref(),
                );
                if perform_snippet_replacement_direct(
                    fg_hwnd,
                    target_proc.as_deref(),
                    delete_chars,
                    &entry,
                    &resolved,
                    prefer_shift_left,
                    paste_opt.as_deref(),
                )
                .is_ok()
                {
                    counters.expansion_count.fetch_add(1, Ordering::AcqRel);
                    st.snippet_engine_handle().touch_in_memory_use_count(&entry.id);
                    if let Some(ref storage) = storage_opt {
                        let _ = storage.touch_snippet_used(&entry.id);
                    }
                    st.snippet_engine_handle().record_auto_undo(AutoUndoEntry {
                        expires_at: Instant::now() + Duration::from_millis(AUTO_UNDO_WINDOW_MS),
                        expires_epoch_ms: now_epoch_ms_u64() + AUTO_UNDO_WINDOW_MS,
                        target_hwnd: fg_hwnd,
                        inserted_visible_chars: resolved.inserted_visible_chars,
                        after_cursor_chars: resolved.after_cursor_chars,
                        original_trigger: entry.trigger.clone(),
                        trailing_char,
                        use_shift_left,
                    });
                    ring.clear();
                }
            }
            MatchDecision::Ambiguous {
                delete_chars,
                trigger,
                candidates,
                trailing_char,
            } => {
                let summaries = candidates.iter().map(summary_from_entry).collect();
                let session = SnippetPickerSession {
                    active: true,
                    trigger,
                    delete_chars,
                    trailing_space: trailing_char == Some(' '),
                    trailing_char,
                    target_hwnd: fg_hwnd,
                    target_process: target_proc,
                    target_domain,
                    candidates: summaries,
                    prompt_fields: Vec::new(),
                    prompt_snippet_id: None,
                };
                open_picker_window(app, &st.snippet_engine_handle(), &session);
                ring.clear();
            }
        }

        let elapsed_us = u64::try_from(start.elapsed().as_micros()).unwrap_or(0);
        counters.last_latency_us.store(elapsed_us, Ordering::Relaxed);
    }
}

fn open_picker_window(app: &AppHandle, engine: &SnippetEngine, session: &SnippetPickerSession) {
    engine.set_picker_session(Some(session.clone()));
    let _ = app.emit("panom://snippet-picker-updated", session);
    let _ = crate::windows_mgr::open_snippet_picker(app);
}

#[cfg(target_os = "windows")]
#[must_use]
pub fn resolve_picker_anchor_for_target(
    target_hwnd: isize,
    cursor_x: i32,
    cursor_y: i32,
) -> AnchorSource {
    let caret_rect: Option<ScreenRect> =
        crate::automation::uia_bridge::focused_caret_or_focus_rect(target_hwnd);
    AnchorSource {
        caret_rect,
        element_rect: None,
        cursor_x,
        cursor_y,
    }
}

#[cfg(not(target_os = "windows"))]
#[must_use]
pub const fn resolve_picker_anchor_for_target(
    _target_hwnd: isize,
    cursor_x: i32,
    cursor_y: i32,
) -> AnchorSource {
    AnchorSource {
        caret_rect: None,
        element_rect: None,
        cursor_x,
        cursor_y,
    }
}

#[cfg(target_os = "windows")]
fn resolve_fresh_domain_for_hwnd(
    st: &AppState,
    fg_hwnd: isize,
    proc_name: Option<&str>,
    window_title: Option<&str>,
    allow_uia_omnibox: bool,
) -> Option<String> {
    if crate::clipboard_monitor::classifier::is_incognito_browser_window(proc_name, window_title) {
        return None;
    }
    let now_i64 = i64::try_from(now_epoch_ms_u64()).unwrap_or(i64::MAX);
    if let Some(fresh) = st.last_context_state_if_fresh(fg_hwnd, now_i64)
        && now_i64.saturating_sub(fresh.evaluated_at_ms) <= 6_000
        && fresh.target_hwnd == fg_hwnd
        && fresh.snapshot.domain.is_some()
        && !allow_uia_omnibox
    {
        return fresh.snapshot.domain;
    }
    let (dom, _, _) = crate::context::browser_url::resolve_target_domain(
        fg_hwnd,
        proc_name,
        window_title,
        allow_uia_omnibox,
    );
    dom
}

#[cfg(target_os = "windows")]
fn hash_title(title: Option<&str>) -> u64 {
    let Some(t) = title else {
        return 0;
    };
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for &b in t.as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
fn window_title_for_hwnd(hwnd: isize) -> Option<String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextW;
    if hwnd == 0 {
        return None;
    }
    let mut buf = [0_u16; 256];
    let len = unsafe { GetWindowTextW(hwnd as _, buf.as_mut_ptr(), 256) };
    if len <= 0 {
        return None;
    }
    let title = String::from_utf16_lossy(&buf[..usize::try_from(len).unwrap_or(0)]);
    let trimmed = title.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
fn is_ime_composing_cross_process(fg_hwnd: isize) -> bool {
    use windows_sys::Win32::UI::Input::Ime::ImmGetDefaultIMEWnd;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GUITHREADINFO, GetGUIThreadInfo, GetWindowThreadProcessId, SMTO_ABORTIFHUNG,
        SendMessageTimeoutW, WM_IME_CONTROL,
    };
    const IMC_GETOPENSTATUS_CMD: usize = 0x0005;
    const IMC_GETCONVERSIONMODE_CMD: usize = 0x0001;

    if fg_hwnd == 0 {
        return false;
    }
    let tid = unsafe { GetWindowThreadProcessId(fg_hwnd as _, std::ptr::null_mut()) };
    if tid == 0 {
        return false;
    }
    let mut gti = GUITHREADINFO {
        cbSize: u32::try_from(std::mem::size_of::<GUITHREADINFO>()).unwrap_or(72),
        ..unsafe { std::mem::zeroed() }
    };
    let focus_hwnd = if unsafe { GetGUIThreadInfo(tid, &raw mut gti) } != 0 && !gti.hwndFocus.is_null()
    {
        gti.hwndFocus
    } else {
        fg_hwnd as _
    };
    let ime_hwnd = unsafe { ImmGetDefaultIMEWnd(focus_hwnd) };
    if ime_hwnd.is_null() {
        return false;
    }
    let mut open_status = 0_usize;
    let ok = unsafe {
        SendMessageTimeoutW(
            ime_hwnd,
            WM_IME_CONTROL,
            IMC_GETOPENSTATUS_CMD,
            0,
            SMTO_ABORTIFHUNG,
            12,
            &raw mut open_status,
        )
    };
    if ok == 0 || open_status == 0 {
        return false;
    }
    // Note: IME "Open" status is true ONLY when CJK/IME conversion is actively enabled on the target keyboard
    // (Latin Turkish Q / English layouts have open_status == 0). Also query active conversion mode (`0x0001`).
    let mut conv_mode = 0_usize;
    let ok_conv = unsafe {
        SendMessageTimeoutW(
            ime_hwnd,
            WM_IME_CONTROL,
            IMC_GETCONVERSIONMODE_CMD,
            0,
            SMTO_ABORTIFHUNG,
            12,
            &raw mut conv_mode,
        )
    };
    // Native CJK IME conversion uses bit 0x0001 (IME_CMODE_NATIVE). Ignore alphanumeric pass-through mode (`0`).
    ok_conv != 0 && (conv_mode & 0x0001) != 0
}

#[cfg(target_os = "windows")]
fn process_name_for_hwnd(hwnd: isize) -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

    if hwnd == 0 {
        return None;
    }
    let mut pid = 0_u32;
    #[allow(unsafe_code)]
    unsafe {
        GetWindowThreadProcessId(hwnd as _, &raw mut pid);
    }
    if pid == 0 {
        return None;
    }
    #[allow(unsafe_code)]
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let mut buf = [0_u16; 260];
    let mut len = u32::try_from(buf.len()).unwrap_or(260);
    #[allow(unsafe_code)]
    let ok = unsafe { QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &raw mut len) };
    #[allow(unsafe_code)]
    unsafe {
        let _ = CloseHandle(handle);
    }
    if ok == 0 || len == 0 {
        return None;
    }
    let full = String::from_utf16_lossy(&buf[..usize::try_from(len).unwrap_or(0)]);
    std::path::Path::new(&full)
        .file_name()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
}

#[cfg(not(target_os = "windows"))]
fn process_name_for_hwnd(_hwnd: isize) -> Option<String> {
    None
}

fn is_browser_or_electron_proc(proc_name: Option<&str>) -> bool {
    let Some(p) = proc_name else {
        return false;
    };
    matches!(
        p.trim().to_ascii_lowercase().as_str(),
        "chrome.exe"
            | "msedge.exe"
            | "firefox.exe"
            | "brave.exe"
            | "opera.exe"
            | "vivaldi.exe"
            | "zen.exe"
            | "floorp.exe"
            | "code.exe"
            | "cursor.exe"
            | "discord.exe"
            | "slack.exe"
            | "obsidian.exe"
            | "notion.exe"
    )
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
fn send_vk_clicks(vk: u16, count: usize, pace_ms: u64) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
        SendInput, VK_LEFT, VK_RIGHT,
    };

    let ext = if matches!(vk, VK_LEFT | VK_RIGHT) {
        KEYEVENTF_EXTENDEDKEY
    } else {
        0
    };
    for idx in 0..count {
        let pair = [
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: 0,
                        dwFlags: ext,
                        time: 0,
                        dwExtraInfo: PANOM_SYNTHETIC_TAG,
                    },
                },
            },
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: 0,
                        dwFlags: ext | KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: PANOM_SYNTHETIC_TAG,
                    },
                },
            },
        ];
        let cb_size = i32::try_from(std::mem::size_of::<INPUT>()).unwrap_or(0);
        let sent = unsafe { SendInput(2, pair.as_ptr(), cb_size) };
        if sent == 0 {
            return Err("SendInput tuş dizisi gönderilemedi".to_owned());
        }
        if pace_ms > 0 && idx + 1 < count {
            thread::sleep(Duration::from_millis(pace_ms));
        }
    }
    Ok(())
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
fn send_shift_left_select(count: usize) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
        SendInput, VK_LEFT, VK_LSHIFT,
    };

    if count == 0 {
        return Ok(());
    }
    let mut seq: Vec<INPUT> = Vec::with_capacity(2 + count * 2);
    seq.push(INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_LSHIFT,
                wScan: 0,
                dwFlags: 0,
                time: 0,
                dwExtraInfo: PANOM_SYNTHETIC_TAG,
            },
        },
    });
    for _ in 0..count {
        seq.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_LEFT,
                    wScan: 0,
                    dwFlags: KEYEVENTF_EXTENDEDKEY,
                    time: 0,
                    dwExtraInfo: PANOM_SYNTHETIC_TAG,
                },
            },
        });
        seq.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_LEFT,
                    wScan: 0,
                    dwFlags: KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: PANOM_SYNTHETIC_TAG,
                },
            },
        });
    }
    seq.push(INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_LSHIFT,
                wScan: 0,
                dwFlags: KEYEVENTF_KEYUP,
                time: 0,
                dwExtraInfo: PANOM_SYNTHETIC_TAG,
            },
        },
    });
    let len_u32 = u32::try_from(seq.len()).unwrap_or(0);
    let cb_size = i32::try_from(std::mem::size_of::<INPUT>()).unwrap_or(0);
    let sent = unsafe { SendInput(len_u32, seq.as_ptr(), cb_size) };
    if sent == 0 {
        return Err("Shift+Left seçim gönderilemedi".to_owned());
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn inject_unicode_multiline(text: &str) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_RETURN;

    let normalized = text.replace("\r\n", "\n");
    let mut lines = normalized.split('\n').peekable();
    while let Some(line) = lines.next() {
        if !line.is_empty() {
            inject_unicode_direct(line, PasteSuffix::None)?;
        }
        if lines.peek().is_some() {
            send_vk_clicks(VK_RETURN, 1, 0)?;
        }
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn execute_auto_undo_win32(au: &AutoUndoEntry, swallowed_physical_back: bool) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_BACK, VK_RIGHT};

    let _guard = exec_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !ensure_target_foreground(au.target_hwnd) {
        return Err("Hedef pencere ön plana alınamadı".to_owned());
    }
    if au.after_cursor_chars > 0 {
        send_vk_clicks(VK_RIGHT, au.after_cursor_chars, 1)?;
    }
    // If hook swallowed the physical VK_BACK, erase all inserted chars cleanly;
    // otherwise fall back to `saturating_sub(1)`.
    let rem = if swallowed_physical_back {
        au.inserted_visible_chars
    } else {
        au.inserted_visible_chars.saturating_sub(1)
    };
    if rem > 0 {
        if au.use_shift_left {
            send_shift_left_select(rem)?;
            thread::sleep(Duration::from_millis(8));
            send_vk_clicks(VK_BACK, 1, 0)?;
        } else {
            send_vk_clicks(VK_BACK, rem, 1)?;
        }
    }
    let mut restored = (*au.original_trigger).clone();
    if let Some(tch) = au.trailing_char {
        restored.push(tch);
    }
    let res = inject_unicode_direct(&restored, PasteSuffix::None);
    restored.zeroize();
    res
}

#[cfg(target_os = "windows")]
fn inject_via_clipboard_win32(
    target_proc: Option<&str>,
    resolved: &ResolvedSnippetPayload,
    paste_engine: Option<&PasteEngine>,
) -> PanomResult<()> {
    use crate::paste::clipboard_ops::{
        capture_snapshot, clear_clipboard_if_seq_matches, current_sequence_number,
        restore_snapshot_if_seq_matches, write_automation_clipboard_text,
    };

    let prev_snapshot = if resolved.is_sensitive {
        None
    } else {
        capture_snapshot(2 * 1024 * 1024).ok()
    };
    let written_seq =
        write_automation_clipboard_text(resolved.text.as_str(), resolved.is_sensitive)
            .map_err(PanomError::Win32)?;
    let resolved_method = resolve_paste_method(
        target_proc,
        0,
        None,
        resolved.text.as_str(),
        false,
        false,
        0,
    );
    let method = match resolved_method {
        PasteMethod::ClipboardCtrlShiftV | PasteMethod::ClipboardShiftInsert => resolved_method,
        _ => PasteMethod::ClipboardCtrlV,
    };
    inject_shortcut_paste(method, PasteSuffix::None).map_err(PanomError::Win32)?;
    let settle_ms = if is_browser_or_electron_proc(target_proc) || is_terminal_proc(target_proc) {
        220
    } else {
        140
    };
    thread::sleep(Duration::from_millis(settle_ms));
    if let Some(snap) = prev_snapshot
        && current_sequence_number() == written_seq
    {
        let _ = restore_snapshot_if_seq_matches(&snap, written_seq);
    } else if resolved.is_sensitive {
        let wipe_secs = resolved.secret_wipe_secs.unwrap_or(30).clamp(5, 120);
        if let Some(pe) = paste_engine {
            pe.schedule_external_secret_wipe(written_seq, wipe_secs);
        } else {
            thread::spawn(move || {
                thread::sleep(Duration::from_secs(u64::from(wipe_secs)));
                let _ = clear_clipboard_if_seq_matches(Some(written_seq));
            });
        }
    }
    Ok(())
}

pub fn perform_snippet_replacement_direct(
    target_hwnd: isize,
    target_proc: Option<&str>,
    delete_chars: usize,
    entry: &SnippetRuntimeEntry,
    resolved: &ResolvedSnippetPayload,
    prefer_shift_left: bool,
    paste_engine: Option<&PasteEngine>,
) -> PanomResult<()> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_BACK, VK_LEFT};

        let _guard = exec_lock()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !ensure_target_foreground(target_hwnd) {
            return Err(PanomError::Win32(
                "Hedef pencere odaklanamadığı için kısaltma yazılamadı".to_owned(),
            ));
        }

        let use_shift_left = resolve_use_shift_left(entry.delete_mode, prefer_shift_left, target_proc);

        if delete_chars > 0 {
            if use_shift_left {
                send_shift_left_select(delete_chars).map_err(PanomError::Win32)?;
                thread::sleep(Duration::from_millis(10));
            } else {
                send_vk_clicks(VK_BACK, delete_chars, 1).map_err(PanomError::Win32)?;
                thread::sleep(Duration::from_millis(10));
            }
        }

        let use_clipboard = match entry.paste_mode {
            SnippetPasteMode::Clipboard => true,
            SnippetPasteMode::Utf16 | SnippetPasteMode::UiaValue => false,
            SnippetPasteMode::Auto => resolved.text.len() >= 180 || resolved.text.contains('\n'),
        };

        if use_clipboard {
            inject_via_clipboard_win32(target_proc, resolved, paste_engine)?;
        } else {
            if use_shift_left && delete_chars > 0 {
                send_vk_clicks(VK_BACK, 1, 0).map_err(PanomError::Win32)?;
                thread::sleep(Duration::from_millis(8));
            }
            let uia_done = if entry.paste_mode == SnippetPasteMode::UiaValue {
                crate::automation::uia_bridge::try_set_focused_uia_value(resolved.text.as_str())
                    .unwrap_or(false)
            } else {
                false
            };
            if !uia_done {
                inject_unicode_multiline(resolved.text.as_str()).map_err(PanomError::Win32)?;
            }
        }

        if let Some(left_steps) = resolved.cursor_left_steps
            && left_steps > 0
        {
            thread::sleep(Duration::from_millis(12));
            send_vk_clicks(VK_LEFT, left_steps, 1).map_err(PanomError::Win32)?;
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (
            target_hwnd,
            target_proc,
            delete_chars,
            entry,
            resolved,
            prefer_shift_left,
            paste_engine,
        );
        Ok(())
    }
}
