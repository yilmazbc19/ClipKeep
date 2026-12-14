use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::classifier::FieldKind;
use super::{DetectionDecision, ProbeLayer};

const PREFETCH_MAX_DIST_SQ: i64 = 16 * 16;
const HUNG_HWND_BACKOFF_MS: u64 = 1_000;
const MAX_HUNG_HWNDS: usize = 8;
pub const PREFETCH_COM_TIMEOUT_MS: u32 = 280;

/// Multi-slot backoff guard preventing repeated UIA stalls against known-hung HWNDs.
#[derive(Default)]
pub struct HungHwndGuard {
    entries: Mutex<Vec<(isize, Instant)>>,
}

impl HungHwndGuard {
    fn prune_expired(entries: &mut Vec<(isize, Instant)>, now: Instant) {
        let ttl = Duration::from_millis(HUNG_HWND_BACKOFF_MS);
        entries.retain(|(_, at)| now.saturating_duration_since(*at) <= ttl);
    }

    pub fn record_timeout(&self, hwnd: isize, now: Instant) {
        if hwnd == 0 {
            return;
        }
        if let Ok(mut guard) = self.entries.lock() {
            Self::prune_expired(&mut guard, now);
            if let Some(existing) = guard.iter_mut().find(|(h, _)| *h == hwnd) {
                existing.1 = now;
            } else {
                if guard.len() >= MAX_HUNG_HWNDS {
                    guard.remove(0);
                }
                guard.push((hwnd, now));
            }
        }
    }

    pub fn clear(&self) {
        if let Ok(mut guard) = self.entries.lock() {
            guard.clear();
        }
    }

    #[must_use]
    pub fn is_backed_off(&self, hwnd: isize, now: Instant) -> bool {
        if hwnd == 0 {
            return false;
        }
        let Ok(mut guard) = self.entries.lock() else {
            return false;
        };
        Self::prune_expired(&mut guard, now);
        guard.iter().any(|(h, _)| *h == hwnd)
    }
}

#[derive(Debug, Clone)]
struct PrefetchSlot {
    x: i32,
    y: i32,
    hwnd: isize,
    captured_at: Instant,
    decision: DetectionDecision,
}

/// Single-slot speculative cache bridged from `FAZ-01` (`140 ms` `PrefetchHint`) to `450 ms` trigger.
#[derive(Default)]
pub struct PrefetchCache {
    slot: Mutex<Option<PrefetchSlot>>,
}

impl PrefetchCache {
    pub fn store(
        &self,
        x: i32,
        y: i32,
        hwnd: isize,
        decision: DetectionDecision,
        captured_at: Instant,
    ) {
        if let Ok(mut guard) = self.slot.lock() {
            *guard = Some(PrefetchSlot {
                x,
                y,
                hwnd,
                captured_at,
                decision,
            });
        }
    }

    pub fn invalidate(&self) {
        if let Ok(mut guard) = self.slot.lock() {
            *guard = None;
        }
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn has_entry(&self) -> bool {
        self.slot.lock().is_ok_and(|g| g.is_some())
    }

    #[must_use]
    pub fn take_matching(
        &self,
        x: i32,
        y: i32,
        hwnd: isize,
        ttl_ms: u32,
        now: Instant,
    ) -> Option<DetectionDecision> {
        let mut guard = self.slot.lock().ok()?;
        {
            let entry = guard.as_ref()?;
            if now.saturating_duration_since(entry.captured_at)
                > Duration::from_millis(u64::from(ttl_ms))
            {
                *guard = None;
                return None;
            }
            if entry.hwnd == 0 || entry.hwnd != hwnd {
                return None;
            }
            let dx = i64::from(x) - i64::from(entry.x);
            let dy = i64::from(y) - i64::from(entry.y);
            if dx * dx + dy * dy > PREFETCH_MAX_DIST_SQ {
                return None;
            }
        }
        let mut hit = guard.take()?.decision;
        hit.x = x;
        hit.y = y;
        hit.layer = ProbeLayer::UiaPrefetchHit;
        Some(hit)
    }
}

#[must_use]
pub const fn timeout_fallback_decision(
    x: i32,
    y: i32,
    process_name: Option<String>,
    elapsed_us: u64,
) -> DetectionDecision {
    DetectionDecision {
        x,
        y,
        accepted: false,
        is_password_field: false,
        field_kind: FieldKind::Unknown,
        layer: ProbeLayer::TimeoutFallback,
        latency_us: elapsed_us,
        timed_out: true,
        matched_depth: 0,
        target_hwnd: 0,
        control_type_id: 0,
        aria_role: None,
        field_label: None,
        automation_id: None,
        help_text: None,
        window_title: None,
        adapter_id: None,
        process_name,
        caret_rect: None,
        element_rect: None,
        reason: String::new(),
    }
}

pub struct ProbeWaitMeta {
    pub x: i32,
    pub y: i32,
    pub hwnd: isize,
    pub process_name: Option<String>,
    pub window_title: Option<String>,
    pub timeout_ms: u32,
    pub start: Instant,
}

#[must_use]
pub fn wait_for_probe_reply(
    rx: &std::sync::mpsc::Receiver<DetectionDecision>,
    meta: ProbeWaitMeta,
) -> DetectionDecision {
    let ProbeWaitMeta {
        x,
        y,
        hwnd,
        process_name,
        window_title,
        timeout_ms,
        start,
    } = meta;
    match rx.recv_timeout(Duration::from_millis(u64::from(timeout_ms))) {
        Ok(res) => res,
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            let elapsed_us = u64::try_from(start.elapsed().as_micros()).unwrap_or(0);
            DetectionDecision {
                x,
                y,
                accepted: false,
                is_password_field: false,
                field_kind: FieldKind::Unknown,
                layer: ProbeLayer::UiaCold,
                latency_us: elapsed_us,
                timed_out: false,
                matched_depth: 0,
                target_hwnd: hwnd,
                control_type_id: 0,
                aria_role: None,
                field_label: None,
                automation_id: None,
                help_text: None,
                window_title,
                adapter_id: Some("probe_superseded".to_owned()),
                process_name,
                caret_rect: None,
                element_rect: None,
                reason: "Daha yeni yoklama isteği nedeniyle iptal edildi".to_owned(),
            }
        }
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            let elapsed_us = u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX);
            let mut out = timeout_fallback_decision(x, y, process_name, elapsed_us);
            out.target_hwnd = hwnd;
            out.window_title = window_title;
            out.reason = format!("UIA yanıt zaman aşımı ({timeout_ms} ms aşıldı)");
            out
        }
    }
}

#[cfg(target_os = "windows")]
pub mod platform {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Condvar, Mutex, mpsc};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize, SAFEARRAY,
    };
    use windows::Win32::System::Ole::{
        SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetLBound, SafeArrayGetUBound,
        SafeArrayUnaccessData,
    };
    use windows::Win32::System::Variant::{VARIANT, VT_BOOL, VariantClear};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, CUIAutomation8, ConnectionRecoveryBehaviorOptions_Enabled, IUIAutomation,
        IUIAutomation2, IUIAutomation6, IUIAutomationCacheRequest, IUIAutomationElement,
        IUIAutomationTextPattern2, IUIAutomationTreeWalker, UIA_AriaPropertiesPropertyId,
        UIA_AriaRolePropertyId, UIA_AutomationIdPropertyId, UIA_BoundingRectanglePropertyId,
        UIA_ClassNamePropertyId, UIA_ControlTypePropertyId, UIA_HasKeyboardFocusPropertyId,
        UIA_HelpTextPropertyId, UIA_IsEnabledPropertyId, UIA_IsKeyboardFocusablePropertyId,
        UIA_IsOffscreenPropertyId, UIA_IsPasswordPropertyId,
        UIA_IsTextEditPatternAvailablePropertyId, UIA_IsTextPattern2AvailablePropertyId,
        UIA_IsValuePatternAvailablePropertyId, UIA_NamePropertyId,
        UIA_NativeWindowHandlePropertyId, UIA_ProcessIdPropertyId, UIA_TextPattern2Id,
        UIA_ValueIsReadOnlyPropertyId,
    };
    use windows::core::{BOOL, Interface};

    use super::super::classifier::{
        ElementSnapshot, FieldKind, ScreenRect, control_types, evaluate_element_chain,
        is_hard_reject_control,
    };
    use super::super::{DetectionDecision, ProbeLayer};
    use super::{
        PREFETCH_COM_TIMEOUT_MS, PrefetchCache, ProbeWaitMeta, timeout_fallback_decision,
        wait_for_probe_reply,
    };
    use crate::input::system_guard::is_process_blacklisted;

    const HRESULT_UIA_TIMEOUT: u32 = 0x8004_0201;
    const HRESULT_RPC_CALL_CANCELED: u32 = 0x8001_0002;
    const HRESULT_ERROR_TIMEOUT: u32 = 0x8007_05B4;
    const HRESULT_RPC_SERVERFAULT: u32 = 0x8001_0105;
    const HRESULT_E_ACCESSDENIED: u32 = 0x8007_0005;

    struct WorkerJob {
        x: i32,
        y: i32,
        hwnd: isize,
        process_name: Option<String>,
        window_class: String,
        window_title: Option<String>,
        allowlist: Vec<String>,
        use_focused_fallback: bool,
        timeout_ms: u32,
        deadline: Instant,
        reply: Option<mpsc::SyncSender<DetectionDecision>>,
    }

    struct WorkerQueue {
        running: bool,
        prefetch_job: Option<WorkerJob>,
        probe_job: Option<WorkerJob>,
    }

    struct UiaComContext {
        automation: IUIAutomation,
        uia2: Option<IUIAutomation2>,
        applied_timeout_ms: u32,
        cache_req: IUIAutomationCacheRequest,
        walker: IUIAutomationTreeWalker,
    }

    impl UiaComContext {
        #[allow(unsafe_code)]
        fn init_lazy_mta() -> Option<(Self, bool)> {
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let should_uninit = hr.is_ok();

            let automation: IUIAutomation =
                unsafe { CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER) }
                    .or_else(|_| unsafe {
                        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                    })
                    .ok()?;

            let uia2 = automation.cast::<IUIAutomation2>().ok();
            if let Some(ref u2) = uia2 {
                unsafe {
                    let _ = u2.SetConnectionTimeout(120);
                    let _ = u2.SetTransactionTimeout(150);
                }
            }
            if let Ok(uia6) = automation.cast::<IUIAutomation6>() {
                unsafe {
                    let _ = uia6
                        .SetConnectionRecoveryBehavior(ConnectionRecoveryBehaviorOptions_Enabled);
                }
            }

            let cache_req = unsafe { automation.CreateCacheRequest() }.ok()?;
            // Strict privacy: NEVER add UIA_ValueValuePropertyId to this cache request!
            let prop_ids = [
                UIA_ControlTypePropertyId,
                UIA_IsEnabledPropertyId,
                UIA_IsOffscreenPropertyId,
                UIA_IsPasswordPropertyId,
                UIA_IsKeyboardFocusablePropertyId,
                UIA_HasKeyboardFocusPropertyId,
                UIA_NamePropertyId,
                UIA_AutomationIdPropertyId,
                UIA_ClassNamePropertyId,
                UIA_HelpTextPropertyId,
                UIA_ProcessIdPropertyId,
                UIA_BoundingRectanglePropertyId,
                UIA_NativeWindowHandlePropertyId,
                UIA_AriaRolePropertyId,
                UIA_AriaPropertiesPropertyId,
                UIA_IsValuePatternAvailablePropertyId,
                UIA_ValueIsReadOnlyPropertyId,
                UIA_IsTextPattern2AvailablePropertyId,
                UIA_IsTextEditPatternAvailablePropertyId,
            ];
            for pid in prop_ids {
                unsafe {
                    let _ = cache_req.AddProperty(pid);
                }
            }
            unsafe {
                let _ = cache_req.AddPattern(UIA_TextPattern2Id);
            }

            let walker = unsafe { automation.ControlViewWalker() }.ok()?;
            Some((
                Self {
                    automation,
                    uia2,
                    applied_timeout_ms: 150,
                    cache_req,
                    walker,
                },
                should_uninit,
            ))
        }

        fn sync_timeout(&mut self, target_timeout_ms: u32) {
            if self.applied_timeout_ms == target_timeout_ms {
                return;
            }
            if let Some(ref uia2) = self.uia2 {
                #[allow(unsafe_code)]
                unsafe {
                    let _ = uia2.SetTransactionTimeout(target_timeout_ms);
                }
            }
            self.applied_timeout_ms = target_timeout_ms;
        }
    }

    #[allow(unsafe_code)]
    fn read_cached_bool_prop(
        el: &IUIAutomationElement,
        pid: windows::Win32::UI::Accessibility::UIA_PROPERTY_ID,
    ) -> bool {
        let Ok(mut var) = (unsafe { el.GetCachedPropertyValue(pid) }) else {
            return false;
        };
        let out = unsafe {
            let raw: &VARIANT = &var;
            raw.Anonymous.Anonymous.vt == VT_BOOL
                && raw.Anonymous.Anonymous.Anonymous.boolVal.as_bool()
        };
        unsafe {
            let _ = VariantClear(&raw mut var);
        }
        out
    }

    fn rect_to_screen(r: RECT) -> Option<ScreenRect> {
        if r.right > r.left && r.bottom > r.top {
            Some(ScreenRect {
                left: r.left,
                top: r.top,
                right: r.right,
                bottom: r.bottom,
            })
        } else {
            None
        }
    }

    #[allow(unsafe_code)]
    fn extract_caret_rect_from_cached(el: &IUIAutomationElement) -> (bool, Option<ScreenRect>) {
        let Ok(tp2) =
            (unsafe { el.GetCachedPatternAs::<IUIAutomationTextPattern2>(UIA_TextPattern2Id) })
        else {
            return (false, None);
        };
        let mut active = BOOL(0);
        let Ok(range) = (unsafe { tp2.GetCaretRange(&raw mut active) }) else {
            return (false, None);
        };
        let is_active = active.as_bool();
        let Ok(psa) = (unsafe { range.GetBoundingRectangles() }) else {
            return (is_active, None);
        };
        if psa.is_null() {
            return (is_active, None);
        }

        let rect = read_first_rect_from_safearray(psa);
        unsafe {
            let _ = SafeArrayDestroy(psa);
        }
        (is_active, rect)
    }

    #[allow(unsafe_code)]
    #[allow(clippy::cast_possible_truncation)]
    fn read_first_rect_from_safearray(psa: *mut SAFEARRAY) -> Option<ScreenRect> {
        let lb = unsafe { SafeArrayGetLBound(psa, 1) }.ok()?;
        let ub = unsafe { SafeArrayGetUBound(psa, 1) }.ok()?;
        if ub - lb + 1 < 4 {
            return None;
        }
        let mut data_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        unsafe { SafeArrayAccessData(psa, &raw mut data_ptr) }.ok()?;
        let rect = if data_ptr.is_null() {
            None
        } else {
            let coords = unsafe { std::slice::from_raw_parts(data_ptr.cast::<f64>(), 4) };
            let left = coords[0].round() as i32;
            let top = coords[1].round() as i32;
            let width = coords[2].round() as i32;
            let height = coords[3].round() as i32;
            if width >= 0 && height > 0 {
                Some(ScreenRect {
                    left,
                    top,
                    right: left.saturating_add(width.max(2)),
                    bottom: top.saturating_add(height),
                })
            } else {
                None
            }
        };
        unsafe {
            let _ = SafeArrayUnaccessData(psa);
        }
        rect
    }

    #[allow(unsafe_code)]
    fn snapshot_from_cached(el: &IUIAutomationElement) -> ElementSnapshot {
        let control_type_id = unsafe { el.CachedControlType() }.map_or(0, |ct| ct.0);
        let is_enabled = unsafe { el.CachedIsEnabled() }.is_ok_and(BOOL::as_bool);
        let is_offscreen = unsafe { el.CachedIsOffscreen() }.is_ok_and(BOOL::as_bool);
        let is_password = unsafe { el.CachedIsPassword() }.is_ok_and(BOOL::as_bool);
        let is_keyboard_focusable =
            unsafe { el.CachedIsKeyboardFocusable() }.is_ok_and(BOOL::as_bool);
        let has_keyboard_focus = unsafe { el.CachedHasKeyboardFocus() }.is_ok_and(BOOL::as_bool);
        let native_hwnd = unsafe { el.CachedNativeWindowHandle() }.map_or(0, |h| h.0 as isize);
        let name = unsafe { el.CachedName() }.map_or_else(|_| String::new(), |b| b.to_string());
        let automation_id =
            unsafe { el.CachedAutomationId() }.map_or_else(|_| String::new(), |b| b.to_string());
        let class_name =
            unsafe { el.CachedClassName() }.map_or_else(|_| String::new(), |b| b.to_string());
        let help_text =
            unsafe { el.CachedHelpText() }.map_or_else(|_| String::new(), |b| b.to_string());
        let aria_role =
            unsafe { el.CachedAriaRole() }.map_or_else(|_| String::new(), |b| b.to_string());
        let aria_properties =
            unsafe { el.CachedAriaProperties() }.map_or_else(|_| String::new(), |b| b.to_string());
        let bounding_rect = unsafe { el.CachedBoundingRectangle() }
            .ok()
            .and_then(rect_to_screen);

        let has_value_pattern = read_cached_bool_prop(el, UIA_IsValuePatternAvailablePropertyId);
        let value_is_read_only = if has_value_pattern {
            read_cached_bool_prop(el, UIA_ValueIsReadOnlyPropertyId)
        } else {
            false
        };
        let has_text_edit = read_cached_bool_prop(el, UIA_IsTextEditPatternAvailablePropertyId);
        let has_text_pattern2 = read_cached_bool_prop(el, UIA_IsTextPattern2AvailablePropertyId);

        ElementSnapshot {
            control_type_id,
            is_enabled,
            is_offscreen,
            is_password,
            is_keyboard_focusable,
            has_keyboard_focus,
            has_value_pattern,
            value_is_read_only,
            has_text_edit_pattern: has_text_edit,
            has_text_pattern2,
            caret_active: false,
            native_hwnd,
            name,
            automation_id,
            class_name,
            help_text,
            aria_role,
            aria_properties,
            bounding_rect,
        }
    }

    #[allow(unsafe_code)]
    fn collect_chain_from_element(
        ctx: &UiaComContext,
        leaf: IUIAutomationElement,
    ) -> (Vec<ElementSnapshot>, Vec<IUIAutomationElement>) {
        let mut chain = Vec::with_capacity(4);
        let mut elements = Vec::with_capacity(4);
        let leaf_snap = snapshot_from_cached(&leaf);
        let leaf_ct = leaf_snap.control_type_id;
        let leaf_enabled = leaf_snap.is_enabled;
        chain.push(leaf_snap);
        elements.push(leaf);

        // Save COM round-trips: skip ancestor walk on hard-rejects, disabled leaves, or direct Edit/ComboBox
        let skip_walk = !leaf_enabled
            || is_hard_reject_control(leaf_ct)
            || matches!(leaf_ct, control_types::EDIT | control_types::COMBO_BOX);
        if skip_walk {
            return (chain, elements);
        }

        for _ in 0..3 {
            let Some(cur) = elements.last() else {
                break;
            };
            let Ok(parent) =
                (unsafe { ctx.walker.GetParentElementBuildCache(cur, &ctx.cache_req) })
            else {
                break;
            };
            let p_snap = snapshot_from_cached(&parent);
            let stop_at_type = matches!(
                p_snap.control_type_id,
                control_types::EDIT | control_types::DOCUMENT
            );
            chain.push(p_snap);
            elements.push(parent);
            if stop_at_type {
                break;
            }
        }
        (chain, elements)
    }

    fn resolve_chain_and_caret(
        ctx: &UiaComContext,
        el: IUIAutomationElement,
        job: &WorkerJob,
    ) -> (super::super::classifier::ChainVerdict, Option<ScreenRect>) {
        let (mut chain, elements) = collect_chain_from_element(ctx, el);
        let win_cls = (!job.window_class.is_empty()).then_some(job.window_class.as_str());
        let mut verdict =
            evaluate_element_chain(&chain, job.process_name.as_deref(), win_cls, &job.allowlist);

        if verdict.accepted {
            let mut caret_rect = None;
            if let Some(el_match) = elements.get(verdict.matched_depth)
                && chain[verdict.matched_depth].has_text_pattern2
            {
                let (_, rect) = extract_caret_rect_from_cached(el_match);
                caret_rect = rect;
            }
            if caret_rect.is_none() {
                for (idx, el_cand) in elements.iter().enumerate() {
                    if idx != verdict.matched_depth && chain[idx].has_text_pattern2 {
                        let (_, rect) = extract_caret_rect_from_cached(el_cand);
                        if rect.is_some() {
                            caret_rect = rect;
                            break;
                        }
                    }
                }
            }
            return (verdict, caret_rect);
        }

        // On-demand GetCaretRange tie-breaker for Document/Custom/Pane/Group with TextPattern2
        let tie_idx = chain.iter().position(|s| {
            s.is_enabled
                && s.has_text_pattern2
                && !s.value_is_read_only
                && matches!(
                    s.control_type_id,
                    control_types::DOCUMENT
                        | control_types::CUSTOM
                        | control_types::PANE
                        | control_types::GROUP
                )
        });
        if let Some(idx) = tie_idx
            && let Some(tie_el) = elements.get(idx)
        {
            let (active, rect) = extract_caret_rect_from_cached(tie_el);
            if active {
                chain[idx].caret_active = true;
                verdict = evaluate_element_chain(
                    &chain,
                    job.process_name.as_deref(),
                    win_cls,
                    &job.allowlist,
                );
                return (verdict, rect);
            }
        }
        (verdict, None)
    }

    fn classify_uia_error(job: &WorkerJob, code: u32, elapsed_us: u64) -> DetectionDecision {
        let is_timeout = matches!(
            code,
            HRESULT_UIA_TIMEOUT
                | HRESULT_RPC_CALL_CANCELED
                | HRESULT_ERROR_TIMEOUT
                | HRESULT_RPC_SERVERFAULT
        ) || elapsed_us >= u64::from(job.timeout_ms).saturating_mul(850)
            || elapsed_us >= 115_000;
        if is_timeout {
            let mut out =
                timeout_fallback_decision(job.x, job.y, job.process_name.clone(), elapsed_us);
            out.target_hwnd = job.hwnd;
            out.window_title.clone_from(&job.window_title);
            out.reason = format!(
                "UIA COM zaman aşımı ({} ms, hr=0x{code:08X})",
                elapsed_us / 1_000
            );
            return out;
        }
        if code == HRESULT_E_ACCESSDENIED {
            return DetectionDecision {
                x: job.x,
                y: job.y,
                accepted: false,
                is_password_field: false,
                field_kind: FieldKind::Unknown,
                layer: ProbeLayer::UiaCold,
                latency_us: elapsed_us,
                timed_out: false,
                matched_depth: 0,
                target_hwnd: job.hwnd,
                control_type_id: 0,
                aria_role: None,
                field_label: None,
                automation_id: None,
                help_text: None,
                window_title: job.window_title.clone(),
                adapter_id: Some("uipi_access_denied".to_owned()),
                process_name: job.process_name.clone(),
                caret_rect: None,
                element_rect: None,
                reason: "UIA erişimi engellendi (UIPI / yönetici penceresi)".to_owned(),
            };
        }
        let allowlisted = is_process_blacklisted(job.process_name.as_deref(), &job.allowlist);
        DetectionDecision {
            x: job.x,
            y: job.y,
            accepted: allowlisted,
            is_password_field: false,
            field_kind: if allowlisted {
                FieldKind::PlainText
            } else {
                FieldKind::Unknown
            },
            layer: ProbeLayer::UiaCold,
            latency_us: elapsed_us,
            timed_out: false,
            matched_depth: 0,
            target_hwnd: job.hwnd,
            control_type_id: 0,
            aria_role: None,
            field_label: None,
            automation_id: None,
            help_text: None,
            window_title: job.window_title.clone(),
            adapter_id: allowlisted.then(|| "user_allowlist".to_owned()),
            process_name: job.process_name.clone(),
            caret_rect: None,
            element_rect: None,
            reason: if allowlisted {
                "UIA öğesi gizli; kullanıcı allowlist fallback ile kabul edildi".to_owned()
            } else {
                "UIA öğesi alınamadı (erişilebilirlik kapalı/gizli olabilir)".to_owned()
            },
        }
    }

    pub(crate) fn rect_contains_with_margin(rect: ScreenRect, x: i32, y: i32, margin: i32) -> bool {
        x >= rect.left.saturating_sub(margin)
            && x <= rect.right.saturating_add(margin)
            && y >= rect.top.saturating_sub(margin)
            && y <= rect.bottom.saturating_add(margin)
    }

    #[allow(unsafe_code)]
    fn execute_uia_job(ctx: &mut UiaComContext, job: &WorkerJob) -> DetectionDecision {
        let t0 = Instant::now();
        ctx.sync_timeout(job.timeout_ms);
        let pt = POINT { x: job.x, y: job.y };
        #[allow(unsafe_code)]
        let root_el = if job.use_focused_fallback {
            unsafe { ctx.automation.GetFocusedElementBuildCache(&ctx.cache_req) }
        } else {
            unsafe {
                ctx.automation
                    .ElementFromPointBuildCache(pt, &ctx.cache_req)
            }
        };

        let el = match root_el {
            Ok(e) => e,
            Err(err) => {
                let elapsed_us = u64::try_from(t0.elapsed().as_micros()).unwrap_or(u64::MAX);
                return classify_uia_error(job, err.code().0.cast_unsigned(), elapsed_us);
            }
        };

        let (mut verdict, mut caret_rect) = resolve_chain_and_caret(ctx, el, job);
        if !job.use_focused_fallback
            && !verdict.accepted
            && !is_hard_reject_control(verdict.control_type_id)
            && let Ok(focused_el) = unsafe { ctx.automation.GetFocusedElementBuildCache(&ctx.cache_req) }
        {
            let (focused_verdict, focused_caret) = resolve_chain_and_caret(ctx, focused_el, job);
            if focused_verdict.accepted
                && focused_verdict
                    .bounding_rect
                    .is_some_and(|r| rect_contains_with_margin(r, job.x, job.y, 8))
            {
                verdict = focused_verdict;
                caret_rect = focused_caret;
            }
        }
        let target_hwnd = if verdict.matched_hwnd != 0 {
            verdict.matched_hwnd
        } else {
            job.hwnd
        };
        let elapsed_us = u64::try_from(t0.elapsed().as_micros()).unwrap_or(u64::MAX);
        DetectionDecision {
            x: job.x,
            y: job.y,
            accepted: verdict.accepted,
            is_password_field: verdict.is_password_field,
            field_kind: verdict.field_kind,
            layer: ProbeLayer::UiaCold,
            latency_us: elapsed_us,
            timed_out: false,
            matched_depth: verdict.matched_depth,
            target_hwnd,
            control_type_id: verdict.control_type_id,
            aria_role: verdict.aria_role,
            field_label: verdict.field_label,
            automation_id: verdict.automation_id,
            help_text: verdict.help_text,
            window_title: job.window_title.clone(),
            adapter_id: verdict.adapter_id.map(str::to_owned),
            process_name: job.process_name.clone(),
            caret_rect: caret_rect.or(verdict.bounding_rect),
            element_rect: verdict.bounding_rect,
            reason: verdict.reason,
        }
    }

    pub struct UiaWorkerHandle {
        shared: Arc<(Mutex<WorkerQueue>, Condvar)>,
        prefetch_cache: Arc<PrefetchCache>,
        uia_initialized: Arc<AtomicBool>,
        exited: Arc<(Mutex<bool>, Condvar)>,
        join: Option<JoinHandle<()>>,
    }

    impl UiaWorkerHandle {
        #[must_use]
        pub fn start() -> Self {
            let shared = Arc::new((
                Mutex::new(WorkerQueue {
                    running: true,
                    prefetch_job: None,
                    probe_job: None,
                }),
                Condvar::new(),
            ));
            let prefetch_cache = Arc::new(PrefetchCache::default());
            let uia_initialized = Arc::new(AtomicBool::new(false));
            let exited = Arc::new((Mutex::new(false), Condvar::new()));

            let s2 = Arc::clone(&shared);
            let pc2 = Arc::clone(&prefetch_cache);
            let init2 = Arc::clone(&uia_initialized);
            let ex2 = Arc::clone(&exited);

            let join = std::thread::Builder::new()
                .name("panom-uia-worker".into())
                .spawn(move || {
                    worker_loop(&s2, &pc2, &init2);
                    if let Ok(mut done) = ex2.0.lock() {
                        *done = true;
                        ex2.1.notify_all();
                    }
                })
                .ok();
            if join.is_none()
                && let Ok(mut done) = exited.0.lock()
            {
                *done = true;
                exited.1.notify_all();
            }

            Self {
                shared,
                prefetch_cache,
                uia_initialized,
                exited,
                join,
            }
        }

        #[must_use]
        pub fn is_uia_initialized(&self) -> bool {
            self.uia_initialized.load(Ordering::Acquire)
        }

        #[allow(clippy::too_many_arguments)]
        pub fn schedule_prefetch(
            &self,
            x: i32,
            y: i32,
            hwnd: isize,
            process_name: Option<String>,
            window_class: String,
            window_title: Option<String>,
            allowlist: Vec<String>,
        ) {
            if let Ok(mut guard) = self.shared.0.lock() {
                guard.prefetch_job = Some(WorkerJob {
                    x,
                    y,
                    hwnd,
                    process_name,
                    window_class,
                    window_title,
                    allowlist,
                    use_focused_fallback: false,
                    timeout_ms: PREFETCH_COM_TIMEOUT_MS,
                    deadline: Instant::now()
                        + Duration::from_millis(u64::from(PREFETCH_COM_TIMEOUT_MS)),
                    reply: None,
                });
                self.shared.1.notify_one();
            }
        }

        #[must_use]
        pub fn take_cached_prefetch(
            &self,
            x: i32,
            y: i32,
            hwnd: isize,
            ttl_ms: u32,
        ) -> Option<DetectionDecision> {
            self.prefetch_cache
                .take_matching(x, y, hwnd, ttl_ms, Instant::now())
        }

        pub fn invalidate_prefetch(&self) {
            self.prefetch_cache.invalidate();
        }

        #[cfg(test)]
        #[must_use]
        pub(crate) fn has_cached_prefetch(&self) -> bool {
            self.prefetch_cache.has_entry()
        }

        #[allow(clippy::too_many_arguments)]
        #[must_use]
        pub fn probe_blocking(
            &self,
            x: i32,
            y: i32,
            hwnd: isize,
            process_name: Option<String>,
            window_class: String,
            window_title: Option<String>,
            allowlist: Vec<String>,
            use_focused_fallback: bool,
            timeout_ms: u32,
        ) -> DetectionDecision {
            let start = Instant::now();
            let (tx, rx) = mpsc::sync_channel(1);
            {
                let Ok(mut guard) = self.shared.0.lock() else {
                    return timeout_fallback_decision(x, y, process_name, 0);
                };
                // Latest-wins: overwrite superseded unstarted probe job immediately
                guard.probe_job = Some(WorkerJob {
                    x,
                    y,
                    hwnd,
                    process_name: process_name.clone(),
                    window_class,
                    window_title: window_title.clone(),
                    allowlist,
                    use_focused_fallback,
                    timeout_ms,
                    deadline: start + Duration::from_millis(u64::from(timeout_ms)),
                    reply: Some(tx),
                });
                self.shared.1.notify_one();
            }

            wait_for_probe_reply(
                &rx,
                ProbeWaitMeta {
                    x,
                    y,
                    hwnd,
                    process_name,
                    window_title,
                    timeout_ms,
                    start,
                },
            )
        }
    }

    impl Drop for UiaWorkerHandle {
        fn drop(&mut self) {
            if let Ok(mut guard) = self.shared.0.lock() {
                guard.running = false;
                guard.probe_job = None;
                guard.prefetch_job = None;
                self.shared.1.notify_all();
            }
            let exited_cleanly = if let Ok(done) = self.exited.0.lock() {
                self.exited
                    .1
                    .wait_timeout_while(done, Duration::from_millis(250), |d| !*d)
                    .is_ok_and(|(g, _)| *g)
            } else {
                false
            };
            if exited_cleanly && let Some(handle) = self.join.take() {
                let _ = handle.join();
            }
        }
    }

    fn worker_loop(
        shared: &(Mutex<WorkerQueue>, Condvar),
        prefetch_cache: &PrefetchCache,
        uia_initialized: &AtomicBool,
    ) {
        // Lazy COM initialization: UIAutomationCore.dll is NOT loaded at app startup (+0 KB).
        let mut com_state: Option<(UiaComContext, bool)> = None;

        loop {
            let job = {
                let Ok(mut guard) = shared.0.lock() else {
                    break;
                };
                while guard.running && guard.probe_job.is_none() && guard.prefetch_job.is_none() {
                    let Ok(next) = shared.1.wait(guard) else {
                        return;
                    };
                    guard = next;
                }
                if !guard.running {
                    break;
                }
                // Prioritize real trigger probes over speculative prefetches
                guard.probe_job.take().or_else(|| guard.prefetch_job.take())
            };

            let Some(job) = job else {
                continue;
            };
            if Instant::now() >= job.deadline {
                continue;
            }

            if com_state.is_none() {
                com_state = UiaComContext::init_lazy_mta();
                if com_state.is_some() {
                    uia_initialized.store(true, Ordering::Release);
                    tracing::info!("FAZ-02 MTA IUIAutomation6 worker lazily initialized");
                }
            }

            let Some((ref mut ctx, _)) = com_state else {
                if let Some(reply) = job.reply {
                    let _ = reply.send(DetectionDecision {
                        x: job.x,
                        y: job.y,
                        accepted: false,
                        is_password_field: false,
                        field_kind: FieldKind::Unknown,
                        layer: ProbeLayer::TimeoutFallback,
                        latency_us: 0,
                        timed_out: false,
                        matched_depth: 0,
                        target_hwnd: job.hwnd,
                        control_type_id: 0,
                        aria_role: None,
                        field_label: None,
                        automation_id: None,
                        help_text: None,
                        window_title: job.window_title,
                        adapter_id: None,
                        process_name: job.process_name,
                        caret_rect: None,
                        element_rect: None,
                        reason: "MTA UIAutomation COM başlatılamadı".to_owned(),
                    });
                }
                continue;
            };

            let res = execute_uia_job(ctx, &job);
            if let Some(reply) = job.reply {
                let _ = reply.send(res);
            } else if !res.timed_out && (res.accepted || res.control_type_id != 0) {
                prefetch_cache.store(job.x, job.y, job.hwnd, res, Instant::now());
            }
        }

        if let Some((ctx, should_uninit)) = com_state.take() {
            drop(ctx);
            if should_uninit {
                #[allow(unsafe_code)]
                unsafe {
                    CoUninitialize();
                }
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub mod platform {
    use super::super::classifier::FieldKind;
    use super::super::{DetectionDecision, ProbeLayer};

    pub struct UiaWorkerHandle;

    impl UiaWorkerHandle {
        #[must_use]
        pub const fn start() -> Self {
            Self
        }

        #[must_use]
        pub const fn is_uia_initialized(&self) -> bool {
            false
        }

        #[allow(clippy::too_many_arguments)]
        pub fn schedule_prefetch(
            &self,
            _x: i32,
            _y: i32,
            _hwnd: isize,
            _process_name: Option<String>,
            _window_class: String,
            _window_title: Option<String>,
            _allowlist: Vec<String>,
        ) {
        }

        #[must_use]
        pub const fn take_cached_prefetch(
            &self,
            _x: i32,
            _y: i32,
            _hwnd: isize,
            _ttl_ms: u32,
        ) -> Option<DetectionDecision> {
            None
        }

        pub const fn invalidate_prefetch(&self) {}

        #[allow(clippy::too_many_arguments)]
        #[must_use]
        pub fn probe_blocking(
            &self,
            x: i32,
            y: i32,
            hwnd: isize,
            process_name: Option<String>,
            _window_class: String,
            window_title: Option<String>,
            _allowlist: Vec<String>,
            _use_focused_fallback: bool,
            _timeout_ms: u32,
        ) -> DetectionDecision {
            DetectionDecision {
                x,
                y,
                accepted: false,
                is_password_field: false,
                field_kind: FieldKind::Unknown,
                layer: ProbeLayer::TimeoutFallback,
                latency_us: 0,
                timed_out: false,
                matched_depth: 0,
                target_hwnd: hwnd,
                control_type_id: 0,
                aria_role: None,
                field_label: None,
                automation_id: None,
                help_text: None,
                window_title,
                adapter_id: None,
                process_name,
                caret_rect: None,
                element_rect: None,
                reason: "Windows UIA yalnızca Windows ortamında etkindir".to_owned(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_decision(x: i32, y: i32) -> DetectionDecision {
        DetectionDecision {
            x,
            y,
            accepted: true,
            is_password_field: false,
            field_kind: FieldKind::PlainText,
            layer: ProbeLayer::UiaCold,
            latency_us: 4_200,
            timed_out: false,
            matched_depth: 1,
            target_hwnd: 42,
            control_type_id: 50004,
            aria_role: None,
            field_label: None,
            automation_id: None,
            help_text: None,
            window_title: None,
            adapter_id: None,
            process_name: Some("chrome.exe".to_owned()),
            caret_rect: None,
            element_rect: None,
            reason: "Prefetch testi".to_owned(),
        }
    }

    #[test]
    fn prefetch_cache_hits_within_radius_and_ttl_and_rejects_stale_or_different_hwnd() {
        let cache = PrefetchCache::default();
        let t0 = Instant::now();
        cache.store(500, 300, 42, sample_decision(500, 300), t0);

        // Wrong hwnd misses WITHOUT destroying the valid cached slot for hwnd=42!
        assert!(
            cache
                .take_matching(500, 300, 99, 600, t0 + Duration::from_millis(200))
                .is_none()
        );
        // Far coordinate misses WITHOUT destroying the valid cached slot for hwnd=42!
        assert!(
            cache
                .take_matching(540, 300, 42, 600, t0 + Duration::from_millis(210))
                .is_none()
        );

        // Matching hwnd, <= 16 px radius, <= 600 ms STILL hits from earlier store!
        let hit = cache
            .take_matching(508, 306, 42, 600, t0 + Duration::from_millis(310))
            .expect("prefetch must still hit after unrelated misses");
        assert!(hit.accepted);
        assert_eq!(hit.layer, ProbeLayer::UiaPrefetchHit);
        assert_eq!(hit.x, 508);
        assert_eq!(hit.y, 306);

        // Consumed once
        assert!(
            cache
                .take_matching(508, 306, 42, 600, t0 + Duration::from_millis(320))
                .is_none()
        );

        // Expired TTL misses and cleans up
        cache.store(500, 300, 42, sample_decision(500, 300), t0);
        assert!(
            cache
                .take_matching(500, 300, 42, 600, t0 + Duration::from_millis(650))
                .is_none()
        );
    }

    #[test]
    fn hung_hwnd_guard_tracks_multiple_hwnds_independently_and_expires() {
        let guard = HungHwndGuard::default();
        let t0 = Instant::now();
        guard.record_timeout(777, t0);
        guard.record_timeout(888, t0 + Duration::from_millis(100));
        assert!(guard.is_backed_off(777, t0 + Duration::from_millis(400)));
        assert!(guard.is_backed_off(888, t0 + Duration::from_millis(400)));
        assert!(!guard.is_backed_off(999, t0 + Duration::from_millis(400)));
        assert!(!guard.is_backed_off(777, t0 + Duration::from_millis(1_050)));
        assert!(guard.is_backed_off(888, t0 + Duration::from_millis(1_050)));
        assert!(!guard.is_backed_off(888, t0 + Duration::from_millis(1_200)));
    }

    #[test]
    fn superseded_probe_reply_does_not_report_false_timeout() {
        let (tx, rx) = std::sync::mpsc::sync_channel::<DetectionDecision>(1);
        drop(tx);
        let d = wait_for_probe_reply(
            &rx,
            ProbeWaitMeta {
                x: 100,
                y: 200,
                hwnd: 42,
                process_name: Some("chrome.exe".to_owned()),
                window_title: Some("Test".to_owned()),
                timeout_ms: 150,
                start: Instant::now(),
            },
        );
        assert!(!d.accepted);
        assert!(!d.timed_out);
        assert_eq!(d.layer, ProbeLayer::UiaCold);
        assert_eq!(d.adapter_id.as_deref(), Some("probe_superseded"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn rect_contains_with_margin_checks_bounds_accurately() {
        let r = crate::detection::classifier::ScreenRect {
            left: 100,
            top: 200,
            right: 400,
            bottom: 240,
        };
        assert!(platform::rect_contains_with_margin(r, 250, 220, 8));
        assert!(platform::rect_contains_with_margin(r, 92, 248, 8));
        assert!(!platform::rect_contains_with_margin(r, 91, 220, 8));
        assert!(!platform::rect_contains_with_margin(r, 250, 249, 8));
    }
}
