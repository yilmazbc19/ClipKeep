use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::time::Instant;

use zeroize::Zeroizing;

use crate::clipboard_monitor::classifier::is_incognito_browser_window;

const CHROMIUM_PROCESSES: &[&str] = &[
    "chrome.exe",
    "msedge.exe",
    "brave.exe",
    "opera.exe",
    "vivaldi.exe",
    "arc.exe",
    "chromium.exe",
    "thorium.exe",
];

const GECKO_PROCESSES: &[&str] = &[
    "firefox.exe",
    "zen.exe",
    "floorp.exe",
    "librewolf.exe",
    "waterfox.exe",
];

const MULTI_LABEL_PUBLIC_SUFFIXES: &[&str] = &[
    "com.tr", "gov.tr", "edu.tr", "org.tr", "net.tr", "gen.tr", "bel.tr", "k12.tr", "av.tr",
    "dr.tr", "co.uk", "org.uk", "ac.uk", "com.au", "net.au", "org.au", "co.jp", "ne.jp",
    "co.in", "com.br", "com.mx", "co.za", "co.nz", "co.kr", "com.sg", "com.hk", "com.tw",
    "com.cn", "com.ua", "com.pl", "com.ar", "co.id", "co.il", "co.th",
];

#[must_use]
pub fn is_gecko_browser(proc_name: Option<&str>) -> bool {
    let Some(name) = proc_name else {
        return false;
    };
    let lower = name.trim().to_ascii_lowercase();
    GECKO_PROCESSES.iter().any(|b| *b == lower)
}

#[must_use]
pub fn is_browser_process(proc_name: Option<&str>) -> bool {
    let Some(name) = proc_name else {
        return false;
    };
    let lower = name.trim().to_ascii_lowercase();
    CHROMIUM_PROCESSES.iter().any(|b| *b == lower) || GECKO_PROCESSES.iter().any(|b| *b == lower)
}

/// Checks whether `phrase` matches `haystack` starting at a non-alphanumeric left word boundary,
/// allowing Turkish agglutinative suffixes on longer stems when `require_right_boundary` is `false`
/// (e.g. `"adres"` matches `"adresiniz"` while preventing `"curl"` -> `"url"` or `"gibi"` -> `"gib"`).
#[must_use]
pub(crate) fn contains_word_match(
    haystack: &str,
    phrase: &str,
    require_right_boundary: bool,
) -> bool {
    if phrase.is_empty() || haystack.len() < phrase.len() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let p_len = phrase.len();
    let mut start = 0_usize;
    while let Some(rel) = haystack[start..].find(phrase) {
        let abs = start + rel;
        let left_ok = abs == 0
            || haystack[..abs]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_alphanumeric());
        let right_idx = abs + p_len;
        let right_ok = !require_right_boundary
            || right_idx >= bytes.len()
            || haystack[right_idx..]
                .chars()
                .next()
                .is_none_or(|c| !c.is_alphanumeric());
        if left_ok && right_ok {
            return true;
        }
        start = abs + 1;
        while start < bytes.len() && !haystack.is_char_boundary(start) {
            start += 1;
        }
    }
    false
}

#[must_use]
pub(crate) fn contains_word_phrase(haystack: &str, phrase: &str) -> bool {
    contains_word_match(haystack, phrase, true)
}

/// Reduces a normalized host (e.g. `sube.garantibbva.com.tr`) to its `eTLD+1` registrable root
/// (`garantibbva.com.tr`), supporting common Turkish and global multi-label suffixes with zero crates.
#[must_use]
pub fn to_registrable_domain(host: &str) -> String {
    let clean = host.trim().trim_start_matches("www.").to_ascii_lowercase();
    let parts: Vec<&str> = clean.split('.').filter(|s| !s.is_empty()).collect();
    if parts.len() <= 2 {
        return clean;
    }
    let tail2 = format!("{}.{}", parts[parts.len() - 2], parts[parts.len() - 1]);
    if MULTI_LABEL_PUBLIC_SUFFIXES.contains(&tail2.as_str()) {
        if parts.len() >= 3 {
            return format!(
                "{}.{}.{}",
                parts[parts.len() - 3],
                parts[parts.len() - 2],
                parts[parts.len() - 1]
            );
        }
        return clean;
    }
    tail2
}

/// Extracts ONLY the normalized host (e.g. `sube.garantibbva.com.tr` or `github.com`) from a raw URL,
/// scrubbing query parameters, tokens, and paths immediately via `Zeroizing`.
#[must_use]
pub fn extract_registrable_host(raw_url: &str) -> Option<String> {
    let scrubbed_in = Zeroizing::new(raw_url.trim().to_owned());
    if scrubbed_in.is_empty() || scrubbed_in.len() > 2048 {
        return None;
    }
    let lower = Zeroizing::new(scrubbed_in.to_ascii_lowercase());
    let after_scheme = if let Some(idx) = lower.find("://") {
        let scheme = &lower[..idx];
        if matches!(
            scheme,
            "about" | "chrome" | "edge" | "file" | "data" | "javascript" | "moz-extension"
        ) {
            return None;
        }
        &lower[idx + 3..]
    } else {
        lower.as_str()
    };

    let authority_end = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..authority_end];
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, right)| right);
    let host = if host_port.starts_with('[') {
        return None;
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    let clean = host.strip_prefix("www.").unwrap_or(host).trim();
    if clean.len() < 4 || !clean.contains('.') || clean.contains(' ') {
        return None;
    }
    if clean
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        let parts: Vec<&str> = clean.split('.').collect();
        if let Some(tld) = parts.last()
            && tld.len() >= 2
            && tld.chars().all(|c| c.is_ascii_alphabetic())
            && !parts.iter().any(|p| p.is_empty())
        {
            return Some(clean.to_owned());
        }
    }
    None
}

/// Layer-1 (`< 0.05 ms`) browser/desktop domain inference purely from window title + process name.
/// Returns `None` on Incognito/InPrivate/Private windows (`F7-A03`).
#[must_use]
pub fn infer_domain_from_window_title(
    window_title: Option<&str>,
    process_name: Option<&str>,
) -> Option<String> {
    if is_incognito_browser_window(process_name, window_title) {
        return None;
    }

    if let Some(proc_n) = process_name {
        let p = proc_n.trim().to_ascii_lowercase();
        if p == "whatsapp.exe" {
            return Some("web.whatsapp.com".to_owned());
        }
        if p == "telegram.exe" {
            return Some("web.telegram.org".to_owned());
        }
        if !p.is_empty() && !is_browser_process(Some(&p)) {
            return None;
        }
    }

    let title = window_title.map(str::trim).filter(|s| !s.is_empty())?;

    // 1. Explicit domain token inside browser window title (e.g. "app.trendyol.com - Chrome")
    for raw_tok in title.split(|c: char| {
        c.is_whitespace() || matches!(c, '|' | '·' | '(' | ')' | '[' | ']' | '<' | '>')
    }) {
        let tok = raw_tok.trim_matches(|c: char| matches!(c, ',' | ';' | ':' | '"' | '\''));
        if tok.contains('.')
            && let Some(host) = extract_registrable_host(tok)
        {
            return Some(host);
        }
    }

    // 2. Known high-frequency Turkish finance, e-commerce, dev, mail & auth title signatures
    let lower =
        crate::storage::search::turkish_ascii_fold(&crate::storage::search::turkish_fold(title));
    let known: &[(&[&str], &str)] = &[
        (&["garanti bbva", "garantibbva"], "garantibbva.com.tr"),
        (&["is bankasi", "isbank", "maximum"], "isbank.com.tr"),
        (&["akbank"], "akbank.com"),
        (&["yapi kredi", "yapikredi"], "yapikredi.com.tr"),
        (&["ziraat"], "ziraatbank.com.tr"),
        (&["qnb finansbank", "finansbank", "enpara"], "enpara.com"),
        (&["e-devlet", "turkiye.gov"], "turkiye.gov.tr"),
        (&["gib", "gelir idaresi", "interaktif vergi"], "gib.gov.tr"),
        (&["trendyol"], "trendyol.com"),
        (&["hepsiburada"], "hepsiburada.com"),
        (&["amazon"], "amazon.com.tr"),
        (&["github"], "github.com"),
        (&["gitlab"], "gitlab.com"),
        (&["gmail"], "mail.google.com"),
        (&["outlook", "office 365"], "outlook.live.com"),
        (&["cloudflare"], "dash.cloudflare.com"),
        (&["stripe"], "dashboard.stripe.com"),
        (&["slack"], "slack.com"),
        (&["discord"], "discord.com"),
        (&["notion"], "notion.so"),
        (&["whatsapp"], "web.whatsapp.com"),
        (&["telegram"], "web.telegram.org"),
    ];
    for (needles, host) in known {
        if needles
            .iter()
            .any(|n| contains_word_phrase(&lower, n))
        {
            return Some((*host).to_owned());
        }
    }
    None
}

fn title_fingerprint(title: Option<&str>) -> u64 {
    let mut h = DefaultHasher::new();
    title.unwrap_or("").trim().hash(&mut h);
    h.finish()
}

#[cfg(target_os = "windows")]
mod omnibox_win32 {
    use std::collections::VecDeque;
    use std::sync::mpsc::{self, SyncSender};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
    };
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, CUIAutomation8, ConnectionRecoveryBehaviorOptions_Enabled, IUIAutomation,
        IUIAutomation2, IUIAutomation6, IUIAutomationCacheRequest, IUIAutomationElement,
        IUIAutomationTreeWalker, IUIAutomationValuePattern, TreeScope_Descendants,
        UIA_AutomationIdPropertyId, UIA_ClassNamePropertyId, UIA_DocumentControlTypeId,
        UIA_ToolBarControlTypeId, UIA_ValuePatternId, UIA_ValueValuePropertyId,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, IsWindow};
    use windows::core::{BSTR, Interface};
    use zeroize::Zeroizing;

    use super::{extract_registrable_host, is_browser_process, is_gecko_browser};

    struct OmniboxJob {
        hwnd: isize,
        is_gecko: bool,
        reply: SyncSender<Option<String>>,
    }

    type CachedOmniboxResult = Option<(isize, u64, Instant, String)>;

    static WORKER_TX: OnceLock<Option<SyncSender<OmniboxJob>>> = OnceLock::new();
    static LAST_RESULT_CACHE: OnceLock<Mutex<CachedOmniboxResult>> = OnceLock::new();

    #[allow(unsafe_code)]
    fn resolve_root_hwnd(hwnd_val: isize) -> Option<HWND> {
        let hwnd = HWND(hwnd_val as *mut std::ffi::c_void);
        if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            return None;
        }
        let ancestor = unsafe { GetAncestor(hwnd, GA_ROOT) };
        Some(if ancestor.0.is_null() { hwnd } else { ancestor })
    }

    #[allow(unsafe_code)]
    fn find_toolbar_bfs(
        walker: &IUIAutomationTreeWalker,
        root: &IUIAutomationElement,
        is_gecko: bool,
    ) -> Option<IUIAutomationElement> {
        let mut queue: VecDeque<(IUIAutomationElement, u8)> = VecDeque::new();
        queue.push_back((root.clone(), 0));
        let mut visited = 0_usize;

        while let Some((node, depth)) = queue.pop_front() {
            if visited >= 64 {
                break;
            }
            visited += 1;
            if depth > 0 {
                if let Ok(ctype) = unsafe { node.CurrentControlType() } {
                    // Never descend into rendered web page DOM subtrees.
                    if ctype == UIA_DocumentControlTypeId {
                        continue;
                    }
                    if !is_gecko && ctype == UIA_ToolBarControlTypeId {
                        return Some(node);
                    }
                }
                if is_gecko
                    && let Ok(aid) = unsafe { node.CurrentAutomationId() }
                    && aid.to_string().eq_ignore_ascii_case("nav-bar")
                {
                    return Some(node);
                }
            }
            if depth >= 4 {
                continue;
            }
            let Ok(mut child) = (unsafe { walker.GetFirstChildElement(&node) }) else {
                continue;
            };
            let mut siblings = 0_usize;
            while siblings < 24 {
                siblings += 1;
                queue.push_back((child.clone(), depth + 1));
                let Ok(next) = (unsafe { walker.GetNextSiblingElement(&child) }) else {
                    break;
                };
                child = next;
            }
        }
        None
    }

    #[allow(unsafe_code)]
    fn find_address_bar_scoped(
        uia: &IUIAutomation,
        root: &IUIAutomationElement,
        cache_req: &IUIAutomationCacheRequest,
        is_gecko: bool,
    ) -> Option<IUIAutomationElement> {
        let (prop_id, prop_val) = if is_gecko {
            (UIA_AutomationIdPropertyId, "urlbar-input")
        } else {
            (UIA_ClassNamePropertyId, "OmniboxViewViews")
        };
        let target_var = VARIANT::from(BSTR::from(prop_val));
        let target_cond = unsafe { uia.CreatePropertyCondition(prop_id, &target_var) }.ok()?;

        // Bounded BFS (`depth <= 4`, `visited <= 64`, pruning Document DOM) finds Chromium ToolBar / Gecko nav-bar.
        let container = unsafe { uia.ControlViewWalker() }
            .ok()
            .and_then(|walker| find_toolbar_bfs(&walker, root, is_gecko));

        if let Some(ref bar) = container
            && let Ok(el) =
                unsafe { bar.FindFirstBuildCache(TreeScope_Descendants, &target_cond, cache_req) }
        {
            return Some(el);
        }

        unsafe { root.FindFirstBuildCache(TreeScope_Descendants, &target_cond, cache_req) }.ok()
    }

    #[allow(unsafe_code)]
    fn read_omnibox_with_cache(
        uia: &IUIAutomation,
        cached: &mut Option<(isize, IUIAutomationElement)>,
        hwnd_val: isize,
        is_gecko: bool,
    ) -> Option<String> {
        let root_hwnd = resolve_root_hwnd(hwnd_val)?;
        let root_key = root_hwnd.0 as isize;

        // Fast path: reuse cached omnibox AutomationElement for the same top-level browser HWND
        if let Some((prev_hwnd, ref el)) = *cached
            && prev_hwnd == root_key
            && let Ok(pat) =
                unsafe { el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) }
            && let Ok(val) = unsafe { pat.CurrentValue() }
        {
            let raw = Zeroizing::new(val.to_string());
            if let Some(host) = extract_registrable_host(&raw) {
                return Some(host);
            }
        }
        *cached = None;

        // Targeted lookup (only address bar element via ClassName/AutomationId — NEVER scans content inputs)
        let cache_req = unsafe { uia.CreateCacheRequest() }.ok()?;
        unsafe {
            let _ = cache_req.AddProperty(UIA_ValueValuePropertyId);
        }
        let root = unsafe { uia.ElementFromHandle(root_hwnd) }.ok()?;
        let el = find_address_bar_scoped(uia, &root, &cache_req, is_gecko)?;
        let val_var = unsafe { el.GetCachedPropertyValue(UIA_ValueValuePropertyId) }.ok()?;
        let raw_bstr = BSTR::try_from(&val_var).ok()?;
        let url_text = Zeroizing::new(raw_bstr.to_string());
        *cached = Some((root_key, el));
        extract_registrable_host(&url_text)
    }

    #[allow(unsafe_code)]
    fn create_configured_uia() -> Option<IUIAutomation> {
        let uia: IUIAutomation =
            unsafe { CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER) }
                .or_else(|_| unsafe {
                    CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                })
                .ok()?;
        if let Ok(uia2) = uia.cast::<IUIAutomation2>() {
            unsafe {
                let _ = uia2.SetConnectionTimeout(15);
                let _ = uia2.SetTransactionTimeout(15);
            }
        }
        if let Ok(uia6) = uia.cast::<IUIAutomation6>() {
            unsafe {
                let _ =
                    uia6.SetConnectionRecoveryBehavior(ConnectionRecoveryBehaviorOptions_Enabled);
            }
        }
        Some(uia)
    }

    fn ensure_worker() -> Option<&'static SyncSender<OmniboxJob>> {
        WORKER_TX
            .get_or_init(|| {
                let (tx, rx) = mpsc::sync_channel::<OmniboxJob>(4);
                let spawned = std::thread::Builder::new()
                    .name("panom-omnibox-uia".to_owned())
                    .spawn(move || {
                        #[allow(unsafe_code)]
                        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                        let uia = create_configured_uia();
                        let mut cached_el = None;
                        while let Ok(job) = rx.recv() {
                            let res = uia.as_ref().and_then(|u| {
                                read_omnibox_with_cache(u, &mut cached_el, job.hwnd, job.is_gecko)
                            });
                            let _ = job.reply.send(res);
                        }
                    });
                spawned.ok().map(|_| tx)
            })
            .as_ref()
    }

    pub fn extract_browser_domain_fast(
        hwnd: isize,
        process_name: Option<&str>,
        title_hash: u64,
        enable_uia: bool,
    ) -> (Option<String>, bool) {
        if !enable_uia || hwnd == 0 || !is_browser_process(process_name) {
            return (None, false);
        }

        let root_key = resolve_root_hwnd(hwnd).map_or(hwnd, |h| h.0 as isize);

        // Short TTL cache keyed by BOTH (root_hwnd, window_title_hash); never caches None!
        let cache = LAST_RESULT_CACHE.get_or_init(|| Mutex::new(None));
        if let Ok(guard) = cache.lock()
            && let Some((c_root, c_title, at, ref dom)) = *guard
            && c_root == root_key
            && c_title == title_hash
            && at.elapsed() <= Duration::from_millis(800)
        {
            return (Some(dom.clone()), true);
        }

        let Some(tx) = ensure_worker() else {
            return (None, false);
        };
        let is_gecko = is_gecko_browser(process_name);
        let (rtx, rrx) = mpsc::sync_channel(1);
        if tx
            .try_send(OmniboxJob {
                hwnd: root_key,
                is_gecko,
                reply: rtx,
            })
            .is_err()
        {
            return (None, false);
        }

        let domain = rrx
            .recv_timeout(Duration::from_millis(15))
            .ok()
            .flatten();
        if let Some(ref dom) = domain
            && let Ok(mut guard) = cache.lock()
        {
            *guard = Some((root_key, title_hash, Instant::now(), dom.clone()));
        }
        let ok = domain.is_some();
        (domain, ok)
    }
}

#[cfg(not(target_os = "windows"))]
mod omnibox_win32 {
    pub fn extract_browser_domain_fast(
        _hwnd: isize,
        _process_name: Option<&str>,
        _title_hash: u64,
        _enable_uia: bool,
    ) -> (Option<String>, bool) {
        (None, false)
    }
}

/// Resolves browser/app domain using Layer-1 title inference first, and bounded `<= 15 ms`
/// root-HWND + title-hash cached UIA Omnibox lookup for Chromium/Gecko browsers.
/// Skips Incognito/InPrivate windows completely (`F7-A03`).
#[must_use]
pub fn resolve_target_domain(
    target_hwnd: isize,
    process_name: Option<&str>,
    window_title: Option<&str>,
    enable_uia_omnibox: bool,
) -> (Option<String>, bool, u64) {
    let t0 = Instant::now();
    if is_incognito_browser_window(process_name, window_title) {
        let us = u64::try_from(t0.elapsed().as_micros()).unwrap_or(1);
        return (None, false, us);
    }
    if let Some(dom) = infer_domain_from_window_title(window_title, process_name) {
        let us = u64::try_from(t0.elapsed().as_micros()).unwrap_or(1);
        return (Some(dom), false, us);
    }
    let th = title_fingerprint(window_title);
    let (dom, from_omnibox) =
        omnibox_win32::extract_browser_domain_fast(target_hwnd, process_name, th, enable_uia_omnibox);
    let us = u64::try_from(t0.elapsed().as_micros()).unwrap_or(1);
    (dom, from_omnibox, us)
}
