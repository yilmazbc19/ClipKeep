use std::collections::HashMap;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::automation::{
    DomainFormFlowHint, PasteQueueSnapshot, QueueFlowOverride, TabChainOptions, TabChainOutcome,
    execute_next_queue_step, prepare_clips_automation_steps, prepare_note_automation_steps,
    run_tab_chain, undo_last_queue_step_with_ctrl_z,
};
use crate::clipboard_monitor::wic_codec::process_clipboard_image;
use crate::clipboard_monitor::win32_listener::platform::capture_clipboard_payload_fast;
use crate::clipboard_monitor::win32_listener::{CapturedClipboardPayload, FastCaptureOutcome};
use crate::clipboard_monitor::{
    ClipboardMonitorConfig, ClipboardMonitorTelemetrySnapshot, read_safe_live_clipboard_preview,
};
use crate::context::ContextTelemetrySnapshot;
use crate::context::ranker::{ContextConfig, ContextSimulationInput, RankedContextResponse};
use crate::detection::{
    DetectionConfig, DetectionDecision, DetectionTelemetrySnapshot, FieldKind, ProbeLayer,
};
use crate::error::{PanomError, PanomResult};
use crate::input::{BenchmarkResult, InputConfig, InputEngine, InputTelemetrySnapshot};
use crate::logging::PrivacySanitizer;
use crate::ocr::{OcrConfig, OcrDefaultMode, OcrSnipOutcome, OcrTelemetrySnapshot, StoredOcrPayload};
use crate::paste::injector::{
    PasteSuffix, ensure_target_foreground, is_hwnd_elevated, send_ctrl_key_chord,
};
use crate::paste::{
    PasteCommandInput, PasteConfig, PasteOutcome, PasteTelemetrySnapshot, SessionClipItem,
};
use crate::security_win32::{SecurityConfig, SecurityStateSnapshot};
use crate::snippets::{
    SnippetEngineTelemetry, SnippetPickerSession, SnippetSandboxTestOutcome, SnippetsConfig,
};
use crate::state::{AppState, DiagnosticsSnapshot};
use crate::sticky_session::StickySessionSnapshot;
use crate::storage::quota::BackupEntry;
use crate::storage::{
    DecryptedClipSummary, FolderRecord, NoteBlockRecord, NoteSummaryRecord, SaveClipInput,
    SnippetRecord, StorageConfig, StorageDiagnosticsSnapshot, TotpLiveRecord,
    UnifiedSearchResponse, UpdateNoteBlockInput, UpsertNoteInput, UpsertSnippetInput,
    now_epoch_ms,
};
use crate::totp::{TotpConfig, decode_qr_totp_from_image_bytes, parse_totp_import_input};
use crate::transforms::polish::{PolishOutcome, SpellCheckReport, TextPolishWizard, check_spelling_windows};
use crate::transforms::selection_win32::{
    CapturedSelectionResult, QuickActionsSessionSnapshot, capture_selected_text_hybrid,
    is_terminal_process_name,
};
use crate::transforms::surgeon::{SurgeonResult, TextSurgeonEngine, WrapType};
use crate::transforms::template_vars::{
    TemplateResolveContext, TemplateResolveOutcome, contains_template_tags,
    extract_template_prompts, resolve_template_vars,
};
use crate::transforms::{
    TransformDescriptor, TransformOutput, TransformsConfig, TransformsStateSnapshot,
    apply_transform, apply_transform_pipeline, suggest_transforms_for_text,
};
use crate::windows_mgr::{self, WindowKind};

fn now_unix_secs() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
    )
    .unwrap_or(0)
}

fn resolve_effective_decision(state: &AppState) -> Option<DetectionDecision> {
    let cur = state.last_detection_decision();
    if cur.as_ref().is_some_and(|d| d.target_hwnd != 0) {
        return cur;
    }
    let popup_guard_hwnd = state.popup_guard.target_hwnd.load(Ordering::Acquire);
    let anchor_hwnd = if popup_guard_hwnd != 0 {
        popup_guard_hwnd
    } else {
        state.sticky_session.target_hwnd_if_active()?
    };
    if let Some(mut d) = cur {
        d.target_hwnd = anchor_hwnd;
        return Some(d);
    }
    let snap = state
        .sticky_session
        .snapshot(anchor_hwnd, None, now_epoch_ms());
    Some(DetectionDecision {
        x: 0,
        y: 0,
        accepted: true,
        is_password_field: false,
        field_kind: FieldKind::PlainText,
        layer: ProbeLayer::TimeoutFallback,
        latency_us: 0,
        timed_out: false,
        matched_depth: 0,
        target_hwnd: anchor_hwnd,
        control_type_id: 0,
        aria_role: None,
        field_label: None,
        automation_id: None,
        help_text: None,
        window_title: snap.note_title,
        adapter_id: None,
        process_name: snap.source_process,
        caret_rect: None,
        element_rect: None,
        reason: "StickyNoteSession/TargetAnchor focus restore".to_owned(),
    })
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PopupContextSnapshot {
    pub target_decision: Option<DetectionDecision>,
    pub target_uipi_elevated: bool,
    pub clipboard_preview: Option<String>,
    pub clipboard_bytes: usize,
    pub clipboard_is_sensitive: bool,
    pub paste_config: PasteConfig,
    pub pending_secret_wipe_secs: Option<u32>,
    pub pending_secret_wipe_until_ms: Option<u64>,
    pub session_items: Vec<SessionClipItem>,
    pub dwm_backdrop_active: bool,
    pub search_focus_active: bool,
    pub ghost_peek_active: bool,
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn get_app_diagnostics(app: AppHandle, state: State<'_, AppState>) -> DiagnosticsSnapshot {
    let windows = windows_mgr::list_open_windows(&app);
    state.diagnostics(windows)
}

#[tauri::command]
pub async fn open_window(app: AppHandle, kind: WindowKind) -> PanomResult<()> {
    let app_clone = app.clone();
    let res =
        tauri::async_runtime::spawn_blocking(move || windows_mgr::open_window(&app_clone, kind))
            .await
            .map_err(|e| PanomError::Window(e.to_string()))?;

    if let Err(ref err) = res {
        tracing::warn!(?kind, error = %err, "open_window command failed");
    } else {
        tracing::info!(?kind, "open_window command succeeded");
    }
    res
}

#[tauri::command]
pub async fn hide_popup(app: AppHandle) -> PanomResult<()> {
    tauri::async_runtime::spawn_blocking(move || windows_mgr::hide_popup(&app))
        .await
        .map_err(|e| PanomError::Window(e.to_string()))?
}

#[tauri::command]
pub async fn close_queue_hud(app: AppHandle) -> PanomResult<()> {
    tauri::async_runtime::spawn_blocking(move || windows_mgr::close_queue_hud(&app))
        .await
        .map_err(|e| PanomError::Window(e.to_string()))?
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn open_logs_dir(state: State<'_, AppState>) -> PanomResult<()> {
    #[cfg(target_os = "windows")]
    {
        Command::new("explorer.exe")
            .arg(&state.paths.logs_dir)
            .spawn()?;
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = state;
        Ok(())
    }
}

#[tauri::command]
pub fn sanitize_preview(input: &str) -> String {
    PrivacySanitizer::global().sanitize(input)
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn get_input_telemetry(state: State<'_, AppState>) -> InputTelemetrySnapshot {
    state.input_telemetry()
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn update_input_config(
    state: State<'_, AppState>,
    config: InputConfig,
) -> PanomResult<InputTelemetrySnapshot> {
    if config.popup_hotkey.is_forbidden_os_shortcut() {
        return Err(PanomError::Config(
            "Ctrl+C/V/X/A/Z/S gibi temel Windows kısayolları atanamaz. Alt veya Ctrl+Shift kombinasyonu seçin."
                .to_owned(),
        ));
    }
    state.update_input_config(config)?;
    Ok(state.input_telemetry())
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn reset_input_telemetry(state: State<'_, AppState>) -> InputTelemetrySnapshot {
    state.reset_input_telemetry();
    state.input_telemetry()
}

#[tauri::command]
pub async fn run_input_benchmark() -> PanomResult<BenchmarkResult> {
    tauri::async_runtime::spawn_blocking(InputEngine::benchmark_100k)
        .await
        .map_err(|e| PanomError::Window(e.to_string()))
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn get_detection_telemetry(state: State<'_, AppState>) -> DetectionTelemetrySnapshot {
    state.detection_telemetry()
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn update_detection_config(
    state: State<'_, AppState>,
    config: DetectionConfig,
) -> PanomResult<DetectionTelemetrySnapshot> {
    state.update_detection_config(config)?;
    Ok(state.detection_telemetry())
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn reset_detection_telemetry(state: State<'_, AppState>) -> DetectionTelemetrySnapshot {
    state.reset_detection_telemetry();
    state.detection_telemetry()
}

#[tauri::command]
pub async fn probe_point_now(
    state: State<'_, AppState>,
    x: i32,
    y: i32,
) -> PanomResult<DetectionDecision> {
    let Some(engine) = state.detection_engine_handle() else {
        return Err(PanomError::Window(
            "DetectionEngine başlatılmadı".to_owned(),
        ));
    };
    tauri::async_runtime::spawn_blocking(move || engine.probe_point(x, y, true))
        .await
        .map_err(|e| PanomError::Window(e.to_string()))
}

#[tauri::command]
#[allow(clippy::cast_possible_truncation)]
pub async fn probe_webview_element(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    client_x: f64,
    client_y: f64,
) -> PanomResult<DetectionDecision> {
    let pos = window
        .inner_position()
        .map_err(|e| PanomError::Window(e.to_string()))?;
    let scale = window
        .scale_factor()
        .map_err(|e| PanomError::Window(e.to_string()))?;
    let phys_x = pos.x + (client_x * scale).round() as i32;
    let phys_y = pos.y + (client_y * scale).round() as i32;

    let Some(engine) = state.detection_engine_handle() else {
        return Err(PanomError::Window(
            "DetectionEngine başlatılmadı".to_owned(),
        ));
    };
    tauri::async_runtime::spawn_blocking(move || engine.probe_point(phys_x, phys_y, true))
        .await
        .map_err(|e| PanomError::Window(e.to_string()))
}

#[tauri::command]
pub async fn get_popup_context(state: State<'_, AppState>) -> PanomResult<PopupContextSnapshot> {
    let decision = state.last_detection_decision();
    let target_hwnd = decision.as_ref().map_or(0, |d| d.target_hwnd);
    let paste_snap = state.paste_telemetry();
    let search_focus_active = state
        .popup_guard
        .search_focus_active
        .load(Ordering::Acquire);
    let ghost_peek_active = state.popup_guard.ghost_peek_active.load(Ordering::Acquire);

    let dwm_backdrop_active = state.dwm_backdrop_active.load(Ordering::Acquire);
    let session_items = state
        .paste_engine_handle()
        .map_or_else(|| paste_snap.session_items.clone(), |e| e.session_items());

    let mon_cfg = state.clipboard_monitor_telemetry().config;
    let mon_wipe = state
        .clipboard_monitor_handle()
        .and_then(|m| m.pending_secret_wipe());
    let (clipboard_preview, clipboard_bytes, clipboard_is_sensitive, target_uipi_elevated) =
        tauri::async_runtime::spawn_blocking(move || {
            let clip = read_safe_live_clipboard_preview(180, &mon_cfg);
            let elevated = is_hwnd_elevated(target_hwnd);
            match clip {
                Some((prev, bytes, sensitive)) => (Some(prev), bytes, sensitive, elevated),
                None => (None, 0, false, elevated),
            }
        })
        .await
        .map_err(|e| PanomError::Window(e.to_string()))?;

    let (pending_secret_wipe_secs, pending_secret_wipe_until_ms) =
        match (paste_snap.pending_secret_wipe_until_ms, mon_wipe) {
            (Some(p_until), Some((m_secs, m_until))) => {
                if m_until < p_until {
                    (Some(m_secs), Some(m_until))
                } else {
                    (paste_snap.pending_secret_wipe_secs, Some(p_until))
                }
            }
            (Some(p_until), None) => (paste_snap.pending_secret_wipe_secs, Some(p_until)),
            (None, Some((m_secs, m_until))) => (Some(m_secs), Some(m_until)),
            (None, None) => (None, None),
        };

    Ok(PopupContextSnapshot {
        target_decision: decision,
        target_uipi_elevated,
        clipboard_preview,
        clipboard_bytes,
        clipboard_is_sensitive,
        paste_config: paste_snap.config,
        pending_secret_wipe_secs,
        pending_secret_wipe_until_ms,
        session_items,
        dwm_backdrop_active,
        search_focus_active,
        ghost_peek_active,
    })
}

async fn prepare_target_window_for_paste(
    app: &AppHandle,
    state_arc: &AppState,
    target_hwnd: isize,
    pre_uipi_elevated: bool,
    clear_hud_focus: bool,
) {
    if pre_uipi_elevated {
        return;
    }
    let sticky_open = state_arc.popup_guard.sticky_open.load(Ordering::Acquire);
    let hud_prompt_active = clear_hud_focus
        && state_arc
            .queue_hud_guard
            .search_focus_active
            .load(Ordering::Acquire);
    let handle = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || {
        if hud_prompt_active {
            windows_mgr::set_queue_hud_prompt_focus(&handle, false);
        }
        if sticky_open {
            windows_mgr::set_popup_search_focus(&handle, false);
            if target_hwnd != 0 {
                let _ = ensure_target_foreground(target_hwnd);
                std::thread::sleep(Duration::from_millis(18));
            }
        } else {
            let _ = windows_mgr::hide_popup(&handle);
        }
    })
    .await;
}

#[allow(clippy::too_many_lines)]
async fn execute_paste_cmd_inner(
    app: &AppHandle,
    state_arc: &AppState,
    mut input: PasteCommandInput,
    record_last_paste: bool,
) -> PanomResult<PasteOutcome> {
    let engine = state_arc
        .paste_engine_handle()
        .ok_or_else(|| PanomError::Window("PasteEngine başlatılmadı".to_owned()))?;
    let engine_last = std::sync::Arc::clone(&engine);
    let decision = resolve_effective_decision(state_arc);
    let target_hwnd = decision.as_ref().map_or(0, |d| d.target_hwnd);

    let orig_storage_id = input.storage_item_id.clone();
    let orig_note_id = input.note_id.clone();
    let orig_plain = input.plain_text_only.unwrap_or(false);
    let orig_raw_tpl = (!input.use_live_clipboard
        && input.storage_item_id.is_none()
        && !input.text.is_empty())
    .then(|| zeroize::Zeroizing::new(input.text.clone()));
    let orig_tpl_inputs = input.template_inputs.as_ref().map(|m| {
        m.iter()
            .map(|(k, v)| (k.clone(), zeroize::Zeroizing::new(v.clone())))
            .collect::<std::collections::HashMap<String, zeroize::Zeroizing<String>>>()
    });

    // FAZ-09: Capture raw block content before template expansion for sticky-session matching
    // without ever retaining resolved secret/TOTP outputs.
    let raw_note_match_text = (!input.is_sensitive).then(|| input.text.clone());

    // FAZ-09: Resolve dynamic template tags BEFORE hiding popup so VaultLocked errors can
    // surface the inline unlock dialog in the open popup.
    if input.skip_template_resolution != Some(true)
        && input.storage_item_id.is_none()
        && !input.use_live_clipboard
        && (input.template_inputs.is_some() || contains_template_tags(&input.text))
    {
        let storage_for_tpl = state_arc.storage_engine_handle();
        let totp_cfg = state_arc.totp_config_snapshot();
        let text_src = input.text.clone();
        let inputs_map = input.template_inputs.clone().unwrap_or_default();
        let tpl_res = tauri::async_runtime::spawn_blocking(move || {
            let ctx = TemplateResolveContext {
                storage: storage_for_tpl.as_ref(),
                totp_cfg: Some(&totp_cfg),
                now_local: None,
                unix_secs: None,
                clipboard_override: None,
                inputs: &inputs_map,
                preview_mode: false,
            };
            resolve_template_vars(&text_src, &ctx)
        })
        .await
        .map_err(|e| PanomError::Window(e.to_string()))??;
        if !tpl_res.unresolved_prompts.is_empty() {
            return Err(
                crate::transforms::template_vars::format_template_prompts_required_error(
                    &tpl_res.unresolved_prompts,
                ),
            );
        }
        input.text = tpl_res.text;
        input.is_sensitive |= tpl_res.is_sensitive;
        if input.secret_wipe_override_secs.is_none() {
            input.secret_wipe_override_secs = tpl_res.secret_wipe_secs_hint;
        }
        if tpl_res.resolved_var_count > 0 {
            state_arc
                .transforms_telemetry
                .templates_resolved_count
                .fetch_add(1, Ordering::Relaxed);
        }
    }

    let pre_uipi_elevated = if target_hwnd != 0 {
        tauri::async_runtime::spawn_blocking(move || is_hwnd_elevated(target_hwnd))
            .await
            .unwrap_or(false)
    } else {
        false
    };

    // Decrypt/resolve locked clipboard payload & sticky-note blocks BEFORE hide_popup so
    // `HelloReauthPolicy::Always` never locks the vault before payload decryption completes.
    let pasted_storage_id = input.storage_item_id.clone();
    let pasted_note_id = input.note_id.clone();
    let target_proc_for_session = decision.as_ref().and_then(|d| d.process_name.clone());
    let storage_handle = state_arc.storage_engine_handle();

    let pre_image_payload = if let Some(storage_id) = input.storage_item_id.clone() {
        let storage = storage_handle
            .clone()
            .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
        let (ctype, sensitivity, is_locked, raw_bytes) =
            tauri::async_runtime::spawn_blocking(move || {
                storage.get_clipboard_item_meta_and_bytes(&storage_id)
            })
            .await
            .map_err(|e| PanomError::Window(e.to_string()))??;
        let eff_sensitive = input.is_sensitive || is_locked || sensitivity != "normal";
        input.is_sensitive = eff_sensitive;
        if ctype == "image" {
            Some((raw_bytes, eff_sensitive))
        } else {
            let text = zeroize::Zeroizing::new(
                String::from_utf8(raw_bytes.to_vec())
                    .map_err(|_| PanomError::Crypto("Pano öğesi UTF-8 metni değil".to_owned()))?,
            );
            input.text.clone_from(&text);
            input.storage_item_id = None;
            input.skip_template_resolution = Some(true);
            None
        }
    } else {
        None
    };

    let pre_sticky_note = if let Some(ref nid) = pasted_note_id
        && let Some(storage) = storage_handle.clone()
    {
        let nid_clone = nid.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let t = storage
                .read_note_title(&nid_clone)
                .unwrap_or_else(|_| "Not".to_owned());
            let b = storage.read_note_blocks(&nid_clone)?;
            Ok::<_, PanomError>((t, b))
        })
        .await
        .ok()
        .and_then(Result::ok)
    } else {
        None
    };

    prepare_target_window_for_paste(app, state_arc, target_hwnd, pre_uipi_elevated, false).await;

    let app_for_paste = app.clone();
    let sid_for_touch = pasted_storage_id.clone();
    let eff_sensitive_flag = input.is_sensitive;
    let outcome = tauri::async_runtime::spawn_blocking(move || -> PanomResult<crate::paste::PasteOutcome> {
        if let Some((raw_bytes, eff_sensitive)) = pre_image_payload {
            let dib = crate::clipboard_monitor::wic_codec::png_to_dib_bytes(&raw_bytes).ok();
            let out = engine.execute_paste_image(
                &raw_bytes,
                dib.as_deref(),
                eff_sensitive,
                decision.as_ref(),
            )?;
            if out.success
                && let Some(ref storage_id) = sid_for_touch
                && let Some(ref storage) = storage_handle
            {
                let _ = storage.touch_clipboard_item_used(storage_id);
            }
            return Ok(out);
        }
        let out = engine.execute_paste(&input, decision.as_ref())?;
        if out.success
            && let Some(ref storage_id) = sid_for_touch
            && let Some(ref storage) = storage_handle
        {
            let _ = storage.touch_clipboard_item_used(storage_id);
        }
        if out.success
            && let Some(ref note_id) = input.note_id
            && let Some(ref storage) = storage_handle
        {
            let _ = storage.touch_note_used(note_id);
        }
        Ok(out)
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))??;

    if outcome.success
        && let Some(ref nid) = pasted_note_id
        && let Some((title, blocks)) = pre_sticky_note
        && blocks.len() >= 2
    {
        let ordered_ids: Vec<String> = blocks.iter().map(|b| b.id.clone()).collect();
        let pasted_blk_id = raw_note_match_text.as_deref().and_then(|raw_txt| {
            blocks
                .iter()
                .find(|b| !raw_txt.is_empty() && b.content == raw_txt)
                .map(|b| b.id.clone())
        });
        state_arc.sticky_session.start_or_advance(
            nid,
            &title,
            target_proc_for_session.as_deref(),
            target_hwnd,
            pasted_blk_id.as_deref(),
            &ordered_ids,
            now_epoch_ms(),
        );
    }

    let _ = app_for_paste.emit("panom://paste-completed", &outcome);

    if outcome.success && record_last_paste {
        if orig_storage_id.is_some() {
            engine_last.set_last_paste(crate::paste::LastPasteDescriptor {
                storage_item_id: orig_storage_id.clone(),
                note_id: orig_note_id.clone(),
                is_sensitive: eff_sensitive_flag,
                plain_text_only: orig_plain,
                text: None,
                raw_template_text: None,
                template_inputs: None,
            });
        } else if let Some(raw_txt) = orig_raw_tpl {
            let has_tpl = contains_template_tags(raw_txt.as_str());
            engine_last.set_last_paste(crate::paste::LastPasteDescriptor {
                storage_item_id: None,
                note_id: orig_note_id.clone(),
                is_sensitive: eff_sensitive_flag,
                plain_text_only: orig_plain,
                text: (!has_tpl && !eff_sensitive_flag).then(|| raw_txt.clone()),
                raw_template_text: (has_tpl || eff_sensitive_flag).then_some(raw_txt),
                template_inputs: orig_tpl_inputs,
            });
        }
    }

    if outcome.success {
        let feedback_target = pasted_storage_id
            .as_deref()
            .map(|sid| ("clipboard", sid))
            .or_else(|| pasted_note_id.as_deref().map(|nid| ("note", nid)));
        if let Some((item_type, item_id)) = feedback_target {
            record_paste_context_feedback(
                &app_for_paste,
                state_arc,
                target_hwnd,
                item_type,
                item_id,
            )
            .await;
        }
    }

    Ok(outcome)
}

#[tauri::command]
pub async fn paste_item(
    app: AppHandle,
    state: State<'_, AppState>,
    input: PasteCommandInput,
) -> PanomResult<PasteOutcome> {
    execute_paste_cmd_inner(&app, state.inner(), input, true).await
}

#[tauri::command]
pub async fn paste_item_burn(
    app: AppHandle,
    state: State<'_, AppState>,
    mut input: PasteCommandInput,
) -> PanomResult<PasteOutcome> {
    let burn_storage_id = input
        .storage_item_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    input.restore_clipboard_override = Some(false);
    let outcome = execute_paste_cmd_inner(&app, state.inner(), input, false).await?;
    if outcome.success && !outcome.uipi_manual_copy {
        if let Some(ref sid) = burn_storage_id
            && let Some(storage) = state.storage_engine_handle()
        {
            let sid_owned = sid.clone();
            let _ = tauri::async_runtime::spawn_blocking(move || {
                storage.delete_clipboard_item(&sid_owned)
            })
            .await;
        }
        if let Some(pe) = state.paste_engine_handle() {
            pe.clear_last_paste();
        }
        if let Some(mon) = state.clipboard_monitor_handle() {
            mon.cancel_pending_secret_wipe();
        }
        let _ = crate::paste::clipboard_ops::clear_clipboard_if_seq_matches(None);
        if !app.webview_windows().is_empty() {
            if let Some(ref sid) = burn_storage_id {
                let _ = app.emit("panom://clipboard-burned", sid);
            }
            let _ = app.emit("panom://notes-updated", ());
        }
    }
    Ok(outcome)
}

pub(crate) async fn paste_repeat_last_inner(
    app: &AppHandle,
    state_arc: &AppState,
    force_plain_text: bool,
) -> PanomResult<PasteOutcome> {
    let engine = state_arc
        .paste_engine_handle()
        .ok_or_else(|| PanomError::Window("PasteEngine başlatılmadı".to_owned()))?;
    let desc = engine.last_paste().ok_or_else(|| {
        PanomError::Config("Tekrar basılacak son Panom öğesi bulunamadı".to_owned())
    })?;
    if desc.is_sensitive
        && let Some(storage) = state_arc.storage_engine_handle()
    {
        let diag = storage.diagnostics_masked(false);
        if diag.vault_configured && !diag.vault_unlocked {
            engine.clear_last_paste();
            return Err(PanomError::VaultLocked);
        }
    }
    if let Some(ref note_id) = desc.note_id
        && let Some(storage) = state_arc.storage_engine_handle()
    {
        let nid = note_id.clone();
        let verify_res =
            tauri::async_runtime::spawn_blocking(move || storage.verify_note_paste_allowed(&nid))
                .await
                .map_err(|e| PanomError::Database(e.to_string()))?;
        if let Err(err) = verify_res {
            engine.clear_last_paste();
            return Err(err);
        }
    }
    let tpl_inputs = desc.template_inputs.clone().map(|m| {
        m.into_iter()
            .map(|(k, v)| (k, (*v).clone()))
            .collect::<HashMap<String, String>>()
    });
    let text = desc
        .text
        .as_ref()
        .map(|z| (**z).clone())
        .or_else(|| desc.raw_template_text.as_ref().map(|z| (**z).clone()))
        .unwrap_or_default();
    let cmd_input = PasteCommandInput {
        text,
        use_live_clipboard: false,
        session_item_id: None,
        storage_item_id: desc.storage_item_id.clone(),
        note_id: desc.note_id.clone(),
        is_sensitive: desc.is_sensitive,
        suffix: None,
        plain_text_only: Some(force_plain_text || desc.plain_text_only),
        secret_wipe_override_secs: None,
        template_inputs: tpl_inputs,
        restore_clipboard_override: None,
        force_clipboard_paste: None,
        skip_template_resolution: None,
    };
    match execute_paste_cmd_inner(app, state_arc, cmd_input, false).await {
        Ok(out) => Ok(out),
        Err(err) => {
            if matches!(err, PanomError::VaultLocked | PanomError::Config(_))
                || desc.storage_item_id.is_some()
            {
                engine.clear_last_paste();
            }
            Err(err)
        }
    }
}

#[tauri::command]
pub async fn paste_repeat_last(
    app: AppHandle,
    state: State<'_, AppState>,
) -> PanomResult<PasteOutcome> {
    paste_repeat_last_inner(&app, state.inner(), false).await
}

/// Safely reads current Windows clipboard text for quick diffing when not marked secret/sensitive (A10-9).
#[tauri::command]
pub async fn read_live_clipboard_diff_text() -> PanomResult<Option<String>> {
    tauri::async_runtime::spawn_blocking(|| {
        let Some((txt, priv_flag)) =
            crate::paste::clipboard_ops::read_clipboard_text_with_privacy(256 * 1024)
        else {
            return Ok(None);
        };
        if txt.is_empty() {
            return Ok(None);
        }
        if priv_flag || crate::clipboard_monitor::classifier::classify_text(&txt).is_secret {
            return Err(PanomError::Config(
                "Panodaki hassas içerik güvenlik nedeniyle Diff ile açılamaz".to_owned(),
            ));
        }
        Ok(Some(txt))
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))?
}

pub(crate) async fn repeat_last_paste_hotkey_async(app: AppHandle, force_plain_text: bool) {
    let Some(st) = app.try_state::<AppState>() else {
        return;
    };
    let (cx, cy) = crate::input::system_guard::physical_cursor_pos();
    let req = crate::input::TriggerRequest {
        x: cx,
        y: cy,
        dpi: 96,
        source: crate::input::TriggerSource::GlobalHotkey,
        pointer: crate::input::InputPointerKind::Mouse,
        pre_heated: false,
        force_everywhere: true,
        foreground_process: None,
        uipi_elevated: false,
        suppressed_reason: None,
    };
    let _ = st.probe_for_trigger(&req);
    if let Err(err) = paste_repeat_last_inner(&app, &st, force_plain_text).await {
        tracing::debug!(error = %err, "Ctrl+Alt+R repeat_last skipped or failed");
        let _ = app.emit("panom://repeat-last-error", err.to_string());
    }
}

pub(crate) async fn quick_slot_paste_hotkey_async(app: AppHandle, slot: usize) {
    let Some(st) = app.try_state::<AppState>() else {
        return;
    };
    let Some(storage) = st.storage_engine_handle() else {
        return;
    };
    let Ok(notes) =
        tauri::async_runtime::spawn_blocking(move || storage.list_notes(None, None, false)).await
    else {
        return;
    };
    let Ok(mut notes) = notes else {
        return;
    };
    notes.retain(|n| !n.is_locked);
    notes.sort_by(|a, b| {
        b.is_pinned
            .cmp(&a.is_pinned)
            .then_with(|| b.use_count.cmp(&a.use_count))
            .then_with(|| b.updated_at.cmp(&a.updated_at))
    });
    let app_cfg = st.system_runtime.appearance();
    let explicit_id = app_cfg
        .popup_quick_slot_note_ids
        .get(slot)
        .and_then(|x| x.as_deref());
    let target = if let Some(eid) = explicit_id {
        notes.iter().find(|n| n.id == eid).cloned().or_else(|| notes.get(slot).cloned())
    } else {
        notes.get(slot).cloned()
    };
    let Some(target) = target else {
        return;
    };
    let Some(storage2) = st.storage_engine_handle() else {
        return;
    };
    let note_id = target.id.clone();
    let Ok(Ok(blocks)) =
        tauri::async_runtime::spawn_blocking(move || storage2.read_note_blocks(&note_id)).await
    else {
        return;
    };
    let joined = blocks
        .into_iter()
        .filter(|b| !b.is_locked && !b.content.trim().is_empty())
        .map(|b| b.content)
        .collect::<Vec<_>>()
        .join("\n");
    if joined.is_empty() {
        return;
    }
    let app_cfg2 = st.system_runtime.appearance();
    let cmd_input = PasteCommandInput {
        text: joined,
        storage_item_id: None,
        note_id: Some(target.id),
        is_sensitive: false,
        suffix: None,
        plain_text_only: Some(app_cfg2.popup_always_plain_paste),
        secret_wipe_override_secs: None,
        template_inputs: None,
        restore_clipboard_override: None,
        force_clipboard_paste: None,
        skip_template_resolution: None,
        session_item_id: None,
        use_live_clipboard: false,
    };
    let _ = execute_paste_cmd_inner(&app, st.inner(), cmd_input, false).await;
}

#[tauri::command]
pub async fn clear_clipboard_now(state: State<'_, AppState>) -> PanomResult<bool> {
    let engine = state
        .paste_engine_handle()
        .ok_or_else(|| PanomError::Window("PasteEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.clear_clipboard_now())
        .await
        .map_err(|e| PanomError::Window(e.to_string()))?
}

#[tauri::command]
pub async fn set_popup_search_focus(app: AppHandle, enabled: bool) -> PanomResult<()> {
    tauri::async_runtime::spawn_blocking(move || windows_mgr::set_popup_search_focus(&app, enabled))
        .await
        .map_err(|e| PanomError::Window(e.to_string()))
}

#[tauri::command]
pub async fn toggle_popup_ghost_peek(app: AppHandle, enabled: bool) -> PanomResult<()> {
    tauri::async_runtime::spawn_blocking(move || windows_mgr::set_popup_ghost_peek(&app, enabled))
        .await
        .map_err(|e| PanomError::Window(e.to_string()))
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn set_popup_sticky_open(state: State<'_, AppState>, enabled: bool) {
    state.popup_guard.sticky_open.store(enabled, Ordering::Release);
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn get_paste_telemetry(state: State<'_, AppState>) -> PasteTelemetrySnapshot {
    state.paste_telemetry()
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn update_paste_config(
    app: AppHandle,
    state: State<'_, AppState>,
    config: PasteConfig,
) -> PanomResult<PasteTelemetrySnapshot> {
    state.update_paste_config(config)?;
    let snap = state.paste_telemetry();
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://paste-config-updated", &snap);
    }
    Ok(snap)
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn reset_paste_telemetry(state: State<'_, AppState>) -> PasteTelemetrySnapshot {
    state.reset_paste_telemetry();
    state.paste_telemetry()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaSweepResult {
    pub removed_rows: usize,
    pub orphan_removed: usize,
}

#[tauri::command]
pub async fn get_storage_diagnostics(
    state: State<'_, AppState>,
) -> PanomResult<StorageDiagnosticsSnapshot> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let mask_locked = state.security_config().hide_locked_counts_when_locked;
    tauri::async_runtime::spawn_blocking(move || engine.diagnostics_masked(mask_locked))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))
}

#[tauri::command]
pub async fn storage_preview_retention_purge(
    state: State<'_, AppState>,
    days: Option<u32>,
) -> PanomResult<usize> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.preview_retention_purge(days))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn storage_create_note_from_clips(
    app: AppHandle,
    state: State<'_, AppState>,
    clip_ids: Vec<String>,
    title: Option<String>,
    folder_id: Option<String>,
) -> PanomResult<String> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let note_id = tauri::async_runtime::spawn_blocking(move || {
        engine.create_note_from_clips(&clip_ids, title.as_deref(), folder_id.as_deref())
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://notes-updated", &note_id);
    }
    crate::schedule_debounced_auto_backup(&app);
    Ok(note_id)
}

#[tauri::command]
pub async fn update_storage_config(
    app: AppHandle,
    state: State<'_, AppState>,
    config: StorageConfig,
) -> PanomResult<StorageDiagnosticsSnapshot> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let mask_locked = state.security_config().hide_locked_counts_when_locked;
    let snap = tauri::async_runtime::spawn_blocking(move || -> PanomResult<StorageDiagnosticsSnapshot> {
        engine.update_config(config)?;
        Ok(engine.diagnostics_masked(mask_locked))
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://storage-config-updated", &snap);
        let _ = app.emit("panom://clipboard-updated", ());
    }
    Ok(snap)
}

#[tauri::command]
pub async fn setup_vault(
    app: AppHandle,
    state: State<'_, AppState>,
    password: String,
) -> PanomResult<String> {
    let pw = zeroize::Zeroizing::new(password);
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let rec = tauri::async_runtime::spawn_blocking(move || engine.setup_vault(&pw))
        .await
        .map_err(|e| PanomError::Crypto(e.to_string()))??;
    sync_snippets_from_app(&app);
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://vault-unlocked", ());
        let _ = app.emit("panom://security-updated", ());
    }
    let _ = windows_mgr::sync_all_windows_capture_shield_cached(&app);
    Ok(rec)
}

#[tauri::command]
pub async fn unlock_vault(
    app: AppHandle,
    state: State<'_, AppState>,
    password: String,
) -> PanomResult<()> {
    let pw = zeroize::Zeroizing::new(password);
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let engine_sync = std::sync::Arc::clone(&engine);
    tauri::async_runtime::spawn_blocking(move || engine.unlock_vault_with_password(&pw))
        .await
        .map_err(|e| PanomError::Crypto(e.to_string()))??;
    sync_snippets_from_app(&app);
    state
        .sync_manager_handle()
        .boot_auto_connect(Some(app.clone()), &engine_sync);
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://vault-unlocked", ());
        let _ = app.emit("panom://security-updated", ());
    }
    let _ = windows_mgr::sync_all_windows_capture_shield_cached(&app);
    crate::tray_mgr::refresh_tray(app);
    Ok(())
}

#[tauri::command]
pub async fn unlock_vault_recovery(
    app: AppHandle,
    state: State<'_, AppState>,
    recovery_key: String,
    new_password: Option<String>,
) -> PanomResult<()> {
    let rec = zeroize::Zeroizing::new(recovery_key);
    let next_pw = new_password.map(zeroize::Zeroizing::new);
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let engine_sync = std::sync::Arc::clone(&engine);
    tauri::async_runtime::spawn_blocking(move || {
        engine.unlock_vault_with_recovery(&rec, next_pw.as_deref().map(String::as_str))
    })
    .await
    .map_err(|e| PanomError::Crypto(e.to_string()))??;
    sync_snippets_from_app(&app);
    state
        .sync_manager_handle()
        .boot_auto_connect(Some(app.clone()), &engine_sync);
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://vault-unlocked", ());
        let _ = app.emit("panom://security-updated", ());
    }
    let _ = windows_mgr::sync_all_windows_capture_shield_cached(&app);
    crate::tray_mgr::refresh_tray(app);
    Ok(())
}

#[tauri::command]
pub async fn change_vault_password(
    state: State<'_, AppState>,
    current_password: String,
    new_password: String,
) -> PanomResult<()> {
    let cur = zeroize::Zeroizing::new(current_password);
    let next = zeroize::Zeroizing::new(new_password);
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.change_vault_password(&cur, &next))
        .await
        .map_err(|e| PanomError::Crypto(e.to_string()))?
}

#[tauri::command]
pub async fn rotate_recovery_key(state: State<'_, AppState>) -> PanomResult<String> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.rotate_recovery_key())
        .await
        .map_err(|e| PanomError::Crypto(e.to_string()))?
}

#[tauri::command]
pub async fn lock_vault(app: AppHandle, state: State<'_, AppState>) -> PanomResult<()> {
    let app_for_clear = app.clone();
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || {
        crate::clear_sensitive_clipboard_and_session(&app_for_clear);
        engine.lock_vault();
    })
    .await
    .map_err(|e| PanomError::Crypto(e.to_string()))?;
    sync_snippets_from_app(&app);
    let _ = windows_mgr::close_snippet_picker(&app);
    let _ = windows_mgr::sync_all_windows_capture_shield_cached(&app);
    let _ = app.emit("panom://vault-locked", ());
    let _ = app.emit("panom://security-updated", ());
    crate::tray_mgr::refresh_tray(app);
    Ok(())
}

#[tauri::command]
pub async fn storage_create_backup(state: State<'_, AppState>) -> PanomResult<String> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.create_online_backup())
        .await
        .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn storage_run_quota_sweep(state: State<'_, AppState>) -> PanomResult<QuotaSweepResult> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let (removed_rows, orphan_removed) =
        tauri::async_runtime::spawn_blocking(move || engine.run_quota_sweep())
            .await
            .map_err(|e| PanomError::Database(e.to_string()))??;
    Ok(QuotaSweepResult {
        removed_rows,
        orphan_removed,
    })
}

#[tauri::command]
pub async fn storage_save_clip(
    app: AppHandle,
    state: State<'_, AppState>,
    input: SaveClipInput,
) -> PanomResult<DecryptedClipSummary> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let mgr = state.sync_manager_handle();
    let content_c = input.content.clone();
    let is_sens = input.sensitivity == "masked" || input.sensitivity == "zero_trace";
    let local_only = input.local_only;
    let engine_sync = std::sync::Arc::clone(&engine);
    let summary = tauri::async_runtime::spawn_blocking(move || engine.save_clipboard_item(&input))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    mgr.notify_local_clipboard_change(&content_c, is_sens, local_only, Some(&engine_sync), Some(&app));
    Ok(summary)
}

#[tauri::command]
pub async fn storage_search_clips(
    state: State<'_, AppState>,
    query: String,
    content_type: Option<String>,
    pinned_only: Option<bool>,
    limit: Option<usize>,
) -> PanomResult<Vec<DecryptedClipSummary>> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let hide_counts = state.security_config().hide_locked_counts_when_locked;
    let lim = limit.unwrap_or(20).clamp(1, 100);
    let pin_only = pinned_only.unwrap_or(false);
    let mut list = tauri::async_runtime::spawn_blocking(move || {
        if query.trim().is_empty() {
            engine.list_clipboard_items_filtered(content_type.as_deref(), pin_only, lim)
        } else {
            engine.search_clipboard_items_filtered(&query, content_type.as_deref(), pin_only, lim)
        }
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    if hide_counts {
        scrub_locked_clip_counts(&mut list);
    }
    Ok(list)
}

#[tauri::command]
pub async fn storage_get_clip_content(
    state: State<'_, AppState>,
    id: String,
) -> PanomResult<String> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = engine.get_clipboard_item_content(&id)?;
        String::from_utf8(bytes.to_vec())
            .map_err(|_| PanomError::Crypto("Pano öğesi UTF-8 metni değil".to_owned()))
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn storage_delete_clip(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    wipe_matching_clipboard: Option<bool>,
) -> PanomResult<bool> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let check_live = wipe_matching_clipboard.unwrap_or(false);
    let deleted = tauri::async_runtime::spawn_blocking(move || {
        let secret_snapshot = if check_live {
            engine.get_clipboard_item_meta_and_bytes(&id).ok()
        } else {
            None
        };
        let deleted = engine.delete_clipboard_item(&id)?;
        if deleted
            && let Some((ctype, sensitivity, is_locked, raw_bytes)) = secret_snapshot
            && (is_locked || sensitivity != "normal")
            && ctype != "image"
            && let Ok(secret_text) = String::from_utf8(raw_bytes.to_vec())
        {
            let secret_text = zeroize::Zeroizing::new(secret_text);
            let seq = crate::paste::clipboard_ops::current_sequence_number();
            if let Some(live_text) =
                crate::paste::clipboard_ops::read_clipboard_text_full(512 * 1024).map(zeroize::Zeroizing::new)
                && *live_text == *secret_text
            {
                let _ = crate::paste::clipboard_ops::clear_clipboard_if_seq_matches(Some(seq));
            }
        }
        Ok::<_, PanomError>(deleted)
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    if deleted && !app.webview_windows().is_empty() {
        let _ = app.emit("panom://clipboard-updated", ());
    }
    Ok(deleted)
}

#[tauri::command]
pub async fn storage_update_clip_text(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    content: String,
) -> PanomResult<crate::storage::DecryptedClipSummary> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let updated =
        tauri::async_runtime::spawn_blocking(move || engine.update_clipboard_item_text(&id, &content))
            .await
            .map_err(|e| PanomError::Database(e.to_string()))??;
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://clipboard-updated", ());
    }
    Ok(updated)
}

#[tauri::command]
pub async fn storage_delete_clips_batch(
    app: AppHandle,
    state: State<'_, AppState>,
    ids: Vec<String>,
) -> PanomResult<crate::storage::ClearClipsResult> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let res = tauri::async_runtime::spawn_blocking(move || engine.delete_clipboard_items_batch(&ids))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    if res.deleted > 0 && !app.webview_windows().is_empty() {
        let _ = app.emit("panom://clipboard-updated", ());
    }
    Ok(res)
}

#[tauri::command]
pub async fn storage_clear_clips(
    app: AppHandle,
    state: State<'_, AppState>,
    include_pinned: Option<bool>,
) -> PanomResult<crate::storage::ClearClipsResult> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let inc = include_pinned.unwrap_or(false);
    let res = tauri::async_runtime::spawn_blocking(move || engine.clear_clipboard_items(inc))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    if res.deleted > 0 && !app.webview_windows().is_empty() {
        let _ = app.emit("panom://clipboard-updated", ());
    }
    Ok(res)
}

#[tauri::command]
pub async fn storage_toggle_pin(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    pinned: bool,
) -> PanomResult<bool> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let changed =
        tauri::async_runtime::spawn_blocking(move || engine.set_clipboard_pinned(&id, pinned))
            .await
            .map_err(|e| PanomError::Database(e.to_string()))??;
    if changed && !app.webview_windows().is_empty() {
        let _ = app.emit("panom://clipboard-updated", ());
    }
    Ok(changed)
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub async fn storage_verify_backup(
    state: State<'_, AppState>,
    path: String,
) -> PanomResult<bool> {
    let expected_dir = state.paths.backups_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let target = std::path::PathBuf::from(&path);
        // Only verify backup files strictly inside the backups directory.
        let canon_dir = std::fs::canonicalize(&expected_dir)?;
        let canon_target = std::fs::canonicalize(&target)?;
        if !canon_target.starts_with(&canon_dir) {
            return Err(PanomError::Config(
                "Yedek dosyası backups dizini dışında olamaz".to_owned(),
            ));
        }
        crate::storage::StorageEngine::verify_backup(&canon_target)
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn storage_list_backups(state: State<'_, AppState>) -> PanomResult<Vec<BackupEntry>> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.list_backups())
        .await
        .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn storage_restore_backup(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> PanomResult<StorageDiagnosticsSnapshot> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let expected_dir = state.paths.backups_dir.clone();
    let mask_locked = state.security_config().hide_locked_counts_when_locked;
    let app_for_restore = app.clone();
    let mgr = state.sync_manager_handle();
    let diag = tauri::async_runtime::spawn_blocking(move || {
        let target = std::path::PathBuf::from(&path);
        let canon_dir = std::fs::canonicalize(&expected_dir)?;
        let canon_target = std::fs::canonicalize(&target)?;
        if !canon_target.starts_with(&canon_dir) {
            return Err(PanomError::Config(
                "Yedek dosyası backups dizini dışında olamaz".to_owned(),
            ));
        }
        engine.restore_backup(&canon_target)?;
        crate::clear_sensitive_clipboard_and_session(&app_for_restore);
        mgr.clear_all_on_panic_or_restore();
        Ok(engine.diagnostics_masked(mask_locked))
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    let mut sec_cfg = state.security_config();
    sec_cfg.hello_enabled = state
        .storage_engine_handle()
        .is_some_and(|e| e.windows_hello_backing().is_some());
    let _ = state.update_security_config(sec_cfg);
    sync_snippets_from_app(&app);
    let _ = windows_mgr::close_snippet_picker(&app);
    let _ = windows_mgr::sync_all_windows_capture_shield_cached(&app);
    let _ = app.emit("panom://vault-locked", ());
    let _ = app.emit("panom://security-updated", ());
    Ok(diag)
}

#[tauri::command]
pub async fn storage_create_folder(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
    is_locked: bool,
    profile_id: Option<String>,
    color: Option<String>,
    icon: Option<String>,
    parent_id: Option<String>,
) -> PanomResult<String> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let id = tauri::async_runtime::spawn_blocking(move || {
        let fid = engine.create_folder_with_parent(
            &name,
            is_locked,
            color.as_deref(),
            icon.as_deref(),
            parent_id.as_deref(),
        )?;
        if profile_id.is_some() {
            engine.set_item_profile_id("folder", &fid, profile_id.as_deref())?;
        }
        Ok::<_, PanomError>(fid)
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://notes-updated", ());
    }
    crate::schedule_debounced_auto_backup(&app);
    Ok(id)
}

#[tauri::command]
pub async fn storage_create_note_block(
    state: State<'_, AppState>,
    note_id: String,
    title: String,
    block_type: String,
    label: Option<String>,
    content: String,
    is_locked: bool,
) -> PanomResult<String> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || {
        engine.create_note_block(
            &note_id,
            &title,
            &block_type,
            label.as_deref(),
            &content,
            is_locked,
        )
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn storage_read_note_blocks(
    state: State<'_, AppState>,
    note_id: String,
) -> PanomResult<Vec<NoteBlockRecord>> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.read_note_blocks(&note_id))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn storage_list_folders(state: State<'_, AppState>) -> PanomResult<Vec<FolderRecord>> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let hide_locked = state.security_config().hide_locked_counts_when_locked;
    let active_profile = state.system_runtime.active_profile_id();
    tauri::async_runtime::spawn_blocking(move || {
        let vault_unlocked = engine.diagnostics().vault_unlocked;
        let list = engine
            .list_folders()?
            .into_iter()
            .filter(|f| {
                crate::storage::profiles::matches_active_profile(
                    f.profile_id.as_deref(),
                    &active_profile,
                )
            })
            .collect::<Vec<_>>();
        if hide_locked && !vault_unlocked {
            Ok(list.into_iter().filter(|f| !f.is_locked).collect())
        } else {
            Ok(list)
        }
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn storage_delete_folder(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    reassign_to_folder_id: Option<String>,
    send_to_trash: Option<bool>,
) -> PanomResult<bool> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let to_trash = send_to_trash.unwrap_or(false);
    let ok = tauri::async_runtime::spawn_blocking(move || {
        engine.delete_folder_with_strategy(&id, reassign_to_folder_id.as_deref(), to_trash)
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    if ok {
        if !app.webview_windows().is_empty() {
            let _ = app.emit("panom://notes-updated", ());
        }
        crate::schedule_debounced_auto_backup(&app);
    }
    Ok(ok)
}

#[tauri::command]
pub async fn storage_read_note_title(
    state: State<'_, AppState>,
    note_id: String,
) -> PanomResult<String> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.read_note_title(&note_id))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn get_clipboard_monitor_telemetry(state: State<'_, AppState>) -> ClipboardMonitorTelemetrySnapshot {
    state.clipboard_monitor_telemetry()
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn update_clipboard_monitor_config(
    app: AppHandle,
    state: State<'_, AppState>,
    config: ClipboardMonitorConfig,
) -> PanomResult<ClipboardMonitorTelemetrySnapshot> {
    let snap = state.update_clipboard_monitor_config(config)?;
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://monitor-config-updated", &snap);
    }
    Ok(snap)
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn pause_clipboard_monitor(
    app: AppHandle,
    state: State<'_, AppState>,
    duration_mins: u32,
) -> ClipboardMonitorTelemetrySnapshot {
    let snap = if let Some(mon) = state.clipboard_monitor_handle() {
        mon.pause(duration_mins)
    } else {
        state.clipboard_monitor_telemetry()
    };
    state.sync_tray_pause_label(snap.paused);
    let _ = app.emit("panom://clipboard-monitor-status", &snap);
    snap
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn resume_clipboard_monitor(
    app: AppHandle,
    state: State<'_, AppState>,
) -> ClipboardMonitorTelemetrySnapshot {
    let snap = if let Some(mon) = state.clipboard_monitor_handle() {
        mon.resume()
    } else {
        state.clipboard_monitor_telemetry()
    };
    state.sync_tray_pause_label(snap.paused);
    let _ = app.emit("panom://clipboard-monitor-status", &snap);
    snap
}

#[tauri::command]
pub async fn storage_list_clips_filtered(
    state: State<'_, AppState>,
    content_type: Option<String>,
    pinned_only: Option<bool>,
    limit: Option<usize>,
    offset: Option<usize>,
) -> PanomResult<Vec<DecryptedClipSummary>> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let hide_counts = state.security_config().hide_locked_counts_when_locked;
    let lim = limit.unwrap_or(50).clamp(1, 20_000);
    let off = offset.unwrap_or(0);
    let pin_only = pinned_only.unwrap_or(false);
    let mut list = tauri::async_runtime::spawn_blocking(move || {
        engine.list_clipboard_items_filtered_page(content_type.as_deref(), pin_only, lim, off)
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    if hide_counts {
        scrub_locked_clip_counts(&mut list);
    }
    Ok(list)
}

#[tauri::command]
pub async fn storage_get_clip_thumbnail(
    state: State<'_, AppState>,
    id: String,
) -> PanomResult<Option<String>> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.get_clipboard_thumbnail_data_url(&id))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn storage_peek_secret_clip(
    state: State<'_, AppState>,
    id: String,
) -> PanomResult<String> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = engine.get_clipboard_item_content(&id)?;
        String::from_utf8(bytes.to_vec())
            .map_err(|_| PanomError::Crypto("Pano öğesi UTF-8 metni değil".to_owned()))
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))?
}

/// Copies a stored item (image or text/secret) safely to Windows clipboard with `internal_seq_watermark`,
/// Win11 privacy opt-outs when sensitive, and automatic wipe scheduling.
#[tauri::command]
pub async fn storage_copy_clip_to_clipboard(
    state: State<'_, AppState>,
    id: String,
) -> PanomResult<bool> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let monitor = state.clipboard_monitor_handle();
    tauri::async_runtime::spawn_blocking(move || {
        let (ctype, sensitivity, is_locked, raw_bytes) =
            engine.get_clipboard_item_meta_and_bytes(&id)?;
        let eff_sensitive = is_locked || sensitivity != "normal";
        let seq = if ctype == "image" {
            let dib = crate::clipboard_monitor::wic_codec::png_to_dib_bytes(&raw_bytes).ok();
            crate::paste::clipboard_ops::write_clipboard_image_png(
                &raw_bytes,
                dib.as_deref(),
                eff_sensitive,
            )
            .map_err(PanomError::Window)?
        } else {
            let text = String::from_utf8(raw_bytes.to_vec())
                .map_err(|_| PanomError::Crypto("Pano öğesi UTF-8 metni değil".to_owned()))?;
            let text = zeroize::Zeroizing::new(text);
            crate::paste::clipboard_ops::write_clipboard_text(&text, eff_sensitive)
                .map_err(PanomError::Window)?
        };
        let _ = engine.touch_clipboard_item_used(&id);
        if eff_sensitive && let Some(mon) = monitor {
            mon.schedule_secret_wipe(seq);
        }
        Ok(true)
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))?
}

/// Copies text (sensitive by default with Win+V/Cloud privacy flags + auto-wipe)
/// using `internal_seq_watermark` so Panom's own monitor never re-captures its self-write.
#[tauri::command]
pub async fn copy_sensitive_text_to_clipboard(
    state: State<'_, AppState>,
    text: String,
    sensitive: Option<bool>,
) -> PanomResult<bool> {
    let eff_sensitive = sensitive.unwrap_or(true);
    let payload = zeroize::Zeroizing::new(text);
    let monitor = state.clipboard_monitor_handle();
    tauri::async_runtime::spawn_blocking(move || {
        let seq = crate::paste::clipboard_ops::write_clipboard_text(&payload, eff_sensitive)
            .map_err(PanomError::Window)?;
        if eff_sensitive && let Some(mon) = monitor {
            mon.schedule_secret_wipe(seq);
        }
        Ok(true)
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))?
}

// ---------------------------------------------------------------------------
// FAZ-06: Yerel Windows OCR Motoru & Ekran OCR Snip Komutları
// ---------------------------------------------------------------------------

fn resolve_ocr_text_by_mode(
    payload: &StoredOcrPayload,
    mode: &str,
    default_mode: OcrDefaultMode,
    entity_value: Option<&str>,
) -> String {
    if let Some(val) = entity_value {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    let norm = mode.trim().to_ascii_lowercase();
    if norm.is_empty() || norm == "default" {
        return match default_mode {
            OcrDefaultMode::Paragraph => payload.text.clone(),
            OcrDefaultMode::TableTsv => {
                if payload.table_text.is_empty() {
                    payload.text.clone()
                } else {
                    payload.table_text.clone()
                }
            }
            OcrDefaultMode::SingleLine => {
                if payload.single_line_text.is_empty() {
                    payload.text.clone()
                } else {
                    payload.single_line_text.clone()
                }
            }
        };
    }
    match norm.as_str() {
        "table" | "table_tsv" | "tabletsv" => {
            if payload.table_text.is_empty() {
                payload.text.clone()
            } else {
                payload.table_text.clone()
            }
        }
        "single_line" | "singleline" | "single" => {
            if payload.single_line_text.is_empty() {
                payload.text.clone()
            } else {
                payload.single_line_text.clone()
            }
        }
        _ => payload.text.clone(),
    }
}

pub(crate) fn run_ocr_snip_blocking(app: &AppHandle) -> PanomResult<OcrSnipOutcome> {
    let st = app
        .try_state::<AppState>()
        .ok_or_else(|| PanomError::Window("AppState hazır değil".to_owned()))?;
    if st.popup_guard.visible.load(Ordering::Acquire) {
        let _ = windows_mgr::hide_popup(app);
        std::thread::sleep(std::time::Duration::from_millis(45));
    }
    let ocr = st
        .ocr_engine_handle()
        .ok_or_else(|| PanomError::Window("OcrEngineManager başlatılmadı".to_owned()))?;
    let paste_engine = st.paste_engine_handle();
    let monitor = st.clipboard_monitor_handle();
    let fresh_decision = st
        .detection_engine_handle()
        .map(|det| det.probe_current_focus());
    let outcome = ocr.run_interactive_snip(
        paste_engine.as_deref(),
        fresh_decision.as_ref(),
        monitor.as_deref(),
    )?;
    if !app.webview_windows().is_empty() {
        if outcome.saved_clip_id.is_some() {
            let _ = app.emit("panom://clipboard-updated", ());
        }
        let _ = app.emit("panom://ocr-snip-finished", &outcome);
    }
    Ok(outcome)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColorPickerOutcome {
    pub cancelled: bool,
    pub hex: Option<String>,
    pub rgb: Option<String>,
    pub saved_clip_id: Option<String>,
}

#[tauri::command]
pub async fn trigger_color_picker(
    app: AppHandle,
    state: State<'_, AppState>,
    auto_paste: Option<bool>,
) -> PanomResult<ColorPickerOutcome> {
    let st = state.inner();
    if st.popup_guard.visible.load(Ordering::Acquire) {
        let h = app.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || crate::windows_mgr::hide_popup(&h)).await;
        tokio::time::sleep(std::time::Duration::from_millis(45)).await;
    }
    let storage = st.storage_engine_handle();
    let paste_engine = st.paste_engine_handle();
    let decision = resolve_effective_decision(st);
    let target_hwnd = decision.as_ref().map_or(0, |d| d.target_hwnd);
    let should_paste = auto_paste.unwrap_or(false) && target_hwnd != 0 && paste_engine.is_some();
    let is_tr = crate::tray_mgr::normalize_tray_lang(&st.ui_locale()) == "tr";
    let title_label = if is_tr {
        "Renk Damlalığı"
    } else {
        "Color Picker"
    }
    .to_owned();
    let res = tauri::async_runtime::spawn_blocking(move || -> PanomResult<ColorPickerOutcome> {
        let picked = match crate::ocr::snip_overlay::capture_color_eyedropper_interactive() {
            Ok(c) => c,
            Err(crate::ocr::snip_overlay::SnipAbortReason::Cancelled) => {
                return Ok(ColorPickerOutcome {
                    cancelled: true,
                    hex: None,
                    rgb: None,
                    saved_clip_id: None,
                });
            }
            Err(crate::ocr::snip_overlay::SnipAbortReason::AlreadyActive) => {
                return Err(PanomError::Window("Ekran seçimi zaten açık.".to_owned()));
            }
            Err(crate::ocr::snip_overlay::SnipAbortReason::Unavailable) => {
                return Err(PanomError::Window("Ekran renk seçici başlatılamadı".to_owned()));
            }
        };

        let _ = crate::paste::clipboard_ops::write_clipboard_text(&picked.hex, false);
        let saved_id = if let Some(engine) = storage {
            engine
                .save_clipboard_item(&crate::storage::SaveClipInput {
                    content: picked.hex.clone(),
                    content_type: "color_hex".to_owned(),
                    sensitivity: "normal".to_owned(),
                    source_app: Some("Panom".to_owned()),
                    source_title: Some(title_label),
                    source_domain: None,
                    is_pinned: false,
                    custom_preview: Some(format!("{} · {}", picked.hex, picked.rgb)),
                    expires_in_secs: None,
                    local_only: false,
                })
                .ok()
                .map(|s| s.id)
        } else {
            None
        };

        if should_paste
            && let Some(ref pe) = paste_engine
        {
            let req = PasteCommandInput {
                text: picked.hex.clone(),
                use_live_clipboard: false,
                session_item_id: None,
                storage_item_id: None,
                note_id: None,
                is_sensitive: false,
                suffix: None,
                plain_text_only: Some(true),
                secret_wipe_override_secs: None,
                template_inputs: None,
                restore_clipboard_override: None,
                force_clipboard_paste: None,
                skip_template_resolution: Some(true),
            };
            let _ = pe.execute_paste(&req, decision.as_ref());
        }

        Ok(ColorPickerOutcome {
            cancelled: false,
            hex: Some(picked.hex),
            rgb: Some(picked.rgb),
            saved_clip_id: saved_id,
        })
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))??;

    if !res.cancelled && !app.webview_windows().is_empty() {
        let _ = app.emit("panom://clipboard-updated", ());
    }
    Ok(res)
}

#[tauri::command]
pub async fn get_ocr_telemetry(state: State<'_, AppState>) -> PanomResult<OcrTelemetrySnapshot> {
    let state_ref = state.inner();
    Ok(state_ref.ocr_telemetry())
}

#[tauri::command]
pub async fn update_ocr_config(
    app: AppHandle,
    state: State<'_, AppState>,
    config: OcrConfig,
) -> PanomResult<OcrTelemetrySnapshot> {
    let snap = state.inner().update_ocr_config(config)?;
    let _ = app.emit("panom://ocr-status", &snap);
    Ok(snap)
}

#[tauri::command]
pub async fn run_ocr_for_clip(
    state: State<'_, AppState>,
    id: String,
) -> PanomResult<StoredOcrPayload> {
    let ocr = state
        .ocr_engine_handle()
        .ok_or_else(|| PanomError::Window("OcrEngineManager başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || ocr.process_clip_now(&id))
        .await
        .map_err(|e| PanomError::Window(e.to_string()))?
}

#[allow(clippy::too_many_lines)]
#[tauri::command]
pub async fn paste_clip_ocr_text(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    mode: String,
    entity_value: Option<String>,
) -> PanomResult<PasteOutcome> {
    let state_arc = state.inner();
    let storage = state_arc
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let paste_engine = state_arc
        .paste_engine_handle()
        .ok_or_else(|| PanomError::Window("PasteEngine başlatılmadı".to_owned()))?;
    let ocr = state_arc.ocr_engine_handle();
    let decision = state_arc.last_detection_decision();
    let target_hwnd = decision.as_ref().map_or(0, |d| d.target_hwnd);

    let pre_uipi_elevated = if target_hwnd != 0 {
        tauri::async_runtime::spawn_blocking(move || is_hwnd_elevated(target_hwnd))
            .await
            .unwrap_or(false)
    } else {
        false
    };

    // Resolve & decrypt OCR payload BEFORE hide_popup so `HelloReauthPolicy::Always`
    // does not lock out vault-protected image clips before decryption completes.
    let id_for_ctx = id.clone();
    let (resolved, eff_sensitive) = tauri::async_runtime::spawn_blocking(move || -> PanomResult<(String, bool)> {
        let default_mode = ocr
            .as_ref()
            .map_or(OcrDefaultMode::Paragraph, |m| m.telemetry().config.default_mode);
        let (payload, is_locked) =
            if let Some((p, locked)) = storage.get_clipboard_ocr_payload_with_lock(&id)? {
                (p, locked)
            } else {
                let engine = ocr.ok_or_else(|| {
                    PanomError::Window("OcrEngineManager başlatılmadı".to_owned())
                })?;
                (engine.process_clip_now(&id)?, false)
            };
        let resolved =
            resolve_ocr_text_by_mode(&payload, &mode, default_mode, entity_value.as_deref());
        if resolved.trim().is_empty() {
            return Err(PanomError::Window(
                "Bu görselde okunabilir OCR metni bulunamadı".to_owned(),
            ));
        }
        let eff_sens = payload.is_secret || is_locked;
        Ok((resolved, eff_sens))
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))??;

    if !pre_uipi_elevated {
        let hud_prompt_active = state_arc
            .queue_hud_guard
            .search_focus_active
            .load(Ordering::Acquire);
        let handle = app.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            if hud_prompt_active {
                windows_mgr::set_queue_hud_prompt_focus(&handle, false);
            }
            let _ = windows_mgr::hide_popup(&handle);
        })
        .await;
    }

    let app_for_paste = app.clone();
    let storage_for_touch = state_arc.storage_engine_handle();
    let id_for_touch = id_for_ctx.clone();
    let outcome = tauri::async_runtime::spawn_blocking(move || -> PanomResult<crate::paste::PasteOutcome> {
        let req = PasteCommandInput {
            text: resolved,
            use_live_clipboard: false,
            session_item_id: None,
            storage_item_id: None,
            note_id: None,
            is_sensitive: eff_sensitive,
            suffix: None,
            plain_text_only: Some(true),
            secret_wipe_override_secs: None,
            template_inputs: None,
            restore_clipboard_override: None,
            force_clipboard_paste: None,
            skip_template_resolution: Some(true),
        };
        let out = paste_engine.execute_paste(&req, decision.as_ref())?;
        if out.success
            && let Some(ref st) = storage_for_touch
        {
            let _ = st.touch_clipboard_item_used(&id_for_touch);
        }
        Ok(out)
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))??;

    let _ = app_for_paste.emit("panom://paste-completed", &outcome);

    if outcome.success {
        record_paste_context_feedback(
            &app_for_paste,
            state_arc,
            target_hwnd,
            "clipboard",
            &id_for_ctx,
        )
        .await;
    }

    Ok(outcome)
}

#[tauri::command]
pub async fn copy_clip_ocr_text(
    state: State<'_, AppState>,
    id: String,
    mode: String,
    entity_value: Option<String>,
) -> PanomResult<bool> {
    let storage = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let ocr = state.ocr_engine_handle();
    let monitor = state.clipboard_monitor_handle();
    tauri::async_runtime::spawn_blocking(move || {
        let default_mode = ocr
            .as_ref()
            .map_or(OcrDefaultMode::Paragraph, |m| m.telemetry().config.default_mode);
        let (payload, is_locked) =
            if let Some((p, locked)) = storage.get_clipboard_ocr_payload_with_lock(&id)? {
                (p, locked)
            } else {
                let engine = ocr.ok_or_else(|| {
                    PanomError::Window("OcrEngineManager başlatılmadı".to_owned())
                })?;
                (engine.process_clip_now(&id)?, false)
            };
        let resolved =
            resolve_ocr_text_by_mode(&payload, &mode, default_mode, entity_value.as_deref());
        if resolved.trim().is_empty() {
            return Err(PanomError::Window(
                "Bu görselde okunabilir OCR metni bulunamadı".to_owned(),
            ));
        }
        let eff_sensitive = payload.is_secret || is_locked;
        let secret = zeroize::Zeroizing::new(resolved);
        let seq = crate::paste::clipboard_ops::write_clipboard_text(&secret, eff_sensitive)
            .map_err(PanomError::Window)?;
        let _ = storage.touch_clipboard_item_used(&id);
        if eff_sensitive
            && let Some(mon) = monitor
        {
            mon.schedule_secret_wipe(seq);
        }
        Ok(true)
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))?
}

#[tauri::command]
pub async fn trigger_ocr_snip(app: AppHandle) -> PanomResult<OcrSnipOutcome> {
    tauri::async_runtime::spawn_blocking(move || run_ocr_snip_blocking(&app))
        .await
        .map_err(|e| PanomError::Window(e.to_string()))?
}

#[tauri::command]
pub fn open_windows_language_settings() -> PanomResult<()> {
    Command::new("explorer.exe")
        .arg("ms-settings:regionlanguage")
        .spawn()
        .map_err(|e| PanomError::Window(format!("Dil ayarları açılamadı: {e}")))?;
    Ok(())
}

async fn record_paste_context_feedback(
    app: &AppHandle,
    state: &AppState,
    target_hwnd: isize,
    item_type: &str,
    item_id: &str,
) {
    let Some(ctx_engine) = state.context_engine_handle() else {
        return;
    };
    let Some(fresh_ctx) =
        state.last_context_state_if_fresh(target_hwnd, crate::storage::now_epoch_ms())
    else {
        return;
    };
    let item_type_owned = item_type.to_owned();
    let item_id_owned = item_id.to_owned();
    let _ = tauri::async_runtime::spawn_blocking(move || {
        let _ = ctx_engine.record_paste_feedback(
            Some(&fresh_ctx.snapshot),
            &item_type_owned,
            &item_id_owned,
            fresh_ctx.top_rec.as_ref(),
        );
    })
    .await;
    let _ = app.emit("panom://context-updated", ());
}

#[tauri::command]
pub async fn get_context_recommendations(
    state: State<'_, AppState>,
) -> PanomResult<RankedContextResponse> {
    let ctx = state
        .context_engine_handle()
        .ok_or_else(|| PanomError::Window("ContextEngine başlatılmadı".to_owned()))?;
    let decision = state.last_detection_decision();
    let target_hwnd = decision.as_ref().map_or(0, |d| d.target_hwnd);
    let active_profile = state.system_runtime.active_profile_id();
    let storage_opt = state.storage_engine_handle();
    let mut resp = tauri::async_runtime::spawn_blocking(move || {
        let mut out = ctx.evaluate_for_decision(decision.as_ref())?;
        if active_profile != "all"
            && let Some(eng) = storage_opt
            && let Ok(pmap) = eng.note_profile_map()
        {
            out.recommended.retain(|r| {
                if r.item_type != "note" {
                    return true;
                }
                let pid = pmap.get(&r.item_id).and_then(|v| v.as_deref());
                crate::storage::profiles::matches_active_profile(pid, &active_profile)
            });
        }
        Ok::<_, PanomError>(out)
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))??;
    if state.security_config().hide_locked_counts_when_locked && resp.locked_match_hint.is_some() {
        resp.locked_match_hint = Some("Kilitli kasada potansiyel eşleşme mevcut (Kasa Kilitli)".to_owned());
    }
    let top_rec = resp
        .recommended
        .first()
        .map(|r| (r.item_type.clone(), r.item_id.clone()));
    state.set_last_context_state(
        resp.snapshot.clone(),
        top_rec,
        target_hwnd,
        resp.evaluated_at_ms,
    );
    Ok(resp)
}

#[tauri::command]
pub async fn get_context_telemetry(
    state: State<'_, AppState>,
) -> PanomResult<ContextTelemetrySnapshot> {
    let ctx = state
        .context_engine_handle()
        .ok_or_else(|| PanomError::Window("ContextEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || ctx.telemetry())
        .await
        .map_err(|e| PanomError::Window(e.to_string()))
}

#[tauri::command]
pub async fn update_context_config(
    app: AppHandle,
    state: State<'_, AppState>,
    config: ContextConfig,
) -> PanomResult<ContextTelemetrySnapshot> {
    let ctx = state
        .context_engine_handle()
        .ok_or_else(|| PanomError::Window("ContextEngine başlatılmadı".to_owned()))?;
    let telemetry = tauri::async_runtime::spawn_blocking(move || -> PanomResult<_> {
        let _ = ctx.update_config(config)?;
        Ok(ctx.telemetry())
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))??;
    let _ = app.emit("panom://context-updated", ());
    Ok(telemetry)
}

#[tauri::command]
pub async fn forget_context_recommendation(
    app: AppHandle,
    state: State<'_, AppState>,
    item_type: String,
    item_id: String,
) -> PanomResult<usize> {
    let ctx = state
        .context_engine_handle()
        .ok_or_else(|| PanomError::Window("ContextEngine başlatılmadı".to_owned()))?;
    let snap = state.last_context_snapshot();
    let removed = tauri::async_runtime::spawn_blocking(move || {
        ctx.forget_recommendation(snap.as_ref(), &item_type, &item_id)
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))??;
    let _ = app.emit("panom://context-updated", ());
    Ok(removed)
}

#[tauri::command]
pub async fn reset_context_learning(
    app: AppHandle,
    state: State<'_, AppState>,
) -> PanomResult<usize> {
    let ctx = state
        .context_engine_handle()
        .ok_or_else(|| PanomError::Window("ContextEngine başlatılmadı".to_owned()))?;
    let cleared = tauri::async_runtime::spawn_blocking(move || ctx.reset_learning())
        .await
        .map_err(|e| PanomError::Window(e.to_string()))??;
    let _ = app.emit("panom://context-updated", ());
    Ok(cleared)
}

#[tauri::command]
pub async fn simulate_context_ranking(
    state: State<'_, AppState>,
    input: ContextSimulationInput,
) -> PanomResult<RankedContextResponse> {
    let ctx = state
        .context_engine_handle()
        .ok_or_else(|| PanomError::Window("ContextEngine başlatılmadı".to_owned()))?;
    // F7-A02: Read-only simulator MUST NOT mutate live `last_context_state`.
    let mut resp = tauri::async_runtime::spawn_blocking(move || ctx.simulate_context(&input))
        .await
        .map_err(|e| PanomError::Window(e.to_string()))??;
    if state.security_config().hide_locked_counts_when_locked && resp.locked_match_hint.is_some() {
        resp.locked_match_hint = Some("Kilitli kasada potansiyel eşleşme mevcut (Kasa Kilitli)".to_owned());
    }
    Ok(resp)
}

// ---------------------------------------------------------------------------
// FAZ-08: Notes, Templates, Folders, Unified Search v2, TOTP/2FA & StickySession
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn storage_update_folder(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    name: String,
    color: Option<String>,
    clear_color: Option<bool>,
    icon: Option<String>,
) -> PanomResult<bool> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let ok = tauri::async_runtime::spawn_blocking(move || {
        let color_patch = if clear_color == Some(true) {
            Some("")
        } else {
            color.as_deref()
        };
        engine.update_folder_with_meta(&id, &name, color_patch, icon.as_deref())
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    if ok {
        if !app.webview_windows().is_empty() {
            let _ = app.emit("panom://notes-updated", ());
        }
        crate::schedule_debounced_auto_backup(&app);
    }
    Ok(ok)
}

#[tauri::command]
pub async fn storage_reorder_folders(
    app: AppHandle,
    state: State<'_, AppState>,
    ordered_ids: Vec<String>,
) -> PanomResult<()> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.reorder_folders(&ordered_ids))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://notes-updated", ());
    }
    crate::schedule_debounced_auto_backup(&app);
    Ok(())
}

#[tauri::command]
pub async fn notes_list_all(
    state: State<'_, AppState>,
    folder_id: Option<String>,
    category: Option<String>,
    pinned_only: bool,
) -> PanomResult<Vec<NoteSummaryRecord>> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let hide_counts = state.security_config().hide_locked_counts_when_locked;
    let active_profile = state.system_runtime.active_profile_id();
    let mut notes = tauri::async_runtime::spawn_blocking(move || {
        let mut list = engine.list_notes(folder_id.as_deref(), category.as_deref(), pinned_only)?;
        list.retain(|n| {
            crate::storage::profiles::matches_active_profile(
                n.profile_id.as_deref(),
                &active_profile,
            )
        });
        Ok::<_, PanomError>(list)
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    if hide_counts {
        scrub_locked_note_counts(&mut notes);
    }
    Ok(notes)
}

#[tauri::command]
pub async fn notes_upsert(
    app: AppHandle,
    state: State<'_, AppState>,
    input: UpsertNoteInput,
    profile_id: Option<String>,
) -> PanomResult<String> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let mgr = state.sync_manager_handle();
    let engine_sync = std::sync::Arc::clone(&engine);
    let locked = input.is_locked;
    let title_c = input.title.clone();
    let id = tauri::async_runtime::spawn_blocking(move || {
        let nid = engine.upsert_note(&input)?;
        if profile_id.is_some() {
            engine.set_item_profile_id("note", &nid, profile_id.as_deref())?;
        }
        Ok::<_, PanomError>(nid)
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    if !locked {
        let payload = serde_json::json!({ "id": &id, "title": title_c, "body": "" }).to_string();
        mgr.enqueue_note_sync_oplog(
            &engine_sync,
            "note",
            &id,
            "upsert",
            &payload,
            false,
            Some(&app),
        );
    }
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://notes-updated", &id);
    }
    crate::schedule_debounced_auto_backup(&app);
    Ok(id)
}

#[tauri::command]
pub async fn notes_delete(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> PanomResult<bool> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let mgr = state.sync_manager_handle();
    let engine_sync = std::sync::Arc::clone(&engine);
    let id_c = id.clone();
    let deleted = tauri::async_runtime::spawn_blocking(move || engine.delete_note(&id))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    if deleted {
        let payload = serde_json::json!({ "id": &id_c, "deleted": true }).to_string();
        mgr.enqueue_note_sync_oplog(
            &engine_sync,
            "note",
            &id_c,
            "delete",
            &payload,
            false,
            Some(&app),
        );
    }
    if deleted {
        if !app.webview_windows().is_empty() {
            let _ = app.emit("panom://notes-updated", ());
        }
        crate::schedule_debounced_auto_backup(&app);
    }
    Ok(deleted)
}

#[tauri::command]
pub async fn notes_trash(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> PanomResult<bool> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let trashed = tauri::async_runtime::spawn_blocking(move || engine.trash_note(&id))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    if trashed {
        if !app.webview_windows().is_empty() {
            let _ = app.emit("panom://notes-updated", ());
        }
        crate::schedule_debounced_auto_backup(&app);
    }
    Ok(trashed)
}

#[tauri::command]
pub async fn notes_restore_trashed(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> PanomResult<bool> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let restored = tauri::async_runtime::spawn_blocking(move || engine.restore_trashed_note(&id))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    if restored {
        if !app.webview_windows().is_empty() {
            let _ = app.emit("panom://notes-updated", ());
        }
        crate::schedule_debounced_auto_backup(&app);
    }
    Ok(restored)
}

#[tauri::command]
pub async fn notes_list_trashed(
    state: State<'_, AppState>,
) -> PanomResult<Vec<crate::storage::notes::TrashedNoteRecord>> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.list_trashed_notes())
        .await
        .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn notes_empty_trash(
    app: AppHandle,
    state: State<'_, AppState>,
) -> PanomResult<u64> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let purged = tauri::async_runtime::spawn_blocking(move || engine.empty_trash())
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    if purged > 0 {
        if !app.webview_windows().is_empty() {
            let _ = app.emit("panom://notes-updated", ());
        }
        crate::schedule_debounced_auto_backup(&app);
    }
    Ok(purged)
}

#[tauri::command]
pub async fn notes_save_version(
    state: State<'_, AppState>,
    note_id: String,
) -> PanomResult<Option<String>> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.save_note_version(&note_id))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn notes_list_versions(
    state: State<'_, AppState>,
    note_id: String,
) -> PanomResult<Vec<crate::storage::notes::NoteVersionRecord>> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.list_note_versions(&note_id))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn notes_restore_version(
    app: AppHandle,
    state: State<'_, AppState>,
    note_id: String,
    version_id: String,
) -> PanomResult<bool> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let ok = tauri::async_runtime::spawn_blocking(move || {
        engine.restore_note_version(&note_id, &version_id)
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    if ok && !app.webview_windows().is_empty() {
        let _ = app.emit("panom://notes-updated", ());
    }
    Ok(ok)
}

#[tauri::command]
pub async fn templates_list(
    state: State<'_, AppState>,
) -> PanomResult<Vec<crate::storage::notes::CustomTemplateRecord>> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.list_custom_templates())
        .await
        .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn templates_save(
    state: State<'_, AppState>,
    id: Option<String>,
    name: String,
    icon: String,
    category_hint: String,
    blocks: Vec<crate::storage::notes::NoteBlockDraft>,
) -> PanomResult<crate::storage::notes::CustomTemplateRecord> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || {
        engine.save_custom_template(id, &name, &icon, &category_hint, blocks)
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn templates_delete(state: State<'_, AppState>, id: String) -> PanomResult<bool> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.delete_custom_template(&id))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn notes_toggle_pin(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    pinned: bool,
) -> PanomResult<bool> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let ok = tauri::async_runtime::spawn_blocking(move || engine.toggle_note_pin(&id, pinned))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    if ok && !app.webview_windows().is_empty() {
        let _ = app.emit("panom://notes-updated", ());
    }
    Ok(ok)
}

#[tauri::command]
pub async fn notes_create_from_template(
    app: AppHandle,
    state: State<'_, AppState>,
    template_id: String,
    folder_id: Option<String>,
) -> PanomResult<String> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let nid = tauri::async_runtime::spawn_blocking(move || {
        engine.create_note_from_template(&template_id, folder_id.as_deref())
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://notes-updated", &nid);
    }
    crate::schedule_debounced_auto_backup(&app);
    Ok(nid)
}

#[tauri::command]
pub async fn notes_update_block(
    app: AppHandle,
    state: State<'_, AppState>,
    input: UpdateNoteBlockInput,
) -> PanomResult<bool> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let mgr = state.sync_manager_handle();
    let engine_sync = std::sync::Arc::clone(&engine);
    let block_id = input.block_id.clone();
    let content_c = input.content.clone();
    let locked = input.is_locked || input.block_type == "secret";
    let ok = tauri::async_runtime::spawn_blocking(move || engine.update_note_block(&input))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    if ok && !locked {
        let payload = serde_json::json!({
            "blockId": &block_id,
            "title": "Windows Not Bloğu",
            "body": content_c,
        })
        .to_string();
        mgr.enqueue_note_sync_oplog(
            &engine_sync,
            "note_block",
            &block_id,
            "upsert",
            &payload,
            false,
            Some(&app),
        );
    }
    if ok && !app.webview_windows().is_empty() {
        let _ = app.emit("panom://notes-updated", ());
    }
    Ok(ok)
}

#[tauri::command]
pub async fn notes_delete_block(
    app: AppHandle,
    state: State<'_, AppState>,
    block_id: String,
) -> PanomResult<bool> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let mgr = state.sync_manager_handle();
    let engine_sync = std::sync::Arc::clone(&engine);
    let bid_c = block_id.clone();
    let ok = tauri::async_runtime::spawn_blocking(move || engine.delete_note_block(&block_id))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    if ok {
        let payload = serde_json::json!({ "blockId": &bid_c, "deleted": true }).to_string();
        mgr.enqueue_note_sync_oplog(
            &engine_sync,
            "note_block",
            &bid_c,
            "delete",
            &payload,
            false,
            Some(&app),
        );
    }
    if ok && !app.webview_windows().is_empty() {
        let _ = app.emit("panom://notes-updated", ());
    }
    Ok(ok)
}

#[tauri::command]
pub async fn notes_reorder(
    app: AppHandle,
    state: State<'_, AppState>,
    ordered_ids: Vec<String>,
) -> PanomResult<()> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.reorder_notes(&ordered_ids))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://notes-updated", ());
    }
    Ok(())
}

#[tauri::command]
pub async fn notes_reorder_blocks(
    app: AppHandle,
    state: State<'_, AppState>,
    note_id: String,
    ordered_ids: Vec<String>,
) -> PanomResult<()> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.reorder_note_blocks(&note_id, &ordered_ids))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://notes-updated", ());
    }
    Ok(())
}

#[tauri::command]
pub async fn notes_toggle_block_checked(
    app: AppHandle,
    state: State<'_, AppState>,
    block_id: String,
    checked: bool,
) -> PanomResult<bool> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let ok = tauri::async_runtime::spawn_blocking(move || {
        engine.toggle_note_block_checked(&block_id, checked)
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    if ok && !app.webview_windows().is_empty() {
        let _ = app.emit("panom://notes-updated", ());
    }
    Ok(ok)
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn queue_get_state(state: State<'_, AppState>) -> PasteQueueSnapshot {
    state.queue_manager.snapshot()
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn queue_get_domain_hint(state: State<'_, AppState>) -> Option<DomainFormFlowHint> {
    let decision = resolve_effective_decision(&state);
    let target_hwnd = decision.as_ref().map_or(0, |d| d.target_hwnd);
    let dom = state
        .last_context_state_if_fresh(target_hwnd, now_epoch_ms())
        .and_then(|c| c.snapshot.domain);
    let storage = state.storage_engine_handle();
    let vault_unlocked = storage
        .as_ref()
        .is_some_and(|s| s.diagnostics().vault_unlocked);
    state.queue_manager.get_domain_form_hint_with_storage(
        dom.as_deref(),
        storage.as_deref(),
        vault_unlocked,
    )
}

#[tauri::command]
pub async fn queue_start_from_note(
    app: AppHandle,
    state: State<'_, AppState>,
    note_id: String,
    template_inputs: Option<HashMap<String, String>>,
    flow_overrides: Option<Vec<QueueFlowOverride>>,
) -> PanomResult<PasteQueueSnapshot> {
    let state_arc = state.inner();
    let storage = state_arc
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let totp_cfg = state_arc.totp_config_snapshot();
    let inputs = template_inputs.unwrap_or_default();
    let overrides = flow_overrides.unwrap_or_default();

    let decision = resolve_effective_decision(state_arc);
    let target_hwnd = decision.as_ref().map_or(0, |d| d.target_hwnd);
    let target_proc = decision.as_ref().and_then(|d| d.process_name.clone());
    let dom_hint = state_arc
        .last_context_state_if_fresh(target_hwnd, now_epoch_ms())
        .and_then(|c| c.snapshot.domain);

    let nid_prep = note_id.clone();
    let batch = tauri::async_runtime::spawn_blocking(move || {
        prepare_note_automation_steps(&storage, &totp_cfg, &nid_prep, &inputs, &overrides, false)
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))??;

    if batch.resolved_tpl_count > 0 {
        state_arc
            .transforms_telemetry
            .templates_resolved_count
            .fetch_add(batch.resolved_tpl_count, Ordering::Relaxed);
    }
    let snap = state_arc
        .queue_manager
        .start_batch(batch, dom_hint.as_deref(), target_hwnd, target_proc);
    if state_arc.queue_hud_guard.search_focus_active.load(Ordering::Acquire) {
        windows_mgr::set_queue_hud_prompt_focus(&app, false);
    }
    let _ = windows_mgr::hide_popup(&app);
    windows_mgr::open_queue_hud(&app)?;
    let _ = app.emit("panom://queue-updated", &snap);
    Ok(snap)
}

#[tauri::command]
pub async fn queue_start_from_clips(
    app: AppHandle,
    state: State<'_, AppState>,
    clip_ids: Option<Vec<String>>,
    last_n: Option<usize>,
) -> PanomResult<PasteQueueSnapshot> {
    let state_arc = state.inner();
    let storage = state_arc
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let ids = clip_ids.unwrap_or_default();
    let decision = resolve_effective_decision(state_arc);
    let target_hwnd = decision.as_ref().map_or(0, |d| d.target_hwnd);
    let target_proc = decision.as_ref().and_then(|d| d.process_name.clone());

    let batch = tauri::async_runtime::spawn_blocking(move || {
        prepare_clips_automation_steps(&storage, &ids, last_n)
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))??;

    let snap = state_arc
        .queue_manager
        .start_batch(batch, None, target_hwnd, target_proc);
    let _ = windows_mgr::hide_popup(&app);
    windows_mgr::open_queue_hud(&app)?;
    let _ = app.emit("panom://queue-updated", &snap);
    Ok(snap)
}

#[tauri::command]
pub async fn queue_paste_next(
    app: AppHandle,
    state: State<'_, AppState>,
    suffix: Option<PasteSuffix>,
    step_separator: Option<crate::automation::QueueStepSeparator>,
) -> PanomResult<PasteOutcome> {
    let state_arc = state.inner();
    let paste_engine = state_arc
        .paste_engine_handle()
        .ok_or_else(|| PanomError::Window("PasteEngine başlatılmadı".to_owned()))?;
    let qmgr = std::sync::Arc::clone(&state_arc.queue_manager);
    let storage = state_arc.storage_engine_handle();
    let totp_cfg = state_arc.totp_config_snapshot();
    let decision = resolve_effective_decision(state_arc);
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        execute_next_queue_step(
            &paste_engine,
            &qmgr,
            decision.as_ref(),
            suffix,
            step_separator,
            storage.as_ref().map(|st| (st, &totp_cfg)),
        )
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))?;

    let (outcome, snap, finished) = match outcome {
        Ok(res) => res,
        Err(err) => {
            let err_snap = state_arc.queue_manager.record_step_failure(err.to_string());
            let _ = app.emit("panom://queue-updated", &err_snap);
            return Err(err);
        }
    };

    let _ = app.emit("panom://paste-completed", &outcome);
    let _ = app.emit("panom://queue-updated", &snap);
    if finished {
        let _ = windows_mgr::close_queue_hud(&app);
    }
    Ok(outcome)
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn queue_resize_hud(app: AppHandle, height: f64) {
    windows_mgr::resize_queue_hud(&app, height);
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn set_queue_hud_prompt_focus(app: AppHandle, enabled: bool) {
    windows_mgr::set_queue_hud_prompt_focus(&app, enabled);
}

#[tauri::command]
pub async fn queue_step_prev(
    app: AppHandle,
    state: State<'_, AppState>,
    undo_ctrl_z: Option<bool>,
) -> PanomResult<PasteQueueSnapshot> {
    let qmgr = std::sync::Arc::clone(&state.queue_manager);
    let do_undo = undo_ctrl_z.unwrap_or(false);
    let snap = tauri::async_runtime::spawn_blocking(move || {
        if do_undo {
            undo_last_queue_step_with_ctrl_z(&qmgr)
        } else {
            Ok(qmgr.prev_step(false).0)
        }
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))??;
    let _ = app.emit("panom://queue-updated", &snap);
    Ok(snap)
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn queue_step_skip(app: AppHandle, state: State<'_, AppState>) -> PasteQueueSnapshot {
    let snap = state.queue_manager.skip_step();
    let _ = app.emit("panom://queue-updated", &snap);
    if !snap.active {
        let _ = windows_mgr::close_queue_hud(&app);
    }
    snap
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn queue_jump_to(
    app: AppHandle,
    state: State<'_, AppState>,
    index: usize,
) -> PasteQueueSnapshot {
    let snap = state.queue_manager.jump_to(index);
    let _ = app.emit("panom://queue-updated", &snap);
    snap
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn queue_toggle_pause(app: AppHandle, state: State<'_, AppState>) -> PasteQueueSnapshot {
    let snap = state.queue_manager.toggle_pause();
    let _ = app.emit("panom://queue-updated", &snap);
    snap
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn queue_set_target_lock(
    app: AppHandle,
    state: State<'_, AppState>,
    locked: bool,
) -> PasteQueueSnapshot {
    let fallback_hwnd = resolve_effective_decision(&state).map_or(0, |d| d.target_hwnd);
    let snap = state.queue_manager.set_target_lock(locked, fallback_hwnd);
    let _ = app.emit("panom://queue-updated", &snap);
    snap
}

#[tauri::command]
pub async fn queue_run_active_tab_chain(
    app: AppHandle,
    state: State<'_, AppState>,
    delay_ms: Option<u32>,
    step_separator: Option<crate::automation::QueueStepSeparator>,
) -> PanomResult<TabChainOutcome> {
    let state_arc = state.inner();
    let paste_engine = state_arc
        .paste_engine_handle()
        .ok_or_else(|| PanomError::Window("PasteEngine başlatılmadı".to_owned()))?;
    let sep = step_separator.unwrap_or(crate::automation::QueueStepSeparator::Tab);
    let batch = state_arc
        .queue_manager
        .build_active_chain_batch(sep)
        .ok_or_else(|| PanomError::Config("Etkin bekleyen kuyruk adımı yok".to_owned()))?;
    let decision = resolve_effective_decision(state_arc);
    let target_hwnd = decision.as_ref().map_or(0, |d| d.target_hwnd);
    if let Some(lock_msg) = state_arc.queue_manager.verify_locked_target_or_pause(target_hwnd) {
        let snap = state_arc.queue_manager.snapshot();
        let _ = app.emit("panom://queue-updated", &snap);
        return Err(PanomError::Window(lock_msg));
    }
    let pre_uipi_elevated = if target_hwnd != 0 {
        tauri::async_runtime::spawn_blocking(move || is_hwnd_elevated(target_hwnd))
            .await
            .unwrap_or(false)
    } else {
        false
    };
    if !pre_uipi_elevated {
        let handle = app.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            let _ = windows_mgr::hide_popup(&handle);
        })
        .await;
    }
    let dom_hint = state_arc
        .last_context_state_if_fresh(target_hwnd, now_epoch_ms())
        .and_then(|c| c.snapshot.domain);
    let opts = TabChainOptions {
        delay_ms,
        target_hwnd,
        target_process: decision.as_ref().and_then(|d| d.process_name.clone()),
        target_control_type: decision.as_ref().map_or(0, |d| d.control_type_id),
        adapter_id: decision.as_ref().and_then(|d| d.adapter_id.clone()),
        domain_hint: dom_hint,
        uipi_elevated: pre_uipi_elevated,
    };
    let abort_epoch = std::sync::Arc::clone(&state_arc.automation_abort_epoch);
    let qmgr = std::sync::Arc::clone(&state_arc.queue_manager);
    let sticky = &state_arc.sticky_session;
    let outcome = tokio::task::block_in_place(|| {
        run_tab_chain(&paste_engine, sticky, &qmgr, &abort_epoch, batch, &opts)
    })?;
    if outcome.completed_all {
        qmgr.clear();
        let snap = qmgr.snapshot();
        let _ = app.emit("panom://queue-updated", &snap);
        let _ = windows_mgr::close_queue_hud(&app);
    } else if outcome.steps_executed > 0 {
        qmgr.advance_completed_steps(outcome.steps_executed);
        let snap = qmgr.snapshot();
        let _ = app.emit("panom://queue-updated", &snap);
    }
    let _ = app.emit("panom://paste-completed", &outcome.paste_outcome);
    Ok(outcome)
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn queue_cancel(app: AppHandle, state: State<'_, AppState>) -> PasteQueueSnapshot {
    state.queue_manager.clear();
    let snap = state.queue_manager.snapshot();
    let _ = app.emit("panom://queue-updated", &snap);
    let _ = windows_mgr::close_queue_hud(&app);
    snap
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn queue_run_tab_chain(
    app: AppHandle,
    state: State<'_, AppState>,
    note_id: String,
    template_inputs: Option<HashMap<String, String>>,
    flow_overrides: Option<Vec<QueueFlowOverride>>,
    delay_ms: Option<u32>,
    step_separator: Option<crate::automation::QueueStepSeparator>,
) -> PanomResult<TabChainOutcome> {
    let state_arc = state.inner();
    let storage = state_arc
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let paste_engine = state_arc
        .paste_engine_handle()
        .ok_or_else(|| PanomError::Window("PasteEngine başlatılmadı".to_owned()))?;
    let decision = resolve_effective_decision(state_arc);
    let target_hwnd = decision.as_ref().map_or(0, |d| d.target_hwnd);
    if let Some(lock_msg) = state_arc.queue_manager.verify_locked_target_or_pause(target_hwnd) {
        let snap = state_arc.queue_manager.snapshot();
        let _ = app.emit("panom://queue-updated", &snap);
        return Err(PanomError::Window(lock_msg));
    }

    let pre_uipi_elevated = if target_hwnd != 0 {
        tauri::async_runtime::spawn_blocking(move || is_hwnd_elevated(target_hwnd))
            .await
            .unwrap_or(false)
    } else {
        false
    };

    let storage_prep = storage.clone();
    let totp_cfg_prep = state_arc.totp_config_snapshot();
    let note_id_prep = note_id.clone();
    let inputs = template_inputs.unwrap_or_default();
    let overrides = flow_overrides.unwrap_or_default();
    let sep = step_separator.unwrap_or(crate::automation::QueueStepSeparator::Tab);
    let batch = tauri::async_runtime::spawn_blocking(move || {
        crate::automation::prepare_note_automation_steps_with_separator(
            &storage_prep,
            &totp_cfg_prep,
            &note_id_prep,
            &inputs,
            &overrides,
            true,
            sep,
        )
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))??;

    if batch.resolved_tpl_count > 0 {
        state_arc
            .transforms_telemetry
            .templates_resolved_count
            .fetch_add(batch.resolved_tpl_count, Ordering::Relaxed);
    }

    prepare_target_window_for_paste(&app, state_arc, target_hwnd, pre_uipi_elevated, true).await;

    let dom_hint = state_arc
        .last_context_state_if_fresh(target_hwnd, now_epoch_ms())
        .and_then(|c| c.snapshot.domain);
    let opts = TabChainOptions {
        delay_ms,
        target_hwnd,
        target_process: decision.as_ref().and_then(|d| d.process_name.clone()),
        target_control_type: decision.as_ref().map_or(0, |d| d.control_type_id),
        adapter_id: decision.as_ref().and_then(|d| d.adapter_id.clone()),
        domain_hint: dom_hint,
        uipi_elevated: pre_uipi_elevated,
    };

    let abort_epoch = std::sync::Arc::clone(&state_arc.automation_abort_epoch);
    let qmgr = std::sync::Arc::clone(&state_arc.queue_manager);
    let sticky = &state_arc.sticky_session;
    let outcome = tokio::task::block_in_place(|| {
        run_tab_chain(&paste_engine, sticky, &qmgr, &abort_epoch, batch, &opts)
    })?;

    if outcome.paste_outcome.success {
        let storage_touch = storage.clone();
        let nid_touch = note_id.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || storage_touch.touch_note_used(&nid_touch))
            .await;
        record_paste_context_feedback(&app, state_arc, target_hwnd, "note", &note_id).await;
    }
    let _ = app.emit("panom://paste-completed", &outcome.paste_outcome);
    Ok(outcome)
}

pub(crate) fn queue_paste_next_from_trigger(
    app: &AppHandle,
    decision: Option<&DetectionDecision>,
) {
    let Some(st) = app.try_state::<AppState>() else {
        return;
    };
    let Some(pe) = st.paste_engine_handle() else {
        return;
    };
    let storage = st.storage_engine_handle();
    let totp_cfg = st.totp_config_snapshot();
    match execute_next_queue_step(
        &pe,
        &st.queue_manager,
        decision,
        None,
        None,
        storage.as_ref().map(|s| (s, &totp_cfg)),
    ) {
        Ok((outcome, snap, finished)) => {
            if !app.webview_windows().is_empty() {
                let _ = app.emit("panom://paste-completed", &outcome);
                let _ = app.emit("panom://queue-updated", &snap);
            }
            if finished {
                let _ = windows_mgr::close_queue_hud(app);
            }
        }
        Err(err) => {
            let snap = st.queue_manager.record_step_failure(err.to_string());
            if !app.webview_windows().is_empty() {
                let _ = app.emit("panom://queue-updated", &snap);
            }
        }
    }
}

pub(crate) fn queue_paste_next_hotkey_blocking(app: &AppHandle) {
    let Some(st) = app.try_state::<AppState>() else {
        return;
    };
    if !st.queue_manager.is_active_unpaused() {
        return;
    }
    let (cx, cy) = crate::input::system_guard::physical_cursor_pos();
    let req = crate::input::TriggerRequest {
        x: cx,
        y: cy,
        dpi: 96,
        source: crate::input::TriggerSource::GlobalHotkey,
        pointer: crate::input::InputPointerKind::Mouse,
        pre_heated: false,
        force_everywhere: true,
        foreground_process: None,
        uipi_elevated: false,
        suppressed_reason: None,
    };
    let decision = st
        .probe_for_trigger(&req)
        .or_else(|| resolve_effective_decision(&st));
    queue_paste_next_from_trigger(app, decision.as_ref());
}

#[tauri::command]
pub async fn storage_unified_search(
    state: State<'_, AppState>,
    query: String,
    limit: Option<usize>,
) -> PanomResult<UnifiedSearchResponse> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let totp_cfg = state.totp_config();
    let hide_counts = state.security_config().hide_locked_counts_when_locked;
    let active_profile = state.system_runtime.active_profile_id();
    let cap = limit.unwrap_or(40).clamp(1, 200);
    let mut res = tauri::async_runtime::spawn_blocking(move || {
        let mut out = engine.unified_search(&query, &totp_cfg, now_unix_secs(), cap)?;
        out.notes.retain(|n| {
            crate::storage::profiles::matches_active_profile(
                n.profile_id.as_deref(),
                &active_profile,
            )
        });
        Ok::<_, PanomError>(out)
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    if hide_counts {
        scrub_locked_clip_counts(&mut res.clips);
        scrub_locked_note_counts(&mut res.notes);
    }
    Ok(res)
}

#[tauri::command]
pub async fn totp_list_live(state: State<'_, AppState>) -> PanomResult<Vec<TotpLiveRecord>> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let cfg = state.totp_config();
    let hide_counts = state.security_config().hide_locked_counts_when_locked;
    let mut rows =
        tauri::async_runtime::spawn_blocking(move || engine.list_totp_live(&cfg, now_unix_secs()))
            .await
            .map_err(|e| PanomError::Database(e.to_string()))??;
    if hide_counts {
        for entry in &mut rows {
            if entry.is_locked {
                entry.use_count = 0;
            }
        }
    }
    Ok(rows)
}

#[tauri::command]
pub async fn totp_import_text(
    app: AppHandle,
    state: State<'_, AppState>,
    raw: String,
    fallback_issuer: Option<String>,
    fallback_account: Option<String>,
) -> PanomResult<Vec<String>> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let ids = tauri::async_runtime::spawn_blocking(move || {
        let parsed = parse_totp_import_input(
            &raw,
            fallback_issuer.as_deref(),
            fallback_account.as_deref(),
        )?;
        engine.import_totp_accounts(&parsed)
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://totp-updated", ());
    }
    Ok(ids)
}

#[tauri::command]
pub async fn totp_import_from_clipboard_qr(
    app: AppHandle,
    state: State<'_, AppState>,
) -> PanomResult<Vec<String>> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let ids = tauri::async_runtime::spawn_blocking(move || -> PanomResult<Vec<String>> {
        let accounts = match capture_clipboard_payload_fast(
            0,
            true,
            false,
            64 * 1024,
            10 * 1024 * 1024,
            None,
            None,
        ) {
            FastCaptureOutcome::Captured(cap) => match cap.payload {
                CapturedClipboardPayload::Image {
                    png_bytes,
                    dib_bytes,
                } => {
                    let img = if let Some(p) = png_bytes {
                        p
                    } else if let Some(d) = dib_bytes {
                        process_clipboard_image(None, Some(&d), 10 * 1024 * 1024)?.png_bytes
                    } else {
                        return Err(PanomError::Config(
                            "Panoda QR çözümlenecek görsel verisi bulunamadı".to_owned(),
                        ));
                    };
                    decode_qr_totp_from_image_bytes(&img)?
                }
                CapturedClipboardPayload::Text { text } => {
                    parse_totp_import_input(&text, None, None)?
                }
                CapturedClipboardPayload::Files { .. } => {
                    return Err(PanomError::Config(
                        "Panoda dosya listesi var; QR görseli veya otpauth:// URI kopyalayın"
                            .to_owned(),
                    ));
                }
            },
            _ => {
                return Err(PanomError::Config(
                    "Panoda QR görseli veya otpauth:// URI okunamadı".to_owned(),
                ));
            }
        };
        engine.import_totp_accounts(&accounts)
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://totp-updated", ());
    }
    Ok(ids)
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub async fn totp_import_from_image_bytes(
    app: AppHandle,
    state: State<'_, AppState>,
    request: tauri::ipc::Request<'_>,
) -> PanomResult<Vec<String>> {
    let bytes: Vec<u8> = match request.body() {
        tauri::ipc::InvokeBody::Raw(raw) => raw.clone(),
        tauri::ipc::InvokeBody::Json(val) => val
            .get("bytes")
            .and_then(|v| serde_json::from_value::<Vec<u8>>(v.clone()).ok())
            .ok_or_else(|| PanomError::Config("QR görsel verisi çözümlenemedi".to_owned()))?,
    };
    if bytes.is_empty() || bytes.len() > 10 * 1024 * 1024 {
        return Err(PanomError::Config(
            "QR görsel boyutu geçersiz (1 byte .. 10 MB arası olmalı)".to_owned(),
        ));
    }
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let ids = tauri::async_runtime::spawn_blocking(move || {
        let accounts = decode_qr_totp_from_image_bytes(&bytes)?;
        engine.import_totp_accounts(&accounts)
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://totp-updated", ());
    }
    Ok(ids)
}

#[tauri::command]
pub async fn totp_import_from_screen_snip(
    app: AppHandle,
    state: State<'_, AppState>,
) -> PanomResult<Vec<String>> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    if state.popup_guard.visible.load(Ordering::Acquire) {
        let h = app.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || crate::windows_mgr::hide_popup(&h)).await;
        std::thread::sleep(std::time::Duration::from_millis(45));
    }
    let ids = tauri::async_runtime::spawn_blocking(move || -> PanomResult<Vec<String>> {
        let snip = match crate::ocr::snip_overlay::capture_snip_region_interactive() {
            Ok(s) => s,
            Err(crate::ocr::snip_overlay::SnipAbortReason::Cancelled) => return Ok(Vec::new()),
            Err(crate::ocr::snip_overlay::SnipAbortReason::AlreadyActive) => {
                return Err(PanomError::Window("Ekran kırpma seçimi zaten açık.".to_owned()));
            }
            Err(crate::ocr::snip_overlay::SnipAbortReason::Unavailable) => {
                return Err(PanomError::Window("Ekran yakalama yüzeyi başlatılamadı".to_owned()));
            }
        };
        let accounts = crate::totp::decode_qr_totp_from_bgra(snip.width, snip.height, &snip.bgra)?;
        engine.import_totp_accounts(&accounts)
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))??;
    if !ids.is_empty() && !app.webview_windows().is_empty() {
        let _ = app.emit("panom://totp-updated", ());
    }
    Ok(ids)
}

#[tauri::command]
pub async fn totp_delete(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> PanomResult<bool> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let deleted = tauri::async_runtime::spawn_blocking(move || engine.delete_totp_entry(&id))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    if deleted && !app.webview_windows().is_empty() {
        let _ = app.emit("panom://totp-updated", ());
    }
    Ok(deleted)
}

#[tauri::command]
pub async fn totp_paste_code(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    suffix: Option<PasteSuffix>,
) -> PanomResult<PasteOutcome> {
    let state_arc = state.inner();
    let storage = state_arc
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let paste_engine = state_arc
        .paste_engine_handle()
        .ok_or_else(|| PanomError::Window("PasteEngine başlatılmadı".to_owned()))?;
    let cfg = state_arc.totp_config();
    let decision = resolve_effective_decision(state_arc);
    let target_hwnd = decision.as_ref().map_or(0, |d| d.target_hwnd);
    if let Some(lock_msg) = state_arc.queue_manager.verify_locked_target_or_pause(target_hwnd) {
        let snap = state_arc.queue_manager.snapshot();
        let _ = app.emit("panom://queue-updated", &snap);
        return Err(PanomError::Window(lock_msg));
    }

    let pre_uipi_elevated = if target_hwnd != 0 {
        tauri::async_runtime::spawn_blocking(move || is_hwnd_elevated(target_hwnd))
            .await
            .unwrap_or(false)
    } else {
        false
    };

    let id_for_ctx = id.clone();
    let cfg_for_paste = cfg.clone();
    let (code, issuer) =
        tauri::async_runtime::spawn_blocking(move || storage.get_totp_paste_code(&id, &cfg_for_paste, now_unix_secs()))
            .await
            .map_err(|e| PanomError::Window(e.to_string()))??;

    prepare_target_window_for_paste(&app, state_arc, target_hwnd, pre_uipi_elevated, true).await;

    let outcome = tauri::async_runtime::spawn_blocking(move || -> PanomResult<PasteOutcome> {
        let req = PasteCommandInput {
            text: (*code).clone(),
            use_live_clipboard: false,
            session_item_id: None,
            storage_item_id: None,
            note_id: None,
            is_sensitive: true,
            suffix,
            plain_text_only: Some(true),
            secret_wipe_override_secs: Some(cfg.auto_wipe_secs),
            template_inputs: None,
            restore_clipboard_override: None,
            force_clipboard_paste: None,
            skip_template_resolution: Some(true),
        };
        let mut out = paste_engine.execute_paste(&req, decision.as_ref())?;
        if out.success {
            out.message = format!(
                "{issuer} 2FA kodu yapıştırıldı ({} sn imha aktif)",
                cfg.auto_wipe_secs.clamp(5, 120)
            );
        }
        Ok(out)
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))??;

    let _ = app.emit("panom://paste-completed", &outcome);
    if outcome.success {
        record_paste_context_feedback(&app, state_arc, target_hwnd, "totp", &id_for_ctx).await;
    }
    Ok(outcome)
}

#[tauri::command]
pub async fn totp_copy_code(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> PanomResult<u32> {
    let storage = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let paste_engine = state
        .paste_engine_handle()
        .ok_or_else(|| PanomError::Window("PasteEngine başlatılmadı".to_owned()))?;
    let cfg = state.totp_config();
    let wipe = tauri::async_runtime::spawn_blocking(move || -> PanomResult<u32> {
        let (code, _issuer) = storage.get_totp_paste_code(&id, &cfg, now_unix_secs())?;
        paste_engine.copy_sensitive_with_wipe(&code, cfg.auto_wipe_secs)
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))??;
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://totp-updated", ());
    }
    Ok(wipe)
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn totp_get_config(state: State<'_, AppState>) -> TotpConfig {
    state.totp_config()
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn totp_update_config(
    app: AppHandle,
    state: State<'_, AppState>,
    config: TotpConfig,
) -> PanomResult<TotpConfig> {
    let saved = state.update_totp_config(config)?;
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://totp-updated", ());
    }
    Ok(saved)
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn sticky_session_get(state: State<'_, AppState>) -> StickySessionSnapshot {
    let dec = state.last_detection_decision();
    let hwnd = dec.as_ref().map_or(0, |d| d.target_hwnd);
    let proc = dec.as_ref().and_then(|d| d.process_name.as_deref());
    state
        .sticky_session
        .snapshot(hwnd, proc, now_epoch_ms())
}

#[tauri::command]
pub async fn sticky_session_start(
    state: State<'_, AppState>,
    note_id: String,
    pasted_block_id: Option<String>,
) -> PanomResult<StickySessionSnapshot> {
    let state_arc = state.inner();
    let storage = state_arc
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let dec = resolve_effective_decision(state_arc);
    let hwnd = dec.as_ref().map_or(0, |d| d.target_hwnd);
    let proc_name = dec.as_ref().and_then(|d| d.process_name.clone());
    let nid = note_id.clone();

    let (title, ordered_ids) = tauri::async_runtime::spawn_blocking(move || {
        let t = storage.read_note_title(&nid)?;
        let blocks = storage.read_note_blocks(&nid)?;
        let ids: Vec<String> = blocks.into_iter().map(|b| b.id).collect();
        Ok::<_, PanomError>((t, ids))
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;

    state_arc.sticky_session.start_or_advance(
        &note_id,
        &title,
        proc_name.as_deref(),
        hwnd,
        pasted_block_id.as_deref(),
        &ordered_ids,
        now_epoch_ms(),
    );
    Ok(state_arc
        .sticky_session
        .snapshot(hwnd, proc_name.as_deref(), now_epoch_ms()))
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn sticky_session_finish(state: State<'_, AppState>) {
    state.sticky_session.clear();
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn sticky_session_set_open_everywhere(
    state: State<'_, AppState>,
    enabled: bool,
) -> StickySessionSnapshot {
    state.sticky_session.set_open_everywhere(enabled);
    let dec = state.last_detection_decision();
    let hwnd = dec.as_ref().map_or(0, |d| d.target_hwnd);
    let proc = dec.as_ref().and_then(|d| d.process_name.as_deref());
    state
        .sticky_session
        .snapshot(hwnd, proc, now_epoch_ms())
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn set_window_theme_chrome(app: AppHandle, dark: bool) {
    for win in app.webview_windows().values() {
        crate::win32_backdrop::set_window_dark_mode(win, dark);
    }
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://theme-changed", dark);
    }
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn set_studio_capture_shield(app: AppHandle, enabled: bool) -> bool {
    windows_mgr::set_studio_capture_shield(&app, enabled)
}

fn build_target_decision_for_hwnd(
    target_hwnd: isize,
    proc_name: Option<String>,
    win_title: Option<String>,
    reason: &str,
) -> DetectionDecision {
    DetectionDecision {
        x: 0,
        y: 0,
        accepted: true,
        is_password_field: false,
        field_kind: FieldKind::PlainText,
        layer: ProbeLayer::TimeoutFallback,
        latency_us: 0,
        timed_out: false,
        matched_depth: 0,
        target_hwnd,
        control_type_id: 0,
        aria_role: None,
        field_label: None,
        automation_id: None,
        help_text: None,
        window_title: win_title,
        adapter_id: None,
        process_name: proc_name,
        caret_rect: None,
        element_rect: None,
        reason: reason.to_owned(),
    }
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn transforms_get_state(state: State<'_, AppState>) -> TransformsStateSnapshot {
    state.transforms_state_snapshot()
}

const MAX_TRANSFORM_INPUT_BYTES: usize = 2 * 1024 * 1024;

fn validate_transform_input_size(text: &str) -> PanomResult<()> {
    if text.len() > MAX_TRANSFORM_INPUT_BYTES {
        return Err(PanomError::Config(format!(
            "Dönüşüm girdisi en fazla 2 MiB olabilir (alınan: {} bayt)",
            text.len()
        )));
    }
    Ok(())
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn transforms_update_config(
    app: AppHandle,
    state: State<'_, AppState>,
    config: TransformsConfig,
) -> PanomResult<TransformsConfig> {
    let updated = state.update_transforms_config(config)?;
    state.set_quick_actions_hotkey_enabled(updated.quick_actions_enabled);
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://transforms-config-updated", &updated);
    }
    Ok(updated)
}

#[tauri::command]
pub async fn transforms_apply(
    state: State<'_, AppState>,
    transform_id: String,
    text: String,
) -> PanomResult<TransformOutput> {
    validate_transform_input_size(&text)?;
    let out = tauri::async_runtime::spawn_blocking(move || apply_transform(&transform_id, &text))
        .await
        .map_err(|e| PanomError::Window(e.to_string()))??;
    state
        .transforms_telemetry
        .transforms_applied_count
        .fetch_add(1, Ordering::Relaxed);
    Ok(out)
}

#[tauri::command]
pub async fn transforms_apply_pipeline(
    state: State<'_, AppState>,
    step_ids: Vec<String>,
    text: String,
) -> PanomResult<TransformOutput> {
    validate_transform_input_size(&text)?;
    let out =
        tauri::async_runtime::spawn_blocking(move || apply_transform_pipeline(&step_ids, &text))
            .await
            .map_err(|e| PanomError::Window(e.to_string()))??;
    state
        .transforms_telemetry
        .transforms_applied_count
        .fetch_add(1, Ordering::Relaxed);
    Ok(out)
}

#[tauri::command]
pub async fn transforms_suggest(text: String) -> PanomResult<Vec<TransformDescriptor>> {
    validate_transform_input_size(&text)?;
    tauri::async_runtime::spawn_blocking(move || suggest_transforms_for_text(&text))
        .await
        .map_err(|e| PanomError::Window(e.to_string()))
}

#[tauri::command]
pub async fn transforms_polish_text(text: String) -> PanomResult<PolishOutcome> {
    validate_transform_input_size(&text)?;
    tauri::async_runtime::spawn_blocking(move || TextPolishWizard::polish(&text))
        .await
        .map_err(|e| PanomError::Window(e.to_string()))
}

#[tauri::command]
pub async fn transforms_check_spelling(
    state: State<'_, AppState>,
    text: String,
    language: Option<String>,
) -> PanomResult<SpellCheckReport> {
    validate_transform_input_size(&text)?;
    let cfg = state.transforms_config();
    if !cfg.enable_windows_spell_check {
        return Ok(SpellCheckReport {
            available: false,
            language: language.unwrap_or(cfg.spell_language),
            message: "Windows yazım denetimi ayarlarda devre dışı bırakılmış.".to_owned(),
            issues: Vec::new(),
        });
    }
    let lang = language.unwrap_or(cfg.spell_language);
    tauri::async_runtime::spawn_blocking(move || check_spelling_windows(&text, &lang))
        .await
        .map_err(|e| PanomError::Window(e.to_string()))
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn transforms_apply_wrap(
    text: String,
    sel_start_char: usize,
    sel_end_char: usize,
    wrap_type: WrapType,
    utf16_offsets: Option<bool>,
) -> SurgeonResult {
    if utf16_offsets.unwrap_or(false) {
        TextSurgeonEngine::apply_wrap_utf16(&text, sel_start_char, sel_end_char, wrap_type)
    } else {
        TextSurgeonEngine::apply_wrap(&text, sel_start_char, sel_end_char, wrap_type)
    }
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn transforms_extract_template_prompts(text: String) -> Vec<String> {
    extract_template_prompts(&text)
}

#[tauri::command]
pub async fn transforms_preview_template(
    state: State<'_, AppState>,
    text: String,
    inputs: Option<HashMap<String, String>>,
) -> PanomResult<TemplateResolveOutcome> {
    validate_transform_input_size(&text)?;
    let storage = state.storage_engine_handle();
    let totp_cfg = state.totp_config_snapshot();
    let inputs_map = inputs.unwrap_or_default();
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        let ctx = TemplateResolveContext {
            storage: storage.as_ref(),
            totp_cfg: Some(&totp_cfg),
            now_local: None,
            unix_secs: None,
            clipboard_override: None,
            inputs: &inputs_map,
            preview_mode: true,
        };
        resolve_template_vars(&text, &ctx)
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))??;
    Ok(outcome)
}

#[tauri::command]
pub async fn transforms_capture_selection_now(
    app: AppHandle,
    state: State<'_, AppState>,
    open_quick_actions: Option<bool>,
) -> PanomResult<CapturedSelectionResult> {
    let state_arc = state.inner();
    let cfg = state_arc.transforms_config();
    let decision = state_arc.last_detection_decision();
    let allow_ctrl_c = cfg.allow_ctrl_c_fallback;
    let max_bytes = usize::try_from(state_arc.paste_telemetry().config.max_snapshot_mb)
        .unwrap_or(12)
        .saturating_mul(1024 * 1024);

    let captured = tauri::async_runtime::spawn_blocking(move || {
        capture_selected_text_hybrid(max_bytes, decision.as_ref(), allow_ctrl_c)
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))?;

    state_arc.quick_actions.set_captured(&captured);
    if !captured.text.is_empty() {
        state_arc
            .transforms_telemetry
            .quick_captures_count
            .fetch_add(1, Ordering::Relaxed);
    }

    if open_quick_actions.unwrap_or(false) {
        let handle = app.clone();
        let src_hwnd = captured.source_hwnd;
        let _ = tauri::async_runtime::spawn_blocking(move || {
            let (cx, cy) = crate::input::system_guard::physical_cursor_pos();
            let anchor = crate::popup_win32::AnchorSource {
                caret_rect: None,
                element_rect: None,
                cursor_x: cx,
                cursor_y: cy,
            };
            if windows_mgr::show_popup_at(&handle, anchor, src_hwnd).is_err() {
                let _ = windows_mgr::open_window(&handle, WindowKind::Popup);
            }
        })
        .await;
        let _ = app.emit("panom://quick-actions-open", ());
    }
    Ok(captured)
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn transforms_get_quick_actions_session(
    state: State<'_, AppState>,
) -> QuickActionsSessionSnapshot {
    state.quick_actions.snapshot(&state.in_place_undo)
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn transforms_close_quick_actions(app: AppHandle, state: State<'_, AppState>) {
    state.quick_actions.clear();
    let _ = windows_mgr::hide_popup(&app);
}

#[tauri::command]
pub async fn transforms_copy_clean(
    text: String,
    is_sensitive: Option<bool>,
) -> PanomResult<usize> {
    validate_transform_input_size(&text)?;
    let char_count = text.chars().count();
    let sens = is_sensitive.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || {
        crate::paste::clipboard_ops::write_clipboard_text(&text, sens)
            .map_err(PanomError::Window)
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))??;
    Ok(char_count)
}

#[tauri::command]
pub async fn transforms_save_quick_note(
    app: AppHandle,
    state: State<'_, AppState>,
    title: Option<String>,
    content: String,
    process_name: Option<String>,
) -> PanomResult<String> {
    validate_transform_input_size(&content)?;
    if content.trim().is_empty() {
        return Err(PanomError::Config(
            "Hızlı not içeriği boş olamaz".to_owned(),
        ));
    }
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let note_id = tauri::async_runtime::spawn_blocking(move || -> PanomResult<String> {
        let base_title = title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_else(
                || {
                    let first_line = content
                        .lines()
                        .find(|l| !l.trim().is_empty())
                        .map_or("", str::trim);
                    let mut t: String = first_line.chars().take(42).collect();
                    if first_line.chars().count() > 42 {
                        t.push('…');
                    }
                    if t.is_empty() {
                        if let Some(ref p) = process_name {
                            format!("Hızlı Not ({p})")
                        } else {
                            "Hızlı Not".to_owned()
                        }
                    } else {
                        t
                    }
                },
                str::to_owned,
            );
        let nid = engine.upsert_note(&UpsertNoteInput {
            id: None,
            folder_id: None,
            title: base_title.clone(),
            category: "snippet".to_owned(),
            is_locked: false,
            target_domains: Vec::new(),
            tags: process_name.into_iter().collect(),
        })?;
        if let Err(err) = engine.create_note_block(
            &nid,
            &base_title,
            "text",
            Some("Hızlı Metin"),
            &content,
            false,
        ) {
            let _ = engine.delete_note(&nid);
            return Err(err);
        }
        Ok(nid)
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;

    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://notes-updated", &note_id);
    }
    crate::schedule_debounced_auto_backup(&app);
    Ok(note_id)
}

#[tauri::command]
pub async fn transforms_paste_transformed(
    app: AppHandle,
    state: State<'_, AppState>,
    text: String,
    transform_id: String,
    is_sensitive: bool,
    suffix: Option<PasteSuffix>,
    use_live_clipboard: Option<bool>,
) -> PanomResult<PasteOutcome> {
    validate_transform_input_size(&text)?;
    let read_live = use_live_clipboard.unwrap_or(false);
    let max_bytes = usize::try_from(state.paste_telemetry().config.max_snapshot_mb)
        .unwrap_or(12)
        .clamp(1, 16)
        .saturating_mul(1024 * 1024)
        .min(MAX_TRANSFORM_INPUT_BYTES);
    let (out, live_privacy_sensitive) = tauri::async_runtime::spawn_blocking(move || {
        let mut live_priv = false;
        let source_text = if read_live
            && let Some((full_clip, priv_flag)) =
                crate::paste::clipboard_ops::read_clipboard_text_with_privacy(max_bytes)
            && !full_clip.is_empty()
        {
            live_priv = priv_flag
                || crate::clipboard_monitor::classifier::classify_text(&full_clip).is_secret;
            full_clip
        } else {
            text
        };
        validate_transform_input_size(&source_text)?;
        apply_transform(&transform_id, &source_text).map(|res| (res, live_priv))
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))??;
    state
        .transforms_telemetry
        .transforms_applied_count
        .fetch_add(1, Ordering::Relaxed);
    let req = PasteCommandInput {
        text: out.text,
        use_live_clipboard: false,
        session_item_id: None,
        storage_item_id: None,
        note_id: None,
        is_sensitive: is_sensitive || live_privacy_sensitive,
        suffix,
        plain_text_only: Some(true),
        secret_wipe_override_secs: None,
        template_inputs: None,
        restore_clipboard_override: None,
        force_clipboard_paste: None,
        skip_template_resolution: Some(true),
    };
    paste_item(app, state, req).await
}

#[allow(clippy::too_many_lines)]
#[tauri::command]
pub async fn transforms_rewrite_in_place(
    app: AppHandle,
    state: State<'_, AppState>,
    new_text: String,
    save_undo: Option<bool>,
) -> PanomResult<PasteOutcome> {
    validate_transform_input_size(&new_text)?;
    let state_arc = state.inner();
    let snap = state_arc.quick_actions.snapshot(&state_arc.in_place_undo);
    let cfg = state_arc.transforms_config();
    let target_hwnd = snap.source_hwnd;

    let decision = if target_hwnd != 0 {
        Some(build_target_decision_for_hwnd(
            target_hwnd,
            snap.process_name.clone(),
            snap.window_title.clone(),
            "FAZ-09 InPlaceRewrite",
        ))
    } else {
        resolve_effective_decision(state_arc)
    };
    let eff_sensitive = decision.as_ref().is_some_and(|d| {
        matches!(
            d.field_kind,
            crate::detection::classifier::FieldKind::Password
                | crate::detection::classifier::FieldKind::Otp2fa
        )
    });

    if snap.is_readonly {
        let copy_text = zeroize::Zeroizing::new(new_text.clone());
        let char_count = copy_text.chars().count();
        tauri::async_runtime::spawn_blocking(move || {
            crate::paste::clipboard_ops::write_clipboard_text(&copy_text, eff_sensitive)
                .map_err(PanomError::Window)
        })
        .await
        .map_err(|e| PanomError::Window(e.to_string()))??;
        state_arc.quick_actions.update_text(new_text);
        return Ok(PasteOutcome {
            success: true,
            method: crate::paste::injector::PasteMethod::ClipboardOnlyUipi,
            suffix: PasteSuffix::None,
            char_count,
            latency_us: 0,
            restore_scheduled: false,
            secret_wipe_secs: None,
            snapshot_truncated: false,
            uipi_manual_copy: false,
            target_process: snap.process_name,
            message: "Hedef salt-okunur — dönüştürülen metin panoya kopyalandı.".to_owned(),
        });
    }

    let undo_saved = save_undo.unwrap_or(true) && !snap.text.is_empty() && snap.text != new_text;
    if undo_saved {
        state_arc.in_place_undo.save_with_meta(
            snap.text.clone(),
            target_hwnd,
            snap.process_name.clone(),
            eff_sensitive,
            eff_sensitive,
        );
    }

    let engine = state_arc
        .paste_engine_handle()
        .ok_or_else(|| PanomError::Window("PasteEngine başlatılmadı".to_owned()))?;

    let handle = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || windows_mgr::hide_popup(&handle)).await;

    let restore_clip = cfg.auto_restore_clipboard_on_rewrite;
    let force_clip = is_terminal_process_name(snap.process_name.as_deref()) || new_text.contains('\n');
    let paste_res = tauri::async_runtime::spawn_blocking(move || -> PanomResult<PasteOutcome> {
        let req = PasteCommandInput {
            text: new_text,
            use_live_clipboard: false,
            session_item_id: None,
            storage_item_id: None,
            note_id: None,
            is_sensitive: eff_sensitive,
            suffix: None,
            plain_text_only: Some(true),
            secret_wipe_override_secs: None,
            template_inputs: None,
            restore_clipboard_override: Some(restore_clip),
            force_clipboard_paste: Some(force_clip),
            skip_template_resolution: Some(true),
        };
        engine.execute_paste(&req, decision.as_ref())
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))?;

    let out = match paste_res {
        Ok(out) => out,
        Err(err) => {
            if undo_saved {
                state_arc.in_place_undo.clear();
            }
            return Err(err);
        }
    };

    if out.success {
        state_arc
            .transforms_telemetry
            .in_place_rewrites_count
            .fetch_add(1, Ordering::Relaxed);
    } else if undo_saved {
        state_arc.in_place_undo.clear();
    }
    state_arc.quick_actions.clear();
    Ok(out)
}

#[tauri::command]
pub async fn transforms_undo_in_place(
    app: AppHandle,
    state: State<'_, AppState>,
) -> PanomResult<PasteOutcome> {
    let state_arc = state.inner();
    let Some(entry) = state_arc.in_place_undo.take_entry_if_valid() else {
        return Err(PanomError::Window(
            "Geri alma süresi (10 sn) dolmuş veya bekleyen kayıt yok.".to_owned(),
        ));
    };
    let char_count = entry.original_text.chars().count();
    let target_hwnd = entry.target_hwnd;
    let is_readonly = entry.is_readonly;
    let orig_sensitive = entry.is_sensitive;
    let proc_name = entry.process_name.clone();

    if !is_readonly && target_hwnd != 0 {
        let handle = app.clone();
        let _ =
            tauri::async_runtime::spawn_blocking(move || windows_mgr::hide_popup(&handle)).await;
    }

    let orig_clone = (*entry.original_text).clone();
    let undo_sent = tauri::async_runtime::spawn_blocking(move || -> PanomResult<bool> {
        if !is_readonly
            && target_hwnd != 0
            && ensure_target_foreground(target_hwnd)
        {
            std::thread::sleep(Duration::from_millis(25));
            if send_ctrl_key_chord(u16::from(b'Z')).is_ok() {
                return Ok(true);
            }
        }
        crate::paste::clipboard_ops::write_clipboard_text(&orig_clone, orig_sensitive)
            .map_err(PanomError::Window)?;
        Ok(false)
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))??;

    state_arc
        .transforms_telemetry
        .undo_restores_count
        .fetch_add(1, Ordering::Relaxed);
    state_arc.quick_actions.clear();

    Ok(PasteOutcome {
        success: true,
        method: if undo_sent {
            crate::paste::injector::PasteMethod::ClipboardCtrlV
        } else {
            crate::paste::injector::PasteMethod::ClipboardOnlyUipi
        },
        suffix: PasteSuffix::None,
        char_count,
        latency_us: 0,
        restore_scheduled: false,
        secret_wipe_secs: None,
        snapshot_truncated: false,
        uipi_manual_copy: false,
        target_process: proc_name,
        message: if undo_sent {
            "Değişiklik Ctrl+Z ile geri alındı.".to_owned()
        } else if is_readonly {
            "Salt-okunur hedef: orijinal metin panoya kopyalandı.".to_owned()
        } else {
            "Hedef odaklanamadı; orijinal metin panoya yedeklendi.".to_owned()
        },
    })
}

fn scrub_locked_note_counts(notes: &mut [NoteSummaryRecord]) {
    for n in notes {
        if n.needs_unlock {
            "locked".clone_into(&mut n.category);
            n.is_pinned = false;
            n.block_count = 0;
            n.todo_total = 0;
            n.todo_done = 0;
            n.has_secret_block = false;
            n.use_count = 0;
        }
    }
}

fn scrub_locked_clip_counts(clips: &mut [DecryptedClipSummary]) {
    for c in clips {
        if c.needs_unlock {
            "locked".clone_into(&mut c.content_type);
            "secret".clone_into(&mut c.sensitivity);
            c.is_pinned = false;
            c.use_count = 0;
            c.char_count = 0;
            c.byte_size = 0;
        }
    }
}

fn resolve_preferred_modal_hwnd(app: &AppHandle) -> isize {
    for label in [windows_mgr::LABEL_POPUP, windows_mgr::LABEL_MANAGER] {
        if let Some(win) = app.get_webview_window(label)
            && win.is_visible().unwrap_or(false)
            && let Ok(h) = win.hwnd()
        {
            return h.0 as isize;
        }
    }
    0
}

#[tauri::command]
pub async fn security_get_state(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    has_sensitive_visible: Option<bool>,
) -> PanomResult<SecurityStateSnapshot> {
    let label = window.label().to_owned();
    let app_clone = app.clone();
    let snap = tauri::async_runtime::spawn_blocking(move || {
        let (_, meetings) = windows_mgr::sync_all_windows_capture_shield_for_window(
            &app_clone,
            Some(&label),
            has_sensitive_visible,
        );
        let st = app_clone.state::<AppState>();
        let any_sec = st.any_window_sensitive();
        st.security_state_snapshot_with_meetings(any_sec, Some(meetings))
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))?;
    let _ = &state;
    Ok(snap)
}

#[tauri::command]
pub async fn security_update_config(
    app: AppHandle,
    state: State<'_, AppState>,
    config: SecurityConfig,
) -> PanomResult<SecurityStateSnapshot> {
    let updated = state.update_security_config(config)?;
    if updated.start_popup_blurred && app.get_webview_window(windows_mgr::LABEL_POPUP).is_none() {
        state.privacy_blur.set(true);
    }
    let app_clone = app.clone();
    let snap = tauri::async_runtime::spawn_blocking(move || {
        let st = app_clone.state::<AppState>();
        let any_sec = st.any_window_sensitive();
        let (_, meetings) =
            windows_mgr::sync_all_windows_capture_shield_cached_with_meetings(&app_clone);
        st.security_state_snapshot_with_meetings(any_sec, Some(meetings))
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))?;
    sync_snippets_from_app(&app);
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://security-updated", ());
    }
    Ok(snap)
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn security_toggle_privacy_blur(
    app: AppHandle,
    state: State<'_, AppState>,
    active: Option<bool>,
) -> bool {
    let next = match active {
        Some(v) => {
            state.privacy_blur.set(v);
            v
        }
        None => state.privacy_blur.toggle(),
    };
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://privacy-blur-changed", next);
        let _ = app.emit("panom://security-updated", ());
    }
    next
}

#[tauri::command]
pub async fn security_emergency_panic_lock(
    app: AppHandle,
    state: State<'_, AppState>,
) -> PanomResult<SecurityStateSnapshot> {
    let _ = &state;
    let app_clone = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        crate::perform_emergency_panic_lock(&app_clone);
        app_clone.state::<AppState>().security_state_snapshot(false)
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))
}

#[tauri::command]
pub async fn vault_enable_windows_hello(
    app: AppHandle,
    state: State<'_, AppState>,
    prefer_tpm: Option<bool>,
) -> PanomResult<SecurityStateSnapshot> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let prefer = prefer_tpm.unwrap_or(true);
    let parent_hwnd = resolve_preferred_modal_hwnd(&app);
    let _info = tauri::async_runtime::spawn_blocking(move || {
        engine.enable_windows_hello_verified(parent_hwnd, prefer, true)
    })
    .await
    .map_err(|e| PanomError::Crypto(e.to_string()))??;
    let _ = state.cached_hello_hardware(true);
    let mut cfg = state.security_config();
    cfg.hello_enabled = true;
    let _ = state.update_security_config(cfg);
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://security-updated", ());
    }
    let app_clone = app;
    tauri::async_runtime::spawn_blocking(move || {
        app_clone.state::<AppState>().security_state_snapshot(false)
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))
}

#[tauri::command]
pub async fn vault_disable_windows_hello(
    app: AppHandle,
    state: State<'_, AppState>,
) -> PanomResult<SecurityStateSnapshot> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.disable_windows_hello())
        .await
        .map_err(|e| PanomError::Crypto(e.to_string()))??;
    let _ = state.cached_hello_hardware(true);
    state.clear_hello_verified();
    let mut cfg = state.security_config();
    cfg.hello_enabled = false;
    let _ = state.update_security_config(cfg);
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://security-updated", ());
    }
    let app_clone = app;
    tauri::async_runtime::spawn_blocking(move || {
        app_clone.state::<AppState>().security_state_snapshot(false)
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))
}

#[tauri::command]
pub async fn vault_unlock_with_hello(
    app: AppHandle,
    state: State<'_, AppState>,
) -> PanomResult<SecurityStateSnapshot> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let parent_hwnd = resolve_preferred_modal_hwnd(&app);
    let engine_sync = std::sync::Arc::clone(&engine);
    let _backing =
        tauri::async_runtime::spawn_blocking(move || engine.unlock_vault_with_hello(parent_hwnd))
            .await
            .map_err(|e| PanomError::Crypto(e.to_string()))??;
    state.record_hello_verified();
    state
        .sync_manager_handle()
        .boot_auto_connect(Some(app.clone()), &engine_sync);
    let app_clone = app.clone();
    let snap = tauri::async_runtime::spawn_blocking(move || {
        let st = app_clone.state::<AppState>();
        let any_sec = st.any_window_sensitive();
        let (_, meetings) =
            windows_mgr::sync_all_windows_capture_shield_cached_with_meetings(&app_clone);
        st.security_state_snapshot_with_meetings(any_sec, Some(meetings))
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))?;
    sync_snippets_from_app(&app);
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://vault-unlocked", ());
        let _ = app.emit("panom://security-updated", ());
    }
    Ok(snap)
}

#[tauri::command]
pub async fn storage_set_folder_locked(
    app: AppHandle,
    state: State<'_, AppState>,
    folder_id: String,
    locked: bool,
) -> PanomResult<usize> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let count =
        tauri::async_runtime::spawn_blocking(move || engine.set_folder_locked(&folder_id, locked))
            .await
            .map_err(|e| PanomError::Database(e.to_string()))??;
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://notes-updated", ());
        let _ = app.emit("panom://security-updated", ());
    }
    Ok(count)
}

#[tauri::command]
pub async fn storage_set_note_locked(
    app: AppHandle,
    state: State<'_, AppState>,
    note_id: String,
    locked: bool,
) -> PanomResult<usize> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let count =
        tauri::async_runtime::spawn_blocking(move || engine.set_note_locked(&note_id, locked))
            .await
            .map_err(|e| PanomError::Database(e.to_string()))??;
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://notes-updated", ());
        let _ = app.emit("panom://security-updated", ());
    }
    Ok(count)
}

#[tauri::command]
pub async fn notes_set_all_blocks_locked(
    app: AppHandle,
    state: State<'_, AppState>,
    note_id: String,
    locked: bool,
) -> PanomResult<usize> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let count = tauri::async_runtime::spawn_blocking(move || {
        engine.set_note_all_blocks_locked(&note_id, locked)
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://notes-updated", ());
        let _ = app.emit("panom://security-updated", ());
    }
    Ok(count)
}

#[tauri::command]
pub async fn storage_set_clipboard_item_locked(
    app: AppHandle,
    state: State<'_, AppState>,
    clip_id: String,
    locked: bool,
) -> PanomResult<bool> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let changed = tauri::async_runtime::spawn_blocking(move || {
        engine.set_clipboard_item_locked(&clip_id, locked)
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    if changed && !app.webview_windows().is_empty() {
        let _ = app.emit("panom://clipboard-updated", ());
        let _ = app.emit("panom://security-updated", ());
    }
    Ok(changed)
}

pub(crate) fn sync_snippets_from_app(app: &AppHandle) {
    let st = app.state::<AppState>();
    if let Some(engine) = st.storage_engine_handle() {
        let _ = st
            .snippet_engine
            .sync_from_storage(&engine, Some(app.clone()));
    }
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://snippets-updated", ());
    }
}

#[tauri::command]
pub async fn snippets_list(state: State<'_, AppState>) -> PanomResult<Vec<SnippetRecord>> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let active_profile = state.system_runtime.active_profile_id();
    tauri::async_runtime::spawn_blocking(move || {
        let mut list = engine.list_snippets()?;
        list.retain(|s| {
            crate::storage::profiles::matches_active_profile(
                s.profile_id.as_deref(),
                &active_profile,
            )
        });
        Ok(list)
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn snippets_upsert(
    app: AppHandle,
    state: State<'_, AppState>,
    input: UpsertSnippetInput,
) -> PanomResult<String> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let id = tauri::async_runtime::spawn_blocking(move || engine.upsert_snippet(&input))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    sync_snippets_from_app(&app);
    Ok(id)
}

#[tauri::command]
pub async fn snippets_set_enabled(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    enabled: bool,
) -> PanomResult<()> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.set_snippet_enabled(&id, enabled))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    sync_snippets_from_app(&app);
    Ok(())
}

#[tauri::command]
pub async fn snippets_set_locked(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    locked: bool,
) -> PanomResult<()> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.set_snippet_locked(&id, locked))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    sync_snippets_from_app(&app);
    Ok(())
}

#[tauri::command]
pub async fn snippets_delete(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> PanomResult<()> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.delete_snippet(&id))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    sync_snippets_from_app(&app);
    Ok(())
}

#[tauri::command]
pub async fn snippets_seed_defaults(
    app: AppHandle,
    state: State<'_, AppState>,
) -> PanomResult<usize> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let n = tauri::async_runtime::spawn_blocking(move || engine.seed_default_snippets_if_empty())
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    sync_snippets_from_app(&app);
    Ok(n)
}

#[tauri::command]
pub async fn snippets_export_json(
    state: State<'_, AppState>,
    include_locked: Option<bool>,
) -> PanomResult<String> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let inc = include_locked.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || engine.export_snippets_json(inc))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn snippets_import_json(
    app: AppHandle,
    state: State<'_, AppState>,
    raw_json: String,
) -> PanomResult<usize> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let count = tauri::async_runtime::spawn_blocking(move || engine.import_snippets_json(&raw_json))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    sync_snippets_from_app(&app);
    Ok(count)
}

#[tauri::command]
pub async fn snippets_get_state(state: State<'_, AppState>) -> PanomResult<SnippetEngineTelemetry> {
    Ok(state.snippet_engine.telemetry())
}

#[tauri::command]
pub async fn snippets_update_config(
    app: AppHandle,
    state: State<'_, AppState>,
    config: SnippetsConfig,
) -> PanomResult<SnippetEngineTelemetry> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let data_dir = state.paths.data_dir.clone();
    let sn_eng = state.snippet_engine_handle();
    let app_c = app.clone();
    let tel = tauri::async_runtime::spawn_blocking(move || {
        sn_eng.update_config(config, &data_dir, &engine, Some(app_c))
    })
    .await
    .map_err(|e| PanomError::Config(e.to_string()))??;
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://snippets-updated", ());
    }
    Ok(tel)
}

#[tauri::command]
pub async fn snippets_sandbox_test(
    state: State<'_, AppState>,
    typed_text: String,
    domain: Option<String>,
    process_name: Option<String>,
    inputs: Option<HashMap<String, String>>,
) -> PanomResult<SnippetSandboxTestOutcome> {
    let storage = state.storage_engine_handle();
    let totp_cfg = state.totp_config();
    let sn_eng = state.snippet_engine_handle();
    let inp = inputs.unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || {
        sn_eng.simulate_sandbox_test(
            storage.as_ref(),
            Some(&totp_cfg),
            &typed_text,
            domain.as_deref(),
            process_name.as_deref(),
            &inp,
        )
    })
    .await
    .map_err(|e| PanomError::Config(e.to_string()))?
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn snippets_picker_get_session(state: State<'_, AppState>) -> SnippetPickerSession {
    state.snippet_engine.picker_session()
}

#[tauri::command]
pub async fn snippets_picker_commit(
    app: AppHandle,
    state: State<'_, AppState>,
    snippet_id: String,
    inputs: Option<HashMap<String, String>>,
) -> PanomResult<Option<SnippetPickerSession>> {
    let storage = state.storage_engine_handle();
    let paste_eng = state.paste_engine_handle();
    let totp_cfg = state.totp_config();
    let sn_eng = state.snippet_engine_handle();
    let inp = inputs.unwrap_or_default();
    let next = tauri::async_runtime::spawn_blocking(move || {
        sn_eng.execute_picker_choice(
            &snippet_id,
            storage.as_ref(),
            Some(&totp_cfg),
            paste_eng.as_deref(),
            &inp,
        )
    })
    .await
    .map_err(|e| PanomError::Win32(e.to_string()))??;

    if next.is_none() {
        let _ = windows_mgr::close_snippet_picker(&app);
        if !app.webview_windows().is_empty() {
            let _ = app.emit("panom://snippets-updated", ());
        }
    } else {
        if let Some(ref next_sess) = next
            && !next_sess.prompt_fields.is_empty()
        {
            windows_mgr::set_snippet_picker_prompt_focus(&app, true);
        }
        if !app.webview_windows().is_empty() {
            let _ = app.emit("panom://snippet-picker-updated", &next);
        }
    }
    Ok(next)
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn snippets_picker_cancel(app: AppHandle, state: State<'_, AppState>) -> PanomResult<()> {
    state.snippet_engine.set_picker_session(None);
    windows_mgr::close_snippet_picker(&app)
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn snippets_picker_resize(app: AppHandle, logical_height: f64) {
    windows_mgr::resize_snippet_picker(&app, logical_height);
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn snippets_picker_set_prompt_focus(app: AppHandle, enabled: bool) {
    windows_mgr::set_snippet_picker_prompt_focus(&app, enabled);
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingPreviewDto {
    pub name: String,
    pub transport_kind: crate::storage::SyncTransportKind,
    pub endpoint_url: String,
    pub fallback_url: Option<String>,
    pub room_id: Option<String>,
    pub has_room_key: bool,
    pub has_pin: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairAndConnectResult {
    pub peer_id: String,
    pub telemetry: crate::sync::SyncTelemetrySnapshot,
    pub connect_error: Option<String>,
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn sync_get_state(state: State<'_, AppState>) -> crate::sync::SyncTelemetrySnapshot {
    let storage = state.storage_engine_handle();
    state.sync_manager.telemetry(storage.as_deref())
}

#[tauri::command]
pub async fn sync_update_config(
    app: AppHandle,
    state: State<'_, AppState>,
    config: crate::sync::SyncConfig,
) -> PanomResult<crate::sync::SyncTelemetrySnapshot> {
    let data_dir = state.paths.data_dir.clone();
    let mgr = state.sync_manager_handle();
    let storage = state.storage_engine_handle();
    let tel = tauri::async_runtime::spawn_blocking(move || {
        mgr.update_config(config, &data_dir)?;
        Ok::<_, PanomError>(mgr.telemetry(storage.as_deref()))
    })
    .await
    .map_err(|e| PanomError::Config(e.to_string()))??;
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://sync-updated", ());
    }
    Ok(tel)
}

#[tauri::command]
pub async fn sync_list_peers(
    state: State<'_, AppState>,
) -> PanomResult<Vec<crate::storage::SyncPeerRecord>> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.list_sync_peers())
        .await
        .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn sync_parse_pairing_input(raw: String) -> PanomResult<PairingPreviewDto> {
    let parsed = crate::sync::pairing::parse_pairing_input(&raw)?;
    Ok(PairingPreviewDto {
        name: parsed.name,
        transport_kind: parsed.transport_kind,
        endpoint_url: parsed.endpoint_url,
        fallback_url: parsed.fallback_url,
        room_id: parsed.room_id,
        has_room_key: parsed.room_key_b64url.is_some(),
        has_pin: parsed.pin.is_some(),
    })
}

#[allow(clippy::too_many_arguments)]
fn finish_pair_and_connect(
    app: &AppHandle,
    engine: &std::sync::Arc<crate::storage::StorageEngine>,
    mgr: &std::sync::Arc<crate::sync::SyncManager>,
    parsed: &crate::sync::pairing::ParsedPairingTarget,
    name_override: Option<&str>,
    pin_override: Option<&str>,
    fallback_override: Option<&str>,
    protect_with_vault: bool,
    auto_connect: bool,
) -> PanomResult<PairAndConnectResult> {
    let final_name = name_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| parsed.name.clone(), ToOwned::to_owned);
    let final_pin = pin_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| parsed.pin.as_deref().cloned());
    let mut final_fallback = parsed.fallback_url.clone();
    let mut final_room_id = parsed.room_id.clone();
    let mut final_room_key = parsed.room_key_b64url.as_deref().cloned();

    if let Some(fb_raw) = fallback_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && let Ok(fb_parsed) = crate::sync::pairing::parse_pairing_input(fb_raw)
    {
        final_fallback = Some(fb_parsed.endpoint_url.clone());
        if final_room_id.is_none() {
            final_room_id.clone_from(&fb_parsed.room_id);
        }
        if final_room_key.is_none() {
            final_room_key = fb_parsed.room_key_b64url.as_deref().cloned();
        }
    }

    let peer_id = engine.upsert_sync_peer(&crate::storage::UpsertSyncPeerInput {
        id: None,
        name: final_name,
        transport_kind: parsed.transport_kind,
        endpoint_url: parsed.endpoint_url.clone(),
        fallback_url: final_fallback,
        room_id: final_room_id,
        protect_with_vault,
        auto_connect,
        room_key_b64url: final_room_key,
        pin: final_pin,
        session_token: None,
    })?;

    let mut connect_error = None;
    let tel = match mgr.connect_peer(&peer_id, engine, Some(app.clone())) {
        Ok(t) => t,
        Err(err) => {
            connect_error = Some(err.to_string());
            mgr.telemetry(Some(engine.as_ref()))
        }
    };
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://sync-updated", ());
    }
    Ok(PairAndConnectResult {
        peer_id,
        telemetry: tel,
        connect_error,
    })
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn sync_pair_and_connect(
    app: AppHandle,
    state: State<'_, AppState>,
    raw_input: String,
    name: Option<String>,
    pin: Option<String>,
    fallback_url: Option<String>,
    protect_with_vault: Option<bool>,
    auto_connect: Option<bool>,
) -> PanomResult<PairAndConnectResult> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let mgr = state.sync_manager_handle();
    let app_c = app.clone();
    let protect = protect_with_vault.unwrap_or(false);
    let auto_c = auto_connect.unwrap_or(true);

    tauri::async_runtime::spawn_blocking(move || {
        let parsed = crate::sync::pairing::parse_pairing_input(&raw_input)?;
        finish_pair_and_connect(
            &app_c,
            &engine,
            &mgr,
            &parsed,
            name.as_deref(),
            pin.as_deref(),
            fallback_url.as_deref(),
            protect,
            auto_c,
        )
    })
    .await
    .map_err(|e| PanomError::Sync(e.to_string()))?
}

#[tauri::command]
pub async fn sync_pair_from_clipboard_qr(
    app: AppHandle,
    state: State<'_, AppState>,
    protect_with_vault: Option<bool>,
    auto_connect: Option<bool>,
) -> PanomResult<PairAndConnectResult> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let mgr = state.sync_manager_handle();
    let app_c = app.clone();
    let protect = protect_with_vault.unwrap_or(false);
    let auto_c = auto_connect.unwrap_or(true);

    tauri::async_runtime::spawn_blocking(move || {
        let parsed = crate::sync::pairing::read_clipboard_qr_image_or_text()?;
        finish_pair_and_connect(
            &app_c,
            &engine,
            &mgr,
            &parsed,
            None,
            None,
            None,
            protect,
            auto_c,
        )
    })
    .await
    .map_err(|e| PanomError::Sync(e.to_string()))?
}

#[tauri::command]
pub async fn sync_connect_peer(
    app: AppHandle,
    state: State<'_, AppState>,
    peer_id: String,
) -> PanomResult<crate::sync::SyncTelemetrySnapshot> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let mgr = state.sync_manager_handle();
    let app_c = app.clone();
    tauri::async_runtime::spawn_blocking(move || mgr.connect_peer(&peer_id, &engine, Some(app_c)))
        .await
        .map_err(|e| PanomError::Sync(e.to_string()))?
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn sync_disconnect(
    app: AppHandle,
    state: State<'_, AppState>,
) -> crate::sync::SyncTelemetrySnapshot {
    state.sync_manager.disconnect();
    let storage = state.storage_engine_handle();
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://sync-updated", ());
    }
    state.sync_manager.telemetry(storage.as_deref())
}

#[tauri::command]
pub async fn sync_delete_peer(
    app: AppHandle,
    state: State<'_, AppState>,
    peer_id: String,
) -> PanomResult<()> {
    let active = state
        .sync_manager
        .telemetry(None)
        .active_peer_id
        .is_some_and(|id| id == peer_id);
    if active {
        state.sync_manager.disconnect();
    }
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.delete_sync_peer(&peer_id))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://sync-updated", ());
    }
    Ok(())
}

#[tauri::command]
pub async fn sync_discover_lan_peers() -> PanomResult<Vec<crate::sync::winhttp::DiscoveredLanPeer>> {
    tauri::async_runtime::spawn_blocking(|| crate::sync::winhttp::discover_lan_peers_mdns(900))
        .await
        .map_err(|e| PanomError::Sync(e.to_string()))
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn sync_generate_pairing_qr_svg(payload: String) -> PanomResult<String> {
    crate::sync::pairing::generate_qr_svg(&payload)
}

#[tauri::command]
pub async fn sync_push_to_phone(
    state: State<'_, AppState>,
    text: String,
    save_as_note: Option<bool>,
    title: Option<String>,
) -> PanomResult<crate::sync::SyncTelemetrySnapshot> {
    let mgr = state.sync_manager_handle();
    let storage = state.storage_engine_handle();
    let save = save_as_note.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || {
        mgr.push_to_phone(&text, save, title.as_deref(), storage.as_deref(), None)
    })
    .await
    .map_err(|e| PanomError::Sync(e.to_string()))?
}

#[tauri::command]
pub async fn sync_send_phone_action(
    state: State<'_, AppState>,
    action_type: String,
    value: String,
) -> PanomResult<()> {
    let mgr = state.sync_manager_handle();
    tauri::async_runtime::spawn_blocking(move || mgr.send_phone_action(&action_type, &value))
        .await
        .map_err(|e| PanomError::Sync(e.to_string()))?
}

#[tauri::command]
pub async fn sync_fetch_remote_state(
    state: State<'_, AppState>,
) -> PanomResult<crate::sync::transport::RemotePortalState> {
    let local_vault_unlocked = state
        .storage_engine_handle()
        .is_some_and(|e| e.diagnostics().vault_unlocked);
    let mgr = state.sync_manager_handle();
    tauri::async_runtime::spawn_blocking(move || mgr.fetch_remote_state(local_vault_unlocked))
        .await
        .map_err(|e| PanomError::Sync(e.to_string()))?
}

#[tauri::command]
pub async fn sync_handoff_action(
    app: AppHandle,
    state: State<'_, AppState>,
    action: String,
    suffix: Option<String>,
    plain_text_only: Option<bool>,
) -> PanomResult<()> {
    if action == "dismiss" {
        state.sync_manager.dismiss_handoff();
        if !app.webview_windows().is_empty() {
            let _ = app.emit("panom://sync-handoff", ());
            let _ = app.emit("panom://sync-updated", ());
        }
        return Ok(());
    }

    let extracted = if action == "copy" {
        state.sync_manager.peek_handoff_plaintext()
    } else {
        state.sync_manager.take_handoff_plaintext()
    };
    let Some((text, is_sensitive, is_vault)) = extracted else {
        return Err(PanomError::Config(
            "Telefondan bekleyen pano öğesi bulunamadı.".to_owned(),
        ));
    };
    if is_vault {
        return Err(PanomError::VaultLocked);
    }

    match action.as_str() {
        "copy" => {
            crate::paste::clipboard_ops::write_automation_clipboard_text(
                text.as_str(),
                is_sensitive,
            )
            .map_err(PanomError::Win32)?;
            if !app.webview_windows().is_empty() {
                let _ = app.emit("panom://sync-updated", ());
            }
            Ok(())
        }
        "paste" => {
            let paste_eng = state
                .paste_engine_handle()
                .ok_or_else(|| PanomError::Win32("PasteEngine hazır değil".to_owned()))?;
            let decision = resolve_effective_decision(state.inner());
            let _ = windows_mgr::hide_popup(&app);
            let resolved_suffix = match suffix.as_deref() {
                Some("enter") => crate::paste::injector::PasteSuffix::Enter,
                Some("tab") => crate::paste::injector::PasteSuffix::Tab,
                _ => crate::paste::injector::PasteSuffix::None,
            };
            let outcome = tauri::async_runtime::spawn_blocking(move || {
                paste_eng.execute_paste(
                    &PasteCommandInput {
                        text: text.to_string(),
                        is_sensitive,
                        suffix: Some(resolved_suffix),
                        plain_text_only,
                        ..Default::default()
                    },
                    decision.as_ref(),
                )
            })
            .await
            .map_err(|e| PanomError::Win32(e.to_string()))??;
            let _ = app.emit("panom://paste-completed", &outcome);
            if !app.webview_windows().is_empty() {
                let _ = app.emit("panom://sync-handoff", ());
                let _ = app.emit("panom://sync-updated", ());
            }
            Ok(())
        }
        "queue" => {
            let decision = resolve_effective_decision(state.inner());
            let target_hwnd = decision.as_ref().map_or(0, |d| d.target_hwnd);
            let target_proc = decision.as_ref().and_then(|d| d.process_name.clone());
            let snap = state.queue_manager.start_handoff_single_step(
                "📱 Telefondan Gelen".to_owned(),
                text,
                is_sensitive,
                target_hwnd,
                target_proc,
            );
            let _ = windows_mgr::hide_popup(&app);
            let _ = windows_mgr::open_queue_hud(&app);
            let _ = app.emit("panom://queue-updated", &snap);
            if !app.webview_windows().is_empty() {
                let _ = app.emit("panom://sync-handoff", ());
                let _ = app.emit("panom://sync-updated", ());
            }
            Ok(())
        }
        _ => Err(PanomError::Config(format!(
            "Desteklenmeyen handoff eylemi: {action}"
        ))),
    }
}

#[tauri::command]
pub async fn sync_unlock_remote_vault(
    app: AppHandle,
    state: State<'_, AppState>,
    pin: String,
) -> PanomResult<bool> {
    let mgr = state.sync_manager_handle();
    tauri::async_runtime::spawn_blocking(move || mgr.unlock_remote_vault(&pin, Some(&app)))
        .await
        .map_err(|e| PanomError::Sync(e.to_string()))?
}

#[tauri::command]
pub async fn sync_fetch_remote_queue(state: State<'_, AppState>) -> PanomResult<Vec<String>> {
    let mgr = state.sync_manager_handle();
    tauri::async_runtime::spawn_blocking(move || mgr.fetch_remote_queue())
        .await
        .map_err(|e| PanomError::Sync(e.to_string()))?
}

#[tauri::command]
pub async fn sync_push_queue_to_phone(
    state: State<'_, AppState>,
    texts: Vec<String>,
) -> PanomResult<()> {
    let mgr = state.sync_manager_handle();
    tauri::async_runtime::spawn_blocking(move || mgr.push_queue_to_phone(&texts))
        .await
        .map_err(|e| PanomError::Sync(e.to_string()))?
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemStateSnapshot {
    pub active_profile_id: String,
    pub profiles: Vec<crate::storage::profiles::WorkProfile>,
    pub app_rules: Vec<crate::storage::profiles::AppRule>,
    pub recent_apps: Vec<crate::storage::profiles::RecentAppEntry>,
    pub appearance: crate::storage::profiles::SystemAppearanceConfig,
    pub autostart_os_enabled: bool,
    pub input_paused: bool,
}

#[tauri::command]
pub async fn system_get_state(state: State<'_, AppState>) -> PanomResult<SystemStateSnapshot> {
    let engine = state.storage_engine_handle();
    let active_profile_id = state.system_runtime.active_profile_id();
    let recent_apps = state.system_runtime.recent_apps();
    let input_paused = crate::tray_mgr::is_input_temporarily_paused(state.inner());
    let fallback_appearance = state.system_runtime.appearance();

    let (profiles, app_rules, autostart_os_enabled, appearance) =
        tauri::async_runtime::spawn_blocking(move || {
            let os_auto = crate::system_win32::is_windows_autostart_enabled();
            if let Some(eng) = engine {
                let p = eng.list_work_profiles()?;
                let r = eng.list_app_rules()?;
                let a = eng.get_appearance_settings().unwrap_or(fallback_appearance);
                Ok::<_, PanomError>((p, r, os_auto, a))
            } else {
                Ok((Vec::new(), Vec::new(), os_auto, fallback_appearance))
            }
        })
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;

    Ok(SystemStateSnapshot {
        active_profile_id,
        profiles,
        app_rules,
        recent_apps,
        appearance,
        autostart_os_enabled,
        input_paused,
    })
}

#[tauri::command]
pub async fn system_update_appearance(
    app: AppHandle,
    state: State<'_, AppState>,
    cfg: crate::storage::profiles::SystemAppearanceConfig,
) -> PanomResult<crate::storage::profiles::SystemAppearanceConfig> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let autostart_flag = cfg.autostart_minimized;
    let saved = tauri::async_runtime::spawn_blocking(move || {
        let out = engine.save_appearance_settings(cfg)?;
        if let Err(err) = crate::system_win32::set_windows_autostart(autostart_flag) {
            tracing::warn!(error = %err, "Windows autostart registry update failed");
        }
        Ok::<_, PanomError>(out)
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;

    state.system_runtime.set_appearance(saved.clone());
    let dark = saved.theme != crate::storage::profiles::ThemeMode::Light;
    for win in app.webview_windows().values() {
        crate::win32_backdrop::apply_window_appearance(win, dark, saved.backdrop);
    }
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://appearance-updated", &saved);
    }
    crate::windows_mgr::resize_popup_for_appearance(&app, &saved);
    crate::tray_mgr::refresh_tray(app);
    Ok(saved)
}

#[tauri::command]
pub async fn resize_popup_window(
    app: AppHandle,
    state: State<'_, AppState>,
    size: String,
) -> PanomResult<crate::storage::profiles::SystemAppearanceConfig> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let mut cfg = state.system_runtime.appearance();
    cfg.popup_size = size;
    cfg.popup_custom_width = None;
    cfg.popup_custom_height = None;
    let saved = tauri::async_runtime::spawn_blocking(move || engine.save_appearance_settings(cfg))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    state.system_runtime.set_appearance(saved.clone());
    crate::windows_mgr::resize_popup_for_appearance(&app, &saved);
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://appearance-updated", &saved);
    }
    Ok(saved)
}

#[tauri::command]
pub async fn preview_popup_custom_size(app: AppHandle, width: f64, height: f64) -> PanomResult<()> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::windows_mgr::resize_popup_custom(&app, width, height);
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))
}

#[tauri::command]
pub async fn preview_popup_move(app: AppHandle, dx: i32, dy: i32) -> PanomResult<()> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::windows_mgr::move_popup_by_delta(&app, dx, dy);
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))
}

#[tauri::command]
pub async fn save_popup_custom_size(
    app: AppHandle,
    state: State<'_, AppState>,
    width: f64,
    height: f64,
) -> PanomResult<crate::storage::profiles::SystemAppearanceConfig> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let mut cfg = state.system_runtime.appearance();
    cfg.popup_custom_width = Some(width);
    cfg.popup_custom_height = Some(height);
    let saved = tauri::async_runtime::spawn_blocking(move || engine.save_appearance_settings(cfg))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    state.system_runtime.set_appearance(saved.clone());
    crate::windows_mgr::resize_popup_for_appearance(&app, &saved);
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://appearance-updated", &saved);
    }
    Ok(saved)
}

#[tauri::command]
pub async fn save_popup_pinned_position(
    app: AppHandle,
    state: State<'_, AppState>,
    pinned: bool,
    x: Option<i32>,
    y: Option<i32>,
) -> PanomResult<crate::storage::profiles::SystemAppearanceConfig> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let (resolved_x, resolved_y) = match (x, y) {
        (Some(px), Some(py)) => (Some(px), Some(py)),
        _ => {
            if let Some(win) = app.get_webview_window(crate::windows_mgr::LABEL_POPUP) {
                match win.outer_position() {
                    Ok(pos) => (Some(pos.x), Some(pos.y)),
                    Err(_) => (x, y),
                }
            } else {
                (x, y)
            }
        }
    };
    let mut cfg = state.system_runtime.appearance();
    cfg.popup_pinned_position = pinned;
    if let (Some(px), Some(py)) = (resolved_x, resolved_y) {
        cfg.popup_custom_x = Some(px);
        cfg.popup_custom_y = Some(py);
    }
    let saved = tauri::async_runtime::spawn_blocking(move || engine.save_appearance_settings(cfg))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    state.system_runtime.set_appearance(saved.clone());
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://appearance-updated", &saved);
    }
    Ok(saved)
}

#[tauri::command]
pub async fn save_popup_paste_modes(
    app: AppHandle,
    state: State<'_, AppState>,
    always_plain: Option<bool>,
    serial_paste: Option<bool>,
) -> PanomResult<crate::storage::profiles::SystemAppearanceConfig> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let mut cfg = state.system_runtime.appearance();
    if let Some(p) = always_plain {
        cfg.popup_always_plain_paste = p;
    }
    if let Some(s) = serial_paste {
        cfg.popup_serial_paste = s;
    }
    let saved = tauri::async_runtime::spawn_blocking(move || engine.save_appearance_settings(cfg))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    state.system_runtime.set_appearance(saved.clone());
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://appearance-updated", &saved);
    }
    Ok(saved)
}

#[tauri::command]
pub async fn save_popup_quick_slot_note(
    app: AppHandle,
    state: State<'_, AppState>,
    slot: usize,
    note_id: Option<String>,
) -> PanomResult<crate::storage::profiles::SystemAppearanceConfig> {
    if slot >= 3 {
        return Err(PanomError::Config("Geçersiz hızlı tuş slotu (0..2)".to_owned()));
    }
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let mut cfg = state.system_runtime.appearance();
    if let Some(ref nid) = note_id {
        for s in &mut cfg.popup_quick_slot_note_ids {
            if s.as_deref() == Some(nid.as_str()) {
                *s = None;
            }
        }
    }
    cfg.popup_quick_slot_note_ids[slot] = note_id;
    let saved = tauri::async_runtime::spawn_blocking(move || engine.save_appearance_settings(cfg))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    state.system_runtime.set_appearance(saved.clone());
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://appearance-updated", &saved);
    }
    Ok(saved)
}

#[tauri::command]
pub async fn system_set_auto_backup_password(
    app: AppHandle,
    state: State<'_, AppState>,
    password: String,
) -> PanomResult<bool> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let (is_set, updated_cfg) = tauri::async_runtime::spawn_blocking(move || {
        let set_flag = engine.set_auto_backup_password(&password)?;
        let cfg = engine.get_appearance_settings()?;
        Ok::<_, PanomError>((set_flag, cfg))
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    state.system_runtime.set_appearance(updated_cfg.clone());
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://appearance-updated", &updated_cfg);
    }
    Ok(is_set)
}

#[tauri::command]
pub async fn system_run_auto_backup_now(
    app: AppHandle,
) -> PanomResult<crate::storage::backup::PanomBackupSummary> {
    let app_clone = app.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        crate::run_scheduled_auto_backup_if_due(&app_clone, true, false)
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    res.ok_or_else(|| PanomError::Config("Otomatik yedekleme çalıştırılamadı".to_owned()))
}

fn default_user_backup_dir() -> std::path::PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(std::path::PathBuf::from);
    if let Some(h) = home {
        let docs = h.join("Documents");
        if docs.is_dir() {
            return docs.join("Panom Yedekler");
        }
        return h.join("Panom Yedekler");
    }
    std::env::temp_dir().join("Panom Yedekler")
}

#[tauri::command]
pub fn system_default_backup_dir() -> String {
    default_user_backup_dir().to_string_lossy().into_owned()
}

#[tauri::command]
pub fn system_count_auto_backups(dir: String) -> usize {
    let trimmed = dir.trim();
    if trimmed.is_empty() {
        return 0;
    }
    crate::count_auto_backups_in_dir(std::path::Path::new(trimmed))
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
fn win32_pick_path(pick_folder: bool, initial_dir: Option<&str>) -> PanomResult<Option<String>> {
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
        CoInitializeEx, CoTaskMemFree, CoUninitialize,
    };
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog,
        IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
    };
    use windows::core::{HSTRING, PCWSTR};

    unsafe {
        let hr_init = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let should_uninit = hr_init.is_ok();
        let res = (|| -> PanomResult<Option<String>> {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL)
                    .map_err(|e| PanomError::Config(format!("Klasör/dosya seçici açılamadı: {e}")))?;
            let mut opts = dialog
                .GetOptions()
                .map_err(|e| PanomError::Config(e.to_string()))?;
            opts |= FOS_FORCEFILESYSTEM;
            if pick_folder {
                opts |= FOS_PICKFOLDERS;
            } else {
                opts |= FOS_FILEMUSTEXIST;
                let name = HSTRING::from("Panom Yedek (.panombackup)");
                let spec = HSTRING::from("*.panombackup");
                let filters = [COMDLG_FILTERSPEC {
                    pszName: PCWSTR(name.as_ptr()),
                    pszSpec: PCWSTR(spec.as_ptr()),
                }];
                let _ = dialog.SetFileTypes(&filters);
            }
            dialog
                .SetOptions(opts)
                .map_err(|e| PanomError::Config(e.to_string()))?;

            if let Some(dir) = initial_dir.map(str::trim).filter(|s| !s.is_empty()) {
                let p = std::path::Path::new(dir);
                if p.is_dir() {
                    let hdir = HSTRING::from(dir);
                    if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&hdir, None) {
                        let _ = dialog.SetFolder(&item);
                    }
                }
            }

            if dialog.Show(None).is_err() {
                return Ok(None);
            }
            let item = dialog
                .GetResult()
                .map_err(|e| PanomError::Config(e.to_string()))?;
            let pwstr = item
                .GetDisplayName(SIGDN_FILESYSPATH)
                .map_err(|e| PanomError::Config(e.to_string()))?;
            let path_str = pwstr.to_string().unwrap_or_default();
            CoTaskMemFree(Some(pwstr.as_ptr().cast()));
            if path_str.trim().is_empty() {
                Ok(None)
            } else {
                Ok(Some(path_str))
            }
        })();
        if should_uninit {
            CoUninitialize();
        }
        res
    }
}

#[cfg(not(target_os = "windows"))]
fn win32_pick_path(_pick_folder: bool, _initial_dir: Option<&str>) -> PanomResult<Option<String>> {
    Ok(None)
}

#[tauri::command]
pub async fn system_pick_backup_folder(
    initial_dir: Option<String>,
) -> PanomResult<Option<String>> {
    let dir_owned = initial_dir;
    tauri::async_runtime::spawn_blocking(move || win32_pick_path(true, dir_owned.as_deref()))
        .await
        .map_err(|e| PanomError::Config(e.to_string()))?
}

#[tauri::command]
pub async fn system_pick_backup_file(
    initial_dir: Option<String>,
) -> PanomResult<Option<String>> {
    let dir_owned = initial_dir;
    tauri::async_runtime::spawn_blocking(move || win32_pick_path(false, dir_owned.as_deref()))
        .await
        .map_err(|e| PanomError::Config(e.to_string()))?
}

#[tauri::command]
pub async fn system_check_and_install_update(
    app: AppHandle,
    force: Option<bool>,
) -> PanomResult<crate::updater::AutoUpdateCheckResult> {
    let app_clone = app.clone();
    let force_val = force.unwrap_or(true);
    tauri::async_runtime::spawn_blocking(move || {
        crate::updater::check_for_update_only(&app_clone, force_val)
    })
    .await
    .map_err(|e| PanomError::Config(e.to_string()))?
}

#[tauri::command]
pub fn system_get_pending_update() -> Option<crate::updater::PendingUpdateInfo> {
    crate::updater::get_pending_update()
}

#[tauri::command]
pub fn system_dismiss_pending_update(version: Option<String>) {
    crate::updater::dismiss_pending_update(version.as_deref());
}

#[tauri::command]
pub async fn system_download_and_install_update(
    app: AppHandle,
    prefer_target: Option<String>,
) -> PanomResult<bool> {
    let app_clone = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        crate::updater::download_and_install_update(&app_clone, prefer_target.as_deref())
    })
    .await
    .map_err(|e| PanomError::Config(e.to_string()))?
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupFolderPreset {
    pub id: String,
    pub label: String,
    pub path: String,
    pub is_cloud: bool,
}

#[must_use]
pub fn detect_backup_folder_presets_from_env() -> Vec<BackupFolderPreset> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(std::path::PathBuf::from);

    let mut push_if_exists = |id: &str, label: &str, base: std::path::PathBuf, is_cloud: bool| {
        if base.is_dir() {
            let target = base.join("ClipKeep-Backups").to_string_lossy().into_owned();
            if seen.insert(target.to_ascii_lowercase()) {
                out.push(BackupFolderPreset {
                    id: id.to_owned(),
                    label: label.to_owned(),
                    path: target,
                    is_cloud,
                });
            }
        }
    };

    for (env_var, id, label) in [
        ("OneDrive", "onedrive", "OneDrive"),
        ("OneDriveConsumer", "onedrive_personal", "OneDrive"),
        ("OneDriveCommercial", "onedrive_work", "OneDrive Work"),
    ] {
        if let Some(val) = std::env::var_os(env_var) {
            push_if_exists(id, label, std::path::PathBuf::from(val), true);
        }
    }

    if let Some(ref h) = home {
        push_if_exists("gdrive", "Google Drive", h.join("Google Drive"), true);
        push_if_exists("dropbox", "Dropbox", h.join("Dropbox"), true);
        push_if_exists("documents", "Documents", h.join("Documents"), false);
        push_if_exists("desktop", "Desktop", h.join("Desktop"), false);
    }
    out
}

#[tauri::command]
pub async fn system_detect_backup_presets() -> PanomResult<Vec<BackupFolderPreset>> {
    tauri::async_runtime::spawn_blocking(detect_backup_folder_presets_from_env)
        .await
        .map_err(|e| PanomError::Window(e.to_string()))
}

#[tauri::command]
pub async fn system_list_profiles(
    state: State<'_, AppState>,
) -> PanomResult<Vec<crate::storage::profiles::WorkProfile>> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.list_work_profiles())
        .await
        .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn system_set_active_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: String,
) -> PanomResult<String> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let saved = tauri::async_runtime::spawn_blocking(move || engine.set_active_profile_id(&profile_id))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    state.system_runtime.set_active_profile_id(&saved);
    sync_snippets_from_app(&app);
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://profile-changed", &saved);
    }
    crate::tray_mgr::refresh_tray(app);
    Ok(saved)
}

#[tauri::command]
pub async fn system_upsert_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    name: String,
    icon: String,
    auto_apps: Vec<String>,
) -> PanomResult<crate::storage::profiles::WorkProfile> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let (saved, all_profiles) = tauri::async_runtime::spawn_blocking(move || {
        let item = engine.upsert_work_profile(&id, &name, &icon, &auto_apps)?;
        let list = engine.list_work_profiles().unwrap_or_default();
        Ok::<_, PanomError>((item, list))
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    state.system_runtime.replace_profiles(&all_profiles);
    crate::tray_mgr::refresh_tray(app);
    Ok(saved)
}

#[tauri::command]
pub async fn system_delete_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> PanomResult<bool> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let id_clone = id.clone();
    let was_active = state.system_runtime.active_profile_id().eq_ignore_ascii_case(&id);
    let (deleted, all_profiles) = tauri::async_runtime::spawn_blocking(move || {
        let del = engine.delete_work_profile(&id_clone)?;
        if del && was_active {
            let _ = engine.set_active_profile_id("all");
        }
        let list = engine.list_work_profiles().unwrap_or_default();
        Ok::<_, PanomError>((del, list))
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    state.system_runtime.replace_profiles(&all_profiles);
    if deleted && was_active {
        state.system_runtime.set_active_profile_id("all");
        sync_snippets_from_app(&app);
        if !app.webview_windows().is_empty() {
            let _ = app.emit("panom://profile-changed", "all");
        }
    }
    crate::tray_mgr::refresh_tray(app);
    Ok(deleted)
}

#[tauri::command]
pub async fn system_list_app_rules(
    state: State<'_, AppState>,
) -> PanomResult<Vec<crate::storage::profiles::AppRule>> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.list_app_rules())
        .await
        .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn system_upsert_app_rule(
    state: State<'_, AppState>,
    rule: crate::storage::profiles::AppRule,
) -> PanomResult<crate::storage::profiles::AppRule> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let engine_bg = engine.clone();
    let (saved, all_rules) = tauri::async_runtime::spawn_blocking(move || {
        let s = engine_bg.upsert_app_rule(&rule)?;
        let list = engine_bg.list_app_rules().unwrap_or_default();
        Ok::<_, PanomError>((s, list))
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    state.system_runtime.replace_rules(all_rules);
    Ok(saved)
}

#[tauri::command]
pub async fn system_delete_app_rule(
    state: State<'_, AppState>,
    process_name: String,
) -> PanomResult<bool> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let engine_bg = engine.clone();
    let (deleted, all_rules) = tauri::async_runtime::spawn_blocking(move || {
        let d = engine_bg.delete_app_rule(&process_name)?;
        let list = engine_bg.list_app_rules().unwrap_or_default();
        Ok::<_, PanomError>((d, list))
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    state.system_runtime.replace_rules(all_rules);
    Ok(deleted)
}

#[tauri::command]
pub async fn system_set_item_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    kind: String,
    id: String,
    profile_id: Option<String>,
) -> PanomResult<()> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let kind_c = kind.clone();
    tauri::async_runtime::spawn_blocking(move || {
        engine.set_item_profile_id(&kind_c, &id, profile_id.as_deref())
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    if kind == "snippet" {
        sync_snippets_from_app(&app);
    }
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://notes-updated", ());
    }
    Ok(())
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
pub fn system_set_input_pause(
    app: AppHandle,
    state: State<'_, AppState>,
    minutes: Option<u64>,
) -> bool {
    crate::tray_mgr::set_input_pause_duration(&app, minutes);
    crate::tray_mgr::is_input_temporarily_paused(state.inner())
}

#[tauri::command]
pub async fn release_run_security_audit(
    state: State<'_, AppState>,
) -> PanomResult<crate::storage::backup::SecurityLeakAuditReport> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let logs_dir = state.paths.logs_dir.clone();
    tauri::async_runtime::spawn_blocking(move || engine.run_security_leak_audit(&logs_dir, &[]))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn release_export_panombackup(
    state: State<'_, AppState>,
    dest_path: String,
    password: String,
) -> PanomResult<crate::storage::backup::PanomBackupSummary> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let pw = zeroize::Zeroizing::new(password);
    let trimmed = dest_path.trim();
    let raw_path = if trimmed.is_empty() {
        default_user_backup_dir().join("panom_yedek.panombackup")
    } else {
        let p = std::path::PathBuf::from(trimmed);
        if p.is_relative() {
            default_user_backup_dir().join(p)
        } else if p.is_dir() {
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis());
            p.join(format!("panom_yedek_{now_ms}.panombackup"))
        } else {
            p
        }
    };
    let path = raw_path;
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(PanomError::Io)?;
        }
        engine.export_panombackup(&path, &pw)
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn release_preview_panombackup(
    src_path: String,
    password: String,
) -> PanomResult<crate::storage::backup::PanomBackupSummary> {
    let pw = zeroize::Zeroizing::new(password);
    let path = std::path::PathBuf::from(src_path.trim());
    tauri::async_runtime::spawn_blocking(move || {
        crate::storage::StorageEngine::preview_panombackup(&path, &pw)
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn release_restore_panombackup(
    app: AppHandle,
    state: State<'_, AppState>,
    src_path: String,
    password: String,
    mode: crate::storage::backup::BackupRestoreMode,
) -> PanomResult<crate::storage::backup::PanomBackupSummary> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let pw = zeroize::Zeroizing::new(password);
    let path = std::path::PathBuf::from(src_path.trim());
    let eng_bg = engine.clone();
    let summary = tauri::async_runtime::spawn_blocking(move || {
        eng_bg.restore_panombackup(&path, &pw, mode)
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;
    let profiles = engine.list_work_profiles().unwrap_or_default();
    let rules = engine.list_app_rules().unwrap_or_default();
    let active_id = engine.get_active_profile_id().unwrap_or_else(|_| "all".to_owned());
    let app_cfg = engine.get_appearance_settings().unwrap_or_default();
    state.system_runtime.replace_profiles(&profiles);
    state.system_runtime.replace_rules(rules);
    state.system_runtime.set_active_profile_id(&active_id);
    state.system_runtime.set_appearance(app_cfg);
    sync_snippets_from_app(&app);
    crate::tray_mgr::refresh_tray(app.clone());
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://notes-updated", ());
        let _ = app.emit("panom://profile-changed", ());
        let _ = app.emit("panom://totp-updated", ());
        let _ = app.emit("panom://snippets-updated", ());
        let _ = app.emit("panom://security-updated", ());
        let _ = app.emit("panom://appearance-updated", ());
    }
    Ok(summary)
}

#[tauri::command]
#[must_use]
pub fn system_get_os_locale() -> String {
    crate::system_win32::get_windows_user_locale()
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn system_set_ui_locale(app: AppHandle, state: State<'_, AppState>, locale: String) {
    state.set_ui_locale(&locale);
    if let Some(engine) = state.storage_engine_handle() {
        let _ = engine.set_ui_locale(&locale);
    }
    crate::windows_mgr::sync_window_titles(&app);
    crate::tray_mgr::refresh_tray(app);
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
#[must_use]
pub fn system_take_pending_studio_tab(state: State<'_, AppState>) -> Option<String> {
    state.take_pending_studio_tab()
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn system_open_note_in_studio(
    app: AppHandle,
    state: State<'_, AppState>,
    note_id: String,
) -> PanomResult<()> {
    let trimmed = note_id.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    state.set_pending_studio_note_id(trimmed);
    crate::windows_mgr::open_manager(&app)?;
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://studio-select-note", trimmed);
    }
    Ok(())
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
#[must_use]
pub fn system_take_pending_studio_note(state: State<'_, AppState>) -> Option<String> {
    state.take_pending_studio_note_id()
}

struct TempBackupFileGuard(std::path::PathBuf);

impl Drop for TempBackupFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

struct TempDirGuard(std::path::PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn copy_dir_files_shallow(src: &std::path::Path, dst: &std::path::Path) -> PanomResult<()> {
    if !src.is_dir() {
        return Ok(());
    }
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let p = entry.path();
        if p.is_file() {
            let _ = std::fs::copy(&p, dst.join(entry.file_name()))?;
        }
    }
    Ok(())
}

pub(crate) fn merge_external_storage_root(
    dest_engine: &crate::storage::StorageEngine,
    source_root: &std::path::Path,
    source_portable: bool,
    source_vault_password: Option<&str>,
) -> PanomResult<crate::storage::backup::PanomBackupSummary> {
    let source_db = source_root.join("data").join("panom.db");
    if !source_db.is_file() {
        return Err(PanomError::Database(
            "Belirtilen Panom veri klasöründe panom.db bulunamadı.".to_owned(),
        ));
    }

    // Stage data/ + blobs/ into an isolated temp directory so read-only external roots
    // never fail WAL/dir checks and source files remain untouched.
    let stage_root = std::env::temp_dir().join(format!(
        "panom_stage_{}_{}",
        std::process::id(),
        crate::storage::now_epoch_ms()
    ));
    let _stage_guard = TempDirGuard(stage_root.clone());
    copy_dir_files_shallow(&source_root.join("data"), &stage_root.join("data"))?;
    copy_dir_files_shallow(&source_root.join("blobs"), &stage_root.join("blobs"))?;

    let source_paths = crate::paths::AppPaths::from_root(stage_root, source_portable)?;
    let source_engine = crate::storage::StorageEngine::open(&source_paths)?;
    let source_diag = source_engine.diagnostics();
    if source_diag.vault_configured && !source_diag.vault_unlocked {
        let pw = source_vault_password.map_or("", str::trim);
        if pw.is_empty() {
            source_engine.shutdown();
            return Err(PanomError::VaultLocked);
        }
        if let Err(err) = source_engine.unlock_vault_with_password(pw) {
            source_engine.shutdown();
            return Err(err);
        }
    }

    let raw_key = crate::storage::crypto::random_bytes::<32>()?;
    let mut pw_hex = zeroize::Zeroizing::new(String::with_capacity(64));
    for byte in raw_key {
        use std::fmt::Write;
        let _ = write!(&mut *pw_hex, "{byte:02x}");
    }
    let tmp_path = std::env::temp_dir().join(format!(
        "panom_migrate_{}_{}.panombackup",
        std::process::id(),
        crate::storage::now_epoch_ms()
    ));
    let _cleanup = TempBackupFileGuard(tmp_path.clone());

    let export_res = source_engine.export_panombackup_with_params(&tmp_path, &pw_hex, 8_192, 1, 1);
    source_engine.shutdown();
    export_res?;

    dest_engine.restore_panombackup(
        &tmp_path,
        &pw_hex,
        crate::storage::backup::BackupRestoreMode::Merge,
    )
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
#[must_use]
pub fn system_detect_external_data_source(
    state: State<'_, AppState>,
) -> crate::paths::ExternalDataSourceInfo {
    state.paths.detect_external_data_source()
}

#[tauri::command]
pub async fn system_import_external_data_source(
    app: AppHandle,
    state: State<'_, AppState>,
    source_root: String,
    source_vault_password: Option<String>,
) -> PanomResult<crate::storage::backup::PanomBackupSummary> {
    let trimmed = source_root.trim();
    if trimmed.is_empty() {
        return Err(PanomError::Config("Kaynak veri yolu boş olamaz.".to_owned()));
    }
    let source_path = std::path::PathBuf::from(trimmed);
    if source_path == state.paths.root_dir {
        return Err(PanomError::Config(
            "Aktif kullanılan Panom veri klasörünün kendisi içe aktarılamaz.".to_owned(),
        ));
    }
    let dest_engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let source_portable = source_path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("PanomData"));
    let summary = tauri::async_runtime::spawn_blocking(move || {
        merge_external_storage_root(
            &dest_engine,
            &source_path,
            source_portable,
            source_vault_password.as_deref(),
        )
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;

    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://notes-updated", ());
        let _ = app.emit("panom://totp-updated", ());
        let _ = app.emit("panom://snippets-updated", ());
        let _ = app.emit("panom://appearance-updated", ());
        let _ = app.emit("panom://profile-changed", ());
    }
    Ok(summary)
}

#[tauri::command]
pub async fn rules_list_clipboard_rules(
    state: State<'_, AppState>,
) -> PanomResult<Vec<crate::clipboard_monitor::rules::ClipboardRule>> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.list_clipboard_rules())
        .await
        .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn rules_save_clipboard_rules(
    app: AppHandle,
    state: State<'_, AppState>,
    rules: Vec<crate::clipboard_monitor::rules::ClipboardRule>,
) -> PanomResult<Vec<crate::clipboard_monitor::rules::ClipboardRule>> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let saved = tauri::async_runtime::spawn_blocking(move || engine.save_clipboard_rules(&rules))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://rules-updated", &saved);
    }
    Ok(saved)
}

#[tauri::command]
#[allow(clippy::too_many_lines)]
pub async fn queue_run_smart_form_fill(
    app: AppHandle,
    state: State<'_, AppState>,
    note_id: String,
    template_inputs: Option<HashMap<String, String>>,
    delay_ms: Option<u32>,
) -> PanomResult<crate::automation::SmartFormFillOutcome> {
    let state_arc = state.inner();
    let storage = state_arc
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let paste_engine = state_arc
        .paste_engine_handle()
        .ok_or_else(|| PanomError::Window("PasteEngine başlatılmadı".to_owned()))?;
    let decision = resolve_effective_decision(state_arc);
    let target_hwnd = decision.as_ref().map_or(0, |d| d.target_hwnd);
    if let Some(lock_msg) = state_arc.queue_manager.verify_locked_target_or_pause(target_hwnd) {
        let snap = state_arc.queue_manager.snapshot();
        let _ = app.emit("panom://queue-updated", &snap);
        return Err(PanomError::Window(lock_msg));
    }

    let pre_uipi_elevated = if target_hwnd != 0 {
        tauri::async_runtime::spawn_blocking(move || is_hwnd_elevated(target_hwnd))
            .await
            .unwrap_or(false)
    } else {
        false
    };

    let storage_prep = storage.clone();
    let totp_cfg_prep = state_arc.totp_config_snapshot();
    let note_id_prep = note_id.clone();
    let inputs = template_inputs.unwrap_or_default();
    let (batch, discovered_field_count, matched_fields) =
        tauri::async_runtime::spawn_blocking(move || {
            let base = crate::automation::prepare_note_automation_steps_with_separator(
                &storage_prep,
                &totp_cfg_prep,
                &note_id_prep,
                &inputs,
                &[],
                true,
                crate::automation::QueueStepSeparator::Tab,
            )?;
            let fields = crate::automation::uia_bridge::discover_window_form_fields(target_hwnd, 32);
            let field_count = fields.len();
            let (matched_batch, matches) =
                crate::automation::match_and_reorder_batch(base, &fields);
            Ok::<_, PanomError>((matched_batch, field_count, matches))
        })
        .await
        .map_err(|e| PanomError::Window(e.to_string()))??;

    if batch.resolved_tpl_count > 0 {
        state_arc
            .transforms_telemetry
            .templates_resolved_count
            .fetch_add(batch.resolved_tpl_count, Ordering::Relaxed);
    }

    prepare_target_window_for_paste(&app, state_arc, target_hwnd, pre_uipi_elevated, true).await;

    let dom_hint = state_arc
        .last_context_state_if_fresh(target_hwnd, now_epoch_ms())
        .and_then(|c| c.snapshot.domain);
    let opts = TabChainOptions {
        delay_ms,
        target_hwnd,
        target_process: decision.as_ref().and_then(|d| d.process_name.clone()),
        target_control_type: decision.as_ref().map_or(0, |d| d.control_type_id),
        adapter_id: decision.as_ref().and_then(|d| d.adapter_id.clone()),
        domain_hint: dom_hint,
        uipi_elevated: pre_uipi_elevated,
    };

    let abort_epoch = std::sync::Arc::clone(&state_arc.automation_abort_epoch);
    let qmgr = std::sync::Arc::clone(&state_arc.queue_manager);
    let sticky = &state_arc.sticky_session;
    let outcome = tokio::task::block_in_place(|| {
        run_tab_chain(&paste_engine, sticky, &qmgr, &abort_epoch, batch, &opts)
    })?;

    if outcome.paste_outcome.success {
        let storage_touch = storage.clone();
        let nid_touch = note_id.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || storage_touch.touch_note_used(&nid_touch))
            .await;
        record_paste_context_feedback(&app, state_arc, target_hwnd, "note", &note_id).await;
    }
    let _ = app.emit("panom://paste-completed", &outcome.paste_outcome);
    Ok(crate::automation::SmartFormFillOutcome {
        matched_count: matched_fields.len(),
        discovered_field_count,
        matched_fields,
        outcome,
    })
}

#[tauri::command]
pub async fn qr_decode_from_screen_snip(
    app: AppHandle,
    state: State<'_, AppState>,
) -> PanomResult<Option<String>> {
    if state.popup_guard.visible.load(Ordering::Acquire) {
        let h = app.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || windows_mgr::hide_popup(&h)).await;
        std::thread::sleep(std::time::Duration::from_millis(45));
    }
    tauri::async_runtime::spawn_blocking(move || -> PanomResult<Option<String>> {
        let snip = match crate::ocr::snip_overlay::capture_snip_region_interactive() {
            Ok(s) => s,
            Err(crate::ocr::snip_overlay::SnipAbortReason::Cancelled) => return Ok(None),
            Err(crate::ocr::snip_overlay::SnipAbortReason::AlreadyActive) => {
                return Err(PanomError::Window(
                    "Ekran kırpma seçimi zaten açık.".to_owned(),
                ));
            }
            Err(crate::ocr::snip_overlay::SnipAbortReason::Unavailable) => {
                return Err(PanomError::Window(
                    "Ekran yakalama yüzeyi başlatılamadı".to_owned(),
                ));
            }
        };
        let text = crate::totp::decode_qr_from_bgra(snip.width, snip.height, &snip.bgra)?;
        Ok(Some(text))
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))?
}

#[tauri::command]
pub async fn qr_decode_from_clipboard_image(
    state: State<'_, AppState>,
    clip_id: Option<String>,
) -> PanomResult<String> {
    let storage = state.storage_engine_handle();
    tauri::async_runtime::spawn_blocking(move || -> PanomResult<String> {
        if let Some(cid) = clip_id {
            let engine = storage
                .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
            let (ctype, _, _, bytes) = engine.get_clipboard_item_meta_and_bytes(&cid)?;
            if ctype != "image" {
                return Err(PanomError::Config(
                    "Seçilen pano öğesi görsel değil".to_owned(),
                ));
            }
            return crate::totp::decode_qr_from_image_bytes(&bytes);
        }

        match capture_clipboard_payload_fast(
            0,
            true,
            false,
            64 * 1024,
            10 * 1024 * 1024,
            None,
            None,
        ) {
            FastCaptureOutcome::Captured(cap) => match cap.payload {
                CapturedClipboardPayload::Image {
                    png_bytes,
                    dib_bytes,
                } => {
                    let img = if let Some(p) = png_bytes {
                        p
                    } else if let Some(d) = dib_bytes {
                        process_clipboard_image(None, Some(&d), 10 * 1024 * 1024)?.png_bytes
                    } else {
                        return Err(PanomError::Config(
                            "Panoda QR çözümlenecek görsel verisi bulunamadı".to_owned(),
                        ));
                    };
                    crate::totp::decode_qr_from_image_bytes(&img)
                }
                CapturedClipboardPayload::Text { text } => {
                    let trimmed = text.trim();
                    if trimmed.is_empty() {
                        Err(PanomError::Config(
                            "Panoda QR görseli bulunamadı".to_owned(),
                        ))
                    } else {
                        Ok(trimmed.to_owned())
                    }
                }
                CapturedClipboardPayload::Files { .. } => Err(PanomError::Config(
                    "Panoda dosya listesi var; QR içeren görsel kopyalayın".to_owned(),
                )),
            },
            _ => Err(PanomError::Config(
                "Panoda QR görseli okunamadı".to_owned(),
            )),
        }
    })
    .await
    .map_err(|e| PanomError::Window(e.to_string()))?
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn qr_generate_svg(payload: String) -> PanomResult<String> {
    let trimmed = payload.trim();
    if trimmed.is_empty() {
        return Err(PanomError::Config(
            "QR oluşturmak için metin boş olamaz".to_owned(),
        ));
    }
    crate::sync::pairing::generate_qr_svg(trimmed)
}

#[tauri::command]
pub async fn storage_get_clip_image_data_url(
    state: State<'_, AppState>,
    id: String,
) -> PanomResult<Option<String>> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || engine.get_clipboard_image_data_url(&id))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn storage_apply_image_edit(
    app: AppHandle,
    state: State<'_, AppState>,
    clip_id: String,
    crop: Option<crate::clipboard_monitor::wic_codec::ImageCropRect>,
    redactions: Vec<crate::clipboard_monitor::wic_codec::ImageRedactRect>,
    copy_to_clipboard: Option<bool>,
) -> PanomResult<DecryptedClipSummary> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let monitor = state.clipboard_monitor_handle();
    let copy_flag = copy_to_clipboard.unwrap_or(true);
    let (summary, copied_png, eff_sensitive) = tauri::async_runtime::spawn_blocking(move || {
        let (ctype, sensitivity, is_locked, raw_bytes) =
            engine.get_clipboard_item_meta_and_bytes(&clip_id)?;
        if ctype != "image" {
            return Err(PanomError::Config(
                "Düzenlenecek öğe bir görsel değil".to_owned(),
            ));
        }
        let (src_bgra, src_w, src_h) =
            crate::clipboard_monitor::wic_codec::decode_png_to_bgra(&raw_bytes)?;
        let (edited_bgra, nw, nh) =
            crate::clipboard_monitor::wic_codec::apply_bgra_crop_and_redactions(
                &src_bgra,
                src_w,
                src_h,
                crop.as_ref(),
                &redactions,
            )?;
        let raw_edited_png =
            crate::clipboard_monitor::wic_codec::encode_bgra_to_png(&edited_bgra, nw, nh)?;
        let processed = process_clipboard_image(Some(&raw_edited_png), None, 25 * 1024 * 1024)?;
        let preview = format!(
            "Düzenlenen Görsel · {}×{} · {} KB",
            processed.width,
            processed.height,
            (processed.png_bytes.len() / 1024).max(1)
        );
        let search_text = format!(
            "gorsel duzenlenmis kirpma sansur image {}x{}",
            processed.width, processed.height
        );
        let payload_copy = processed.png_bytes.clone();
        let eff_sens = is_locked || sensitivity != "normal";
        let media = crate::storage::SaveMediaClipInput {
            content_type: "image".to_owned(),
            payload_bytes: processed.png_bytes,
            dedup_bytes: processed.pixel_fingerprint.to_vec(),
            thumb_bytes: Some(processed.thumb_png_bytes),
            preview,
            search_text,
            image_width: Some(processed.width),
            image_height: Some(processed.height),
            source_app: Some("Panom Image Editor".to_owned()),
            source_title: None,
            source_domain: None,
            sensitivity,
            expires_in_secs: None,
            local_only: true,
            is_pinned: false,
        };
        let (saved_summary, _) = engine.save_media_clipboard_item(&media)?;
        Ok::<_, PanomError>((saved_summary, payload_copy, eff_sens))
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))??;

    if copy_flag {
        let png_for_cb = copied_png;
        let _ = tauri::async_runtime::spawn_blocking(move || {
            let dib = crate::clipboard_monitor::wic_codec::png_to_dib_bytes(&png_for_cb).ok();
            if let Ok(seq) = crate::paste::clipboard_ops::write_clipboard_image_png(
                &png_for_cb,
                dib.as_deref(),
                eff_sensitive,
            ) && eff_sensitive
                && let Some(mon) = monitor
            {
                mon.schedule_secret_wipe(seq);
            }
        })
        .await;
    }

    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://notes-updated", ());
    }
    Ok(summary)
}

#[tauri::command]
pub async fn storage_export_clip_to_desktop(
    state: State<'_, AppState>,
    id: String,
) -> PanomResult<String> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    tauri::async_runtime::spawn_blocking(move || {
        let desktop_dir = std::env::var_os("USERPROFILE")
            .map(|p| std::path::PathBuf::from(p).join("Desktop"))
            .filter(|p| p.is_dir())
            .ok_or_else(|| PanomError::Config("Masaüstü klasörü bulunamadı".to_owned()))?;

        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());

        let (ctype, _, _, bytes) = engine.get_clipboard_item_meta_and_bytes(&id)?;
        if bytes.is_empty() {
            return Err(PanomError::Config("Dışa aktarılacak içerik boş".to_owned()));
        }
        if ctype == "image" {
            let out_path = desktop_dir.join(format!("ClipKeep-{ts}.png"));
            std::fs::write(&out_path, &bytes)?;
            return Ok(out_path.to_string_lossy().into_owned());
        }

        let out_path = desktop_dir.join(format!("ClipKeep-{ts}.txt"));
        std::fs::write(&out_path, &bytes)?;
        Ok(out_path.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| PanomError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn system_dock_popup_edge(
    app: AppHandle,
    state: State<'_, AppState>,
    edge: String,
) -> PanomResult<crate::storage::profiles::SystemAppearanceConfig> {
    let engine = state
        .storage_engine_handle()
        .ok_or_else(|| PanomError::Database("StorageEngine başlatılmadı".to_owned()))?;
    let clean = edge.trim().to_ascii_lowercase();
    let mut cfg = state.system_runtime.appearance();
    if clean == "left" || clean == "right" {
        let (work, scale) = crate::popup_win32::resolve_monitor_work_and_scale(0, 0);
        let (dw, _) = crate::popup_win32::resolve_popup_dimensions(
            &cfg.popup_size,
            cfg.popup_custom_width,
            cfg.popup_custom_height,
        );
        #[allow(clippy::cast_possible_truncation)]
        let width_phys = (f64::from(dw) * scale).round() as i32;
        let pad = 12;
        let x = if clean == "left" {
            work.left + pad
        } else {
            (work.right - width_phys - pad).max(work.left + pad)
        };
        let y = work.top + pad;
        cfg.popup_pinned_position = true;
        cfg.popup_custom_x = Some(x);
        cfg.popup_custom_y = Some(y);
    } else {
        cfg.popup_pinned_position = false;
    }
    let saved = tauri::async_runtime::spawn_blocking(move || engine.save_appearance_settings(cfg))
        .await
        .map_err(|e| PanomError::Database(e.to_string()))??;
    state.system_runtime.set_appearance(saved.clone());
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://appearance-updated", &saved);
    }
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::{merge_external_storage_root, resolve_ocr_text_by_mode};
    use crate::ocr::{OcrDefaultMode, StoredOcrPayload};
    use crate::paths::AppPaths;
    use crate::storage::StorageEngine;
    use crate::storage::notes::UpsertNoteInput;

    #[test]
    fn resolve_ocr_text_honors_default_mode_and_explicit_overrides() {
        let payload = StoredOcrPayload {
            text: "Satır 1\nSatır 2".to_owned(),
            table_text: "Sutun1\tSutun2".to_owned(),
            single_line_text: "Satır 1 Satır 2".to_owned(),
            ..Default::default()
        };
        assert_eq!(
            resolve_ocr_text_by_mode(&payload, "default", OcrDefaultMode::Paragraph, None),
            "Satır 1\nSatır 2"
        );
        assert_eq!(
            resolve_ocr_text_by_mode(&payload, "default", OcrDefaultMode::TableTsv, None),
            "Sutun1\tSutun2"
        );
        assert_eq!(
            resolve_ocr_text_by_mode(&payload, "default", OcrDefaultMode::SingleLine, None),
            "Satır 1 Satır 2"
        );
        assert_eq!(
            resolve_ocr_text_by_mode(&payload, "table", OcrDefaultMode::Paragraph, None),
            "Sutun1\tSutun2"
        );
        assert_eq!(
            resolve_ocr_text_by_mode(
                &payload,
                "default",
                OcrDefaultMode::SingleLine,
                Some("TR330006"),
            ),
            "TR330006"
        );
    }

    #[test]
    fn faz15_merge_external_storage_root_migrates_notes_without_overwriting_existing() {
        let tmp = std::env::temp_dir().join(format!("panom_faz15_merge_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let portable_root = tmp.join("PanomData");
        let installed_root = tmp.join("PanomWindows");

        let p_paths = AppPaths::from_root(portable_root.clone(), true).expect("portable paths");
        let p_engine = StorageEngine::open(&p_paths).expect("open portable");
        p_engine
            .upsert_note(&UpsertNoteInput {
                id: None,
                folder_id: None,
                title: "Portable Notu".to_owned(),
                category: "genel".to_owned(),
                is_locked: false,
                target_domains: Vec::new(),
                tags: Vec::new(),
            })
            .expect("insert portable note");
        p_engine.shutdown();

        let i_paths = AppPaths::from_root(installed_root, false).expect("installed paths");
        let i_engine = StorageEngine::open(&i_paths).expect("open installed");
        i_engine
            .upsert_note(&UpsertNoteInput {
                id: None,
                folder_id: None,
                title: "Kurulum Notu".to_owned(),
                category: "genel".to_owned(),
                is_locked: false,
                target_domains: Vec::new(),
                tags: Vec::new(),
            })
            .expect("insert installed note");

        let summary = merge_external_storage_root(&i_engine, &portable_root, true, None)
            .expect("merge portable into installed");
        assert_eq!(summary.note_count, 1);

        let all_notes = i_engine.list_notes(None, None, false).expect("list merged");
        let titles: Vec<&str> = all_notes.iter().map(|n| n.title.as_str()).collect();
        assert!(titles.contains(&"Kurulum Notu"));
        assert!(titles.contains(&"Portable Notu"));
        i_engine.shutdown();

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
