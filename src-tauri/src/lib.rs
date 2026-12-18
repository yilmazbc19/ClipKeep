mod automation;
mod clipboard_monitor;
mod commands;
mod context;
mod detection;
mod error;
mod input;
mod logging;
mod ocr;
mod paste;
mod paths;
mod popup_win32;
pub mod security_win32;
mod snippets;
mod startup_guard;
mod state;
mod sticky_session;
mod storage;
pub mod sync;
pub mod system_win32;
mod totp;
mod transforms;
pub mod tray_mgr;
mod updater;
mod win32_backdrop;
mod windows_mgr;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use tauri::{Emitter, Manager, RunEvent, WindowEvent};

use crate::clipboard_monitor::ClipboardMonitorConfig;
use crate::detection::DetectionConfig;
use crate::error::{PanomError, PanomResult};
use crate::input::{
    InputConfig, InputPointerKind, PrefetchEvent, SuppressionReason, TriggerHistoryStore,
    TriggerRequest, TriggerSink,
};
use crate::paste::PasteConfig;
use crate::paths::AppPaths;
use crate::startup_guard::{StartupGuard, show_fatal_error_dialog};
use crate::state::AppState;

pub(crate) fn recreate_tray_on_taskbar_reset(app: &tauri::AppHandle) {
    tray_mgr::recreate_tray_on_taskbar_reset(app);
}

#[derive(Debug, Clone, Copy)]
pub struct LaunchOptions {
    pub disable_gpu: bool,
    pub show_studio: bool,
    pub show_popup: bool,
}

fn apply_safe_mode_env(effective_safe_mode: bool) {
    if !effective_safe_mode {
        return;
    }
    let existing = std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS").unwrap_or_default();
    let next_args = if existing.split_whitespace().any(|a| a == "--disable-gpu") {
        existing
    } else if existing.trim().is_empty() {
        "--disable-gpu".to_owned()
    } else {
        format!("{existing} --disable-gpu")
    };
    #[allow(unsafe_code)]
    unsafe {
        std::env::set_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", next_args);
    }
}

fn init_app_engines(app: &tauri::App) {
    let state = app.state::<AppState>();
    if let Err(err) = state.start_storage_engine() {
        tracing::error!(error = %err, "FAZ-04 StorageEngine startup failed");
    } else {
        tray_mgr::refresh_tray(app.handle().clone());
        if let Some(diag) = state.storage_diagnostics() {
            tracing::info!(
                sqlite = %diag.sqlite_version,
                schema_version = diag.schema_version,
                ram_public_docs = diag.ram_public_docs,
                vault_configured = diag.vault_configured,
                "FAZ-04 Encrypted SQLite StorageEngine ready"
            );
        }
    }

    let initial_det_cfg = DetectionConfig::load_from_dir(&state.paths.data_dir);
    state.start_detection_engine(initial_det_cfg);

    let initial_paste_cfg = PasteConfig::load_from_dir(&state.paths.data_dir);
    state.start_paste_engine(initial_paste_cfg);

    let initial_ocr_cfg = crate::ocr::OcrConfig::load_from_dir(&state.paths.data_dir);
    state.start_ocr_engine(initial_ocr_cfg, Some(app.handle().clone()));

    let initial_mon_cfg = ClipboardMonitorConfig::load_from_dir(&state.paths.data_dir);
    state.start_clipboard_monitor(initial_mon_cfg, Some(app.handle().clone()));

    state.start_context_engine();

    let initial_cfg = InputConfig::load_from_dir(&state.paths.data_dir);
    let sink = Arc::new(TauriTriggerSink {
        app: app.handle().clone(),
        history: Arc::clone(&state.input_history),
        abort_epoch: Arc::clone(&state.automation_abort_epoch),
    });
    state.start_input_engine(initial_cfg, sink);
    state.set_quick_actions_hotkey_enabled(state.transforms_config().quick_actions_enabled);

    if let Some(engine) = state.storage_engine_handle() {
        if !state.paths.portable_mode {
            let appearance = state.system_runtime.appearance();
            if appearance.autostart_minimized
                && let Err(err) = crate::system_win32::set_windows_autostart(true)
            {
                tracing::warn!(error = %err, "Windows autostart sync on boot failed");
            }
        }
        let cfg_file = state.paths.data_dir.join(crate::snippets::SNIPPETS_CONFIG_FILENAME);
        if !cfg_file.exists() {
            let _ = engine.seed_default_snippets_if_empty();
            let _ = crate::snippets::SnippetsConfig::default().save_to_dir(&state.paths.data_dir);
        }
        let _ = state
            .snippet_engine
            .sync_from_storage(&engine, Some(app.handle().clone()));
        state
            .sync_manager
            .boot_auto_connect(Some(app.handle().clone()), &engine);
    }
}

pub(crate) fn clear_session_ram_only(app: &tauri::AppHandle) {
    if let Some(st) = app.try_state::<AppState>() {
        st.automation_abort_epoch.fetch_add(1, Ordering::AcqRel);
        st.queue_manager.clear();
        st.snippet_engine.clear_sensitive_session();
        st.sync_manager.clear_sensitive_session();
        st.sticky_session.clear();
        st.in_place_undo.clear();
        st.quick_actions.clear();
        st.clear_last_context_state();
        st.clear_hello_verified();
        st.clear_last_detection_decision();
        if let Some(ctx) = st.context_engine_handle() {
            ctx.invalidate_eval_cache();
        }
        if let Some(pe) = st.paste_engine_handle() {
            pe.clear_session_clips();
            pe.clear_recent_history();
        }
        if let Some(mon) = st.clipboard_monitor_handle() {
            mon.cancel_pending_secret_wipe();
        }
    }
}

pub(crate) fn clear_sensitive_clipboard_and_session(app: &tauri::AppHandle) {
    clear_session_ram_only(app);
    if let Some(st) = app.try_state::<AppState>() {
        let mon_pending = st
            .clipboard_monitor_handle()
            .is_some_and(|m| m.pending_secret_wipe().is_some());
        if let Some(pe) = st.paste_engine_handle() {
            pe.wipe_pending_secret_and_clear_session(mon_pending);
        } else if mon_pending {
            let _ = crate::paste::clipboard_ops::clear_clipboard_if_seq_matches(None);
        }
        if let Some(mon) = st.clipboard_monitor_handle() {
            mon.cancel_pending_secret_wipe();
        }
    }
}

pub(crate) fn perform_session_or_suspend_lock_sync(app: &tauri::AppHandle) {
    // 1. Synchronous zero-blocking RAM & Vault DEK purge safe on WH_MOUSE_LL / Win32 hook thread (C-02).
    clear_session_ram_only(app);
    let mon_pending = app
        .try_state::<AppState>()
        .and_then(|st| st.clipboard_monitor_handle())
        .is_some_and(|m| m.pending_secret_wipe().is_some());
    if let Some(st) = app.try_state::<AppState>()
        && let Some(engine) = st.storage_engine_handle()
    {
        engine.lock_vault_memory_only();
    }
    // 2. Offload blocking OpenClipboard, SQLite WAL truncate, popup hide, and events off the hook thread.
    let app_bg = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(st) = app_bg.try_state::<AppState>() {
            if let Some(pe) = st.paste_engine_handle() {
                pe.wipe_pending_secret_and_clear_session(mon_pending);
            } else if mon_pending {
                let _ = crate::paste::clipboard_ops::clear_clipboard_if_seq_matches(None);
            }
            if let Some(engine) = st.storage_engine_handle() {
                engine.checkpoint_wal_truncate();
            }
        }
        let _ = windows_mgr::hide_popup(&app_bg);
        let _ = windows_mgr::close_queue_hud(&app_bg);
        let _ = windows_mgr::close_snippet_picker(&app_bg);
        commands::sync_snippets_from_app(&app_bg);
        let _ = windows_mgr::sync_all_windows_capture_shield_cached(&app_bg);
        if !app_bg.webview_windows().is_empty() {
            let _ = app_bg.emit("panom://vault-locked", ());
            let _ = app_bg.emit("panom://security-updated", ());
        }
        tracing::info!("FAZ-10 Vault + StickyNoteSession + SessionClips + PendingSecretWipe locked/cleared on Windows lock/suspend");
    });
}

pub(crate) fn clear_windows_clipboard_history(app: &tauri::AppHandle) {
    #[cfg(target_os = "windows")]
    {
        use windows::ApplicationModel::DataTransfer::Clipboard;
        // WinRT Clipboard::ClearHistory requires an STA UI thread (and active window context when possible).
        let (tx, rx) = std::sync::mpsc::sync_channel::<Result<bool, String>>(1);
        if let Err(err) = app.run_on_main_thread(move || {
            let res = Clipboard::ClearHistory().map_err(|e| e.to_string());
            let _ = tx.send(res);
        }) {
            tracing::warn!(error = %err, "Failed to dispatch WinRT Clipboard::ClearHistory onto STA main thread");
            return;
        }
        match rx.recv_timeout(std::time::Duration::from_millis(150)) {
            Ok(Ok(true)) => tracing::info!("WinRT Clipboard::ClearHistory cleared unpinned Win+V history"),
            Ok(Ok(false)) => tracing::debug!("WinRT Clipboard::ClearHistory returned false (no active foreground focus or disabled)"),
            Ok(Err(err)) => tracing::warn!(error = %err, "WinRT Clipboard::ClearHistory failed on STA thread"),
            Err(_) => tracing::debug!("WinRT Clipboard::ClearHistory timed out waiting on main UI thread"),
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
    }
}

pub(crate) fn perform_emergency_panic_lock(app: &tauri::AppHandle) {
    if let Some(st) = app.try_state::<AppState>() {
        clear_sensitive_clipboard_and_session(app);
        st.sync_manager.clear_all_on_panic_or_restore();
        let clear_win_history = st.security_config().panic_clear_win_history;
        st.privacy_blur.set(true);
        if let Some(pe) = st.paste_engine_handle() {
            pe.clear_recent_history();
        }
        if let Some(engine) = st.storage_engine_handle() {
            engine.lock_vault();
        }
        // Attempt Win+V unpinned history wipe BEFORE destroying Popup while window context may still be active.
        if clear_win_history {
            clear_windows_clipboard_history(app);
        }
        windows_mgr::destroy_popup_immediately(app);
        let _ = windows_mgr::close_queue_hud(app);
        let _ = windows_mgr::close_snippet_picker(app);
        commands::sync_snippets_from_app(app);
        let _ = windows_mgr::sync_all_windows_capture_shield_cached(app);
        if !app.webview_windows().is_empty() {
            let _ = app.emit("panom://privacy-blur-changed", true);
            let _ = app.emit("panom://vault-locked", ());
            let _ = app.emit("panom://security-updated", ());
        }
        tracing::warn!("FAZ-10 Emergency Panic Lock executed: vault locked, RAM & pending clipboard wiped, popup destroyed");
    }
}

#[allow(clippy::fn_params_excessive_bools)]
pub(crate) fn should_trigger_meeting_auto_lock(
    prev_meeting_active: bool,
    prev_auto_lock_enabled: bool,
    now_meeting_active: bool,
    auto_lock_enabled: bool,
    vault_unlocked: bool,
) -> bool {
    now_meeting_active
        && auto_lock_enabled
        && vault_unlocked
        && (!prev_meeting_active || !prev_auto_lock_enabled)
}

fn spawn_vault_autolock_watcher(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(5));
        let mut prev_meeting_active = false;
        let mut prev_auto_lock_enabled = false;
        loop {
            interval.tick().await;
            let app_tick = app.clone();
            let prev_m = prev_meeting_active;
            let prev_e = prev_auto_lock_enabled;
            let tick_res = tauri::async_runtime::spawn_blocking(move || -> (bool, bool) {
                let mut next_meeting = prev_m;
                let mut next_enabled = prev_e;
                if let Some(st) = app_tick.try_state::<AppState>() {
                    let sec_cfg = st.security_config();
                    next_enabled = sec_cfg.auto_lock_vault_on_meeting;
                    let meeting_active = if sec_cfg.auto_lock_vault_on_meeting
                        || sec_cfg.shield_mode == crate::security_win32::ShieldMode::AutoMeeting
                    {
                        !crate::security_win32::detect_running_meeting_apps().is_empty()
                    } else {
                        false
                    };
                    next_meeting = meeting_active;
                    if let Some(engine) = st.storage_engine_handle() {
                        if let Ok(purged) = engine.purge_expired_items()
                            && purged > 0
                            && !app_tick.webview_windows().is_empty()
                        {
                            let _ = app_tick.emit("panom://clipboard-expired", purged);
                            let _ = app_tick.emit("panom://notes-updated", ());
                        }
                        let sys_idle = sec_cfg
                            .use_system_idle_lock
                            .then(|| crate::security_win32::system_idle_duration().map(|d| d.as_secs()))
                            .flatten();
                        let hello_ttl_locked = sec_cfg.hello_reauth_policy
                            == crate::security_win32::HelloReauthPolicy::Per30Mins
                            && engine.check_hello_reauth_ttl(1800);
                        let idle_locked = engine.check_auto_lock_with_system_idle(sys_idle);
                        let meeting_locked = if should_trigger_meeting_auto_lock(
                            prev_m,
                            prev_e,
                            meeting_active,
                            sec_cfg.auto_lock_vault_on_meeting,
                            engine.diagnostics().vault_unlocked,
                        ) {
                            engine.lock_vault();
                            true
                        } else {
                            false
                        };
                        if hello_ttl_locked || idle_locked || meeting_locked {
                            clear_sensitive_clipboard_and_session(&app_tick);
                            let _ = windows_mgr::hide_popup(&app_tick);
                            let _ = windows_mgr::close_queue_hud(&app_tick);
                            let _ = windows_mgr::close_snippet_picker(&app_tick);
                            commands::sync_snippets_from_app(&app_tick);
                            let _ = windows_mgr::sync_all_windows_capture_shield_cached(&app_tick);
                            if !app_tick.webview_windows().is_empty() {
                                let _ = app_tick.emit("panom://vault-locked", ());
                                let _ = app_tick.emit("panom://security-updated", ());
                            }
                        }
                    }
                    if sec_cfg.shield_mode == crate::security_win32::ShieldMode::AutoMeeting
                        && app_tick
                            .webview_windows()
                            .values()
                            .any(|w| w.is_visible().unwrap_or(false))
                    {
                        let prev = st.shield_effective_active.load(Ordering::Acquire);
                        let next = windows_mgr::sync_all_windows_capture_shield_cached(&app_tick);
                        if prev != next {
                            let _ = app_tick.emit("panom://security-updated", ());
                        }
                    }
                    if let Some(mon) = st.clipboard_monitor_handle() {
                        st.sync_tray_pause_label(mon.telemetry().paused);
                    }
                }
                (next_meeting, next_enabled)
            })
            .await;
            if let Ok((next_m, next_e)) = tick_res {
                prev_meeting_active = next_m;
                prev_auto_lock_enabled = next_e;
            }
        }
    });
}

#[allow(clippy::too_many_lines)]
pub fn run(opts: LaunchOptions) {
    let paths = match AppPaths::resolve() {
        Ok(p) => p,
        Err(err) => {
            show_fatal_error_dialog("Panom Windows Başlatılamadı", &err.to_string());
            return;
        }
    };

    let _log_guard = logging::init_logging(&paths.logs_dir);

    let show_studio = opts.show_studio;
    let show_popup = opts.show_popup;
    let disable_gpu_flag = opts.disable_gpu;
    let built = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            let flags = crate::system_win32::parse_launch_flags(args);
            if flags.show_popup {
                let _ = windows_mgr::show_popup(app);
            } else {
                let _ = windows_mgr::open_manager(app);
            }
        }))
        .setup(move |app| {
            let (guard, auto_safe_mode) = StartupGuard::enter(&paths.data_dir);
            let effective_safe_mode = disable_gpu_flag || auto_safe_mode;
            apply_safe_mode_env(effective_safe_mode);

            let app_state = AppState::new(paths, effective_safe_mode);
            tracing::info!(
                version = env!("CARGO_PKG_VERSION"),
                portable = app_state.paths.portable_mode,
                safe_mode = effective_safe_mode,
                auto_safe_mode,
                show_studio,
                "Panom Windows FAZ-00 core starting (zero-webview tray mode)"
            );
            app.manage(app_state);

            tray_mgr::setup_tray(app.handle())?;
            system_win32::ensure_taskbar_created_watcher(app.handle().clone());
            windows_mgr::spawn_idle_popup_reaper(app.handle().clone());
            init_app_engines(app);
            spawn_vault_autolock_watcher(app.handle().clone());
            spawn_auto_backup_watcher(app.handle().clone());
            updater::spawn_auto_update_watcher(app.handle().clone());

            if show_studio {
                windows_mgr::open_manager(app.handle())
                    .map_err(|e| Box::<dyn std::error::Error>::from(e.to_string()))?;
            }
            if show_popup {
                windows_mgr::show_popup(app.handle())
                    .map_err(|e| Box::<dyn std::error::Error>::from(e.to_string()))?;
            }

            let state = app.state::<AppState>();
            state.freeze_boot_ms();
            guard.mark_healthy();
            tracing::info!(
                boot_ms = state.boot_ms(),
                safe_mode = state.safe_mode,
                "Panom Windows cold boot complete"
            );
            Ok(())
        })
        .on_window_event(|window, event| {
            // Popup intercepts close to enter low-RAM suspended state;
            // manager & queue_hud close natively so Tauri destroys their WebView2 RAM safely.
            match event {
                WindowEvent::CloseRequested { api, .. } => {
                    if window.label() == windows_mgr::LABEL_POPUP {
                        let _ = windows_mgr::hide_popup(window.app_handle());
                        api.prevent_close();
                    } else if window.label() == windows_mgr::LABEL_MANAGER {
                        if let Some(wv) = window.app_handle().get_webview_window(windows_mgr::LABEL_MANAGER) {
                            win32_backdrop::set_webview_low_memory(&wv, true);
                        }
                        let _ = window.hide();
                        api.prevent_close();
                    }
                }
                WindowEvent::Focused(false) => {
                    if window.label() == windows_mgr::LABEL_POPUP {
                        let app = window.app_handle().clone();
                        let st = app.state::<AppState>();
                        let visible = st
                            .popup_guard
                            .visible
                            .load(std::sync::atomic::Ordering::Acquire);
                        let search_focused = st
                            .popup_guard
                            .search_focus_active
                            .load(std::sync::atomic::Ordering::Acquire);
                        let shown_at = st
                            .popup_guard
                            .shown_at_ms
                            .load(std::sync::atomic::Ordering::Acquire);
                        let now_ms = u64::try_from(
                            std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map_or(0, |d| d.as_millis()),
                        )
                        .unwrap_or(0);
                        let popup_hwnd = windows_mgr::popup_hwnd_raw_by_app(&app);
                        let sticky_open = st
                            .popup_guard
                            .sticky_open
                            .load(std::sync::atomic::Ordering::Acquire);
                        if visible
                            && search_focused
                            && !sticky_open
                            && now_ms.saturating_sub(shown_at) >= 250
                            && !crate::popup_win32::is_hwnd_foreground_or_child(popup_hwnd)
                        {
                            tauri::async_runtime::spawn_blocking(move || {
                                let _ = windows_mgr::hide_popup(&app);
                            });
                        }
                    }
                }
                WindowEvent::Destroyed => {
                    #[cfg(target_os = "windows")]
                    if let Ok(raw_hwnd) = window.hwnd() {
                        crate::win32_backdrop::clear_window_capture_cache(raw_hwnd.0 as isize);
                    }
                    let app = window.app_handle();
                    let st = app.state::<AppState>();
                    st.clear_window_sensitive(window.label());
                    if window.label() == windows_mgr::LABEL_POPUP {
                        st.popup_kbd.disarm();
                        st.popup_guard.mark_hidden();
                        st.clear_popup_hidden_mark();
                    }
                    if window.label() == windows_mgr::LABEL_SNIPPET_PICKER {
                        st.snippet_picker_kbd.disarm();
                        st.snippet_picker_guard.mark_hidden();
                        st.snippet_engine.set_picker_session(None);
                    }
                    let _ = windows_mgr::sync_all_windows_capture_shield_cached(app);
                    if window.label() == windows_mgr::LABEL_MANAGER {
                        let app = window.app_handle();
                        let st = app.state::<AppState>();
                        let popup_hidden = !app
                            .get_webview_window(windows_mgr::LABEL_POPUP)
                            .and_then(|w| w.is_visible().ok())
                            .unwrap_or(false);
                        if popup_hidden
                            && st.security_config().hello_reauth_policy
                                == crate::security_win32::HelloReauthPolicy::Always
                            && let Some(engine) = st.storage_engine_handle()
                            && engine.lock_if_unlocked_via_hello()
                        {
                            clear_sensitive_clipboard_and_session(app);
                            commands::sync_snippets_from_app(app);
                            let _ = windows_mgr::sync_all_windows_capture_shield_cached(app);
                            if !app.webview_windows().is_empty() {
                                let _ = app.emit("panom://vault-locked", ());
                                let _ = app.emit("panom://security-updated", ());
                            }
                            tracing::info!("FAZ-10 HelloReauthPolicy::Always re-locked vault on Studio close");
                        }
                    }
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_app_diagnostics,
            commands::open_window,
            commands::hide_popup,
            commands::close_queue_hud,
            commands::open_logs_dir,
            commands::sanitize_preview,
            commands::get_input_telemetry,
            commands::update_input_config,
            commands::reset_input_telemetry,
            commands::run_input_benchmark,
            commands::get_detection_telemetry,
            commands::update_detection_config,
            commands::reset_detection_telemetry,
            commands::probe_point_now,
            commands::probe_webview_element,
            commands::get_popup_context,
            commands::paste_item,
            commands::paste_item_burn,
            commands::paste_repeat_last,
            commands::read_live_clipboard_diff_text,
            commands::clear_clipboard_now,
            commands::set_popup_search_focus,
            commands::toggle_popup_ghost_peek,
            commands::set_popup_sticky_open,
            commands::get_paste_telemetry,
            commands::update_paste_config,
            commands::reset_paste_telemetry,
            commands::get_storage_diagnostics,
            commands::update_storage_config,
            commands::setup_vault,
            commands::unlock_vault,
            commands::unlock_vault_recovery,
            commands::change_vault_password,
            commands::rotate_recovery_key,
            commands::lock_vault,
            commands::storage_create_backup,
            commands::storage_verify_backup,
            commands::storage_list_backups,
            commands::storage_restore_backup,
            commands::storage_run_quota_sweep,
            commands::storage_preview_retention_purge,
            commands::storage_create_note_from_clips,
            commands::storage_save_clip,
            commands::storage_search_clips,
            commands::storage_get_clip_content,
            commands::storage_delete_clip,
            commands::storage_toggle_pin,
            commands::storage_create_folder,
            commands::storage_list_folders,
            commands::storage_delete_folder,
            commands::storage_create_note_block,
            commands::storage_read_note_blocks,
            commands::storage_read_note_title,
            commands::get_clipboard_monitor_telemetry,
            commands::update_clipboard_monitor_config,
            commands::pause_clipboard_monitor,
            commands::resume_clipboard_monitor,
            commands::storage_list_clips_filtered,
            commands::storage_get_clip_thumbnail,
            commands::storage_peek_secret_clip,
            commands::storage_copy_clip_to_clipboard,
            commands::copy_sensitive_text_to_clipboard,
            commands::get_ocr_telemetry,
            commands::update_ocr_config,
            commands::run_ocr_for_clip,
            commands::paste_clip_ocr_text,
            commands::copy_clip_ocr_text,
            commands::trigger_ocr_snip,
            commands::trigger_color_picker,
            commands::open_windows_language_settings,
            commands::get_context_recommendations,
            commands::get_context_telemetry,
            commands::update_context_config,
            commands::forget_context_recommendation,
            commands::reset_context_learning,
            commands::simulate_context_ranking,
            commands::storage_update_folder,
            commands::notes_list_all,
            commands::notes_upsert,
            commands::notes_delete,
            commands::notes_trash,
            commands::notes_restore_trashed,
            commands::notes_list_trashed,
            commands::notes_empty_trash,
            commands::notes_save_version,
            commands::notes_list_versions,
            commands::notes_restore_version,
            commands::templates_list,
            commands::templates_save,
            commands::templates_delete,
            commands::notes_toggle_pin,
            commands::notes_create_from_template,
            commands::notes_update_block,
            commands::notes_delete_block,
            commands::notes_reorder,
            commands::notes_reorder_blocks,
            commands::notes_toggle_block_checked,
            commands::storage_unified_search,
            commands::totp_list_live,
            commands::totp_import_text,
            commands::totp_import_from_clipboard_qr,
            commands::totp_import_from_image_bytes,
            commands::totp_import_from_screen_snip,
            commands::totp_delete,
            commands::totp_paste_code,
            commands::totp_copy_code,
            commands::totp_get_config,
            commands::totp_update_config,
            commands::sticky_session_get,
            commands::sticky_session_start,
            commands::sticky_session_finish,
            commands::sticky_session_set_open_everywhere,
            commands::set_window_theme_chrome,
            commands::set_studio_capture_shield,
            commands::transforms_get_state,
            commands::transforms_update_config,
            commands::transforms_apply,
            commands::transforms_apply_pipeline,
            commands::transforms_suggest,
            commands::transforms_polish_text,
            commands::transforms_check_spelling,
            commands::transforms_apply_wrap,
            commands::transforms_extract_template_prompts,
            commands::transforms_preview_template,
            commands::transforms_capture_selection_now,
            commands::transforms_get_quick_actions_session,
            commands::transforms_close_quick_actions,
            commands::transforms_copy_clean,
            commands::transforms_save_quick_note,
            commands::transforms_paste_transformed,
            commands::transforms_rewrite_in_place,
            commands::transforms_undo_in_place,
            commands::security_get_state,
            commands::security_update_config,
            commands::security_toggle_privacy_blur,
            commands::security_emergency_panic_lock,
            commands::vault_enable_windows_hello,
            commands::vault_disable_windows_hello,
            commands::vault_unlock_with_hello,
            commands::storage_set_folder_locked,
            commands::storage_set_note_locked,
            commands::notes_set_all_blocks_locked,
            commands::storage_set_clipboard_item_locked,
            commands::queue_get_state,
            commands::queue_start_from_note,
            commands::queue_start_from_clips,
            commands::queue_paste_next,
            commands::queue_step_prev,
            commands::queue_step_skip,
            commands::queue_jump_to,
            commands::queue_toggle_pause,
            commands::queue_set_target_lock,
            commands::queue_cancel,
            commands::queue_run_tab_chain,
            commands::queue_run_active_tab_chain,
            commands::queue_get_domain_hint,
            commands::queue_resize_hud,
            commands::set_queue_hud_prompt_focus,
            commands::snippets_list,
            commands::snippets_upsert,
            commands::snippets_set_enabled,
            commands::snippets_set_locked,
            commands::snippets_delete,
            commands::snippets_seed_defaults,
            commands::snippets_export_json,
            commands::snippets_import_json,
            commands::snippets_get_state,
            commands::snippets_update_config,
            commands::snippets_sandbox_test,
            commands::snippets_picker_get_session,
            commands::snippets_picker_commit,
            commands::snippets_picker_cancel,
            commands::snippets_picker_resize,
            commands::snippets_picker_set_prompt_focus,
            commands::sync_get_state,
            commands::sync_update_config,
            commands::sync_list_peers,
            commands::sync_parse_pairing_input,
            commands::sync_pair_and_connect,
            commands::sync_pair_from_clipboard_qr,
            commands::sync_connect_peer,
            commands::sync_disconnect,
            commands::sync_delete_peer,
            commands::sync_discover_lan_peers,
            commands::sync_generate_pairing_qr_svg,
            commands::sync_push_to_phone,
            commands::sync_send_phone_action,
            commands::sync_fetch_remote_state,
            commands::sync_handoff_action,
            commands::sync_unlock_remote_vault,
            commands::sync_fetch_remote_queue,
            commands::sync_push_queue_to_phone,
            commands::system_get_state,
            commands::system_get_os_locale,
            commands::system_set_ui_locale,
            commands::system_take_pending_studio_tab,
            commands::system_open_note_in_studio,
            commands::system_take_pending_studio_note,
            commands::system_update_appearance,
            commands::resize_popup_window,
            commands::preview_popup_custom_size,
            commands::preview_popup_move,
            commands::save_popup_custom_size,
            commands::save_popup_pinned_position,
            commands::save_popup_paste_modes,
            commands::save_popup_quick_slot_note,
            commands::storage_reorder_folders,
            commands::system_list_profiles,
            commands::system_set_active_profile,
            commands::system_upsert_profile,
            commands::system_delete_profile,
            commands::system_list_app_rules,
            commands::system_upsert_app_rule,
            commands::system_delete_app_rule,
            commands::system_set_input_pause,
            commands::system_set_item_profile,
            commands::storage_delete_clips_batch,
            commands::storage_clear_clips,
            commands::system_set_auto_backup_password,
            commands::system_run_auto_backup_now,
            commands::system_detect_backup_presets,
            commands::system_default_backup_dir,
            commands::system_pick_backup_folder,
            commands::system_pick_backup_file,
            commands::system_count_auto_backups,
            commands::system_check_and_install_update,
            commands::system_get_pending_update,
            commands::system_dismiss_pending_update,
            commands::system_download_and_install_update,
            commands::storage_export_clip_to_desktop,
            commands::system_dock_popup_edge,
            commands::system_detect_external_data_source,
            commands::system_import_external_data_source,
            commands::release_run_security_audit,
            commands::release_export_panombackup,
            commands::release_preview_panombackup,
            commands::release_restore_panombackup,
            commands::rules_list_clipboard_rules,
            commands::rules_save_clipboard_rules,
            commands::queue_run_smart_form_fill,
            commands::qr_decode_from_screen_snip,
            commands::qr_decode_from_clipboard_image,
            commands::qr_generate_svg,
            commands::storage_get_clip_image_data_url,
            commands::storage_apply_image_edit,
            commands::storage_update_clip_text,
        ])
        .build(tauri::generate_context!());

    let app = match built {
        Ok(a) => a,
        Err(err) => {
            show_fatal_error_dialog("Tauri Başlatma Hatası", &err.to_string());
            return;
        }
    };

    app.run(|app_handle, event| match event {
        RunEvent::ExitRequested { api, code, .. } if code.is_none() => {
            // Keep background tray process alive when the last WebView2 window closes naturally.
            api.prevent_exit();
        }
        RunEvent::Exit => {
            if let Some(st) = app_handle.try_state::<AppState>() {
                st.sync_manager.disconnect();
                st.snippet_engine.stop_hook();
                st.stop_clipboard_monitor();
                st.stop_ocr_engine();
                if let Some(engine) = st.storage_engine_handle() {
                    engine.shutdown();
                }
            }
        }
        _ => {}
    });
}

struct TauriTriggerSink {
    app: tauri::AppHandle,
    history: Arc<TriggerHistoryStore>,
    abort_epoch: Arc<std::sync::atomic::AtomicU64>,
}

impl TriggerSink for TauriTriggerSink {
    fn on_prefetch(&self, x: i32, y: i32, dpi: u32, pointer: InputPointerKind) {
        self.history.record_prefetch();
        let mut queue_active = false;
        if let Some(st) = self.app.try_state::<AppState>() {
            st.schedule_detection_prefetch(x, y);
            queue_active = st.queue_manager.is_active_unpaused();
        }
        if !queue_active {
            let prewarm_app = self.app.clone();
            tauri::async_runtime::spawn(async move {
                windows_mgr::prewarm_popup_if_missing(&prewarm_app);
            });
        }
        tracing::debug!(
            x,
            y,
            dpi,
            ?pointer,
            "FAZ-01 speculative UIA + WebView2 prefetch hint"
        );
        if !self.app.webview_windows().is_empty() {
            let _ = self.app.emit(
                "panom://input-prefetch",
                PrefetchEvent { x, y, dpi, pointer },
            );
        }
    }

    fn on_pointer_down(&self, x: i32, y: i32) {
        crate::snippets::hook_win32::notify_ring_reset();
        if let Some(st) = self.app.try_state::<AppState>() {
            if st.popup_guard.should_dismiss_on_pointer_down(x, y) {
                let handle = self.app.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    let _ = windows_mgr::hide_popup(&handle);
                });
            }
            if st.snippet_picker_guard.should_dismiss_on_pointer_down(x, y) {
                st.snippet_engine.set_picker_session(None);
                let handle = self.app.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    let _ = windows_mgr::close_snippet_picker(&handle);
                });
            }
        }
    }

    fn on_foreground_changed(&self, hwnd: isize) {
        if let Some(st) = self.app.try_state::<AppState>() {
            let fg = crate::input::system_guard::inspect_foreground(&[]);
            if let Some(ref proc_name) = fg.process_name {
                st.system_runtime.record_recent_app(Some(proc_name));
            }
            let popup_hwnd = windows_mgr::popup_hwnd_raw_by_app(&self.app);
            if st
                .popup_guard
                .should_dismiss_on_foreground_change(hwnd, popup_hwnd)
            {
                let handle = self.app.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    let _ = windows_mgr::hide_popup(&handle);
                });
            }
            let picker_hwnd = windows_mgr::snippet_picker_hwnd_raw_by_app(&self.app);
            if st
                .snippet_picker_guard
                .should_dismiss_on_foreground_change(hwnd, picker_hwnd)
            {
                st.snippet_engine.set_picker_session(None);
                let handle = self.app.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    let _ = windows_mgr::close_snippet_picker(&handle);
                });
            }
        }
    }

    fn on_ocr_snip_hotkey(&self) {
        let handle = self.app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let _ = commands::run_ocr_snip_blocking(&handle);
        });
    }

    fn on_quick_actions_hotkey(&self, x: i32, y: i32) {
        let handle = self.app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let mut target_hwnd = 0_isize;
            if let Some(st) = handle.try_state::<AppState>() {
                let cfg = st.transforms_config();
                if !cfg.quick_actions_enabled {
                    return;
                }
                let max_bytes = usize::try_from(st.paste_telemetry().config.max_snapshot_mb)
                    .unwrap_or(12)
                    .saturating_mul(1024 * 1024);
                let captured = crate::transforms::selection_win32::capture_selected_text_hybrid(
                    max_bytes,
                    None,
                    cfg.allow_ctrl_c_fallback,
                );
                target_hwnd = captured.source_hwnd;
                st.quick_actions.set_captured(&captured);
                if !captured.text.is_empty() {
                    st.transforms_telemetry
                        .quick_captures_count
                        .fetch_add(1, Ordering::Relaxed);
                }
            }
            let anchor = crate::popup_win32::AnchorSource {
                caret_rect: None,
                element_rect: None,
                cursor_x: x,
                cursor_y: y,
            };
            let _ = windows_mgr::show_popup_at(&handle, anchor, target_hwnd);
            let _ = handle.emit("panom://quick-actions-open", ());
        });
    }

    fn on_privacy_blur_hotkey(&self) {
        if let Some(st) = self.app.try_state::<AppState>() {
            let next = st.privacy_blur.toggle();
            tray_mgr::refresh_tray(self.app.clone());
            let app = self.app.clone();
            tauri::async_runtime::spawn(async move {
                if !app.webview_windows().is_empty() {
                    let _ = app.emit("panom://privacy-blur-changed", next);
                    let _ = app.emit("panom://security-updated", ());
                }
            });
        }
    }

    fn on_panic_lock_hotkey(&self) {
        let app = self.app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            perform_emergency_panic_lock(&app);
        });
    }

    fn on_session_lock_or_suspend(&self) {
        let app = self.app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            perform_session_or_suspend_lock_sync(&app);
        });
    }

    fn on_session_suspend_sync(&self) {
        perform_session_or_suspend_lock_sync(&self.app);
    }

    fn on_physical_pointer_abort(&self) {
        self.abort_epoch.fetch_add(1, Ordering::AcqRel);
    }

    fn on_queue_next_hotkey(&self) {
        let handle = self.app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            commands::queue_paste_next_hotkey_blocking(&handle);
        });
    }

    fn on_quick_capture_hotkey(&self) {
        let handle = self.app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            capture_quick_note_blocking(&handle);
        });
    }

    fn on_repeat_last_hotkey(&self) {
        let handle = self.app.clone();
        tauri::async_runtime::spawn(async move {
            commands::repeat_last_paste_hotkey_async(handle, false).await;
        });
    }

    fn on_repeat_last_plain_hotkey(&self) {
        let handle = self.app.clone();
        tauri::async_runtime::spawn(async move {
            commands::repeat_last_paste_hotkey_async(handle, true).await;
        });
    }

    fn on_quick_slot_hotkey(&self, slot: usize) {
        let handle = self.app.clone();
        tauri::async_runtime::spawn(async move {
            commands::quick_slot_paste_hotkey_async(handle, slot).await;
        });
    }

    fn on_trigger(&self, req: TriggerRequest) {
        let app = self.app.clone();
        let history = Arc::clone(&self.history);
        // Never block panom-trigger-sm (SPSC / ReleaseGuard loop) on 150-250 ms UIA calls.
        tauri::async_runtime::spawn_blocking(move || {
            evaluate_trigger_request(&app, &history, req);
        });
    }
}

fn evaluate_trigger_request(
    app: &tauri::AppHandle,
    history: &crate::input::TriggerHistoryStore,
    mut req: TriggerRequest,
) {
    if let Some(st) = app.try_state::<AppState>() {
        st.system_runtime
            .record_recent_app(req.foreground_process.as_deref());
        // Enforce pause/blacklist even if OS returned BusyNotificationState (so force_everywhere cannot bypass).
        if tray_mgr::is_input_temporarily_paused(&st)
            || st
                .system_runtime
                .is_process_blocked_by_rule(req.foreground_process.as_deref())
        {
            req.suppressed_reason = Some(SuppressionReason::BlacklistedApp);
        }
        if st.system_runtime.appearance().auto_profile_switch
            && let Some(pid) = st
                .system_runtime
                .auto_profile_for_process(req.foreground_process.as_deref())
            && !pid.eq_ignore_ascii_case(&st.system_runtime.active_profile_id())
        {
            tray_mgr::switch_active_profile(app, &pid);
        }
    }
    tracing::info!(
        x = req.x,
        y = req.y,
        dpi = req.dpi,
        source = ?req.source,
        pointer = ?req.pointer,
        pre_heated = req.pre_heated,
        force_everywhere = req.force_everywhere,
        uipi_elevated = req.uipi_elevated,
        suppressed = ?req.suppressed_reason,
        proc = ?req.foreground_process,
        "FAZ-01 TriggerRequest evaluated"
    );

    let allowed_force = !matches!(
        req.suppressed_reason,
        Some(SuppressionReason::BlacklistedApp)
    );
    let skip_probe = matches!(
        req.suppressed_reason,
        Some(
            SuppressionReason::FullscreenGame
                | SuppressionReason::PresentationMode
                | SuppressionReason::BlacklistedApp
        )
    );

    let probe_decision = if !skip_probe && let Some(st) = app.try_state::<AppState>() {
        let d = st.probe_for_trigger(&req);
        st.record_trigger_anchor(req.x, req.y, d.as_ref());
        d
    } else {
        None
    };

    let should_open_popup = if req.force_everywhere {
        allowed_force
    } else {
        req.suppressed_reason.is_none()
            && probe_decision.as_ref().is_some_and(|d| d.accepted)
    };

    if !should_open_popup
        && req.source == crate::input::TriggerSource::LongPress
        && let Some(st) = app.try_state::<AppState>()
    {
        st.disarm_input_release_guard();
    }

    history.record_trigger(req.clone());

    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://input-trigger", &req);
        if let Some(ref d) = probe_decision {
            let _ = app.emit("panom://detection-probe", d);
        }
    }

    if should_open_popup {
        dispatch_open_popup_for_trigger(app, &req, probe_decision.as_ref());
    }
}

fn dispatch_open_popup_for_trigger(
    app: &tauri::AppHandle,
    req: &TriggerRequest,
    probe_decision: Option<&crate::detection::DetectionDecision>,
) {
    let open_kbd_mode = matches!(req.source, crate::input::TriggerSource::GlobalHotkey);
    let actually_visible = windows_mgr::is_popup_actually_visible(app);
    if !actually_visible
        && let Some(st) = app.try_state::<AppState>()
        && st
            .popup_guard
            .visible
            .load(std::sync::atomic::Ordering::Acquire)
    {
        st.popup_guard.mark_hidden();
    }
    if open_kbd_mode && actually_visible && windows_mgr::is_popup_foreground(app) {
        let handle = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            if let Err(err) = windows_mgr::hide_popup(&handle) {
                tracing::warn!(error = %err, "Failed to hide popup on hotkey toggle");
            }
        });
        return;
    }
    let route_to_queue = !open_kbd_mode
        && app
            .try_state::<AppState>()
            .is_some_and(|st| st.queue_manager.is_active_unpaused());
    if route_to_queue {
        commands::queue_paste_next_from_trigger(app, probe_decision);
        return;
    }
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(err) = windows_mgr::show_popup(&handle) {
            tracing::warn!(error = %err, "Failed to show popup window");
            return;
        }
        let _ = handle.emit("panom://popup-context-refresh", ());
        if open_kbd_mode {
            // Activate the popup window so keyboard input goes to MiniPopup (not the target app),
            // while MiniPopup keeps focus on the notes list rather than the search input.
            windows_mgr::set_popup_search_focus(&handle, true);
        }
    });
}

fn capture_quick_note_blocking(app: &tauri::AppHandle) {
    let Some(st) = app.try_state::<AppState>() else {
        return;
    };
    let Some(engine) = st.storage_engine_handle() else {
        return;
    };
    let selected = crate::transforms::selection_win32::capture_selected_text_hybrid(
        512 * 1024,
        None,
        false,
    );
    let raw_text = if selected.text.trim().is_empty() {
        crate::paste::clipboard_ops::read_clipboard_text_full(512 * 1024).unwrap_or_default()
    } else {
        selected.text
    };
    let trimmed = raw_text.trim();
    if trimmed.is_empty() {
        tracing::info!("Ctrl+Alt+N Hızlı Not yakalama: seçili metin veya pano metni boş");
        return;
    }

    let folder_id = match engine.list_folders() {
        Ok(folders) => {
            if let Some(existing) = folders
                .into_iter()
                .find(|f| f.name.eq_ignore_ascii_case("Hızlı Notlar"))
            {
                Some(existing.id)
            } else {
                engine.create_folder("Hızlı Notlar", false).ok()
            }
        }
        Err(_) => None,
    };

    let first_line = trimmed
        .lines()
        .next()
        .unwrap_or("Hızlı Not")
        .trim()
        .chars()
        .take(40)
        .collect::<String>();
    let title = if first_line.is_empty() {
        "Hızlı Not".to_owned()
    } else {
        format!("Hızlı Not: {first_line}")
    };

    match engine.upsert_note(&crate::storage::notes::UpsertNoteInput {
        id: None,
        folder_id,
        title: title.clone(),
        category: "general".to_owned(),
        is_locked: false,
        target_domains: Vec::new(),
        tags: vec!["hizli-yakalama".to_owned()],
    }) {
        Ok(note_id) => {
            if let Err(err) =
                engine.create_note_block(&note_id, &title, "text", Some("Yakalanan"), trimmed, false)
            {
                tracing::warn!(error = %err, "Hızlı Not bloğu eklenemedi");
                return;
            }
            let _ = engine.save_note_version(&note_id);
            if !app.webview_windows().is_empty() {
                let _ = app.emit("panom://notes-updated", &note_id);
                let _ = app.emit(
                    "panom://quick-capture-saved",
                    serde_json::json!({ "noteId": note_id, "title": title }),
                );
            }
            schedule_debounced_auto_backup(&app);
            tracing::info!(note_id = %note_id, "Ctrl+Alt+N ile Hızlı Not kaydedildi");
        }
        Err(err) => {
            tracing::warn!(error = %err, "Ctrl+Alt+N Hızlı Not oluşturulamadı");
        }
    }
}

fn spawn_auto_backup_watcher(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let notify = auto_backup_notify();
        tokio::time::sleep(std::time::Duration::from_secs(15)).await;
        loop {
            tokio::select! {
                () = notify.notified() => {
                    // Debounce rapid note/folder edits (2.5s quiet window after last change)
                    loop {
                        tokio::select! {
                            () = notify.notified() => {}
                            () = tokio::time::sleep(std::time::Duration::from_millis(2500)) => break,
                        }
                    }
                    let app_c = app.clone();
                    let _ = tauri::async_runtime::spawn_blocking(move || {
                        let _ = run_scheduled_auto_backup_if_due(&app_c, false, true);
                    })
                    .await;
                }
                () = tokio::time::sleep(std::time::Duration::from_mins(30)) => {
                    let app_c = app.clone();
                    let _ = tauri::async_runtime::spawn_blocking(move || {
                        let _ = run_scheduled_auto_backup_if_due(&app_c, false, false);
                    })
                    .await;
                }
            }
        }
    });
}

fn auto_backup_notify() -> &'static tokio::sync::Notify {
    static NOTIFY: std::sync::OnceLock<tokio::sync::Notify> = std::sync::OnceLock::new();
    NOTIFY.get_or_init(tokio::sync::Notify::new)
}

pub(crate) fn schedule_debounced_auto_backup(app: &tauri::AppHandle) {
    if let Some(st) = app.try_state::<AppState>()
        && st.system_runtime.appearance().auto_backup_enabled
    {
        auto_backup_notify().notify_one();
    }
}

pub(crate) fn run_scheduled_auto_backup_if_due(
    app: &tauri::AppHandle,
    force: bool,
    on_change: bool,
) -> PanomResult<Option<crate::storage::backup::PanomBackupSummary>> {
    let st = app
        .try_state::<AppState>()
        .ok_or_else(|| PanomError::Config("Uygulama durumu bulunamadı".to_owned()))?;
    let engine = st
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let mut cfg = engine.get_appearance_settings()?;
    if cfg.auto_backup_dir.trim().is_empty() {
        if force {
            return Err(PanomError::Config(
                "Önce otomatik yedekleme klasörü girin".to_owned(),
            ));
        }
        return Ok(None);
    }
    if !force && !cfg.auto_backup_enabled {
        return Ok(None);
    }
    let now_ms = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis()),
    )
    .unwrap_or(0);
    let one_day_ms = 24_i64 * 60 * 60 * 1000;
    if !force
        && !on_change
        && cfg.last_auto_backup_ms > 0
        && now_ms.saturating_sub(cfg.last_auto_backup_ms) < one_day_ms
    {
        return Ok(None);
    }
    let diag = engine.diagnostics();
    if diag.vault_configured && !diag.vault_unlocked {
        if force {
            return Err(PanomError::VaultLocked);
        }
        return Ok(None);
    }
    let Some(auto_pw) = engine.get_auto_backup_password()? else {
        if force {
            return Err(PanomError::Config(
                "Önce otomatik yedekleme parolası belirleyin (en az 8 karakter)".to_owned(),
            ));
        }
        return Ok(None);
    };
    let dir = std::path::PathBuf::from(cfg.auto_backup_dir.trim());
    std::fs::create_dir_all(&dir).map_err(|e| {
        PanomError::Config(format!("Otomatik yedekleme klasörü oluşturulamadı: {e}"))
    })?;
    let dest = dir.join(format!("panom_auto_{now_ms}.panombackup"));
    let summary = engine.export_panombackup(&dest, &auto_pw)?;
    cfg.last_auto_backup_ms = now_ms;
    if let Ok(saved) = engine.save_appearance_settings(cfg) {
        st.system_runtime.set_appearance(saved.clone());
        if !app.webview_windows().is_empty() {
            let _ = app.emit("panom://appearance-updated", &saved);
        }
    }
    prune_old_auto_backups(&dir, 20);
    tracing::info!(
        path = %dest.display(),
        notes = summary.note_count,
        force,
        on_change,
        "Otomatik yerel yedek alındı"
    );
    Ok(Some(summary))
}

pub(crate) fn count_auto_backups_in_dir(dir: &std::path::Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .filter_map(Result::ok)
        .filter(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|n| n.starts_with("panom_auto_") && n.ends_with(".panombackup"))
        })
        .count()
}

fn prune_old_auto_backups(dir: &std::path::Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut backups: Vec<(u128, std::path::PathBuf)> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("panom_auto_") && n.ends_with(".panombackup"))
        })
        .map(|p| {
            let ts = p
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.strip_prefix("panom_auto_"))
                .and_then(|s| s.parse::<u128>().ok())
                .unwrap_or(0);
            (ts, p)
        })
        .collect();
    backups.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    while backups.len() > keep {
        let (_, oldest) = backups.remove(0);
        let _ = std::fs::remove_file(oldest);
    }
}

#[cfg(test)]
mod ticker_policy_tests {
    use super::should_trigger_meeting_auto_lock;

    #[test]
    fn meeting_auto_lock_fires_only_on_edge_transitions() {
        assert!(!should_trigger_meeting_auto_lock(false, true, true, true, false));
        assert!(should_trigger_meeting_auto_lock(false, true, true, true, true));
        assert!(!should_trigger_meeting_auto_lock(true, true, true, true, true));
        assert!(should_trigger_meeting_auto_lock(true, false, true, true, true));
        assert!(!should_trigger_meeting_auto_lock(true, true, false, true, true));
        assert!(should_trigger_meeting_auto_lock(false, true, true, true, true));
    }
}
