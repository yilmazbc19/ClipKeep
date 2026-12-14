use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

const INTERNAL_SEQ_RING_LEN: usize = 32;
static INTERNAL_SEQ_RING: [AtomicU32; INTERNAL_SEQ_RING_LEN] = [
    const { AtomicU32::new(0) }; INTERNAL_SEQ_RING_LEN
];
static INTERNAL_SEQ_CURSOR: AtomicUsize = AtomicUsize::new(0);

/// Records the clipboard sequence number produced by Panom so `FAZ-05` & Layer-3 ignore self-writes without losing races.
pub fn record_internal_seq(seq: u32) {
    if seq == 0 {
        return;
    }
    let idx = INTERNAL_SEQ_CURSOR.fetch_add(1, Ordering::Relaxed) % INTERNAL_SEQ_RING_LEN;
    INTERNAL_SEQ_RING[idx].store(seq, Ordering::Release);
}

/// Returns true if `seq` matches any of Panom's recent internal clipboard writes/restores.
#[allow(dead_code)]
#[must_use]
pub fn is_internal_clipboard_seq(seq: u32) -> bool {
    seq != 0
        && INTERNAL_SEQ_RING
            .iter()
            .any(|slot| slot.load(Ordering::Acquire) == seq)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardFormatBlob {
    pub format: u32,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClipboardSnapshot {
    pub formats: Vec<ClipboardFormatBlob>,
    pub captured_bytes: usize,
    pub truncated_oversize: bool,
}

#[cfg(target_os = "windows")]
mod win32_impl {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::ptr::copy_nonoverlapping;
    use std::sync::OnceLock;
    use std::thread;
    use std::time::Duration;

    use windows_sys::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
        GetClipboardSequenceNumber, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
    };
    use zeroize::Zeroize;

    use super::{ClipboardFormatBlob, ClipboardSnapshot, record_internal_seq};

    const CF_TEXT: u32 = 1;
    const CF_OEMTEXT: u32 = 7;
    const CF_DIB: u32 = 8;
    const CF_UNICODETEXT: u32 = 13;
    const CF_HDROP: u32 = 15;
    const CF_DIBV5: u32 = 17;

    static CF_EXCLUDE_MONITOR: OnceLock<u32> = OnceLock::new();
    static CF_CAN_INCLUDE_HISTORY: OnceLock<u32> = OnceLock::new();
    static CF_CAN_UPLOAD_CLOUD: OnceLock<u32> = OnceLock::new();
    static CF_HTML_FORMAT: OnceLock<u32> = OnceLock::new();
    static CF_RTF_FORMAT: OnceLock<u32> = OnceLock::new();
    static CF_PNG_FORMAT: OnceLock<u32> = OnceLock::new();
    static CF_IMAGE_PNG: OnceLock<u32> = OnceLock::new();
    static CF_TEXT_HTML: OnceLock<u32> = OnceLock::new();
    static CF_URL_W: OnceLock<u32> = OnceLock::new();

    fn register_wide_format(name_nul: &str) -> u32 {
        let wide: Vec<u16> = name_nul.encode_utf16().collect();
        #[allow(unsafe_code)]
        unsafe {
            RegisterClipboardFormatW(wide.as_ptr())
        }
    }

    pub(crate) fn cf_exclude_monitor() -> u32 {
        *CF_EXCLUDE_MONITOR
            .get_or_init(|| register_wide_format("ExcludeClipboardContentFromMonitorProcessing\0"))
    }

    pub(crate) fn cf_can_include_history() -> u32 {
        *CF_CAN_INCLUDE_HISTORY
            .get_or_init(|| register_wide_format("CanIncludeInClipboardHistory\0"))
    }

    pub(crate) fn cf_can_upload_cloud() -> u32 {
        *CF_CAN_UPLOAD_CLOUD
            .get_or_init(|| register_wide_format("CanUploadClipboardContentToCloudClipboard\0"))
    }

    pub(crate) fn cf_html_format() -> u32 {
        *CF_HTML_FORMAT.get_or_init(|| register_wide_format("HTML Format\0"))
    }

    fn cf_rtf_format() -> u32 {
        *CF_RTF_FORMAT.get_or_init(|| register_wide_format("Rich Text Format\0"))
    }

    pub(crate) fn cf_png_format() -> u32 {
        *CF_PNG_FORMAT.get_or_init(|| register_wide_format("PNG\0"))
    }

    fn cf_image_png() -> u32 {
        *CF_IMAGE_PNG.get_or_init(|| register_wide_format("image/png\0"))
    }

    fn cf_text_html() -> u32 {
        *CF_TEXT_HTML.get_or_init(|| register_wide_format("text/html\0"))
    }

    fn cf_url_w() -> u32 {
        *CF_URL_W.get_or_init(|| register_wide_format("UniformResourceLocatorW\0"))
    }

    struct ClipboardGuard;

    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            #[allow(unsafe_code)]
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }

    fn open_clipboard_with_retry() -> Result<ClipboardGuard, String> {
        let delays_ms = [0_u64, 2, 4, 8, 16, 32];
        for delay in delays_ms {
            if delay > 0 {
                thread::sleep(Duration::from_millis(delay));
            }
            #[allow(unsafe_code)]
            let ok = unsafe { OpenClipboard(std::ptr::null_mut()) };
            if ok != 0 {
                return Ok(ClipboardGuard);
            }
        }
        Err(format!(
            "Pano açılamadı (başka uygulama kilitlemiş olabilir: {})",
            std::io::Error::last_os_error()
        ))
    }

    #[allow(unsafe_code)]
    unsafe fn alloc_hglobal(bytes: &[u8]) -> Option<HGLOBAL> {
        if bytes.is_empty() {
            return None;
        }
        let hmem = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) };
        if hmem.is_null() {
            return None;
        }
        let locked = unsafe { GlobalLock(hmem) };
        if locked.is_null() {
            let _ = unsafe { GlobalFree(hmem) };
            return None;
        }
        unsafe {
            copy_nonoverlapping(bytes.as_ptr(), locked.cast::<u8>(), bytes.len());
            let _ = GlobalUnlock(hmem);
        }
        Some(hmem)
    }

    #[allow(unsafe_code)]
    unsafe fn set_raw_clipboard_bytes(format: u32, bytes: &[u8]) -> bool {
        if format == 0 {
            return false;
        }
        let Some(hmem) = (unsafe { alloc_hglobal(bytes) }) else {
            return false;
        };
        let res: HANDLE = unsafe { SetClipboardData(format, hmem.cast()) };
        if res.is_null() {
            let _ = unsafe { GlobalFree(hmem) };
            false
        } else {
            true
        }
    }

    #[must_use]
    pub fn current_sequence_number() -> u32 {
        #[allow(unsafe_code)]
        unsafe {
            GetClipboardSequenceNumber()
        }
    }

    fn is_supported_raw_hglobal_format(fmt: u32) -> bool {
        if matches!(
            fmt,
            CF_TEXT | CF_OEMTEXT | CF_DIB | CF_UNICODETEXT | CF_HDROP | CF_DIBV5
        ) {
            return true;
        }
        fmt != 0
            && (fmt == cf_html_format()
                || fmt == cf_rtf_format()
                || fmt == cf_png_format()
                || fmt == cf_image_png()
                || fmt == cf_text_html()
                || fmt == cf_url_w())
    }

    fn is_transient_privacy_format(fmt: u32) -> bool {
        fmt != 0
            && (fmt == cf_exclude_monitor()
                || fmt == cf_can_include_history()
                || fmt == cf_can_upload_cloud())
    }

    fn format_snapshot_priority(fmt: u32) -> u8 {
        match fmt {
            CF_UNICODETEXT => 0,
            CF_TEXT | CF_OEMTEXT => 1,
            CF_HDROP => 2,
            f if f == cf_html_format()
                || f == cf_rtf_format()
                || f == cf_text_html()
                || f == cf_url_w() =>
            {
                3
            }
            _ => 4,
        }
    }

    /// Returns true if the Windows clipboard currently contains any format (including non-text rich data).
    #[must_use]
    pub fn has_any_clipboard_data() -> bool {
        let Ok(_guard) = open_clipboard_with_retry() else {
            return false;
        };
        #[allow(unsafe_code)]
        unsafe {
            EnumClipboardFormats(0) != 0
        }
    }

    /// Captures existing clipboard formats in priority order up to `max_bytes`, protecting RAM from giant 4K bitmaps.
    pub fn capture_snapshot(max_bytes: usize) -> Result<ClipboardSnapshot, String> {
        let _guard = open_clipboard_with_retry()?;
        let mut candidates: Vec<(u8, u32)> = Vec::new();
        let mut fmt = 0_u32;

        loop {
            #[allow(unsafe_code)]
            let next = unsafe { EnumClipboardFormats(fmt) };
            if next == 0 {
                break;
            }
            fmt = next;

            if is_transient_privacy_format(fmt) || !is_supported_raw_hglobal_format(fmt) {
                continue;
            }
            candidates.push((format_snapshot_priority(fmt), fmt));
        }

        // Priority pass: text & file lists fit inside quota before heavy DIB/bitmap formats.
        candidates.sort_by_key(|(prio, f)| (*prio, *f));

        let mut snap = ClipboardSnapshot::default();
        for (_, fmt) in candidates {
            #[allow(unsafe_code)]
            let handle = unsafe { GetClipboardData(fmt) };
            if handle.is_null() {
                continue;
            }
            #[allow(unsafe_code)]
            let byte_len = unsafe { GlobalSize(handle.cast()) };
            if byte_len == 0 {
                continue;
            }
            if snap.captured_bytes.saturating_add(byte_len) > max_bytes {
                snap.truncated_oversize = true;
                continue;
            }

            #[allow(unsafe_code)]
            let ptr = unsafe { GlobalLock(handle.cast()) };
            if ptr.is_null() {
                continue;
            }
            let mut data = vec![0_u8; byte_len];
            #[allow(unsafe_code)]
            unsafe {
                copy_nonoverlapping(ptr.cast::<u8>(), data.as_mut_ptr(), byte_len);
                let _ = GlobalUnlock(handle.cast());
            }
            snap.captured_bytes = snap.captured_bytes.saturating_add(byte_len);
            snap.formats.push(ClipboardFormatBlob { format: fmt, data });
        }

        Ok(snap)
    }

    /// Writes Unicode text to the Windows clipboard, adding Windows 11 `Win+V` & cloud opt-out formats when `sensitive`.
    pub fn write_clipboard_text(text: &str, sensitive: bool) -> Result<u32, String> {
        write_clipboard_text_opts(text, sensitive, sensitive)
    }

    /// Writes transient automation text without polluting `Win+V` or cloud clipboard history,
    /// adding `ExcludeClipboardContentFromMonitorProcessing` when `sensitive` (non-sensitive
    /// automation steps are filtered by the `32`-slot `INTERNAL_SEQ_RING`).
    pub fn write_automation_clipboard_text(text: &str, sensitive: bool) -> Result<u32, String> {
        write_clipboard_text_opts(text, sensitive, true)
    }

    fn write_clipboard_text_opts(
        text: &str,
        sensitive: bool,
        suppress_winv_cloud: bool,
    ) -> Result<u32, String> {
        {
            let _guard = open_clipboard_with_retry()?;
            #[allow(unsafe_code)]
            if unsafe { EmptyClipboard() } == 0 {
                return Err("EmptyClipboard başarısız oldu".to_owned());
            }

            let mut utf16: Vec<u16> = text.encode_utf16().collect();
            utf16.push(0);
            let mut bytes: Vec<u8> = utf16.iter().flat_map(|u| u.to_ne_bytes()).collect();
            utf16.zeroize();

            #[allow(unsafe_code)]
            let write_ok = unsafe { set_raw_clipboard_bytes(CF_UNICODETEXT, &bytes) };
            bytes.zeroize();
            if !write_ok {
                return Err("SetClipboardData(CF_UNICODETEXT) başarısız oldu".to_owned());
            }

            if suppress_winv_cloud || sensitive {
                let zero = 0_u32.to_ne_bytes();
                #[allow(unsafe_code)]
                unsafe {
                    if sensitive {
                        let one = 1_u32.to_ne_bytes();
                        let _ = set_raw_clipboard_bytes(cf_exclude_monitor(), &one);
                    }
                    let _ = set_raw_clipboard_bytes(cf_can_include_history(), &zero);
                    let _ = set_raw_clipboard_bytes(cf_can_upload_cloud(), &zero);
                }
            }
        }

        // Read sequence number AFTER CloseClipboard() so Windows commits the final sequence.
        let seq = current_sequence_number();
        record_internal_seq(seq);
        Ok(seq)
    }

    /// Writes PNG (and optional `CF_DIB`) image payload to the Windows clipboard,
    /// marking `Win+V` & cloud exclusions if `sensitive`.
    pub fn write_clipboard_image_png(
        png_bytes: &[u8],
        dib_bytes: Option<&[u8]>,
        sensitive: bool,
    ) -> Result<u32, String> {
        {
            let _guard = open_clipboard_with_retry()?;
            #[allow(unsafe_code)]
            if unsafe { EmptyClipboard() } == 0 {
                return Err("EmptyClipboard başarısız oldu".to_owned());
            }

            let png_fmt = cf_png_format();
            let image_png_fmt = cf_image_png();
            #[allow(unsafe_code)]
            let ok_png = unsafe { set_raw_clipboard_bytes(png_fmt, png_bytes) };
            #[allow(unsafe_code)]
            let _ = unsafe { set_raw_clipboard_bytes(image_png_fmt, png_bytes) };
            let ok_dib = if let Some(dib) = dib_bytes {
                #[allow(unsafe_code)]
                unsafe { set_raw_clipboard_bytes(CF_DIB, dib) }
            } else {
                false
            };
            if !ok_png && !ok_dib {
                return Err("SetClipboardData(PNG/DIB) başarısız oldu".to_owned());
            }

            if sensitive {
                let one = 1_u32.to_ne_bytes();
                let zero = 0_u32.to_ne_bytes();
                #[allow(unsafe_code)]
                unsafe {
                    let _ = set_raw_clipboard_bytes(cf_exclude_monitor(), &one);
                    let _ = set_raw_clipboard_bytes(cf_can_include_history(), &zero);
                    let _ = set_raw_clipboard_bytes(cf_can_upload_cloud(), &zero);
                }
            }
        }
        let seq = current_sequence_number();
        record_internal_seq(seq);
        Ok(seq)
    }

    /// Restores a previously captured snapshot ONLY if clipboard sequence still equals `expected_seq`.
    pub fn restore_snapshot_if_seq_matches(
        snapshot: &ClipboardSnapshot,
        expected_seq: u32,
    ) -> Result<bool, String> {
        // Never wipe user's >max_bytes clipboard data when capture omitted oversized formats.
        if snapshot.formats.is_empty() && snapshot.truncated_oversize {
            return Ok(false);
        }
        if current_sequence_number() != expected_seq {
            return Ok(false);
        }
        {
            let _guard = open_clipboard_with_retry()?;
            if current_sequence_number() != expected_seq {
                return Ok(false);
            }
            #[allow(unsafe_code)]
            if unsafe { EmptyClipboard() } == 0 {
                return Err("Pano geri yüklemede EmptyClipboard başarısız oldu".to_owned());
            }
            for blob in &snapshot.formats {
                #[allow(unsafe_code)]
                unsafe {
                    let _ = set_raw_clipboard_bytes(blob.format, &blob.data);
                }
            }
        }
        let seq = current_sequence_number();
        record_internal_seq(seq);
        Ok(true)
    }

    /// Clears the clipboard (optionally only if its sequence still matches `expected_seq`).
    pub fn clear_clipboard_if_seq_matches(expected_seq: Option<u32>) -> Result<bool, String> {
        if let Some(exp) = expected_seq
            && current_sequence_number() != exp
        {
            return Ok(false);
        }
        {
            let _guard = open_clipboard_with_retry()?;
            if let Some(exp) = expected_seq
                && current_sequence_number() != exp
            {
                return Ok(false);
            }
            #[allow(unsafe_code)]
            if unsafe { EmptyClipboard() } == 0 {
                return Err("EmptyClipboard başarısız oldu".to_owned());
            }
        }
        let seq = current_sequence_number();
        record_internal_seq(seq);
        Ok(true)
    }

    /// Reads current clipboard `CF_UNICODETEXT` safely for popup preview without touching non-text data.
    #[must_use]
    pub fn read_clipboard_text_preview(max_chars: usize) -> Option<(String, usize)> {
        let _guard = open_clipboard_with_retry().ok()?;
        #[allow(unsafe_code)]
        let handle = unsafe { GetClipboardData(CF_UNICODETEXT) };
        if handle.is_null() {
            return None;
        }
        #[allow(unsafe_code)]
        let byte_len = unsafe { GlobalSize(handle.cast()) };
        if byte_len < 2 {
            return None;
        }
        #[allow(unsafe_code)]
        let ptr = unsafe { GlobalLock(handle.cast()) };
        if ptr.is_null() {
            return None;
        }
        let max_u16 = (byte_len / 2).min(max_chars.saturating_mul(2).max(256));
        let mut units = vec![0_u16; max_u16];
        #[allow(unsafe_code)]
        unsafe {
            copy_nonoverlapping(ptr.cast::<u16>(), units.as_mut_ptr(), max_u16);
            let _ = GlobalUnlock(handle.cast());
        }
        let nul_pos = units.iter().position(|&c| c == 0).unwrap_or(units.len());
        let text = OsString::from_wide(&units[..nul_pos])
            .to_string_lossy()
            .into_owned();
        let trimmed = text.trim().to_owned();
        if trimmed.is_empty() {
            None
        } else {
            let preview: String = trimmed.chars().take(max_chars).collect();
            Some((preview, byte_len))
        }
    }

    /// Reads `CF_UNICODETEXT` alongside Windows privacy markers (`ExcludeMonitor` / `History=0` / `Cloud=0`).
    #[must_use]
    pub fn read_clipboard_text_with_privacy(max_bytes: usize) -> Option<(String, bool)> {
        let _guard = open_clipboard_with_retry().ok()?;
        let mut privacy_restricted = false;
        let fmts = [
            (cf_exclude_monitor(), false),
            (cf_can_include_history(), true),
            (cf_can_upload_cloud(), true),
        ];
        for (fmt, check_zero_dword) in fmts {
            #[allow(unsafe_code)]
            let h = unsafe { GetClipboardData(fmt) };
            if !h.is_null() {
                if !check_zero_dword {
                    privacy_restricted = true;
                    break;
                }
                #[allow(unsafe_code)]
                let sz = unsafe { GlobalSize(h.cast()) };
                if sz >= 4 {
                    #[allow(unsafe_code)]
                    let ptr = unsafe { GlobalLock(h.cast()) };
                    if !ptr.is_null() {
                        let mut b = [0_u8; 4];
                        #[allow(unsafe_code)]
                        unsafe {
                            copy_nonoverlapping(ptr.cast::<u8>(), b.as_mut_ptr(), 4);
                            let _ = GlobalUnlock(h.cast());
                        }
                        if u32::from_le_bytes(b) == 0 {
                            privacy_restricted = true;
                            break;
                        }
                    }
                }
            }
        }

        #[allow(unsafe_code)]
        let handle = unsafe { GetClipboardData(CF_UNICODETEXT) };
        if handle.is_null() {
            return None;
        }
        #[allow(unsafe_code)]
        let byte_len = unsafe { GlobalSize(handle.cast()) };
        if byte_len < 2 || byte_len > max_bytes {
            return None;
        }
        #[allow(unsafe_code)]
        let ptr = unsafe { GlobalLock(handle.cast()) };
        if ptr.is_null() {
            return None;
        }
        let u16_len = byte_len / 2;
        let mut units = vec![0_u16; u16_len];
        #[allow(unsafe_code)]
        unsafe {
            copy_nonoverlapping(ptr.cast::<u16>(), units.as_mut_ptr(), u16_len);
            let _ = GlobalUnlock(handle.cast());
        }
        let nul_pos = units.iter().position(|&c| c == 0).unwrap_or(units.len());
        let text = OsString::from_wide(&units[..nul_pos])
            .to_string_lossy()
            .into_owned();
        if text.is_empty() {
            None
        } else {
            Some((text, privacy_restricted))
        }
    }

    /// Reads full `CF_UNICODETEXT` from the Windows clipboard up to `max_bytes` for live clipboard paste.
    #[must_use]
    pub fn read_clipboard_text_full(max_bytes: usize) -> Option<String> {
        read_clipboard_text_with_privacy(max_bytes).map(|(t, _)| t)
    }

    #[cfg(test)]
    pub(crate) fn write_clipboard_text_and_formats_for_test(
        text: &str,
        extra_formats: &[(u32, &[u8])],
    ) -> Result<u32, String> {
        let seq = write_external_clipboard_for_test(text, extra_formats)?;
        record_internal_seq(seq);
        Ok(seq)
    }

    #[cfg(test)]
    pub(crate) fn write_external_clipboard_for_test(
        text: &str,
        extra_formats: &[(u32, &[u8])],
    ) -> Result<u32, String> {
        {
            let _guard = open_clipboard_with_retry()?;
            #[allow(unsafe_code)]
            if unsafe { EmptyClipboard() } == 0 {
                return Err("EmptyClipboard başarısız oldu".to_owned());
            }
            let mut utf16: Vec<u16> = text.encode_utf16().collect();
            utf16.push(0);
            let bytes: Vec<u8> = utf16.iter().flat_map(|u| u.to_ne_bytes()).collect();
            #[allow(unsafe_code)]
            if !unsafe { set_raw_clipboard_bytes(CF_UNICODETEXT, &bytes) } {
                return Err("SetClipboardData başarısız oldu".to_owned());
            }
            for &(fmt, payload) in extra_formats {
                #[allow(unsafe_code)]
                unsafe {
                    let _ = set_raw_clipboard_bytes(fmt, payload);
                }
            }
        }
        Ok(current_sequence_number())
    }

    #[cfg(test)]
    pub(crate) fn write_external_clipboard_formats_only_for_test(
        formats: &[(u32, &[u8])],
    ) -> Result<u32, String> {
        {
            let _guard = open_clipboard_with_retry()?;
            #[allow(unsafe_code)]
            if unsafe { EmptyClipboard() } == 0 {
                return Err("EmptyClipboard başarısız oldu".to_owned());
            }
            for &(fmt, payload) in formats {
                #[allow(unsafe_code)]
                unsafe {
                    let _ = set_raw_clipboard_bytes(fmt, payload);
                }
            }
        }
        Ok(current_sequence_number())
    }

    #[cfg(test)]
    pub(crate) fn build_hdrop_bytes_for_test(paths: &[&str]) -> Vec<u8> {
        // DROPFILES struct (20 bytes): pFiles=20, pt.x=0, pt.y=0, fNC=0, fWide=1
        let mut out = Vec::with_capacity(128);
        out.extend_from_slice(&20_u32.to_le_bytes()); // pFiles
        out.extend_from_slice(&0_i32.to_le_bytes()); // pt.x
        out.extend_from_slice(&0_i32.to_le_bytes()); // pt.y
        out.extend_from_slice(&0_u32.to_le_bytes()); // fNC
        out.extend_from_slice(&1_u32.to_le_bytes()); // fWide = TRUE
        for p in paths {
            for u in p.encode_utf16() {
                out.extend_from_slice(&u.to_le_bytes());
            }
            out.extend_from_slice(&0_u16.to_le_bytes());
        }
        out.extend_from_slice(&0_u16.to_le_bytes()); // double-NUL terminator
        out
    }

    #[cfg(test)]
    pub(crate) fn register_test_format(name_nul: &str) -> u32 {
        register_wide_format(name_nul)
    }

    #[cfg(test)]
    pub(crate) fn has_registered_format(fmt: u32) -> bool {
        let Ok(_guard) = open_clipboard_with_retry() else {
            return false;
        };
        let mut cur = 0_u32;
        loop {
            #[allow(unsafe_code)]
            let next = unsafe { EnumClipboardFormats(cur) };
            if next == 0 {
                return false;
            }
            if next == fmt {
                return true;
            }
            cur = next;
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod win32_impl {
    use super::ClipboardSnapshot;

    #[must_use]
    pub const fn current_sequence_number() -> u32 {
        0
    }

    pub fn capture_snapshot(_max_bytes: usize) -> Result<ClipboardSnapshot, String> {
        Ok(ClipboardSnapshot::default())
    }

    pub fn write_clipboard_text(_text: &str, _sensitive: bool) -> Result<u32, String> {
        Err("Pano yazma yalnızca Windows ortamında etkindir".to_owned())
    }

    pub fn write_automation_clipboard_text(_text: &str, _sensitive: bool) -> Result<u32, String> {
        Err("Pano yazma yalnızca Windows ortamında etkindir".to_owned())
    }

    pub fn write_clipboard_image_png(
        _png_bytes: &[u8],
        _dib_bytes: Option<&[u8]>,
        _sensitive: bool,
    ) -> Result<u32, String> {
        Err("Pano görsel yazma yalnızca Windows ortamında etkindir".to_owned())
    }

    pub fn restore_snapshot_if_seq_matches(
        _snapshot: &ClipboardSnapshot,
        _expected_seq: u32,
    ) -> Result<bool, String> {
        Ok(false)
    }

    pub fn clear_clipboard_if_seq_matches(_expected_seq: Option<u32>) -> Result<bool, String> {
        Ok(false)
    }

    #[must_use]
    pub const fn read_clipboard_text_preview(_max_chars: usize) -> Option<(String, usize)> {
        None
    }

    #[must_use]
    pub const fn read_clipboard_text_with_privacy(_max_bytes: usize) -> Option<(String, bool)> {
        None
    }

    #[must_use]
    pub const fn read_clipboard_text_full(_max_bytes: usize) -> Option<String> {
        None
    }

    #[must_use]
    pub const fn has_any_clipboard_data() -> bool {
        false
    }
}

pub use win32_impl::{
    capture_snapshot, clear_clipboard_if_seq_matches, current_sequence_number,
    has_any_clipboard_data, read_clipboard_text_full, read_clipboard_text_preview,
    read_clipboard_text_with_privacy, restore_snapshot_if_seq_matches,
    write_automation_clipboard_text, write_clipboard_image_png, write_clipboard_text,
};
#[cfg(all(test, target_os = "windows"))]
pub(crate) use win32_impl::{
    cf_can_include_history, cf_can_upload_cloud, cf_exclude_monitor, cf_html_format,
    cf_png_format, build_hdrop_bytes_for_test, has_registered_format, register_test_format,
    write_clipboard_text_and_formats_for_test, write_external_clipboard_for_test,
    write_external_clipboard_formats_only_for_test,
};

#[cfg(all(test, target_os = "windows"))]
pub(crate) mod tests {
    use std::sync::Mutex;

    use super::win32_impl::{
        cf_can_include_history, cf_can_upload_cloud, cf_exclude_monitor, cf_html_format,
        has_registered_format, register_test_format, write_clipboard_text_and_formats_for_test,
    };
    use super::*;

    pub(crate) static CLIPBOARD_TEST_LOCK: Mutex<()> = Mutex::new(());

    struct RestoreUserClipboardGuard(ClipboardSnapshot);

    impl Drop for RestoreUserClipboardGuard {
        fn drop(&mut self) {
            if self.0.formats.is_empty() {
                let _ = clear_clipboard_if_seq_matches(None);
            } else {
                let cur = current_sequence_number();
                let _ = restore_snapshot_if_seq_matches(&self.0, cur);
            }
        }
    }

    #[test]
    fn quota_snapshot_writes_win11_privacy_flags_restores_and_respects_sequence_changes() {
        let _lock = CLIPBOARD_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let original = capture_snapshot(12 * 1024 * 1024).unwrap_or_default();
        let _restore_user = RestoreUserClipboardGuard(original);

        // Seed previous user text
        let seed_seq = write_clipboard_text("Önceki kullanıcı panosu 🌍", false).expect("seed");
        assert!(is_internal_clipboard_seq(seed_seq));

        // Capture with tight quota and tiny 256-byte cap test
        let over_cap_seq = write_clipboard_text(&"X".repeat(400), false).expect("write long");
        let capped = capture_snapshot(64).expect("capped snapshot");
        assert!(capped.truncated_oversize);
        assert_eq!(capped.formats.len(), 0);

        // Capture valid snapshot with allowlisted "HTML Format" + unlisted custom format
        let unlisted_fmt = register_test_format("PanomUnlistedCustomFormat\0");
        let html_fmt = cf_html_format();
        let _ = write_clipboard_text_and_formats_for_test(
            "GERİ_DÖNÜŞ_TESTİ",
            &[(html_fmt, b"<b>GERI</b>\0"), (unlisted_fmt, b"skipme")],
        )
        .expect("seed 2");
        assert!(has_any_clipboard_data());
        let saved = capture_snapshot(1024 * 1024).expect("capture valid");
        assert!(saved.formats.iter().any(|b| b.format == html_fmt));
        assert!(!saved.formats.iter().any(|b| b.format == unlisted_fmt));

        // Write sensitive secret and confirm Win11 history & cloud opt-out formats are present
        let secret_seq = write_clipboard_text("Sifre!123456", true).expect("write secret");
        assert!(secret_seq >= over_cap_seq);
        assert!(has_registered_format(cf_exclude_monitor()));
        assert!(has_registered_format(cf_can_include_history()));
        assert!(has_registered_format(cf_can_upload_cloud()));

        assert_eq!(
            read_clipboard_text_full(1024),
            Some("Sifre!123456".to_owned())
        );

        // If sequence does NOT match, wipe MUST abort
        assert!(
            !clear_clipboard_if_seq_matches(Some(secret_seq.wrapping_add(1)))
                .expect("mismatch check")
        );
        // Matching sequence clears clipboard cleanly
        assert!(clear_clipboard_if_seq_matches(Some(secret_seq)).expect("matching wipe"));
        assert!(read_clipboard_text_preview(32).is_none());

        // Simulate user copying something new -> restore with stale seq MUST NOT overwrite user data
        let stale_seq = write_clipboard_text("TEMP_PASTE", false).expect("temp");
        let user_seq = write_clipboard_text("YENİ_KOPYA", false).expect("user copy");
        assert!(!restore_snapshot_if_seq_matches(&saved, stale_seq).expect("stale abort"));
        assert_eq!(
            read_clipboard_text_preview(64).map(|(p, _)| p),
            Some("YENİ_KOPYA".to_owned())
        );

        // With matching seq, restore brings back original saved text + allowlisted HTML Format
        assert!(restore_snapshot_if_seq_matches(&saved, user_seq).expect("restore match"));
        assert!(has_registered_format(html_fmt));
        assert!(!has_registered_format(unlisted_fmt));
        assert_eq!(
            read_clipboard_text_preview(64).map(|(p, _)| p),
            Some("GERİ_DÖNÜŞ_TESTİ".to_owned())
        );
    }
}
