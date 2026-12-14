use std::collections::HashMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::clipboard_monitor::classifier::extract_url_domain;
use crate::detection::FieldKind;
use crate::error::{PanomError, PanomResult};
use crate::ocr::OcrEntityChip;
use crate::storage::DecryptedClipSummary;
use crate::storage::context_affinity::{AffinityRecord, NoteRankMeta};
use crate::storage::search::{turkish_ascii_fold, turkish_fold};
use crate::storage::totp_store::TotpRankCandidate;

use super::browser_url::{contains_word_phrase, to_registrable_domain};

pub const CONTEXT_CONFIG_FILENAME: &str = "context_config.json";
const MS_PER_DAY: f64 = 86_400_000.0;
const FRESH_OTP_WINDOW_MS: i64 = 120_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ContextIntent {
    #[default]
    General,
    Iban,
    Otp2fa,
    Email,
    Phone,
    Address,
    Tckn,
    Vkn,
    Card,
    Password,
    Url,
    Code,
    Chat,
    Search,
}

impl ContextIntent {
    #[must_use]
    pub const fn as_key_str(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Iban => "iban",
            Self::Otp2fa => "otp_2fa",
            Self::Email => "email",
            Self::Phone => "phone",
            Self::Address => "address",
            Self::Tckn => "tckn",
            Self::Vkn => "vkn",
            Self::Card => "card",
            Self::Password => "password",
            Self::Url => "url",
            Self::Code => "code",
            Self::Chat => "chat",
            Self::Search => "search",
        }
    }

    #[must_use]
    pub const fn default_label_tr(self) -> &'static str {
        match self {
            Self::General => "Genel",
            Self::Iban => "IBAN / Hesap",
            Self::Otp2fa => "2FA / Doğrulama",
            Self::Email => "E-posta",
            Self::Phone => "Telefon",
            Self::Address => "Adres",
            Self::Tckn => "TCKN / Kimlik",
            Self::Vkn => "Vergi No (VKN)",
            Self::Card => "Kart / Ödeme",
            Self::Password => "Parola Alanı",
            Self::Url => "Bağlantı (URL)",
            Self::Code => "Kod / Terminal",
            Self::Chat => "Sohbet / Mesaj",
            Self::Search => "Arama Kutusu",
        }
    }

    #[must_use]
    pub const fn is_sensitive_intent(self) -> bool {
        matches!(
            self,
            Self::Otp2fa | Self::Password | Self::Card | Self::Tckn | Self::Iban
        )
    }
}

fn default_true() -> bool {
    true
}

fn default_half_life_days() -> f32 {
    7.0
}

fn default_max_recommendations() -> usize {
    3
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub enable_browser_omnibox_uia: bool,
    #[serde(default = "default_true")]
    pub enable_self_learning: bool,
    #[serde(default = "default_true")]
    pub enable_ocr_synergy: bool,
    #[serde(default = "default_true")]
    pub enable_chat_secret_guard: bool,
    #[serde(default = "default_half_life_days")]
    pub half_life_days: f32,
    #[serde(default = "default_max_recommendations")]
    pub max_recommendations: usize,
}

impl Default for ContextConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            enable_browser_omnibox_uia: true,
            enable_self_learning: true,
            enable_ocr_synergy: true,
            enable_chat_secret_guard: true,
            half_life_days: 7.0,
            max_recommendations: 3,
        }
    }
}

impl ContextConfig {
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        if !self.half_life_days.is_finite() || self.half_life_days < 0.5 {
            self.half_life_days = 7.0;
        } else if self.half_life_days > 90.0 {
            self.half_life_days = 90.0;
        }
        self.max_recommendations = self.max_recommendations.clamp(1, 5);
        self
    }

    #[must_use]
    pub fn load_or_default(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        if let Ok(parsed) = serde_json::from_str::<Self>(&raw) {
            return parsed.sanitized();
        }
        let corrupt = path.with_extension("corrupt.json");
        let _ = fs::rename(path, corrupt);
        Self::default()
    }

    pub fn save_atomic(&self, path: &Path) -> PanomResult<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| PanomError::Config(format!("Bağlam ayar dizini hatası: {e}")))?;
        }
        let payload = serde_json::to_string_pretty(&self.clone().sanitized())
            .map_err(|e| PanomError::Config(format!("Bağlam ayar serileştirme hatası: {e}")))?;
        let tmp = path.with_extension("tmp.json");
        fs::write(&tmp, payload)
            .map_err(|e| PanomError::Config(format!("Bağlam ayar yazma hatası: {e}")))?;
        fs::rename(&tmp, path)
            .map_err(|e| PanomError::Config(format!("Bağlam ayar kaydetme hatası: {e}")))?;
        Ok(())
    }
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextSnapshot {
    pub intent: ContextIntent,
    pub intent_label_tr: &'static str,
    pub confidence: f32,
    pub domain: Option<String>,
    pub registrable_domain: Option<String>,
    pub domain_from_omnibox: bool,
    pub process_name: Option<String>,
    pub window_title: Option<String>,
    pub workspace_hint: Option<String>,
    pub control_hint: Option<String>,
    pub provider_tags: Vec<&'static str>,
    pub is_password_field: bool,
    pub is_chat_or_search_surface: bool,
    pub is_incognito: bool,
    pub has_strong_context: bool,
    pub affinity_keys_count: usize,
}

impl Default for ContextSnapshot {
    fn default() -> Self {
        Self {
            intent: ContextIntent::General,
            intent_label_tr: ContextIntent::General.default_label_tr(),
            confidence: 0.25,
            domain: None,
            registrable_domain: None,
            domain_from_omnibox: false,
            process_name: None,
            window_title: None,
            workspace_hint: None,
            control_hint: None,
            provider_tags: Vec::new(),
            is_password_field: false,
            is_chat_or_search_surface: false,
            is_incognito: false,
            has_strong_context: false,
            affinity_keys_count: 0,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextSimulationInput {
    pub process_name: Option<String>,
    pub window_title: Option<String>,
    pub field_kind: Option<FieldKind>,
    pub is_password_field: Option<bool>,
    pub field_label: Option<String>,
    pub automation_id: Option<String>,
    pub help_text: Option<String>,
    pub explicit_domain: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RankedRecommendation {
    pub item_type: String,
    pub item_id: String,
    pub content_type: String,
    pub preview: String,
    pub score: f32,
    pub reason: String,
    pub reason_badges: Vec<String>,
    pub affinity_uses: u32,
    pub source_domain: Option<String>,
    pub is_secret: bool,
    pub recommended_entity: Option<OcrEntityChip>,
    pub totp_code: Option<String>,
    pub totp_next_code: Option<String>,
    pub totp_remaining_secs: Option<u32>,
    pub totp_period: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RankedContextResponse {
    pub snapshot: ContextSnapshot,
    pub recommended: Vec<RankedRecommendation>,
    pub locked_match_hint: Option<String>,
    pub blocked_secret_count: usize,
    pub evaluation_us: u64,
    pub evaluated_at_ms: i64,
}

/// Builds hierarchical backoff lookup keys (`L1: exact_host|proc|intent`, `L2: reg_domain|proc`, `L3: proc|intent`).
/// Returns empty when `snapshot.is_incognito == true` so private browsing writes zero affinity history (`F7-A03`).
#[must_use]
pub fn build_affinity_keys(snapshot: &ContextSnapshot) -> Vec<(u8, String)> {
    if snapshot.is_incognito {
        return Vec::new();
    }
    let proc = snapshot
        .process_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| "unknown".to_owned(), str::to_ascii_lowercase);
    let intent_key = snapshot.intent.as_key_str();

    let mut keys = Vec::with_capacity(3);
    if let Some(dom) = snapshot
        .domain
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let dom_low = dom.to_ascii_lowercase();
        let reg_low = snapshot
            .registrable_domain
            .as_deref()
            .filter(|s| !s.is_empty())
            .map_or_else(|| to_registrable_domain(&dom_low), str::to_ascii_lowercase);
        keys.push((1_u8, format!("L1|{dom_low}|{proc}|{intent_key}")));
        keys.push((2_u8, format!("L2|{reg_low}|{proc}")));
    }
    keys.push((3_u8, format!("L3|{proc}|{intent_key}")));
    keys
}

/// Evaluates backoff affinity across `L1/L2/L3`, returning `(net_score, uses, explicitly_suppressed)`.
/// Avoids double-counting across tiers while preventing a decayed near-zero `L1` from masking a fresh `L2`.
#[allow(clippy::cast_precision_loss)]
fn compute_backoff_affinity(
    records: &[&AffinityRecord],
    half_life_days: f32,
    now_ms: i64,
) -> (f64, u32, bool) {
    if records.is_empty() {
        return (0.0, 0, false);
    }

    let half_life = f64::from(half_life_days.max(0.5));
    let mut candidates: Vec<(u8, f64, u32, bool)> = Vec::with_capacity(records.len());

    for rec in records {
        let tier_suppressed = rec.skip_count >= 15 && rec.use_count == 0;
        let tier_weight = match rec.scope_tier {
            1 => 1.0,
            2 => 0.65,
            _ => 0.40,
        };
        let age_days = ((now_ms - rec.last_used_at).max(0) as f64) / MS_PER_DAY;
        let decay = 0.5_f64.powf(age_days / half_life);
        let gain = f64::from(rec.use_count) * tier_weight * decay * 2.4;

        let skip_decay = rec.last_skipped_at.map_or(1.0, |ts| {
            let skip_age = ((now_ms - ts).max(0) as f64) / MS_PER_DAY;
            0.5_f64.powf(skip_age / (half_life * 0.5).max(0.5))
        });
        let penalty = f64::from(rec.skip_count) * tier_weight * skip_decay * 3.1;
        let net = gain - penalty;
        candidates.push((rec.scope_tier, net, rec.use_count, tier_suppressed));
    }

    candidates.sort_by_key(|c| c.0);

    // Inspect tiers in strict specificity order (`L1 -> L2 -> L3`).
    // Explicit suppression or penalty at a higher-priority tier overrides coarser tiers,
    // while a negative coarser `L3` never overrides a strong positive `L1`.
    for tier in [1_u8, 2_u8, 3_u8] {
        for &(_, net, uses, tier_suppressed) in candidates.iter().filter(|c| c.0 == tier) {
            if tier_suppressed {
                return (net, 0, true);
            }
            if net < -0.5 {
                return (net, uses, false);
            }
            if net >= 0.15 {
                return (net, uses, false);
            }
        }
    }

    candidates
        .first()
        .map_or((0.0, 0, false), |(_, s, u, _)| (*s, *u, false))
}

fn looks_like_address(preview: &str) -> bool {
    let folded = turkish_ascii_fold(&turkish_fold(preview));
    let cues = [
        "cad", "cadde", "sokak", "sok", "sk", "mah", "mahalle", "no:", "daire", "kat", "bulvar",
        "apt", "street", "ave", "blvd",
    ];
    cues.iter().any(|w| contains_word_phrase(&folded, w))
}

fn intent_matches_content(
    intent: ContextIntent,
    clip: &DecryptedClipSummary,
) -> Option<(f64, &'static str)> {
    match (intent, clip.content_type.as_str()) {
        (ContextIntent::Iban, "iban") => Some((6.2, "IBAN uyumu")),
        (ContextIntent::Otp2fa, "otp") => Some((6.8, "2FA kodu")),
        (ContextIntent::Password, "secret" | "otp") => Some((5.6, "Parola / gizli")),
        (ContextIntent::Tckn, "secret") if clip.preview.contains("(tckn)") => {
            Some((6.0, "TCKN uyumu"))
        }
        (ContextIntent::Card, "secret")
            if clip.preview.contains("•••• •••• ••••") || clip.preview.contains("(card)") =>
        {
            Some((6.0, "Kart uyumu"))
        }
        (ContextIntent::Email, "email") => Some((5.8, "E-posta uyumu")),
        (ContextIntent::Phone, "phone") => Some((5.6, "Telefon uyumu")),
        (ContextIntent::Vkn, "vkn") => Some((5.9, "VKN uyumu")),
        (ContextIntent::Url, "url") => Some((5.2, "URL uyumu")),
        (ContextIntent::Code, "code" | "json") => Some((5.0, "Kod / JSON")),
        (ContextIntent::Address, "text") if looks_like_address(&clip.preview) => {
            Some((5.0, "Adres uyumu"))
        }
        (ContextIntent::Address, "text") if clip.char_count >= 24 => Some((3.0, "Adres adayı")),
        (ContextIntent::Chat | ContextIntent::Search, "text") => Some((1.4, "Metin adayı")),
        _ => None,
    }
}

fn workspace_matches_clip(hint: &str, clip: &DecryptedClipSummary) -> bool {
    let low = hint.trim().to_ascii_lowercase();
    if low == ".json" && clip.content_type == "json" {
        return true;
    }
    if matches!(
        low.as_str(),
        ".rs" | ".ts" | ".tsx" | ".js" | ".py" | ".sql" | ".toml" | ".yaml"
    ) && matches!(clip.content_type.as_str(), "code" | "json")
    {
        return true;
    }
    false
}

fn find_matching_ocr_entity(
    intent: ContextIntent,
    entities: &[OcrEntityChip],
) -> Option<OcrEntityChip> {
    let target_kinds: &[&str] = match intent {
        ContextIntent::Iban => &["iban"],
        ContextIntent::Email => &["email"],
        ContextIntent::Phone => &["phone"],
        ContextIntent::Url => &["url"],
        ContextIntent::Vkn => &["vkn"],
        ContextIntent::Otp2fa => &["otp", "code"],
        _ => &[],
    };
    if target_kinds.is_empty() {
        return None;
    }
    entities
        .iter()
        .find(|chip| {
            let k = chip.kind.trim().to_ascii_lowercase();
            target_kinds.iter().any(|t| *t == k)
        })
        .cloned()
}

fn extract_source_domain(clip: &DecryptedClipSummary) -> Option<String> {
    if let Some(ref sd) = clip.source_domain
        && !sd.trim().is_empty()
    {
        return Some(sd.trim().to_ascii_lowercase());
    }
    if clip.content_type == "url"
        && let Some(dom) = extract_url_domain(&clip.preview)
    {
        return Some(dom);
    }
    let title = clip.source_title.as_deref()?;
    super::browser_url::infer_domain_from_window_title(Some(title), clip.source_app.as_deref())
}

fn domains_share_site(target_dom: &str, target_reg: Option<&str>, clip_dom: &str) -> bool {
    if clip_dom == target_dom
        || clip_dom.ends_with(&format!(".{target_dom}"))
        || target_dom.ends_with(&format!(".{clip_dom}"))
    {
        return true;
    }
    if let Some(tr) = target_reg {
        let cr = to_registrable_domain(clip_dom);
        if cr == tr {
            return true;
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
#[cfg_attr(not(test), allow(dead_code))]
#[must_use]
pub fn rank_candidates(
    snapshot: &ContextSnapshot,
    cfg: &ContextConfig,
    clips: &[DecryptedClipSummary],
    notes: &[NoteRankMeta],
    totp_count: usize,
    vault_unlocked: bool,
    affinity_rows: &[AffinityRecord],
    now_ms: i64,
) -> (Vec<RankedRecommendation>, Option<String>, usize) {
    rank_candidates_with_totp(
        snapshot,
        cfg,
        clips,
        notes,
        &[],
        totp_count,
        vault_unlocked,
        affinity_rows,
        now_ms,
    )
}

#[allow(
    clippy::too_many_lines,
    clippy::too_many_arguments,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss
)]
#[must_use]
pub fn rank_candidates_with_totp(
    snapshot: &ContextSnapshot,
    cfg: &ContextConfig,
    clips: &[DecryptedClipSummary],
    notes: &[NoteRankMeta],
    totp_candidates: &[TotpRankCandidate],
    totp_count: usize,
    vault_unlocked: bool,
    affinity_rows: &[AffinityRecord],
    now_ms: i64,
) -> (Vec<RankedRecommendation>, Option<String>, usize) {
    let mut affinity_map: HashMap<(&str, &str), Vec<&AffinityRecord>> = HashMap::new();
    for rec in affinity_rows {
        affinity_map
            .entry((rec.item_type.as_str(), rec.item_id.as_str()))
            .or_default()
            .push(rec);
    }

    let mut blocked_secret_count = 0usize;
    let mut scored: Vec<RankedRecommendation> = Vec::new();
    let target_dom = snapshot.domain.as_deref().map(str::to_ascii_lowercase);
    let target_reg = snapshot
        .registrable_domain
        .as_deref()
        .map(str::to_ascii_lowercase);
    let target_proc = snapshot
        .process_name
        .as_deref()
        .map(str::to_ascii_lowercase);

    for clip in clips {
        if clip.needs_unlock {
            continue;
        }
        let is_secret = clip.sensitivity == "secret" || clip.ocr_is_secret;
        if cfg.enable_chat_secret_guard && snapshot.is_chat_or_search_surface && is_secret {
            blocked_secret_count += 1;
            continue;
        }

        let mut suppressed = false;
        let mut affinity_uses = 0_u32;
        let mut aff_score_total = 0.0_f64;
        if cfg.enable_self_learning
            && let Some(recs) = affinity_map.get(&("clipboard", clip.id.as_str()))
        {
            let (aff_score, uses, is_suppressed) =
                compute_backoff_affinity(recs, cfg.half_life_days, now_ms);
            aff_score_total = aff_score;
            affinity_uses = uses;
            suppressed = is_suppressed;
        }
        if suppressed {
            continue;
        }

        let mut score = aff_score_total;
        let mut badges: Vec<String> = Vec::new();
        let mut reason_parts: Vec<String> = Vec::new();
        let mut matched_entity: Option<OcrEntityChip> = None;

        if let Some((intent_pts, badge)) = intent_matches_content(snapshot.intent, clip) {
            score += intent_pts * f64::from(snapshot.confidence.max(0.4));
            badges.push(badge.to_owned());
            reason_parts.push(badge.to_owned());
        }

        if matches!(snapshot.intent, ContextIntent::Code)
            && let Some(ref ws_hint) = snapshot.workspace_hint
            && workspace_matches_clip(ws_hint, clip)
        {
            score += 1.8;
            badges.push(format!("Çalışma {ws_hint}"));
            reason_parts.push(ws_hint.clone());
        }

        if cfg.enable_ocr_synergy
            && !clip.ocr_entities.is_empty()
            && let Some(entity) = find_matching_ocr_entity(snapshot.intent, &clip.ocr_entities)
        {
            score += 5.5;
            badges.push(format!("OCR {}", entity.label));
            reason_parts.push(format!("OCR {} çıkarımı", entity.label));
            matched_entity = Some(entity);
        }

        if matches!(snapshot.intent, ContextIntent::Otp2fa) && clip.content_type == "otp" {
            let age_ms = (now_ms - clip.created_at).max(0);
            if age_ms <= FRESH_OTP_WINDOW_MS {
                score += 4.2;
                badges.push("Taze OTP (<2dk)".to_owned());
                reason_parts.push("Son 2 dk".to_owned());
            }
        }

        let clip_source_domain = extract_source_domain(clip);
        if let (Some(td), Some(cd)) = (target_dom.as_deref(), clip_source_domain.as_deref())
            && domains_share_site(td, target_reg.as_deref(), cd)
        {
            score += 2.2;
            badges.push("Aynı site".to_owned());
            reason_parts.push(td.to_owned());
        }

        if let (Some(tp), Some(cp)) = (target_proc.as_deref(), clip.source_app.as_deref())
            && cp.trim().eq_ignore_ascii_case(tp)
        {
            score += 0.8;
        }

        if affinity_uses > 0 && aff_score_total > 0.0 {
            badges.push(format!("Bu sitede {affinity_uses}×"));
            reason_parts.push(format!("Öz-öğrenme {affinity_uses}×"));
        }

        if clip.is_pinned {
            score += 0.7;
        }

        // Strict positive relevance bar: block negatively-penalized / suppressed items (`F7-A04`),
        // while allowing positively learned site affinities (> 0.5) to decay gracefully across half-lives.
        let min_score = if affinity_uses > 0 && aff_score_total > 0.5 {
            0.5
        } else {
            2.0
        };
        if score < min_score {
            continue;
        }

        let reason = if reason_parts.is_empty() {
            format!("{} bağlam skoru", snapshot.intent_label_tr)
        } else {
            reason_parts.join(" · ")
        };

        scored.push(RankedRecommendation {
            item_type: "clipboard".to_owned(),
            item_id: clip.id.clone(),
            content_type: clip.content_type.clone(),
            preview: clip.preview.clone(),
            score: (score * 100.0).round() as f32 / 100.0,
            reason,
            reason_badges: badges,
            affinity_uses,
            source_domain: clip_source_domain,
            is_secret,
            recommended_entity: matched_entity,
            totp_code: None,
            totp_next_code: None,
            totp_remaining_secs: None,
            totp_period: None,
        });
    }

    let mut locked_note_count = 0_usize;
    for note in notes {
        if note.is_locked && !vault_unlocked {
            locked_note_count += 1;
            continue;
        }
        if cfg.enable_chat_secret_guard
            && snapshot.is_chat_or_search_surface
            && note.is_locked
        {
            blocked_secret_count += 1;
            continue;
        }

        let mut suppressed = false;
        let mut affinity_uses = 0_u32;
        let mut aff_score_total = 0.0_f64;
        if cfg.enable_self_learning
            && let Some(recs) = affinity_map.get(&("note", note.id.as_str()))
        {
            let (aff_score, uses, is_suppressed) =
                compute_backoff_affinity(recs, cfg.half_life_days, now_ms);
            aff_score_total = aff_score;
            affinity_uses = uses;
            suppressed = is_suppressed;
        }
        if suppressed {
            continue;
        }

        let mut score = aff_score_total;
        let mut badges = Vec::new();
        let mut reason_parts = Vec::new();

        let domain_matched = target_dom.as_deref().is_some_and(|td| {
            note.target_domains
                .iter()
                .any(|nd| domains_share_site(td, target_reg.as_deref(), &nd.to_ascii_lowercase()))
        });
        if domain_matched {
            score += 5.4;
            badges.push("Site Notu".to_owned());
            if let Some(td) = target_dom.as_deref() {
                reason_parts.push(format!("{td} eşleşmesi"));
            }
        }

        if affinity_uses > 0 && aff_score_total > 0.0 {
            badges.push(format!("Bu sitede {affinity_uses}×"));
            reason_parts.push(format!("Öz-öğrenme {affinity_uses}×"));
        }

        let note_min_score = if affinity_uses > 0 && aff_score_total > 0.5 {
            0.8
        } else {
            2.2
        };
        if score < note_min_score {
            continue;
        }
        score += f64::from(u32::try_from(note.use_count.clamp(0, 20)).unwrap_or(0)) * 0.05;

        scored.push(RankedRecommendation {
            item_type: "note".to_owned(),
            item_id: note.id.clone(),
            content_type: format!("note:{}", note.category),
            preview: note.title.clone(),
            score: (score * 100.0).round() as f32 / 100.0,
            reason: if reason_parts.is_empty() {
                "Kayıtlı Not".to_owned()
            } else {
                reason_parts.join(" · ")
            },
            reason_badges: badges,
            affinity_uses,
            source_domain: note.target_domains.first().cloned(),
            is_secret: note.is_locked,
            recommended_entity: None,
            totp_code: None,
            totp_next_code: None,
            totp_remaining_secs: None,
            totp_period: None,
        });
    }

    // FAZ-07 × FAZ-08 Live 2FA Context Bridge: boost unlocked TOTP accounts matching OTP intent or active domain
    if !(cfg.enable_chat_secret_guard && snapshot.is_chat_or_search_surface) {
        let dom_stem = target_reg
            .as_deref()
            .or(target_dom.as_deref())
            .and_then(|d| d.split('.').next())
            .unwrap_or("");
        for totp in totp_candidates {
            let mut suppressed = false;
            let mut affinity_uses = 0_u32;
            let mut aff_score_total = 0.0_f64;
            if cfg.enable_self_learning
                && let Some(recs) = affinity_map.get(&("totp", totp.id.as_str()))
            {
                let (aff_score, uses, is_suppressed) =
                    compute_backoff_affinity(recs, cfg.half_life_days, now_ms);
                aff_score_total = aff_score;
                affinity_uses = uses;
                suppressed = is_suppressed;
            }
            if suppressed {
                continue;
            }
            let iss_fold = turkish_ascii_fold(&turkish_fold(&totp.issuer));
            let domain_hits = !dom_stem.is_empty() && dom_stem.len() >= 3 && iss_fold.contains(dom_stem);
            let is_otp = matches!(snapshot.intent, ContextIntent::Otp2fa);
            if !is_otp && !domain_hits && aff_score_total < 0.8 {
                continue;
            }

            let mut score = aff_score_total;
            let mut badges = vec!["Canlı 2FA".to_owned()];
            let reason_parts = [format!("{} · {}", totp.issuer, totp.account_name)];
            if is_otp {
                score += 8.2 * f64::from(snapshot.confidence.max(0.5));
            }
            if domain_hits {
                score += 6.0;
                badges.push("Site 2FA".to_owned());
            }
            if affinity_uses > 0 && aff_score_total > 0.0 {
                badges.push(format!("Bu sitede {affinity_uses}×"));
            }
            if score < 2.0 {
                continue;
            }
            score += f64::from(u32::try_from(totp.use_count.clamp(0, 20)).unwrap_or(0)) * 0.05;
            scored.push(RankedRecommendation {
                item_type: "totp".to_owned(),
                item_id: totp.id.clone(),
                content_type: "totp".to_owned(),
                preview: format!("{} ({})", totp.issuer, totp.account_name),
                score: (score * 100.0).round() as f32 / 100.0,
                reason: reason_parts.join(" · "),
                reason_badges: badges,
                affinity_uses,
                source_domain: target_dom.clone(),
                is_secret: true,
                recommended_entity: None,
                totp_code: Some(totp.code.clone()),
                totp_next_code: Some(totp.next_code.clone()),
                totp_remaining_secs: Some(totp.remaining_secs),
                totp_period: Some(totp.period),
            });
        }
    } else if matches!(snapshot.intent, ContextIntent::Otp2fa) && !totp_candidates.is_empty() {
        blocked_secret_count += totp_candidates.len();
    }

    scored.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.affinity_uses.cmp(&a.affinity_uses))
    });
    scored.truncate(cfg.max_recommendations.clamp(1, 5));

    let locked_match_hint = if vault_unlocked {
        None
    } else if matches!(snapshot.intent, ContextIntent::Otp2fa | ContextIntent::Password)
        && (totp_count > 0 || locked_note_count > 0)
    {
        Some(format!(
            "Kasada potansiyel eşleşme var ({totp_count} 2FA / {locked_note_count} kilitli not — Kasa Kilitli)"
        ))
    } else if snapshot.intent.is_sensitive_intent() && locked_note_count > 0 {
        Some(format!(
            "Kilitli kasada {locked_note_count} korumalı not mevcut"
        ))
    } else {
        None
    };

    (scored, locked_match_hint, blocked_secret_count)
}
