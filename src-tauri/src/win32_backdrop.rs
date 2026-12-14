use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use tauri::WebviewWindow;
use tauri::window::Color;

#[cfg(target_os = "windows")]
use windows_sys::Win32::{
    Foundation::HWND,
    Graphics::Dwm::{
        DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
        DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
    },
    System::LibraryLoader::{GetModuleHandleA, GetProcAddress},
    UI::Controls::MARGINS,
    UI::WindowsAndMessaging::SetWindowDisplayAffinity,
};

#[cfg(target_os = "windows")]
#[repr(C)]
struct RtlOsVersionInfoW {
    dw_os_version_info_size: u32,
    dw_major_version: u32,
    dw_minor_version: u32,
    dw_build_number: u32,
    dw_platform_id: u32,
    sz_csd_version: [u16; 128],
}

/// Returns the Windows OS build number via `ntdll!RtlGetVersion` (cached lock-free in `OnceLock`).
#[must_use]
pub fn windows_os_build_number() -> u32 {
    static BUILD: OnceLock<u32> = OnceLock::new();
    *BUILD.get_or_init(|| {
        #[cfg(target_os = "windows")]
        {
            type RtlGetVersionFn = unsafe extern "system" fn(*mut RtlOsVersionInfoW) -> i32;
            #[allow(unsafe_code)]
            unsafe {
                let hmod = GetModuleHandleA(c"ntdll.dll".as_ptr().cast());
                if !hmod.is_null()
                    && let Some(proc) = GetProcAddress(hmod, c"RtlGetVersion".as_ptr().cast())
                {
                    let rtl_get_ver: RtlGetVersionFn = std::mem::transmute(proc);
                    let mut info = std::mem::zeroed::<RtlOsVersionInfoW>();
                    info.dw_os_version_info_size =
                        u32::try_from(std::mem::size_of::<RtlOsVersionInfoW>()).unwrap_or(276);
                    if rtl_get_ver(&raw mut info) == 0 {
                        return info.dw_build_number;
                    }
                }
            }
            0
        }
        #[cfg(not(target_os = "windows"))]
        {
            0
        }
    })
}

/// Windows 10 2004 (Build 19041)+ supports `WDA_EXCLUDEFROMCAPTURE` (0x11); older builds use `WDA_MONITOR` (0x01).
#[must_use]
pub fn is_monitor_fallback_capture_shield() -> bool {
    let b = windows_os_build_number();
    b > 0 && b < 19_041
}

#[must_use]
pub const fn effective_capture_affinity_for_build(exclude: bool, build: u32) -> (u32, bool) {
    if !exclude {
        return (0, false);
    }
    if build == 0 || build >= 19_041 {
        (0x11, false)
    } else {
        (0x01, true)
    }
}

#[cfg(target_os = "windows")]
#[repr(C)]
struct AccentPolicy {
    accent_state: u32,
    accent_flags: u32,
    gradient_color: u32,
    animation_id: u32,
}

#[cfg(target_os = "windows")]
#[repr(C)]
struct WindowCompositionAttribData {
    attrib: u32,
    pv_data: *mut std::ffi::c_void,
    cb_data: usize,
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
unsafe fn apply_win10_acrylic_fallback(hwnd: HWND, dark: bool) -> bool {
    type SetWcaFn = unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> i32;
    let hmod = unsafe { GetModuleHandleA(c"user32.dll".as_ptr().cast()) };
    if hmod.is_null() {
        return false;
    }
    let Some(proc) = (unsafe { GetProcAddress(hmod, c"SetWindowCompositionAttribute".as_ptr().cast()) }) else {
        return false;
    };
    let set_wca: SetWcaFn = unsafe { std::mem::transmute(proc) };
    // ACCENT_ENABLE_ACRYLICBLURBEHIND = 4, WCA_ACCENT_POLICY = 19, gradient ABGR
    let mut policy = AccentPolicy {
        accent_state: 4,
        accent_flags: 2,
        gradient_color: if dark { 0xAA22_1410 } else { 0xCCFF_F8F5 },
        animation_id: 0,
    };
    let mut data = WindowCompositionAttribData {
        attrib: 19,
        pv_data: (&raw mut policy).cast(),
        cb_data: std::mem::size_of::<AccentPolicy>(),
    };
    unsafe { set_wca(hwnd, &raw mut data) != 0 }
}

/// Updates DWM immersive dark mode, backdrop kind (`Mica`/`Acrylic`/`Flat`), and Win10 acrylic tint fallback.
pub fn apply_window_appearance(
    window: &WebviewWindow,
    dark: bool,
    backdrop: crate::storage::profiles::BackdropKind,
) {
    let is_manager = window.label() == crate::windows_mgr::LABEL_MANAGER;
    if is_manager {
        if backdrop == crate::storage::profiles::BackdropKind::Flat {
            let bg = if dark {
                Color(11, 16, 32, 255)
            } else {
                Color(247, 249, 255, 255)
            };
            let _ = window.set_background_color(Some(bg));
        } else {
            // Allow WebView2 alpha to composite with DWM Mica/Acrylic behind Studio.
            let _ = window.set_background_color(Some(Color(0, 0, 0, 0)));
        }
    }

    #[cfg(target_os = "windows")]
    if let Ok(raw_hwnd) = window.hwnd() {
        let hwnd: HWND = raw_hwnd.0 as HWND;
        let dark_val: i32 = i32::from(dark);
        let backdrop_val: u32 = if is_manager {
            match backdrop {
                crate::storage::profiles::BackdropKind::Mica => DWMSBT_MAINWINDOW,
                crate::storage::profiles::BackdropKind::Acrylic => DWMSBT_TRANSIENTWINDOW,
                crate::storage::profiles::BackdropKind::Flat => 1, // DWMSBT_NONE
            }
        } else {
            // Transparent floating overlays draw their own themed surface in CSS;
            // keep DWM backdrop off so Chromium/WebView2 never shows a gray acrylic slab.
            1 // DWMSBT_NONE
        };
        #[allow(unsafe_code)]
        unsafe {
            if is_manager {
                let margins = if backdrop == crate::storage::profiles::BackdropKind::Flat {
                    MARGINS {
                        cxLeftWidth: 0,
                        cxRightWidth: 0,
                        cyTopHeight: 0,
                        cyBottomHeight: 0,
                    }
                } else {
                    MARGINS {
                        cxLeftWidth: -1,
                        cxRightWidth: -1,
                        cyTopHeight: -1,
                        cyBottomHeight: -1,
                    }
                };
                let _ = DwmExtendFrameIntoClientArea(hwnd, &raw const margins);
            }
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                (&raw const dark_val).cast(),
                4,
            );
            let hr = DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                (&raw const backdrop_val).cast(),
                4,
            );
            if hr != 0 && is_manager && backdrop != crate::storage::profiles::BackdropKind::Flat {
                let _ = apply_win10_acrylic_fallback(hwnd, dark);
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = (window, dark, backdrop);
}

/// Updates DWM immersive dark mode (and Win10 acrylic tint fallback) dynamically when the user toggles Dark/Light theme.
pub fn set_window_dark_mode(window: &WebviewWindow, dark: bool) {
    apply_window_appearance(window, dark, crate::storage::profiles::BackdropKind::Mica);
}

static CAPTURE_AFFINITY_CACHE: OnceLock<Mutex<HashMap<isize, (u32, u32)>>> = OnceLock::new();

pub fn clear_window_capture_cache(hwnd_raw: isize) {
    if hwnd_raw == 0 {
        return;
    }
    if let Some(map) = CAPTURE_AFFINITY_CACHE.get()
        && let Ok(mut guard) = map.lock()
    {
        guard.remove(&hwnd_raw);
    }
}

/// Returns `true` if the OS build falls back to `WDA_MONITOR` or any active window downgraded at runtime.
#[must_use]
pub fn any_window_using_monitor_fallback() -> bool {
    if is_monitor_fallback_capture_shield() {
        return true;
    }
    CAPTURE_AFFINITY_CACHE
        .get()
        .and_then(|map| map.lock().ok())
        .is_some_and(|guard| guard.values().any(|&(_, applied)| applied == 0x01))
}

/// Dynamically toggles `WDA_EXCLUDEFROMCAPTURE` (or `WDA_MONITOR` fallback on Win10 < 19041) on a window,
/// caching `(desired_affinity, applied_affinity)` per-HWND to avoid redundant DWM recomposition calls.
pub fn set_window_capture_exclusion(window: &WebviewWindow, exclude: bool) -> bool {
    #[cfg(target_os = "windows")]
    {
        let Ok(raw_hwnd) = window.hwnd() else {
            return false;
        };
        let hwnd_key = raw_hwnd.0 as isize;
        let hwnd: HWND = raw_hwnd.0 as HWND;
        let (affinity, _) = effective_capture_affinity_for_build(exclude, windows_os_build_number());
        let cache = CAPTURE_AFFINITY_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Ok(guard) = cache.lock()
            && let Some(&(cached_desired, _cached_applied)) = guard.get(&hwnd_key)
            && cached_desired == affinity
        {
            return true;
        }

        #[allow(unsafe_code)]
        unsafe {
            let mut applied_affinity = affinity;
            let mut ok = SetWindowDisplayAffinity(hwnd, affinity) != 0;
            if !ok && exclude && affinity == WDA_EXCLUDEFROMCAPTURE {
                applied_affinity = WDA_MONITOR;
                ok = SetWindowDisplayAffinity(hwnd, WDA_MONITOR) != 0;
            }
            if ok {
                if let Ok(mut guard) = cache.lock() {
                    guard.insert(hwnd_key, (affinity, applied_affinity));
                }
            } else {
                tracing::warn!(
                    hwnd = hwnd_key,
                    affinity = applied_affinity,
                    error = %std::io::Error::last_os_error(),
                    "SetWindowDisplayAffinity failed"
                );
            }
            ok
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (window, exclude);
        false
    }
}

#[cfg(target_os = "windows")]
const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
#[cfg(target_os = "windows")]
const DWMSBT_MAINWINDOW: u32 = 2; // Windows 11 Mica
#[cfg(target_os = "windows")]
const DWMSBT_TRANSIENTWINDOW: u32 = 3; // Windows 11 Transient Acrylic
#[cfg(target_os = "windows")]
const DWMWCP_ROUND: u32 = 2;
#[cfg(target_os = "windows")]
const WDA_MONITOR: u32 = 0x01;
#[cfg(target_os = "windows")]
const WDA_EXCLUDEFROMCAPTURE: u32 = 0x11;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackdropKind {
    None,
}

/// Applies full client-area DWM transparency, Win11 backdrop (with graceful Win10 fallback),
/// rounded corners, and optional capture exclusion shield. Returns `true` if native DWM blur succeeded
/// so CSS can avoid expensive double-blur stacking.
pub fn apply_window_chrome(
    window: &WebviewWindow,
    backdrop: BackdropKind,
    exclude_capture: bool,
) -> bool {
    // Prevent WebView2 white/black initialization flash on transparent surfaces.
    let _ = window.set_background_color(Some(Color(0, 0, 0, 0)));

    #[cfg(target_os = "windows")]
    {
        let Ok(raw_hwnd) = window.hwnd() else {
            return false;
        };
        let hwnd: HWND = raw_hwnd.0 as HWND;
        let dark_mode: i32 = 1;
        let corner_pref: u32 = DWMWCP_ROUND;
        let backdrop_val: u32 = match backdrop {
            BackdropKind::None => 1, // DWMSBT_NONE
        };
        let glass_margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };

        #[allow(unsafe_code)]
        unsafe {
            let _ = DwmExtendFrameIntoClientArea(hwnd, &raw const glass_margins);
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                (&raw const dark_mode).cast(),
                4,
            );
            // Fails harmlessly on Windows 10 builds < 22000; glass CSS remains clean fallback.
            let corner_hr = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                (&raw const corner_pref).cast(),
                4,
            );
            let backdrop_hr = DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                (&raw const backdrop_val).cast(),
                4,
            );
            let _ = (corner_hr, backdrop_hr);
            let active = false;
            let hwnd_key = raw_hwnd.0 as isize;
            let cache = CAPTURE_AFFINITY_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
            if exclude_capture {
                let (affinity, _) =
                    effective_capture_affinity_for_build(true, windows_os_build_number());
                let mut applied = affinity;
                let mut ok = SetWindowDisplayAffinity(hwnd, affinity) != 0;
                if !ok && affinity == WDA_EXCLUDEFROMCAPTURE {
                    applied = WDA_MONITOR;
                    ok = SetWindowDisplayAffinity(hwnd, WDA_MONITOR) != 0;
                }
                if ok {
                    if let Ok(mut guard) = cache.lock() {
                        guard.insert(hwnd_key, (affinity, applied));
                    }
                } else {
                    let err = std::io::Error::last_os_error();
                    tracing::warn!(error = %err, "SetWindowDisplayAffinity failed");
                }
            } else if let Ok(mut guard) = cache.lock() {
                guard.insert(hwnd_key, (0, 0));
            }
            active
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (window, backdrop, exclude_capture);
        false
    }
}

/// Syncs `WebView2` controller visibility and memory target cleanly when `popup` is hidden or shown,
/// without suspending the renderer (`TrySuspend` drops GPU compositor surfaces and causes gray reopen frames).
pub fn set_webview_low_memory(window: &WebviewWindow, low: bool) {
    apply_webview_low_memory(window, low, None);
}

pub fn set_webview_low_memory_for_guard(
    window: &WebviewWindow,
    low: bool,
    guard: std::sync::Arc<crate::popup_win32::PopupRuntimeGuard>,
) {
    apply_webview_low_memory(window, low, Some(guard));
}

fn apply_webview_low_memory(
    window: &WebviewWindow,
    low: bool,
    guard: Option<std::sync::Arc<crate::popup_win32::PopupRuntimeGuard>>,
) {
    #[cfg(target_os = "windows")]
    {
        use std::sync::atomic::Ordering;
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL, ICoreWebView2_3, ICoreWebView2_19,
        };
        use windows_core::Interface;

        if let Err(err) = window.with_webview(move |webview| {
            let effective_low = guard
                .as_ref()
                .map_or(low, |g| !g.visible.load(Ordering::Acquire));
            #[allow(unsafe_code)]
            unsafe {
                let controller = webview.controller();
                if let Err(e) = controller.SetIsVisible(!effective_low) {
                    tracing::warn!(error = %e, low = effective_low, "WebView2 SetIsVisible failed");
                }
                if !effective_low {
                    let _ = controller.NotifyParentWindowPositionChanged();
                }

                let Ok(core) = controller.CoreWebView2() else {
                    tracing::warn!("CoreWebView2 unavailable for memory management");
                    return;
                };

                if let Ok(v19) = core.cast::<ICoreWebView2_19>() {
                    let level = if effective_low {
                        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
                    } else {
                        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
                    };
                    if let Err(e) = v19.SetMemoryUsageTargetLevel(level) {
                        tracing::warn!(error = %e, low = effective_low, "SetMemoryUsageTargetLevel failed");
                    }
                }

                if !effective_low && let Ok(v3) = core.cast::<ICoreWebView2_3>() {
                    let _ = v3.Resume();
                }
            }
            tracing::debug!(
                low = effective_low,
                "WebView2 SetIsVisible + MemoryUsageTargetLevel applied"
            );
        }) {
            tracing::warn!(error = %err, "Failed to access WebView2 controller");
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (window, low, guard);
    }
}
