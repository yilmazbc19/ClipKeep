pub mod browser_url;
pub mod providers;
pub mod ranker;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::detection::{DetectionDecision, FieldKind};
use crate::error::PanomResult;
use crate::storage::{StorageEngine, now_epoch_ms};

use self::browser_url::to_registrable_domain;
use self::providers::{
    BrowserDomainProvider, ContextSignalProvider, IdeWorkspaceProvider, RawTargetSignals,
    TurkishFinanceFormProvider,
};
use self::ranker::{
    CONTEXT_CONFIG_FILENAME, ContextConfig, ContextIntent, ContextSimulationInput, ContextSnapshot,
    RankedContextResponse, build_affinity_keys, rank_candidates_with_totp,
};
use crate::totp::TotpConfig;

#[cfg(test)]
mod tests;

const EVAL_CACHE_TTL: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, PartialEq)]
struct EvalCacheKey {
    target_hwnd: isize,
    process_name: Option<String>,
    window_title: Option<String>,
    field_label: Option<String>,
    aria_role: Option<String>,
    automation_id: Option<String>,
    help_text: Option<String>,
    field_kind: FieldKind,
    is_password_field: bool,
    mutation_gen: u64,
    config: ContextConfig,
}

struct CachedEvalEntry {
    key: EvalCacheKey,
    cached_at: Instant,
    response: RankedContextResponse,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextTelemetrySnapshot {
    pub phase: &'static str,
    pub config: ContextConfig,
    pub evaluations_count: u64,
    pub affinity_hits_count: u64,
    pub blocked_secret_count: u64,
    pub omnibox_hits_count: u64,
    pub affinity_rows_count: usize,
    pub last_eval_us: u64,
    pub last_intent: Option<String>,
    pub provider_ids: Vec<&'static str>,
}

pub struct ContextEngine {
    config_path: PathBuf,
    totp_config: Arc<Mutex<TotpConfig>>,
    config: Mutex<ContextConfig>,
    storage: Arc<StorageEngine>,
    providers: Vec<Box<dyn ContextSignalProvider>>,
    evaluations_count: AtomicU64,
    affinity_hits_count: AtomicU64,
    blocked_secret_count: AtomicU64,
    omnibox_hits_count: AtomicU64,
    last_eval_us: AtomicU64,
    last_intent: Mutex<Option<String>>,
    eval_cache: Mutex<Option<CachedEvalEntry>>,
}

impl ContextEngine {
    #[must_use]
    pub fn start(
        data_dir: &std::path::Path,
        storage: Arc<StorageEngine>,
        totp_config: Arc<Mutex<TotpConfig>>,
    ) -> Self {
        let config_path = data_dir.join(CONTEXT_CONFIG_FILENAME);
        let config = ContextConfig::load_or_default(&config_path);
        let providers: Vec<Box<dyn ContextSignalProvider>> = vec![
            Box::new(BrowserDomainProvider),
            Box::new(IdeWorkspaceProvider),
            Box::new(TurkishFinanceFormProvider),
        ];

        Self {
            config_path,
            totp_config,
            config: Mutex::new(config),
            storage,
            providers,
            evaluations_count: AtomicU64::new(0),
            affinity_hits_count: AtomicU64::new(0),
            blocked_secret_count: AtomicU64::new(0),
            omnibox_hits_count: AtomicU64::new(0),
            last_eval_us: AtomicU64::new(0),
            last_intent: Mutex::new(None),
            eval_cache: Mutex::new(None),
        }
    }

    #[must_use]
    pub fn config(&self) -> ContextConfig {
        self.config
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub fn update_config(&self, next: ContextConfig) -> PanomResult<ContextConfig> {
        let clean = next.sanitized();
        clean.save_atomic(&self.config_path)?;
        {
            let mut guard = self
                .config
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *guard = clean.clone();
        }
        self.invalidate_eval_cache();
        Ok(clean)
    }

    pub fn invalidate_eval_cache(&self) {
        if let Ok(mut guard) = self.eval_cache.lock() {
            *guard = None;
        }
    }

    #[must_use]
    pub fn telemetry(&self) -> ContextTelemetrySnapshot {
        let last_intent = self
            .last_intent
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        ContextTelemetrySnapshot {
            phase: "FAZ-07 Bağlam Okuyan Sıralama & Öz-Öğrenme",
            config: self.config(),
            evaluations_count: self.evaluations_count.load(Ordering::Relaxed),
            affinity_hits_count: self.affinity_hits_count.load(Ordering::Relaxed),
            blocked_secret_count: self.blocked_secret_count.load(Ordering::Relaxed),
            omnibox_hits_count: self.omnibox_hits_count.load(Ordering::Relaxed),
            affinity_rows_count: self.storage.count_context_affinity_rows(),
            last_eval_us: self.last_eval_us.load(Ordering::Relaxed),
            last_intent,
            provider_ids: self.providers.iter().map(|p| p.id()).collect(),
        }
    }

    #[must_use]
    pub fn build_snapshot_from_raw(&self, raw: &RawTargetSignals) -> ContextSnapshot {
        let mut snap = ContextSnapshot {
            process_name: raw.process_name.clone(),
            window_title: raw.window_title.clone(),
            is_password_field: raw.is_password_field,
            ..ContextSnapshot::default()
        };

        for provider in &self.providers {
            provider.enrich(raw, &mut snap);
        }

        if snap.domain_from_omnibox {
            self.omnibox_hits_count.fetch_add(1, Ordering::Relaxed);
        }

        let keys = build_affinity_keys(&snap);
        snap.affinity_keys_count = keys.len();
        snap.has_strong_context = !snap.is_incognito
            && (snap.domain.is_some()
                || !matches!(snap.intent, ContextIntent::General)
                || snap.workspace_hint.is_some());
        snap
    }

    fn evaluate_snapshot_internal(
        &self,
        snapshot: ContextSnapshot,
        cfg: &ContextConfig,
        record_metrics: bool,
        started: Instant,
    ) -> PanomResult<RankedContextResponse> {
        let now_ms = now_epoch_ms();
        let keys = build_affinity_keys(&snapshot);
        let affinity_rows = if cfg.enable_self_learning && !keys.is_empty() {
            self.storage.query_context_affinity_scores(&keys)?
        } else {
            Vec::new()
        };

        if record_metrics && !affinity_rows.is_empty() {
            self.affinity_hits_count.fetch_add(1, Ordering::Relaxed);
        }

        let mut clips = self.storage.list_clipboard_items(80)?;
        // F7-A08: Also hydrate any learned clipboard IDs older than the top-80 chronological slice.
        if !affinity_rows.is_empty() {
            let loaded_ids: HashSet<String> = clips.iter().map(|c| c.id.clone()).collect();
            let missing_ids: Vec<String> = affinity_rows
                .iter()
                .filter(|r| r.item_type == "clipboard" && !loaded_ids.contains(&r.item_id))
                .map(|r| r.item_id.clone())
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            if !missing_ids.is_empty()
                && let Ok(extra) = self.storage.load_clipboard_summaries_by_ids(&missing_ids)
            {
                clips.extend(extra);
            }
        }

        let (mut notes, totp_count, vault_unlocked) =
            self.storage.list_context_note_and_totp_candidates()?;
        if !affinity_rows.is_empty() {
            let loaded_note_ids: HashSet<String> = notes.iter().map(|n| n.id.clone()).collect();
            let missing_note_ids: Vec<String> = affinity_rows
                .iter()
                .filter(|r| r.item_type == "note" && !loaded_note_ids.contains(&r.item_id))
                .map(|r| r.item_id.clone())
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            if !missing_note_ids.is_empty()
                && let Ok(extra_notes) = self.storage.load_note_rank_meta_by_ids(&missing_note_ids)
            {
                notes.extend(extra_notes);
            }
        }

        let (recommended, locked_match_hint, blocked_secret_count) = {
            let totp_cfg = self
                .totp_config
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default();
            let unix_secs = now_ms.div_euclid(1000);
            let totp_candidates = self
                .storage
                .list_totp_rank_candidates(&totp_cfg, unix_secs)
                .unwrap_or_default();
            rank_candidates_with_totp(
                &snapshot,
                cfg,
                &clips,
                &notes,
                &totp_candidates,
                totp_count,
                vault_unlocked,
                &affinity_rows,
                now_ms,
            )
        };

        let elapsed_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
        if record_metrics {
            self.evaluations_count.fetch_add(1, Ordering::Relaxed);
            if blocked_secret_count > 0 {
                self.blocked_secret_count
                    .fetch_add(u64::try_from(blocked_secret_count).unwrap_or(0), Ordering::Relaxed);
            }
            self.last_eval_us.store(elapsed_us, Ordering::Relaxed);
            if let Ok(mut li) = self.last_intent.lock() {
                *li = Some(snapshot.intent_label_tr.to_owned());
            }
        }

        Ok(RankedContextResponse {
            snapshot,
            recommended,
            locked_match_hint,
            blocked_secret_count,
            evaluation_us: elapsed_us,
            evaluated_at_ms: now_ms,
        })
    }

    pub fn evaluate_raw(&self, raw: &RawTargetSignals) -> PanomResult<RankedContextResponse> {
        let started = Instant::now();
        let cfg = self.config();
        // F7-A07a: Short-circuit BEFORE COM Omnibox / provider probing when disabled!
        if !cfg.enabled {
            let now_ms = now_epoch_ms();
            let snapshot = ContextSnapshot {
                process_name: raw.process_name.clone(),
                window_title: raw.window_title.clone(),
                is_password_field: raw.is_password_field,
                ..ContextSnapshot::default()
            };
            let elapsed_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
            return Ok(RankedContextResponse {
                snapshot,
                recommended: Vec::new(),
                locked_match_hint: None,
                blocked_secret_count: 0,
                evaluation_us: elapsed_us,
                evaluated_at_ms: now_ms,
            });
        }

        let cache_key = EvalCacheKey {
            target_hwnd: raw.target_hwnd,
            process_name: raw.process_name.clone(),
            window_title: raw.window_title.clone(),
            field_label: raw.field_label.clone(),
            aria_role: raw.aria_role.clone(),
            automation_id: raw.automation_id.clone(),
            help_text: raw.help_text.clone(),
            field_kind: raw.field_kind,
            is_password_field: raw.is_password_field,
            mutation_gen: self.storage.mutation_generation(),
            config: cfg.clone(),
        };
        if let Ok(guard) = self.eval_cache.lock()
            && let Some(ref hit) = *guard
            && hit.cached_at.elapsed() <= EVAL_CACHE_TTL
            && hit.key == cache_key
        {
            let mut resp = hit.response.clone();
            resp.evaluation_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(1);
            return Ok(resp);
        }

        let snapshot = self.build_snapshot_from_raw(raw);
        let resp = self.evaluate_snapshot_internal(snapshot, &cfg, true, started)?;
        // Live 2FA codes carry a 1s countdown, so skip storing responses containing `totp` items in the 500ms eval cache.
        if !resp.recommended.iter().any(|r| r.item_type == "totp")
            && let Ok(mut guard) = self.eval_cache.lock()
        {
            *guard = Some(CachedEvalEntry {
                key: cache_key,
                cached_at: Instant::now(),
                response: resp.clone(),
            });
        }
        Ok(resp)
    }

    pub fn evaluate_for_decision(
        &self,
        decision: Option<&DetectionDecision>,
    ) -> PanomResult<RankedContextResponse> {
        let cfg = self.config();
        let raw = match decision {
            Some(d) => RawTargetSignals {
                target_hwnd: d.target_hwnd,
                process_name: d.process_name.clone(),
                window_title: d.window_title.clone(),
                field_kind: d.field_kind,
                is_password_field: d.is_password_field,
                field_label: d.field_label.clone(),
                aria_role: d.aria_role.clone(),
                automation_id: d.automation_id.clone(),
                help_text: d.help_text.clone(),
                adapter_id: d.adapter_id.clone(),
                enable_browser_omnibox_uia: cfg.enable_browser_omnibox_uia,
            },
            None => RawTargetSignals {
                target_hwnd: 0,
                process_name: None,
                window_title: None,
                field_kind: FieldKind::Unknown,
                is_password_field: false,
                field_label: None,
                aria_role: None,
                automation_id: None,
                help_text: None,
                adapter_id: None,
                enable_browser_omnibox_uia: false,
            },
        };
        self.evaluate_raw(&raw)
    }

    pub fn simulate_context(
        &self,
        input: &ContextSimulationInput,
    ) -> PanomResult<RankedContextResponse> {
        let cfg = self.config();
        let raw = RawTargetSignals {
            target_hwnd: 0,
            process_name: input.process_name.clone(),
            window_title: input.window_title.clone(),
            field_kind: input.field_kind.unwrap_or(FieldKind::Unknown),
            is_password_field: input.is_password_field.unwrap_or(false),
            field_label: input.field_label.clone(),
            aria_role: None,
            automation_id: input.automation_id.clone(),
            help_text: input.help_text.clone(),
            adapter_id: None,
            enable_browser_omnibox_uia: false,
        };
        let started = Instant::now();
        let mut snapshot = self.build_snapshot_from_raw(&raw);
        if let Some(dom) = input
            .explicit_domain
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && !snapshot.is_incognito
        {
            let dom_low = dom.to_ascii_lowercase();
            snapshot.registrable_domain = Some(to_registrable_domain(&dom_low));
            snapshot.domain = Some(dom_low);
            snapshot.has_strong_context = true;
            if !snapshot.provider_tags.contains(&"browser") {
                snapshot.provider_tags.push("browser");
            }
        }
        let keys = build_affinity_keys(&snapshot);
        snapshot.affinity_keys_count = keys.len();
        self.evaluate_snapshot_internal(snapshot, &cfg, false, started)
    }

    pub fn record_paste_feedback(
        &self,
        snapshot: Option<&ContextSnapshot>,
        pasted_item_type: &str,
        pasted_item_id: &str,
        previous_top_recommendation: Option<&(String, String)>,
    ) -> PanomResult<()> {
        let cfg = self.config();
        if !cfg.enabled || !cfg.enable_self_learning {
            return Ok(());
        }
        let Some(snap) = snapshot else {
            return Ok(());
        };
        if snap.is_incognito {
            return Ok(());
        }
        let keys = build_affinity_keys(snap);
        if keys.is_empty() {
            return Ok(());
        }
        if let Some((top_type, top_id)) = previous_top_recommendation
            && (top_type != pasted_item_type || top_id != pasted_item_id)
        {
            self.storage
                .record_context_affinity_skip(&keys, top_type, top_id)?;
        }
        self.storage
            .record_context_affinity_use(&keys, pasted_item_type, pasted_item_id)?;
        self.invalidate_eval_cache();
        Ok(())
    }

    pub fn forget_recommendation(
        &self,
        snapshot: Option<&ContextSnapshot>,
        item_type: &str,
        item_id: &str,
    ) -> PanomResult<usize> {
        let Some(snap) = snapshot else {
            return Ok(0);
        };
        let keys = build_affinity_keys(snap);
        let l1_keys: Vec<(u8, String)> = keys.iter().filter(|(t, _)| *t == 1).cloned().collect();
        // Scope `Unut (x)` to L1 (the active site/host) when available so it does not wipe/suppress other sites.
        let target_keys = if l1_keys.is_empty() { keys } else { l1_keys };
        let res = self
            .storage
            .suppress_context_affinity_item(&target_keys, item_type, item_id)?;
        self.invalidate_eval_cache();
        Ok(res)
    }

    pub fn reset_learning(&self) -> PanomResult<usize> {
        let res = self.storage.reset_all_context_affinity()?;
        self.invalidate_eval_cache();
        Ok(res)
    }
}
