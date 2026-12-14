use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::detection::DetectionDecision;

const TERMINAL_PROCESSES: &[&str] = &[
    "wt.exe",
    "windowsterminal.exe",
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "conhost.exe",
    "wezterm-gui.exe",
    "alacritty.exe",
    "mintty.exe",
];

#[must_use]
pub fn is_terminal_process_name(proc_name: Option<&str>) -> bool {
    let Some(raw) = proc_name else {
        return false;
    };
    let lower = raw.trim().to_ascii_lowercase();
    let base = lower.rsplit(['\\', '/']).next().unwrap_or(&lower);
    TERMINAL_PROCESSES.contains(&base)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SelectionCaptureMethod {
    UiaTextPattern,
    Win32Edit,
    ClipboardCtrlC,
    None,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapturedSelectionResult {
    pub text: String,
    pub source_hwnd: isize,
    pub process_name: Option<String>,
    pub window_title: Option<String>,
    pub is_readonly: bool,
    pub is_terminal: bool,
    pub method: SelectionCaptureMethod,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickActionsSessionSnapshot {
    pub active: bool,
    pub text: String,
    pub char_count: usize,
    pub source_hwnd: isize,
    pub process_name: Option<String>,
    pub window_title: Option<String>,
    pub is_readonly: bool,
    pub method: SelectionCaptureMethod,
    pub undo_available: bool,
    pub undo_remaining_secs: Option<u64>,
}

#[derive(Debug)]
struct QuickActionsInner {
    text: Zeroizing<String>,
    source_hwnd: isize,
    process_name: Option<String>,
    window_title: Option<String>,
    is_readonly: bool,
    method: SelectionCaptureMethod,
    active: bool,
}

impl Default for QuickActionsInner {
    fn default() -> Self {
        Self {
            text: Zeroizing::new(String::new()),
            source_hwnd: 0,
            process_name: None,
            window_title: None,
            is_readonly: false,
            method: SelectionCaptureMethod::None,
            active: false,
        }
    }
}

pub struct QuickActionsStore {
    inner: Mutex<QuickActionsInner>,
}

impl Default for QuickActionsStore {
    fn default() -> Self {
        Self {
            inner: Mutex::new(QuickActionsInner::default()),
        }
    }
}

impl QuickActionsStore {
    pub fn set_captured(&self, cap: &CapturedSelectionResult) {
        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        g.active = !cap.text.is_empty();
        g.text = Zeroizing::new(cap.text.clone());
        g.source_hwnd = cap.source_hwnd;
        g.process_name.clone_from(&cap.process_name);
        g.window_title.clone_from(&cap.window_title);
        g.is_readonly = cap.is_readonly;
        g.method = cap.method;
    }

    pub fn update_text(&self, text: String) {
        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        g.text = Zeroizing::new(text);
        g.active = !g.text.is_empty();
    }

    pub fn clear(&self) {
        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *g = QuickActionsInner::default();
    }

    #[must_use]
    pub fn snapshot(&self, undo_store: &InPlaceUndoStore) -> QuickActionsSessionSnapshot {
        let g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let undo_rem = undo_store.remaining_secs();
        QuickActionsSessionSnapshot {
            active: g.active,
            text: (*g.text).clone(),
            char_count: g.text.chars().count(),
            source_hwnd: g.source_hwnd,
            process_name: g.process_name.clone(),
            window_title: g.window_title.clone(),
            is_readonly: g.is_readonly,
            method: g.method,
            undo_available: undo_rem.is_some(),
            undo_remaining_secs: undo_rem,
        }
    }
}

pub const IN_PLACE_UNDO_TTL_SECS: u64 = 10;

#[derive(Debug)]
pub struct UndoEntry {
    pub original_text: Zeroizing<String>,
    pub target_hwnd: isize,
    pub process_name: Option<String>,
    pub is_readonly: bool,
    pub is_sensitive: bool,
    pub stored_at: Instant,
}

pub struct InPlaceUndoStore {
    entry: Mutex<Option<UndoEntry>>,
}

impl Default for InPlaceUndoStore {
    fn default() -> Self {
        Self {
            entry: Mutex::new(None),
        }
    }
}

impl InPlaceUndoStore {
    pub fn save_with_meta(
        &self,
        original_text: String,
        target_hwnd: isize,
        process_name: Option<String>,
        is_readonly: bool,
        is_sensitive: bool,
    ) {
        let mut g = self
            .entry
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *g = Some(UndoEntry {
            original_text: Zeroizing::new(original_text),
            target_hwnd,
            process_name,
            is_readonly,
            is_sensitive,
            stored_at: Instant::now(),
        });
    }

    #[cfg(test)]
    pub fn save(&self, original_text: String, target_hwnd: isize) {
        self.save_with_meta(original_text, target_hwnd, None, false, false);
    }

    #[must_use]
    pub fn remaining_secs(&self) -> Option<u64> {
        let mut g = self
            .entry
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let elapsed = g.as_ref()?.stored_at.elapsed();
        if elapsed >= Duration::from_secs(IN_PLACE_UNDO_TTL_SECS) {
            *g = None;
            return None;
        }
        Some(IN_PLACE_UNDO_TTL_SECS.saturating_sub(elapsed.as_secs()).max(1))
    }

    #[must_use]
    pub fn take_entry_if_valid(&self) -> Option<UndoEntry> {
        let mut g = self
            .entry
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let item = g.take()?;
        if item.stored_at.elapsed() >= Duration::from_secs(IN_PLACE_UNDO_TTL_SECS) {
            return None;
        }
        Some(item)
    }

    #[cfg(test)]
    #[must_use]
    pub fn take_if_valid(&self) -> Option<(Zeroizing<String>, isize)> {
        let item = self.take_entry_if_valid()?;
        Some((item.original_text, item.target_hwnd))
    }

    pub fn clear(&self) {
        let mut g = self
            .entry
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *g = None;
    }
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
fn uia_probe_focused_selection_and_readonly(
    max_chars: i32,
) -> (Option<String>, Option<bool>) {
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, CUIAutomation8, IUIAutomation, IUIAutomationTextPattern,
        IUIAutomationValuePattern, UIA_TextPatternId, UIA_ValuePatternId,
    };

    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let did_init = hr.is_ok();
        let (sel_txt, ro_flag) = if hr.is_ok() || hr == RPC_E_CHANGED_MODE {
            let focused_el = CoCreateInstance::<_, IUIAutomation>(
                &CUIAutomation8,
                None,
                CLSCTX_INPROC_SERVER,
            )
            .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))
            .ok()
            .and_then(|uia| uia.GetFocusedElement().ok());

            if let Some(el) = focused_el {
                let uia_ro = el
                    .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                    .ok()
                    .and_then(|vp| vp.CurrentIsReadOnly().ok())
                    .map(windows_core::BOOL::as_bool)
                    .or_else(|| el.CurrentIsEnabled().ok().map(|b| !b.as_bool()));

                let text = el
                    .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
                    .ok()
                    .and_then(|tp| tp.GetSelection().ok())
                    .and_then(|arr| {
                        let len = arr.Length().ok()?;
                        if len <= 0 {
                            return None;
                        }
                        let range = arr.GetElement(0).ok()?;
                        let bstr = range.GetText(max_chars).ok()?;
                        let s = bstr.to_string();
                        (!s.is_empty()).then_some(s)
                    });
                (text, uia_ro)
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };
        if did_init {
            CoUninitialize();
        }
        (sel_txt, ro_flag)
    }
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
fn win32_probe_edit_selection_and_readonly(
    fg: windows_sys::Win32::Foundation::HWND,
    max_bytes: usize,
) -> (Option<String>, Option<bool>) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, GetClassNameW, GetGUIThreadInfo, GetWindowLongW, GetWindowThreadProcessId,
        GUITHREADINFO, SMTO_ABORTIFHUNG, SendMessageTimeoutW,
    };

    const EM_GETSEL_MSG: u32 = 0x00B0;
    const WM_GETTEXT_MSG: u32 = 0x000D;
    const WM_GETTEXTLENGTH_MSG: u32 = 0x000E;
    const ES_READONLY_STYLE: i32 = 0x0800;

    if fg.is_null() {
        return (None, None);
    }

    unsafe {
        let tid = GetWindowThreadProcessId(fg, std::ptr::null_mut());
        let mut gti = GUITHREADINFO {
            cbSize: u32::try_from(std::mem::size_of::<GUITHREADINFO>()).unwrap_or(0),
            ..Default::default()
        };
        if tid == 0 || GetGUIThreadInfo(tid, &raw mut gti) == 0 || gti.hwndFocus.is_null() {
            return (None, None);
        }
        let h_focus = gti.hwndFocus;
        let mut cls = [0_u16; 64];
        let clen = GetClassNameW(h_focus, cls.as_mut_ptr(), 64);
        let cls_lower = usize::try_from(clen)
            .ok()
            .filter(|&n| n > 0)
            .map(|n| String::from_utf16_lossy(&cls[..n.min(cls.len())]).to_ascii_lowercase())
            .unwrap_or_default();

        let is_edit = cls_lower == "edit";
        let is_richedit = cls_lower.contains("richedit");
        if !(is_edit || is_richedit) {
            return (None, None);
        }

        let style = GetWindowLongW(h_focus, GWL_STYLE);
        let es_readonly = (style & ES_READONLY_STYLE) != 0;

        let mut start = 0_u32;
        let mut end = 0_u32;
        let mut res = 0_usize;
        let ok_sel = SendMessageTimeoutW(
            h_focus,
            EM_GETSEL_MSG,
            (&raw mut start) as usize,
            (&raw mut end) as isize,
            SMTO_ABORTIFHUNG,
            50,
            &raw mut res,
        );
        if ok_sel == 0 {
            return (None, Some(es_readonly));
        }
        let (s_idx, e_idx) = if start <= end {
            (start as usize, end as usize)
        } else {
            (end as usize, start as usize)
        };
        if s_idx >= e_idx {
            return (None, Some(es_readonly));
        }

        let mut len_res = 0_usize;
        let ok_len = SendMessageTimeoutW(
            h_focus,
            WM_GETTEXTLENGTH_MSG,
            0,
            0,
            SMTO_ABORTIFHUNG,
            50,
            &raw mut len_res,
        );
        let max_u16 = (max_bytes / 2).clamp(1024, 256 * 1024);
        if ok_len == 0 || len_res == 0 || len_res > max_u16 {
            return (None, Some(es_readonly));
        }

        let mut buf = vec![0_u16; len_res + 2];
        let mut copied = 0_usize;
        let _ = SendMessageTimeoutW(
            h_focus,
            WM_GETTEXT_MSG,
            buf.len(),
            buf.as_mut_ptr() as isize,
            SMTO_ABORTIFHUNG,
            80,
            &raw mut copied,
        );
        let valid_len = copied.min(buf.len().saturating_sub(1));
        let full = String::from_utf16_lossy(&buf[..valid_len]);
        // RichEdit counts `\r` as 1 char in EM_GETSEL while WM_GETTEXT delivers `\r\n`
        let slice_src = if is_richedit {
            full.replace("\r\n", "\n")
        } else {
            full
        };
        let char_slice: String = slice_src
            .chars()
            .skip(s_idx)
            .take(e_idx.saturating_sub(s_idx))
            .collect();
        let text = (!char_slice.is_empty()).then_some(char_slice);
        (text, Some(es_readonly))
    }
}

/// 3-Layer hybrid selection capture:
/// 1) MTA `IUIAutomation6` -> `IUIAutomationTextPattern::GetSelection() -> GetText(max)` (`0` clipboard touch)
/// 2) Win32 `EM_GETSEL` + `WM_GETTEXT` on `Edit` / `RichEdit*` controls
/// 3) Guarded `Ctrl+C` fallback (strictly blocked on terminals) restoring previous clipboard snapshot
#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
fn resolve_live_fg_context(
    fg: windows_sys::Win32::Foundation::HWND,
    decision: Option<&DetectionDecision>,
) -> (isize, Option<String>, Option<String>, bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowTextW, GetWindowThreadProcessId};

    let fg_hwnd = fg as isize;
    let matching_decision = decision.filter(|d| d.target_hwnd != 0 && d.target_hwnd == fg_hwnd);

    let proc_name = if fg.is_null() {
        matching_decision.and_then(|d| d.process_name.clone())
    } else {
        let mut pid = 0_u32;
        unsafe { GetWindowThreadProcessId(fg, &raw mut pid) };
        crate::input::system_guard::query_process_info_by_pid(pid)
            .0
            .or_else(|| matching_decision.and_then(|d| d.process_name.clone()))
    };
    let win_title = if fg.is_null() {
        matching_decision.and_then(|d| d.window_title.clone())
    } else {
        let mut buf = [0_u16; 256];
        let len = unsafe { GetWindowTextW(fg, buf.as_mut_ptr(), 256) };
        usize::try_from(len)
            .ok()
            .filter(|&n| n > 0)
            .map(|n| String::from_utf16_lossy(&buf[..n.min(buf.len())]))
            .or_else(|| matching_decision.and_then(|d| d.window_title.clone()))
    };
    let is_terminal = is_terminal_process_name(proc_name.as_deref());
    (fg_hwnd, proc_name, win_title, is_terminal)
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
pub fn capture_selected_text_hybrid(
    max_bytes: usize,
    decision: Option<&DetectionDecision>,
    allow_ctrl_c_fallback: bool,
) -> CapturedSelectionResult {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    use crate::paste::clipboard_ops::{
        capture_snapshot, clear_clipboard_if_seq_matches, current_sequence_number,
        read_clipboard_text_full, record_internal_seq, restore_snapshot_if_seq_matches,
    };
    use crate::paste::injector::send_ctrl_key_chord;

    let fg = unsafe { GetForegroundWindow() };
    let (fg_hwnd, proc_name, win_title, is_terminal) = resolve_live_fg_context(fg, decision);

    let max_chars = i32::try_from((max_bytes / 2).clamp(1024, 262_144)).unwrap_or(262_144);
    let (uia_text, uia_ro) = uia_probe_focused_selection_and_readonly(max_chars);
    if let Some(txt) = uia_text {
        return CapturedSelectionResult {
            text: txt,
            source_hwnd: fg_hwnd,
            process_name: proc_name,
            window_title: win_title,
            is_readonly: uia_ro.unwrap_or(false),
            is_terminal,
            method: SelectionCaptureMethod::UiaTextPattern,
            message: "Seçili metin UIA ile panoya dokunmadan yakalandı.".to_owned(),
        };
    }

    let (win32_edit_text, win32_ro) = win32_probe_edit_selection_and_readonly(fg, max_bytes);
    let effective_ro = win32_ro.or(uia_ro).unwrap_or(false);
    if let Some(txt) = win32_edit_text {
        return CapturedSelectionResult {
            text: txt,
            source_hwnd: fg_hwnd,
            process_name: proc_name,
            window_title: win_title,
            is_readonly: effective_ro,
            is_terminal,
            method: SelectionCaptureMethod::Win32Edit,
            message: "Seçili metin Win32 EM_GETSEL ile yakalandı.".to_owned(),
        };
    }

    // Layer 3: Guarded Ctrl+C fallback (strictly blocked on terminal processes, requires snapshot backup!)
    if allow_ctrl_c_fallback
        && !is_terminal
        && !fg.is_null()
        && let Ok(snap) = capture_snapshot(max_bytes)
    {
        let before_seq = current_sequence_number();
        if send_ctrl_key_chord(u16::from(b'C')).is_ok() {
            for _ in 0..16 {
                std::thread::sleep(Duration::from_millis(10));
                if current_sequence_number() != before_seq {
                    break;
                }
            }
            let after_seq = current_sequence_number();
            if after_seq != before_seq {
                record_internal_seq(after_seq);
                let txt = read_clipboard_text_full(max_bytes).unwrap_or_default();
                if snap.formats.is_empty() {
                    let _ = clear_clipboard_if_seq_matches(Some(after_seq));
                } else {
                    let _ = restore_snapshot_if_seq_matches(&snap, after_seq);
                }
                if !txt.is_empty() {
                    return CapturedSelectionResult {
                        text: txt,
                        source_hwnd: fg_hwnd,
                        process_name: proc_name,
                        window_title: win_title,
                        is_readonly: effective_ro,
                        is_terminal,
                        method: SelectionCaptureMethod::ClipboardCtrlC,
                        message: "Seçili metin korumalı Ctrl+C yedek yoluyla yakalandı (pano korundu)."
                            .to_owned(),
                    };
                }
            }
        }
    }

    let msg = if is_terminal {
        "Terminal sürecinde Ctrl+C yasaklıdır ve UIA seçimi bulunamadı (SIGINT koruması)."
    } else {
        "Hedef kontrolde seçili metin algılanamadı."
    };
    CapturedSelectionResult {
        text: String::new(),
        source_hwnd: fg_hwnd,
        process_name: proc_name,
        window_title: win_title,
        is_readonly: effective_ro,
        is_terminal,
        method: SelectionCaptureMethod::None,
        message: msg.to_owned(),
    }
}

#[cfg(not(target_os = "windows"))]
pub fn capture_selected_text_hybrid(
    _max_bytes: usize,
    decision: Option<&DetectionDecision>,
    _allow_ctrl_c_fallback: bool,
) -> CapturedSelectionResult {
    let proc_name = decision.and_then(|d| d.process_name.clone());
    CapturedSelectionResult {
        text: String::new(),
        source_hwnd: 0,
        is_terminal: is_terminal_process_name(proc_name.as_deref()),
        process_name: proc_name,
        window_title: None,
        is_readonly: false,
        method: SelectionCaptureMethod::None,
        message: "Seçili metin yakalama yalnız Windows masaüstünde etkindir.".to_owned(),
    }
}
