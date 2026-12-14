use serde::{Deserialize, Serialize};

use crate::error::{PanomError, PanomResult};

const MAX_HTTP_BODY_BYTES: usize = 8 * 1024 * 1024;
const MAX_WS_FRAME_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct ParsedUrlParts {
    pub is_tls: bool,
    pub host: String,
    pub port: u16,
    pub path_and_query: String,
}

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub set_cookie: Option<String>,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredLanPeer {
    pub instance_name: String,
    pub host_name: String,
    pub ip_address: Option<String>,
    pub port: u16,
    pub endpoint_url: String,
}

#[derive(Default)]
pub struct WinHttpAbortSlot {
    aborted: std::sync::atomic::AtomicBool,
    handles: std::sync::Mutex<Vec<usize>>,
}

impl WinHttpAbortSlot {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn is_aborted(&self) -> bool {
        self.aborted.load(std::sync::atomic::Ordering::Acquire)
    }

    fn take_handle(&self, raw: usize) -> bool {
        if raw == 0 {
            return false;
        }
        let mut g = self
            .handles
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(pos) = g.iter().position(|x| *x == raw) {
            g.swap_remove(pos);
            true
        } else {
            false
        }
    }

    #[cfg(target_os = "windows")]
    #[allow(unsafe_code)]
    pub fn abort_all(&self) {
        self.aborted
            .store(true, std::sync::atomic::Ordering::Release);
        let pending = {
            let mut g = self
                .handles
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            std::mem::take(&mut *g)
        };
        for raw in pending {
            if raw != 0 {
                unsafe {
                    let _ = windows_sys::Win32::Networking::WinHttp::WinHttpCloseHandle(
                        raw as *mut std::ffi::c_void,
                    );
                }
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    pub fn abort_all(&self) {
        self.aborted
            .store(true, std::sync::atomic::Ordering::Release);
    }
}

pub fn parse_url_parts(raw: &str) -> PanomResult<ParsedUrlParts> {
    let trimmed = raw.trim();
    if trimmed.bytes().any(|b| b < 0x20 || b == 0x7F) {
        return Err(PanomError::Config(
            "URL kontrol karakteri içeremez".to_owned(),
        ));
    }
    let (is_tls, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("wss://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r)
    } else if let Some(r) = trimmed.strip_prefix("ws://") {
        (false, r)
    } else {
        return Err(PanomError::Config(format!(
            "Desteklenmeyen URL şeması: {trimmed}"
        )));
    };

    let rest_no_hash = rest.split_once('#').map_or(rest, |(a, _)| a);
    let (authority, path_and_query) = match rest_no_hash.find('/') {
        Some(idx) => (&rest_no_hash[..idx], &rest_no_hash[idx..]),
        None => (rest_no_hash, "/"),
    };
    if authority.is_empty() || authority.contains('@') {
        return Err(PanomError::Config(
            "URL yetki alanı geçersiz (boş veya kimlik bilgisi içeriyor)".to_owned(),
        ));
    }

    let (host, port) = if authority.starts_with('[') {
        if let Some(close_idx) = authority.find(']') {
            let h = &authority[1..close_idx];
            let after = &authority[close_idx + 1..];
            let p = if let Some(ps) = after.strip_prefix(':') {
                ps.parse::<u16>()
                    .map_err(|_| PanomError::Config("Geçersiz port numarası".to_owned()))?
            } else if is_tls {
                443
            } else {
                80
            };
            (h.to_owned(), p)
        } else {
            return Err(PanomError::Config("Geçersiz IPv6 URL sözdizimi".to_owned()));
        }
    } else if let Some((h, ps)) = authority.rsplit_once(':') {
        let p = ps
            .parse::<u16>()
            .map_err(|_| PanomError::Config("Geçersiz port numarası".to_owned()))?;
        (h.to_owned(), p)
    } else {
        (authority.to_owned(), if is_tls { 443 } else { 80 })
    };

    if host.is_empty() {
        return Err(PanomError::Config("URL ana bilgisayar adı boş".to_owned()));
    }

    Ok(ParsedUrlParts {
        is_tls,
        host,
        port,
        path_and_query: path_and_query.to_owned(),
    })
}

fn find_sse_separator(buf: &[u8]) -> Option<(usize, usize)> {
    let mut i = 0_usize;
    while i + 1 < buf.len() {
        if buf[i] == b'\n' && buf[i + 1] == b'\n' {
            return Some((i, 2));
        }
        if i + 3 < buf.len()
            && buf[i] == b'\r'
            && buf[i + 1] == b'\n'
            && buf[i + 2] == b'\r'
            && buf[i + 3] == b'\n'
        {
            return Some((i, 4));
        }
        i += 1;
    }
    None
}

#[must_use]
pub fn parse_sse_frame_lines(raw_block: &str) -> Option<(String, String)> {
    let mut event_name = "message".to_owned();
    let mut data_lines: Vec<&str> = Vec::new();
    for line in raw_block.lines() {
        let l = line.trim_end_matches('\r');
        if l.is_empty() || l.starts_with(':') {
            continue;
        }
        if let Some(ev) = l.strip_prefix("event:") {
            let trimmed = ev.trim();
            if !trimmed.is_empty() {
                trimmed.clone_into(&mut event_name);
            }
        } else if let Some(d) = l.strip_prefix("data:") {
            data_lines.push(d.strip_prefix(' ').unwrap_or(d));
        }
    }
    if data_lines.is_empty() {
        None
    } else {
        Some((event_name, data_lines.join("\n")))
    }
}

#[cfg(target_os = "windows")]
mod win_impl {
    use std::ffi::c_void;
    use std::sync::atomic::AtomicBool;
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Condvar, Mutex, mpsc};
    use std::time::Duration;

    use windows_sys::Win32::Foundation::DNS_REQUEST_PENDING;
    use windows_sys::Win32::NetworkManagement::Dns::{
        DNS_QUERY_REQUEST_VERSION1, DNS_RECORDW, DNS_SERVICE_BROWSE_REQUEST, DNS_SERVICE_CANCEL,
        DNS_SERVICE_INSTANCE, DNS_SERVICE_RESOLVE_REQUEST, DNS_TYPE_PTR, DNS_TYPE_SRV, DnsFree,
        DnsFreeRecordList, DnsServiceBrowse, DnsServiceBrowseCancel, DnsServiceFreeInstance,
        DnsServiceResolve, DnsServiceResolveCancel,
    };
    use windows_sys::Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE,
        WINHTTP_OPTION_UPGRADE_TO_WEB_SOCKET, WINHTTP_QUERY_CONTENT_TYPE, WINHTTP_QUERY_SET_COOKIE,
        WINHTTP_QUERY_STATUS_CODE, WINHTTP_WEB_SOCKET_CLOSE_BUFFER_TYPE,
        WINHTTP_WEB_SOCKET_SUCCESS_CLOSE_STATUS, WINHTTP_WEB_SOCKET_UTF8_FRAGMENT_BUFFER_TYPE,
        WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE, WinHttpCloseHandle, WinHttpConnect,
        WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders,
        WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
        WinHttpSetTimeouts, WinHttpWebSocketCompleteUpgrade, WinHttpWebSocketReceive,
        WinHttpWebSocketSend, WinHttpWebSocketShutdown,
    };

    use super::{
        DiscoveredLanPeer, HttpResponse, MAX_HTTP_BODY_BYTES, MAX_WS_FRAME_BYTES,
        WinHttpAbortSlot, find_sse_separator, parse_sse_frame_lines, parse_url_parts,
    };
    use crate::error::{PanomError, PanomResult};

    struct WinHttpHandle {
        ptr: *mut c_void,
        abort_slot: Option<Arc<WinHttpAbortSlot>>,
    }
    #[allow(unsafe_code)]
    unsafe impl Send for WinHttpHandle {}
    #[allow(unsafe_code)]
    unsafe impl Sync for WinHttpHandle {}

    impl WinHttpHandle {
        fn new(ptr: *mut c_void) -> Self {
            Self {
                ptr,
                abort_slot: None,
            }
        }

        #[allow(unsafe_code)]
        fn register_abort(&mut self, slot: &Arc<WinHttpAbortSlot>) {
            let raw = self.ptr as usize;
            if raw == 0 {
                return;
            }
            if slot.is_aborted() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.ptr);
                }
                self.ptr = std::ptr::null_mut();
                return;
            }
            slot.handles
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(raw);
            self.abort_slot = Some(Arc::clone(slot));
        }
    }

    impl Drop for WinHttpHandle {
        #[allow(unsafe_code)]
        fn drop(&mut self) {
            if self.ptr.is_null() {
                return;
            }
            let should_close = self
                .abort_slot
                .as_ref()
                .is_none_or(|s| s.take_handle(self.ptr as usize));
            if should_close {
                unsafe {
                    let _ = WinHttpCloseHandle(self.ptr);
                }
            }
        }
    }

    fn strip_crlf_nul(s: &str) -> String {
        s.chars()
            .filter(|&c| c != '\r' && c != '\n' && c != '\0')
            .collect()
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        let mut v: Vec<u16> = s.encode_utf16().collect();
        v.push(0);
        v
    }

    #[allow(unsafe_code)]
    fn query_header_string(hreq: *mut c_void, level: u32) -> Option<String> {
        let mut byte_len = 0_u32;
        let _ = unsafe {
            WinHttpQueryHeaders(
                hreq,
                level,
                std::ptr::null(),
                std::ptr::null_mut(),
                &raw mut byte_len,
                std::ptr::null_mut(),
            )
        };
        if byte_len == 0 || byte_len > 64 * 1024 {
            return None;
        }
        let u16_count = usize::try_from(byte_len).unwrap_or(0).div_ceil(2);
        let mut buf = vec![0_u16; u16_count];
        let mut actual_bytes = byte_len;
        let ok = unsafe {
            WinHttpQueryHeaders(
                hreq,
                level,
                std::ptr::null(),
                buf.as_mut_ptr().cast(),
                &raw mut actual_bytes,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return None;
        }
        let used = (usize::try_from(actual_bytes).unwrap_or(0) / 2).min(buf.len());
        let s = String::from_utf16_lossy(&buf[..used]);
        let trimmed = s.trim_matches('\0').trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        }
    }

    fn format_headers_block(headers: &[(&str, &str)]) -> Option<Vec<u16>> {
        if headers.is_empty() {
            return None;
        }
        let mut out = String::new();
        for (k, v) in headers {
            let ck = strip_crlf_nul(k);
            let cv = strip_crlf_nul(v);
            if ck.is_empty() {
                continue;
            }
            out.push_str(&ck);
            out.push_str(": ");
            out.push_str(&cv);
            out.push_str("\r\n");
        }
        if out.is_empty() {
            None
        } else {
            Some(to_wide_null(&out))
        }
    }

    #[allow(unsafe_code)]
    fn shared_http_session() -> PanomResult<*mut c_void> {
        static SESSION: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
        let raw = *SESSION.get_or_init(|| {
            let agent = to_wide_null("PanomWindows/1.0");
            let ptr = unsafe {
                WinHttpOpen(
                    agent.as_ptr(),
                    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                    std::ptr::null(),
                    std::ptr::null(),
                    0,
                )
            };
            ptr as usize
        });
        if raw == 0 {
            return Err(PanomError::Sync(
                "WinHttpOpen paylaşılan oturum açılamadı".to_owned(),
            ));
        }
        Ok(raw as *mut c_void)
    }

    #[allow(unsafe_code, clippy::too_many_lines)]
    pub fn http_request(
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<&[u8]>,
        timeout_ms: i32,
    ) -> PanomResult<HttpResponse> {
        let parts = parse_url_parts(url)?;
        let h_session_ptr = shared_http_session()?;
        let to = timeout_ms.clamp(1_000, 60_000);
        let host_w = to_wide_null(&parts.host);
        let h_connect = WinHttpHandle::new(unsafe {
            WinHttpConnect(h_session_ptr, host_w.as_ptr(), parts.port, 0)
        });
        if h_connect.ptr.is_null() {
            return Err(PanomError::Sync(format!(
                "WinHttpConnect başarısız ({}:{}): {}",
                parts.host,
                parts.port,
                std::io::Error::last_os_error()
            )));
        }

        let verb_w = to_wide_null(method);
        let path_w = to_wide_null(&parts.path_and_query);
        let flags = if parts.is_tls { WINHTTP_FLAG_SECURE } else { 0 };
        let h_req = WinHttpHandle::new(unsafe {
            WinHttpOpenRequest(
                h_connect.ptr,
                verb_w.as_ptr(),
                path_w.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                flags,
            )
        });
        if h_req.ptr.is_null() {
            return Err(PanomError::Sync(format!(
                "WinHttpOpenRequest başarısız: {}",
                std::io::Error::last_os_error()
            )));
        }
        unsafe {
            let _ = WinHttpSetTimeouts(h_req.ptr, to, to, to, to);
        }

        let hdr_w = format_headers_block(headers);
        let (hdr_ptr, hdr_len) = hdr_w.as_ref().map_or((std::ptr::null(), 0_u32), |w| {
            (
                w.as_ptr(),
                u32::try_from(w.len().saturating_sub(1)).unwrap_or(0),
            )
        });
        let (opt_ptr, opt_len) = body.map_or((std::ptr::null(), 0_u32), |b| {
            (
                if b.is_empty() {
                    std::ptr::null()
                } else {
                    b.as_ptr().cast()
                },
                u32::try_from(b.len()).unwrap_or(0),
            )
        });

        let ok_send = unsafe {
            WinHttpSendRequest(h_req.ptr, hdr_ptr, hdr_len, opt_ptr, opt_len, opt_len, 0)
        };
        if ok_send == 0 {
            return Err(PanomError::Sync(format!(
                "HTTP isteği gönderilemedi ({}): {}",
                parts.host,
                std::io::Error::last_os_error()
            )));
        }
        let ok_recv = unsafe { WinHttpReceiveResponse(h_req.ptr, std::ptr::null_mut()) };
        if ok_recv == 0 {
            return Err(PanomError::Sync(format!(
                "HTTP yanıtı alınamadı: {}",
                std::io::Error::last_os_error()
            )));
        }

        let status = query_header_string(h_req.ptr, WINHTTP_QUERY_STATUS_CODE)
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(0);
        let set_cookie = query_header_string(h_req.ptr, WINHTTP_QUERY_SET_COOKIE);
        let content_type = query_header_string(h_req.ptr, WINHTTP_QUERY_CONTENT_TYPE);

        let mut out_body = Vec::new();
        loop {
            let mut avail = 0_u32;
            let ok_avail = unsafe { WinHttpQueryDataAvailable(h_req.ptr, &raw mut avail) };
            if ok_avail == 0 {
                return Err(PanomError::Sync(format!(
                    "HTTP yanıt boyutu okunamadı: {}",
                    std::io::Error::last_os_error()
                )));
            }
            if avail == 0 {
                break;
            }
            let chunk_cap = usize::try_from(avail).unwrap_or(0).min(64 * 1024);
            if out_body.len().saturating_add(chunk_cap) > MAX_HTTP_BODY_BYTES {
                return Err(PanomError::Sync(
                    "HTTP yanıt gövdesi 8 MB güvenlik sınırını aştı".to_owned(),
                ));
            }
            let mut buf = vec![0_u8; chunk_cap];
            let mut read = 0_u32;
            let ok_read = unsafe {
                WinHttpReadData(
                    h_req.ptr,
                    buf.as_mut_ptr().cast(),
                    u32::try_from(buf.len()).unwrap_or(0),
                    &raw mut read,
                )
            };
            if ok_read == 0 {
                return Err(PanomError::Sync(format!(
                    "HTTP gövde okuma hatası: {}",
                    std::io::Error::last_os_error()
                )));
            }
            if read == 0 {
                break;
            }
            let n = usize::try_from(read).unwrap_or(0).min(buf.len());
            out_body.extend_from_slice(&buf[..n]);
        }

        Ok(HttpResponse {
            status,
            set_cookie,
            content_type,
            body: out_body,
        })
    }

    #[allow(unsafe_code, clippy::too_many_lines)]
    pub fn stream_sse<F>(
        url: &str,
        headers: &[(&str, &str)],
        stop_flag: &Arc<AtomicBool>,
        abort_slot: Option<&Arc<WinHttpAbortSlot>>,
        mut on_event: F,
    ) -> PanomResult<()>
    where
        F: FnMut(&str, &str),
    {
        let parts = parse_url_parts(url)?;
        let agent = to_wide_null("PanomWindows-SSE/1.0");
        let mut h_session = WinHttpHandle::new(unsafe {
            WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                std::ptr::null(),
                std::ptr::null(),
                0,
            )
        });
        if h_session.ptr.is_null() {
            return Err(PanomError::Sync("SSE WinHttpOpen başarısız".to_owned()));
        }
        if let Some(slot) = abort_slot {
            h_session.register_abort(slot);
        }
        unsafe {
            let _ = WinHttpSetTimeouts(h_session.ptr, 5_000, 5_000, 5_000, 45_000);
        }
        let host_w = to_wide_null(&parts.host);
        let mut h_connect = WinHttpHandle::new(unsafe {
            WinHttpConnect(h_session.ptr, host_w.as_ptr(), parts.port, 0)
        });
        if h_connect.ptr.is_null() {
            return Err(PanomError::Sync("SSE bağlantı kurulamadı".to_owned()));
        }
        if let Some(slot) = abort_slot {
            h_connect.register_abort(slot);
        }
        let verb_w = to_wide_null("GET");
        let path_w = to_wide_null(&parts.path_and_query);
        let flags = if parts.is_tls { WINHTTP_FLAG_SECURE } else { 0 };
        let mut h_req = WinHttpHandle::new(unsafe {
            WinHttpOpenRequest(
                h_connect.ptr,
                verb_w.as_ptr(),
                path_w.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                flags,
            )
        });
        if h_req.ptr.is_null() {
            return Err(PanomError::Sync("SSE istek açılamadı".to_owned()));
        }
        if let Some(slot) = abort_slot {
            h_req.register_abort(slot);
        }
        let hdr_w = format_headers_block(headers);
        let (hdr_ptr, hdr_len) = hdr_w.as_ref().map_or((std::ptr::null(), 0_u32), |w| {
            (
                w.as_ptr(),
                u32::try_from(w.len().saturating_sub(1)).unwrap_or(0),
            )
        });
        let ok_send =
            unsafe { WinHttpSendRequest(h_req.ptr, hdr_ptr, hdr_len, std::ptr::null(), 0, 0, 0) };
        if ok_send == 0
            || unsafe { WinHttpReceiveResponse(h_req.ptr, std::ptr::null_mut()) } == 0
        {
            return Err(PanomError::Sync(
                "SSE akış yanıtı başlatılamadı".to_owned(),
            ));
        }

        let status = query_header_string(h_req.ptr, WINHTTP_QUERY_STATUS_CODE)
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(0);
        if status >= 400 {
            return Err(PanomError::Sync(format!("SSE HTTP {status}")));
        }

        let mut raw_acc: Vec<u8> = Vec::new();
        let mut buf = [0_u8; 8192];
        while !stop_flag.load(Ordering::Acquire) {
            if abort_slot.is_some_and(|s| s.is_aborted()) {
                break;
            }
            let mut read = 0_u32;
            let ok = unsafe {
                WinHttpReadData(
                    h_req.ptr,
                    buf.as_mut_ptr().cast(),
                    u32::try_from(buf.len()).unwrap_or(8192),
                    &raw mut read,
                )
            };
            if ok == 0 {
                if stop_flag.load(Ordering::Acquire)
                    || abort_slot.is_some_and(|s| s.is_aborted())
                {
                    break;
                }
                return Err(PanomError::Sync(format!(
                    "SSE okuma hatası: {}",
                    std::io::Error::last_os_error()
                )));
            }
            if read == 0 {
                break;
            }
            let n = usize::try_from(read).unwrap_or(0).min(buf.len());
            raw_acc.extend_from_slice(&buf[..n]);
            if raw_acc.len() > MAX_HTTP_BODY_BYTES {
                return Err(PanomError::Sync("SSE arabellek taşması".to_owned()));
            }
            while let Some((sep_pos, sep_len)) = find_sse_separator(&raw_acc) {
                let block_bytes = &raw_acc[..sep_pos];
                let block_str = String::from_utf8_lossy(block_bytes).replace("\r\n", "\n");
                if let Some((ev, data)) = parse_sse_frame_lines(&block_str) {
                    on_event(&ev, &data);
                }
                raw_acc.drain(..sep_pos + sep_len);
            }
        }
        Ok(())
    }

    pub struct NativeWebSocket {
        _session: WinHttpHandle,
        _connect: WinHttpHandle,
        ws_handle: WinHttpHandle,
        abort_slot: Option<Arc<WinHttpAbortSlot>>,
        send_lock: Mutex<()>,
    }

    impl NativeWebSocket {
        #[allow(unsafe_code)]
        pub fn connect(url: &str, timeout_ms: i32) -> PanomResult<Self> {
            Self::connect_with_abort(url, timeout_ms, None)
        }

        #[allow(unsafe_code)]
        pub fn connect_with_abort(
            url: &str,
            timeout_ms: i32,
            abort_slot: Option<&Arc<WinHttpAbortSlot>>,
        ) -> PanomResult<Self> {
            let parts = parse_url_parts(url)?;
            let agent = to_wide_null("PanomWindows-WS/1.0");
            let mut session = WinHttpHandle::new(unsafe {
                WinHttpOpen(
                    agent.as_ptr(),
                    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                    std::ptr::null(),
                    std::ptr::null(),
                    0,
                )
            });
            if session.ptr.is_null() {
                return Err(PanomError::Sync("WS WinHttpOpen başarısız".to_owned()));
            }
            if let Some(slot) = abort_slot {
                session.register_abort(slot);
            }
            let to = timeout_ms.clamp(2_000, 60_000);
            unsafe {
                let _ = WinHttpSetTimeouts(session.ptr, to, to, to, 70_000);
            }
            let host_w = to_wide_null(&parts.host);
            let mut connect = WinHttpHandle::new(unsafe {
                WinHttpConnect(session.ptr, host_w.as_ptr(), parts.port, 0)
            });
            if connect.ptr.is_null() {
                return Err(PanomError::Sync("WS bağlantı kurulamadı".to_owned()));
            }
            if let Some(slot) = abort_slot {
                connect.register_abort(slot);
            }
            let verb_w = to_wide_null("GET");
            let path_w = to_wide_null(&parts.path_and_query);
            let flags = if parts.is_tls { WINHTTP_FLAG_SECURE } else { 0 };
            let mut req = WinHttpHandle::new(unsafe {
                WinHttpOpenRequest(
                    connect.ptr,
                    verb_w.as_ptr(),
                    path_w.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                    flags,
                )
            });
            if req.ptr.is_null() {
                return Err(PanomError::Sync("WS istek oluşturulamadı".to_owned()));
            }
            if let Some(slot) = abort_slot {
                req.register_abort(slot);
            }
            let ok_opt = unsafe {
                WinHttpSetOption(
                    req.ptr.cast_const(),
                    WINHTTP_OPTION_UPGRADE_TO_WEB_SOCKET,
                    std::ptr::null(),
                    0,
                )
            };
            if ok_opt == 0 {
                return Err(PanomError::Sync(
                    "WS yükseltme seçeneği reddedildi".to_owned(),
                ));
            }
            if unsafe { WinHttpSendRequest(req.ptr, std::ptr::null(), 0, std::ptr::null(), 0, 0, 0) }
                == 0
                || unsafe { WinHttpReceiveResponse(req.ptr, std::ptr::null_mut()) } == 0
            {
                return Err(PanomError::Sync(format!(
                    "WS el sıkışması başarısız: {}",
                    std::io::Error::last_os_error()
                )));
            }
            let ws_ptr = unsafe { WinHttpWebSocketCompleteUpgrade(req.ptr.cast_const(), 0) };
            if ws_ptr.is_null() {
                return Err(PanomError::Sync(format!(
                    "WS WebSocketCompleteUpgrade başarısız: {}",
                    std::io::Error::last_os_error()
                )));
            }
            let mut ws_handle = WinHttpHandle::new(ws_ptr);
            if let Some(slot) = abort_slot {
                ws_handle.register_abort(slot);
            }
            Ok(Self {
                _session: session,
                _connect: connect,
                ws_handle,
                abort_slot: abort_slot.cloned(),
                send_lock: Mutex::new(()),
            })
        }

        fn is_handle_closed_or_aborted(&self) -> bool {
            self.ws_handle.ptr.is_null()
                || self
                    .abort_slot
                    .as_ref()
                    .is_some_and(|s| s.is_aborted())
        }

        #[allow(unsafe_code)]
        pub fn send_text(&self, msg: &str) -> PanomResult<()> {
            let _guard = self
                .send_lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if self.is_handle_closed_or_aborted() {
                return Err(PanomError::Sync("WS kapalı".to_owned()));
            }
            let rc = unsafe {
                WinHttpWebSocketSend(
                    self.ws_handle.ptr.cast_const(),
                    WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE,
                    msg.as_ptr().cast(),
                    u32::try_from(msg.len()).unwrap_or(0),
                )
            };
            if rc != 0 {
                return Err(PanomError::Sync(format!("WS gönderim hatası ({rc})")));
            }
            Ok(())
        }

        #[allow(unsafe_code)]
        pub fn recv_text(&self) -> PanomResult<Option<String>> {
            let mut full = Vec::new();
            let mut chunk = [0_u8; 8192];
            loop {
                if self.is_handle_closed_or_aborted() {
                    return Ok(None);
                }
                let mut bytes_read = 0_u32;
                let mut buf_type = 0_i32;
                let rc = unsafe {
                    WinHttpWebSocketReceive(
                        self.ws_handle.ptr.cast_const(),
                        chunk.as_mut_ptr().cast(),
                        u32::try_from(chunk.len()).unwrap_or(8192),
                        &raw mut bytes_read,
                        &raw mut buf_type,
                    )
                };
                if rc != 0 {
                    return Err(PanomError::Sync(format!("WS okuma hatası ({rc})")));
                }
                if buf_type == WINHTTP_WEB_SOCKET_CLOSE_BUFFER_TYPE {
                    return Ok(None);
                }
                let n = usize::try_from(bytes_read).unwrap_or(0).min(chunk.len());
                if full.len().saturating_add(n) > MAX_WS_FRAME_BYTES {
                    return Err(PanomError::Sync(
                        "WS çerçeve boyutu sınırı aşıldı".to_owned(),
                    ));
                }
                full.extend_from_slice(&chunk[..n]);
                if buf_type != WINHTTP_WEB_SOCKET_UTF8_FRAGMENT_BUFFER_TYPE {
                    break;
                }
            }
            let s = String::from_utf8(full)
                .map_err(|e| PanomError::Sync(format!("WS UTF-8 hatası: {e}")))?;
            Ok(Some(s))
        }

        #[allow(unsafe_code)]
        pub fn close(&self) {
            let _guard = self
                .send_lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if self.is_handle_closed_or_aborted() {
                return;
            }
            let status = u16::try_from(WINHTTP_WEB_SOCKET_SUCCESS_CLOSE_STATUS).unwrap_or(1000);
            unsafe {
                let _ = WinHttpWebSocketShutdown(
                    self.ws_handle.ptr.cast_const(),
                    status,
                    std::ptr::null(),
                    0,
                );
            }
        }
    }

    struct MdnsBrowseCtx {
        tx: Mutex<Option<mpsc::Sender<DiscoveredLanPeer>>>,
        default_port: u16,
        require_panom_filter: bool,
        cancel_done: Mutex<bool>,
        cancel_cv: Condvar,
    }

    struct MdnsResolveCtx {
        tx: Mutex<Option<mpsc::Sender<DiscoveredLanPeer>>>,
        default_port: u16,
        done: Mutex<bool>,
        cv: Condvar,
    }

    #[allow(unsafe_code)]
    fn read_wide_bounded(p: *const u16) -> String {
        if p.is_null() {
            return String::new();
        }
        let mut len = 0_usize;
        while unsafe { *p.add(len) } != 0 && len < 256 {
            len += 1;
        }
        let slice = unsafe { std::slice::from_raw_parts(p, len) };
        String::from_utf16_lossy(slice)
    }

    #[allow(unsafe_code)]
    unsafe extern "system" fn dns_resolve_cb(
        status: u32,
        ctx: *const c_void,
        pinstance: *const DNS_SERVICE_INSTANCE,
    ) {
        if !ctx.is_null() {
            let arc_ctx = unsafe { Arc::from_raw(ctx.cast::<MdnsResolveCtx>()) };
            if status == 0 && !pinstance.is_null() {
                let inst = unsafe { &*pinstance };
                let inst_name = read_wide_bounded(inst.pszInstanceName);
                let host_name = read_wide_bounded(inst.pszHostName);
                let port = if inst.wPort != 0 {
                    inst.wPort
                } else {
                    arc_ctx.default_port
                };
                let ip4 = if inst.ip4Address.is_null() {
                    None
                } else {
                    let raw = unsafe { *inst.ip4Address };
                    let b = raw.to_le_bytes();
                    Some(format!("{}.{}.{}.{}", b[0], b[1], b[2], b[3]))
                };
                let addr = ip4
                    .clone()
                    .unwrap_or_else(|| host_name.trim_end_matches('.').to_owned());
                if !addr.is_empty()
                    && let Ok(g) = arc_ctx.tx.lock()
                    && let Some(ref tx) = *g
                {
                    let _ = tx.send(DiscoveredLanPeer {
                        instance_name: if inst_name.is_empty() {
                            "Android Panom".to_owned()
                        } else {
                            inst_name
                        },
                        host_name,
                        ip_address: ip4,
                        port,
                        endpoint_url: format!("http://{addr}:{port}"),
                    });
                }
            }
            if !pinstance.is_null() {
                unsafe {
                    DnsServiceFreeInstance(pinstance);
                }
            }
            if let Ok(mut d) = arc_ctx.done.lock() {
                *d = true;
                arc_ctx.cv.notify_all();
            }
            drop(arc_ctx);
        }
    }

    #[allow(unsafe_code)]
    fn trigger_mdns_resolve(
        instance_full_name: &str,
        default_port: u16,
        tx: &mpsc::Sender<DiscoveredLanPeer>,
    ) {
        let mut query_w = to_wide_null(instance_full_name);
        let rctx = Arc::new(MdnsResolveCtx {
            tx: Mutex::new(Some(tx.clone())),
            default_port,
            done: Mutex::new(false),
            cv: Condvar::new(),
        });
        let raw_ctx = Arc::into_raw(Arc::clone(&rctx));
        let req = DNS_SERVICE_RESOLVE_REQUEST {
            Version: DNS_QUERY_REQUEST_VERSION1,
            InterfaceIndex: 0,
            QueryName: query_w.as_mut_ptr(),
            pResolveCompletionCallback: Some(dns_resolve_cb),
            pQueryContext: raw_ctx.cast::<c_void>().cast_mut(),
        };
        let mut cancel = DNS_SERVICE_CANCEL::default();
        let st = unsafe { DnsServiceResolve(&raw const req, &raw mut cancel) };
        if st == DNS_REQUEST_PENDING {
            if let Ok(done_g) = rctx.done.lock() {
                let _ = rctx
                    .cv
                    .wait_timeout_while(done_g, Duration::from_millis(220), |d| !*d);
            }
            if let Ok(mut g) = rctx.tx.lock() {
                let _ = g.take();
            }
            let _ = unsafe { DnsServiceResolveCancel(&raw const cancel) };
        } else {
            unsafe {
                drop(Arc::from_raw(raw_ctx));
            }
        }
    }

    #[allow(unsafe_code)]
    unsafe extern "system" fn dns_browse_cb(
        status: u32,
        ctx: *const c_void,
        first_rec: *const DNS_RECORDW,
    ) {
        if ctx.is_null() {
            if !first_rec.is_null() {
                unsafe {
                    DnsFree(first_rec.cast(), DnsFreeRecordList);
                }
            }
            return;
        }
        let bctx = unsafe { &*ctx.cast::<MdnsBrowseCtx>() };
        if status == 0 && !first_rec.is_null() {
            let mut inst_name = String::new();
            let mut host_name = String::new();
            let mut port = bctx.default_port;
            let mut ip4 = None;

            let mut cur = first_rec;
            let mut steps = 0_usize;
            while !cur.is_null() && steps < 64 {
                steps += 1;
                let rec = unsafe { &*cur };
                match rec.wType {
                    DNS_TYPE_PTR => {
                        let ptr_host = read_wide_bounded(unsafe { rec.Data.PTR.pNameHost });
                        if inst_name.is_empty() && !ptr_host.is_empty() {
                            inst_name = ptr_host;
                        }
                    }
                    DNS_TYPE_SRV => {
                        let target = read_wide_bounded(unsafe { rec.Data.SRV.pNameTarget });
                        if !target.is_empty() {
                            host_name = target;
                        }
                        let srv_port = unsafe { rec.Data.SRV.wPort };
                        if srv_port != 0 {
                            port = srv_port;
                        }
                    }
                    1 => {
                        let raw = unsafe { rec.Data.A.IpAddress };
                        let b = raw.to_le_bytes();
                        ip4 = Some(format!("{}.{}.{}.{}", b[0], b[1], b[2], b[3]));
                    }
                    _ => {}
                }
                cur = rec.pNext.cast_const();
            }

            let lower_inst = inst_name.to_ascii_lowercase();
            let matches_filter = !bctx.require_panom_filter
                || lower_inst.contains("panom")
                || lower_inst.contains("clipboard");

            if matches_filter {
                let addr = ip4
                    .clone()
                    .unwrap_or_else(|| host_name.trim_end_matches('.').to_owned());
                if !addr.is_empty() {
                    if let Ok(g) = bctx.tx.lock()
                        && let Some(ref tx) = *g
                    {
                        let _ = tx.send(DiscoveredLanPeer {
                            instance_name: if inst_name.is_empty() {
                                "Android Panom".to_owned()
                            } else {
                                inst_name
                            },
                            host_name,
                            ip_address: ip4,
                            port,
                            endpoint_url: format!("http://{addr}:{port}"),
                        });
                    }
                } else if !inst_name.is_empty()
                    && let Ok(g) = bctx.tx.lock()
                    && let Some(tx) = g.clone()
                {
                    let inst_c = inst_name;
                    let dport = bctx.default_port;
                    std::thread::spawn(move || trigger_mdns_resolve(&inst_c, dport, &tx));
                }
            }
        }
        if !first_rec.is_null() {
            unsafe {
                DnsFree(first_rec.cast(), DnsFreeRecordList);
            }
        }
        if status == 1223
            && let Ok(mut done) = bctx.cancel_done.lock()
        {
            *done = true;
            bctx.cancel_cv.notify_all();
        }
    }

    #[allow(unsafe_code)]
    fn browse_single_service(
        service_query: &str,
        default_port: u16,
        require_panom_filter: bool,
        timeout_ms: u64,
        out: &mut Vec<DiscoveredLanPeer>,
    ) {
        let (tx, rx) = mpsc::channel::<DiscoveredLanPeer>();
        let ctx = Arc::new(MdnsBrowseCtx {
            tx: Mutex::new(Some(tx)),
            default_port,
            require_panom_filter,
            cancel_done: Mutex::new(false),
            cancel_cv: Condvar::new(),
        });
        let raw_ctx = Arc::into_raw(Arc::clone(&ctx));
        let query_w = to_wide_null(service_query);
        let mut req = DNS_SERVICE_BROWSE_REQUEST {
            Version: DNS_QUERY_REQUEST_VERSION1,
            InterfaceIndex: 0,
            QueryName: query_w.as_ptr(),
            ..Default::default()
        };
        req.Anonymous.pBrowseCallback = Some(dns_browse_cb);
        req.pQueryContext = raw_ctx.cast::<c_void>().cast_mut();

        let mut cancel = DNS_SERVICE_CANCEL::default();
        let st = unsafe { DnsServiceBrowse(&raw const req, &raw mut cancel) };
        if st == DNS_REQUEST_PENDING {
            let deadline =
                std::time::Instant::now() + Duration::from_millis(timeout_ms.clamp(200, 1_500));
            while std::time::Instant::now() < deadline {
                if let Ok(p) = rx.recv_timeout(Duration::from_millis(70))
                    && !out
                        .iter()
                        .any(|x: &DiscoveredLanPeer| x.endpoint_url == p.endpoint_url)
                {
                    out.push(p);
                }
            }
            if let Ok(mut g) = ctx.tx.lock() {
                *g = None;
            }
            let cancel_rc = unsafe { DnsServiceBrowseCancel(&raw const cancel) };
            let mut canceled_cleanly = cancel_rc != 0;
            if cancel_rc == 0
                && let Ok(done_g) = ctx.cancel_done.lock()
            {
                let (res_g, _) = ctx
                    .cancel_cv
                    .wait_timeout_while(done_g, Duration::from_millis(250), |d| !*d)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                canceled_cleanly = *res_g;
            }
            if canceled_cleanly {
                unsafe {
                    drop(Arc::from_raw(raw_ctx));
                }
            }
        } else {
            unsafe {
                drop(Arc::from_raw(raw_ctx));
            }
        }
    }

    #[must_use]
    pub fn discover_lan_peers_mdns(timeout_ms: u64) -> Vec<DiscoveredLanPeer> {
        let mut found = Vec::new();
        let per_service = (timeout_ms / 2).clamp(250, 900);
        browse_single_service("_http._tcp.local", 8443, true, per_service, &mut found);
        browse_single_service(
            "_clipboard-sync._tcp.local",
            8765,
            false,
            per_service,
            &mut found,
        );
        found
    }
}

#[cfg(not(target_os = "windows"))]
mod win_impl {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use super::{DiscoveredLanPeer, HttpResponse, WinHttpAbortSlot};
    use crate::error::{PanomError, PanomResult};

    pub fn http_request(
        _method: &str,
        _url: &str,
        _headers: &[(&str, &str)],
        _body: Option<&[u8]>,
        _timeout_ms: i32,
    ) -> PanomResult<HttpResponse> {
        Err(PanomError::Sync("Yalnız Windows WinHTTP desteklenir".to_owned()))
    }

    pub fn stream_sse<F>(
        _url: &str,
        _headers: &[(&str, &str)],
        _stop_flag: &Arc<AtomicBool>,
        _abort_slot: Option<&Arc<WinHttpAbortSlot>>,
        _on_event: F,
    ) -> PanomResult<()>
    where
        F: FnMut(&str, &str),
    {
        Err(PanomError::Sync("Yalnız Windows WinHTTP desteklenir".to_owned()))
    }

    pub struct NativeWebSocket;
    impl NativeWebSocket {
        pub fn connect(_url: &str, _timeout_ms: i32) -> PanomResult<Self> {
            Err(PanomError::Sync(
                "Yalnız Windows WinHTTP WebSocket desteklenir".to_owned(),
            ))
        }
        pub fn connect_with_abort(
            _url: &str,
            _timeout_ms: i32,
            _abort_slot: Option<&Arc<WinHttpAbortSlot>>,
        ) -> PanomResult<Self> {
            Err(PanomError::Sync(
                "Yalnız Windows WinHTTP WebSocket desteklenir".to_owned(),
            ))
        }
        pub fn send_text(&self, _msg: &str) -> PanomResult<()> {
            Ok(())
        }
        pub fn recv_text(&self) -> PanomResult<Option<String>> {
            Ok(None)
        }
        pub fn close(&self) {}
    }

    pub fn discover_lan_peers_mdns(_timeout_ms: u64) -> Vec<DiscoveredLanPeer> {
        Vec::new()
    }
}

pub use win_impl::{NativeWebSocket, discover_lan_peers_mdns, http_request, stream_sse};

/// Helper extracting `lan_sid=...` cookie value from a `WinHTTP` `Set-Cookie` header.
#[must_use]
pub fn extract_lan_sid_cookie(set_cookie_header: Option<&str>) -> Option<String> {
    let raw = set_cookie_header?;
    for part in raw.split(';') {
        let trimmed = part.trim();
        if let Some(val) = trimmed.strip_prefix("lan_sid=") {
            let clean: String = val
                .trim()
                .chars()
                .filter(|&c| !c.is_control() && c != ';' && c != ',')
                .collect();
            if !clean.is_empty() {
                return Some(clean);
            }
        }
    }
    None
}
