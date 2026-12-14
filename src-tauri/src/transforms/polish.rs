use std::borrow::Cow;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use super::core_ops::tr_char_upper;

pub const MAX_POLISH_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PolishOutcome {
    pub text: String,
    pub protected_count: usize,
    pub changes_made: usize,
    pub guard_skipped: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpellIssue {
    pub word: String,
    pub start_char: usize,
    pub length_chars: usize,
    pub action: String,
    pub replacement: Option<String>,
    pub suggestions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpellCheckReport {
    pub available: bool,
    pub language: String,
    pub message: String,
    pub issues: Vec<SpellIssue>,
}

pub struct TextPolishWizard;

fn generate_polish_nonce() -> u64 {
    let mut b = [0_u8; 8];
    if getrandom::fill(&mut b).is_ok() {
        u64::from_le_bytes(b)
    } else {
        0x9E37_79B9_7F4A_7C15
    }
}

fn is_email_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-')
}

fn is_url_stop(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, '"' | '\'' | '<' | '>' | '`')
}

fn trim_trailing_punct_from_url(raw: &str) -> &str {
    let mut end = raw.len();
    while end > 0 {
        let last = raw[..end].chars().next_back().unwrap_or(' ');
        if matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | ')') {
            if last == ')' && raw[..end].matches('(').count() >= raw[..end].matches(')').count() {
                break;
            }
            end -= last.len_utf8();
        } else {
            break;
        }
    }
    &raw[..end]
}

fn prev_char_before(input: &str, pos: usize) -> Option<char> {
    input[..pos].chars().next_back()
}

fn find_closing_fence(after_open: &str, fence_ch: char, open_len: usize) -> Option<usize> {
    let mut offset = 0_usize;
    let first_nl = after_open.find('\n')?;
    offset += first_nl + 1;
    while offset <= after_open.len() {
        let rem = &after_open[offset..];
        let line_len = rem.find('\n').map_or(rem.len(), |n| n + 1);
        let line = &rem[..line_len].trim_end_matches(['\r', '\n']);
        let trimmed = line.trim_start_matches([' ', '\t']);
        let run = trimmed.chars().take_while(|&c| c == fence_ch).count();
        if run >= open_len && trimmed[run..].trim().is_empty() {
            return Some(offset + line.len());
        }
        if line_len == 0 {
            break;
        }
        offset += line_len;
    }
    None
}

fn match_protected_span(input: &str, pos: usize) -> Option<(usize, usize)> {
    let rest = &input[pos..];
    let prev_ch = prev_char_before(input, pos);
    let at_line_start = pos == 0 || prev_ch == Some('\n');

    // 1. Fenced code blocks (` ``` ` / `~~~`, 3+ fence chars, optional leading indent)
    if at_line_start {
        let indent = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        let after_ind = &rest[indent..];
        if let Some(fch) = after_ind.chars().next().filter(|&c| c == '`' || c == '~') {
            let open_len = after_ind.chars().take_while(|&c| c == fch).count();
            if open_len >= 3 {
                let fence_end = if let Some(rel) = find_closing_fence(&after_ind[open_len..], fch, open_len) {
                    pos + indent + open_len + rel
                } else {
                    input.len()
                };
                return Some((pos + indent, fence_end));
            }
        }
    }

    // 2. Inline code (`...` or ``...``) on same line
    if rest.starts_with('`') {
        let tick_len = rest.chars().take_while(|&c| c == '`').count();
        if (1..=2).contains(&tick_len) {
            let delim = &rest[..tick_len];
            if let Some(rel_end) = rest[tick_len..].find(delim)
                && !rest[tick_len..tick_len + rel_end].contains('\n')
            {
                return Some((pos, pos + tick_len + rel_end + tick_len));
            }
        }
    }

    // 3. HTTP/HTTPS URLs (case-insensitive scheme, proper UTF-8 boundary)
    let boundary_ok = prev_ch.is_none_or(|c| !c.is_alphanumeric());
    let scheme_prefix: String = rest.chars().take(8).collect::<String>().to_ascii_lowercase();
    if boundary_ok && (scheme_prefix.starts_with("https://") || scheme_prefix.starts_with("http://")) {
        let mut end_rel = rest.len();
        for (ci, ch) in rest.char_indices() {
            if is_url_stop(ch) {
                end_rel = ci;
                break;
            }
        }
        let candidate = trim_trailing_punct_from_url(&rest[..end_rel]);
        if candidate.len() > 8 {
            return Some((pos, pos + candidate.len()));
        }
    }

    // 4. Email addresses (including before trailing sentence punctuation `ali@panom.tr.`)
    if boundary_ok && rest.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric) {
        let mut scan = 0_usize;
        while scan < rest.len() && is_email_char(rest.as_bytes()[scan]) {
            scan += 1;
        }
        if scan > 0 && scan < rest.len() && rest.as_bytes()[scan] == b'@' {
            let dom_start = scan + 1;
            let mut dom_end = dom_start;
            while dom_end < rest.len()
                && (rest.as_bytes()[dom_end].is_ascii_alphanumeric()
                    || matches!(rest.as_bytes()[dom_end], b'.' | b'-'))
            {
                dom_end += 1;
            }
            while dom_end > dom_start && rest.as_bytes()[dom_end - 1] == b'.' {
                dom_end -= 1;
            }
            let dom = &rest[dom_start..dom_end];
            if !dom.is_empty() && dom.contains('.') && !dom.starts_with('.') {
                return Some((pos, pos + dom_end));
            }
        }
    }

    None
}

fn isolate_protected_blocks(input: &str, nonce: u64) -> (Cow<'_, str>, Vec<String>) {
    let mut placeholders: Vec<String> = Vec::new();
    let mut out = String::new();
    let mut copied_until = 0_usize;
    let mut pos = 0_usize;

    while pos < input.len() {
        if let Some((orig_start, orig_end)) = match_protected_span(input, pos) {
            if out.is_empty() {
                out.reserve(input.len());
            }
            out.push_str(&input[copied_until..orig_start]);
            let idx = placeholders.len();
            placeholders.push(input[orig_start..orig_end].to_owned());
            let _ = write!(out, "\u{0001}PROT_{nonce:016x}_{idx}\u{0002}");
            copied_until = orig_end;
            pos = orig_end;
            continue;
        }
        let ch = input[pos..].chars().next().unwrap_or('\0');
        pos += ch.len_utf8();
    }

    if placeholders.is_empty() {
        (Cow::Borrowed(input), Vec::new())
    } else {
        out.push_str(&input[copied_until..]);
        (Cow::Owned(out), placeholders)
    }
}

/// Single-pass `O(N)` placeholder restoration — prevents placeholder injection and quadratic reallocation.
fn restore_protected_blocks(input: &str, nonce: u64, placeholders: &[String]) -> String {
    if placeholders.is_empty() {
        return input.to_owned();
    }
    let prefix = format!("\u{0001}PROT_{nonce:016x}_");
    let mut out = String::with_capacity(input.len() + placeholders.iter().map(String::len).sum::<usize>());
    let mut pos = 0_usize;

    while let Some(rel) = input[pos..].find(&prefix) {
        let start = pos + rel;
        out.push_str(&input[pos..start]);
        let after_prefix = &input[start + prefix.len()..];
        if let Some(end_marker) = after_prefix.find('\u{0002}')
            && let Ok(idx) = after_prefix[..end_marker].parse::<usize>()
            && let Some(orig) = placeholders.get(idx)
        {
            out.push_str(orig);
            pos = start + prefix.len() + end_marker + 1;
        } else {
            out.push_str(&prefix);
            pos = start + prefix.len();
        }
    }
    out.push_str(&input[pos..]);
    out
}

fn normalize_single_line(raw: &str) -> String {
    let trimmed_end = raw.trim_end_matches([' ', '\t']);
    let indent_len = trimmed_end.len() - trimmed_end.trim_start_matches([' ', '\t']).len();
    let indent = &trimmed_end[..indent_len];
    let body = &trimmed_end[indent_len..];

    let mut collapsed = String::with_capacity(trimmed_end.len());
    collapsed.push_str(indent);

    // Bullet alignment (`*   `, `-   `, `•   `, `1.   `) using exact char-safe prefix
    let mut work_body = body;
    let bullet_matched = body
        .strip_prefix("* ")
        .map(|r| ("* ", r))
        .or_else(|| body.strip_prefix("- ").map(|r| ("- ", r)))
        .or_else(|| body.strip_prefix("• ").map(|r| ("• ", r)));

    if let Some((prefix, rest)) = bullet_matched {
        collapsed.push_str(prefix);
        work_body = rest.trim_start_matches([' ', '\t']);
    } else if let Some((num, rest)) = body.split_once(". ")
        && !num.is_empty()
        && num.chars().all(|c| c.is_ascii_digit())
    {
        collapsed.push_str(num);
        collapsed.push_str(". ");
        work_body = rest.trim_start_matches([' ', '\t']);
    }

    let mut prev_ws = false;
    for ch in work_body.chars() {
        if ch == ' ' || ch == '\t' || ch == '\u{00A0}' {
            if !prev_ws {
                collapsed.push(' ');
            }
            prev_ws = true;
        } else {
            collapsed.push(ch);
            prev_ws = false;
        }
    }

    // Remove stray space immediately before `, . ; : ! ?` while preserving `...`
    let chars: Vec<char> = collapsed.chars().collect();
    let mut final_line = String::with_capacity(collapsed.len());
    for (idx, &ch) in chars.iter().enumerate() {
        if ch == ' '
            && let Some(&next) = chars.get(idx + 1)
            && matches!(next, ',' | '.' | ';' | ':' | '!' | '?')
        {
            let next2 = chars.get(idx + 2).copied();
            if !(next == '.' && next2 == Some('.')) {
                continue;
            }
        }
        final_line.push(ch);
    }
    final_line
}

fn is_tr_abbreviation_before_dot(chars: &[char], dot_idx: usize) -> bool {
    const ABBREVS: &[&str] = &[
        "dr", "prof", "av", "doç", "doc", "yrd", "uzm", "alb", "bnb", "vb", "vs", "vd", "bkz",
        "yy", "st", "km", "cm", "mm", "kg", "tl", "mah", "cad", "sok", "no", "apt", "inc", "ltd",
        "aş", "as",
    ];
    let mut start = dot_idx;
    while start > 0 && chars[start - 1].is_alphabetic() {
        start -= 1;
    }
    if start == dot_idx {
        return false;
    }
    let word: String = chars[start..dot_idx]
        .iter()
        .map(|c| match c {
            'İ' => 'i',
            'I' => 'ı',
            _ => c.to_lowercase().next().unwrap_or(*c),
        })
        .collect();
    ABBREVS.contains(&word.as_str())
}

fn capitalize_sentences_tr(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len() + 8);
    let mut cap_next = true;
    let mut in_placeholder = false;

    for (idx, &ch) in chars.iter().enumerate() {
        if ch == '\u{0001}' {
            in_placeholder = true;
            out.push(ch);
            cap_next = false;
            continue;
        }
        if ch == '\u{0002}' {
            in_placeholder = false;
            out.push(ch);
            continue;
        }
        if in_placeholder {
            out.push(ch);
            continue;
        }

        if ch == '\n' {
            out.push(ch);
            let prev = idx.checked_sub(1).and_then(|i| chars.get(i)).copied();
            if prev.is_none_or(|p| matches!(p, '\n' | '.' | '!' | '?' | ':')) {
                cap_next = true;
            }
            continue;
        }

        if cap_next && ch.is_alphabetic() {
            out.push_str(&tr_char_upper(ch));
            cap_next = false;
            continue;
        }

        out.push(ch);
        if matches!(ch, '!' | '?') {
            cap_next = true;
        } else if ch == '.' {
            let next = chars.get(idx + 1).copied();
            let prev_digit = idx > 0 && chars[idx - 1].is_ascii_digit();
            let next_whitespace_or_end = next.is_none_or(char::is_whitespace);
            let is_ellipsis = next == Some('.') || (idx > 0 && chars[idx - 1] == '.');
            let is_abbrev = is_tr_abbreviation_before_dot(&chars, idx);
            // Require whitespace/newline after `.` (protects `main.rs`, `config.json`, `panom.tr`) and ignore ordinals/abbrevs
            if next_whitespace_or_end && !is_ellipsis && !is_abbrev && !prev_digit {
                cap_next = true;
            }
        } else if !ch.is_whitespace() && !matches!(ch, '"' | '\'' | '(' | '[' | '-' | '*' | '•' | '“' | '«') {
            cap_next = false;
        }
    }
    out
}

impl TextPolishWizard {
    #[must_use]
    pub fn polish(input: &str) -> PolishOutcome {
        if input.len() > MAX_POLISH_BYTES {
            return PolishOutcome {
                text: input.to_owned(),
                protected_count: 0,
                changes_made: 0,
                guard_skipped: true,
            };
        }

        let nonce = generate_polish_nonce();
        let unified_cow: Cow<'_, str> = if input.contains('\r') {
            Cow::Owned(input.replace("\r\n", "\n").replace('\r', "\n"))
        } else {
            Cow::Borrowed(input)
        };
        let (isolated, placeholders) = isolate_protected_blocks(&unified_cow, nonce);

        let mut cleaned_lines: Vec<String> = Vec::new();
        let mut empty_run = 0_usize;
        for line in isolated.split('\n') {
            let norm = normalize_single_line(line);
            if norm.trim().is_empty() {
                empty_run += 1;
                if empty_run <= 1 && !cleaned_lines.is_empty() {
                    cleaned_lines.push(String::new());
                }
            } else {
                empty_run = 0;
                cleaned_lines.push(norm);
            }
        }
        while cleaned_lines.last().is_some_and(String::is_empty) {
            cleaned_lines.pop();
        }

        let joined = cleaned_lines.join("\n");
        let capitalized = capitalize_sentences_tr(&joined);
        let polished = restore_protected_blocks(&capitalized, nonce, &placeholders);

        let changes_made = usize::from(polished != *unified_cow);
        PolishOutcome {
            text: polished,
            protected_count: placeholders.len(),
            changes_made,
            guard_skipped: false,
        }
    }
}

fn mask_protected_blocks_with_spaces(input: &str) -> String {
    let nonce = generate_polish_nonce();
    let (isolated, placeholders) = isolate_protected_blocks(input, nonce);
    if placeholders.is_empty() {
        return input.to_owned();
    }
    let spaces: Vec<String> = placeholders
        .iter()
        .map(|orig| {
            orig.chars()
                .map(|c| if c == '\n' { '\n' } else { ' ' })
                .collect()
        })
        .collect();
    restore_protected_blocks(&isolated, nonce, &spaces)
}

#[cfg(target_os = "windows")]
fn utf16_offset_to_char_idx(utf16_units: &[u16], utf16_idx: usize) -> usize {
    let clamped = utf16_idx.min(utf16_units.len());
    String::from_utf16_lossy(&utf16_units[..clamped]).chars().count()
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code, clippy::too_many_lines)]
pub fn check_spelling_windows(text: &str, lang_tag: &str) -> SpellCheckReport {
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::Globalization::{
        CORRECTIVE_ACTION_DELETE, CORRECTIVE_ACTION_GET_SUGGESTIONS, CORRECTIVE_ACTION_NONE,
        CORRECTIVE_ACTION_REPLACE, ISpellCheckerFactory, SpellCheckerFactory,
    };
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use windows::core::{HSTRING, PWSTR};

    let lang = if lang_tag.trim().is_empty() {
        "tr-TR"
    } else {
        lang_tag.trim()
    };

    // Mask code/URL/email blocks with equal-char spaces so technical tokens are not flagged as typos
    let masked = mask_protected_blocks_with_spaces(text);
    // Clip cleanly at whitespace near 4096 UTF-16 code units without bisecting a word
    let mut clipped: String = masked.chars().take(4096).collect();
    if masked.chars().count() > 4096
        && let Some(last_ws) = clipped.rfind(char::is_whitespace)
    {
        clipped.truncate(last_ws);
    }

    if clipped.trim().is_empty() {
        return SpellCheckReport {
            available: true,
            language: lang.to_owned(),
            message: "Denetlenecek metin boş.".to_owned(),
            issues: Vec::new(),
        };
    }

    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let did_init = hr.is_ok();
        if hr.is_err() && hr != RPC_E_CHANGED_MODE {
            return SpellCheckReport {
                available: false,
                language: lang.to_owned(),
                message: "Windows COM başlatılamadı".to_owned(),
                issues: Vec::new(),
            };
        }

        let res = (|| -> Result<SpellCheckReport, String> {
            let factory: ISpellCheckerFactory =
                CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER)
                    .map_err(|e| format!("ISpellCheckerFactory oluşturulamadı: {e}"))?;
            let h_lang = HSTRING::from(lang);
            let supported = factory
                .IsSupported(&h_lang)
                .map_err(|e| format!("Dil sorgu hatası: {e}"))?
                .as_bool();
            if !supported {
                return Ok(SpellCheckReport {
                    available: false,
                    language: lang.to_owned(),
                    message: format!(
                        "Windows'ta '{lang}' yazım denetimi sözlüğü kurulu değil (saf Rust parlatma aktif)."
                    ),
                    issues: Vec::new(),
                });
            }
            let checker = factory
                .CreateSpellChecker(&h_lang)
                .map_err(|e| format!("ISpellChecker açılamadı: {e}"))?;
            let h_text = HSTRING::from(clipped.as_str());
            let errors = checker
                .ComprehensiveCheck(&h_text)
                .map_err(|e| format!("Yazım denetimi başarısız: {e}"))?;

            let utf16: Vec<u16> = clipped.encode_utf16().collect();
            let mut issues = Vec::new();
            let mut err_opt = None;
            while errors.Next(&raw mut err_opt).is_ok() {
                let Some(err) = err_opt.take() else {
                    break;
                };
                if issues.len() >= 32 {
                    break;
                }
                let start_u16 = err.StartIndex().unwrap_or(0) as usize;
                let len_u16 = err.Length().unwrap_or(0) as usize;
                let end_u16 = start_u16.saturating_add(len_u16).min(utf16.len());
                let word = utf16
                    .get(start_u16..end_u16)
                    .map(String::from_utf16_lossy)
                    .unwrap_or_default();

                let act = err.CorrectiveAction().unwrap_or(CORRECTIVE_ACTION_NONE);
                let act_str = match act {
                    a if a == CORRECTIVE_ACTION_REPLACE => "replace",
                    a if a == CORRECTIVE_ACTION_DELETE => "delete",
                    a if a == CORRECTIVE_ACTION_GET_SUGGESTIONS => "getSuggestions",
                    _ => "none",
                };
                let replacement = if act == CORRECTIVE_ACTION_REPLACE {
                    err.Replacement()
                        .ok()
                        .map(|p: PWSTR| {
                            let s = p.to_string().unwrap_or_default();
                            windows::Win32::System::Com::CoTaskMemFree(Some(p.as_ptr().cast()));
                            s
                        })
                        .filter(|s| !s.is_empty())
                } else {
                    None
                };

                let mut suggestions = Vec::new();
                if (act == CORRECTIVE_ACTION_GET_SUGGESTIONS || act == CORRECTIVE_ACTION_REPLACE)
                    && let Ok(sug_enum) = checker.Suggest(&HSTRING::from(word.as_str()))
                {
                    loop {
                        if suggestions.len() >= 4 {
                            break;
                        }
                        let mut ptrs = [PWSTR::null(); 1];
                        let mut fetched = 0_u32;
                        if sug_enum.Next(&mut ptrs, Some(&raw mut fetched)).is_err()
                            || fetched == 0
                        {
                            break;
                        }
                        let p = ptrs[0];
                        if !p.is_null() {
                            if let Ok(s) = p.to_string()
                                && !s.is_empty()
                            {
                                suggestions.push(s);
                            }
                            windows::Win32::System::Com::CoTaskMemFree(Some(p.as_ptr().cast()));
                        }
                    }
                }

                let start_char = utf16_offset_to_char_idx(&utf16, start_u16);
                let length_chars = utf16_offset_to_char_idx(&utf16, end_u16).saturating_sub(start_char);
                issues.push(SpellIssue {
                    word,
                    start_char,
                    length_chars,
                    action: act_str.to_owned(),
                    replacement,
                    suggestions,
                });
            }
            let count = issues.len();
            Ok(SpellCheckReport {
                available: true,
                language: lang.to_owned(),
                message: if count == 0 {
                    format!("{lang} yazım hatası bulunamadı.")
                } else {
                    format!("{lang}: {count} yazım uyarısı bulundu.")
                },
                issues,
            })
        })();

        if did_init {
            CoUninitialize();
        }
        match res {
            Ok(rep) => rep,
            Err(msg) => SpellCheckReport {
                available: false,
                language: lang.to_owned(),
                message: msg,
                issues: Vec::new(),
            },
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn check_spelling_windows(_text: &str, lang_tag: &str) -> SpellCheckReport {
    SpellCheckReport {
        available: false,
        language: lang_tag.to_owned(),
        message: "Windows COM yazım denetimi yalnızca Windows'ta kullanılabilir.".to_owned(),
        issues: Vec::new(),
    }
}
