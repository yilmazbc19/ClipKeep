export interface ExtractedEntity {
  kind: "iban" | "url" | "email" | "phone";
  label: string;
  value: string;
}

const IBAN_RE = /\b[A-Z]{2}\d{2}(?:\s?[A-Z0-9]){11,28}\b/g;
const URL_RE = /https?:\/\/[^\s<>"'`)\]]+/gi;
const EMAIL_RE = /\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b/g;
const PHONE_RE = /(?:\+?\d{1,3}[\s-]?)?(?:\(?\d{3}\)?[\s-]?)\d{3}[\s-]?\d{2}[\s-]?\d{2}\b/g;

/**
 * Extracts actionable entities (IBAN, URL, Email, Phone) from a text snippet
 * for 1-click partial pasting, deduplicated and capped at 4 items.
 */
export function extractTextEntities(text: string): ExtractedEntity[] {
  if (!text || text.length > 8000) return [];
  const out: ExtractedEntity[] = [];
  const seen = new Set<string>();

  const push = (kind: ExtractedEntity["kind"], label: string, raw: string) => {
    const val = raw.trim();
    if (!val) return;
    const key = `${kind}:${val.toLowerCase()}`;
    if (seen.has(key) || out.length >= 4) return;
    seen.add(key);
    out.push({ kind, label, value: val });
  };

  for (const m of text.match(IBAN_RE) ?? []) {
    if (m.replace(/\s+/g, "").length >= 16) push("iban", "IBAN", m);
  }
  for (const m of text.match(URL_RE) ?? []) {
    push("url", "Link", m);
  }
  for (const m of text.match(EMAIL_RE) ?? []) {
    push("email", "E-posta", m);
  }
  for (const m of text.match(PHONE_RE) ?? []) {
    const digits = m.replace(/\D/g, "");
    if (digits.length >= 10 && digits.length <= 13) push("phone", "Tel", m);
  }

  return out;
}

/**
 * Computes a fuzzy match score (> 0 if matched, 0 if not):
 * - Exact substring gets highest score (100+)
 * - Subsequence or small typo (edit distance <= 2 on words >= 4 chars) still matches.
 */
export function fuzzyMatchScore(query: string, target: string): number {
  const q = query.trim().toLowerCase();
  const t = target.toLowerCase();
  if (!q) return 1;
  if (!t) return 0;

  const subIdx = t.indexOf(q);
  if (subIdx >= 0) {
    return 120 - Math.min(subIdx, 40);
  }

  // Ordered subsequence match (e.g. "ghub" -> "GitHub")
  let qi = 0;
  let gaps = 0;
  for (let ti = 0; ti < t.length && qi < q.length; ti++) {
    if (t[ti] === q[qi]) {
      qi++;
    } else if (qi > 0) {
      gaps++;
    }
  }
  if (qi === q.length && gaps <= q.length * 3) {
    return Math.max(20, 70 - gaps * 3);
  }

  // Typo tolerance (Levenshtein <= 2) against individual words in target
  if (q.length >= 4) {
    const words = t.split(/[\s.,;:!?/_-]+/).filter((w) => w.length >= 3);
    const maxDist = q.length >= 6 ? 2 : 1;
    for (const w of words) {
      if (Math.abs(w.length - q.length) > maxDist) continue;
      if (boundedEditDistance(q, w, maxDist) <= maxDist) {
        return 45;
      }
    }
  }
  return 0;
}

function boundedEditDistance(a: string, b: string, limit: number): number {
  const m = a.length;
  const n = b.length;
  let prev = Array.from({ length: n + 1 }, (_, j) => j);
  for (let i = 1; i <= m; i++) {
    const curr = [i];
    let rowMin = i;
    for (let j = 1; j <= n; j++) {
      const cost = a[i - 1] === b[j - 1] ? 0 : 1;
      const val = Math.min(prev[j] + 1, curr[j - 1] + 1, prev[j - 1] + cost);
      curr.push(val);
      if (val < rowMin) rowMin = val;
    }
    if (rowMin > limit) return limit + 1;
    prev = curr;
  }
  return prev[n];
}
