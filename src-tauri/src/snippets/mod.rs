pub mod hook_win32;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use crate::error::{PanomError, PanomResult};
use crate::storage::{
    SnippetDeleteMode, SnippetPasteMode, SnippetRuntimeEntry, SnippetTriggerMode, StorageEngine,
};
use crate::totp::TotpConfig;
use crate::transforms::core_ops::to_lower_tr;
use crate::transforms::template_vars::{TemplateResolveContext, resolve_template_vars};

pub const SNIPPETS_CONFIG_FILENAME: &str = "snippets_config.json";
pub const AUTO_UNDO_WINDOW_MS: u64 = 8_000;
const RING_CAP: usize = 64;

const fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SnippetsConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub auto_undo_on_backspace: bool,
    #[serde(default = "default_true")]
    pub prefer_shift_left_in_browsers: bool,
}

impl Default for SnippetsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            auto_undo_on_backspace: true,
            prefer_shift_left_in_browsers: true,
        }
    }
}

impl SnippetsConfig {
    #[must_use]
    pub fn load_from_dir(dir: &Path) -> Self {
        let path = dir.join(SNIPPETS_CONFIG_FILENAME);
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str::<Self>(&raw).unwrap_or_default()
    }

    pub fn save_to_dir(self, dir: &Path) -> PanomResult<()> {
        fs::create_dir_all(dir).map_err(PanomError::Io)?;
        let path = dir.join(SNIPPETS_CONFIG_FILENAME);
        let tmp = dir.join(format!("{SNIPPETS_CONFIG_FILENAME}.{}.tmp", std::process::id()));
        let json = serde_json::to_string_pretty(&self)
            .map_err(|e| PanomError::Config(format!("Snippets config serileştirme hatası: {e}")))?;
        fs::write(&tmp, json).map_err(PanomError::Io)?;
        fs::rename(&tmp, &path).map_err(PanomError::Io)
    }
}

/// Fixed-capacity RAM-only `64`-char ring buffer; NEVER persists keystrokes to disk or logs.
pub struct TypingRing {
    buf: Zeroizing<[char; RING_CAP]>,
    len: usize,
}

impl Default for TypingRing {
    fn default() -> Self {
        Self {
            buf: Zeroizing::new(['\0'; RING_CAP]),
            len: 0,
        }
    }
}

impl TypingRing {
    pub fn clear(&mut self) {
        for slot in self.buf.iter_mut() {
            *slot = '\0';
        }
        self.len = 0;
    }

    pub fn push_char(&mut self, ch: char) {
        if self.len < RING_CAP {
            self.buf[self.len] = ch;
            self.len += 1;
        } else {
            self.buf.copy_within(1..RING_CAP, 0);
            self.buf[RING_CAP - 1] = ch;
        }
    }

    pub fn pop_backspace(&mut self) {
        if self.len > 0 {
            self.len -= 1;
            self.buf[self.len] = '\0';
        }
    }

    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    #[cfg_attr(not(test), allow(dead_code))]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[must_use]
    pub fn char_at_rev(&self, rev_idx: usize) -> Option<char> {
        if rev_idx >= self.len {
            return None;
        }
        Some(self.buf[self.len - 1 - rev_idx])
    }
}

#[derive(Default)]
struct TrieNode {
    children: HashMap<char, usize>,
    terminals: Vec<usize>,
}

/// Reverse Suffix Trie matching trailing characters in `O(L)` (`L <= max_trigger_chars`), zero per-keystroke heap alloc.
#[derive(Default)]
pub struct ReverseTrie {
    nodes: Vec<TrieNode>,
    max_len: usize,
}

impl Drop for ReverseTrie {
    fn drop(&mut self) {
        self.nodes.clear();
        self.max_len = 0;
    }
}

impl ReverseTrie {
    #[must_use]
    pub fn build(entries: &[SnippetRuntimeEntry]) -> Self {
        let mut nodes = vec![TrieNode::default()];
        let mut max_len = 0_usize;
        for (entry_idx, entry) in entries.iter().enumerate() {
            let mut rev_chars: Vec<char> = entry
                .trigger
                .chars()
                .map(crate::storage::snippets::fold_trigger_char)
                .collect();
            max_len = max_len.max(rev_chars.len());
            rev_chars.reverse();
            let mut cur = 0_usize;
            for ch in rev_chars {
                let next = if let Some(&existing) = nodes[cur].children.get(&ch) {
                    existing
                } else {
                    let nid = nodes.len();
                    nodes.push(TrieNode::default());
                    nodes[cur].children.insert(ch, nid);
                    nid
                };
                cur = next;
            }
            nodes[cur].terminals.push(entry_idx);
        }
        Self { nodes, max_len }
    }

    /// Walks backwards from the end of `ring` (skipping `skip_tail` boundary chars if triggered on Space/punctuation),
    /// returning `(matched_char_len, candidate_entry_indices)` for the longest valid boundary match.
    #[must_use]
    pub fn find_longest_match(
        &self,
        ring: &TypingRing,
        skip_tail: usize,
        entries: &[SnippetRuntimeEntry],
        only_boundary_mode: bool,
    ) -> Option<(usize, Vec<usize>)> {
        if self.nodes.is_empty() || ring.len() <= skip_tail {
            return None;
        }
        let mut cur = 0_usize;
        let mut best: Option<(usize, Vec<usize>)> = None;
        let avail = (ring.len() - skip_tail).min(self.max_len);

        for depth in 0..avail {
            let Some(ch) = ring.char_at_rev(skip_tail + depth) else {
                break;
            };
            let low = crate::storage::snippets::fold_trigger_char(ch);
            let Some(&next) = self.nodes[cur].children.get(&low) else {
                break;
            };
            cur = next;
            let matched_len = depth + 1;
            if !self.nodes[cur].terminals.is_empty() {
                let prev_char = ring.char_at_rev(skip_tail + matched_len);
                // Enforce boundary before trigger: alphanumeric words require non-alnum prefix,
                // and punctuation-prefixed triggers (e.g. `;iban`) cannot attach mid-word (`foo;iban`).
                let boundary_ok = match entries[self.nodes[cur].terminals[0]].trigger.chars().next() {
                    Some(_) => prev_char.is_none_or(|pc| !pc.is_alphanumeric()),
                    None => false,
                };
                if !boundary_ok {
                    continue;
                }
                let matching_ids: Vec<usize> = self.nodes[cur]
                    .terminals
                    .iter()
                    .copied()
                    .filter(|&idx| {
                        let e = &entries[idx];
                        if only_boundary_mode {
                            e.trigger_mode == SnippetTriggerMode::Boundary
                        } else {
                            e.trigger_mode == SnippetTriggerMode::Instant
                        }
                    })
                    .collect();
                if !matching_ids.is_empty() {
                    best = Some((matched_len, matching_ids));
                }
            }
        }
        best
    }
}

#[derive(Debug, Clone)]
pub enum MatchDecision {
    None,
    Exact {
        delete_chars: usize,
        entry: SnippetRuntimeEntry,
        trailing_char: Option<char>,
    },
    Ambiguous {
        delete_chars: usize,
        trigger: String,
        candidates: Vec<SnippetRuntimeEntry>,
        trailing_char: Option<char>,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnippetMatchCandidateSummary {
    pub id: String,
    pub trigger: String,
    pub title: String,
    pub preview: String,
    pub category: String,
    pub is_locked: bool,
    pub paste_mode: SnippetPasteMode,
    pub delete_mode: SnippetDeleteMode,
    pub has_prompt: bool,
    pub has_cursor_marker: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SnippetPickerSession {
    pub active: bool,
    pub trigger: String,
    pub delete_chars: usize,
    pub trailing_space: bool,
    pub trailing_char: Option<char>,
    pub target_hwnd: isize,
    pub target_process: Option<String>,
    pub target_domain: Option<String>,
    pub candidates: Vec<SnippetMatchCandidateSummary>,
    pub prompt_fields: Vec<String>,
    pub prompt_snippet_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ResolvedSnippetPayload {
    pub text: Zeroizing<String>,
    pub cursor_left_steps: Option<usize>,
    pub after_cursor_chars: usize,
    pub is_sensitive: bool,
    pub secret_wipe_secs: Option<u32>,
    pub unresolved_prompts: Vec<String>,
    pub inserted_visible_chars: usize,
}

#[derive(Debug, Clone)]
pub struct AutoUndoEntry {
    pub expires_at: Instant,
    pub expires_epoch_ms: u64,
    pub target_hwnd: isize,
    pub inserted_visible_chars: usize,
    pub after_cursor_chars: usize,
    pub original_trigger: Zeroizing<String>,
    pub trailing_char: Option<char>,
    pub use_shift_left: bool,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnippetEngineTelemetry {
    pub enabled: bool,
    pub hook_active: bool,
    pub active_snippet_count: usize,
    pub expansion_count: u64,
    pub auto_undo_count: u64,
    pub suppressed_password_count: u64,
    pub suppressed_ime_count: u64,
    pub suppressed_blacklist_count: u64,
    pub last_latency_us: u64,
    pub config: SnippetsConfig,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnippetSandboxTestOutcome {
    pub matched: bool,
    pub trigger: Option<String>,
    pub ambiguous_count: usize,
    pub output_text: String,
    pub cursor_pos: Option<usize>,
    pub is_sensitive: bool,
    pub unresolved_prompts: Vec<String>,
    pub delete_chars: usize,
    pub elapsed_us: u64,
}

fn score_context_candidate(
    entry: &SnippetRuntimeEntry,
    domain: Option<&str>,
    process: Option<&str>,
) -> i32 {
    let norm_dom = domain
        .map(|d| crate::context::browser_url::to_registrable_domain(&d.trim().to_ascii_lowercase()))
        .filter(|d| !d.is_empty());
    let norm_proc = process
        .map(|p| p.trim().to_ascii_lowercase())
        .filter(|p| !p.is_empty());

    let mut score = 0_i32;
    if !entry.target_domains.is_empty() {
        let Some(ref dom) = norm_dom else {
            return -1000;
        };
        if entry.target_domains.iter().any(|d| d == dom) {
            score += 100;
        } else {
            return -1000;
        }
    }
    if !entry.target_apps.is_empty() {
        let Some(ref proc) = norm_proc else {
            return -1000;
        };
        if entry.target_apps.iter().any(|a| a == proc) {
            score += 60;
        } else {
            return -1000;
        }
    }
    score
}

#[must_use]
pub fn match_buffer_suffix(
    ring: &TypingRing,
    trie: &ReverseTrie,
    entries: &[SnippetRuntimeEntry],
    boundary_char: Option<char>,
    domain: Option<&str>,
    process: Option<&str>,
) -> MatchDecision {
    let trailing_char = boundary_char;
    let only_boundary = boundary_char.is_some();
    let skip_tail = usize::from(only_boundary);

    let Some((trig_len, candidate_idxs)) =
        trie.find_longest_match(ring, skip_tail, entries, only_boundary)
    else {
        return MatchDecision::None;
    };

    let mut scored: Vec<(i32, &SnippetRuntimeEntry)> = candidate_idxs
        .iter()
        .filter_map(|&idx| {
            let e = &entries[idx];
            let s = score_context_candidate(e, domain, process);
            if s < 0 { None } else { Some((s, e)) }
        })
        .collect();

    if scored.is_empty() {
        return MatchDecision::None;
    }

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.use_count.cmp(&a.1.use_count)));
    let top_score = scored[0].0;
    let top_group: Vec<SnippetRuntimeEntry> = scored
        .iter()
        .filter(|(s, _)| *s == top_score)
        .map(|(_, e)| (*e).clone())
        .collect();

    let delete_chars = trig_len + usize::from(only_boundary);
    if top_group.len() == 1 {
        MatchDecision::Exact {
            delete_chars,
            entry: top_group[0].clone(),
            trailing_char,
        }
    } else {
        MatchDecision::Ambiguous {
            delete_chars,
            trigger: (*top_group[0].trigger).clone(),
            candidates: top_group,
            trailing_char,
        }
    }
}

/// Resolves `FAZ-09` dynamic template vars + `{{imleç}}` (`{{cursor}}`) cursor offset cleanly.
pub fn resolve_snippet_expansion(
    entry: &SnippetRuntimeEntry,
    storage: Option<&Arc<StorageEngine>>,
    totp_cfg: Option<&TotpConfig>,
    inputs: &HashMap<String, String>,
    trailing_char: Option<char>,
    preview_mode: bool,
) -> PanomResult<ResolvedSnippetPayload> {
    let ctx = TemplateResolveContext {
        storage,
        totp_cfg,
        now_local: None,
        unix_secs: None,
        clipboard_override: None,
        inputs,
        preview_mode,
    };
    let mut tpl_out = resolve_template_vars(&entry.expansion, &ctx)?;
    let unresolved = std::mem::take(&mut tpl_out.unresolved_prompts);
    let is_sensitive = entry.is_locked || tpl_out.is_sensitive;
    let secret_wipe_secs = if entry.is_locked && tpl_out.secret_wipe_secs_hint.is_none() {
        Some(30)
    } else {
        tpl_out.secret_wipe_secs_hint
    };

    let mut clean_text = strip_cursor_marker(&tpl_out.text);
    if let Some((mut before, mut after)) = clean_text.take() {
        tpl_out.text.zeroize();
        let append_ch = match trailing_char {
            Some(' ') if !after.ends_with(' ') && !after.ends_with('\n') => Some(' '),
            Some(ch) if ch != ' ' => Some(ch),
            _ => None,
        };
        let mut final_str = Zeroizing::new(format!("{before}{after}"));
        let mut after_chars = after.replace("\r\n", "\n").chars().count();
        before.zeroize();
        after.zeroize();
        if let Some(ch) = append_ch {
            final_str.push(ch);
            after_chars += 1;
        }
        let inserted_visible_chars = final_str.replace("\r\n", "\n").chars().count();
        Ok(ResolvedSnippetPayload {
            text: final_str,
            cursor_left_steps: Some(after_chars),
            after_cursor_chars: after_chars,
            is_sensitive,
            secret_wipe_secs,
            unresolved_prompts: unresolved,
            inserted_visible_chars,
        })
    } else {
        let mut final_str = Zeroizing::new(String::new());
        match trailing_char {
            Some(' ') if !tpl_out.text.ends_with(' ') && !tpl_out.text.ends_with('\n') => {
                tpl_out.text.push(' ');
            }
            Some(ch) if ch != ' ' => {
                tpl_out.text.push(ch);
            }
            _ => {}
        }
        std::mem::swap(&mut *final_str, &mut tpl_out.text);
        tpl_out.text.zeroize();
        let inserted_visible_chars = final_str.replace("\r\n", "\n").chars().count();
        Ok(ResolvedSnippetPayload {
            text: final_str,
            cursor_left_steps: None,
            after_cursor_chars: 0,
            is_sensitive,
            secret_wipe_secs,
            unresolved_prompts: unresolved,
            inserted_visible_chars,
        })
    }
}

fn strip_cursor_marker(raw: &str) -> Option<(String, String)> {
    let mut pos = 0_usize;
    while let Some(rel_open) = raw[pos..].find("{{") {
        let open_idx = pos + rel_open;
        let after_open = &raw[open_idx + 2..];
        let Some(rel_close) = after_open.find("}}") else {
            break;
        };
        let inner = after_open[..rel_close].trim();
        let low = to_lower_tr(inner);
        if matches!(low.as_str(), "imleç" | "imlec" | "cursor") {
            let before = raw[..open_idx].to_owned();
            let after = after_open[rel_close + 2..].to_owned();
            return Some((before, after));
        }
        pos = open_idx + 2 + rel_close + 2;
    }
    None
}

struct SnippetIndexState {
    entries: Vec<SnippetRuntimeEntry>,
    trie: ReverseTrie,
    config: SnippetsConfig,
    picker_session: Option<SnippetPickerSession>,
    auto_undo: Option<AutoUndoEntry>,
}

pub struct SnippetEngine {
    index: Arc<Mutex<SnippetIndexState>>,
    enabled_atomic: Arc<AtomicBool>,
    hook_active: Arc<AtomicBool>,
    expansion_count: Arc<AtomicU64>,
    auto_undo_count: Arc<AtomicU64>,
    suppressed_password_count: Arc<AtomicU64>,
    suppressed_ime_count: Arc<AtomicU64>,
    suppressed_blacklist_count: Arc<AtomicU64>,
    last_latency_us: Arc<AtomicU64>,
    hook: Mutex<hook_win32::Win32SnippetHook>,
}

impl SnippetEngine {
    #[must_use]
    pub fn new(config: SnippetsConfig) -> Self {
        let enabled = config.enabled;
        Self {
            index: Arc::new(Mutex::new(SnippetIndexState {
                entries: Vec::new(),
                trie: ReverseTrie::default(),
                config,
                picker_session: None,
                auto_undo: None,
            })),
            enabled_atomic: Arc::new(AtomicBool::new(enabled)),
            hook_active: Arc::new(AtomicBool::new(false)),
            expansion_count: Arc::new(AtomicU64::new(0)),
            auto_undo_count: Arc::new(AtomicU64::new(0)),
            suppressed_password_count: Arc::new(AtomicU64::new(0)),
            suppressed_ime_count: Arc::new(AtomicU64::new(0)),
            suppressed_blacklist_count: Arc::new(AtomicU64::new(0)),
            last_latency_us: Arc::new(AtomicU64::new(0)),
            hook: Mutex::new(hook_win32::Win32SnippetHook::default()),
        }
    }

    pub fn sync_from_storage(
        &self,
        storage: &StorageEngine,
        app_handle: Option<tauri::AppHandle>,
    ) -> PanomResult<()> {
        let active_profile = app_handle
            .as_ref()
            .and_then(tauri::Manager::try_state::<crate::state::AppState>)
            .map_or_else(
                || {
                    storage
                        .get_active_profile_id()
                        .unwrap_or_else(|_| "all".to_owned())
                },
                |st| st.system_runtime.active_profile_id(),
            );
        let mut runtime_entries = storage.list_active_runtime_snippets()?;
        runtime_entries.retain(|e| {
            crate::storage::profiles::matches_active_profile(
                e.profile_id.as_deref(),
                &active_profile,
            )
        });
        let new_trie = ReverseTrie::build(&runtime_entries);
        let entry_count = runtime_entries.len();
        let enabled = {
            let mut g = self
                .index
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            g.entries = runtime_entries;
            g.trie = new_trie;
            g.config.enabled
        };
        self.enabled_atomic.store(enabled, Ordering::Release);

        let want_hook = enabled && entry_count > 0;
        let mut h = self
            .hook
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if want_hook && let Some(app) = app_handle {
            h.ensure_started(
                app,
                &self.index,
                &hook_win32::SnippetHookCounters {
                    hook_active: Arc::clone(&self.hook_active),
                    expansion_count: Arc::clone(&self.expansion_count),
                    auto_undo_count: Arc::clone(&self.auto_undo_count),
                    suppressed_password_count: Arc::clone(&self.suppressed_password_count),
                    suppressed_ime_count: Arc::clone(&self.suppressed_ime_count),
                    suppressed_blacklist_count: Arc::clone(&self.suppressed_blacklist_count),
                    last_latency_us: Arc::clone(&self.last_latency_us),
                },
            );
        } else if !want_hook {
            h.stop();
            self.hook_active.store(false, Ordering::Release);
        }
        Ok(())
    }

    pub fn update_config(
        &self,
        cfg: SnippetsConfig,
        data_dir: &Path,
        storage: &StorageEngine,
        app_handle: Option<tauri::AppHandle>,
    ) -> PanomResult<SnippetEngineTelemetry> {
        cfg.save_to_dir(data_dir)?;
        {
            let mut g = self
                .index
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            g.config = cfg;
            if !cfg.enabled {
                g.picker_session = None;
                if let Some(mut au) = g.auto_undo.take() {
                    au.original_trigger.zeroize();
                }
                hook_win32::sync_auto_undo_atomic(None);
            }
        }
        self.enabled_atomic.store(cfg.enabled, Ordering::Release);
        self.sync_from_storage(storage, app_handle)?;
        Ok(self.telemetry())
    }

    #[must_use]
    pub fn telemetry(&self) -> SnippetEngineTelemetry {
        let g = self
            .index
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        SnippetEngineTelemetry {
            enabled: g.config.enabled,
            hook_active: self.hook_active.load(Ordering::Acquire),
            active_snippet_count: g.entries.len(),
            expansion_count: self.expansion_count.load(Ordering::Acquire),
            auto_undo_count: self.auto_undo_count.load(Ordering::Acquire),
            suppressed_password_count: self.suppressed_password_count.load(Ordering::Acquire),
            suppressed_ime_count: self.suppressed_ime_count.load(Ordering::Acquire),
            suppressed_blacklist_count: self.suppressed_blacklist_count.load(Ordering::Acquire),
            last_latency_us: self.last_latency_us.load(Ordering::Acquire),
            config: g.config,
        }
    }

    #[must_use]
    pub fn picker_session(&self) -> SnippetPickerSession {
        let g = self
            .index
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        g.picker_session.clone().unwrap_or_default()
    }

    pub fn set_picker_session(&self, session: Option<SnippetPickerSession>) {
        let mut g = self
            .index
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        g.picker_session = session;
    }

    pub fn clear_sensitive_session(&self) {
        let mut g = self
            .index
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        g.picker_session = None;
        if let Some(mut au) = g.auto_undo.take() {
            au.original_trigger.zeroize();
        }
        hook_win32::sync_auto_undo_atomic(None);
        let had_locked = g.entries.iter().any(|e| e.is_locked);
        if had_locked {
            for e in &mut g.entries {
                if e.is_locked {
                    e.trigger.zeroize();
                    e.title.zeroize();
                    e.expansion.zeroize();
                }
            }
            g.entries.retain(|e| !e.is_locked);
            g.trie = ReverseTrie::build(&g.entries);
        }
        hook_win32::notify_ring_reset();
    }

    pub fn touch_in_memory_use_count(&self, id: &str) {
        let mut g = self
            .index
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(e) = g.entries.iter_mut().find(|entry| entry.id == id) {
            e.use_count = e.use_count.saturating_add(1);
        }
    }

    #[must_use]
    pub fn find_entry_by_id(&self, id: &str) -> Option<SnippetRuntimeEntry> {
        let g = self
            .index
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        g.entries.iter().find(|e| e.id == id).cloned()
    }

    pub fn stop_hook(&self) {
        self.clear_sensitive_session();
        let mut h = self
            .hook
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        h.stop();
        self.hook_active.store(false, Ordering::Release);
    }

    pub fn record_auto_undo(&self, mut entry: AutoUndoEntry) {
        let mut g = self
            .index
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if g.config.auto_undo_on_backspace {
            hook_win32::sync_auto_undo_atomic(Some(&entry));
            g.auto_undo = Some(entry);
        } else {
            entry.original_trigger.zeroize();
            hook_win32::sync_auto_undo_atomic(None);
        }
    }

    pub fn execute_picker_choice(
        &self,
        snippet_id: &str,
        storage: Option<&Arc<StorageEngine>>,
        totp_cfg: Option<&TotpConfig>,
        paste_engine: Option<&crate::paste::PasteEngine>,
        inputs: &HashMap<String, String>,
    ) -> PanomResult<Option<SnippetPickerSession>> {
        let session = self.picker_session();
        if !session.active {
            return Err(PanomError::Config(
                "Etkin kısaltma seçicisi bulunamadı.".to_owned(),
            ));
        }
        let entry = self.find_entry_by_id(snippet_id).ok_or_else(|| {
            PanomError::Database(format!("Seçilen kısaltma bulunamadı: {snippet_id}"))
        })?;
        let effective_trailing = session.trailing_char.or(session.trailing_space.then_some(' '));
        let resolved = resolve_snippet_expansion(
            &entry,
            storage,
            totp_cfg,
            inputs,
            effective_trailing,
            false,
        )?;
        if !resolved.unresolved_prompts.is_empty() {
            let updated = SnippetPickerSession {
                prompt_fields: resolved.unresolved_prompts,
                prompt_snippet_id: Some(entry.id),
                ..session
            };
            self.set_picker_session(Some(updated.clone()));
            return Ok(Some(updated));
        }

        let prefer_shift_left = {
            let g = self
                .index
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            g.config.prefer_shift_left_in_browsers
        };
        let use_shift_left = hook_win32::resolve_use_shift_left(
            entry.delete_mode,
            prefer_shift_left,
            session.target_process.as_deref(),
        );

        hook_win32::perform_snippet_replacement_direct(
            session.target_hwnd,
            session.target_process.as_deref(),
            session.delete_chars,
            &entry,
            &resolved,
            prefer_shift_left,
            paste_engine,
        )?;
        self.expansion_count.fetch_add(1, Ordering::AcqRel);
        self.touch_in_memory_use_count(&entry.id);
        if let Some(st) = storage {
            let _ = st.touch_snippet_used(&entry.id);
        }
        self.record_auto_undo(AutoUndoEntry {
            expires_at: Instant::now() + Duration::from_millis(AUTO_UNDO_WINDOW_MS),
            expires_epoch_ms: hook_win32::now_epoch_ms_u64() + AUTO_UNDO_WINDOW_MS,
            target_hwnd: session.target_hwnd,
            inserted_visible_chars: resolved.inserted_visible_chars,
            after_cursor_chars: resolved.after_cursor_chars,
            original_trigger: entry.trigger.clone(),
            trailing_char: effective_trailing,
            use_shift_left,
        });
        self.set_picker_session(None);
        Ok(None)
    }

    #[allow(clippy::too_many_lines)]
    pub fn simulate_sandbox_test(
        &self,
        storage: Option<&Arc<StorageEngine>>,
        totp_cfg: Option<&TotpConfig>,
        typed_text: &str,
        domain: Option<&str>,
        process: Option<&str>,
        inputs: &HashMap<String, String>,
    ) -> PanomResult<SnippetSandboxTestOutcome> {
        let start = Instant::now();
        let g = self
            .index
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut ring = TypingRing::default();
        let mut last_match = MatchDecision::None;

        for ch in typed_text.chars() {
            let is_boundary = matches!(ch, ' ' | ',' | '.' | '!' | '?');
            ring.push_char(ch);
            let decision = match_buffer_suffix(
                &ring,
                &g.trie,
                &g.entries,
                if is_boundary { Some(ch) } else { None },
                domain,
                process,
            );
            if !matches!(decision, MatchDecision::None) {
                last_match = decision;
                break;
            }
        }
        let entries_snap = g.entries.clone();
        drop(g);

        let elapsed_us = u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX);
        match last_match {
            MatchDecision::None => Ok(SnippetSandboxTestOutcome {
                matched: false,
                trigger: None,
                ambiguous_count: 0,
                output_text: typed_text.to_owned(),
                cursor_pos: None,
                is_sensitive: false,
                unresolved_prompts: Vec::new(),
                delete_chars: 0,
                elapsed_us,
            }),
            MatchDecision::Exact {
                delete_chars,
                entry,
                trailing_char,
            } => {
                let res = resolve_snippet_expansion(
                    &entry,
                    storage,
                    totp_cfg,
                    inputs,
                    trailing_char,
                    true,
                )?;
                let prefix_chars = typed_text
                    .chars()
                    .take(ring.len().saturating_sub(delete_chars))
                    .collect::<String>();
                let full_out = if res.is_sensitive {
                    format!("{prefix_chars}•••••• (Gizli şablon)")
                } else {
                    format!("{prefix_chars}{}", res.text.as_str())
                };
                let cursor_pos = if res.is_sensitive {
                    None
                } else {
                    res.cursor_left_steps
                        .map(|left| full_out.chars().count().saturating_sub(left))
                };
                Ok(SnippetSandboxTestOutcome {
                    matched: true,
                    trigger: Some((*entry.trigger).clone()),
                    ambiguous_count: 1,
                    output_text: full_out,
                    cursor_pos,
                    is_sensitive: res.is_sensitive,
                    unresolved_prompts: res.unresolved_prompts,
                    delete_chars,
                    elapsed_us,
                })
            }
            MatchDecision::Ambiguous {
                delete_chars,
                trigger,
                candidates,
                trailing_char,
            } => {
                let first = &candidates[0];
                let res = resolve_snippet_expansion(
                    first,
                    storage,
                    totp_cfg,
                    inputs,
                    trailing_char,
                    true,
                )?;
                let any_sens = candidates.iter().any(|c| c.is_locked) || res.is_sensitive;
                let prefix_chars = typed_text
                    .chars()
                    .take(ring.len().saturating_sub(delete_chars))
                    .collect::<String>();
                let full_out = if any_sens {
                    format!("{prefix_chars}•••••• (Gizli şablon)")
                } else {
                    format!("{prefix_chars}{}", res.text.as_str())
                };
                let cursor_pos = if any_sens {
                    None
                } else {
                    res.cursor_left_steps
                        .map(|left| full_out.chars().count().saturating_sub(left))
                };
                let _ = entries_snap;
                Ok(SnippetSandboxTestOutcome {
                    matched: true,
                    trigger: Some(trigger),
                    ambiguous_count: candidates.len(),
                    output_text: full_out,
                    cursor_pos,
                    is_sensitive: any_sens,
                    unresolved_prompts: res.unresolved_prompts,
                    delete_chars,
                    elapsed_us,
                })
            }
        }
    }
}

pub(crate) fn summary_from_entry(e: &SnippetRuntimeEntry) -> SnippetMatchCandidateSummary {
    let has_prompt = !crate::transforms::template_vars::extract_template_prompts(&e.expansion).is_empty();
    let has_cursor_marker = e.expansion.contains("{{imleç}}")
        || e.expansion.to_ascii_lowercase().contains("{{cursor}}")
        || e.expansion.to_ascii_lowercase().contains("{{imlec}}");
    let low_exp = e.expansion.to_ascii_lowercase();
    let has_secret_tpl = low_exp.contains("{{totp:")
        || low_exp.contains("{{rastgele_sifre:")
        || low_exp.contains("{{random_pass:");
    let preview = if e.is_locked || has_secret_tpl {
        "•••••• (Gizli şablon)".to_owned()
    } else {
        let cleaned = e
            .expansion
            .replace("{{imleç}}", "|")
            .replace("{{cursor}}", "|")
            .replace(['\r', '\n'], " ");
        let chars: Vec<char> = cleaned.chars().take(64).collect();
        if cleaned.chars().count() > 64 {
            format!("{}…", chars.into_iter().collect::<String>())
        } else {
            chars.into_iter().collect()
        }
    };
    SnippetMatchCandidateSummary {
        id: e.id.clone(),
        trigger: (*e.trigger).clone(),
        title: (*e.title).clone(),
        preview,
        category: e.category.clone(),
        is_locked: e.is_locked,
        paste_mode: e.paste_mode,
        delete_mode: e.delete_mode,
        has_prompt,
        has_cursor_marker,
    }
}
