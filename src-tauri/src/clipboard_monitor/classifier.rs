#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextClassification {
    pub content_type: &'static str,
    pub is_secret: bool,
    pub secret_kind: Option<&'static str>,
    pub masked_preview: Option<String>,
}

/// Checks if a process uses heavy delayed clipboard rendering (`WM_RENDERFORMAT` risks),
/// where clipboard capture should stick strictly to lightweight primary payloads.
#[must_use]
pub fn is_heavy_delayed_render_app(process_name: Option<&str>) -> bool {
    let Some(name) = process_name else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "excel.exe" | "winword.exe" | "powerpnt.exe" | "photoshop.exe" | "soffice.bin"
    )
}

/// Computes Shannon entropy in bits per byte/character over ASCII tokens.
#[must_use]
#[allow(clippy::cast_precision_loss)]
pub fn shannon_entropy(s: &str) -> f64 {
    if s.is_empty() {
        return 0.0;
    }
    let mut counts = [0_u32; 256];
    let mut total = 0_u32;
    for b in s.bytes() {
        counts[usize::from(b)] += 1;
        total += 1;
    }
    let len = f64::from(total);
    let mut ent = 0.0_f64;
    for c in counts {
        if c > 0 {
            let p = f64::from(c) / len;
            ent -= p * p.log2();
        }
    }
    ent
}

/// Validates ISO 13616 IBAN (`TR` 26 chars or 15..=34 alphanumeric international) via mod-97.
#[must_use]
pub fn is_valid_iban(raw: &str) -> bool {
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let len = cleaned.len();
    if !(15..=34).contains(&len) {
        return false;
    }
    let bytes = cleaned.as_bytes();
    if !bytes[0].is_ascii_alphabetic()
        || !bytes[1].is_ascii_alphabetic()
        || !bytes[2].is_ascii_digit()
        || !bytes[3].is_ascii_digit()
    {
        return false;
    }
    if bytes[0] == b'T' && bytes[1] == b'R' && len != 26 {
        return false;
    }
    if !bytes[4..].iter().all(u8::is_ascii_alphanumeric) {
        return false;
    }

    let mut rem: u32 = 0;
    for &b in bytes[4..].iter().chain(bytes[..4].iter()) {
        if b.is_ascii_digit() {
            rem = (rem * 10 + u32::from(b - b'0')) % 97;
        } else {
            let val = u32::from(b - b'A' + 10);
            rem = (rem * 10 + (val / 10)) % 97;
            rem = (rem * 10 + (val % 10)) % 97;
        }
    }
    rem == 1
}

/// Validates Turkish Republic Identity Number (11 digits, official mod-10 checksum on 10th & 11th digits).
#[must_use]
#[cfg_attr(not(test), allow(dead_code))]
pub fn is_valid_tckn(raw: &str) -> bool {
    crate::logging::is_valid_tckn(raw.trim())
}

/// Validates Turkish Tax Identification Number (VKN, 10 digits mod-10 algorithm).
#[must_use]
pub fn is_valid_vkn(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.len() != 10 || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let d: Vec<u32> = trimmed.bytes().map(|b| u32::from(b - b'0')).collect();
    let mut total = 0_u32;
    for (i, &di) in d.iter().enumerate().take(9) {
        let p = (di + 9 - u32::try_from(i).unwrap_or(0)) % 10;
        let q = (p * (1_u32 << (9 - i))) % 9;
        if p != 0 && q == 0 {
            total += 9;
        } else {
            total += q;
        }
    }
    ((10 - (total % 10)) % 10) == d[9]
}

fn has_valid_card_iin_prefix(digits: &[u8]) -> bool {
    let len = digits.len();
    let d0 = digits[0];
    let p2 = (digits[0] - b'0') * 10 + (digits[1] - b'0');
    let p4: u16 = digits[..4]
        .iter()
        .fold(0_u16, |acc, &b| acc * 10 + u16::from(b - b'0'));
    // Visa (4), Mastercard (51-55 / 2221-2720), Amex (34/37), Troy (9792 / 6500..6599), Discover/Mir/JCB/Diners
    (d0 == b'4' && matches!(len, 13 | 16 | 19))
        || ((51..=55).contains(&p2) && len == 16)
        || ((2221..=2720).contains(&p4) && len == 16)
        || ((p2 == 34 || p2 == 37) && len == 15)
        || (p4 == 9792 && len == 16)
        || ((6500..=6599).contains(&p4) && len == 16)
        || (matches!(p2, 30 | 36 | 38) && (14..=16).contains(&len))
        || ((3528..=3589).contains(&p4) && len == 16)
        || (p4 == 6011 && (16..=19).contains(&len))
}

/// Validates a payment card number with strict IIN/BIN prefix + Luhn checksum to avoid invoice false positives.
#[must_use]
pub fn is_valid_credit_card(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b' ' || b == b'-')
    {
        return false;
    }
    let digits: Vec<u8> = trimmed
        .bytes()
        .filter(u8::is_ascii_digit)
        .collect();
    if !(13..=19).contains(&digits.len()) || !has_valid_card_iin_prefix(&digits) {
        return false;
    }

    let mut sum = 0_u32;
    let mut double = false;
    for &b in digits.iter().rev() {
        let mut n = u32::from(b - b'0');
        if double {
            n *= 2;
            if n > 9 {
                n -= 9;
            }
        }
        sum += n;
        double = !double;
    }
    sum.is_multiple_of(10)
}

/// Scans short multi-word text (<= 512 bytes) for an embedded payment card sequence.
fn find_embedded_credit_card(raw: &str) -> Option<String> {
    if raw.len() > 512 {
        return None;
    }
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            let mut end = i;
            while end < bytes.len()
                && (bytes[end].is_ascii_digit() || matches!(bytes[end], b' ' | b'-'))
            {
                end += 1;
            }
            let cand = raw[start..end].trim_end_matches([' ', '-']);
            if is_valid_credit_card(cand) {
                return Some(cand.to_owned());
            }
            i = end;
        } else {
            i += 1;
        }
    }
    None
}

/// Scans short multi-word text (<= 512 bytes) for an embedded 11-digit TCKN.
fn find_embedded_tckn(raw: &str) -> Option<&str> {
    if raw.len() > 512 {
        return None;
    }
    raw.split(|c: char| !c.is_ascii_digit())
        .find(|tok| crate::logging::is_valid_tckn(tok))
}

#[must_use]
pub fn is_tagged_vkn(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    if !(lower.starts_with("vkn")
        || lower.starts_with("vergi no")
        || lower.starts_with("vergi kimlik"))
    {
        return false;
    }
    raw.split(|c: char| !c.is_ascii_digit())
        .any(is_valid_vkn)
}

#[must_use]
pub fn is_otp_code(raw: &str) -> bool {
    let t = raw.trim();
    let bytes = t.as_bytes();
    if bytes.is_empty()
        || !bytes.first().is_some_and(u8::is_ascii_digit)
        || !bytes.last().is_some_and(u8::is_ascii_digit)
    {
        return false;
    }
    let mut digits = 0_usize;
    let mut seps = 0_usize;
    for &b in bytes {
        if b.is_ascii_digit() {
            digits += 1;
        } else if matches!(b, b' ' | b'-') {
            seps += 1;
        } else {
            return false;
        }
    }
    matches!(digits, 6 | 8) && seps <= 1
}

#[must_use]
pub fn extract_url_domain(raw: &str) -> Option<String> {
    let t = raw.trim();
    let rest = if let Some(r) = t.strip_prefix("https://").or_else(|| t.strip_prefix("http://")) {
        r
    } else {
        let lower = t.to_ascii_lowercase();
        let idx = lower.find("://")?;
        let scheme = &lower[..idx];
        if scheme != "http" && scheme != "https" {
            return None;
        }
        &t[idx + 3..]
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = host_port
        .split(':')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if host.is_empty() || !host.contains('.') {
        return None;
    }
    Some(host)
}

#[must_use]
pub fn is_valid_url(raw: &str) -> bool {
    let t = raw.trim();
    if t.contains(char::is_whitespace) || t.len() < 10 {
        return false;
    }
    let lower = t.to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://")) && t.contains('.')
}

#[must_use]
pub fn is_valid_email(raw: &str) -> bool {
    let t = raw.trim();
    if t.contains(char::is_whitespace) || t.len() < 5 || t.len() > 254 {
        return false;
    }
    let Some((local, domain)) = t.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && domain.contains('.')
}

#[must_use]
pub fn is_valid_phone(raw: &str) -> bool {
    let t = raw.trim();
    if t.is_empty()
        || !t
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b' ' | b'(' | b')'))
    {
        return false;
    }
    let digits: usize = t.bytes().filter(u8::is_ascii_digit).count();
    (10..=15).contains(&digits) && (t.starts_with('+') || t.starts_with("05") || t.starts_with('0'))
}

#[must_use]
pub fn is_color_hex(raw: &str) -> bool {
    let t = raw.trim();
    let Some(hex) = t.strip_prefix('#') else {
        return false;
    };
    matches!(hex.len(), 3 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

#[must_use]
pub fn is_valid_json(raw: &str) -> bool {
    let t = raw.trim();
    ((t.starts_with('{') && t.ends_with('}')) || (t.starts_with('[') && t.ends_with(']')))
        && t.len() >= 2
        && serde_json::from_str::<serde_json::Value>(t).is_ok()
}

#[must_use]
pub fn is_code_snippet(raw: &str) -> bool {
    let lines: Vec<&str> = raw.lines().collect();
    let has_keywords = raw.contains("fn ")
        || raw.contains("function ")
        || raw.contains("const ")
        || raw.contains("import ")
        || raw.contains("SELECT ")
        || raw.contains("class ")
        || raw.contains("return ")
        || raw.contains("async ")
        || raw.contains("=>");
    let has_braces = raw.contains('{') && raw.contains('}');
    (lines.len() >= 2 && (has_keywords || has_braces))
        || (has_keywords && (raw.contains(';') || has_braces))
}

/// Detects high-risk 2026 tokens, private keys, JWTs, or hex crypto keys with entropy guard.
#[must_use]
pub fn detect_secret_token(raw: &str) -> Option<(&'static str, &str)> {
    let t = raw.trim();
    if t.contains("PRIVATE KEY-----") || t.contains("OPENSSH PRIVATE KEY") {
        return Some(("private_key", t));
    }

    for token in t.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '=' | ':' | ',' | ';' | '"' | '\'' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>'
            )
    }) {
        let clean = token.trim();
        if clean.len() < 16 {
            continue;
        }
        // JWT 3 base64url segments starting with eyJ
        if clean.starts_with("eyJ")
            && clean.matches('.').count() == 2
            && clean.len() >= 36
            && shannon_entropy(clean) >= 3.6
        {
            return Some(("jwt_token", clean));
        }

        let known_prefix = clean.starts_with("sk-proj-")
            || clean.starts_with("sk-svcacct-")
            || clean.starts_with("sk-ant-")
            || clean.starts_with("sk_live_")
            || clean.starts_with("rk_live_")
            || clean.starts_with("whsec_")
            || clean.starts_with("github_pat_")
            || clean.starts_with("ghp_")
            || clean.starts_with("gho_")
            || clean.starts_with("ghu_")
            || clean.starts_with("ghs_")
            || clean.starts_with("ghr_")
            || clean.starts_with("AKIA")
            || clean.starts_with("ASIA")
            || clean.starts_with("AIza")
            || clean.starts_with("xoxb-")
            || clean.starts_with("xoxp-")
            || clean.starts_with("xoxa-")
            || clean.starts_with("xapp-")
            || (clean.starts_with("sk-") && clean.len() >= 32);

        if known_prefix
            && clean
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            && shannon_entropy(clean) >= 3.6
        {
            return Some(("api_key", clean));
        }

        // 0x-prefixed 64-hex private / wallet key
        if let Some(hex_body) = clean.strip_prefix("0x")
            && hex_body.len() == 64
            && hex_body.bytes().all(|b| b.is_ascii_hexdigit())
            && shannon_entropy(hex_body) >= 3.4
        {
            return Some(("crypto_key", clean));
        }
    }

    None
}

#[must_use]
pub fn mask_secret_preview(raw: &str, secret_kind: &str) -> String {
    let trimmed = raw.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 6 || secret_kind == "otp" {
        return format!("•••••• ({secret_kind})");
    }
    if secret_kind == "private_key" {
        return "•••• [ÖZEL ANAHTAR] ••••".to_owned();
    }
    let tail: String = chars[chars.len().saturating_sub(4)..].iter().collect();
    if secret_kind == "card" {
        return format!("•••• •••• •••• {tail}");
    }
    if secret_kind == "tckn" {
        let head: String = chars[..2].iter().collect();
        return format!("{head}••••{tail} (tckn)");
    }
    if secret_kind == "api_key" && chars.len() >= 12 {
        let head: String = chars[..7].iter().collect();
        return format!("{head}••••{tail}");
    }
    let head: String = chars[..2].iter().collect();
    format!("{head}••••{tail}")
}

fn classify_public_content_type(trimmed: &str) -> &'static str {
    if is_valid_iban(trimmed) {
        "iban"
    } else if is_valid_url(trimmed) {
        "url"
    } else if is_valid_email(trimmed) {
        "email"
    } else if is_color_hex(trimmed) {
        "color_hex"
    } else if is_tagged_vkn(trimmed) {
        "vkn"
    } else if is_valid_phone(trimmed) {
        "phone"
    } else if is_valid_json(trimmed) {
        "json"
    } else if is_code_snippet(trimmed) {
        "code"
    } else {
        "text"
    }
}

#[must_use]
pub fn classify_text(raw: &str) -> TextClassification {
    let trimmed = raw.trim();
    if let Some((kind, matched_tok)) = detect_secret_token(trimmed) {
        return TextClassification {
            content_type: "secret",
            is_secret: true,
            secret_kind: Some(kind),
            masked_preview: Some(mask_secret_preview(matched_tok, kind)),
        };
    }
    if let Some(card_match) = find_embedded_credit_card(trimmed) {
        return TextClassification {
            content_type: "secret",
            is_secret: true,
            secret_kind: Some("card"),
            masked_preview: Some(mask_secret_preview(&card_match, "card")),
        };
    }
    if let Some(tckn_match) = find_embedded_tckn(trimmed) {
        return TextClassification {
            content_type: "secret",
            is_secret: true,
            secret_kind: Some("tckn"),
            masked_preview: Some(mask_secret_preview(tckn_match, "tckn")),
        };
    }
    if is_valid_iban(trimmed) {
        return TextClassification {
            content_type: "iban",
            is_secret: false,
            secret_kind: None,
            masked_preview: None,
        };
    }
    if is_otp_code(trimmed) {
        return TextClassification {
            content_type: "otp",
            is_secret: true,
            secret_kind: Some("otp"),
            masked_preview: Some(mask_secret_preview(trimmed, "otp")),
        };
    }
    TextClassification {
        content_type: classify_public_content_type(trimmed),
        is_secret: false,
        secret_kind: None,
        masked_preview: None,
    }
}

#[must_use]
pub fn default_ignored_processes() -> Vec<String> {
    vec![
        "keepassxc.exe".to_owned(),
        "keepass.exe".to_owned(),
        "bitwarden.exe".to_owned(),
        "1password.exe".to_owned(),
        "enpass.exe".to_owned(),
        "dashlane.exe".to_owned(),
        "lastpass.exe".to_owned(),
        "roboform.exe".to_owned(),
    ]
}

#[must_use]
pub fn is_process_ignored(process_name: Option<&str>, blacklist: &[String]) -> bool {
    let Some(name) = process_name else {
        return false;
    };
    let target = name.trim();
    if target.is_empty() {
        return false;
    }
    blacklist.iter().any(|entry| {
        let e = entry.trim();
        !e.is_empty() && e.eq_ignore_ascii_case(target)
    })
}

/// Detects private/incognito browsing windows on desktop browsers to protect user privacy.
#[must_use]
pub fn is_incognito_browser_window(
    process_name: Option<&str>,
    window_title: Option<&str>,
) -> bool {
    let Some(proc_name) = process_name.map(str::trim) else {
        return false;
    };
    let lower_proc = proc_name.to_ascii_lowercase();
    let is_browser = matches!(
        lower_proc.as_str(),
        "chrome.exe"
            | "msedge.exe"
            | "firefox.exe"
            | "brave.exe"
            | "opera.exe"
            | "vivaldi.exe"
            | "zen.exe"
            | "floorp.exe"
            | "librewolf.exe"
            | "waterfox.exe"
            | "chromium.exe"
            | "thorium.exe"
            | "arc.exe"
    );
    if !is_browser {
        return false;
    }
    let Some(title) = window_title.map(str::trim) else {
        return false;
    };
    let lower_title = title.to_lowercase().replace('\u{307}', "");
    [
        "inprivate",
        "incognito",
        "inkognito",
        "incógnito",
        "private browsing",
        "private window",
        "navigation privée",
        "navegación privada",
        "gizli sekme",
        "gizli pencere",
        "(gizli)",
        "[gizli]",
        "- gizli",
        "özel gezinti",
        "özel pencere",
        "(özel)",
    ]
    .iter()
    .any(|marker| lower_title.contains(marker))
}
