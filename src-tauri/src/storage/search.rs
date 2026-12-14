use std::collections::HashMap;

use serde::Serialize;
use zeroize::Zeroize;

const MAX_INDEX_CHARS: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SearchDocScope {
    Public,
    Vault,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchDocKind {
    ClipboardItem,
    Note,
    NoteBlock,
    Totp,
    Snippet,
}

#[derive(Debug, Clone)]
pub struct SearchHit {
    pub id: String,
    #[allow(dead_code)]
    pub scope: SearchDocScope,
    #[allow(dead_code)]
    pub kind: SearchDocKind,
    pub score: u32,
}

struct QueryCtx<'a> {
    fold_tokens: &'a [String],
    ascii_tokens: &'a [String],
    full_q_fold: &'a str,
    full_q_ascii: &'a str,
    kind_filter: Option<SearchDocKind>,
}

struct IndexedEntry {
    id: String,
    kind: SearchDocKind,
    folded_text: String,
    ascii_text: Option<String>,
}

impl IndexedEntry {
    fn ascii_or_folded(&self) -> &str {
        self.ascii_text.as_deref().unwrap_or(self.folded_text.as_str())
    }
}

impl Zeroize for IndexedEntry {
    fn zeroize(&mut self) {
        self.id.zeroize();
        self.folded_text.zeroize();
        if let Some(a) = &mut self.ascii_text {
            a.zeroize();
        }
    }
}

/// Folds text using accurate Turkish locale semantics (`İ -> i`, `I -> ı`, `Ş -> ş`, etc.),
/// stripping decomposed combining dot (`U+0307`) so uppercase/mixed Turkish characters always match.
#[must_use]
pub fn turkish_fold(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\u{0307}' => {}
            'İ' => out.push('i'),
            'I' => out.push('ı'),
            'Ç' => out.push('ç'),
            'Ğ' => out.push('ğ'),
            'Ö' => out.push('ö'),
            'Ş' => out.push('ş'),
            'Ü' => out.push('ü'),
            other => {
                for lc in other.to_lowercase() {
                    if lc != '\u{0307}' {
                        out.push(lc);
                    }
                }
            }
        }
    }
    out
}

/// Produces an ASCII-folded form (`ı -> i`, `ş -> s`, `ğ -> g`, `ü -> u`, `ö -> o`, `ç -> c`)
/// so users typing without Turkish diacritics still find matching records.
#[must_use]
pub fn turkish_ascii_fold(folded: &str) -> String {
    let mut out = String::with_capacity(folded.len());
    for ch in folded.chars() {
        match ch {
            'ı' | 'î' | 'ï' | 'í' => out.push('i'),
            'ç' => out.push('c'),
            'ğ' => out.push('g'),
            'ö' => out.push('o'),
            'ş' => out.push('s'),
            'ü' | 'û' => out.push('u'),
            'â' => out.push('a'),
            other => out.push(other),
        }
    }
    out
}

fn push_trigrams(text: &str, out: &mut Vec<u64>) {
    let mut chars = text.chars();
    let (Some(mut c0), Some(mut c1)) = (chars.next(), chars.next()) else {
        return;
    };
    for c2 in chars {
        let key = (u64::from(c0 as u32) << 42) | (u64::from(c1 as u32) << 21) | u64::from(c2 as u32);
        out.push(key);
        c0 = c1;
        c1 = c2;
    }
}

fn collect_doc_trigrams(ascii: &str) -> Vec<u64> {
    let mut grams = Vec::with_capacity(ascii.len());
    push_trigrams(ascii, &mut grams);
    grams.sort_unstable();
    grams.dedup();
    grams
}

#[derive(Default)]
struct ScopeIndex {
    docs: Vec<Option<IndexedEntry>>,
    id_to_slot: HashMap<String, u32>,
    free_slots: Vec<u32>,
    trigrams: HashMap<u64, Vec<u32>>,
    active_count: usize,
}

impl ScopeIndex {
    #[cfg_attr(not(test), allow(dead_code))]
    fn estimated_heap_bytes(&self) -> usize {
        let mut total = self.docs.capacity() * size_of::<Option<IndexedEntry>>()
            + self.free_slots.capacity() * size_of::<u32>()
            + self.id_to_slot.capacity() * (size_of::<String>() + size_of::<u32>() + 8);
        for key in self.id_to_slot.keys() {
            total += key.capacity();
        }
        for entry in self.docs.iter().flatten() {
            total += entry.id.capacity()
                + entry.folded_text.capacity()
                + entry.ascii_text.as_ref().map_or(0, String::capacity);
        }
        total += self.trigrams.capacity() * (size_of::<u64>() + size_of::<Vec<u32>>() + 8);
        for bucket in self.trigrams.values() {
            total += bucket.capacity() * size_of::<u32>();
        }
        total
    }

    fn clear_zeroize(&mut self) {
        for slot in &mut self.docs {
            if let Some(mut entry) = slot.take() {
                entry.zeroize();
            }
        }
        self.docs.clear();
        self.id_to_slot.clear();
        self.free_slots.clear();
        self.trigrams.clear();
        self.active_count = 0;
    }

    fn remove(&mut self, id: &str) {
        let Some(slot) = self.id_to_slot.remove(id) else {
            return;
        };
        if let Some(mut prev) = self
            .docs
            .get_mut(slot as usize)
            .and_then(std::option::Option::take)
        {
            let prev_grams = collect_doc_trigrams(prev.ascii_or_folded());
            for g in &prev_grams {
                if let Some(bucket) = self.trigrams.get_mut(g) {
                    if let Ok(pos) = bucket.binary_search(&slot) {
                        bucket.remove(pos);
                    }
                    if bucket.is_empty() {
                        self.trigrams.remove(g);
                    }
                }
            }
            prev.zeroize();
            self.free_slots.push(slot);
            self.active_count = self.active_count.saturating_sub(1);
        }
    }

    fn upsert(&mut self, id: &str, kind: SearchDocKind, raw_text: &str) {
        self.remove(id);
        let capped: String = raw_text.chars().take(MAX_INDEX_CHARS).collect();
        let folded_text = turkish_fold(&capped);
        if folded_text.trim().is_empty() {
            return;
        }
        let ascii_text = turkish_ascii_fold(&folded_text);
        let grams = collect_doc_trigrams(&ascii_text);
        let stored_ascii = if ascii_text == folded_text {
            None
        } else {
            Some(ascii_text)
        };

        let slot = if let Some(reused) = self.free_slots.pop() {
            reused
        } else {
            let Ok(next) = u32::try_from(self.docs.len()) else {
                return;
            };
            self.docs.push(None);
            next
        };

        for g in grams {
            let list = self.trigrams.entry(g).or_default();
            if let Err(pos) = list.binary_search(&slot) {
                list.insert(pos, slot);
            }
        }

        self.id_to_slot.insert(id.to_owned(), slot);
        self.docs[slot as usize] = Some(IndexedEntry {
            id: id.to_owned(),
            kind,
            folded_text,
            ascii_text: stored_ascii,
        });
        self.active_count += 1;
    }

    fn search(
        &self,
        scope: SearchDocScope,
        ctx: &QueryCtx<'_>,
        out: &mut Vec<SearchHit>,
    ) {
        if self.active_count == 0 || ctx.fold_tokens.is_empty() {
            return;
        }

        // Collect required trigram posting lists across all tokens >= 3 chars.
        // For each multi-word token: candidates must match either folded or ascii trigrams for that token.
        let has_short_only = ctx.fold_tokens.iter().all(|t| t.chars().count() < 3);
        if has_short_only {
            for entry in self.docs.iter().flatten() {
                if let Some(req) = ctx.kind_filter
                    && entry.kind != req
                {
                    continue;
                }
                if let Some(score) = score_entry(
                    entry,
                    ctx.fold_tokens,
                    ctx.ascii_tokens,
                    ctx.full_q_fold,
                    ctx.full_q_ascii,
                ) {
                    out.push(SearchHit {
                        id: entry.id.clone(),
                        scope,
                        kind: entry.kind,
                        score,
                    });
                }
            }
            return;
        }

        let mut running_candidates: Option<Vec<u32>> = None;

        for a_tok in ctx.ascii_tokens {
            if a_tok.chars().count() < 3 {
                continue;
            }
            let token_candidates = self.intersect_token_trigrams(a_tok);
            if token_candidates.is_empty() {
                return;
            }
            running_candidates = Some(match running_candidates {
                None => token_candidates,
                Some(prev) => intersect_sorted(&prev, &token_candidates),
            });
            if running_candidates.as_ref().is_some_and(Vec::is_empty) {
                return;
            }
        }

        let Some(candidates) = running_candidates else {
            return;
        };

        for slot in candidates {
            let Some(Some(entry)) = self.docs.get(slot as usize) else {
                continue;
            };
            if let Some(req) = ctx.kind_filter
                && entry.kind != req
            {
                continue;
            }
            if let Some(score) = score_entry(
                entry,
                ctx.fold_tokens,
                ctx.ascii_tokens,
                ctx.full_q_fold,
                ctx.full_q_ascii,
            ) {
                out.push(SearchHit {
                    id: entry.id.clone(),
                    scope,
                    kind: entry.kind,
                    score,
                });
            }
        }
    }

    fn intersect_token_trigrams(&self, token: &str) -> Vec<u32> {
        let mut grams = Vec::new();
        push_trigrams(token, &mut grams);
        if grams.is_empty() {
            return Vec::new();
        }

        let mut lists: Vec<&[u32]> = Vec::with_capacity(grams.len());
        for g in grams {
            let Some(bucket) = self.trigrams.get(&g) else {
                return Vec::new();
            };
            lists.push(bucket.as_slice());
        }
        // Start intersection from the smallest posting list for O(min(L)) performance.
        lists.sort_unstable_by_key(|l| l.len());
        let mut acc = lists[0].to_vec();
        for next in &lists[1..] {
            acc = intersect_sorted(&acc, next);
            if acc.is_empty() {
                break;
            }
        }
        acc
    }
}

fn intersect_sorted(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(a.len().min(b.len()));
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                out.push(a[i]);
                i += 1;
                j += 1;
            }
        }
    }
    out
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedSearchQuery {
    pub free_text: String,
    pub content_tag: Option<&'static str>,
    pub domain_filter: Option<String>,
    pub pinned_only: bool,
    pub todo_only: bool,
    pub secret_only: bool,
    pub kind_filter: Option<SearchDocKind>,
}

#[must_use]
pub fn parse_search_query(raw: &str) -> ParsedSearchQuery {
    let mut parsed = ParsedSearchQuery::default();
    let mut text_parts: Vec<&str> = Vec::new();
    for tok in raw.split_whitespace() {
        let low = turkish_ascii_fold(&turkish_fold(tok));
        if let Some(dom) = low.strip_prefix('@')
            && !dom.is_empty()
        {
            parsed.domain_filter = Some(dom.to_owned());
            continue;
        }
        match low.as_str() {
            "#iban" => parsed.content_tag = Some("iban"),
            "#link" | "#url" => parsed.content_tag = Some("url"),
            "#kod" | "#code" => parsed.content_tag = Some("code"),
            "#tel" | "#telefon" => parsed.content_tag = Some("phone"),
            "#not" | "#note" => parsed.kind_filter = Some(SearchDocKind::Note),
            "#2fa" | "#totp" => parsed.kind_filter = Some(SearchDocKind::Totp),
            "is:pinned" | "is:sabit" => parsed.pinned_only = true,
            "is:todo" | "is:gorev" => parsed.todo_only = true,
            "is:secret" | "is:gizli" => parsed.secret_only = true,
            _ => text_parts.push(tok),
        }
    }
    parsed.free_text = text_parts.join(" ");
    parsed
}

struct DlScratch {
    ac: Vec<char>,
    bc: Vec<char>,
    prev2: Vec<usize>,
    prev1: Vec<usize>,
    cur: Vec<usize>,
}

impl DlScratch {
    fn with_default() -> Self {
        Self {
            ac: Vec::with_capacity(64),
            bc: Vec::with_capacity(64),
            prev2: Vec::with_capacity(64),
            prev1: Vec::with_capacity(64),
            cur: Vec::with_capacity(64),
        }
    }

    #[allow(clippy::many_single_char_names)]
    fn damerau_levenshtein(&mut self, a: &str, b: &str, max_dist: usize, prefix_cap: Option<usize>) -> Option<usize> {
        self.ac.clear();
        self.ac.extend(a.chars());
        self.bc.clear();
        if let Some(cap) = prefix_cap {
            self.bc.extend(b.chars().take(cap));
        } else {
            self.bc.extend(b.chars());
        }
        let n = self.ac.len();
        let m = self.bc.len();
        if n.abs_diff(m) > max_dist || n == 0 || m == 0 {
            return None;
        }
        self.prev2.clear();
        self.prev2.resize(m + 1, 0);
        self.prev1.clear();
        self.prev1.extend(0..=m);
        self.cur.clear();
        self.cur.resize(m + 1, 0);

        for i in 1..=n {
            self.cur[0] = i;
            let mut row_min = self.cur[0];
            for j in 1..=m {
                let cost = usize::from(self.ac[i - 1] != self.bc[j - 1]);
                let mut val = (self.prev1[j] + 1)
                    .min(self.cur[j - 1] + 1)
                    .min(self.prev1[j - 1] + cost);
                if i > 1
                    && j > 1
                    && self.ac[i - 1] == self.bc[j - 2]
                    && self.ac[i - 2] == self.bc[j - 1]
                {
                    val = val.min(self.prev2[j - 2] + 1);
                }
                self.cur[j] = val;
                row_min = row_min.min(val);
            }
            if row_min > max_dist {
                return None;
            }
            self.prev2.copy_from_slice(&self.prev1);
            self.prev1.copy_from_slice(&self.cur);
        }
        let d = self.prev1[m];
        (d <= max_dist).then_some(d)
    }
}

/// RAM-only Turkish normalized multi-word prefix + trigram index backed by compact `u32` doc IDs,
/// plus Damerau-Levenshtein typo tolerance (`1-2` typos) and zero-disk `#tag/@domain` operator search.
/// Zero plaintext search tokens ever touch SQLite or disk; `vault` is zeroized immediately on lock.
#[derive(Default)]
pub struct RamSearchIndex {
    public: ScopeIndex,
    vault: ScopeIndex,
}

impl Drop for RamSearchIndex {
    fn drop(&mut self) {
        self.clear_all();
    }
}

impl RamSearchIndex {
    pub fn clear_all(&mut self) {
        self.public.clear_zeroize();
        self.clear_vault();
    }

    pub fn clear_vault(&mut self) {
        self.vault.clear_zeroize();
    }

    pub fn upsert(&mut self, id: &str, scope: SearchDocScope, kind: SearchDocKind, raw_text: &str) {
        self.remove(id);
        match scope {
            SearchDocScope::Public => self.public.upsert(id, kind, raw_text),
            SearchDocScope::Vault => self.vault.upsert(id, kind, raw_text),
        }
    }

    pub fn remove(&mut self, id: &str) {
        self.public.remove(id);
        self.vault.remove(id);
    }

    #[must_use]
    pub const fn doc_counts(&self) -> (usize, usize) {
        (self.public.active_count, self.vault.active_count)
    }

    #[must_use]
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn estimated_heap_bytes(&self) -> usize {
        self.public.estimated_heap_bytes() + self.vault.estimated_heap_bytes()
    }

    #[must_use]
    pub fn search(
        &self,
        query: &str,
        include_vault: bool,
        kind_filter: Option<SearchDocKind>,
        limit: usize,
    ) -> Vec<SearchHit> {
        let trimmed = query.trim();
        if trimmed.is_empty() || limit == 0 {
            return Vec::new();
        }
        let fold_tokens: Vec<String> = trimmed
            .split_whitespace()
            .map(turkish_fold)
            .filter(|t| !t.is_empty())
            .collect();
        if fold_tokens.is_empty() {
            return Vec::new();
        }
        let ascii_tokens: Vec<String> = fold_tokens
            .iter()
            .map(|t| turkish_ascii_fold(t))
            .collect();
        let full_q_fold = fold_tokens.join(" ");
        let full_q_ascii = ascii_tokens.join(" ");

        let ctx = QueryCtx {
            fold_tokens: &fold_tokens,
            ascii_tokens: &ascii_tokens,
            full_q_fold: &full_q_fold,
            full_q_ascii: &full_q_ascii,
            kind_filter,
        };
        let mut results = Vec::new();
        self.public.search(SearchDocScope::Public, &ctx, &mut results);
        if include_vault {
            self.vault.search(SearchDocScope::Vault, &ctx, &mut results);
        }

        // Damerau-Levenshtein fuzzy fallback (`1-2` typos) ONLY when exact prefix+trigram finds 0 hits
        if results.is_empty() && ascii_tokens.iter().any(|t| t.chars().count() >= 4) {
            self.public.fuzzy_scan(SearchDocScope::Public, &ascii_tokens, kind_filter, &mut results);
            if include_vault {
                self.vault.fuzzy_scan(SearchDocScope::Vault, &ascii_tokens, kind_filter, &mut results);
            }
        }

        results.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| b.id.cmp(&a.id)));
        results.truncate(limit);
        results
    }
}

impl ScopeIndex {
    fn fuzzy_scan(
        &self,
        scope: SearchDocScope,
        ascii_tokens: &[String],
        kind_filter: Option<SearchDocKind>,
        out: &mut Vec<SearchHit>,
    ) {
        let mut scratch = DlScratch::with_default();
        for entry in self.docs.iter().flatten() {
            if let Some(req) = kind_filter
                && entry.kind != req
            {
                continue;
            }
            let hay = entry.ascii_or_folded();
            let words: Vec<&str> = hay
                .split(|c: char| !c.is_alphanumeric())
                .filter(|w| !w.is_empty())
                .collect();
            let mut total_dist = 0_usize;
            let mut matched_all = true;
            for tok in ascii_tokens {
                let t_len = tok.chars().count();
                if t_len < 4 {
                    if !hay.contains(tok.as_str()) {
                        matched_all = false;
                        break;
                    }
                    continue;
                }
                let max_d = if t_len >= 6 { 2 } else { 1 };
                let best_w = words
                    .iter()
                    .filter_map(|w| {
                        scratch
                            .damerau_levenshtein(tok, w, max_d, None)
                            .or_else(|| {
                                (w.chars().count() > t_len + max_d)
                                    .then(|| scratch.damerau_levenshtein(tok, w, max_d, Some(t_len)))
                                    .flatten()
                            })
                    })
                    .min();
                if let Some(d) = best_w {
                    total_dist += d;
                } else {
                    matched_all = false;
                    break;
                }
            }
            if matched_all {
                let hit_score = 40_u32.saturating_sub(u32::try_from(total_dist * 8).unwrap_or(30));
                out.push(SearchHit {
                    id: entry.id.clone(),
                    scope,
                    kind: entry.kind,
                    score: hit_score.max(10),
                });
            }
        }
    }
}

fn score_entry(
    entry: &IndexedEntry,
    fold_tokens: &[String],
    ascii_tokens: &[String],
    full_q_fold: &str,
    full_q_ascii: &str,
) -> Option<u32> {
    let mut all_folded = true;
    let mut all_word_prefix_folded = true;
    for tok in fold_tokens {
        if !entry.folded_text.contains(tok.as_str()) {
            all_folded = false;
            all_word_prefix_folded = false;
            break;
        }
        if !entry
            .folded_text
            .split_whitespace()
            .any(|w| w.starts_with(tok.as_str()))
        {
            all_word_prefix_folded = false;
        }
    }

    if all_folded {
        if entry.folded_text.starts_with(full_q_fold) {
            return Some(120);
        }
        if all_word_prefix_folded {
            return Some(100);
        }
        if entry.folded_text.contains(full_q_fold) {
            return Some(90);
        }
        return Some(80);
    }

    let mut all_ascii = true;
    let mut all_word_prefix_ascii = true;
    let ascii_text = entry.ascii_or_folded();
    for tok in ascii_tokens {
        if !ascii_text.contains(tok.as_str()) {
            all_ascii = false;
            all_word_prefix_ascii = false;
            break;
        }
        if !ascii_text
            .split_whitespace()
            .any(|w| w.starts_with(tok.as_str()))
        {
            all_word_prefix_ascii = false;
        }
    }

    if all_ascii {
        if ascii_text.starts_with(full_q_ascii) {
            return Some(70);
        }
        if all_word_prefix_ascii {
            return Some(62);
        }
        return Some(55);
    }

    None
}
