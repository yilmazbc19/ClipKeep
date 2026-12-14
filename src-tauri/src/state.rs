use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

use serde::Serialize;

use crate::clipboard_monitor::{
    ClipboardMonitorConfig, ClipboardMonitorEngine, ClipboardMonitorTelemetrySnapshot,
};
use crate::context::ContextEngine;
use crate::context::ranker::ContextSnapshot;
use crate::ocr::{OcrConfig, OcrEngineManager, OcrTelemetrySnapshot};
use crate::detection::{
    DetectionConfig, DetectionDecision, DetectionEngine, DetectionHistoryStore,
    DetectionTelemetrySnapshot,
};
use crate::input::{
    InputConfig, InputEngine, InputTelemetrySnapshot, TriggerHistoryStore, TriggerSink,
};
use crate::paste::{PasteConfig, PasteEngine, PasteHistoryStore, PasteTelemetrySnapshot};
use crate::paths::AppPaths;
use crate::popup_win32::{AnchorSource, PopupKeyInterceptor, PopupRuntimeGuard};
use crate::security_win32::{
    PrivacyBlurState, SecurityConfig, SecurityStateSnapshot, ShieldMode, VaultProtectionCounts,
    detect_running_meeting_apps, should_enable_window_shield, system_idle_duration,
};
use crate::sticky_session::StickyNoteSessionManager;
use crate::storage::{StorageDiagnosticsSnapshot, StorageEngine, probe_hello_hardware};
use crate::totp::{TOTP_CONFIG_FILENAME, TotpConfig};
use crate::transforms::selection_win32::{InPlaceUndoStore, QuickActionsStore};
use crate::transforms::{
    TransformsConfig, TransformsStateSnapshot, TransformsTelemetry, list_pipelines,
    list_quick_actions, list_transforms,
};

/// Idle threshold before the lazy `popup` `WebView2` instance is destroyed to return RAM to 0 MB.
pub const POPUP_IDLE_DESTROY_SECS: u64 = 300;

#[derive(Debug, Clone, Copy)]
struct PopupHiddenMark {
    hidden_at: Instant,
    generation: u64,
}

#[derive(Debug, Clone)]
pub struct LastContextState {
    pub snapshot: ContextSnapshot,
    pub top_rec: Option<(String, String)>,
    pub target_hwnd: isize,
    pub evaluated_at_ms: i64,
}

pub struct AppState {
    pub paths: AppPaths,
    pub boot_instant: Instant,
    boot_duration_ms: AtomicU64,
    pub safe_mode: bool,
    popup_generation: AtomicU64,
    popup_hidden: Mutex<Option<PopupHiddenMark>>,
    pub input_history: Arc<TriggerHistoryStore>,
    input_engine: Mutex<Option<InputEngine>>,
    pub detection_history: Arc<DetectionHistoryStore>,
    detection_engine: Mutex<Option<Arc<DetectionEngine>>>,
    last_detection_decision: Mutex<Option<DetectionDecision>>,
    last_cursor_anchor: Mutex<(i32, i32)>,
    pub paste_history: Arc<PasteHistoryStore>,
    paste_engine: Mutex<Option<Arc<PasteEngine>>>,
    storage_engine: Mutex<Option<Arc<StorageEngine>>>,
    clipboard_monitor: Mutex<Option<Arc<ClipboardMonitorEngine>>>,
    ocr_engine: Mutex<Option<Arc<OcrEngineManager>>>,
    context_engine: Mutex<Option<Arc<ContextEngine>>>,
    last_context_state: Mutex<Option<LastContextState>>,
    storage_startup_error: Mutex<Option<String>>,
    tray_pause_item: Mutex<Option<tauri::menu::MenuItem<tauri::Wry>>>,
    pub popup_guard: Arc<PopupRuntimeGuard>,
    pub queue_hud_guard: Arc<PopupRuntimeGuard>,
    pub snippet_picker_guard: Arc<PopupRuntimeGuard>,
    pub popup_kbd: PopupKeyInterceptor,
    pub snippet_picker_kbd: PopupKeyInterceptor,
    pub popup_prewarming: AtomicBool,
    pub popup_op_lock: Mutex<()>,
    pub dwm_backdrop_active: AtomicBool,
    pub sticky_session: StickyNoteSessionManager,
    pub queue_manager: Arc<crate::automation::PasteQueueManager>,
    pub snippet_engine: Arc<crate::snippets::SnippetEngine>,
    pub automation_abort_epoch: Arc<AtomicU64>,
    pub sync_manager: Arc<crate::sync::SyncManager>,
    pub system_runtime: crate::storage::profiles::SystemRuntimeCache,
    tray_handle: Mutex<Option<tauri::tray::TrayIcon<tauri::Wry>>>,
    pub input_pause_until_ms: AtomicU64,
    totp_config: Arc<Mutex<TotpConfig>>,
    transforms_config: Mutex<TransformsConfig>,
    pub transforms_telemetry: Arc<TransformsTelemetry>,
    pub in_place_undo: InPlaceUndoStore,
    pub quick_actions: QuickActionsStore,
    security_config: Mutex<SecurityConfig>,
    pub privacy_blur: PrivacyBlurState,
    pub shield_effective_active: AtomicBool,
    pub shield_os_applied_ok: AtomicBool,
    pub sensitive_windows_mask: AtomicU8,
    pub last_hello_verified_at: Mutex<Option<Instant>>,
    hello_hw_cache: Mutex<Option<(crate::storage::hello_crypto::HelloHardwareInfo, Instant)>>,
    ui_locale: RwLock<String>,
    pending_studio_tab: Mutex<Option<String>>,
    pending_studio_note_id: Mutex<Option<String>>,
}

impl AppState {
    #[must_use]
    pub fn new(paths: AppPaths, safe_mode: bool) -> Self {
        let totp_cfg = TotpConfig::load_or_default(&paths.data_dir.join(TOTP_CONFIG_FILENAME));
        let transforms_cfg = TransformsConfig::load_from_dir(&paths.data_dir);
        let security_cfg = SecurityConfig::load_from_dir(&paths.data_dir);
        let snippets_cfg = crate::snippets::SnippetsConfig::load_from_dir(&paths.data_dir);
        let sync_cfg = crate::sync::SyncConfig::load_from_dir(&paths.data_dir);
        let start_blurred = security_cfg.start_popup_blurred;
        Self {
            paths,
            boot_instant: Instant::now(),
            boot_duration_ms: AtomicU64::new(0),
            safe_mode,
            popup_generation: AtomicU64::new(0),
            popup_hidden: Mutex::new(None),
            input_history: Arc::new(TriggerHistoryStore::default()),
            input_engine: Mutex::new(None),
            detection_history: Arc::new(DetectionHistoryStore::default()),
            detection_engine: Mutex::new(None),
            last_detection_decision: Mutex::new(None),
            last_cursor_anchor: Mutex::new((0, 0)),
            paste_history: Arc::new(PasteHistoryStore::default()),
            paste_engine: Mutex::new(None),
            storage_engine: Mutex::new(None),
            clipboard_monitor: Mutex::new(None),
            ocr_engine: Mutex::new(None),
            context_engine: Mutex::new(None),
            last_context_state: Mutex::new(None),
            storage_startup_error: Mutex::new(None),
            tray_pause_item: Mutex::new(None),
            popup_guard: Arc::new(PopupRuntimeGuard::default()),
            queue_hud_guard: Arc::new(PopupRuntimeGuard::default()),
            snippet_picker_guard: Arc::new(PopupRuntimeGuard::default()),
            popup_kbd: PopupKeyInterceptor::default(),
            snippet_picker_kbd: PopupKeyInterceptor::default(),
            popup_prewarming: AtomicBool::new(false),
            popup_op_lock: Mutex::new(()),
            dwm_backdrop_active: AtomicBool::new(false),
            sticky_session: StickyNoteSessionManager::default(),
            queue_manager: Arc::new(crate::automation::PasteQueueManager::default()),
            snippet_engine: Arc::new(crate::snippets::SnippetEngine::new(snippets_cfg)),
            automation_abort_epoch: Arc::new(AtomicU64::new(0)),
            sync_manager: crate::sync::SyncManager::new(sync_cfg),
            system_runtime: crate::storage::profiles::SystemRuntimeCache::new(),
            tray_handle: Mutex::new(None),
            input_pause_until_ms: AtomicU64::new(0),
            totp_config: Arc::new(Mutex::new(totp_cfg)),
            transforms_config: Mutex::new(transforms_cfg),
            transforms_telemetry: Arc::new(TransformsTelemetry::default()),
            in_place_undo: InPlaceUndoStore::default(),
            quick_actions: QuickActionsStore::default(),
            security_config: Mutex::new(security_cfg),
            privacy_blur: PrivacyBlurState {
                active: AtomicBool::new(start_blurred),
            },
            shield_effective_active: AtomicBool::new(false),
            shield_os_applied_ok: AtomicBool::new(true),
            sensitive_windows_mask: AtomicU8::new(0),
            last_hello_verified_at: Mutex::new(None),
            hello_hw_cache: Mutex::new(None),
            ui_locale: RwLock::new(crate::system_win32::get_windows_user_locale()),
            pending_studio_tab: Mutex::new(None),
            pending_studio_note_id: Mutex::new(None),
        }
    }

    pub fn start_paste_engine(&self, cfg: PasteConfig) {
        let engine = Arc::new(PasteEngine::new_with_runtime(
            cfg,
            self.paths.data_dir.clone(),
            Arc::clone(&self.paste_history),
            Some(self.system_runtime.clone()),
        ));
        if let Ok(mut guard) = self.paste_engine.lock() {
            *guard = Some(engine);
        }
    }

    #[must_use]
    pub fn paste_engine_handle(&self) -> Option<Arc<PasteEngine>> {
        self.paste_engine
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(Arc::clone))
    }

    #[must_use]
    pub fn paste_telemetry(&self) -> PasteTelemetrySnapshot {
        if let Some(engine) = self.paste_engine_handle() {
            return engine.telemetry();
        }
        self.paste_history.snapshot(PasteConfig::default())
    }

    pub fn update_paste_config(&self, cfg: PasteConfig) -> crate::error::PanomResult<()> {
        if let Some(engine) = self.paste_engine_handle() {
            let _ = engine.update_config(cfg)?;
        }
        Ok(())
    }

    pub fn reset_paste_telemetry(&self) {
        if let Some(engine) = self.paste_engine_handle() {
            engine.reset_telemetry();
        } else {
            self.paste_history.reset();
        }
    }

    pub fn start_storage_engine(&self) -> crate::error::PanomResult<()> {
        match StorageEngine::open(&self.paths) {
            Ok(engine) => {
                if let Ok(active_id) = engine.get_active_profile_id() {
                    self.system_runtime.set_active_profile_id(&active_id);
                }
                if let Ok(profiles) = engine.list_work_profiles() {
                    self.system_runtime.replace_profiles(&profiles);
                }
                if let Ok(rules) = engine.list_app_rules() {
                    self.system_runtime.replace_rules(rules);
                }
                if let Ok(appearance) = engine.get_appearance_settings() {
                    self.system_runtime.set_appearance(appearance);
                }
                if let Ok(Some(saved_locale)) = engine.get_ui_locale() {
                    self.set_ui_locale(&saved_locale);
                }
                if let Ok(mut guard) = self.storage_engine.lock() {
                    *guard = Some(Arc::new(engine));
                }
                if let Ok(mut err_guard) = self.storage_startup_error.lock() {
                    *err_guard = None;
                }
                Ok(())
            }
            Err(err) => {
                if let Ok(mut err_guard) = self.storage_startup_error.lock() {
                    *err_guard = Some(err.to_string());
                }
                Err(err)
            }
        }
    }

    #[must_use]
    pub fn storage_startup_error(&self) -> Option<String> {
        self.storage_startup_error
            .lock()
            .ok()
            .and_then(|g| g.clone())
    }

    #[must_use]
    pub fn storage_engine_handle(&self) -> Option<Arc<StorageEngine>> {
        self.storage_engine
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(Arc::clone))
    }

    #[must_use]
    pub fn storage_diagnostics(&self) -> Option<StorageDiagnosticsSnapshot> {
        self.storage_engine_handle().map(|e| e.diagnostics())
    }

    pub fn start_ocr_engine(&self, cfg: OcrConfig, app_handle: Option<tauri::AppHandle>) {
        let Some(storage) = self.storage_engine_handle() else {
            return;
        };
        let engine = Arc::new(OcrEngineManager::start(
            cfg,
            self.paths.data_dir.clone(),
            storage,
            app_handle,
        ));
        if let Ok(mut guard) = self.ocr_engine.lock() {
            *guard = Some(engine);
        }
    }

    #[must_use]
    pub fn ocr_engine_handle(&self) -> Option<Arc<OcrEngineManager>> {
        self.ocr_engine
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(Arc::clone))
    }

    #[must_use]
    pub fn ocr_telemetry(&self) -> OcrTelemetrySnapshot {
        if let Some(engine) = self.ocr_engine_handle() {
            return engine.telemetry();
        }
        OcrTelemetrySnapshot {
            active: false,
            queue_depth: 0,
            processed_count: 0,
            empty_count: 0,
            failed_count: 0,
            secret_redacted_count: 0,
            snip_count: 0,
            last_ocr_ms: 0,
            last_language: None,
            last_error: None,
            available_languages: Vec::new(),
            config: OcrConfig::default(),
        }
    }

    pub fn update_ocr_config(
        &self,
        cfg: OcrConfig,
    ) -> crate::error::PanomResult<OcrTelemetrySnapshot> {
        if let Some(engine) = self.ocr_engine_handle() {
            return engine.update_config(cfg);
        }
        Err(crate::error::PanomError::Window(
            "OcrEngineManager başlatılmadı".to_owned(),
        ))
    }

    pub fn stop_ocr_engine(&self) {
        if let Some(engine) = self.ocr_engine_handle() {
            engine.stop();
        }
    }

    pub fn start_clipboard_monitor(
        &self,
        cfg: ClipboardMonitorConfig,
        app_handle: Option<tauri::AppHandle>,
    ) {
        let Some(storage) = self.storage_engine_handle() else {
            return;
        };
        let ocr = self.ocr_engine_handle();
        let engine = Arc::new(ClipboardMonitorEngine::start(
            cfg,
            self.paths.data_dir.clone(),
            storage,
            app_handle,
            ocr,
        ));
        if let Ok(mut guard) = self.clipboard_monitor.lock() {
            *guard = Some(engine);
        }
    }

    #[must_use]
    pub fn clipboard_monitor_handle(&self) -> Option<Arc<ClipboardMonitorEngine>> {
        self.clipboard_monitor
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(Arc::clone))
    }

    #[must_use]
    pub fn clipboard_monitor_telemetry(&self) -> ClipboardMonitorTelemetrySnapshot {
        if let Some(engine) = self.clipboard_monitor_handle() {
            return engine.telemetry();
        }
        ClipboardMonitorTelemetrySnapshot {
            active: false,
            paused: false,
            pause_remaining_secs: None,
            captured_count: 0,
            deduped_count: 0,
            skipped_privacy_marker_count: 0,
            skipped_process_count: 0,
            skipped_oversize_count: 0,
            secret_masked_count: 0,
            secret_zero_trace_count: 0,
            image_captured_count: 0,
            files_captured_count: 0,
            dropped_busy_count: 0,
            flood_throttled_count: 0,
            last_capture_us: 0,
            last_captured_type: None,
            last_source_app: None,
            config: ClipboardMonitorConfig::default(),
        }
    }

    pub fn update_clipboard_monitor_config(
        &self,
        cfg: ClipboardMonitorConfig,
    ) -> crate::error::PanomResult<ClipboardMonitorTelemetrySnapshot> {
        if let Some(engine) = self.clipboard_monitor_handle() {
            return engine.update_config(cfg);
        }
        Err(crate::error::PanomError::Window(
            "ClipboardMonitorEngine başlatılmadı".to_owned(),
        ))
    }

    pub fn stop_clipboard_monitor(&self) {
        if let Some(engine) = self.clipboard_monitor_handle() {
            engine.stop();
        }
    }

    pub fn start_context_engine(&self) {
        let Some(storage) = self.storage_engine_handle() else {
            return;
        };
        let engine = Arc::new(ContextEngine::start(
            &self.paths.data_dir,
            storage,
            Arc::clone(&self.totp_config),
        ));
        if let Ok(mut guard) = self.context_engine.lock() {
            *guard = Some(engine);
        }
    }

    #[must_use]
    pub fn context_engine_handle(&self) -> Option<Arc<ContextEngine>> {
        self.context_engine
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(Arc::clone))
    }

    pub fn set_last_context_state(
        &self,
        snapshot: ContextSnapshot,
        top_rec: Option<(String, String)>,
        target_hwnd: isize,
        evaluated_at_ms: i64,
    ) {
        if let Ok(mut guard) = self.last_context_state.lock() {
            *guard = Some(LastContextState {
                snapshot,
                top_rec,
                target_hwnd,
                evaluated_at_ms,
            });
        }
    }

    pub fn clear_last_context_state(&self) {
        if let Ok(mut guard) = self.last_context_state.lock() {
            *guard = None;
        }
    }

    #[must_use]
    pub fn last_context_snapshot(&self) -> Option<ContextSnapshot> {
        self.last_context_state
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|s| s.snapshot.clone()))
    }

    #[must_use]
    pub fn last_context_state_if_fresh(
        &self,
        current_target_hwnd: isize,
        now_ms: i64,
    ) -> Option<LastContextState> {
        self.last_context_state.lock().ok().and_then(|g| {
            let saved = g.as_ref()?;
            let fresh = now_ms.saturating_sub(saved.evaluated_at_ms) <= 60_000;
            let same_hwnd = saved.target_hwnd == 0
                || current_target_hwnd == 0
                || saved.target_hwnd == current_target_hwnd;
            (fresh && same_hwnd).then(|| saved.clone())
        })
    }

    pub fn set_tray_handle(&self, tray: tauri::tray::TrayIcon<tauri::Wry>) {
        if let Ok(mut guard) = self.tray_handle.lock() {
            *guard = Some(tray);
        }
    }

    #[must_use]
    pub fn tray_handle(&self) -> Option<tauri::tray::TrayIcon<tauri::Wry>> {
        self.tray_handle.lock().ok().and_then(|g| g.clone())
    }

    pub fn set_tray_pause_item(&self, item: tauri::menu::MenuItem<tauri::Wry>) {
        if let Ok(mut guard) = self.tray_pause_item.lock() {
            *guard = Some(item);
        }
    }

    pub fn sync_tray_pause_label(&self, paused: bool) {
        if let Ok(guard) = self.tray_pause_item.lock()
            && let Some(ref item) = *guard
        {
            let locale = self.ui_locale();
            let key = if paused { "clip_resume" } else { "clip_pause" };
            let _ = item.set_text(crate::tray_mgr::tray_tr(&locale, key));
        }
    }

    #[must_use]
    pub fn totp_config(&self) -> TotpConfig {
        self.totp_config
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn update_totp_config(&self, cfg: TotpConfig) -> crate::error::PanomResult<TotpConfig> {
        let clean = cfg.sanitized();
        clean.save_atomic(&self.paths.data_dir.join(TOTP_CONFIG_FILENAME))?;
        if let Ok(mut guard) = self.totp_config.lock() {
            *guard = clean.clone();
        }
        Ok(clean)
    }

    pub fn record_trigger_anchor(&self, x: i32, y: i32, decision: Option<&DetectionDecision>) {
        if let Ok(mut c) = self.last_cursor_anchor.lock() {
            *c = (x, y);
        }
        if let Some(d) = decision
            && let Ok(mut guard) = self.last_detection_decision.lock()
        {
            *guard = Some(d.clone());
        }
    }

    #[must_use]
    pub fn current_popup_anchor(&self) -> (AnchorSource, isize) {
        let (cx, cy) = self.last_cursor_anchor.lock().map_or((0, 0), |g| *g);
        let d = self.last_detection_decision();
        let target_hwnd = d.as_ref().map_or(0, |dec| dec.target_hwnd);
        let anchor = AnchorSource {
            caret_rect: d.as_ref().and_then(|dec| dec.caret_rect),
            element_rect: d.as_ref().and_then(|dec| dec.element_rect),
            cursor_x: d.as_ref().map_or(
                cx,
                |dec| {
                    if dec.x != 0 || dec.y != 0 { dec.x } else { cx }
                },
            ),
            cursor_y: d.as_ref().map_or(
                cy,
                |dec| {
                    if dec.x != 0 || dec.y != 0 { dec.y } else { cy }
                },
            ),
        };
        (anchor, target_hwnd)
    }

    pub fn start_detection_engine(&self, cfg: DetectionConfig) {
        let engine = Arc::new(DetectionEngine::start(
            cfg,
            self.paths.data_dir.clone(),
            Arc::clone(&self.detection_history),
        ));
        if let Ok(mut guard) = self.detection_engine.lock() {
            *guard = Some(engine);
        }
    }

    #[must_use]
    pub fn detection_engine_handle(&self) -> Option<Arc<DetectionEngine>> {
        self.detection_engine
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(Arc::clone))
    }

    pub fn update_detection_config(&self, cfg: DetectionConfig) -> crate::error::PanomResult<()> {
        if let Some(engine) = self.detection_engine_handle() {
            let _ = engine.update_config(cfg)?;
        }
        Ok(())
    }

    pub fn reset_detection_telemetry(&self) {
        if let Some(engine) = self.detection_engine_handle() {
            engine.reset_telemetry();
        }
    }

    #[must_use]
    pub fn detection_telemetry(&self) -> DetectionTelemetrySnapshot {
        if let Some(engine) = self.detection_engine_handle() {
            return engine.telemetry();
        }
        DetectionEngine::empty_telemetry(&self.detection_history)
    }

    pub fn schedule_detection_prefetch(&self, x: i32, y: i32) {
        if let Some(engine) = self.detection_engine_handle() {
            engine.schedule_prefetch(x, y);
        }
    }

    #[must_use]
    pub fn probe_for_trigger(
        &self,
        req: &crate::input::TriggerRequest,
    ) -> Option<DetectionDecision> {
        let res = self
            .detection_engine_handle()
            .map(|engine| engine.probe_for_trigger(req));
        if let Some(ref decision) = res
            && decision.accepted
            && let Ok(mut guard) = self.last_detection_decision.lock()
        {
            *guard = Some(decision.clone());
        }
        res
    }

    #[must_use]
    pub fn last_detection_decision(&self) -> Option<DetectionDecision> {
        self.last_detection_decision
            .lock()
            .ok()
            .and_then(|g| g.clone())
    }

    pub fn start_input_engine(&self, cfg: InputConfig, sink: Arc<dyn TriggerSink>) {
        let engine = InputEngine::start(
            cfg,
            self.paths.data_dir.clone(),
            Arc::clone(&self.input_history),
            sink,
        );
        if let Ok(mut guard) = self.input_engine.lock() {
            *guard = Some(engine);
        }
    }

    pub fn update_input_config(&self, cfg: InputConfig) -> crate::error::PanomResult<()> {
        if let Ok(guard) = self.input_engine.lock()
            && let Some(ref engine) = *guard
        {
            let _ = engine.update_config(cfg)?;
        }
        Ok(())
    }

    pub fn reset_input_telemetry(&self) {
        if let Ok(guard) = self.input_engine.lock()
            && let Some(ref engine) = *guard
        {
            engine.reset_telemetry();
        }
    }

    pub fn set_quick_actions_hotkey_enabled(&self, enabled: bool) {
        if let Ok(guard) = self.input_engine.lock()
            && let Some(ref engine) = *guard
        {
            engine.set_quick_actions_hotkey_enabled(enabled);
        }
    }

    pub fn disarm_input_release_guard(&self) {
        if let Ok(guard) = self.input_engine.lock()
            && let Some(ref engine) = *guard
        {
            engine.disarm_release_guard();
        }
    }

    #[must_use]
    pub fn input_telemetry(&self) -> InputTelemetrySnapshot {
        if let Ok(guard) = self.input_engine.lock()
            && let Some(ref engine) = *guard
        {
            return engine.telemetry();
        }
        InputEngine::empty_telemetry(&self.input_history)
    }

    #[must_use]
    pub fn snippet_engine_handle(&self) -> Arc<crate::snippets::SnippetEngine> {
        Arc::clone(&self.snippet_engine)
    }

    #[must_use]
    pub fn sync_manager_handle(&self) -> Arc<crate::sync::SyncManager> {
        Arc::clone(&self.sync_manager)
    }

    #[must_use]
    pub fn is_input_blacklisted(&self, process_name: &str) -> bool {
        if let Ok(guard) = self.input_engine.lock()
            && let Some(ref engine) = *guard
        {
            return engine.is_blacklisted(process_name);
        }
        false
    }

    /// Freezes cold-boot latency once `setup()` completes so diagnostics never conflate it with uptime.
    pub fn freeze_boot_ms(&self) {
        let elapsed = u64::try_from(self.boot_instant.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.boot_duration_ms.store(elapsed, Ordering::Relaxed);
    }

    #[must_use]
    pub fn boot_ms(&self) -> u64 {
        self.boot_duration_ms.load(Ordering::Relaxed)
    }

    pub fn mark_popup_hidden_now(&self) {
        let gen_id = self.popup_generation.fetch_add(1, Ordering::Relaxed) + 1;
        if let Ok(mut guard) = self.popup_hidden.lock() {
            *guard = Some(PopupHiddenMark {
                hidden_at: Instant::now(),
                generation: gen_id,
            });
        }
    }

    pub fn clear_popup_hidden_mark(&self) {
        self.popup_generation.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut guard) = self.popup_hidden.lock() {
            *guard = None;
        }
    }

    /// Returns the hidden generation if the popup has exceeded `idle_limit_secs` without reopening.
    #[must_use]
    pub fn expired_popup_generation(&self, idle_limit_secs: u64) -> Option<u64> {
        let guard = self.popup_hidden.lock().ok()?;
        let mark = (*guard)?;
        if mark.hidden_at.elapsed().as_secs() >= idle_limit_secs {
            Some(mark.generation)
        } else {
            None
        }
    }

    /// Atomically verifies the generation did not advance before destroying the popup window.
    #[must_use]
    pub fn try_claim_idle_destroy(&self, expected_generation: u64) -> bool {
        let Ok(mut guard) = self.popup_hidden.lock() else {
            return false;
        };
        let Some(mark) = *guard else {
            return false;
        };
        if mark.generation == expected_generation
            && self.popup_generation.load(Ordering::Acquire) == expected_generation
        {
            *guard = None;
            true
        } else {
            false
        }
    }

    #[must_use]
    pub fn diagnostics(&self, open_windows: Vec<String>) -> DiagnosticsSnapshot {
        DiagnosticsSnapshot {
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            phase: "FAZ-00..13 (Giriş + UIA + Popup + TPM Hello/3+1 Kasa + Pano + OCR + Bağlam + Notlar/2FA + Dönüşüm + Otomasyon + Kısaltma + Android Sync)"
                .to_owned(),
            boot_ms: self.boot_duration_ms.load(Ordering::Relaxed),
            uptime_secs: self.boot_instant.elapsed().as_secs(),
            portable_mode: self.paths.portable_mode,
            safe_mode: self.safe_mode,
            root_dir: self.paths.root_dir.display().to_string(),
            data_dir: self.paths.data_dir.display().to_string(),
            logs_dir: self.paths.logs_dir.display().to_string(),
            webview2_dir: self.paths.webview2_dir.display().to_string(),
            open_windows,
            popup_idle_destroy_secs: POPUP_IDLE_DESTROY_SECS,
            dwm_backdrop_active: self.dwm_backdrop_active.load(Ordering::Acquire),
            storage_startup_error: self.storage_startup_error(),
        }
    }

    #[must_use]
    pub fn totp_config_snapshot(&self) -> TotpConfig {
        self.totp_config
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    #[must_use]
    pub fn transforms_config(&self) -> TransformsConfig {
        self.transforms_config
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn update_transforms_config(
        &self,
        cfg: TransformsConfig,
    ) -> crate::error::PanomResult<TransformsConfig> {
        let validated = cfg.validated();
        validated.save_to_dir(&self.paths.data_dir)?;
        if let Ok(mut guard) = self.transforms_config.lock() {
            *guard = validated.clone();
        }
        Ok(validated)
    }

    #[must_use]
    pub fn transforms_state_snapshot(&self) -> TransformsStateSnapshot {
        TransformsStateSnapshot {
            config: self.transforms_config(),
            transforms_applied_count: self
                .transforms_telemetry
                .transforms_applied_count
                .load(Ordering::Relaxed),
            templates_resolved_count: self
                .transforms_telemetry
                .templates_resolved_count
                .load(Ordering::Relaxed),
            in_place_rewrites_count: self
                .transforms_telemetry
                .in_place_rewrites_count
                .load(Ordering::Relaxed),
            undo_restores_count: self
                .transforms_telemetry
                .undo_restores_count
                .load(Ordering::Relaxed),
            quick_captures_count: self
                .transforms_telemetry
                .quick_captures_count
                .load(Ordering::Relaxed),
            transforms: list_transforms(),
            pipelines: list_pipelines(),
            quick_actions: list_quick_actions(),
        }
    }

    #[must_use]
    pub fn security_config(&self) -> SecurityConfig {
        self.security_config
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn update_security_config(
        &self,
        cfg: SecurityConfig,
    ) -> crate::error::PanomResult<SecurityConfig> {
        let validated = cfg.validated();
        validated.save_to_dir(&self.paths.data_dir)?;
        if let Ok(mut guard) = self.security_config.lock() {
            *guard = validated.clone();
        }
        Ok(validated)
    }

    fn window_sensitive_bit(label: &str) -> u8 {
        match label {
            crate::windows_mgr::LABEL_MANAGER => 0b010,
            crate::windows_mgr::LABEL_QUEUE_HUD => 0b100,
            crate::windows_mgr::LABEL_SNIPPET_PICKER => 0b1000,
            _ => 0b001,
        }
    }

    pub fn set_window_sensitive(&self, label: &str, sensitive: bool) {
        let bit = Self::window_sensitive_bit(label);
        if sensitive {
            self.sensitive_windows_mask.fetch_or(bit, Ordering::AcqRel);
        } else {
            self.sensitive_windows_mask.fetch_and(!bit, Ordering::AcqRel);
        }
    }

    pub fn clear_window_sensitive(&self, label: &str) {
        let bit = Self::window_sensitive_bit(label);
        self.sensitive_windows_mask.fetch_and(!bit, Ordering::AcqRel);
    }

    #[must_use]
    pub fn any_window_sensitive(&self) -> bool {
        self.sensitive_windows_mask.load(Ordering::Acquire) != 0
    }

    pub fn record_hello_verified(&self) {
        if let Ok(mut guard) = self.last_hello_verified_at.lock() {
            *guard = Some(Instant::now());
        }
    }

    pub fn clear_hello_verified(&self) {
        if let Ok(mut guard) = self.last_hello_verified_at.lock() {
            *guard = None;
        }
    }

    pub fn clear_last_detection_decision(&self) {
        if let Ok(mut guard) = self.last_detection_decision.lock() {
            *guard = None;
        }
    }

    #[must_use]
    pub fn last_hello_verified_age_secs(&self) -> Option<u64> {
        self.last_hello_verified_at
            .lock()
            .ok()
            .and_then(|g| g.map(|at| at.elapsed().as_secs()))
    }

    #[must_use]
    pub fn cached_hello_hardware(
        &self,
        force_refresh: bool,
    ) -> crate::storage::hello_crypto::HelloHardwareInfo {
        if !force_refresh
            && let Ok(guard) = self.hello_hw_cache.lock()
            && let Some((ref info, at)) = *guard
            && at.elapsed().as_secs() < 15
        {
            return info.clone();
        }
        let fresh = probe_hello_hardware();
        if let Ok(mut guard) = self.hello_hw_cache.lock() {
            *guard = Some((fresh.clone(), Instant::now()));
        }
        fresh
    }

    /// Evaluates screen-capture shield status without scanning processes unless `AutoMeeting` is selected.
    #[must_use]
    pub fn compute_effective_shield(&self, has_sensitive_visible: bool) -> (bool, Vec<String>) {
        let cfg = self.security_config();
        let vault_unlocked = self
            .storage_engine_handle()
            .is_some_and(|e| e.diagnostics().vault_unlocked);
        let meetings = if cfg.shield_mode == ShieldMode::AutoMeeting {
            detect_running_meeting_apps()
        } else {
            Vec::new()
        };
        let enabled = should_enable_window_shield(
            cfg.shield_mode,
            vault_unlocked,
            has_sensitive_visible,
            !meetings.is_empty(),
        );
        (enabled, meetings)
    }

    #[must_use]
    pub fn security_state_snapshot(&self, has_sensitive_visible: bool) -> SecurityStateSnapshot {
        self.security_state_snapshot_with_meetings(has_sensitive_visible, None)
    }

    #[must_use]
    pub fn security_state_snapshot_with_meetings(
        &self,
        has_sensitive_visible: bool,
        cached_meetings: Option<Vec<String>>,
    ) -> SecurityStateSnapshot {
        let mut cfg = self.security_config();
        let engine = self.storage_engine_handle();
        let vault_unlocked = engine
            .as_ref()
            .is_some_and(|e| e.diagnostics().vault_unlocked);
        let hello_configured_backing = engine
            .as_ref()
            .and_then(|e| e.windows_hello_backing());
        let hello_ui_policy_enforced = engine
            .as_ref()
            .is_some_and(|e| e.windows_hello_ui_policy_enforced());
        cfg.hello_enabled = hello_configured_backing.is_some();

        let active_meeting_apps = if cfg.shield_mode == ShieldMode::AutoMeeting {
            cached_meetings.unwrap_or_else(detect_running_meeting_apps)
        } else {
            Vec::new()
        };
        let shield_effective_active = should_enable_window_shield(
            cfg.shield_mode,
            vault_unlocked,
            has_sensitive_visible,
            !active_meeting_apps.is_empty(),
        );
        self.shield_effective_active
            .store(shield_effective_active, Ordering::Release);

        let raw_counts = engine.as_ref().map_or(
            VaultProtectionCounts {
                locked_folders: 0,
                locked_notes: 0,
                locked_blocks: 0,
                locked_clips: 0,
            },
            |e| e.vault_protection_counts(),
        );
        let protection_counts = if cfg.hide_locked_counts_when_locked && !vault_unlocked {
            VaultProtectionCounts {
                locked_folders: 0,
                locked_notes: 0,
                locked_blocks: 0,
                locked_clips: 0,
            }
        } else {
            raw_counts
        };

        let (hotkey_privacy_blur_registered, hotkey_panic_lock_registered) = self
            .input_engine
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(super::input::InputEngine::telemetry))
            .map_or((false, false), |t| {
                (
                    t.hotkey_privacy_blur_registered,
                    t.hotkey_panic_lock_registered,
                )
            });

        SecurityStateSnapshot {
            config: cfg,
            privacy_blur_active: self.privacy_blur.is_active(),
            shield_effective_active,
            shield_os_applied_ok: self.shield_os_applied_ok.load(Ordering::Acquire),
            monitor_fallback_used: crate::win32_backdrop::any_window_using_monitor_fallback(),
            windows_build: crate::win32_backdrop::windows_os_build_number(),
            active_meeting_apps,
            system_idle_secs: system_idle_duration().map_or(0, |d| d.as_secs()),
            hello_hardware: self.cached_hello_hardware(false),
            hello_configured_backing,
            hello_ui_policy_enforced,
            hotkey_privacy_blur_registered,
            hotkey_panic_lock_registered,
            last_hello_verified_age_secs: self.last_hello_verified_age_secs(),
            protection_counts,
        }
    }

    #[must_use]
    pub fn ui_locale(&self) -> String {
        self.ui_locale
            .read()
            .map_or_else(|_| "en".to_owned(), |g| g.clone())
    }

    pub fn set_ui_locale(&self, locale: &str) {
        let trimmed = locale.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Ok(mut guard) = self.ui_locale.write() {
            trimmed.clone_into(&mut guard);
        }
    }

    pub fn set_pending_studio_tab(&self, tab: &str) {
        if let Ok(mut guard) = self.pending_studio_tab.lock() {
            *guard = Some(tab.to_owned());
        }
    }

    #[must_use]
    pub fn take_pending_studio_tab(&self) -> Option<String> {
        self.pending_studio_tab
            .lock()
            .ok()
            .and_then(|mut guard| guard.take())
    }

    pub fn set_pending_studio_note_id(&self, note_id: &str) {
        if let Ok(mut guard) = self.pending_studio_note_id.lock() {
            *guard = Some(note_id.to_owned());
        }
    }

    #[must_use]
    pub fn take_pending_studio_note_id(&self) -> Option<String> {
        self.pending_studio_note_id
            .lock()
            .ok()
            .and_then(|mut guard| guard.take())
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticsSnapshot {
    pub app_version: String,
    pub phase: String,
    pub boot_ms: u64,
    pub uptime_secs: u64,
    pub portable_mode: bool,
    pub safe_mode: bool,
    pub root_dir: String,
    pub data_dir: String,
    pub logs_dir: String,
    pub webview2_dir: String,
    pub open_windows: Vec<String>,
    pub popup_idle_destroy_secs: u64,
    pub dwm_backdrop_active: bool,
    pub storage_startup_error: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn race_free_generation_prevents_stale_popup_destroy() {
        let tmp = std::env::temp_dir().join(format!("panom_state_test_{}", std::process::id()));
        let paths = AppPaths::from_root(tmp.clone(), false).expect("init temp paths");
        let state = AppState::new(paths, true);

        state.mark_popup_hidden_now();
        let gen_id = state
            .expired_popup_generation(0)
            .expect("must expire at 0s limit");

        // Simulates user reopening popup right before reaper attempts destroy
        state.clear_popup_hidden_mark();
        assert!(!state.try_claim_idle_destroy(gen_id));

        // Fresh hide succeeds once
        state.mark_popup_hidden_now();
        let gen_2 = state
            .expired_popup_generation(0)
            .expect("must expire second time");
        assert!(state.try_claim_idle_destroy(gen_2));
        assert!(!state.try_claim_idle_destroy(gen_2));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn last_context_state_freshness_enforces_hwnd_and_60s_window() {
        let tmp = std::env::temp_dir().join(format!("panom_ctx_fresh_{}", std::process::id()));
        let paths = AppPaths::from_root(tmp.clone(), false).expect("init temp paths");
        let state = AppState::new(paths, true);

        let snap = ContextSnapshot {
            domain: Some("garantibbva.com.tr".to_owned()),
            ..ContextSnapshot::default()
        };
        let base_ms = 1_800_000_000_000_i64;
        state.set_last_context_state(
            snap,
            Some(("clipboard".to_owned(), "clip-1".to_owned())),
            101,
            base_ms,
        );

        assert!(state.last_context_state_if_fresh(101, base_ms + 30_000).is_some());
        assert!(state.last_context_state_if_fresh(0, base_ms + 60_000).is_some());
        assert!(state.last_context_state_if_fresh(202, base_ms + 1_000).is_none());
        assert!(state.last_context_state_if_fresh(101, base_ms + 60_001).is_none());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn f10_v154_per_window_sensitive_bitmask_union() {
        let tmp = std::env::temp_dir().join(format!("panom_mask_test_{}", std::process::id()));
        let paths = AppPaths::from_root(tmp.clone(), false).expect("init temp paths");
        let state = AppState::new(paths, true);

        assert!(!state.any_window_sensitive());
        state.set_window_sensitive(crate::windows_mgr::LABEL_POPUP, true);
        assert!(state.any_window_sensitive());

        // Clearing an unrelated window does not clobber popup sensitivity
        state.set_window_sensitive(crate::windows_mgr::LABEL_MANAGER, false);
        assert!(state.any_window_sensitive());

        // Clearing popup returns union to false
        state.clear_window_sensitive(crate::windows_mgr::LABEL_POPUP);
        assert!(!state.any_window_sensitive());

        // Both windows visible simultaneously require both cleared before false
        state.set_window_sensitive(crate::windows_mgr::LABEL_POPUP, true);
        state.set_window_sensitive(crate::windows_mgr::LABEL_MANAGER, true);
        state.clear_window_sensitive(crate::windows_mgr::LABEL_POPUP);
        assert!(state.any_window_sensitive());

        let mut sec_cfg = state.security_config();
        sec_cfg.shield_mode = ShieldMode::WhenVaultOrSecret;
        let _ = state.update_security_config(sec_cfg);
        let snap = state.security_state_snapshot_with_meetings(
            state.any_window_sensitive(),
            Some(Vec::new()),
        );
        assert!(snap.shield_effective_active);

        state.clear_window_sensitive(crate::windows_mgr::LABEL_MANAGER);
        assert!(!state.any_window_sensitive());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn f10_v154_ram_session_stores_clear_cleanly_on_lock() {
        let tmp = std::env::temp_dir().join(format!("panom_ram_wipe_{}", std::process::id()));
        let paths = AppPaths::from_root(tmp.clone(), false).expect("init temp paths");
        let state = AppState::new(paths, true);

        state.quick_actions.update_text("SecretDraft!2026".to_owned());
        state
            .in_place_undo
            .save_with_meta("SecretOriginal!2026".to_owned(), 11, None, false, true);
        assert!(state.quick_actions.snapshot(&state.in_place_undo).active);
        assert!(state.in_place_undo.remaining_secs().is_some());
        state.sticky_session.start_or_advance(
            "note-1",
            "SecretTitle",
            Some("app.exe"),
            11,
            None,
            &["b1".to_owned()],
            1_800_000_000_000,
        );
        assert!(
            state
                .sticky_session
                .snapshot(11, Some("app.exe"), 1_800_000_000_100)
                .active
        );
        state.set_last_context_state(ContextSnapshot::default(), None, 11, 1_800_000_000_000);
        assert!(
            state
                .last_context_state_if_fresh(11, 1_800_000_000_100)
                .is_some()
        );

        state.sticky_session.clear();
        state.in_place_undo.clear();
        state.quick_actions.clear();
        state.clear_last_context_state();
        state.clear_hello_verified();
        state.clear_last_detection_decision();

        assert!(!state.quick_actions.snapshot(&state.in_place_undo).active);
        assert!(state.in_place_undo.remaining_secs().is_none());
        assert!(
            !state
                .sticky_session
                .snapshot(11, Some("app.exe"), 1_800_000_000_100)
                .active
        );
        assert!(
            state
                .last_context_state_if_fresh(11, 1_800_000_000_100)
                .is_none()
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn faz03_pending_studio_tab_and_persisted_ui_locale() {
        let tmp = std::env::temp_dir().join(format!("panom_faz03_state_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let paths = AppPaths::from_root(tmp.clone(), false).expect("init temp paths");
        let state = AppState::new(paths.clone(), true);

        assert_eq!(state.take_pending_studio_tab(), None);
        state.set_pending_studio_tab("settings");
        assert_eq!(
            state.take_pending_studio_tab().as_deref(),
            Some("settings")
        );
        assert_eq!(state.take_pending_studio_tab(), None);

        state.start_storage_engine().expect("start storage");
        if let Some(eng) = state.storage_engine_handle() {
            eng.set_ui_locale("ja").expect("persist ui_locale");
        }
        state.set_ui_locale("ja");
        assert_eq!(state.ui_locale(), "ja");
        if let Some(eng) = state.storage_engine_handle() {
            eng.shutdown();
        }

        // Re-opening StorageEngine in a fresh AppState hydrates the persisted tray locale
        let state2 = AppState::new(paths, true);
        state2.start_storage_engine().expect("restart storage");
        assert_eq!(state2.ui_locale(), "ja");
        if let Some(eng) = state2.storage_engine_handle() {
            eng.shutdown();
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn faz08_pending_studio_note_id_take_once() {
        let tmp = std::env::temp_dir().join(format!("panom_faz08_state_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let paths = AppPaths::from_root(tmp.clone(), false).expect("init temp paths");
        let state = AppState::new(paths, true);

        assert_eq!(state.take_pending_studio_note_id(), None);
        state.set_pending_studio_note_id("note-99");
        assert_eq!(
            state.take_pending_studio_note_id().as_deref(),
            Some("note-99")
        );
        assert_eq!(state.take_pending_studio_note_id(), None);

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
