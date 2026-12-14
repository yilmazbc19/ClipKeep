pub mod uia_bridge;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use crate::detection::DetectionDecision;
use crate::error::{PanomError, PanomResult};
use crate::paste::clipboard_ops::{
    capture_snapshot, current_sequence_number, restore_snapshot_if_seq_matches,
    write_automation_clipboard_text,
};
use crate::paste::injector::{
    PasteMethod, PasteSuffix, ensure_target_foreground, inject_shortcut_paste,
    inject_unicode_direct, is_hwnd_elevated, resolve_paste_method, resolve_root_hwnd,
    send_ctrl_key_chord,
};
use crate::paste::{PasteEngine, PasteOutcome, effective_restore_delay_ms};
use crate::sticky_session::StickyNoteSessionManager;
use crate::storage::{NoteBlockRecord, StorageEngine, now_epoch_ms};
use crate::totp::TotpConfig;
use crate::transforms::template_vars::{
    TemplateResolveContext, contains_template_tags, resolve_template_vars,
};
use uia_bridge::{
    AutomationFlowKey, TabChainKeyAbortGuard, WaitAbortOutcome, current_foreground_root_hwnd,
    focused_runtime_id_hash, probe_focused_edit_state, send_flow_keys, send_select_all,
    try_set_focused_uia_value, wait_for_focus_shift_or_abort,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QueuePasteMode {
    #[default]
    Auto,
    ClipboardCtrlV,
    UiaValue,
    TypeUtf16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "count")]
pub enum QueueFlowAction {
    #[default]
    NoTab,
    Tab(u8),
    ShiftTab(u8),
    Enter,
    Space,
}

impl From<QueueFlowAction> for AutomationFlowKey {
    fn from(value: QueueFlowAction) -> Self {
        match value {
            QueueFlowAction::NoTab => Self::None,
            QueueFlowAction::Tab(n) => Self::Tab(n),
            QueueFlowAction::ShiftTab(n) => Self::ShiftTab(n),
            QueueFlowAction::Enter => Self::Enter,
            QueueFlowAction::Space => Self::Space,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QueueStepSeparator {
    #[default]
    Tab,
    Enter,
    None,
}

impl From<QueueStepSeparator> for QueueFlowAction {
    fn from(value: QueueStepSeparator) -> Self {
        match value {
            QueueStepSeparator::Tab => Self::Tab(1),
            QueueStepSeparator::Enter => Self::Enter,
            QueueStepSeparator::None => Self::NoTab,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QueueStepStatus {
    #[default]
    Pending,
    Pasted,
    Skipped,
}

/// Extension Point #8 (`plan.md`): Contract for declarative multi-step automation directives.
pub trait AutomationStep: Send + Sync {
    fn step_label(&self) -> &str;
    fn paste_mode(&self) -> QueuePasteMode;
    fn select_all_before_paste(&self) -> bool;
    fn flow_after_paste(&self) -> QueueFlowAction;
    fn custom_delay_ms(&self) -> Option<u32>;
}

#[derive(Debug, Clone)]
pub struct ParsedStepDirectives {
    pub payload: String,
    pub paste_mode: QueuePasteMode,
    pub select_all_first: bool,
    pub flow: QueueFlowAction,
    pub flow_explicit: bool,
    pub delay_ms: Option<u32>,
    pub pure_directive_only: bool,
}

#[derive(Debug, Clone)]
pub struct PreparedStepInput {
    pub block_id: Option<String>,
    pub label: String,
    pub payload: Zeroizing<String>,
    pub live_totp_template: Option<Zeroizing<String>>,
    pub is_sensitive: bool,
    pub secret_wipe_override_secs: Option<u32>,
    pub paste_mode: QueuePasteMode,
    pub select_all_first: bool,
    pub flow: QueueFlowAction,
    pub flow_explicit: bool,
    pub delay_ms: Option<u32>,
}

impl AutomationStep for PreparedStepInput {
    fn step_label(&self) -> &str {
        &self.label
    }

    fn paste_mode(&self) -> QueuePasteMode {
        self.paste_mode
    }

    fn select_all_before_paste(&self) -> bool {
        self.select_all_first
    }

    fn flow_after_paste(&self) -> QueueFlowAction {
        self.flow
    }

    fn custom_delay_ms(&self) -> Option<u32> {
        self.delay_ms
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueStepSummary {
    pub index: usize,
    pub block_id: Option<String>,
    pub label: String,
    pub masked_preview: String,
    pub is_sensitive: bool,
    pub status: QueueStepStatus,
    pub flow_hint: String,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PasteQueueSnapshot {
    pub active: bool,
    pub paused: bool,
    pub current_index: usize,
    pub total: usize,
    pub completed_count: usize,
    pub can_undo_last_step: bool,
    pub any_sensitive: bool,
    pub source_note_id: Option<String>,
    pub source_title: Option<String>,
    pub domain_hint: Option<String>,
    pub target_hwnd: isize,
    pub target_process: Option<String>,
    pub lock_target_window: bool,
    pub status_message: String,
    pub steps: Vec<QueueStepSummary>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DomainFormFlowHint {
    pub domain: String,
    pub note_id: String,
    pub note_title: String,
    pub step_count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TabChainOutcome {
    pub completed_all: bool,
    pub steps_executed: usize,
    pub total_steps: usize,
    pub aborted_reason: Option<String>,
    pub paste_outcome: PasteOutcome,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueFlowOverride {
    pub block_id: String,
    pub flow: QueueFlowAction,
    #[serde(default)]
    pub select_all_first: bool,
    #[serde(default)]
    pub paste_mode: QueuePasteMode,
}

struct QueueEntry {
    block_id: Option<String>,
    label: String,
    payload: Zeroizing<String>,
    live_totp_template: Option<Zeroizing<String>>,
    is_sensitive: bool,
    secret_wipe_override_secs: Option<u32>,
    paste_mode: QueuePasteMode,
    select_all_first: bool,
    flow: QueueFlowAction,
    delay_ms: Option<u32>,
    status: QueueStepStatus,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Default)]
struct PasteQueueInner {
    active: bool,
    paused: bool,
    entries: Vec<QueueEntry>,
    prompt_inputs: HashMap<String, Zeroizing<String>>,
    current_index: usize,
    undo_history: Vec<(usize, isize)>,
    clipboard_touched_secret: bool,
    source_note_id: Option<String>,
    source_title: Option<String>,
    domain_hint: Option<String>,
    target_hwnd: isize,
    target_process: Option<String>,
    lock_target_window: bool,
    status_message: String,
}

impl Drop for PasteQueueInner {
    fn drop(&mut self) {
        self.clear();
    }
}

impl PasteQueueInner {
    fn clear(&mut self) {
        for entry in &mut self.entries {
            entry.payload.zeroize();
            if let Some(ref mut tpl) = entry.live_totp_template {
                tpl.zeroize();
            }
        }
        self.entries.clear();
        for v in self.prompt_inputs.values_mut() {
            v.zeroize();
        }
        self.prompt_inputs.clear();
        self.undo_history.clear();
        self.clipboard_touched_secret = false;
        self.active = false;
        self.paused = false;
        self.current_index = 0;
        self.source_note_id = None;
        self.source_title = None;
        self.domain_hint = None;
        self.target_hwnd = 0;
        self.target_process = None;
        self.lock_target_window = false;
        self.status_message.clear();
    }
}

type StepTakeTuple = (
    usize,
    usize,
    bool,
    HashMap<String, Zeroizing<String>>,
    PreparedStepInput,
);

#[derive(Default)]
pub struct PasteQueueManager {
    inner: Mutex<PasteQueueInner>,
    domain_hints: Mutex<HashMap<String, DomainFormFlowHint>>,
    exec_mutex: Mutex<()>,
}

pub struct PreparedAutomationBatch {
    pub source_note_id: Option<String>,
    pub source_title: Option<String>,
    pub all_block_ids: Vec<String>,
    pub prompt_inputs: HashMap<String, Zeroizing<String>>,
    pub resolved_tpl_count: u64,
    pub any_sensitive: bool,
    pub steps: Vec<PreparedStepInput>,
}

fn sanitize_masked_step_preview(text: &str, is_sensitive: bool) -> String {
    if is_sensitive {
        return "•••••• (Gizli)".to_owned();
    }
    let clean: String = text
        .chars()
        .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
        .take(44)
        .collect();
    if text.chars().count() > 44 {
        format!("{clean}…")
    } else {
        clean
    }
}

fn format_flow_hint(
    paste_mode: QueuePasteMode,
    select_all: bool,
    flow: QueueFlowAction,
    delay_ms: Option<u32>,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    match paste_mode {
        QueuePasteMode::Auto => {}
        QueuePasteMode::ClipboardCtrlV => parts.push("Ctrl+V".to_owned()),
        QueuePasteMode::UiaValue => parts.push("UIA".to_owned()),
        QueuePasteMode::TypeUtf16 => parts.push("UTF-16".to_owned()),
    }
    if select_all {
        parts.push("Ctrl+A".to_owned());
    }
    match flow {
        QueueFlowAction::NoTab => parts.push("Bekle".to_owned()),
        QueueFlowAction::Tab(1) => parts.push("Tab".to_owned()),
        QueueFlowAction::Tab(n) => parts.push(format!("Tab×{n}")),
        QueueFlowAction::ShiftTab(1) => parts.push("Shift+Tab".to_owned()),
        QueueFlowAction::ShiftTab(n) => parts.push(format!("Shift+Tab×{n}")),
        QueueFlowAction::Enter => parts.push("Enter".to_owned()),
        QueueFlowAction::Space => parts.push("Space".to_owned()),
    }
    if let Some(d) = delay_ms {
        parts.push(format!("{d}ms"));
    }
    parts.join(" · ")
}

#[must_use]
#[allow(clippy::too_many_lines)]
pub fn parse_step_directives(raw: &str, default_flow: QueueFlowAction) -> ParsedStepDirectives {
    let mut cleaned = String::with_capacity(raw.len());
    let mut paste_mode = QueuePasteMode::Auto;
    let mut select_all_first = false;
    let mut flow = default_flow;
    let mut flow_explicit = false;
    let mut delay_ms = None;
    let mut pos = 0_usize;

    while let Some(rel_open) = raw[pos..].find("{{") {
        let open_idx = pos + rel_open;
        cleaned.push_str(&raw[pos..open_idx]);
        let after_open = &raw[open_idx + 2..];
        let Some(rel_close) = after_open.find("}}") else {
            cleaned.push_str("{{");
            pos = open_idx + 2;
            continue;
        };
        if let Some(nested) = after_open[..rel_close].find("{{") {
            let resume = open_idx + 2 + nested;
            cleaned.push_str(&raw[open_idx..resume]);
            pos = resume;
            continue;
        }
        let token_raw = after_open[..rel_close].trim();
        let low = token_raw.to_ascii_lowercase();
        let next_pos = open_idx + 2 + rel_close + 2;

        let recognized = if low == "tab" {
            flow = QueueFlowAction::Tab(1);
            flow_explicit = true;
            true
        } else if let Some(rest) = low.strip_prefix("tab:")
            && let Ok(n) = rest.trim().parse::<u8>()
        {
            flow = QueueFlowAction::Tab(n.clamp(1, 10));
            flow_explicit = true;
            true
        } else if low == "shift+tab" {
            flow = QueueFlowAction::ShiftTab(1);
            flow_explicit = true;
            true
        } else if let Some(rest) = low.strip_prefix("shift+tab:")
            && let Ok(n) = rest.trim().parse::<u8>()
        {
            flow = QueueFlowAction::ShiftTab(n.clamp(1, 10));
            flow_explicit = true;
            true
        } else if low == "enter" {
            flow = QueueFlowAction::Enter;
            flow_explicit = true;
            true
        } else if low == "space" {
            flow = QueueFlowAction::Space;
            flow_explicit = true;
            true
        } else if low == "no_tab" || low == "notab" {
            flow = QueueFlowAction::NoTab;
            flow_explicit = true;
            true
        } else if low == "select_all" || low == "selectall" {
            select_all_first = true;
            true
        } else if low == "type_utf16" || low == "utf16" {
            paste_mode = QueuePasteMode::TypeUtf16;
            true
        } else if low == "uia_value" || low == "uia" {
            paste_mode = QueuePasteMode::UiaValue;
            true
        } else if let Some(rest) = low.strip_prefix("delay:")
            && let Ok(ms) = rest.trim().parse::<u32>()
        {
            delay_ms = Some(ms.clamp(20, 2000));
            true
        } else {
            false
        };

        if !recognized {
            cleaned.push_str(&raw[open_idx..next_pos]);
        }
        pos = next_pos;
    }
    cleaned.push_str(&raw[pos..]);
    let trimmed = cleaned.trim();
    let payload = if trimmed.len() == cleaned.len() {
        cleaned
    } else {
        let out = trimmed.to_owned();
        cleaned.zeroize();
        out
    };

    ParsedStepDirectives {
        pure_directive_only: payload.is_empty()
            && (flow_explicit
                || delay_ms.is_some()
                || select_all_first
                || paste_mode != QueuePasteMode::Auto),
        payload,
        paste_mode,
        select_all_first,
        flow,
        flow_explicit,
        delay_ms,
    }
}

#[allow(clippy::too_many_lines)]
pub fn prepare_note_automation_steps(
    storage: &Arc<StorageEngine>,
    totp_cfg: &TotpConfig,
    note_id: &str,
    inputs: &HashMap<String, String>,
    overrides: &[QueueFlowOverride],
    chain_tab_default: bool,
) -> PanomResult<PreparedAutomationBatch> {
    prepare_note_automation_steps_with_separator(
        storage,
        totp_cfg,
        note_id,
        inputs,
        overrides,
        chain_tab_default,
        QueueStepSeparator::Tab,
    )
}

#[allow(clippy::too_many_lines)]
pub fn prepare_note_automation_steps_with_separator(
    storage: &Arc<StorageEngine>,
    totp_cfg: &TotpConfig,
    note_id: &str,
    inputs: &HashMap<String, String>,
    overrides: &[QueueFlowOverride],
    chain_tab_default: bool,
    step_separator: QueueStepSeparator,
) -> PanomResult<PreparedAutomationBatch> {
    let default_flow: QueueFlowAction = step_separator.into();
    let note_title = storage.read_note_title(note_id).unwrap_or_default();
    let blocks = storage.read_note_blocks(note_id)?;
    let all_block_ids: Vec<String> = blocks.iter().map(|b| b.id.clone()).collect();

    let non_empty: Vec<NoteBlockRecord> = blocks
        .into_iter()
        .filter(|b| {
            !(b.content.trim().is_empty() || (b.block_type == "todo" && b.is_checked == Some(true)))
        })
        .collect();
    if non_empty.is_empty() {
        return Err(PanomError::Config(
            "Sıralı yapıştırma için notta boş olmayan blok bulunamadı".to_owned(),
        ));
    }

    let mut override_map: HashMap<&str, &QueueFlowOverride> = HashMap::new();
    for ov in overrides {
        override_map.insert(ov.block_id.as_str(), ov);
    }

    let mut steps: Vec<PreparedStepInput> = Vec::with_capacity(non_empty.len());
    let mut missing_prompts: Vec<String> = Vec::new();
    let mut resolved_tpl_count: u64 = 0;
    let mut any_sensitive = false;

    for blk in non_empty {
        let mut is_sens = blk.is_locked || blk.block_type == "secret";
        let mut secret_wipe_override = None;
        let has_totp_tag = contains_totp_tag(&blk.content);
        let raw_content_copy = if !chain_tab_default && has_totp_tag {
            Some(Zeroizing::new(blk.content.clone()))
        } else {
            None
        };
        let resolved_str = if contains_template_tags(&blk.content) {
            let ctx = TemplateResolveContext {
                storage: Some(storage),
                totp_cfg: Some(totp_cfg),
                now_local: None,
                unix_secs: None,
                clipboard_override: None,
                inputs,
                preview_mode: false,
            };
            let res = resolve_template_vars(&blk.content, &ctx)?;
            for p in res.unresolved_prompts {
                if !missing_prompts.contains(&p) {
                    missing_prompts.push(p);
                }
            }
            is_sens |= res.is_sensitive;
            if res.secret_wipe_secs_hint.is_some() {
                secret_wipe_override = res.secret_wipe_secs_hint;
            }
            if res.resolved_var_count > 0 {
                resolved_tpl_count = resolved_tpl_count.saturating_add(1);
            }
            res.text
        } else {
            blk.content
        };

        let parsed = parse_step_directives(&resolved_str, default_flow);
        if parsed.pure_directive_only {
            if let Some(prev) = steps.last_mut() {
                if parsed.flow_explicit {
                    prev.flow = parsed.flow;
                    prev.flow_explicit = true;
                }
                if parsed.delay_ms.is_some() {
                    prev.delay_ms = parsed.delay_ms;
                }
            }
            continue;
        }
        if parsed.payload.trim().is_empty() {
            continue;
        }

        let live_totp_template = raw_content_copy.map(|raw_tpl| {
            let mut stripped_live = raw_tpl;
            // Re-apply pre-filled prompt values & strip directives so execution-time TOTP evaluation stays clean.
            let ctx_non_totp_ready = parse_step_directives(&stripped_live, default_flow);
            stripped_live.zeroize();
            Zeroizing::new(ctx_non_totp_ready.payload)
        });

        let ov = override_map.get(blk.id.as_str()).copied();
        let label = blk
            .label
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("Adım {}", steps.len() + 1));

        any_sensitive |= is_sens;
        steps.push(PreparedStepInput {
            block_id: Some(blk.id),
            label,
            payload: Zeroizing::new(parsed.payload),
            live_totp_template,
            is_sensitive: is_sens,
            secret_wipe_override_secs: secret_wipe_override,
            paste_mode: ov.map_or(parsed.paste_mode, |o| o.paste_mode),
            select_all_first: ov.map_or(parsed.select_all_first, |o| o.select_all_first),
            flow: ov.map_or(parsed.flow, |o| o.flow),
            flow_explicit: parsed.flow_explicit || ov.is_some(),
            delay_ms: parsed.delay_ms,
        });
    }

    if !missing_prompts.is_empty() {
        return Err(
            crate::transforms::template_vars::format_template_prompts_required_error(
                &missing_prompts,
            ),
        );
    }
    if steps.is_empty() {
        return Err(PanomError::Config(
            "Kuyruk için geçerli yapıştırılabilir adım bulunamadı".to_owned(),
        ));
    }

    let last_idx = steps.len() - 1;
    for (idx, step) in steps.iter_mut().enumerate() {
        if !step.flow_explicit {
            step.flow = if chain_tab_default && idx < last_idx {
                default_flow
            } else {
                QueueFlowAction::NoTab
            };
        }
    }

    let mut zero_prompt_inputs: HashMap<String, Zeroizing<String>> = HashMap::new();
    for (k, v) in inputs {
        zero_prompt_inputs.insert(k.clone(), Zeroizing::new(v.clone()));
    }

    Ok(PreparedAutomationBatch {
        source_note_id: Some(note_id.to_owned()),
        source_title: if note_title.trim().is_empty() {
            None
        } else {
            Some(note_title)
        },
        all_block_ids,
        prompt_inputs: zero_prompt_inputs,
        resolved_tpl_count,
        any_sensitive,
        steps,
    })
}

pub fn prepare_clips_automation_steps(
    storage: &StorageEngine,
    clip_ids: &[String],
    last_n: Option<usize>,
) -> PanomResult<PreparedAutomationBatch> {
    let target_ids: Vec<String> = if clip_ids.is_empty() {
        let limit = last_n.unwrap_or(3).clamp(2, 8);
        let list = storage.list_clipboard_items_filtered(None, false, limit)?;
        // list_clipboard_items_filtered is newest-first; FIFO copy order is oldest -> newest!
        list.into_iter().rev().map(|c| c.id).collect()
    } else {
        clip_ids.iter().take(12).cloned().collect()
    };

    if target_ids.is_empty() {
        return Err(PanomError::Config(
            "Kuyruğa alınacak pano öğesi bulunamadı".to_owned(),
        ));
    }

    let mut steps = Vec::with_capacity(target_ids.len());
    let mut any_sensitive = false;

    for (idx, cid) in target_ids.iter().enumerate() {
        let (ctype, sensitivity, eff_locked, bytes) = storage.get_clipboard_item_meta_and_bytes(cid)?;
        if ctype == "image" {
            continue;
        }
        let text_raw = String::from_utf8(bytes.to_vec())
            .map_err(|e| PanomError::Config(format!("Metin UTF-8 çözülemedi ({cid}): {e}")))?;
        if text_raw.trim().is_empty() {
            continue;
        }
        let is_sens = eff_locked || sensitivity != "normal";
        any_sensitive |= is_sens;
        let label = format!("Pano {} ({})", idx + 1, ctype.to_uppercase());
        steps.push(PreparedStepInput {
            block_id: None,
            label,
            payload: Zeroizing::new(text_raw),
            live_totp_template: None,
            is_sensitive: is_sens,
            secret_wipe_override_secs: None,
            paste_mode: QueuePasteMode::Auto,
            select_all_first: false,
            flow: QueueFlowAction::NoTab,
            flow_explicit: false,
            delay_ms: None,
        });
    }

    if steps.is_empty() {
        return Err(PanomError::Config(
            "Seçili öğeler arasında metin tabanlı pano öğesi yok".to_owned(),
        ));
    }

    Ok(PreparedAutomationBatch {
        source_note_id: None,
        source_title: Some(format!("Pano Kuyruğu ({} öğe)", steps.len())),
        all_block_ids: Vec::new(),
        prompt_inputs: HashMap::new(),
        resolved_tpl_count: 0,
        any_sensitive,
        steps,
    })
}

impl PasteQueueManager {
    pub fn start_handoff_single_step(
        &self,
        label: String,
        payload: Zeroizing<String>,
        is_sensitive: bool,
        target_hwnd: isize,
        target_process: Option<String>,
    ) -> PasteQueueSnapshot {
        let batch = PreparedAutomationBatch {
            source_note_id: None,
            source_title: Some("📱 Telefondan Kuyruk".to_owned()),
            all_block_ids: Vec::new(),
            prompt_inputs: HashMap::new(),
            resolved_tpl_count: 0,
            any_sensitive: is_sensitive,
            steps: vec![PreparedStepInput {
                block_id: None,
                label,
                payload,
                live_totp_template: None,
                is_sensitive,
                secret_wipe_override_secs: None,
                paste_mode: QueuePasteMode::Auto,
                select_all_first: false,
                flow: QueueFlowAction::NoTab,
                flow_explicit: false,
                delay_ms: None,
            }],
        };
        self.start_batch(batch, None, target_hwnd, target_process)
    }

    pub fn start_batch(
        &self,
        batch: PreparedAutomationBatch,
        domain_hint: Option<&str>,
        target_hwnd: isize,
        target_process: Option<String>,
    ) -> PasteQueueSnapshot {
        let total = batch.steps.len();
        let title_for_msg = batch
            .source_title
            .clone()
            .unwrap_or_else(|| "Sıralı Kuyruk".to_owned());

        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        g.clear();
        g.active = true;
        g.paused = false;
        g.current_index = 0;
        g.source_note_id.clone_from(&batch.source_note_id);
        g.source_title = batch.source_title;
        let normalized_dom = domain_hint.and_then(normalize_hint_domain);
        g.domain_hint.clone_from(&normalized_dom);
        g.target_hwnd = target_hwnd;
        g.target_process = target_process;
        g.prompt_inputs = batch.prompt_inputs;
        g.status_message = format!("{title_for_msg} başlatıldı (1/{total})");
        g.entries = batch
            .steps
            .into_iter()
            .map(|s| QueueEntry {
                block_id: s.block_id,
                label: s.label,
                payload: s.payload,
                live_totp_template: s.live_totp_template,
                is_sensitive: s.is_sensitive,
                secret_wipe_override_secs: s.secret_wipe_override_secs,
                paste_mode: s.paste_mode,
                select_all_first: s.select_all_first,
                flow: s.flow,
                delay_ms: s.delay_ms,
                status: QueueStepStatus::Pending,
            })
            .collect();

        let snap = build_snapshot(&g);
        drop(g);

        if let (Some(dom), Some(nid)) = (normalized_dom, batch.source_note_id) {
            self.record_domain_form_hint(&dom, &nid, &title_for_msg, total);
        }
        snap
    }

    pub fn record_domain_form_hint(
        &self,
        domain: &str,
        note_id: &str,
        note_title: &str,
        step_count: usize,
    ) {
        if domain.trim().is_empty() || note_id.trim().is_empty() || step_count < 2 {
            return;
        }
        let Some(norm) = normalize_hint_domain(domain) else {
            return;
        };
        let mut hints = self
            .domain_hints
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        hints.insert(
            norm.clone(),
            DomainFormFlowHint {
                domain: norm,
                note_id: note_id.to_owned(),
                note_title: note_title.to_owned(),
                step_count,
            },
        );
    }

    #[cfg(test)]
    #[must_use]
    pub fn get_domain_form_hint(&self, domain: Option<&str>) -> Option<DomainFormFlowHint> {
        self.get_domain_form_hint_with_storage(domain, None, true)
    }

    #[must_use]
    pub fn get_domain_form_hint_with_storage(
        &self,
        domain: Option<&str>,
        storage: Option<&StorageEngine>,
        allow_locked_cache: bool,
    ) -> Option<DomainFormFlowHint> {
        let norm = domain.and_then(normalize_hint_domain)?;
        if let Some(cached) = self
            .domain_hints
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&norm)
            .cloned()
        {
            if allow_locked_cache {
                return Some(cached);
            }
            if let Some(st) = storage
                && let Ok(notes) = st.list_notes(None, None, false)
                && notes
                    .iter()
                    .any(|n| n.id == cached.note_id && !n.needs_unlock && !n.is_locked)
            {
                return Some(cached);
            }
        }
        if let Some(st) = storage
            && let Ok(notes) = st.list_notes(None, None, false)
            && let Some(best) = notes.into_iter().find(|n| {
                !n.needs_unlock
                    && !n.is_locked
                    && n.block_count >= 2
                    && n.target_domains
                        .iter()
                        .filter_map(|td| normalize_hint_domain(td))
                        .any(|d| d == norm)
            })
        {
            return Some(DomainFormFlowHint {
                domain: norm,
                note_id: best.id,
                note_title: best.title,
                step_count: best.block_count,
            });
        }
        None
    }

    #[must_use]
    pub fn is_active_unpaused(&self) -> bool {
        let g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        g.active && !g.paused && g.current_index < g.entries.len()
    }

    #[must_use]
    pub fn snapshot(&self) -> PasteQueueSnapshot {
        let g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        build_snapshot(&g)
    }

    pub fn set_target_lock(&self, locked: bool, fallback_hwnd: isize) -> PasteQueueSnapshot {
        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if g.active {
            if locked && g.target_hwnd == 0 && fallback_hwnd != 0 {
                g.target_hwnd = fallback_hwnd;
            }
            g.lock_target_window = locked;
            g.status_message = if locked {
                "Hedef pencere kilitlendi".to_owned()
            } else {
                "Hedef pencere kilidi açıldı".to_owned()
            };
        }
        build_snapshot(&g)
    }

    pub fn verify_locked_target_or_pause(&self, current_hwnd: isize) -> Option<String> {
        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !g.active || !g.lock_target_window || g.target_hwnd == 0 {
            return None;
        }
        let locked_root = resolve_root_hwnd(g.target_hwnd);
        let effective_locked = if locked_root != 0 {
            locked_root
        } else {
            g.target_hwnd
        };
        let cur_root = if current_hwnd != 0 {
            let r = resolve_root_hwnd(current_hwnd);
            if r == 0 { current_hwnd } else { r }
        } else {
            current_foreground_root_hwnd()
        };
        if effective_locked != 0 && cur_root != 0 && effective_locked != cur_root {
            let msg = "Hedef pencere değişti — kuyruk güvenle duraklatıldı".to_owned();
            g.paused = true;
            g.status_message.clone_from(&msg);
            return Some(msg);
        }
        None
    }

    #[must_use]
    pub fn build_active_chain_batch(
        &self,
        step_separator: QueueStepSeparator,
    ) -> Option<PreparedAutomationBatch> {
        let g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !g.active || g.current_index >= g.entries.len() {
            return None;
        }
        let pending = &g.entries[g.current_index..];
        let total = pending.len();
        let mut steps = Vec::with_capacity(total);
        let mut any_sensitive = false;
        let mut all_block_ids = Vec::new();
        for (i, e) in pending.iter().enumerate() {
            if e.is_sensitive {
                any_sensitive = true;
            }
            if let Some(ref bid) = e.block_id {
                all_block_ids.push(bid.clone());
            }
            let flow = if i + 1 < total {
                step_separator.into()
            } else {
                QueueFlowAction::NoTab
            };
            steps.push(PreparedStepInput {
                block_id: e.block_id.clone(),
                label: e.label.clone(),
                payload: e.payload.clone(),
                live_totp_template: e.live_totp_template.clone(),
                is_sensitive: e.is_sensitive,
                secret_wipe_override_secs: e.secret_wipe_override_secs,
                paste_mode: e.paste_mode,
                select_all_first: e.select_all_first,
                flow,
                flow_explicit: true,
                delay_ms: e.delay_ms,
            });
        }
        Some(PreparedAutomationBatch {
            source_note_id: g.source_note_id.clone(),
            source_title: g.source_title.clone(),
            all_block_ids,
            prompt_inputs: g.prompt_inputs.clone(),
            resolved_tpl_count: 0,
            any_sensitive,
            steps,
        })
    }

    pub fn advance_completed_steps(&self, count: usize) {
        if count == 0 {
            return;
        }
        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !g.active {
            return;
        }
        let mut done = 0_usize;
        while done < count && g.current_index < g.entries.len() {
            let idx = g.current_index;
            g.entries[idx].status = QueueStepStatus::Pasted;
            g.current_index += 1;
            done += 1;
        }
        if g.current_index >= g.entries.len() {
            g.clear();
        }
    }

    pub fn toggle_pause(&self) -> PasteQueueSnapshot {
        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if g.active {
            g.paused = !g.paused;
            g.status_message = if g.paused {
                "Kuyruk duraklatıldı (normal popup aktif)".to_owned()
            } else {
                format!(
                    "Kuyruk devam ediyor ({}/{})",
                    (g.current_index + 1).min(g.entries.len()),
                    g.entries.len()
                )
            };
        }
        build_snapshot(&g)
    }

    pub fn skip_step(&self) -> PasteQueueSnapshot {
        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if g.active && g.current_index < g.entries.len() {
            let idx = g.current_index;
            g.entries[idx].status = QueueStepStatus::Skipped;
            g.current_index += 1;
            if g.current_index >= g.entries.len() {
                g.clear();
            } else {
                g.status_message = format!(
                    "Adım atlandı → {}/{}",
                    g.current_index + 1,
                    g.entries.len()
                );
            }
        }
        build_snapshot(&g)
    }

    pub fn prev_step(&self, undo_ctrl_z: bool) -> (PasteQueueSnapshot, Option<isize>) {
        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !g.active {
            return (build_snapshot(&g), None);
        }
        let undo_hwnd = if undo_ctrl_z {
            g.undo_history.pop().map(|(idx, hwnd)| {
                g.current_index = idx;
                g.entries[idx].status = QueueStepStatus::Pending;
                hwnd
            })
        } else {
            if g.current_index > 0 {
                g.current_index -= 1;
                let idx = g.current_index;
                g.entries[idx].status = QueueStepStatus::Pending;
            }
            None
        };
        if !undo_ctrl_z {
            g.status_message = format!("Geri gidildi → {}/{}", g.current_index + 1, g.entries.len());
        } else if undo_hwnd.is_some() {
            g.status_message = format!(
                "Son yapıştırma Ctrl+Z ile geri alındı → {}/{}",
                g.current_index + 1,
                g.entries.len()
            );
        }
        (build_snapshot(&g), undo_hwnd)
    }

    pub fn jump_to(&self, index: usize) -> PasteQueueSnapshot {
        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if g.active && index < g.entries.len() {
            g.current_index = index;
            g.entries[index].status = QueueStepStatus::Pending;
            g.status_message = format!("Adım seçildi: {}/{}", index + 1, g.entries.len());
        }
        build_snapshot(&g)
    }

    pub fn clear(&self) {
        {
            let mut g = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            g.clear();
        }
        self.domain_hints
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }

    fn take_current_step_payload(&self) -> Option<StepTakeTuple> {
        let g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !g.active || g.current_index >= g.entries.len() {
            return None;
        }
        let idx = g.current_index;
        let e = &g.entries[idx];
        Some((
            idx,
            g.entries.len(),
            g.clipboard_touched_secret,
            g.prompt_inputs.clone(),
            PreparedStepInput {
                block_id: e.block_id.clone(),
                label: e.label.clone(),
                payload: e.payload.clone(),
                live_totp_template: e.live_totp_template.clone(),
                is_sensitive: e.is_sensitive,
                secret_wipe_override_secs: e.secret_wipe_override_secs,
                paste_mode: e.paste_mode,
                select_all_first: e.select_all_first,
                flow: e.flow,
                flow_explicit: true,
                delay_ms: e.delay_ms,
            },
        ))
    }

    pub fn record_step_failure(&self, msg: String) -> PasteQueueSnapshot {
        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if g.active {
            g.status_message = msg;
        }
        build_snapshot(&g)
    }

    fn mark_step_pasted(
        &self,
        idx: usize,
        pasted_hwnd: isize,
        touched_clip_secret: bool,
    ) -> (PasteQueueSnapshot, bool, bool) {
        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !g.active || idx >= g.entries.len() {
            return (build_snapshot(&g), false, false);
        }
        g.entries[idx].status = QueueStepStatus::Pasted;
        if touched_clip_secret {
            g.clipboard_touched_secret = true;
        }
        g.undo_history.push((idx, pasted_hwnd));
        g.current_index = idx + 1;
        let any_sens = g.entries.iter().any(|e| e.is_sensitive);
        let completed = g.current_index >= g.entries.len();
        if completed {
            g.clear();
        } else {
            g.status_message = format!(
                "Yapıştırıldı → Sıradaki {}/{}",
                g.current_index + 1,
                g.entries.len()
            );
        }
        (build_snapshot(&g), completed, any_sens)
    }
}

fn contains_totp_tag(raw: &str) -> bool {
    raw.to_ascii_lowercase().contains("{{totp:")
}

fn normalize_hint_domain(raw: &str) -> Option<String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return None;
    }
    let reg = crate::context::browser_url::to_registrable_domain(&trimmed);
    if reg.is_empty() {
        Some(trimmed)
    } else {
        Some(reg)
    }
}

fn entry_flow_hint(step: &dyn AutomationStep, delay_ms: Option<u32>) -> String {
    format_flow_hint(
        step.paste_mode(),
        step.select_all_before_paste(),
        step.flow_after_paste(),
        delay_ms.or_else(|| step.custom_delay_ms()),
    )
}

impl AutomationStep for QueueEntry {
    fn step_label(&self) -> &str {
        &self.label
    }

    fn paste_mode(&self) -> QueuePasteMode {
        self.paste_mode
    }

    fn select_all_before_paste(&self) -> bool {
        self.select_all_first
    }

    fn flow_after_paste(&self) -> QueueFlowAction {
        self.flow
    }

    fn custom_delay_ms(&self) -> Option<u32> {
        self.delay_ms
    }
}

fn build_snapshot(g: &PasteQueueInner) -> PasteQueueSnapshot {
    let steps: Vec<QueueStepSummary> = g
        .entries
        .iter()
        .enumerate()
        .map(|(i, e)| QueueStepSummary {
            index: i,
            block_id: e.block_id.clone(),
            label: e.step_label().to_owned(),
            masked_preview: sanitize_masked_step_preview(&e.payload, e.is_sensitive),
            is_sensitive: e.is_sensitive,
            status: e.status,
            flow_hint: entry_flow_hint(e, e.delay_ms),
        })
        .collect();
    let completed_count = g
        .entries
        .iter()
        .filter(|e| e.status == QueueStepStatus::Pasted)
        .count();
    PasteQueueSnapshot {
        active: g.active,
        paused: g.paused,
        current_index: g.current_index,
        total: g.entries.len(),
        completed_count,
        can_undo_last_step: !g.undo_history.is_empty(),
        any_sensitive: g.entries.iter().any(|e| e.is_sensitive),
        source_note_id: g.source_note_id.clone(),
        source_title: g.source_title.clone(),
        domain_hint: g.domain_hint.clone(),
        target_hwnd: g.target_hwnd,
        target_process: g.target_process.clone(),
        lock_target_window: g.lock_target_window,
        status_message: g.status_message.clone(),
        steps,
    }
}

/// Executes Ctrl+Z on target window when rewinding a pasted queue step.
pub fn undo_last_queue_step_with_ctrl_z(
    queue_mgr: &PasteQueueManager,
) -> PanomResult<PasteQueueSnapshot> {
    let _exec_lock = queue_mgr
        .exec_mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut snap, undo_hwnd) = queue_mgr.prev_step(true);
    let effective_hwnd = undo_hwnd
        .filter(|&h| h != 0)
        .or_else(|| {
            let fg = current_foreground_root_hwnd();
            (fg != 0).then_some(fg)
        });
    if let Some(hwnd) = effective_hwnd
        && ensure_target_foreground(hwnd)
    {
        send_ctrl_key_chord(0x5A).map_err(PanomError::Window)?;
    } else if undo_hwnd.is_some() {
        snap = queue_mgr.record_step_failure(
            "Adım geri sarıldı (hedef pencere odaklanamadığı için Ctrl+Z gönderilemedi)".to_owned(),
        );
    }
    Ok(snap)
}

/// Executes the next pending step in `PasteQueueManager`, honoring `SelectAll`, fresh `{{totp:...}}`,
/// `UiaValue`/`TypeUtf16`/`ClipboardCtrlV`, step `flow`/`delay_ms`, `outcome.success` validation,
/// and cross-step clipboard secret isolation.
#[allow(clippy::too_many_lines)]
pub fn execute_next_queue_step(
    paste_engine: &PasteEngine,
    queue_mgr: &PasteQueueManager,
    decision: Option<&DetectionDecision>,
    suffix_override: Option<PasteSuffix>,
    step_separator: Option<QueueStepSeparator>,
    fresh_totp: Option<(&Arc<StorageEngine>, &TotpConfig)>,
) -> PanomResult<(PasteOutcome, PasteQueueSnapshot, bool)> {
    let _exec_lock = queue_mgr
        .exec_mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let candidate_hwnd = decision.map_or(0, |d| d.target_hwnd);
    if let Some(lock_msg) = queue_mgr.verify_locked_target_or_pause(candidate_hwnd) {
        return Err(PanomError::Window(lock_msg));
    }
    let (idx, total, prev_clip_secret, mut zero_prompts, mut step) = queue_mgr
        .take_current_step_payload()
        .ok_or_else(|| PanomError::Config("Etkin bekleyen kuyruk adımı yok".to_owned()))?;

    // Refresh lazy {{totp:...}} tokens at exact paste time so 30s codes never expire mid-queue.
    if let (Some(raw_tpl), Some((storage, totp_cfg))) = (&step.live_totp_template, fresh_totp) {
        let plain_inputs: HashMap<String, String> = zero_prompts
            .iter()
            .map(|(k, v)| (k.clone(), (**v).clone()))
            .collect();
        let ctx = TemplateResolveContext {
            storage: Some(storage),
            totp_cfg: Some(totp_cfg),
            now_local: None,
            unix_secs: None,
            clipboard_override: None,
            inputs: &plain_inputs,
            preview_mode: false,
        };
        if let Ok(res) = resolve_template_vars(raw_tpl, &ctx)
            && !res.text.trim().is_empty()
        {
            step.payload = Zeroizing::new(res.text);
        }
    }
    for v in zero_prompts.values_mut() {
        v.zeroize();
    }

    let target_hwnd = decision.map_or(0, |d| d.target_hwnd);
    if step.select_all_first && target_hwnd != 0 && ensure_target_foreground(target_hwnd) {
        let _ = send_select_all();
        std::thread::sleep(Duration::from_millis(12));
    }

    let eff_flow: QueueFlowAction = match suffix_override {
        Some(PasteSuffix::Enter) => QueueFlowAction::Enter,
        Some(PasteSuffix::Tab) => QueueFlowAction::Tab(1),
        Some(PasteSuffix::None) => QueueFlowAction::NoTab,
        None => match step_separator {
            Some(default_sep) if !step.flow_explicit && idx + 1 < total => default_sep.into(),
            _ => step.flow,
        },
    };
    let inline_suffix = match eff_flow {
        QueueFlowAction::Tab(1) if step.delay_ms.is_none() => PasteSuffix::Tab,
        QueueFlowAction::Enter if step.delay_ms.is_none() => PasteSuffix::Enter,
        _ => PasteSuffix::None,
    };

    let uipi_elevated = is_hwnd_elevated(target_hwnd);
    if step.paste_mode == QueuePasteMode::UiaValue
        && !uipi_elevated
        && ensure_target_foreground(target_hwnd)
        && try_set_focused_uia_value(&step.payload).map_err(PanomError::Window)?
    {
        if let Some(d_ms) = step.delay_ms {
            std::thread::sleep(Duration::from_millis(u64::from(d_ms)));
        }
        let flow_key: AutomationFlowKey = eff_flow.into();
        if !matches!(flow_key, AutomationFlowKey::None) {
            send_flow_keys(flow_key).map_err(PanomError::Window)?;
        }
        let (snap, finished, _) = queue_mgr.mark_step_pasted(idx, target_hwnd, false);
        let outcome = PasteOutcome {
            success: true,
            method: PasteMethod::UnicodeDirect,
            suffix: inline_suffix,
            char_count: step.payload.chars().count(),
            latency_us: 1500,
            restore_scheduled: false,
            secret_wipe_secs: None,
            snapshot_truncated: false,
            uipi_manual_copy: false,
            target_process: decision.and_then(|d| d.process_name.clone()),
            message: format!("Kuyruk {}/{total} UIA ile doğrudan yazıldı", idx + 1),
        };
        return Ok((outcome, snap, finished));
    }

    if step.paste_mode == QueuePasteMode::TypeUtf16
        && !uipi_elevated
        && ensure_target_foreground(target_hwnd)
    {
        inject_unicode_direct(&step.payload, inline_suffix).map_err(PanomError::Window)?;
        if inline_suffix == PasteSuffix::None {
            if let Some(d_ms) = step.delay_ms {
                std::thread::sleep(Duration::from_millis(u64::from(d_ms)));
            }
            let flow_key: AutomationFlowKey = eff_flow.into();
            if !matches!(flow_key, AutomationFlowKey::None) {
                send_flow_keys(flow_key).map_err(PanomError::Window)?;
            }
        }
        let (snap, finished, _) = queue_mgr.mark_step_pasted(idx, target_hwnd, false);
        let outcome = PasteOutcome {
            success: true,
            method: PasteMethod::UnicodeDirect,
            suffix: inline_suffix,
            char_count: step.payload.chars().count(),
            latency_us: 2500,
            restore_scheduled: false,
            secret_wipe_secs: None,
            snapshot_truncated: false,
            uipi_manual_copy: false,
            target_process: decision.and_then(|d| d.process_name.clone()),
            message: format!("Kuyruk {}/{total} UTF-16 doğrudan yazıldı", idx + 1),
        };
        return Ok((outcome, snap, finished));
    }

    let req = crate::paste::PasteCommandInput {
        text: (*step.payload).clone(),
        is_sensitive: step.is_sensitive,
        suffix: Some(inline_suffix),
        plain_text_only: Some(true),
        // Prevent non-sensitive step N+1 from snapshotting and restoring step N's secret!
        restore_clipboard_override: if prev_clip_secret && !step.is_sensitive {
            Some(false)
        } else {
            None
        },
        secret_wipe_override_secs: step.secret_wipe_override_secs,
        use_live_clipboard: false,
        session_item_id: None,
        storage_item_id: None,
        note_id: None,
        template_inputs: None,
        force_clipboard_paste: None,
        skip_template_resolution: Some(true),
    };
    let mut outcome = paste_engine.execute_queue_paste(&req, decision)?;
    if !outcome.success {
        let snap = queue_mgr.record_step_failure(outcome.message.clone());
        return Ok((outcome, snap, false));
    }

    if inline_suffix == PasteSuffix::None {
        if let Some(d_ms) = step.delay_ms {
            std::thread::sleep(Duration::from_millis(u64::from(d_ms)));
        }
        let flow_key: AutomationFlowKey = eff_flow.into();
        if !matches!(flow_key, AutomationFlowKey::None) {
            send_flow_keys(flow_key).map_err(PanomError::Window)?;
        }
    }

    let touched_clip_secret = step.is_sensitive && outcome.method != PasteMethod::UnicodeDirect;
    let (snap, finished, _) = queue_mgr.mark_step_pasted(idx, target_hwnd, touched_clip_secret);
    outcome.message = if finished {
        format!("Kuyruk tamamlandı ({total}/{total})")
    } else {
        format!("Kuyruk {}/{total} yapıştırıldı", idx + 1)
    };
    Ok((outcome, snap, finished))
}

pub struct TabChainOptions {
    pub delay_ms: Option<u32>,
    pub target_hwnd: isize,
    pub target_process: Option<String>,
    pub target_control_type: i32,
    pub adapter_id: Option<String>,
    pub domain_hint: Option<String>,
    pub uipi_elevated: bool,
}

/// Runs a full automated multi-field `Tab` form chain with hardware hook atomic abort,
/// foreground verification before every paste/key, adaptive UIA focus settle, and single
/// clipboard snapshot/restore around the whole chain.
#[allow(clippy::too_many_lines)]
pub fn run_tab_chain(
    paste_engine: &PasteEngine,
    sticky_session: &StickyNoteSessionManager,
    queue_mgr: &PasteQueueManager,
    abort_epoch: &Arc<AtomicU64>,
    mut batch: PreparedAutomationBatch,
    opts: &TabChainOptions,
) -> PanomResult<TabChainOutcome> {
    if opts.uipi_elevated {
        return Err(PanomError::Window(
            "Hedef pencere Yönetici yetkili (UIPI): güvenlik gereği Tab zinciri enjekte edilemez"
                .to_owned(),
        ));
    }

    let t0 = Instant::now();
    let base_delay_ms = u64::from(opts.delay_ms.unwrap_or(90).clamp(25, 800));
    let total_steps = batch.steps.len();
    let target_root = resolve_root_hwnd(opts.target_hwnd);

    let cfg = paste_engine.telemetry().config;
    let max_bytes = usize::try_from(cfg.max_snapshot_mb)
        .unwrap_or(12)
        .saturating_mul(1024 * 1024);
    let saved_snapshot = if !batch.any_sensitive && cfg.restore_previous_clipboard {
        capture_snapshot(max_bytes).ok()
    } else {
        None
    };

    if target_root != 0 && !ensure_target_foreground(target_root) {
        return Err(PanomError::Window(
            "Hedef form penceresine odak verilemedi".to_owned(),
        ));
    }

    let initial_epoch = abort_epoch.load(Ordering::Acquire);
    let kbd_guard = TabChainKeyAbortGuard::arm(Arc::clone(abort_epoch));
    let should_abort = || abort_epoch.load(Ordering::Acquire) != initial_epoch;

    let mut steps_executed = 0_usize;
    let mut aborted_reason: Option<String> = None;
    let mut last_seq = current_sequence_number();
    let mut wrote_clipboard_any = false;
    let mut wrote_clipboard_secret = false;
    let mut last_method = PasteMethod::ClipboardCtrlV;
    let mut total_chars = 0_usize;
    let mut pasted_block_ids: Vec<String> = Vec::new();
    let mut used_ids: HashSet<String> = HashSet::new();

    for (step_idx, step) in batch.steps.iter().enumerate() {
        if should_abort() {
            aborted_reason = Some("Kullanıcı müdahalesi (klavye/fare) ile durduruldu".to_owned());
            break;
        }
        if target_root != 0 {
            let fg_now = current_foreground_root_hwnd();
            if fg_now != 0 && fg_now != target_root {
                aborted_reason = Some("Odak başka pencereye geçtiği için durduruldu".to_owned());
                break;
            }
        }

        // Re-verify UIA editability on every step after Tab shifts focus so we never paste onto buttons/readonly fields.
        let edit_probe = probe_focused_edit_state();
        if edit_probe.found && !edit_probe.is_editable {
            aborted_reason = Some(if edit_probe.is_readonly {
                "Tab sonraki hedefi salt-okunur alana taşıdığı için durduruldu".to_owned()
            } else {
                "Tab sonraki hedefi yazı yazılamayan kontrole taşıdığı için durduruldu".to_owned()
            });
            break;
        }
        let eff_sensitive = step.is_sensitive || edit_probe.is_password;
        let eff_ct = if step_idx == 0 {
            opts.target_control_type
        } else if edit_probe.found && edit_probe.control_type_id != 0 {
            edit_probe.control_type_id
        } else {
            0
        };
        let eff_adapter = if step_idx == 0 {
            opts.adapter_id.as_deref()
        } else {
            None
        };

        if step.select_all_first {
            let _ = send_select_all();
            std::thread::sleep(Duration::from_millis(12));
        }

        let mut injected_without_clip = false;
        if step.paste_mode == QueuePasteMode::UiaValue {
            match try_set_focused_uia_value(&step.payload) {
                Ok(true) => {
                    injected_without_clip = true;
                    last_method = PasteMethod::UnicodeDirect;
                }
                Ok(false) => {}
                Err(err) => {
                    aborted_reason = Some(err);
                    break;
                }
            }
        } else if step.paste_mode == QueuePasteMode::TypeUtf16 {
            if let Err(err) = inject_unicode_direct(&step.payload, PasteSuffix::None) {
                aborted_reason = Some(err);
                break;
            }
            injected_without_clip = true;
            last_method = PasteMethod::UnicodeDirect;
        }

        if !injected_without_clip {
            let method = resolve_paste_method(
                opts.target_process.as_deref(),
                eff_ct,
                eff_adapter,
                &step.payload,
                false,
                cfg.prefer_unicode_short,
                usize::try_from(cfg.unicode_max_chars).unwrap_or(16),
            );
            last_method = method;
            if method == PasteMethod::UnicodeDirect {
                if let Err(err) = inject_unicode_direct(&step.payload, PasteSuffix::None) {
                    aborted_reason = Some(err);
                    break;
                }
            } else {
                match write_automation_clipboard_text(&step.payload, eff_sensitive) {
                    Ok(seq) => {
                        last_seq = seq;
                        wrote_clipboard_any = true;
                        wrote_clipboard_secret |= eff_sensitive;
                    }
                    Err(err) => {
                        aborted_reason = Some(err);
                        break;
                    }
                }
                if let Err(err) = inject_shortcut_paste(method, PasteSuffix::None) {
                    aborted_reason = Some(err);
                    break;
                }
            }
        }

        steps_executed += 1;
        total_chars += step.payload.chars().count();
        if let Some(ref bid) = step.block_id
            && used_ids.insert(bid.clone())
        {
            pasted_block_ids.push(bid.clone());
        }

        // Wait briefly for target control to consume Ctrl+V BEFORE pressing Tab/Enter
        let explicit_delay = step.delay_ms.map(u64::from);
        let step_settle = explicit_delay.unwrap_or(0).max(base_delay_ms);
        if !injected_without_clip {
            let min_settle = explicit_delay.unwrap_or_else(|| step_settle.min(75));
            let max_settle = explicit_delay.unwrap_or_else(|| step_settle.min(90));
            match wait_for_focus_shift_or_abort(
                target_root,
                None,
                min_settle,
                max_settle,
                should_abort,
            ) {
                WaitAbortOutcome::Ready => {}
                WaitAbortOutcome::FocusChanged => {
                    aborted_reason =
                        Some("Odak başka pencereye geçtiği için durduruldu".to_owned());
                    break;
                }
                WaitAbortOutcome::UserInterrupted => {
                    aborted_reason =
                        Some("Kullanıcı müdahalesi (klavye/fare) ile durduruldu".to_owned());
                    break;
                }
            }
        } else if let Some(d_ms) = explicit_delay {
            match wait_for_focus_shift_or_abort(target_root, None, d_ms, d_ms, should_abort) {
                WaitAbortOutcome::Ready => {}
                WaitAbortOutcome::FocusChanged => {
                    aborted_reason =
                        Some("Odak başka pencereye geçtiği için durduruldu".to_owned());
                    break;
                }
                WaitAbortOutcome::UserInterrupted => {
                    aborted_reason =
                        Some("Kullanıcı müdahalesi (klavye/fare) ile durduruldu".to_owned());
                    break;
                }
            }
        }

        let flow_key: AutomationFlowKey = step.flow.into();
        if !matches!(flow_key, AutomationFlowKey::None) {
            if should_abort() {
                aborted_reason =
                    Some("Kullanıcı müdahalesi (klavye/fare) ile durduruldu".to_owned());
                break;
            }
            if target_root != 0 {
                let fg_now = current_foreground_root_hwnd();
                if fg_now != 0 && fg_now != target_root {
                    aborted_reason =
                        Some("Odak başka pencereye geçtiği için durduruldu".to_owned());
                    break;
                }
            }
            let pre_focus_hash = focused_runtime_id_hash();
            if let Err(err) = send_flow_keys(flow_key) {
                aborted_reason = Some(err);
                break;
            }
            let min_after_flow = explicit_delay.unwrap_or(18);
            match wait_for_focus_shift_or_abort(
                target_root,
                pre_focus_hash,
                min_after_flow,
                step_settle,
                should_abort,
            ) {
                WaitAbortOutcome::Ready => {}
                WaitAbortOutcome::FocusChanged => {
                    aborted_reason =
                        Some("Odak başka pencereye geçtiği için durduruldu".to_owned());
                    break;
                }
                WaitAbortOutcome::UserInterrupted => {
                    aborted_reason =
                        Some("Kullanıcı müdahalesi (klavye/fare) ile durduruldu".to_owned());
                    break;
                }
            }
        }
    }

    drop(kbd_guard);
    for step in &mut batch.steps {
        step.payload.zeroize();
        if let Some(ref mut tpl) = step.live_totp_template {
            tpl.zeroize();
        }
    }

    let mut restore_scheduled = false;
    let mut secret_wipe_secs = None;
    if (batch.any_sensitive || wrote_clipboard_secret) && wrote_clipboard_any {
        let wipe_secs = cfg.secret_clear_secs.clamp(5, 120);
        secret_wipe_secs = Some(wipe_secs);
        paste_engine.schedule_external_secret_wipe(last_seq, wipe_secs);
    } else if wrote_clipboard_any && let Some(snapshot) = saved_snapshot {
        restore_scheduled = true;
        let restore_wait =
            effective_restore_delay_ms(cfg.restore_delay_ms, total_chars, opts.target_process.as_deref());
        std::thread::sleep(Duration::from_millis(u64::from(restore_wait)));
        let _ = restore_snapshot_if_seq_matches(&snapshot, last_seq);
    }

    if let (Some(nid), Some(dom)) = (&batch.source_note_id, &opts.domain_hint)
        && aborted_reason.is_none()
    {
        let title = batch
            .source_title
            .as_deref()
            .unwrap_or("Çoklu Form")
            .to_owned();
        queue_mgr.record_domain_form_hint(dom, nid, &title, total_steps);
    }

    if let Some(ref nid) = batch.source_note_id
        && !pasted_block_ids.is_empty()
    {
        let title = batch.source_title.as_deref().unwrap_or_default();
        sticky_session.start_or_advance_many(
            nid,
            title,
            opts.target_process.as_deref(),
            opts.target_hwnd,
            &pasted_block_ids,
            &batch.all_block_ids,
            now_epoch_ms(),
        );
    }

    let completed_all = aborted_reason.is_none() && steps_executed == total_steps;
    let msg = match &aborted_reason {
        Some(reason) => {
            format!("Tab zinciri durduruldu ({steps_executed}/{total_steps}): {reason}")
        }
        None => format!("{steps_executed} alanlı form Tab zinciriyle dolduruldu"),
    };

    let paste_outcome = PasteOutcome {
        success: completed_all,
        method: last_method,
        suffix: PasteSuffix::Tab,
        char_count: total_chars,
        latency_us: u64::try_from(t0.elapsed().as_micros()).unwrap_or(0),
        restore_scheduled,
        secret_wipe_secs,
        snapshot_truncated: false,
        uipi_manual_copy: false,
        target_process: opts.target_process.clone(),
        message: msg,
    };
    paste_engine.record_external_outcome(&paste_outcome);

    Ok(TabChainOutcome {
        completed_all,
        steps_executed,
        total_steps,
        aborted_reason,
        paste_outcome,
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartFormFieldMatch {
    pub block_id: String,
    pub block_label: String,
    pub field_label: String,
    pub score: u8,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartFormFillOutcome {
    pub matched_count: usize,
    pub discovered_field_count: usize,
    pub matched_fields: Vec<SmartFormFieldMatch>,
    pub outcome: TabChainOutcome,
}

fn normalize_form_token(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        let mapped = match ch {
            'ş' | 'Ş' => 's',
            'ı' | 'İ' => 'i',
            'ğ' | 'Ğ' => 'g',
            'ü' | 'Ü' => 'u',
            'ö' | 'Ö' => 'o',
            'ç' | 'Ç' => 'c',
            c => c.to_ascii_lowercase(),
        };
        if mapped.is_ascii_alphanumeric() {
            out.push(mapped);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out.trim().to_owned()
}

fn form_semantic_bucket(norm: &str, is_password_hint: bool) -> Option<&'static str> {
    if is_password_hint {
        return Some("password");
    }
    let hay = norm;
    let buckets: &[(&str, &[&str])] = &[
        ("email", &["email", "eposta", "mail", "e posta"]),
        (
            "password",
            &["password", "sifre", "parola", "pass", "pwd", "passcode"],
        ),
        (
            "username",
            &["username", "kullanici", "user", "login", "handle"],
        ),
        ("otp", &["otp", "totp", "2fa", "dogrulama", "verification", "mfa"]),
        ("phone", &["phone", "telefon", "tel", "gsm", "mobile", "cep"]),
        ("iban", &["iban", "banka", "hesap no", "routing", "account"]),
        ("tax", &["tckn", "vkn", "vergi", "tax", "kimlik", "ssn"]),
        (
            "company",
            &["company", "sirket", "firma", "kurum", "organization", "org"],
        ),
        (
            "address",
            &["address", "adres", "street", "sokak", "sehir", "city", "zip", "posta kodu"],
        ),
        ("name", &["fullname", "ad soyad", "isim", "soyad", "firstname", "lastname"]),
    ];
    for &(bucket, kws) in buckets {
        if kws.iter().any(|kw| hay.contains(kw)) {
            return Some(bucket);
        }
    }
    None
}

fn score_step_against_field(
    step: &PreparedStepInput,
    field: &uia_bridge::UiaFormFieldInfo,
) -> u8 {
    let step_norm = normalize_form_token(&step.label);
    let field_combined = format!(
        "{} {} {}",
        field.name, field.automation_id, field.help_text
    );
    let field_norm = normalize_form_token(&field_combined);
    if step_norm.is_empty() && !field.is_password {
        return 0;
    }
    if !step_norm.is_empty() && !field_norm.is_empty() && step_norm == field_norm {
        return 100;
    }
    let step_bucket = form_semantic_bucket(&step_norm, step.is_sensitive && step.live_totp_template.is_none());
    let field_bucket = form_semantic_bucket(&field_norm, field.is_password);
    if let (Some(sb), Some(fb)) = (step_bucket, field_bucket)
        && sb == fb
    {
        return if field.is_password && step.is_sensitive {
            95
        } else {
            85
        };
    }
    if step.live_totp_template.is_some() && field_bucket == Some("otp") {
        return 90;
    }
    if !step_norm.is_empty() && !field_norm.is_empty() {
        let mut overlap = 0usize;
        for w in step_norm.split_whitespace() {
            if w.len() >= 2 && field_norm.split_whitespace().any(|fw| fw == w || fw.contains(w) || w.contains(fw)) {
                overlap += 1;
            }
        }
        if overlap > 0 {
            return 65;
        }
    }
    0
}

#[must_use]
pub fn match_and_reorder_batch(
    mut batch: PreparedAutomationBatch,
    fields: &[uia_bridge::UiaFormFieldInfo],
) -> (PreparedAutomationBatch, Vec<SmartFormFieldMatch>) {
    if fields.is_empty() || batch.steps.is_empty() {
        return (batch, Vec::new());
    }

    let n = batch.steps.len();
    let mut step_used = vec![false; n];
    let mut ordered_pairs: Vec<(usize, Option<SmartFormFieldMatch>)> = Vec::with_capacity(n);

    for field in fields {
        let mut best: Option<(usize, u8)> = None;
        for (idx, step) in batch.steps.iter().enumerate() {
            if step_used[idx] {
                continue;
            }
            let sc = score_step_against_field(step, field);
            if sc >= 65 && best.is_none_or(|(_, bsc)| sc > bsc) {
                best = Some((idx, sc));
            }
        }
        if let Some((best_idx, sc)) = best {
            step_used[best_idx] = true;
            let field_label = if !field.name.is_empty() {
                field.name.clone()
            } else if !field.help_text.is_empty() {
                field.help_text.clone()
            } else {
                field.automation_id.clone()
            };
            ordered_pairs.push((
                best_idx,
                Some(SmartFormFieldMatch {
                    block_id: batch.steps[best_idx]
                        .block_id
                        .clone()
                        .unwrap_or_else(|| format!("step-{best_idx}")),
                    block_label: batch.steps[best_idx].label.clone(),
                    field_label,
                    score: sc,
                }),
            ));
        }
    }

    if ordered_pairs.is_empty() {
        return (batch, Vec::new());
    }

    for (idx, used) in step_used.iter().enumerate() {
        if !*used {
            ordered_pairs.push((idx, None));
        }
    }

    let mut original_opts: Vec<Option<PreparedStepInput>> =
        batch.steps.into_iter().map(Some).collect();
    let mut reordered = Vec::with_capacity(n);
    let mut matches = Vec::new();
    for (idx, m) in ordered_pairs {
        if let Some(step) = original_opts[idx].take() {
            reordered.push(step);
        }
        if let Some(matched) = m {
            matches.push(matched);
        }
    }
    let last_idx = reordered.len().saturating_sub(1);
    for (idx, s) in reordered.iter_mut().enumerate() {
        if !s.flow_explicit {
            s.flow = if idx < last_idx {
                QueueFlowAction::Tab(1)
            } else {
                QueueFlowAction::NoTab
            };
        }
    }
    batch.steps = reordered;
    (batch, matches)
}

#[cfg(test)]
mod smart_form_tests {
    use super::*;

    #[test]
    fn match_and_reorder_batch_aligns_blocks_to_uia_field_order() {
        let make_step = |id: &str, label: &str, sensitive: bool| PreparedStepInput {
            block_id: Some(id.to_owned()),
            label: label.to_owned(),
            payload: Zeroizing::new(format!("val-{id}")),
            live_totp_template: None,
            is_sensitive: sensitive,
            secret_wipe_override_secs: None,
            paste_mode: QueuePasteMode::Auto,
            select_all_first: false,
            flow: QueueFlowAction::Tab(1),
            flow_explicit: false,
            delay_ms: None,
        };
        let batch = PreparedAutomationBatch {
            source_note_id: Some("n1".to_owned()),
            source_title: Some("Login".to_owned()),
            all_block_ids: vec!["b1".to_owned(), "b2".to_owned(), "b3".to_owned()],
            prompt_inputs: HashMap::new(),
            resolved_tpl_count: 0,
            any_sensitive: true,
            steps: vec![
                make_step("b1", "Şifre", true),
                make_step("b2", "E-posta", false),
                make_step("b3", "Notlar", false),
            ],
        };
        let fields = vec![
            uia_bridge::UiaFormFieldInfo {
                name: "Email Address".to_owned(),
                automation_id: "email_input".to_owned(),
                help_text: String::new(),
                control_type_id: 50004,
                is_password: false,
            },
            uia_bridge::UiaFormFieldInfo {
                name: "Password".to_owned(),
                automation_id: "pwd".to_owned(),
                help_text: String::new(),
                control_type_id: 50004,
                is_password: true,
            },
        ];

        let (reordered, matches) = match_and_reorder_batch(batch, &fields);
        assert_eq!(matches.len(), 2);
        assert_eq!(reordered.steps[0].block_id.as_deref(), Some("b2"));
        assert_eq!(reordered.steps[1].block_id.as_deref(), Some("b1"));
        assert_eq!(reordered.steps[2].block_id.as_deref(), Some("b3"));
        assert_eq!(reordered.steps[2].flow, QueueFlowAction::NoTab);
    }
}
