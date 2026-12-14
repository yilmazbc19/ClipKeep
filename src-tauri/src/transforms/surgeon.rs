use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WrapType {
    DoubleQuote,
    SingleQuote,
    Parens,
    Brackets,
    Braces,
    InlineCode,
    CodeBlock,
}

impl WrapType {
    #[must_use]
    pub const fn delimiters(self) -> (&'static str, &'static str) {
        match self {
            Self::DoubleQuote => ("\"", "\""),
            Self::SingleQuote => ("'", "'"),
            Self::Parens => ("(", ")"),
            Self::Brackets => ("[", "]"),
            Self::Braces => ("{", "}"),
            Self::InlineCode => ("`", "`"),
            Self::CodeBlock => ("```\n", "\n```"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurgeonResult {
    pub text: String,
    pub cursor_start: usize,
    pub cursor_end: usize,
    pub mode_used: String,
}

pub struct TextSurgeonEngine;

fn utf16_offset_to_char_idx(input: &str, target_u16: usize) -> usize {
    let mut u16_acc = 0_usize;
    for (c_idx, ch) in input.chars().enumerate() {
        let len16 = ch.len_utf16();
        if u16_acc >= target_u16 {
            return c_idx;
        }
        // If `target_u16` falls inside a surrogate pair, snap cleanly to the char boundary
        if u16_acc + len16 > target_u16 {
            return c_idx + 1;
        }
        u16_acc += len16;
    }
    input.chars().count()
}

fn char_idx_to_utf16_offset(input: &str, target_char: usize) -> usize {
    input
        .chars()
        .take(target_char)
        .map(char::len_utf16)
        .sum()
}

impl TextSurgeonEngine {
    #[must_use]
    pub fn apply_wrap(
        input: &str,
        sel_start_char: usize,
        sel_end_char: usize,
        wrap: WrapType,
    ) -> SurgeonResult {
        let chars: Vec<char> = input.chars().collect();
        let total = chars.len();
        let a = sel_start_char.min(sel_end_char).min(total);
        let b = sel_start_char.max(sel_end_char).min(total);
        let (open, close) = wrap.delimiters();
        let open_chars = open.chars().count();

        let byte_at = |c_idx: usize| -> usize {
            if c_idx >= total {
                input.len()
            } else {
                input
                    .char_indices()
                    .nth(c_idx)
                    .map_or(input.len(), |(byte_i, _)| byte_i)
            }
        };

        if a != b {
            let ba = byte_at(a);
            let bb = byte_at(b);
            let mut out = String::with_capacity(input.len() + open.len() + close.len());
            out.push_str(&input[..ba]);
            out.push_str(open);
            out.push_str(&input[ba..bb]);
            out.push_str(close);
            out.push_str(&input[bb..]);
            return SurgeonResult {
                text: out,
                cursor_start: a + open_chars,
                cursor_end: b + open_chars,
                mode_used: "selection".to_owned(),
            };
        }

        // Empty selection: find word boundaries around caret
        let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
        let touches_word = (a < total && is_word(chars[a])) || (a > 0 && is_word(chars[a - 1]));

        if touches_word {
            let mut wa = a;
            while wa > 0 && is_word(chars[wa - 1]) {
                wa -= 1;
            }
            let mut wb = a;
            while wb < total && is_word(chars[wb]) {
                wb += 1;
            }
            let ba = byte_at(wa);
            let bb = byte_at(wb);
            let mut out = String::with_capacity(input.len() + open.len() + close.len());
            out.push_str(&input[..ba]);
            out.push_str(open);
            out.push_str(&input[ba..bb]);
            out.push_str(close);
            out.push_str(&input[bb..]);
            return SurgeonResult {
                text: out,
                cursor_start: wa + open_chars,
                cursor_end: wb + open_chars,
                mode_used: "word".to_owned(),
            };
        }

        // Blank caret: insert empty delimiter pair and position cursor inside
        let ba = byte_at(a);
        let mut out = String::with_capacity(input.len() + open.len() + close.len());
        out.push_str(&input[..ba]);
        out.push_str(open);
        out.push_str(close);
        out.push_str(&input[ba..]);
        SurgeonResult {
            text: out,
            cursor_start: a + open_chars,
            cursor_end: a + open_chars,
            mode_used: "emptyPair".to_owned(),
        }
    }

    /// Converts JS `<textarea>` UTF-16 `selectionStart`/`selectionEnd` into Rust char indices and returns UTF-16 cursor positions.
    #[must_use]
    pub fn apply_wrap_utf16(
        input: &str,
        sel_start_utf16: usize,
        sel_end_utf16: usize,
        wrap: WrapType,
    ) -> SurgeonResult {
        let start_char = utf16_offset_to_char_idx(input, sel_start_utf16);
        let end_char = utf16_offset_to_char_idx(input, sel_end_utf16);
        let res = Self::apply_wrap(input, start_char, end_char, wrap);
        let cursor_start_u16 = char_idx_to_utf16_offset(&res.text, res.cursor_start);
        let cursor_end_u16 = char_idx_to_utf16_offset(&res.text, res.cursor_end);
        SurgeonResult {
            text: res.text,
            cursor_start: cursor_start_u16,
            cursor_end: cursor_end_u16,
            mode_used: res.mode_used,
        }
    }
}
