use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::core_ops::to_lower_tr;
use crate::clipboard_monitor::classifier::classify_text;
use crate::error::{PanomError, PanomResult};
use crate::paste::clipboard_ops::read_clipboard_text_with_privacy;
use crate::storage::StorageEngine;
use crate::totp::TotpConfig;

const MAX_DATE_OFFSET_DAYS: i64 = 365_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateResolveOutcome {
    pub text: String,
    pub is_sensitive: bool,
    pub secret_wipe_secs_hint: Option<u32>,
    pub unresolved_prompts: Vec<String>,
    pub resolved_var_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalDateTime {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub weekday_sun0: u8,
}

impl LocalDateTime {
    #[must_use]
    pub fn now() -> Self {
        #[cfg(target_os = "windows")]
        {
            use windows_sys::Win32::Foundation::SYSTEMTIME;
            use windows_sys::Win32::System::SystemInformation::GetLocalTime;
            let mut st = SYSTEMTIME::default();
            #[allow(unsafe_code)]
            unsafe {
                GetLocalTime(&raw mut st);
            }
            Self {
                year: i32::from(st.wYear),
                month: u8::try_from(st.wMonth).unwrap_or(1),
                day: u8::try_from(st.wDay).unwrap_or(1),
                hour: u8::try_from(st.wHour).unwrap_or(0),
                minute: u8::try_from(st.wMinute).unwrap_or(0),
                weekday_sun0: u8::try_from(st.wDayOfWeek).unwrap_or(0),
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            Self {
                year: 2026,
                month: 12,
                day: 10,
                hour: 12,
                minute: 0,
                weekday_sun0: 4,
            }
        }
    }

    #[must_use]
    pub fn add_days(self, offset: i64) -> Self {
        let clamped_off = offset.clamp(-MAX_DATE_OFFSET_DAYS, MAX_DATE_OFFSET_DAYS);
        let base_days = days_from_civil(self.year, i64::from(self.month), i64::from(self.day));
        let days = base_days.saturating_add(clamped_off);
        let (y, m, d) = civil_from_days(days);
        let wd = u8::try_from((i64::from(self.weekday_sun0) + clamped_off).rem_euclid(7)).unwrap_or(0);
        Self {
            year: y,
            month: m,
            day: d,
            hour: self.hour,
            minute: self.minute,
            weekday_sun0: wd,
        }
    }

    #[must_use]
    pub fn weekday_tr(self) -> &'static str {
        match self.weekday_sun0 {
            0 => "Pazar",
            1 => "Pazartesi",
            2 => "Salı",
            3 => "Çarşamba",
            4 => "Perşembe",
            5 => "Cuma",
            _ => "Cumartesi",
        }
    }

    #[must_use]
    pub fn format_pattern(self, pattern: &str) -> String {
        let pat = if pattern.trim().is_empty() {
            "DD.MM.YYYY"
        } else {
            pattern.trim()
        };
        pat.replace("YYYY", &format!("{:04}", self.year))
            .replace("MM", &format!("{:02}", self.month))
            .replace("DD", &format!("{:02}", self.day))
            .replace("HH", &format!("{:02}", self.hour))
            .replace("mm", &format!("{:02}", self.minute))
    }
}

/// Howard Hinnant civil calendar algorithm (zero external crates).
fn days_from_civil(y: i32, m: i64, d: i64) -> i64 {
    let mut y64 = i64::from(y);
    if m <= 2 {
        y64 -= 1;
    }
    let era = y64.div_euclid(400);
    let yoe = y64.rem_euclid(400);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i32, u8, u8) {
    let z = z.saturating_add(719_468);
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let yr = y + i64::from(m <= 2);
    (
        i32::try_from(yr).unwrap_or(2026),
        u8::try_from(m).unwrap_or(1),
        u8::try_from(d).unwrap_or(1),
    )
}

pub fn generate_uuid_v4_str() -> PanomResult<String> {
    let mut b = [0_u8; 16];
    getrandom::fill(&mut b)
        .map_err(|e| PanomError::Crypto(format!("CSPRNG UUIDv4 hatası: {e}")))?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    Ok(uuid::Uuid::from_bytes(b).to_string())
}

fn pick_unbiased_from_pool(
    pool: &[u8; 128],
    cursor: &mut usize,
    alphabet: &[u8],
) -> PanomResult<u8> {
    let limit = 256 - (256 % alphabet.len());
    let mut extra = [0_u8; 16];
    loop {
        while *cursor < pool.len() {
            let byte = pool[*cursor];
            *cursor += 1;
            if usize::from(byte) < limit {
                return Ok(alphabet[usize::from(byte) % alphabet.len()]);
            }
        }
        getrandom::fill(&mut extra)
            .map_err(|e| PanomError::Crypto(format!("CSPRNG parola hatası: {e}")))?;
        for &byte in &extra {
            if usize::from(byte) < limit {
                return Ok(alphabet[usize::from(byte) % alphabet.len()]);
            }
        }
    }
}

pub fn generate_csprng_password(len_req: usize) -> PanomResult<Zeroizing<String>> {
    const UPPER: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
    const LOWER: &[u8] = b"abcdefghijkmnopqrstuvwxyz";
    const DIGIT: &[u8] = b"23456789";
    const SYM: &[u8] = b"!@#$%&*_-+=";
    const ALL: &[u8] =
        b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789!@#$%&*_-+=";

    let len = len_req.clamp(8, 64);
    let mut pool = [0_u8; 128];
    getrandom::fill(&mut pool)
        .map_err(|e| PanomError::Crypto(format!("CSPRNG parola havuz hatası: {e}")))?;
    let mut cursor = 0_usize;

    let mut chars = Vec::with_capacity(len);
    chars.push(pick_unbiased_from_pool(&pool, &mut cursor, UPPER)?);
    chars.push(pick_unbiased_from_pool(&pool, &mut cursor, LOWER)?);
    chars.push(pick_unbiased_from_pool(&pool, &mut cursor, DIGIT)?);
    chars.push(pick_unbiased_from_pool(&pool, &mut cursor, SYM)?);
    while chars.len() < len {
        chars.push(pick_unbiased_from_pool(&pool, &mut cursor, ALL)?);
    }

    // Fisher-Yates unbiased shuffle from remaining pool
    let mut extra = [0_u8; 8];
    for i in (1..chars.len()).rev() {
        let bound = i + 1;
        let limit = 256 - (256 % bound);
        let j = loop {
            if cursor < pool.len() {
                let v = pool[cursor];
                cursor += 1;
                if usize::from(v) < limit {
                    break usize::from(v) % bound;
                }
            } else {
                getrandom::fill(&mut extra)
                    .map_err(|e| PanomError::Crypto(format!("CSPRNG karıştırma hatası: {e}")))?;
                if let Some(&b) = extra.iter().find(|&&v| usize::from(v) < limit) {
                    break usize::from(b) % bound;
                }
            }
        };
        chars.swap(i, j);
    }

    let s = String::from_utf8(chars)
        .map_err(|_| PanomError::Crypto("Parola UTF-8 dönüşüm hatası".to_owned()))?;
    Ok(Zeroizing::new(s))
}

#[must_use]
pub fn extract_template_prompts(text: &str) -> Vec<String> {
    let mut prompts = Vec::new();
    let mut seen = HashSet::new();
    let mut pos = 0_usize;

    while let Some(rel_open) = text[pos..].find("{{") {
        let open_idx = pos + rel_open;
        let after_open = &text[open_idx + 2..];
        let Some(rel_close) = after_open.find("}}") else {
            break;
        };
        // Guard against malformed `"{{foo {{girdi:Ad}}"` swallowing valid inner tag
        if let Some(nested_open) = after_open[..rel_close].find("{{") {
            pos = open_idx + 2 + nested_open;
            continue;
        }
        let raw_tag = after_open[..rel_close].trim();
        let low = to_lower_tr(raw_tag);
        if (low.starts_with("girdi:") || low.starts_with("input:"))
            && let Some((_, field)) = raw_tag.split_once(':')
        {
            let clean = field.trim();
            if !clean.is_empty() && seen.insert(to_lower_tr(clean)) {
                prompts.push(clean.to_owned());
            }
        }
        pos = open_idx + 2 + rel_close + 2;
    }
    prompts
}

#[must_use]
pub fn contains_template_tags(text: &str) -> bool {
    let mut pos = 0_usize;
    while let Some(rel_open) = text[pos..].find("{{") {
        let open_idx = pos + rel_open;
        let after_open = &text[open_idx + 2..];
        let Some(rel_close) = after_open.find("}}") else {
            break;
        };
        if let Some(nested_open) = after_open[..rel_close].find("{{") {
            pos = open_idx + 2 + nested_open;
            continue;
        }
        let tag = after_open[..rel_close].trim();
        if is_known_template_tag(tag) {
            return true;
        }
        pos = open_idx + 2 + rel_close + 2;
    }
    false
}

fn is_known_template_tag(tag: &str) -> bool {
    let lower = to_lower_tr(tag);
    matches!(
        lower.as_str(),
        "bugün"
            | "bugun"
            | "today"
            | "date"
            | "yarın"
            | "yarin"
            | "tomorrow"
            | "dün"
            | "dun"
            | "yesterday"
            | "saat"
            | "time"
            | "gün"
            | "gun"
            | "day"
            | "weekday"
            | "pano"
            | "clipboard"
            | "uuid"
            | "uuid7"
            | "sayac"
            | "sayaç"
            | "counter"
    ) || lower.starts_with("tarih:")
        || lower.starts_with("date:")
        || lower.starts_with("sayac:")
        || lower.starts_with("sayaç:")
        || lower.starts_with("counter:")
        || lower.starts_with("totp:")
        || lower.starts_with("rastgele_sifre")
        || lower.starts_with("rastgele_şifre")
        || lower.starts_with("random_password")
        || lower.starts_with("girdi:")
        || lower.starts_with("input:")
}

pub struct TemplateResolveContext<'a> {
    pub storage: Option<&'a Arc<StorageEngine>>,
    pub totp_cfg: Option<&'a TotpConfig>,
    pub now_local: Option<LocalDateTime>,
    pub unix_secs: Option<i64>,
    pub clipboard_override: Option<String>,
    pub inputs: &'a HashMap<String, String>,
    pub preview_mode: bool,
}

fn parse_signed_day_offset(token: &str) -> Option<i64> {
    let body = token.strip_suffix(['g', 'G', 'd', 'D'])?.trim();
    if body.is_empty() {
        return None;
    }
    body.parse::<i64>().ok()
}

fn parse_date_expr(expr: &str, base: LocalDateTime) -> String {
    let raw = expr.trim();
    if (raw.starts_with('+') || raw.starts_with('-'))
        && let Some(days) = parse_signed_day_offset(raw)
    {
        return base.add_days(days).format_pattern("");
    }
    if let Some((pat, delta_str)) = raw.rsplit_once('+')
        && let Some(days) = parse_signed_day_offset(delta_str)
    {
        return base.add_days(days).format_pattern(pat);
    }
    if let Some((pat, delta_str)) = raw.rsplit_once('-')
        && let Some(days) = parse_signed_day_offset(delta_str)
    {
        return base.add_days(-days).format_pattern(pat);
    }
    base.format_pattern(raw)
}

#[allow(clippy::too_many_lines)]
pub fn resolve_template_vars(
    input: &str,
    ctx: &TemplateResolveContext<'_>,
) -> PanomResult<TemplateResolveOutcome> {
    let now_local = ctx.now_local.unwrap_or_else(LocalDateTime::now);
    let unix_secs = ctx.unix_secs.unwrap_or_else(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
    });

    let mut out = String::with_capacity(input.len() + 32);
    let mut is_sensitive = false;
    let mut secret_wipe_secs_hint: Option<u32> = None;
    let mut unresolved_prompts: Vec<String> = Vec::new();
    let mut resolved_var_count = 0_usize;

    let mut pos = 0_usize;
    while let Some(rel_open) = input[pos..].find("{{") {
        let open_idx = pos + rel_open;
        out.push_str(&input[pos..open_idx]);
        let after_open = &input[open_idx + 2..];
        let Some(rel_close) = after_open.find("}}") else {
            out.push_str("{{");
            pos = open_idx + 2;
            continue;
        };
        if let Some(nested_open) = after_open[..rel_close].find("{{") {
            let resume_at = open_idx + 2 + nested_open;
            out.push_str(&input[open_idx..resume_at]);
            pos = resume_at;
            continue;
        }

        let tag_raw = after_open[..rel_close].trim();
        let tag_low = to_lower_tr(tag_raw);
        let next_pos = open_idx + 2 + rel_close + 2;

        if matches!(tag_low.as_str(), "bugün" | "bugun" | "today" | "date") {
            out.push_str(&now_local.format_pattern(""));
            resolved_var_count += 1;
        } else if matches!(tag_low.as_str(), "yarın" | "yarin" | "tomorrow") {
            out.push_str(&now_local.add_days(1).format_pattern(""));
            resolved_var_count += 1;
        } else if matches!(tag_low.as_str(), "dün" | "dun" | "yesterday") {
            out.push_str(&now_local.add_days(-1).format_pattern(""));
            resolved_var_count += 1;
        } else if (tag_low.starts_with("tarih:") || tag_low.starts_with("date:"))
            && let Some((_, expr)) = tag_raw.split_once(':')
        {
            out.push_str(&parse_date_expr(expr, now_local));
            resolved_var_count += 1;
        } else if tag_low == "saat" || tag_low == "time" {
            let _ = write!(out, "{:02}:{:02}", now_local.hour, now_local.minute);
            resolved_var_count += 1;
        } else if matches!(tag_low.as_str(), "gün" | "gun" | "day" | "weekday") {
            out.push_str(now_local.weekday_tr());
            resolved_var_count += 1;
        } else if tag_low == "pano" || tag_low == "clipboard" {
            let (clip, privacy_marked) = if let Some(ov) = &ctx.clipboard_override {
                (Zeroizing::new(ov.clone()), false)
            } else {
                let (txt, priv_flag) =
                    read_clipboard_text_with_privacy(64 * 1024).unwrap_or_default();
                (Zeroizing::new(txt), priv_flag)
            };
            if privacy_marked || classify_text(&clip).is_secret {
                is_sensitive = true;
                secret_wipe_secs_hint.get_or_insert(30);
            }
            out.push_str(&clip);
            resolved_var_count += 1;
        } else if tag_low == "uuid" {
            out.push_str(&generate_uuid_v4_str()?);
            resolved_var_count += 1;
        } else if tag_low == "uuid7" {
            out.push_str(&uuid::Uuid::now_v7().to_string());
            resolved_var_count += 1;
        } else if tag_low == "sayac"
            || tag_low == "sayaç"
            || tag_low == "counter"
            || tag_low.starts_with("sayac:")
            || tag_low.starts_with("sayaç:")
            || tag_low.starts_with("counter:")
        {
            let pad_width = tag_raw
                .split_once(':')
                .map_or(0, |(_, spec)| {
                    let s = spec.trim();
                    if !s.is_empty() && s.starts_with('0') && s.chars().all(|c| c.is_ascii_digit())
                    {
                        s.len().min(12)
                    } else {
                        s.parse::<usize>().unwrap_or(0).min(12)
                    }
                });
            let val = if let Some(storage) = ctx.storage {
                if ctx.preview_mode {
                    storage.peek_template_counter()?
                } else {
                    storage.next_template_counter()?
                }
            } else {
                static MEM_COUNTER: std::sync::atomic::AtomicU64 =
                    std::sync::atomic::AtomicU64::new(0);
                if ctx.preview_mode {
                    MEM_COUNTER
                        .load(std::sync::atomic::Ordering::Acquire)
                        .saturating_add(1)
                } else {
                    MEM_COUNTER
                        .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
                        .saturating_add(1)
                }
            };
            if pad_width > 1 {
                out.push_str(&format!("{val:0pad_width$}"));
            } else {
                out.push_str(&val.to_string());
            }
            resolved_var_count += 1;
        } else if tag_low == "rastgele_sifre"
            || tag_low == "rastgele_şifre"
            || tag_low == "random_password"
            || tag_low.starts_with("rastgele_sifre:")
            || tag_low.starts_with("rastgele_şifre:")
            || tag_low.starts_with("random_password:")
        {
            let req_len = tag_raw
                .split_once(':')
                .and_then(|(_, n)| n.trim().parse::<usize>().ok())
                .unwrap_or(16);
            let pw = generate_csprng_password(req_len)?;
            out.push_str(&pw);
            is_sensitive = true;
            secret_wipe_secs_hint = Some(30);
            resolved_var_count += 1;
        } else if tag_low.starts_with("totp:")
            && let Some((_, label)) = tag_raw.split_once(':')
        {
            let target = to_lower_tr(label.trim());
            if target.is_empty() {
                return Err(PanomError::Config(
                    "TOTP şablonunda hesap adı boş bırakılamaz: {{totp:Hesap}}".to_owned(),
                ));
            }
            let storage = ctx.storage.ok_or_else(|| {
                PanomError::Database("TOTP şablonu için StorageEngine hazır değil".to_owned())
            })?;
            let cfg = ctx.totp_cfg.cloned().unwrap_or_default();
            let live = storage.list_totp_live(&cfg, unix_secs)?;
            let matched = live
                .iter()
                .find(|e| to_lower_tr(&e.issuer) == target || to_lower_tr(&e.account_name) == target)
                .or_else(|| {
                    live.iter().find(|e| {
                        to_lower_tr(&e.issuer).contains(&target)
                            || to_lower_tr(&e.account_name).contains(&target)
                    })
                });
            let Some(item) = matched else {
                if live.iter().any(|e| e.is_locked) {
                    return Err(PanomError::VaultLocked);
                }
                return Err(PanomError::Config(format!(
                    "Şablon için eşleşen 2FA hesabı bulunamadı: {label}"
                )));
            };
            if item.is_locked {
                return Err(PanomError::VaultLocked);
            }
            let (code, _issuer) = if ctx.preview_mode {
                storage.peek_totp_code_readonly(&item.id, &cfg, unix_secs)?
            } else {
                storage.get_totp_paste_code(&item.id, &cfg, unix_secs)?
            };
            out.push_str(&code);
            is_sensitive = true;
            secret_wipe_secs_hint = Some(cfg.auto_wipe_secs);
            resolved_var_count += 1;
        } else if (tag_low.starts_with("girdi:") || tag_low.starts_with("input:"))
            && let Some((_, field)) = tag_raw.split_once(':')
        {
            let clean_field = field.trim();
            let clean_low = to_lower_tr(clean_field);
            let val = ctx.inputs.get(clean_field).or_else(|| {
                ctx.inputs
                    .iter()
                    .find(|(k, _)| to_lower_tr(k.trim()) == clean_low)
                    .map(|(_, v)| v)
            });
            if let Some(v) = val {
                out.push_str(v);
                if classify_text(v).is_secret {
                    is_sensitive = true;
                    secret_wipe_secs_hint.get_or_insert(30);
                }
                resolved_var_count += 1;
            } else {
                out.push_str(&input[open_idx..next_pos]);
                if !unresolved_prompts.iter().any(|p| to_lower_tr(p) == clean_low) {
                    unresolved_prompts.push(clean_field.to_owned());
                }
            }
        } else {
            out.push_str(&input[open_idx..next_pos]);
        }

        pos = next_pos;
    }

    if pos < input.len() {
        out.push_str(&input[pos..]);
    }

    Ok(TemplateResolveOutcome {
        text: out,
        is_sensitive,
        secret_wipe_secs_hint,
        unresolved_prompts,
        resolved_var_count,
    })
}

/// Builds a preflight prompt-required error while preserving fields containing `|`.
#[must_use]
pub fn format_template_prompts_required_error(fields: &[String]) -> PanomError {
    if fields.iter().any(|f| f.contains('|') || f.contains('\n'))
        && let Ok(json) = serde_json::to_string(fields)
    {
        return PanomError::Config(format!("TEMPLATE_PROMPTS_REQUIRED_JSON:{json}"));
    }
    PanomError::Config(format!("TEMPLATE_PROMPTS_REQUIRED:{}", fields.join("|")))
}
