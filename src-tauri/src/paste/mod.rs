pub mod clipboard_ops;
pub mod injector;

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use self::clipboard_ops::{
    capture_snapshot, clear_clipboard_if_seq_matches, has_any_clipboard_data,
    read_clipboard_text_full, restore_snapshot_if_seq_matches, write_clipboard_image_png,
    write_clipboard_text,
};
use self::injector::{
    PasteMethod, PasteSuffix, ensure_target_foreground, inject_shortcut_paste,
    inject_unicode_direct, is_hwnd_elevated, resolve_paste_method_with_rule,
};
use crate::detection::DetectionDecision;
use crate::error::{PanomError, PanomResult};

const PASTE_CONFIG_FILENAME: &str = "paste_config.json";
const MAX_RECENT_PASTES: usize = 10;
const MAX_SESSION_CLIPS: usize = 8;
const MAX_LIVE_CLIPBOARD_BYTES: usize = 10 * 1024 * 1024;

fn now_epoch_ms() -> u64 {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
    )
    .unwrap_or(0)
}

#[must_use]
pub fn effective_restore_delay_ms(
    base_ms: u32,
    char_count: usize,
    target_process: Option<&str>,
) -> u32 {
    let mut target_floor = base_ms;
    if let Some(proc_name) = target_process {
        let lower = proc_name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "chrome.exe"
                | "msedge.exe"
                | "firefox.exe"
                | "code.exe"
                | "slack.exe"
                | "teams.exe"
                | "ms-teams.exe"
                | "discord.exe"
                | "notion.exe"
                | "winword.exe"
                | "excel.exe"
                | "powerpnt.exe"
                | "windowsterminal.exe"
        ) {
            target_floor = target_floor.max(220);
        }
    }
    if char_count > 4096 {
        target_floor = target_floor.saturating_add(80);
    }
    target_floor.clamp(100, 600)
}

#[must_use]
pub const fn should_passthrough_live_rich(
    req: &PasteCommandInput,
    plain_mode: bool,
    effective_sensitive: bool,
) -> bool {
    req.use_live_clipboard
        && req.text.is_empty()
        && req.session_item_id.is_none()
        && !plain_mode
        && !effective_sensitive
}

fn default_true() -> bool {
    true
}
fn default_restore_delay_ms() -> u32 {
    140
}
fn default_secret_clear_secs() -> u32 {
    30
}
fn default_unicode_max_chars() -> u32 {
    16
}
fn default_max_snapshot_mb() -> u32 {
    12
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasteConfig {
    #[serde(default = "default_true")]
    pub restore_previous_clipboard: bool,
    #[serde(default = "default_restore_delay_ms")]
    pub restore_delay_ms: u32,
    #[serde(default = "default_secret_clear_secs")]
    pub secret_clear_secs: u32,
    #[serde(default = "default_true")]
    pub prefer_unicode_short: bool,
    #[serde(default = "default_unicode_max_chars")]
    pub unicode_max_chars: u32,
    #[serde(default = "default_max_snapshot_mb")]
    pub max_snapshot_mb: u32,
    #[serde(default = "default_true")]
    pub prefer_plain_text: bool,
}

impl Default for PasteConfig {
    fn default() -> Self {
        Self {
            restore_previous_clipboard: true,
            restore_delay_ms: default_restore_delay_ms(),
            secret_clear_secs: default_secret_clear_secs(),
            prefer_unicode_short: true,
            unicode_max_chars: default_unicode_max_chars(),
            max_snapshot_mb: default_max_snapshot_mb(),
            prefer_plain_text: true,
        }
    }
}

impl PasteConfig {
    #[must_use]
    pub fn validated(self) -> Self {
        Self {
            restore_previous_clipboard: self.restore_previous_clipboard,
            restore_delay_ms: self.restore_delay_ms.clamp(100, 600),
            secret_clear_secs: self.secret_clear_secs.clamp(5, 120),
            prefer_unicode_short: self.prefer_unicode_short,
            unicode_max_chars: self.unicode_max_chars.clamp(0, 64),
            max_snapshot_mb: self.max_snapshot_mb.clamp(1, 32),
            prefer_plain_text: self.prefer_plain_text,
        }
    }

    #[must_use]
    pub fn load_from_dir(data_dir: &Path) -> Self {
        let path = data_dir.join(PASTE_CONFIG_FILENAME);
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        match serde_json::from_str::<Self>(&raw) {
            Ok(parsed) => parsed.validated(),
            Err(err) => {
                tracing::warn!(error = %err, path = %path.display(), "Corrupt paste_config.json; falling back to defaults");
                Self::default()
            }
        }
    }

    pub fn save_to_dir(&self, data_dir: &Path) -> PanomResult<()> {
        fs::create_dir_all(data_dir)?;
        let target = data_dir.join(PASTE_CONFIG_FILENAME);
        let tmp = data_dir.join(format!("{PASTE_CONFIG_FILENAME}.tmp"));
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| PanomError::Config(format!("PasteConfig JSON hatası: {e}")))?;
        fs::write(&tmp, json)?;
        if fs::rename(&tmp, &target).is_err() {
            if target.exists() {
                let _ = fs::remove_file(&target);
            }
            fs::rename(&tmp, &target)?;
        }
        Ok(())
    }
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasteCommandInput {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub use_live_clipboard: bool,
    #[serde(default)]
    pub session_item_id: Option<u64>,
    #[serde(default)]
    pub storage_item_id: Option<String>,
    #[serde(default)]
    pub note_id: Option<String>,
    #[serde(default)]
    pub is_sensitive: bool,
    #[serde(default)]
    pub suffix: Option<PasteSuffix>,
    #[serde(default)]
    pub plain_text_only: Option<bool>,
    #[serde(default)]
    pub secret_wipe_override_secs: Option<u32>,
    #[serde(default)]
    pub template_inputs: Option<std::collections::HashMap<String, String>>,
    #[serde(default)]
    pub restore_clipboard_override: Option<bool>,
    #[serde(default)]
    pub force_clipboard_paste: Option<bool>,
    #[serde(default)]
    pub skip_template_resolution: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionClipItem {
    pub id: u64,
    pub preview: String,
    pub char_count: usize,
    pub is_sensitive: bool,
    pub created_at_ms: u64,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PasteOutcome {
    pub success: bool,
    pub method: PasteMethod,
    pub suffix: PasteSuffix,
    pub char_count: usize,
    pub latency_us: u64,
    pub restore_scheduled: bool,
    pub secret_wipe_secs: Option<u32>,
    pub snapshot_truncated: bool,
    pub uipi_manual_copy: bool,
    pub target_process: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PasteTelemetrySnapshot {
    pub total_pastes: u64,
    pub unicode_direct_count: u64,
    pub clipboard_paste_count: u64,
    pub uipi_fallback_count: u64,
    pub restored_count: u64,
    pub secret_wipe_scheduled_count: u64,
    pub secret_wipe_completed_count: u64,
    pub pending_secret_wipe_secs: Option<u32>,
    pub pending_secret_wipe_until_ms: Option<u64>,
    pub last_latency_us: u64,
    pub recent_pastes: Vec<PasteOutcome>,
    pub session_items: Vec<SessionClipItem>,
    pub config: PasteConfig,
}

pub struct LastPasteDescriptor {
    pub storage_item_id: Option<String>,
    pub note_id: Option<String>,
    pub is_sensitive: bool,
    pub plain_text_only: bool,
    pub text: Option<Zeroizing<String>>,
    pub raw_template_text: Option<Zeroizing<String>>,
    pub template_inputs: Option<std::collections::HashMap<String, Zeroizing<String>>>,
}

impl Clone for LastPasteDescriptor {
    fn clone(&self) -> Self {
        Self {
            storage_item_id: self.storage_item_id.clone(),
            note_id: self.note_id.clone(),
            is_sensitive: self.is_sensitive,
            plain_text_only: self.plain_text_only,
            text: self.text.clone(),
            raw_template_text: self.raw_template_text.clone(),
            template_inputs: self.template_inputs.clone(),
        }
    }
}

impl Drop for LastPasteDescriptor {
    fn drop(&mut self) {
        if let Some(ref mut id) = self.storage_item_id {
            id.zeroize();
        }
        if let Some(ref mut nid) = self.note_id {
            nid.zeroize();
        }
        if let Some(ref mut inputs) = self.template_inputs {
            for v in inputs.values_mut() {
                v.zeroize();
            }
            inputs.clear();
        }
    }
}

#[derive(Default)]
pub struct PasteHistoryStore {
    total_pastes: AtomicU64,
    unicode_direct_count: AtomicU64,
    clipboard_paste_count: AtomicU64,
    uipi_fallback_count: AtomicU64,
    restored_count: AtomicU64,
    secret_wipe_scheduled_count: AtomicU64,
    secret_wipe_completed_count: AtomicU64,
    last_latency_us: AtomicU64,
    pending_secret_wipe_until_ms: AtomicU64,
    next_session_clip_id: AtomicU64,
    recent: Mutex<VecDeque<PasteOutcome>>,
    session_clips: Mutex<VecDeque<(SessionClipItem, Zeroizing<String>)>>,
    last_paste: Mutex<Option<LastPasteDescriptor>>,
}

impl PasteHistoryStore {
    pub fn record_outcome(&self, outcome: &PasteOutcome) {
        self.total_pastes.fetch_add(1, Ordering::Relaxed);
        match outcome.method {
            PasteMethod::UnicodeDirect => {
                self.unicode_direct_count.fetch_add(1, Ordering::Relaxed);
            }
            PasteMethod::ClipboardCtrlV
            | PasteMethod::ClipboardCtrlShiftV
            | PasteMethod::ClipboardShiftInsert => {
                self.clipboard_paste_count.fetch_add(1, Ordering::Relaxed);
            }
            PasteMethod::ClipboardOnlyUipi => {
                self.uipi_fallback_count.fetch_add(1, Ordering::Relaxed);
            }
        }
        if let Some(secs) = outcome.secret_wipe_secs {
            self.secret_wipe_scheduled_count
                .fetch_add(1, Ordering::Relaxed);
            let until = now_epoch_ms().saturating_add(u64::from(secs).saturating_mul(1000));
            self.pending_secret_wipe_until_ms
                .store(until, Ordering::Release);
        }
        self.last_latency_us
            .store(outcome.latency_us, Ordering::Relaxed);

        if let Ok(mut guard) = self.recent.lock() {
            if guard.len() >= MAX_RECENT_PASTES {
                let _ = guard.pop_back();
            }
            guard.push_front(outcome.clone());
        }
    }

    pub fn record_session_clip(&self, text: &str, is_sensitive: bool) {
        if text.is_empty() {
            return;
        }
        let char_count = text.chars().count();
        let preview = if is_sensitive {
            format!("•••••••• ({char_count} kar.)")
        } else {
            let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let base = if collapsed.is_empty() {
                format!("({char_count} boşluk)")
            } else {
                collapsed
            };
            let mut short: String = base.chars().take(48).collect();
            if base.chars().count() > 48 {
                short.push('…');
            }
            short
        };
        let created_at_ms = now_epoch_ms();
        let id = self.next_session_clip_id.fetch_add(1, Ordering::Relaxed) + 1;
        let item = SessionClipItem {
            id,
            preview,
            char_count,
            is_sensitive,
            created_at_ms,
        };
        if let Ok(mut guard) = self.session_clips.lock() {
            guard.retain(|(_, existing)| existing.as_str() != text);
            if guard.len() >= MAX_SESSION_CLIPS {
                let _ = guard.pop_back();
            }
            guard.push_front((item, Zeroizing::new(text.to_owned())));
        }
    }

    pub fn clear_session_clips(&self) {
        if let Ok(mut guard) = self.session_clips.lock() {
            guard.clear();
        }
        self.clear_last_paste();
    }

    pub fn set_last_paste(&self, desc: LastPasteDescriptor) {
        if let Ok(mut guard) = self.last_paste.lock() {
            *guard = Some(desc);
        }
    }

    #[must_use]
    pub fn last_paste(&self) -> Option<LastPasteDescriptor> {
        self.last_paste.lock().ok().and_then(|g| g.clone())
    }

    pub fn clear_last_paste(&self) {
        if let Ok(mut guard) = self.last_paste.lock() {
            *guard = None;
        }
    }

    pub fn clear_recent(&self) {
        if let Ok(mut guard) = self.recent.lock() {
            guard.clear();
        }
        self.clear_last_paste();
    }

    #[must_use]
    pub fn find_session_clip(&self, id: u64) -> Option<(String, bool)> {
        self.session_clips.lock().ok().and_then(|guard| {
            guard
                .iter()
                .find(|(item, _)| item.id == id)
                .map(|(item, full)| ((**full).clone(), item.is_sensitive))
        })
    }

    #[must_use]
    pub fn session_items(&self) -> Vec<SessionClipItem> {
        self.session_clips
            .lock()
            .map(|guard| guard.iter().map(|(item, _)| item.clone()).collect())
            .unwrap_or_default()
    }

    pub fn record_restored(&self) {
        self.restored_count.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_secret_wiped(&self) {
        self.secret_wipe_completed_count
            .fetch_add(1, Ordering::Relaxed);
        self.pending_secret_wipe_until_ms
            .store(0, Ordering::Release);
    }

    pub fn clear_pending_secret_indicator(&self) {
        self.pending_secret_wipe_until_ms
            .store(0, Ordering::Release);
    }

    pub fn reset(&self) {
        self.total_pastes.store(0, Ordering::Relaxed);
        self.unicode_direct_count.store(0, Ordering::Relaxed);
        self.clipboard_paste_count.store(0, Ordering::Relaxed);
        self.uipi_fallback_count.store(0, Ordering::Relaxed);
        self.restored_count.store(0, Ordering::Relaxed);
        self.secret_wipe_scheduled_count.store(0, Ordering::Relaxed);
        self.secret_wipe_completed_count.store(0, Ordering::Relaxed);
        self.last_latency_us.store(0, Ordering::Relaxed);
        self.clear_pending_secret_indicator();
        if let Ok(mut guard) = self.recent.lock() {
            guard.clear();
        }
        if let Ok(mut guard) = self.session_clips.lock() {
            guard.clear();
        }
        self.clear_last_paste();
    }

    #[must_use]
    pub fn snapshot(&self, config: PasteConfig) -> PasteTelemetrySnapshot {
        let raw_until = self.pending_secret_wipe_until_ms.load(Ordering::Acquire);
        let now = now_epoch_ms();
        let (pending_secret_wipe_secs, pending_secret_wipe_until_ms) = if raw_until > now {
            let rem_ms = raw_until - now;
            let rem_secs = u32::try_from(rem_ms.div_ceil(1000)).unwrap_or(u32::MAX);
            (Some(rem_secs), Some(raw_until))
        } else {
            if raw_until != 0 {
                self.pending_secret_wipe_until_ms
                    .store(0, Ordering::Release);
            }
            (None, None)
        };
        let recent_pastes = self
            .recent
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default();
        let session_items = self.session_items();
        PasteTelemetrySnapshot {
            total_pastes: self.total_pastes.load(Ordering::Relaxed),
            unicode_direct_count: self.unicode_direct_count.load(Ordering::Relaxed),
            clipboard_paste_count: self.clipboard_paste_count.load(Ordering::Relaxed),
            uipi_fallback_count: self.uipi_fallback_count.load(Ordering::Relaxed),
            restored_count: self.restored_count.load(Ordering::Relaxed),
            secret_wipe_scheduled_count: self.secret_wipe_scheduled_count.load(Ordering::Relaxed),
            secret_wipe_completed_count: self.secret_wipe_completed_count.load(Ordering::Relaxed),
            pending_secret_wipe_secs,
            pending_secret_wipe_until_ms,
            last_latency_us: self.last_latency_us.load(Ordering::Relaxed),
            recent_pastes,
            session_items,
            config,
        }
    }
}

pub struct PasteEngine {
    config: Mutex<PasteConfig>,
    paste_mutex: Mutex<()>,
    data_dir: PathBuf,
    history: Arc<PasteHistoryStore>,
    restore_gen: Arc<AtomicU64>,
    secret_wipe_gen: Arc<AtomicU64>,
    system_runtime: Option<crate::storage::profiles::SystemRuntimeCache>,
}

impl PasteEngine {
    #[must_use]
    pub fn new(cfg: PasteConfig, data_dir: PathBuf, history: Arc<PasteHistoryStore>) -> Self {
        Self::new_with_runtime(cfg, data_dir, history, None)
    }

    #[must_use]
    pub fn new_with_runtime(
        cfg: PasteConfig,
        data_dir: PathBuf,
        history: Arc<PasteHistoryStore>,
        system_runtime: Option<crate::storage::profiles::SystemRuntimeCache>,
    ) -> Self {
        Self {
            config: Mutex::new(cfg.validated()),
            paste_mutex: Mutex::new(()),
            data_dir,
            history,
            restore_gen: Arc::new(AtomicU64::new(0)),
            secret_wipe_gen: Arc::new(AtomicU64::new(0)),
            system_runtime,
        }
    }

    fn rule_for(&self, target_proc: Option<&str>) -> Option<crate::storage::profiles::PasteRuleMethod> {
        self.system_runtime
            .as_ref()
            .map(|rt| rt.paste_method_for_process(target_proc))
    }

    #[must_use]
    pub fn telemetry(&self) -> PasteTelemetrySnapshot {
        let cfg = self.config.lock().map(|g| g.clone()).unwrap_or_default();
        self.history.snapshot(cfg)
    }

    #[must_use]
    pub fn session_items(&self) -> Vec<SessionClipItem> {
        self.history.session_items()
    }

    #[must_use]
    pub fn find_session_clip(&self, id: u64) -> Option<(String, bool)> {
        self.history.find_session_clip(id)
    }

    pub fn update_config(&self, cfg: PasteConfig) -> PanomResult<PasteConfig> {
        let clean = cfg.validated();
        clean.save_to_dir(&self.data_dir)?;
        if let Ok(mut guard) = self.config.lock() {
            *guard = clean.clone();
        }
        Ok(clean)
    }

    pub fn reset_telemetry(&self) {
        self.history.reset();
    }

    #[must_use]
    pub fn has_pending_secret_wipe(&self) -> bool {
        let until = self
            .history
            .pending_secret_wipe_until_ms
            .load(Ordering::Acquire);
        let now_u = now_epoch_ms();
        until > now_u
    }

    pub fn clear_session_clips(&self) {
        self.restore_gen.fetch_add(1, Ordering::AcqRel);
        self.secret_wipe_gen.fetch_add(1, Ordering::AcqRel);
        self.history.clear_session_clips();
        self.history.clear_pending_secret_indicator();
    }

    /// Immediately clears any Panom-managed or pending secret from the OS clipboard
    /// BEFORE bumping `secret_wipe_gen` (preventing orphaned plaintext secrets in clipboard on lock).
    pub fn wipe_pending_secret_and_clear_session(&self, monitor_has_pending: bool) -> bool {
        let cur_seq = clipboard_ops::current_sequence_number();
        let should_wipe = self.has_pending_secret_wipe()
            || monitor_has_pending
            || (cur_seq != 0 && clipboard_ops::is_internal_clipboard_seq(cur_seq));
        let mut wiped = false;
        if should_wipe {
            wiped = clear_clipboard_if_seq_matches(None).unwrap_or(false);
        }
        self.clear_session_clips();
        if wiped {
            self.history.record_secret_wiped();
        }
        wiped
    }

    pub fn clear_recent_history(&self) {
        self.history.clear_recent();
    }

    pub fn set_last_paste(&self, desc: LastPasteDescriptor) {
        self.history.set_last_paste(desc);
    }

    #[must_use]
    pub fn last_paste(&self) -> Option<LastPasteDescriptor> {
        self.history.last_paste()
    }

    pub fn clear_last_paste(&self) {
        self.history.clear_last_paste();
    }

    pub fn clear_clipboard_now(&self) -> PanomResult<bool> {
        self.restore_gen.fetch_add(1, Ordering::AcqRel);
        self.secret_wipe_gen.fetch_add(1, Ordering::AcqRel);
        let cleared = clear_clipboard_if_seq_matches(None).map_err(PanomError::Window)?;
        if cleared {
            self.history.record_secret_wiped();
        } else {
            self.history.clear_pending_secret_indicator();
        }
        Ok(cleared)
    }

    pub fn record_external_outcome(&self, outcome: &PasteOutcome) {
        self.history.record_outcome(outcome);
    }

    pub fn schedule_external_secret_wipe(&self, written_seq: u32, wipe_secs: u32) {
        let clamped_secs = wipe_secs.clamp(5, 120);
        let gen_id = self.secret_wipe_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let until = now_epoch_ms().saturating_add(u64::from(clamped_secs).saturating_mul(1000));
        self.history
            .pending_secret_wipe_until_ms
            .store(until, Ordering::Release);
        self.history
            .secret_wipe_scheduled_count
            .fetch_add(1, Ordering::Relaxed);
        let gen_ref = Arc::clone(&self.secret_wipe_gen);
        let hist_ref = Arc::clone(&self.history);
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(u64::from(clamped_secs))).await;
            if gen_ref.load(Ordering::Acquire) != gen_id {
                return;
            }
            let cleared = tauri::async_runtime::spawn_blocking(move || {
                clear_clipboard_if_seq_matches(Some(written_seq))
            })
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or(false);
            if cleared {
                hist_ref.record_secret_wiped();
                tracing::info!(
                    wipe_secs = clamped_secs,
                    seq = written_seq,
                    "FAZ-11 Sensitive automation payload auto-wiped"
                );
            } else {
                hist_ref.clear_pending_secret_indicator();
            }
        });
    }

    pub fn copy_sensitive_with_wipe(&self, text: &str, wipe_secs: u32) -> PanomResult<u32> {
        let clamped_secs = wipe_secs.clamp(5, 120);
        let written_seq = write_clipboard_text(text, true).map_err(PanomError::Window)?;
        let gen_id = self.secret_wipe_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let until = now_epoch_ms().saturating_add(u64::from(clamped_secs).saturating_mul(1000));
        self.history
            .pending_secret_wipe_until_ms
            .store(until, Ordering::Release);
        self.history
            .secret_wipe_scheduled_count
            .fetch_add(1, Ordering::Relaxed);
        let gen_ref = Arc::clone(&self.secret_wipe_gen);
        let hist_ref = Arc::clone(&self.history);
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(u64::from(clamped_secs))).await;
            if gen_ref.load(Ordering::Acquire) != gen_id {
                return;
            }
            let cleared = tauri::async_runtime::spawn_blocking(move || {
                clear_clipboard_if_seq_matches(Some(written_seq))
            })
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or(false);
            if cleared {
                hist_ref.record_secret_wiped();
                tracing::info!(
                    wipe_secs = clamped_secs,
                    seq = written_seq,
                    "FAZ-08 Copied secret auto-wiped"
                );
            } else {
                hist_ref.clear_pending_secret_indicator();
            }
        });
        Ok(clamped_secs)
    }

    /// Executes `execute_paste` with transient `Win+V` / cloud clipboard suppression for `PasteQueue` steps.
    pub fn execute_queue_paste(
        &self,
        req: &PasteCommandInput,
        target: Option<&DetectionDecision>,
    ) -> PanomResult<PasteOutcome> {
        self.execute_paste_inner(req, target, true)
    }

    /// Executes smart focus-safe text injection with quota-bounded clipboard snapshot,
    /// `Win+V` privacy exclusion, restore, and 30s secret clipboard destruction.
    pub fn execute_paste(
        &self,
        req: &PasteCommandInput,
        target: Option<&DetectionDecision>,
    ) -> PanomResult<PasteOutcome> {
        self.execute_paste_inner(req, target, false)
    }

    #[allow(clippy::too_many_lines)]
    fn execute_paste_inner(
        &self,
        req: &PasteCommandInput,
        target: Option<&DetectionDecision>,
        suppress_winv_history: bool,
    ) -> PanomResult<PasteOutcome> {
        let _paste_lock = self
            .paste_mutex
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let my_restore_gen = self.restore_gen.fetch_add(1, Ordering::AcqRel) + 1;

        let t0 = Instant::now();
        let cfg = self.config.lock().map(|g| g.clone()).unwrap_or_default();
        let suffix = req.suffix.unwrap_or(PasteSuffix::None);
        let target_hwnd = target.map_or(0, |d| d.target_hwnd);
        let target_proc = target.and_then(|d| d.process_name.clone());
        let target_ct = target.map_or(0, |d| d.control_type_id);
        let adapter_id = target.and_then(|d| d.adapter_id.as_deref());
        let plain_mode = req.plain_text_only.unwrap_or(cfg.prefer_plain_text);

        let (resolved_text, item_sensitive) = if !req.text.is_empty() {
            (req.text.clone(), false)
        } else if let Some(item_id) = req.session_item_id {
            self.history.find_session_clip(item_id).ok_or_else(|| {
                PanomError::Config("Seçili oturum panosu öğesi artık bellekte yok".to_owned())
            })?
        } else if req.use_live_clipboard {
            if !plain_mode && !req.is_sensitive && !target.is_some_and(|d| d.is_password_field) {
                (
                    read_clipboard_text_full(MAX_LIVE_CLIPBOARD_BYTES).unwrap_or_default(),
                    false,
                )
            } else {
                let live = read_clipboard_text_full(MAX_LIVE_CLIPBOARD_BYTES).ok_or_else(|| {
                    PanomError::Config(
                        "Canlı panoda 10 MB sınırı içinde yapıştırılabilir Unicode metin bulunamadı"
                            .to_owned(),
                    )
                })?;
                (live, false)
            }
        } else {
            return Err(PanomError::Config(
                "Yapıştırılacak metin boş olamaz".to_owned(),
            ));
        };

        let effective_sensitive =
            req.is_sensitive || item_sensitive || target.is_some_and(|d| d.is_password_field);

        let uipi_elevated = is_hwnd_elevated(target_hwnd);
        let focused = ensure_target_foreground(target_hwnd);
        let target_gone = target_hwnd != 0 && self::injector::resolve_root_hwnd(target_hwnd) == 0;

        // Live clipboard rich-passthrough when plain_text_only is disabled: preserve HTML/RTF/Image formats untouched.
        if should_passthrough_live_rich(req, plain_mode, effective_sensitive) {
            if !has_any_clipboard_data() {
                return Err(PanomError::Config(
                    "Canlı panoda yapıştırılabilir veri bulunamadı".to_owned(),
                ));
            }
            if !resolved_text.is_empty() {
                self.history.record_session_clip(&resolved_text, false);
            }
            let mut rich_method = resolve_paste_method_with_rule(
                self.rule_for(target_proc.as_deref()),
                target_proc.as_deref(),
                target_ct,
                adapter_id,
                "",
                uipi_elevated,
                false,
                0,
            );
            let mut uipi_manual_copy = false;
            let mut success = true;
            let mut message = "Canlı pano zengin biçimi korunarak doğrudan yapıştırıldı".to_owned();

            if rich_method == PasteMethod::ClipboardOnlyUipi {
                uipi_manual_copy = true;
                success = false;
                "Hedef Yönetici (UIPI) penceresi: Zengin pano korundu, Ctrl+V ile yapıştırın"
                    .clone_into(&mut message);
            } else if target_gone || (target_hwnd != 0 && !focused) {
                rich_method = PasteMethod::ClipboardOnlyUipi;
                uipi_manual_copy = true;
                success = false;
                "Hedef pencere odakta değil: Zengin pano korundu (Ctrl+V yapın)"
                    .clone_into(&mut message);
            } else if let Err(err) = inject_shortcut_paste(rich_method, suffix) {
                tracing::warn!(error = %err, ?rich_method, "Rich passthrough SendInput blocked");
                rich_method = PasteMethod::ClipboardOnlyUipi;
                uipi_manual_copy = true;
                success = false;
                "SendInput engellendi: Zengin pano korundu (Ctrl+V yapın)".clone_into(&mut message);
            }

            let outcome = PasteOutcome {
                success,
                method: rich_method,
                suffix,
                char_count: resolved_text.chars().count(),
                latency_us: u64::try_from(t0.elapsed().as_micros()).unwrap_or(0),
                restore_scheduled: false,
                secret_wipe_secs: None,
                snapshot_truncated: false,
                uipi_manual_copy,
                target_process: target_proc,
                message,
            };
            self.history.record_outcome(&outcome);
            return Ok(outcome);
        }

        let mut method = if req.force_clipboard_paste == Some(true) {
            resolve_paste_method_with_rule(
                self.rule_for(target_proc.as_deref()),
                target_proc.as_deref(),
                target_ct,
                adapter_id,
                &resolved_text,
                uipi_elevated,
                false,
                0,
            )
        } else {
            resolve_paste_method_with_rule(
                self.rule_for(target_proc.as_deref()),
                target_proc.as_deref(),
                target_ct,
                adapter_id,
                &resolved_text,
                uipi_elevated,
                cfg.prefer_unicode_short && plain_mode,
                usize::try_from(cfg.unicode_max_chars).unwrap_or(16),
            )
        };

        // Fast zero-clipboard path (skipped if target closed or focus lost)
        if !target_gone
            && focused
            && method == PasteMethod::UnicodeDirect
            && inject_unicode_direct(&resolved_text, suffix).is_ok()
        {
            if !effective_sensitive {
                self.history.record_session_clip(&resolved_text, false);
            }
            let outcome = PasteOutcome {
                success: true,
                method,
                suffix,
                char_count: resolved_text.chars().count(),
                latency_us: u64::try_from(t0.elapsed().as_micros()).unwrap_or(0),
                restore_scheduled: false,
                secret_wipe_secs: None,
                snapshot_truncated: false,
                uipi_manual_copy: false,
                target_process: target_proc,
                message: "Panoya dokunulmadan doğrudan Unicode enjeksiyonu tamamlandı".to_owned(),
            };
            self.history.record_outcome(&outcome);
            return Ok(outcome);
        }

        // Clipboard path: capture bounded snapshot first (unless sensitive skips overwrite or restore off)
        let max_bytes = usize::try_from(cfg.max_snapshot_mb)
            .unwrap_or(12)
            .saturating_mul(1024 * 1024);
        let restore_enabled = req
            .restore_clipboard_override
            .unwrap_or(cfg.restore_previous_clipboard);
        let saved_snapshot = if !effective_sensitive && restore_enabled {
            capture_snapshot(max_bytes).ok()
        } else {
            None
        };
        let snapshot_truncated = saved_snapshot
            .as_ref()
            .is_some_and(|s| s.truncated_oversize);

        let written_seq = if suppress_winv_history {
            clipboard_ops::write_automation_clipboard_text(&resolved_text, effective_sensitive)
        } else {
            write_clipboard_text(&resolved_text, effective_sensitive)
        }
        .map_err(PanomError::Window)?;

        if !effective_sensitive {
            self.secret_wipe_gen.fetch_add(1, Ordering::AcqRel);
            self.history.clear_pending_secret_indicator();
            self.history.record_session_clip(&resolved_text, false);
        }

        let eff_wipe_secs = req
            .secret_wipe_override_secs
            .map_or(cfg.secret_clear_secs, |s| s.clamp(5, 120));
        let mut uipi_manual_copy = false;
        let mut success = true;
        let mut message = if effective_sensitive {
            format!("Gizli metin yapıştırıldı (Win+V kapalı, {eff_wipe_secs} sn sonra pano silinecek)")
        } else {
            "Metin panoya alınıp yapıştırıldı".to_owned()
        };

        if method == PasteMethod::ClipboardOnlyUipi {
            uipi_manual_copy = true;
            success = false;
            "Hedef Yönetici (UIPI) penceresi: Metin panoya alındı, Ctrl+V ile yapıştırın"
                .clone_into(&mut message);
        } else if target_gone || (target_hwnd != 0 && !focused) {
            method = PasteMethod::ClipboardOnlyUipi;
            uipi_manual_copy = true;
            success = false;
            "Hedef pencere odakta değil: Metin panoya alındı (Ctrl+V ile yapıştırın)"
                .clone_into(&mut message);
        } else if let Err(err) = inject_shortcut_paste(method, suffix) {
            tracing::warn!(error = %err, ?method, "SendInput blocked; falling back to ClipboardOnlyUipi");
            method = PasteMethod::ClipboardOnlyUipi;
            uipi_manual_copy = true;
            success = false;
            "SendInput engellendi: Metin güvenli panoya alındı (Ctrl+V yapın)"
                .clone_into(&mut message);
        }

        let mut restore_scheduled = false;
        let mut secret_wipe_secs = None;

        if effective_sensitive {
            let wipe_secs = eff_wipe_secs;
            secret_wipe_secs = Some(wipe_secs);
            let gen_id = self.secret_wipe_gen.fetch_add(1, Ordering::AcqRel) + 1;
            let gen_ref = Arc::clone(&self.secret_wipe_gen);
            let hist_ref = Arc::clone(&self.history);
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_secs(u64::from(wipe_secs))).await;
                if gen_ref.load(Ordering::Acquire) != gen_id {
                    return;
                }
                let cleared = tauri::async_runtime::spawn_blocking(move || {
                    clear_clipboard_if_seq_matches(Some(written_seq))
                })
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or(false);
                if cleared {
                    hist_ref.record_secret_wiped();
                    tracing::info!(
                        wipe_secs,
                        seq = written_seq,
                        "FAZ-03 Sensitive clipboard auto-wiped"
                    );
                } else {
                    hist_ref.clear_pending_secret_indicator();
                }
            });
        } else if let Some(snapshot) = saved_snapshot
            && !uipi_manual_copy
        {
            restore_scheduled = true;
            let char_count = resolved_text.chars().count();
            let delay_ms = effective_restore_delay_ms(
                cfg.restore_delay_ms,
                char_count,
                target_proc.as_deref(),
            );
            let gen_ref = Arc::clone(&self.restore_gen);
            let hist_ref = Arc::clone(&self.history);
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_millis(u64::from(delay_ms))).await;
                if gen_ref.load(Ordering::Acquire) != my_restore_gen {
                    return;
                }
                let restored = tauri::async_runtime::spawn_blocking(move || {
                    restore_snapshot_if_seq_matches(&snapshot, written_seq)
                })
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or(false);
                if restored {
                    hist_ref.record_restored();
                    tracing::debug!(delay_ms, "FAZ-03 Previous clipboard restored safely");
                }
            });
        }

        let outcome = PasteOutcome {
            success,
            method,
            suffix,
            char_count: resolved_text.chars().count(),
            latency_us: u64::try_from(t0.elapsed().as_micros()).unwrap_or(0),
            restore_scheduled,
            secret_wipe_secs,
            snapshot_truncated,
            uipi_manual_copy,
            target_process: target_proc,
            message,
        };
        self.history.record_outcome(&outcome);
        Ok(outcome)
    }

    /// Pastes a PNG/DIB image payload safely via clipboard, supporting UIPI fallback and restore.
    #[allow(clippy::too_many_lines)]
    pub fn execute_paste_image(
        &self,
        png_bytes: &[u8],
        dib_bytes: Option<&[u8]>,
        is_sensitive: bool,
        target: Option<&DetectionDecision>,
    ) -> PanomResult<PasteOutcome> {
        let _paste_lock = self
            .paste_mutex
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let my_restore_gen = self.restore_gen.fetch_add(1, Ordering::AcqRel) + 1;

        let t0 = Instant::now();
        let cfg = self.config.lock().map(|g| g.clone()).unwrap_or_default();
        let target_hwnd = target.map_or(0, |d| d.target_hwnd);
        let target_proc = target.and_then(|d| d.process_name.clone());
        let target_ct = target.map_or(0, |d| d.control_type_id);
        let adapter_id = target.and_then(|d| d.adapter_id.as_deref());

        let uipi_elevated = is_hwnd_elevated(target_hwnd);
        let focused = ensure_target_foreground(target_hwnd);
        let target_gone = target_hwnd != 0 && self::injector::resolve_root_hwnd(target_hwnd) == 0;

        let max_bytes = usize::try_from(cfg.max_snapshot_mb)
            .unwrap_or(12)
            .saturating_mul(1024 * 1024);
        let saved_snapshot = if !is_sensitive && cfg.restore_previous_clipboard {
            capture_snapshot(max_bytes).ok()
        } else {
            None
        };
        let snapshot_truncated = saved_snapshot
            .as_ref()
            .is_some_and(|s| s.truncated_oversize);

        let written_seq = write_clipboard_image_png(png_bytes, dib_bytes, is_sensitive)
            .map_err(PanomError::Window)?;

        if !is_sensitive {
            self.secret_wipe_gen.fetch_add(1, Ordering::AcqRel);
            self.history.clear_pending_secret_indicator();
        }

        let mut method = resolve_paste_method_with_rule(
            self.rule_for(target_proc.as_deref()),
            target_proc.as_deref(),
            target_ct,
            adapter_id,
            "",
            uipi_elevated,
            false,
            0,
        );
        let mut uipi_manual_copy = false;
        let mut success = true;
        let mut message = "Görsel panoya alınıp yapıştırıldı".to_owned();

        if method == PasteMethod::ClipboardOnlyUipi {
            uipi_manual_copy = true;
            success = false;
            "Hedef Yönetici (UIPI) penceresi: Görsel panoya alındı, Ctrl+V yapın"
                .clone_into(&mut message);
        } else if target_gone || (target_hwnd != 0 && !focused) {
            method = PasteMethod::ClipboardOnlyUipi;
            uipi_manual_copy = true;
            success = false;
            "Hedef pencere odakta değil: Görsel panoya alındı (Ctrl+V yapın)"
                .clone_into(&mut message);
        } else if let Err(err) = inject_shortcut_paste(method, PasteSuffix::None) {
            tracing::warn!(error = %err, ?method, "Image SendInput blocked");
            method = PasteMethod::ClipboardOnlyUipi;
            uipi_manual_copy = true;
            success = false;
            "SendInput engellendi: Görsel panoya alındı (Ctrl+V yapın)"
                .clone_into(&mut message);
        }

        let mut restore_scheduled = false;
        if let Some(snapshot) = saved_snapshot
            && !uipi_manual_copy
        {
            restore_scheduled = true;
            let delay_ms = effective_restore_delay_ms(
                cfg.restore_delay_ms,
                5000,
                target_proc.as_deref(),
            );
            let gen_ref = Arc::clone(&self.restore_gen);
            let hist_ref = Arc::clone(&self.history);
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_millis(u64::from(delay_ms))).await;
                if gen_ref.load(Ordering::Acquire) != my_restore_gen {
                    return;
                }
                let restored = tauri::async_runtime::spawn_blocking(move || {
                    restore_snapshot_if_seq_matches(&snapshot, written_seq)
                })
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or(false);
                if restored {
                    hist_ref.record_restored();
                }
            });
        }

        let outcome = PasteOutcome {
            success,
            method,
            suffix: PasteSuffix::None,
            char_count: png_bytes.len(),
            latency_us: u64::try_from(t0.elapsed().as_micros()).unwrap_or(0),
            restore_scheduled,
            secret_wipe_secs: None,
            snapshot_truncated,
            uipi_manual_copy,
            target_process: target_proc,
            message,
        };
        self.history.record_outcome(&outcome);
        Ok(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_config_clamps_bounds_and_recovers_corrupt_json() {
        let dirty = PasteConfig {
            restore_previous_clipboard: true,
            restore_delay_ms: 5,
            secret_clear_secs: 9_999,
            prefer_unicode_short: true,
            unicode_max_chars: 500,
            max_snapshot_mb: 0,
            prefer_plain_text: true,
        };
        let clean = dirty.validated();
        assert_eq!(clean.restore_delay_ms, 100);
        assert_eq!(clean.secret_clear_secs, 120);
        assert_eq!(clean.unicode_max_chars, 64);
        assert_eq!(clean.max_snapshot_mb, 1);

        let tmp = std::env::temp_dir().join(format!("panom_paste_cfg_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        clean.save_to_dir(&tmp).expect("save paste config");
        assert_eq!(PasteConfig::load_from_dir(&tmp), clean);

        fs::write(tmp.join(PASTE_CONFIG_FILENAME), "{bad").expect("write corrupt");
        assert_eq!(PasteConfig::load_from_dir(&tmp), PasteConfig::default());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn adaptive_restore_delay_and_ram_session_ring_behave_accurately() {
        assert_eq!(
            effective_restore_delay_ms(140, 20, Some("notepad.exe")),
            140
        );
        assert_eq!(effective_restore_delay_ms(140, 20, Some("chrome.exe")), 220);
        assert_eq!(
            effective_restore_delay_ms(140, 8192, Some("chrome.exe")),
            300
        );
        assert_eq!(effective_restore_delay_ms(580, 8192, Some("code.exe")), 600);

        let store = PasteHistoryStore::default();
        for idx in 1..=10 {
            store.record_session_clip(&format!("Öğe {idx}"), idx % 2 == 0);
        }
        let items = store.session_items();
        assert_eq!(items.len(), MAX_SESSION_CLIPS);
        assert_eq!(items[0].preview, "•••••••• (6 kar.)");
        assert_eq!(items[1].preview, "Öğe 9");
        assert_eq!(
            store.find_session_clip(items[0].id),
            Some(("Öğe 10".to_owned(), true))
        );
        // Oldest items (1 and 2) evicted
        assert!(store.find_session_clip(1).is_none());

        let rich_req = PasteCommandInput {
            text: String::new(),
            use_live_clipboard: true,
            session_item_id: None,
            storage_item_id: None,
            note_id: None,
            is_sensitive: false,
            suffix: None,
            plain_text_only: Some(false),
            secret_wipe_override_secs: None,
            template_inputs: None,
            restore_clipboard_override: None,
            force_clipboard_paste: None,
            skip_template_resolution: None,
        };
        assert!(should_passthrough_live_rich(&rich_req, false, false));
        assert!(!should_passthrough_live_rich(&rich_req, true, false));
        assert!(!should_passthrough_live_rich(&rich_req, false, true));

        #[cfg(target_os = "windows")]
        {
            use self::clipboard_ops::tests::CLIPBOARD_TEST_LOCK;
            use self::clipboard_ops::{
                cf_html_format, current_sequence_number, has_registered_format,
                write_clipboard_text_and_formats_for_test,
            };
            use crate::detection::ProbeLayer;
            use crate::detection::classifier::FieldKind;

            let _lock = CLIPBOARD_TEST_LOCK
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let orig = capture_snapshot(12 * 1024 * 1024).unwrap_or_default();
            let html_fmt = cf_html_format();
            let seeded_seq = write_clipboard_text_and_formats_for_test(
                "ZenginMetin",
                &[(html_fmt, b"<b>Z</b>\0")],
            )
            .expect("seed rich");

            let tmp = std::env::temp_dir().join(format!("panom_rich_test_{}", std::process::id()));
            let _ = fs::remove_dir_all(&tmp);
            let engine = PasteEngine::new(PasteConfig::default(), tmp.clone(), Arc::new(store));
            let closed_target = DetectionDecision {
                x: 0,
                y: 0,
                accepted: true,
                is_password_field: false,
                field_kind: FieldKind::RichText,
                layer: ProbeLayer::UiaCold,
                latency_us: 100,
                timed_out: false,
                matched_depth: 1,
                target_hwnd: 0x7FFF_FFFE,
                control_type_id: 50030,
                aria_role: None,
                field_label: None,
                automation_id: None,
                help_text: None,
                window_title: None,
                adapter_id: None,
                process_name: Some("notepad.exe".to_owned()),
                caret_rect: None,
                element_rect: None,
                reason: "test".to_owned(),
            };
            let out = engine
                .execute_paste(&rich_req, Some(&closed_target))
                .expect("rich passthrough");
            assert_eq!(out.method, PasteMethod::ClipboardOnlyUipi);
            assert!(!out.restore_scheduled);
            assert_eq!(current_sequence_number(), seeded_seq);
            assert!(has_registered_format(html_fmt));

            if orig.formats.is_empty() {
                let _ = clear_clipboard_if_seq_matches(None);
            } else {
                let cur = current_sequence_number();
                let _ = restore_snapshot_if_seq_matches(&orig, cur);
            }
            let _ = fs::remove_dir_all(&tmp);
        }
    }

    #[test]
    fn sensitive_paste_never_records_session_clip_and_clear_zeroizes() {
        let store = Arc::new(PasteHistoryStore::default());
        store.record_session_clip("PublicClip", false);
        assert_eq!(store.session_items().len(), 1);
        store.clear_session_clips();
        assert!(store.session_items().is_empty());

        #[cfg(target_os = "windows")]
        {
            use self::clipboard_ops::current_sequence_number;
            use self::clipboard_ops::tests::CLIPBOARD_TEST_LOCK;
            use crate::detection::ProbeLayer;
            use crate::detection::classifier::FieldKind;

            let _lock = CLIPBOARD_TEST_LOCK
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let orig = capture_snapshot(12 * 1024 * 1024).unwrap_or_default();
            let tmp = std::env::temp_dir().join(format!("panom_sens_test_{}", std::process::id()));
            let _ = fs::remove_dir_all(&tmp);
            let engine = PasteEngine::new(PasteConfig::default(), tmp.clone(), Arc::clone(&store));
            let target = DetectionDecision {
                x: 0,
                y: 0,
                accepted: true,
                is_password_field: true,
                field_kind: FieldKind::Password,
                layer: ProbeLayer::UiaCold,
                latency_us: 100,
                timed_out: false,
                matched_depth: 1,
                target_hwnd: 0x7FFF_FFFE,
                control_type_id: 50004,
                aria_role: None,
                field_label: None,
                automation_id: None,
                help_text: None,
                window_title: None,
                adapter_id: None,
                process_name: Some("notepad.exe".to_owned()),
                caret_rect: None,
                element_rect: None,
                reason: "test".to_owned(),
            };
            let req = PasteCommandInput {
                text: "GizliSifre!2026".to_owned(),
                use_live_clipboard: false,
                session_item_id: None,
                storage_item_id: None,
                note_id: None,
                is_sensitive: true,
                suffix: None,
                plain_text_only: None,
                secret_wipe_override_secs: Some(15),
                template_inputs: None,
                restore_clipboard_override: None,
                force_clipboard_paste: None,
                skip_template_resolution: None,
            };
            let out = engine
                .execute_paste(&req, Some(&target))
                .expect("sensitive paste");
            assert_eq!(out.secret_wipe_secs, Some(15));
            assert!(store.session_items().is_empty());

            engine.clear_session_clips();
            if orig.formats.is_empty() {
                let _ = clear_clipboard_if_seq_matches(None);
            } else {
                let cur = current_sequence_number();
                let _ = restore_snapshot_if_seq_matches(&orig, cur);
            }
            let _ = fs::remove_dir_all(&tmp);
        }
    }

    #[test]
    fn f10_v153_wipe_pending_secret_clears_session_and_recent() {
        let store = Arc::new(PasteHistoryStore::default());
        store.record_session_clip("PublicClip", false);
        assert_eq!(store.session_items().len(), 1);
        let tmp = std::env::temp_dir().join(format!("panom_v153_wipe_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let engine = PasteEngine::new(PasteConfig::default(), tmp.clone(), Arc::clone(&store));
        engine.clear_recent_history();
        let _wiped = engine.wipe_pending_secret_and_clear_session(false);
        assert!(store.session_items().is_empty());
        assert!(!engine.has_pending_secret_wipe());

        // FAZ-63: LastPasteDescriptor stores & zeroes cleanly on clear_recent / clear_last_paste
        engine.set_last_paste(LastPasteDescriptor {
            storage_item_id: Some("clip-99".to_owned()),
            note_id: None,
            is_sensitive: true,
            plain_text_only: false,
            text: None,
            raw_template_text: None,
            template_inputs: None,
        });
        assert_eq!(
            engine.last_paste().and_then(|d| d.storage_item_id.clone()),
            Some("clip-99".to_owned())
        );
        engine.clear_last_paste();
        assert!(engine.last_paste().is_none());

        let _ = fs::remove_dir_all(&tmp);
    }
}
