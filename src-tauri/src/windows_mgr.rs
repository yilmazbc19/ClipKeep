use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use crate::error::{PanomError, PanomResult};
use crate::input::system_guard::physical_cursor_pos;
use crate::popup_win32::{
    AnchorSource, PopupKeyAction, compute_hud_bounds, install_noactivate_chrome,
    is_hwnd_foreground_or_child, is_hwnd_visible_and_unminimized,
    position_and_show_hud_noactivate, position_and_show_noactivate_sized,
    position_and_show_picker_noactivate, resize_hud_noactivate, resize_picker_noactivate,
    move_popup_noactivate_delta, resize_popup_noactivate, set_ghost_peek_mode, set_search_focus_mode,
};
use crate::state::{AppState, POPUP_IDLE_DESTROY_SECS};
use crate::win32_backdrop::{
    BackdropKind, apply_window_chrome, set_webview_low_memory, set_webview_low_memory_for_guard,
};

pub const LABEL_MANAGER: &str = "manager";
pub const LABEL_POPUP: &str = "popup";
pub const LABEL_QUEUE_HUD: &str = "queue_hud";
pub const LABEL_SNIPPET_PICKER: &str = "snippet_picker";

fn apply_saved_appearance(window: &WebviewWindow, state: &AppState) {
    let appearance = state.system_runtime.appearance();
    let dark = appearance.theme != crate::storage::profiles::ThemeMode::Light;
    crate::win32_backdrop::apply_window_appearance(window, dark, appearance.backdrop);
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowKind {
    Popup,
    Manager,
    QueueHud,
    SnippetPicker,
}

#[must_use]
pub fn localized_window_title(kind: WindowKind, locale: &str) -> &'static str {
    let code = locale.trim().to_ascii_lowercase();
    let lang = code.split(['-', '_']).next().unwrap_or("en");
    match (kind, lang) {
        (WindowKind::Manager, "tr") => "Panom Windows Stüdyo",
        (WindowKind::Manager, "ru") => "Panom Windows Студия",
        (WindowKind::Manager, "zh") => "Panom Windows 工作室",
        (WindowKind::Manager, "ar") => "استوديو Panom لنظام Windows",
        (WindowKind::Manager, "hi") => "Panom Windows स्टूडियो",
        (WindowKind::Manager, "ja") => "Panom Windows スタジオ",
        (WindowKind::Manager, "ko") => "Panom Windows 스튜디오",
        (WindowKind::Manager, _) => "Panom Windows Studio",

        (WindowKind::Popup, "zh") => "Panom 迷你面板",
        (WindowKind::Popup, "ar") => "Panom المصغر",
        (WindowKind::Popup, "hi") => "Panom मिनी",
        (WindowKind::Popup, "ja") => "Panom ミニ",
        (WindowKind::Popup, "ko") => "Panom 미니",
        (WindowKind::Popup, "ru") => "Panom Мини",
        (WindowKind::Popup, _) => "Panom Mini",

        (WindowKind::QueueHud, "tr") => "Panom Kuyruk HUD",
        (WindowKind::QueueHud, "de") => "Panom Warteschlangen-HUD",
        (WindowKind::QueueHud, "fr") => "Panom File d'attente HUD",
        (WindowKind::QueueHud, "es") => "Panom Cola HUD",
        (WindowKind::QueueHud, "it") => "Panom Coda HUD",
        (WindowKind::QueueHud, "pt") => "Panom Fila HUD",
        (WindowKind::QueueHud, "ru") => "Panom Очередь HUD",
        (WindowKind::QueueHud, "zh") => "Panom 粘贴队列 HUD",
        (WindowKind::QueueHud, "ar") => "قائمة انتظار لصق Panom",
        (WindowKind::QueueHud, "hi") => "Panom पेस्ट कतार HUD",
        (WindowKind::QueueHud, "ja") => "Panom ペーストキュー HUD",
        (WindowKind::QueueHud, "ko") => "Panom 붙여넣기 대기열 HUD",
        (WindowKind::QueueHud, _) => "Panom Queue HUD",

        (WindowKind::SnippetPicker, "tr") => "Panom Kısaltma Seçici",
        (WindowKind::SnippetPicker, "de") => "Panom Snippet-Auswahl",
        (WindowKind::SnippetPicker, "fr") => "Sélecteur d'abréviations Panom",
        (WindowKind::SnippetPicker, "es") => "Selector de atajos Panom",
        (WindowKind::SnippetPicker, "it") => "Selettore snippet Panom",
        (WindowKind::SnippetPicker, "pt") => "Seletor de snippets Panom",
        (WindowKind::SnippetPicker, "ru") => "Выбор сниппетов Panom",
        (WindowKind::SnippetPicker, "zh") => "Panom 短语选择器",
        (WindowKind::SnippetPicker, "ar") => "منتقي اختصارات Panom",
        (WindowKind::SnippetPicker, "hi") => "Panom स्निपेट पिकर",
        (WindowKind::SnippetPicker, "ja") => "Panom スニペット選択",
        (WindowKind::SnippetPicker, "ko") => "Panom 스니펫 선택기",
        (WindowKind::SnippetPicker, _) => "Panom Snippet Picker",
    }
}

pub fn sync_window_titles(app: &AppHandle) {
    let locale = app
        .try_state::<AppState>()
        .map_or_else(|| "en".to_owned(), |s| s.ui_locale());
    for (label, kind) in [
        (LABEL_MANAGER, WindowKind::Manager),
        (LABEL_POPUP, WindowKind::Popup),
        (LABEL_QUEUE_HUD, WindowKind::QueueHud),
        (LABEL_SNIPPET_PICKER, WindowKind::SnippetPicker),
    ] {
        if let Some(win) = app.get_webview_window(label) {
            let _ = win.set_title(localized_window_title(kind, &locale));
        }
    }
}

#[must_use]
pub fn list_open_windows(app: &AppHandle) -> Vec<String> {
    app.webview_windows().keys().cloned().collect()
}

pub fn open_window(app: &AppHandle, kind: WindowKind) -> PanomResult<()> {
    match kind {
        WindowKind::Manager => open_manager(app),
        WindowKind::Popup => show_popup(app),
        WindowKind::QueueHud => open_queue_hud(app),
        WindowKind::SnippetPicker => open_snippet_picker(app),
    }
}

pub fn open_manager(app: &AppHandle) -> PanomResult<()> {
    crate::updater::maybe_check_on_window_open(app.clone());
    let state = app.state::<AppState>();
    let locale = state.ui_locale();
    let title = localized_window_title(WindowKind::Manager, &locale);
    if let Some(win) = app.get_webview_window(LABEL_MANAGER) {
        let _ = win.set_title(title);
        apply_saved_appearance(&win, &state);
        set_webview_low_memory(&win, false);
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        let _ = sync_all_windows_capture_shield_cached(app);
        return Ok(());
    }

    let win = WebviewWindowBuilder::new(
        app,
        LABEL_MANAGER,
        WebviewUrl::App("index.html?view=manager".into()),
    )
    .title(title)
    .inner_size(1340.0, 840.0)
    .min_inner_size(360.0, 480.0)
    .center()
    .disable_drag_drop_handler()
    .data_directory(state.paths.webview2_dir.clone())
    .build()
    .map_err(|e| PanomError::Window(e.to_string()))?;

    apply_saved_appearance(&win, &state);
    set_webview_low_memory(&win, false);
    state.dwm_backdrop_active.store(false, Ordering::Release);
    let _ = sync_all_windows_capture_shield_cached(app);
    let _ = win.unminimize();
    let _ = win.show();
    let _ = win.set_focus();
    Ok(())
}

fn popup_hwnd_raw(win: &WebviewWindow) -> isize {
    win.hwnd().map_or(0, |h| h.0 as isize)
}

#[must_use]
pub fn popup_hwnd_raw_by_app(app: &AppHandle) -> isize {
    app.get_webview_window(LABEL_POPUP)
        .map_or(0, |w| popup_hwnd_raw(&w))
}

#[must_use]
pub fn is_popup_actually_visible(app: &AppHandle) -> bool {
    let Some(win) = app.get_webview_window(LABEL_POPUP) else {
        return false;
    };
    let hwnd = popup_hwnd_raw(&win);
    is_hwnd_visible_and_unminimized(hwnd) && win.is_visible().unwrap_or(true)
}

#[must_use]
pub fn is_popup_foreground(app: &AppHandle) -> bool {
    let hwnd = popup_hwnd_raw_by_app(app);
    is_hwnd_foreground_or_child(hwnd)
}

/// Speculatively warms the hidden popup `WebView2` during `FAZ-01` `140 ms` prefetch if previously destroyed.
pub fn prewarm_popup_if_missing(app: &AppHandle) {
    let state = app.state::<AppState>();
    let _op = state
        .popup_op_lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if app.get_webview_window(LABEL_POPUP).is_some() {
        return;
    }
    if state.popup_prewarming.swap(true, Ordering::AcqRel) {
        return;
    }
    if let Ok(win) = build_popup_window(app, &state) {
        let dwm_ok = apply_window_chrome(&win, BackdropKind::None, true);
        apply_saved_appearance(&win, &state);
        state.dwm_backdrop_active.store(dwm_ok, Ordering::Release);
        install_noactivate_chrome(popup_hwnd_raw(&win), &state.popup_guard);
        state.mark_popup_hidden_now();
        tracing::debug!("FAZ-03 Popup WebView2 pre-warmed from 140 ms prefetch hint");
    }
    state.popup_prewarming.store(false, Ordering::Release);
}

pub fn show_popup(app: &AppHandle) -> PanomResult<()> {
    let state = app.state::<AppState>();
    let (mut anchor, target_hwnd) = state.current_popup_anchor();
    if anchor.cursor_x == 0 && anchor.cursor_y == 0 {
        let (cx, cy) = physical_cursor_pos();
        anchor.cursor_x = cx;
        anchor.cursor_y = cy;
    }
    show_popup_at(app, anchor, target_hwnd)
}

pub fn show_popup_at(app: &AppHandle, anchor: AnchorSource, target_hwnd: isize) -> PanomResult<()> {
    let state = app.state::<AppState>();
    let _op = state
        .popup_op_lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // Advance generation before showing so a concurrent reaper tick cannot destroy this window.
    state.clear_popup_hidden_mark();
    crate::updater::maybe_check_on_window_open(app.clone());

    let win = if let Some(existing) = app.get_webview_window(LABEL_POPUP) {
        let locale = state.ui_locale();
        let _ = existing.set_title(localized_window_title(WindowKind::Popup, &locale));
        apply_saved_appearance(&existing, &state);
        existing
    } else {
        let created = build_popup_window(app, &state)?;
        let dwm_ok = apply_window_chrome(&created, BackdropKind::None, true);
        apply_saved_appearance(&created, &state);
        state.dwm_backdrop_active.store(dwm_ok, Ordering::Release);
        created
    };
    if !win.is_visible().unwrap_or(false) && state.security_config().start_popup_blurred {
        state.privacy_blur.set(true);
        let _ = win.emit("panom://privacy-blur-changed", true);
    }

    let hwnd = popup_hwnd_raw(&win);
    let _ = sync_all_windows_capture_shield_cached(app);
    install_noactivate_chrome(hwnd, &state.popup_guard);
    set_ghost_peek_mode(hwnd, &state.popup_guard, false);
    state.popup_guard.visible.store(true, Ordering::Release);
    set_webview_low_memory_for_guard(&win, false, Arc::clone(&state.popup_guard));
    let app_cfg = state.system_runtime.appearance();
    let (dw, dh) = crate::popup_win32::resolve_popup_dimensions(
        &app_cfg.popup_size,
        app_cfg.popup_custom_width,
        app_cfg.popup_custom_height,
    );
    let pinned_pos = if app_cfg.popup_pinned_position {
        app_cfg.popup_custom_x.zip(app_cfg.popup_custom_y)
    } else {
        None
    };
    let placement = position_and_show_noactivate_sized(
        hwnd,
        anchor,
        target_hwnd,
        &state.popup_guard,
        dw,
        dh,
        pinned_pos,
    );
    install_noactivate_chrome(hwnd, &state.popup_guard);

    arm_popup_keyboard_handler(app, &state);

    tracing::debug!(
        x = placement.x,
        y = placement.y,
        w = placement.width,
        h = placement.height,
        scale = placement.monitor_scale,
        target_hwnd,
        "FAZ-03 No-activate popup shown"
    );
    Ok(())
}

fn arm_popup_keyboard_handler(app: &AppHandle, state: &AppState) {
    let kbd_app = app.clone();
    state.popup_kbd.arm(
        Arc::clone(&state.popup_guard),
        Arc::new(move |action| {
            let h = kbd_app.clone();
            match action {
                PopupKeyAction::Escape => {
                    let _ = hide_popup(&h);
                }
                PopupKeyAction::FocusSearch => {
                    set_popup_search_focus(&h, true);
                    let _ = h.emit_to(LABEL_POPUP, "panom://popup-focus-search", ());
                }
                PopupKeyAction::TogglePrivacyBlur => {
                    let st = h.state::<AppState>();
                    let next = st.privacy_blur.toggle();
                    if !h.webview_windows().is_empty() {
                        let _ = h.emit("panom://privacy-blur-changed", next);
                        let _ = h.emit("panom://security-updated", ());
                    }
                }
                PopupKeyAction::PasteSlot {
                    slot_index,
                    plain_text_only,
                    with_enter,
                } => {
                    #[derive(Clone, Serialize)]
                    #[serde(rename_all = "camelCase")]
                    struct QuickSlotEvent {
                        slot_index: usize,
                        plain_text_only: bool,
                        with_enter: bool,
                    }
                    if !h.webview_windows().is_empty() {
                        let _ = h.emit_to(
                            LABEL_POPUP,
                            "panom://popup-quick-slot",
                            QuickSlotEvent {
                                slot_index,
                                plain_text_only,
                                with_enter,
                            },
                        );
                    }
                }
                PopupKeyAction::ArrowUp
                | PopupKeyAction::ArrowDown
                | PopupKeyAction::ResizeShorter
                | PopupKeyAction::ResizeTaller
                | PopupKeyAction::PrevCategory
                | PopupKeyAction::NextCategory
                | PopupKeyAction::SwitchTab
                | PopupKeyAction::CopySelected
                | PopupKeyAction::QuickEditSelected
                | PopupKeyAction::JumpCategory { .. }
                | PopupKeyAction::ShiftArrowUp
                | PopupKeyAction::ShiftArrowDown
                | PopupKeyAction::Home
                | PopupKeyAction::End
                | PopupKeyAction::Back
                | PopupKeyAction::TogglePeek
                | PopupKeyAction::TogglePinSelected
                | PopupKeyAction::TrashSelected
                | PopupKeyAction::SaveClipAsNote
                | PopupKeyAction::PasteAllBlocks
                | PopupKeyAction::StartTabChain
                | PopupKeyAction::Confirm { .. } => {
                    #[derive(Clone, Serialize)]
                    #[serde(rename_all = "camelCase")]
                    struct PopupNavEvent {
                        action: &'static str,
                        plain_text_only: bool,
                        with_enter: bool,
                        slot_index: Option<usize>,
                    }
                    let (act, plain, enter, slot) = match action {
                        PopupKeyAction::ArrowUp => ("arrowUp", false, false, None),
                        PopupKeyAction::ArrowDown => ("arrowDown", false, false, None),
                        PopupKeyAction::ResizeShorter => ("resizeShorter", false, false, None),
                        PopupKeyAction::ResizeTaller => ("resizeTaller", false, false, None),
                        PopupKeyAction::ShiftArrowUp => ("shiftArrowUp", false, false, None),
                        PopupKeyAction::ShiftArrowDown => ("shiftArrowDown", false, false, None),
                        PopupKeyAction::PrevCategory => ("prevCategory", false, false, None),
                        PopupKeyAction::NextCategory => ("nextCategory", false, false, None),
                        PopupKeyAction::SwitchTab => ("switchTab", false, false, None),
                        PopupKeyAction::CopySelected => ("copySelected", false, false, None),
                        PopupKeyAction::QuickEditSelected => ("quickEdit", false, false, None),
                        PopupKeyAction::JumpCategory { index } => {
                            ("jumpCategory", false, false, Some(index))
                        }
                        PopupKeyAction::Home => ("home", false, false, None),
                        PopupKeyAction::End => ("end", false, false, None),
                        PopupKeyAction::Back => ("back", false, false, None),
                        PopupKeyAction::TogglePeek => ("togglePeek", false, false, None),
                        PopupKeyAction::TogglePinSelected => ("togglePin", false, false, None),
                        PopupKeyAction::TrashSelected => ("trash", false, false, None),
                        PopupKeyAction::SaveClipAsNote => ("saveNote", false, false, None),
                        PopupKeyAction::PasteAllBlocks => ("pasteAll", false, false, None),
                        PopupKeyAction::StartTabChain => ("tabChain", false, false, None),
                        PopupKeyAction::Confirm {
                            plain_text_only,
                            with_enter,
                        } => ("confirm", plain_text_only, with_enter, None),
                        _ => ("", false, false, None),
                    };
                    if !act.is_empty() && !h.webview_windows().is_empty() {
                        let _ = h.emit_to(
                            LABEL_POPUP,
                            "panom://popup-nav-key",
                            PopupNavEvent {
                                action: act,
                                plain_text_only: plain,
                                with_enter: enter,
                                slot_index: slot,
                            },
                        );
                    }
                }
            }
        }),
    );
}

pub fn hide_popup(app: &AppHandle) -> PanomResult<()> {
    let state = app.state::<AppState>();
    let _op = state
        .popup_op_lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    state.popup_kbd.disarm();
    state.clear_window_sensitive(LABEL_POPUP);
    let was_search_focused = state
        .popup_guard
        .search_focus_active
        .load(Ordering::Acquire);
    if let Some(win) = app.get_webview_window(LABEL_POPUP) {
        let hwnd = popup_hwnd_raw(&win);
        if was_search_focused {
            set_search_focus_mode(hwnd, &state.popup_guard, false);
        }
        state.popup_guard.mark_hidden();
        set_ghost_peek_mode(hwnd, &state.popup_guard, false);
        #[cfg(target_os = "windows")]
        if hwnd != 0 {
            use windows_sys::Win32::Foundation::HWND;
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                SW_HIDE, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
                SetWindowPos, ShowWindow,
            };
            #[allow(unsafe_code)]
            unsafe {
                let h = hwnd as HWND;
                let _ = SetWindowPos(
                    h,
                    std::ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_HIDEWINDOW,
                );
                let _ = ShowWindow(h, SW_HIDE);
            }
        }
        let _ = win.emit("panom://popup-hidden", ());
        win.hide().map_err(|e| PanomError::Window(e.to_string()))?;
        set_webview_low_memory_for_guard(&win, true, Arc::clone(&state.popup_guard));
        crate::system_win32::trim_process_working_set();
        state.mark_popup_hidden_now();
        tracing::info!("Popup hidden and switched to Low-RAM suspend state");
    } else {
        state.popup_guard.mark_hidden();
    }
    let manager_hidden = !app
        .get_webview_window(LABEL_MANAGER)
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false);
    if manager_hidden
        && state.security_config().hello_reauth_policy
            == crate::security_win32::HelloReauthPolicy::Always
        && let Some(engine) = state.storage_engine_handle()
        && engine.lock_if_unlocked_via_hello()
    {
        crate::clear_sensitive_clipboard_and_session(app);
        crate::commands::sync_snippets_from_app(app);
        let _ = sync_all_windows_capture_shield_cached(app);
        if !app.webview_windows().is_empty() {
            let _ = app.emit("panom://vault-locked", ());
            let _ = app.emit("panom://security-updated", ());
        }
        tracing::info!("FAZ-10 HelloReauthPolicy::Always re-locked vault and wiped session RAM on popup hide");
    }
    Ok(())
}

pub fn destroy_popup_immediately(app: &AppHandle) {
    let state = app.state::<AppState>();
    let _op = state
        .popup_op_lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    state.popup_kbd.disarm();
    state.popup_guard.mark_hidden();
    state.clear_window_sensitive(LABEL_POPUP);
    if let Some(popup) = app.get_webview_window(LABEL_POPUP) {
        crate::win32_backdrop::clear_window_capture_cache(popup_hwnd_raw(&popup));
        let _ = popup.destroy();
        tracing::info!("Popup WebView2 destroyed immediately for panic security");
    }
}

pub fn set_popup_search_focus(app: &AppHandle, enabled: bool) {
    let state = app.state::<AppState>();
    let hwnd = app
        .get_webview_window(LABEL_POPUP)
        .map_or(0, |w| popup_hwnd_raw(&w));
    set_search_focus_mode(hwnd, &state.popup_guard, enabled);
}

pub fn set_popup_ghost_peek(app: &AppHandle, enabled: bool) {
    let state = app.state::<AppState>();
    let hwnd = app
        .get_webview_window(LABEL_POPUP)
        .map_or(0, |w| popup_hwnd_raw(&w));
    set_ghost_peek_mode(hwnd, &state.popup_guard, enabled);
}

pub fn open_queue_hud(app: &AppHandle) -> PanomResult<()> {
    let state = app.state::<AppState>();
    let (cx, cy) = physical_cursor_pos();
    let target_hwnd = state
        .last_detection_decision()
        .map_or(0, |d| d.target_hwnd);

    if let Some(win) = app.get_webview_window(LABEL_QUEUE_HUD) {
        let locale = state.ui_locale();
        let _ = win.set_title(localized_window_title(WindowKind::QueueHud, &locale));
        apply_saved_appearance(&win, &state);
        let hwnd = popup_hwnd_raw(&win);
        install_noactivate_chrome(hwnd, &state.queue_hud_guard);
        position_and_show_hud_noactivate(hwnd, cx, cy, target_hwnd, &state.queue_hud_guard);
        set_webview_low_memory(&win, false);
        let _ = sync_all_windows_capture_shield_cached(app);
        return Ok(());
    }

    let (_, _, phys_w, phys_h, scale) = compute_hud_bounds(cx, cy);
    let log_w = (f64::from(phys_w) / scale).clamp(240.0, 316.0);
    let log_h = (f64::from(phys_h) / scale).clamp(110.0, 260.0);

    let locale = state.ui_locale();
    let win = WebviewWindowBuilder::new(
        app,
        LABEL_QUEUE_HUD,
        WebviewUrl::App("index.html?view=queue_hud".into()),
    )
    .title(localized_window_title(WindowKind::QueueHud, &locale))
    .inner_size(log_w, log_h)
    .min_inner_size(240.0, 84.0)
    .max_inner_size(340.0, 480.0)
    .visible(false)
    .decorations(false)
    .transparent(true)
    .always_on_top(true)
    .skip_taskbar(true)
    .focused(false)
    .resizable(true)
    .disable_drag_drop_handler()
    .data_directory(state.paths.webview2_dir.clone())
    .build()
    .map_err(|e| PanomError::Window(e.to_string()))?;

    let hwnd = popup_hwnd_raw(&win);
    let _ = apply_window_chrome(&win, BackdropKind::None, true);
    apply_saved_appearance(&win, &state);
    install_noactivate_chrome(hwnd, &state.queue_hud_guard);
    position_and_show_hud_noactivate(hwnd, cx, cy, target_hwnd, &state.queue_hud_guard);
    set_webview_low_memory(&win, false);
    let _ = sync_all_windows_capture_shield_cached(app);
    Ok(())
}

pub fn resize_queue_hud(app: &AppHandle, logical_height: f64) {
    if let Some(win) = app.get_webview_window(LABEL_QUEUE_HUD) {
        let hwnd = popup_hwnd_raw(&win);
        let (cx, cy) = physical_cursor_pos();
        resize_hud_noactivate(hwnd, cx, cy, logical_height);
    }
}

pub fn set_queue_hud_prompt_focus(app: &AppHandle, enabled: bool) {
    let state = app.state::<AppState>();
    let hwnd = app
        .get_webview_window(LABEL_QUEUE_HUD)
        .map_or(0, |w| popup_hwnd_raw(&w));
    set_search_focus_mode(hwnd, &state.queue_hud_guard, enabled);
}

pub fn close_queue_hud(app: &AppHandle) -> PanomResult<()> {
    let state = app.state::<AppState>();
    state.clear_window_sensitive(LABEL_QUEUE_HUD);
    state.queue_hud_guard.mark_hidden();
    if let Some(win) = app.get_webview_window(LABEL_QUEUE_HUD) {
        crate::win32_backdrop::clear_window_capture_cache(popup_hwnd_raw(&win));
        win.destroy()
            .map_err(|e| PanomError::Window(e.to_string()))?;
    }
    Ok(())
}

#[must_use]
pub fn snippet_picker_hwnd_raw_by_app(app: &AppHandle) -> isize {
    app.get_webview_window(LABEL_SNIPPET_PICKER)
        .map_or(0, |w| popup_hwnd_raw(&w))
}

fn estimate_picker_desired_height(session: &crate::snippets::SnippetPickerSession) -> f64 {
    if !session.prompt_fields.is_empty() {
        let rows = f64::from(u16::try_from(session.prompt_fields.len()).unwrap_or(1).min(5));
        return (116.0 + rows * 58.0).clamp(160.0, 420.0);
    }
    let cands = f64::from(
        u16::try_from(session.candidates.len())
            .unwrap_or(1)
            .clamp(1, 6),
    );
    (82.0 + cands * 48.0).clamp(140.0, 400.0)
}

pub fn set_snippet_picker_prompt_focus(app: &AppHandle, enabled: bool) {
    let state = app.state::<AppState>();
    let hwnd = snippet_picker_hwnd_raw_by_app(app);
    set_search_focus_mode(hwnd, &state.snippet_picker_guard, enabled);
}

pub fn resize_snippet_picker(app: &AppHandle, logical_height: f64) {
    let state = app.state::<AppState>();
    if let Some(win) = app.get_webview_window(LABEL_SNIPPET_PICKER) {
        let hwnd = popup_hwnd_raw(&win);
        let (cx, cy) = physical_cursor_pos();
        let target_hwnd = state.snippet_engine.picker_session().target_hwnd;
        let anchor = crate::snippets::hook_win32::resolve_picker_anchor_for_target(
            target_hwnd,
            cx,
            cy,
        );
        resize_picker_noactivate(hwnd, anchor, logical_height, &state.snippet_picker_guard);
    }
}

#[allow(clippy::too_many_lines)]
pub fn open_snippet_picker(app: &AppHandle) -> PanomResult<()> {
    let state = app.state::<AppState>();
    let (cx, cy) = physical_cursor_pos();
    let session = state.snippet_engine.picker_session();
    let target_hwnd = session.target_hwnd;
    let anchor = crate::snippets::hook_win32::resolve_picker_anchor_for_target(target_hwnd, cx, cy);
    let desired_log_h = estimate_picker_desired_height(&session);
    let has_prompts = !session.prompt_fields.is_empty();

    if let Some(win) = app.get_webview_window(LABEL_SNIPPET_PICKER) {
        let locale = state.ui_locale();
        let _ = win.set_title(localized_window_title(WindowKind::SnippetPicker, &locale));
        apply_saved_appearance(&win, &state);
        let hwnd = popup_hwnd_raw(&win);
        install_noactivate_chrome(hwnd, &state.snippet_picker_guard);
        position_and_show_picker_noactivate(
            hwnd,
            anchor,
            target_hwnd,
            desired_log_h,
            &state.snippet_picker_guard,
        );
        set_webview_low_memory(&win, false);
        if has_prompts {
            set_search_focus_mode(hwnd, &state.snippet_picker_guard, true);
        }
        let _ = sync_all_windows_capture_shield_cached(app);
        arm_snippet_picker_kbd(app, &state);
        return Ok(());
    }

    let locale = state.ui_locale();
    let win = WebviewWindowBuilder::new(
        app,
        LABEL_SNIPPET_PICKER,
        WebviewUrl::App("index.html?view=snippet_picker".into()),
    )
    .title(localized_window_title(WindowKind::SnippetPicker, &locale))
    .inner_size(316.0, desired_log_h)
    .min_inner_size(240.0, 120.0)
    .max_inner_size(340.0, 480.0)
    .visible(false)
    .decorations(false)
    .transparent(true)
    .always_on_top(true)
    .skip_taskbar(true)
    .focused(false)
    .resizable(true)
    .disable_drag_drop_handler()
    .data_directory(state.paths.webview2_dir.clone())
    .build()
    .map_err(|e| PanomError::Window(e.to_string()))?;

    let hwnd = popup_hwnd_raw(&win);
    let _ = apply_window_chrome(&win, BackdropKind::None, true);
    apply_saved_appearance(&win, &state);
    install_noactivate_chrome(hwnd, &state.snippet_picker_guard);
    position_and_show_picker_noactivate(
        hwnd,
        anchor,
        target_hwnd,
        desired_log_h,
        &state.snippet_picker_guard,
    );
    set_webview_low_memory(&win, false);
    if has_prompts {
        set_search_focus_mode(hwnd, &state.snippet_picker_guard, true);
    }
    let _ = sync_all_windows_capture_shield_cached(app);
    arm_snippet_picker_kbd(app, &state);
    Ok(())
}

fn arm_snippet_picker_kbd(app: &AppHandle, state: &AppState) {
    #[derive(Clone, Serialize)]
    #[serde(rename_all = "camelCase")]
    struct PickerKeyEvent {
        action: &'static str,
        slot_index: Option<usize>,
    }

    let kbd_app = app.clone();
    state.snippet_picker_kbd.arm_picker(
        Arc::clone(&state.snippet_picker_guard),
        Arc::new(move |action| {
            let h = kbd_app.clone();
            match action {
                PopupKeyAction::Escape => {
                    if let Some(st) = h.try_state::<AppState>() {
                        st.snippet_engine.set_picker_session(None);
                    }
                    let _ = close_snippet_picker(&h);
                }
                PopupKeyAction::TogglePrivacyBlur => {
                    let st = h.state::<AppState>();
                    let next = st.privacy_blur.toggle();
                    if !h.webview_windows().is_empty() {
                        let _ = h.emit("panom://privacy-blur-changed", next);
                        let _ = h.emit("panom://security-updated", ());
                    }
                }
                PopupKeyAction::ArrowUp => {
                    if !h.webview_windows().is_empty() {
                        let _ = h.emit(
                            "panom://snippet-picker-key",
                            PickerKeyEvent {
                                action: "arrowUp",
                                slot_index: None,
                            },
                        );
                    }
                }
                PopupKeyAction::ArrowDown => {
                    if !h.webview_windows().is_empty() {
                        let _ = h.emit(
                            "panom://snippet-picker-key",
                            PickerKeyEvent {
                                action: "arrowDown",
                                slot_index: None,
                            },
                        );
                    }
                }
                PopupKeyAction::Confirm { .. } => {
                    if !h.webview_windows().is_empty() {
                        let _ = h.emit(
                            "panom://snippet-picker-key",
                            PickerKeyEvent {
                                action: "confirm",
                                slot_index: None,
                            },
                        );
                    }
                }
                PopupKeyAction::PasteSlot { slot_index, .. } => {
                    if !h.webview_windows().is_empty() {
                        let _ = h.emit(
                            "panom://snippet-picker-key",
                            PickerKeyEvent {
                                action: "slot",
                                slot_index: Some(slot_index),
                            },
                        );
                    }
                }
                PopupKeyAction::FocusSearch
                | PopupKeyAction::PrevCategory
                | PopupKeyAction::NextCategory
                | PopupKeyAction::SwitchTab
                | PopupKeyAction::CopySelected
                | PopupKeyAction::QuickEditSelected
                | PopupKeyAction::JumpCategory { .. }
                | PopupKeyAction::ShiftArrowUp
                | PopupKeyAction::ShiftArrowDown
                | PopupKeyAction::Home
                | PopupKeyAction::End
                | PopupKeyAction::Back
                | PopupKeyAction::TogglePeek
                | PopupKeyAction::TogglePinSelected
                | PopupKeyAction::TrashSelected
                | PopupKeyAction::SaveClipAsNote
                | PopupKeyAction::PasteAllBlocks
                | PopupKeyAction::StartTabChain
                | PopupKeyAction::ResizeShorter
                | PopupKeyAction::ResizeTaller => {}
            }
        }),
    );
}

pub fn close_snippet_picker(app: &AppHandle) -> PanomResult<()> {
    let state = app.state::<AppState>();
    state.snippet_picker_kbd.disarm();
    state.clear_window_sensitive(LABEL_SNIPPET_PICKER);
    let was_prompt_focused = state
        .snippet_picker_guard
        .search_focus_active
        .load(Ordering::Acquire);
    if let Some(win) = app.get_webview_window(LABEL_SNIPPET_PICKER) {
        let locale = state.ui_locale();
        let _ = win.set_title(localized_window_title(WindowKind::SnippetPicker, &locale));
        apply_saved_appearance(&win, &state);
        let hwnd = popup_hwnd_raw(&win);
        if was_prompt_focused {
            set_search_focus_mode(hwnd, &state.snippet_picker_guard, false);
        }
        state.snippet_picker_guard.mark_hidden();
        crate::win32_backdrop::clear_window_capture_cache(hwnd);
        win.destroy()
            .map_err(|e| PanomError::Window(e.to_string()))?;
    } else {
        state.snippet_picker_guard.mark_hidden();
    }
    Ok(())
}

fn build_popup_window(app: &AppHandle, state: &AppState) -> PanomResult<WebviewWindow> {
    let locale = state.ui_locale();
    let app_cfg = state.system_runtime.appearance();
    let (dw, dh) = crate::popup_win32::resolve_popup_dimensions(
        &app_cfg.popup_size,
        app_cfg.popup_custom_width,
        app_cfg.popup_custom_height,
    );
    WebviewWindowBuilder::new(
        app,
        LABEL_POPUP,
        WebviewUrl::App("index.html?view=popup".into()),
    )
    .title(localized_window_title(WindowKind::Popup, &locale))
    .inner_size(dw, dh)
    .min_inner_size(280.0, 320.0)
    .visible(false)
    .decorations(false)
    .transparent(true)
    .always_on_top(true)
    .skip_taskbar(true)
    .focused(false)
    .disable_drag_drop_handler()
    .data_directory(state.paths.webview2_dir.clone())
    .build()
    .map_err(|e| PanomError::Window(e.to_string()))
}

pub fn resize_popup_for_appearance(
    app: &AppHandle,
    cfg: &crate::storage::profiles::SystemAppearanceConfig,
) {
    let Some(win) = app.get_webview_window(LABEL_POPUP) else {
        return;
    };
    let state = app.state::<AppState>();
    let (dw, dh) = crate::popup_win32::resolve_popup_dimensions(
        &cfg.popup_size,
        cfg.popup_custom_width,
        cfg.popup_custom_height,
    );
    let hwnd = popup_hwnd_raw(&win);
    resize_popup_noactivate(hwnd, dw, dh, &state.popup_guard);
}

pub fn resize_popup_custom(app: &AppHandle, width: f64, height: f64) {
    let Some(win) = app.get_webview_window(LABEL_POPUP) else {
        return;
    };
    let state = app.state::<AppState>();
    let hwnd = popup_hwnd_raw(&win);
    resize_popup_noactivate(
        hwnd,
        width.clamp(300.0, 760.0),
        height.clamp(320.0, 860.0),
        &state.popup_guard,
    );
}

pub fn move_popup_by_delta(app: &AppHandle, dx_phys: i32, dy_phys: i32) {
    let Some(win) = app.get_webview_window(LABEL_POPUP) else {
        return;
    };
    let state = app.state::<AppState>();
    let hwnd = popup_hwnd_raw(&win);
    move_popup_noactivate_delta(hwnd, dx_phys, dy_phys, &state.popup_guard);
}

pub fn sync_all_windows_capture_shield_for_window(
    app: &AppHandle,
    window_label: Option<&str>,
    has_sensitive_visible: Option<bool>,
) -> (bool, Vec<String>) {
    let state = app.state::<AppState>();
    if let Some(sens) = has_sensitive_visible {
        if let Some(lbl) = window_label {
            state.set_window_sensitive(lbl, sens);
        } else {
            state.set_window_sensitive(LABEL_POPUP, sens);
        }
    }
    sync_all_windows_capture_shield_cached_with_meetings(app)
}

pub fn sync_all_windows_capture_shield_cached(app: &AppHandle) -> bool {
    sync_all_windows_capture_shield_cached_with_meetings(app).0
}

pub fn sync_all_windows_capture_shield_cached_with_meetings(app: &AppHandle) -> (bool, Vec<String>) {
    let state = app.state::<AppState>();
    let has_sensitive_visible = state.any_window_sensitive();
    let (enabled, meetings) = state.compute_effective_shield(has_sensitive_visible);
    state
        .shield_effective_active
        .store(enabled, Ordering::Release);
    let mut all_ok = true;
    for label in [
        LABEL_POPUP,
        LABEL_MANAGER,
        LABEL_QUEUE_HUD,
        LABEL_SNIPPET_PICKER,
    ] {
        // Keep Panom Windows Stüdyo (LABEL_MANAGER) always visible on all GPU/mirror drivers;
        // WDA_EXCLUDEFROMCAPTURE protects transient popup/HUD/picker overlays.
        let apply_shield = enabled && label != LABEL_MANAGER;
        if let Some(win) = app.get_webview_window(label)
            && !crate::win32_backdrop::set_window_capture_exclusion(&win, apply_shield)
        {
            all_ok = false;
        }
    }
    state.shield_os_applied_ok.store(all_ok, Ordering::Release);
    (enabled, meetings)
}

pub fn set_studio_capture_shield(app: &AppHandle, enabled: bool) -> bool {
    let state = app.state::<AppState>();
    let mut cfg = state.security_config();
    cfg.shield_mode = if enabled {
        crate::security_win32::ShieldMode::Always
    } else {
        crate::security_win32::ShieldMode::Off
    };
    let _ = state.update_security_config(cfg);
    let _ = sync_all_windows_capture_shield_cached(app);
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://security-updated", ());
    }
    state.shield_os_applied_ok.load(Ordering::Acquire)
}

/// Periodically destroys `popup` if hidden longer than `POPUP_IDLE_DESTROY_SECS` using atomic generation checks.
pub fn spawn_idle_popup_reaper(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(30));
        loop {
            interval.tick().await;
            let state = app.state::<AppState>();
            let _op = state
                .popup_op_lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(expected_gen) = state.expired_popup_generation(POPUP_IDLE_DESTROY_SECS)
                && state.try_claim_idle_destroy(expected_gen)
                && let Some(popup) = app.get_webview_window(LABEL_POPUP)
            {
                state.popup_kbd.disarm();
                crate::win32_backdrop::clear_window_capture_cache(popup_hwnd_raw(&popup));
                tracing::info!("Destroying idle popup WebView2 to reclaim RAM");
                let _ = popup.destroy();
                crate::system_win32::trim_process_working_set();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{WindowKind, localized_window_title};

    #[test]
    fn faz22_localized_window_titles_cover_locales() {
        assert_eq!(localized_window_title(WindowKind::Manager, "tr"), "Panom Windows Stüdyo");
        assert_eq!(localized_window_title(WindowKind::Manager, "en-US"), "Panom Windows Studio");
        assert_eq!(localized_window_title(WindowKind::Manager, "ja"), "Panom Windows スタジオ");
        assert_eq!(localized_window_title(WindowKind::SnippetPicker, "en"), "Panom Snippet Picker");
        assert_eq!(localized_window_title(WindowKind::QueueHud, "de"), "Panom Warteschlangen-HUD");
    }
}
