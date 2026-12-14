use std::collections::HashSet;
use std::fmt::Write as _;

use crate::clipboard_monitor::classifier::{classify_text, is_valid_iban};
use crate::error::{PanomError, PanomResult};
use crate::logging::PrivacySanitizer;

const TRACKING_EXACT_PARAMS: &[&str] = &[
    "fbclid",
    "fb_action_ids",
    "fb_action_types",
    "fb_source",
    "gclid",
    "gclsrc",
    "dclid",
    "gbraid",
    "wbraid",
    "srsltid",
    "msclkid",
    "ttclid",
    "twclid",
    "li_fat_id",
    "yclid",
    "ymclid",
    "mc_eid",
    "mc_cid",
    "mkt_tok",
    "_hsenc",
    "_hsmi",
    "hsctatracking",
    "vero_conv",
    "vero_id",
    "igshid",
    "igsh",
    "s_kwcid",
    "wickedid",
    "oly_anon_id",
    "oly_enc_id",
    "rb_clickid",
    "spm",
    "ref_src",
    "ref_url",
    "_ga",
    "_gl",
    "epik",
    "irclickid",
];

fn normalize_newlines(input: &str) -> String {
    input.replace("\r\n", "\n").replace('\r', "\n")
}

#[must_use]
pub fn apply_plain_text(input: &str) -> String {
    normalize_newlines(input).trim_end_matches('\0').to_owned()
}

#[must_use]
pub fn apply_clean_whitespace(input: &str) -> String {
    let normalized = normalize_newlines(input);
    let mut out = String::with_capacity(normalized.len());
    let mut blank_run = 0_usize;

    for raw_line in normalized.lines() {
        let mut line = String::with_capacity(raw_line.len());
        let mut prev_space = false;
        for ch in raw_line.chars() {
            if matches!(
                ch,
                '\u{200B}'
                    | '\u{200C}'
                    | '\u{200D}'
                    | '\u{2060}'
                    | '\u{FEFF}'
                    | '\u{00AD}'
            ) {
                continue;
            }
            if ch == '\u{00A0}' || ch == '\u{202F}' || ch == '\u{2009}' || ch == ' ' || ch == '\t'
            {
                if !line.is_empty() && !prev_space {
                    line.push(' ');
                }
                prev_space = true;
            } else {
                line.push(ch);
                prev_space = false;
            }
        }
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !out.is_empty() {
                out.push('\n');
            }
        } else {
            blank_run = 0;
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(trimmed);
            out.push('\n');
        }
    }
    out.trim_end_matches('\n').to_owned()
}

fn is_pdf_bullet(line: &str) -> bool {
    line.starts_with("- ")
        || line.starts_with("* ")
        || line.starts_with("• ")
        || line
            .split_once(". ")
            .is_some_and(|(num, _)| !num.is_empty() && num.chars().all(|c| c.is_ascii_digit()))
}

#[must_use]
pub fn apply_pdf_join(input: &str) -> String {
    let normalized = normalize_newlines(input);
    let raw_lines: Vec<&str> = normalized.lines().map(str::trim).collect();
    let mut out = String::with_capacity(normalized.len());
    let mut cur = String::new();
    let mut cur_is_bullet = false;
    let mut need_paragraph_gap = false;

    for line in raw_lines {
        if line.is_empty() {
            if !cur.is_empty() {
                if !out.is_empty() {
                    out.push_str(if need_paragraph_gap || !cur_is_bullet {
                        "\n\n"
                    } else {
                        "\n"
                    });
                }
                out.push_str(cur.trim());
                cur.clear();
                cur_is_bullet = false;
            }
            need_paragraph_gap = true;
            continue;
        }

        let line_is_bullet = is_pdf_bullet(line);
        if line_is_bullet && !cur.is_empty() {
            if !out.is_empty() {
                out.push_str(if need_paragraph_gap { "\n\n" } else { "\n" });
            }
            out.push_str(cur.trim());
            cur.clear();
            need_paragraph_gap = false;
        }
        if cur.is_empty() {
            cur_is_bullet = line_is_bullet;
        }

        // Only de-hyphenate when hyphen directly follows an alphabetic word char (`dün-\nya`), never `"2025-\n2026"` or `"foo -\nbar"`.
        let prev_before_hyphen = cur
            .strip_suffix('-')
            .and_then(|s| s.chars().next_back())
            .is_some_and(char::is_alphabetic);
        let starts_alpha = line.chars().next().is_some_and(char::is_alphabetic);
        if cur.ends_with('-') && prev_before_hyphen && starts_alpha && !line.starts_with('-') {
            cur.pop();
            cur.push_str(line);
        } else {
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(line);
        }
    }
    if !cur.is_empty() {
        if !out.is_empty() {
            out.push_str(if need_paragraph_gap || !cur_is_bullet {
                "\n\n"
            } else {
                "\n"
            });
        }
        out.push_str(cur.trim());
    }
    out
}

#[must_use]
pub fn tr_char_upper(ch: char) -> String {
    match ch {
        'i' => "İ".to_owned(),
        'ı' => "I".to_owned(),
        'ş' => "Ş".to_owned(),
        'ğ' => "Ğ".to_owned(),
        'ü' => "Ü".to_owned(),
        'ö' => "Ö".to_owned(),
        'ç' => "Ç".to_owned(),
        _ => ch.to_uppercase().collect(),
    }
}

#[must_use]
pub fn tr_char_lower(ch: char) -> String {
    match ch {
        'İ' => "i".to_owned(),
        'I' => "ı".to_owned(),
        'Ş' => "ş".to_owned(),
        'Ğ' => "ğ".to_owned(),
        'Ü' => "ü".to_owned(),
        'Ö' => "ö".to_owned(),
        'Ç' => "ç".to_owned(),
        _ => ch.to_lowercase().collect(),
    }
}

#[must_use]
pub fn to_upper_tr(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 4);
    let mut prev_dot_candidate = false;
    for ch in input.chars() {
        if prev_dot_candidate && ch == '\u{0307}' {
            if out.ends_with('I') {
                out.pop();
                out.push('İ');
            }
            prev_dot_candidate = false;
            continue;
        }
        prev_dot_candidate = matches!(ch, 'i' | 'İ' | 'I');
        out.push_str(&tr_char_upper(ch));
    }
    out
}

#[must_use]
pub fn to_lower_tr(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 4);
    let mut prev_cap_i = false;
    for ch in input.chars() {
        if prev_cap_i && ch == '\u{0307}' {
            out.pop();
            out.push('i');
            prev_cap_i = false;
            continue;
        }
        prev_cap_i = ch == 'I' || ch == 'İ';
        out.push_str(&tr_char_lower(ch));
    }
    out
}

fn normalize_nfd_tr(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_cap_i = false;
    let mut prev_low_i = false;
    for ch in input.chars() {
        if prev_cap_i && ch == '\u{0307}' {
            out.pop();
            out.push('İ');
            prev_cap_i = false;
            prev_low_i = false;
            continue;
        }
        if prev_low_i && ch == '\u{0307}' {
            prev_cap_i = false;
            prev_low_i = false;
            continue;
        }
        prev_cap_i = ch == 'I';
        prev_low_i = ch == 'i' || ch == 'İ';
        out.push(ch);
    }
    out
}

#[must_use]
pub fn to_title_tr(input: &str) -> String {
    let norm = normalize_nfd_tr(input);
    let mut out = String::with_capacity(norm.len() + 4);
    let mut word_start = true;
    for ch in norm.chars() {
        if ch.is_alphanumeric() {
            if word_start {
                out.push_str(&tr_char_upper(ch));
                word_start = false;
            } else {
                out.push_str(&tr_char_lower(ch));
            }
        } else {
            out.push(ch);
            if !matches!(ch, '\'' | '’') {
                word_start = true;
            }
        }
    }
    out
}

fn split_identifier_words(input: &str) -> Vec<String> {
    let norm = normalize_nfd_tr(input);
    let chars: Vec<char> = norm.chars().collect();
    let mut words = Vec::new();
    let mut cur = String::new();

    for (idx, &ch) in chars.iter().enumerate() {
        if ch.is_alphanumeric() {
            let prev = idx.checked_sub(1).and_then(|i| chars.get(i)).copied();
            let next = chars.get(idx + 1).copied();
            let camel_boundary = ch.is_uppercase()
                && !cur.is_empty()
                && (prev.is_some_and(char::is_lowercase)
                    || (prev.is_some_and(char::is_uppercase) && next.is_some_and(char::is_lowercase)));
            if camel_boundary {
                words.push(to_lower_tr(&cur));
                cur.clear();
            }
            cur.push(ch);
        } else if !cur.is_empty() {
            words.push(to_lower_tr(&cur));
            cur.clear();
        }
    }
    if !cur.is_empty() {
        words.push(to_lower_tr(&cur));
    }
    words
}

fn transliterate_tr_ascii(input: &str) -> String {
    let norm = normalize_nfd_tr(input);
    let mut out = String::with_capacity(norm.len());
    for ch in norm.chars() {
        match ch {
            'ç' | 'Ç' => out.push('c'),
            'ğ' | 'Ğ' => out.push('g'),
            'ı' | 'İ' | 'I' => out.push('i'),
            'ö' | 'Ö' => out.push('o'),
            'ş' | 'Ş' => out.push('s'),
            'ü' | 'Ü' => out.push('u'),
            _ => {
                for l in ch.to_lowercase() {
                    if l.is_ascii_alphanumeric() {
                        out.push(l);
                    } else if l.is_whitespace() || matches!(l, '-' | '_' | '/') {
                        out.push(' ');
                    }
                }
            }
        }
    }
    out
}

#[must_use]
pub fn to_snake_case(input: &str) -> String {
    split_identifier_words(input)
        .into_iter()
        .map(|w| transliterate_tr_ascii(&w))
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join("_")
}

#[must_use]
pub fn to_kebab_case(input: &str) -> String {
    split_identifier_words(input)
        .into_iter()
        .map(|w| transliterate_tr_ascii(&w))
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

#[must_use]
pub fn to_constant_case(input: &str) -> String {
    to_snake_case(input).to_ascii_uppercase()
}

#[must_use]
pub fn to_camel_case(input: &str) -> String {
    let words: Vec<String> = split_identifier_words(input)
        .into_iter()
        .map(|w| transliterate_tr_ascii(&w))
        .filter(|w| !w.is_empty())
        .collect();
    let mut out = String::new();
    for (idx, w) in words.iter().enumerate() {
        if idx == 0 {
            out.push_str(w);
        } else {
            let mut chars = w.chars();
            if let Some(first) = chars.next() {
                out.push(first.to_ascii_uppercase());
                out.push_str(chars.as_str());
            }
        }
    }
    out
}

#[must_use]
pub fn to_slug_tr(input: &str) -> String {
    let ascii = transliterate_tr_ascii(input);
    ascii.split_whitespace().collect::<Vec<_>>().join("-")
}

#[must_use]
pub fn format_iban_grouped(input: &str) -> String {
    let trimmed = input.trim();
    if !is_valid_iban(trimmed) {
        return trimmed.to_owned();
    }
    let clean: String = trimmed
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    clean
        .as_bytes()
        .chunks(4)
        .filter_map(|c| std::str::from_utf8(c).ok())
        .collect::<Vec<_>>()
        .join(" ")
}

#[must_use]
pub fn format_iban_compact(input: &str) -> String {
    let trimmed = input.trim();
    if !is_valid_iban(trimmed) {
        return trimmed.to_owned();
    }
    trimmed
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

fn extract_tr_phone_10(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty()
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, ' ' | '-' | '(' | ')' | '+' | '.'))
    {
        return None;
    }
    let digits: String = trimmed.chars().filter(char::is_ascii_digit).collect();
    let body = if digits.len() == 10 {
        digits
    } else if digits.len() == 11 && digits.starts_with('0') {
        digits[1..].to_owned()
    } else if digits.len() == 12 && digits.starts_with("90") {
        digits[2..].to_owned()
    } else if digits.len() == 14 && digits.starts_with("0090") {
        digits[4..].to_owned()
    } else {
        return None;
    };
    let valid_area = body
        .chars()
        .next()
        .is_some_and(|c| matches!(c, '2' | '3' | '4' | '5' | '8'));
    valid_area.then_some(body)
}

#[must_use]
pub fn format_phone_tr_spaced(input: &str) -> String {
    if let Some(d) = extract_tr_phone_10(input) {
        format!("0{} {} {} {}", &d[0..3], &d[3..6], &d[6..8], &d[8..10])
    } else {
        input.trim().to_owned()
    }
}

#[must_use]
pub fn format_phone_tr_e164(input: &str) -> String {
    if let Some(d) = extract_tr_phone_10(input) {
        format!("+90{d}")
    } else {
        input.trim().to_owned()
    }
}

fn host_from_url(url_lower: &str) -> &str {
    let after_scheme = url_lower
        .strip_prefix("https://")
        .or_else(|| url_lower.strip_prefix("http://"))
        .unwrap_or("");
    let host_port = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("");
    host_port
        .rsplit_once('@')
        .map_or(host_port, |(_, h)| h)
        .split(':')
        .next()
        .unwrap_or("")
}

fn is_tracking_query_key(key_raw: &str, host: &str) -> bool {
    let key = key_raw.trim().trim_start_matches('?').to_ascii_lowercase();
    if key.is_empty() {
        return false;
    }
    if key.starts_with("utm_")
        || key.starts_with("ga_")
        || key.starts_with("hsa_")
        || key.starts_with("pd_rd_")
        || key.starts_with("pf_rd_")
        || key.starts_with("ref_")
    {
        return true;
    }
    if key == "si" && (host.ends_with("youtube.com") || host.ends_with("youtu.be") || host == "open.spotify.com") {
        return true;
    }
    if key == "feature" && (host.ends_with("youtube.com") || host.ends_with("youtu.be")) {
        return true;
    }
    if key == "ref"
        && (host.contains("amazon.")
            || host.contains("amzn.")
            || host.ends_with("imdb.com")
            || host.ends_with("facebook.com"))
    {
        return true;
    }
    TRACKING_EXACT_PARAMS.contains(&key.as_str())
}

fn clean_single_url(raw_url: &str) -> String {
    let lower = raw_url.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return raw_url.to_owned();
    }
    let host = host_from_url(&lower);
    let (before_frag, frag) = match raw_url.split_once('#') {
        Some((b, f)) => (b, Some(f)),
        None => (raw_url, None),
    };
    let Some((base, raw_query)) = before_frag.split_once('?') else {
        return raw_url.to_owned();
    };
    let query = raw_query.trim_start_matches('?');
    let kept: Vec<&str> = query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .filter(|pair| {
            let key = pair.split('=').next().unwrap_or("");
            !is_tracking_query_key(key, host)
        })
        .collect();

    let mut out = String::with_capacity(raw_url.len());
    out.push_str(base);
    if !kept.is_empty() {
        out.push('?');
        out.push_str(&kept.join("&"));
    }
    if let Some(f) = frag
        && !f.is_empty()
    {
        out.push('#');
        out.push_str(f);
    }
    out
}

#[must_use]
pub fn clean_url_tracking(input: &str) -> String {
    let trimmed = input.trim();
    if !trimmed.contains(char::is_whitespace) {
        return clean_single_url(trimmed);
    }

    let mut out = String::with_capacity(input.len());
    let mut pos = 0_usize;
    let bytes = input.as_bytes();
    while pos < input.len() {
        let rest = &input[pos..];
        let boundary_ok = pos == 0 || !bytes[pos - 1].is_ascii_alphanumeric();
        let lower_prefix: String = rest.chars().take(8).collect::<String>().to_ascii_lowercase();
        if boundary_ok && (lower_prefix.starts_with("https://") || lower_prefix.starts_with("http://")) {
            let mut end_rel = rest.len();
            for (ci, ch) in rest.char_indices() {
                if ch.is_whitespace() || matches!(ch, '"' | '\'' | '<' | '>' | '`') {
                    end_rel = ci;
                    break;
                }
            }
            let raw_token = &rest[..end_rel];
            let trimmed_url = raw_token.trim_end_matches(['.', ',', ';', ':', '!', '?']);
            let suffix = &raw_token[trimmed_url.len()..];
            out.push_str(&clean_single_url(trimmed_url));
            out.push_str(suffix);
            pos += end_rel;
            continue;
        }
        let ch = rest.chars().next().unwrap_or('\0');
        out.push(ch);
        pos += ch.len_utf8();
    }
    out
}

pub fn json_pretty(input: &str) -> PanomResult<String> {
    let parsed: serde_json::Value = serde_json::from_str(input.trim())
        .map_err(|e| PanomError::Config(format!("Geçersiz JSON: {e}")))?;
    serde_json::to_string_pretty(&parsed)
        .map_err(|e| PanomError::Config(format!("JSON biçimlendirme hatası: {e}")))
}

pub fn json_minify(input: &str) -> PanomResult<String> {
    let parsed: serde_json::Value = serde_json::from_str(input.trim())
        .map_err(|e| PanomError::Config(format!("Geçersiz JSON: {e}")))?;
    serde_json::to_string(&parsed)
        .map_err(|e| PanomError::Config(format!("JSON küçültme hatası: {e}")))
}

#[must_use]
pub fn url_encode_str(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'_' | b'.' | b'~') {
            out.push(*b as char);
        } else {
            out.push('%');
            let _ = write!(out, "{b:02X}");
        }
    }
    out
}

pub fn url_decode_str(input: &str) -> PanomResult<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut in_query = !input.contains("://") && !input.starts_with('/');
    let mut i = 0_usize;
    while i < bytes.len() {
        if bytes[i] == b'?' {
            in_query = true;
            out.push(b'?');
            i += 1;
        } else if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(PanomError::Config("Eksik % hex URL kodlaması".to_owned()));
            }
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3])
                .map_err(|_| PanomError::Config("Geçersiz % UTF-8".to_owned()))?;
            let val = u8::from_str_radix(hex, 16)
                .map_err(|_| PanomError::Config(format!("Geçersiz hex bayt: %{hex}")))?;
            out.push(val);
            i += 3;
        } else if bytes[i] == b'+' && in_query {
            out.push(b' ');
            i += 1;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| PanomError::Config("URL çözüm sonucu UTF-8 değil".to_owned()))
}

#[must_use]
pub fn base64_encode_str(input: &str) -> String {
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64[((n >> 18) & 63) as usize] as char);
        out.push(B64[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            B64[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

pub fn base64_decode_str(input: &str) -> PanomResult<String> {
    let val = |c: u8| -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some(u32::from(c - b'A')),
            b'a'..=b'z' => Some(u32::from(c - b'a') + 26),
            b'0'..=b'9' => Some(u32::from(c - b'0') + 52),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    };
    let mut clean: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if clean.len() % 4 == 1 {
        return Err(PanomError::Config("Geçersiz Base64 uzunluğu".to_owned()));
    }
    if clean.len() % 4 == 2 {
        clean.push(b'=');
        clean.push(b'=');
    } else if clean.len() % 4 == 3 {
        clean.push(b'=');
    }
    let chunk_count = clean.len() / 4;
    let mut out = Vec::with_capacity(chunk_count * 3);
    for (ci, chunk) in clean.chunks(4).enumerate() {
        let is_last = ci + 1 == chunk_count;
        if chunk[0] == b'=' || chunk[1] == b'=' {
            return Err(PanomError::Config("Geçersiz Base64 dolgu konumu".to_owned()));
        }
        let pad2 = chunk[2] == b'=';
        let pad3 = chunk[3] == b'=';
        if (pad2 && !pad3) || (pad3 && !is_last) {
            return Err(PanomError::Config("Geçersiz Base64 '=' dolgu dizilimi".to_owned()));
        }
        let v0 = val(chunk[0]).ok_or_else(|| PanomError::Config("Geçersiz Base64".to_owned()))?;
        let v1 = val(chunk[1]).ok_or_else(|| PanomError::Config("Geçersiz Base64".to_owned()))?;
        let v2 = if pad2 {
            0
        } else {
            val(chunk[2]).ok_or_else(|| PanomError::Config("Geçersiz Base64".to_owned()))?
        };
        let v3 = if pad3 {
            0
        } else {
            val(chunk[3]).ok_or_else(|| PanomError::Config("Geçersiz Base64".to_owned()))?
        };
        let packed = (v0 << 18) | (v1 << 12) | (v2 << 6) | v3;
        out.push(((packed >> 16) & 0xff) as u8);
        if !pad2 {
            out.push(((packed >> 8) & 0xff) as u8);
        }
        if !pad3 {
            out.push((packed & 0xff) as u8);
        }
    }
    String::from_utf8(out).map_err(|_| PanomError::Config("Base64 çıktısı geçerli UTF-8 değil".to_owned()))
}

#[must_use]
pub fn lines_dedup(input: &str) -> String {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let normalized = normalize_newlines(input);
    for line in normalized.lines() {
        if seen.insert(line) {
            out.push(line);
        }
    }
    out.join("\n")
}

#[must_use]
fn tr_collation_rank(ch: char) -> (u32, u32) {
    match ch {
        'A' | 'a' | 'Â' | 'â' => (10, u32::from(ch)),
        'B' | 'b' => (20, u32::from(ch)),
        'C' | 'c' => (30, u32::from(ch)),
        'Ç' | 'ç' => (35, u32::from(ch)),
        'D' | 'd' => (40, u32::from(ch)),
        'E' | 'e' => (50, u32::from(ch)),
        'F' | 'f' => (60, u32::from(ch)),
        'G' | 'g' => (70, u32::from(ch)),
        'Ğ' | 'ğ' => (75, u32::from(ch)),
        'H' | 'h' => (80, u32::from(ch)),
        'I' | 'ı' => (90, u32::from(ch)),
        'İ' | 'i' | 'Î' | 'î' => (95, u32::from(ch)),
        'J' | 'j' => (100, u32::from(ch)),
        'K' | 'k' => (110, u32::from(ch)),
        'L' | 'l' => (120, u32::from(ch)),
        'M' | 'm' => (130, u32::from(ch)),
        'N' | 'n' => (140, u32::from(ch)),
        'O' | 'o' => (150, u32::from(ch)),
        'Ö' | 'ö' => (155, u32::from(ch)),
        'P' | 'p' => (160, u32::from(ch)),
        'Q' | 'q' => (170, u32::from(ch)),
        'R' | 'r' => (180, u32::from(ch)),
        'S' | 's' => (190, u32::from(ch)),
        'Ş' | 'ş' => (195, u32::from(ch)),
        'T' | 't' => (200, u32::from(ch)),
        'U' | 'u' | 'Û' | 'û' => (210, u32::from(ch)),
        'Ü' | 'ü' => (215, u32::from(ch)),
        'V' | 'v' => (220, u32::from(ch)),
        'W' | 'w' => (230, u32::from(ch)),
        'X' | 'x' => (240, u32::from(ch)),
        'Y' | 'y' => (250, u32::from(ch)),
        'Z' | 'z' => (260, u32::from(ch)),
        _ => (1000 + u32::from(ch), u32::from(ch)),
    }
}

#[must_use]
fn compare_lines_tr_fallback(a: &str, b: &str) -> std::cmp::Ordering {
    let mut it_a = normalize_nfd_tr(a).chars().map(tr_collation_rank).collect::<Vec<_>>().into_iter();
    let mut it_b = normalize_nfd_tr(b).chars().map(tr_collation_rank).collect::<Vec<_>>().into_iter();
    loop {
        match (it_a.next(), it_b.next()) {
            (Some((pa, sa)), Some((pb, sb))) => {
                if pa != pb {
                    return pa.cmp(&pb);
                }
                if sa != sb {
                    // Defer secondary case difference unless equal on primary weights
                    let rest_cmp = it_a.clone().map(|x| x.0).cmp(it_b.clone().map(|x| x.0));
                    if rest_cmp != std::cmp::Ordering::Equal {
                        return rest_cmp;
                    }
                    return sa.cmp(&sb);
                }
            }
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (None, None) => return std::cmp::Ordering::Equal,
        }
    }
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
fn sort_lines_tr_win32(lines: &mut Vec<&str>) {
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::Globalization::{
        CompareStringEx, LINGUISTIC_IGNORECASE, NORM_LINGUISTIC_CASING, SORT_DIGITSASNUMBERS,
    };
    use windows::core::w;

    let locale = w!("tr-TR");
    let flags = LINGUISTIC_IGNORECASE | NORM_LINGUISTIC_CASING | SORT_DIGITSASNUMBERS;
    let keyed: Vec<(usize, Vec<u16>)> = lines
        .iter()
        .enumerate()
        .map(|(idx, s)| (idx, s.encode_utf16().collect()))
        .collect();
    let mut order: Vec<usize> = (0..keyed.len()).collect();

    order.sort_by(|&ia, &ib| {
        let res = unsafe {
            CompareStringEx(
                locale,
                flags,
                &keyed[ia].1,
                &keyed[ib].1,
                None,
                None,
                Some(LPARAM(0)),
            )
        };
        match res.0 {
            1 => std::cmp::Ordering::Less,
            3 => std::cmp::Ordering::Greater,
            _ => std::cmp::Ordering::Equal,
        }
    });

    let orig = lines.clone();
    for (pos, old_idx) in order.into_iter().enumerate() {
        lines[pos] = orig[old_idx];
    }
}

#[must_use]
pub fn lines_sort_tr(input: &str) -> String {
    let normalized = normalize_newlines(input);
    let mut lines: Vec<&str> = normalized.lines().collect();
    #[cfg(target_os = "windows")]
    {
        sort_lines_tr_win32(&mut lines);
    }
    #[cfg(not(target_os = "windows"))]
    {
        lines.sort_by(|a, b| compare_lines_tr_fallback(a, b));
    }
    let _ = compare_lines_tr_fallback;
    lines.join("\n")
}

#[must_use]
pub fn lines_remove_empty(input: &str) -> String {
    normalize_newlines(input)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[must_use]
pub fn lines_number(input: &str) -> String {
    normalize_newlines(input)
        .lines()
        .enumerate()
        .map(|(i, l)| format!("{}. {l}", i + 1))
        .collect::<Vec<_>>()
        .join("\n")
}

#[must_use]
pub fn lines_join_csv(input: &str) -> String {
    normalize_newlines(input)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

#[must_use]
pub fn redact_secrets(input: &str) -> String {
    PrivacySanitizer::global().sanitize(input)
}

#[must_use]
pub fn detect_text_kind_hint(input: &str) -> &'static str {
    classify_text(input).content_type
}
