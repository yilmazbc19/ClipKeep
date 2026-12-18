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
 * Folds Turkish-specific characters (ş, ğ, ü, ö, ç, ı, İ) to ASCII equivalents
 * so keyboard-layout or diacritic differences never block search results.
 */
export function foldTurkishChars(input: string): string {
  return input
    .replace(/İ/g, "i")
    .replace(/I/g, "i")
    .replace(/ı/g, "i")
    .replace(/ş/gi, "s")
    .replace(/ğ/gi, "g")
    .replace(/ü/gi, "u")
    .replace(/ö/gi, "o")
    .replace(/ç/gi, "c")
    .toLowerCase()
    .replace(/[\u0300-\u036f]/g, "");
}

export interface ParsedSearchQuery {
  text: string;
  app?: string;
  type?: string;
  pinnedOnly?: boolean;
  todayOnly?: boolean;
}

/**
 * Extracts structured search operators (`app:chrome`, `type:iban`, `pinned:true`, `date:today`)
 * from a search string and returns the remaining free-text query.
 */
export function parseSearchOperators(raw: string): ParsedSearchQuery {
  const tokens = raw.trim().split(/\s+/).filter(Boolean);
  const rest: string[] = [];
  const out: ParsedSearchQuery = { text: "" };
  for (const tok of tokens) {
    const low = tok.toLowerCase();
    if (low.startsWith("app:") && tok.length > 4) {
      out.app = tok.slice(4).toLowerCase();
    } else if (low.startsWith("type:") && tok.length > 5) {
      out.type = tok.slice(5).toLowerCase();
    } else if (low === "pinned:true" || low === "pinned:1" || low === "pin:true") {
      out.pinnedOnly = true;
    } else if (low === "date:today" || low === "today:true") {
      out.todayOnly = true;
    } else {
      rest.push(tok);
    }
  }
  out.text = rest.join(" ");
  return out;
}

/**
 * Computes a fuzzy match score (> 0 if matched, 0 if not):
 * - Exact substring gets highest score (100+)
 * - Turkish-folded substring matches with high score (90+)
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

  const qFold = foldTurkishChars(q);
  const tFold = foldTurkishChars(t);
  const foldIdx = tFold.indexOf(qFold);
  if (foldIdx >= 0) {
    return 105 - Math.min(foldIdx, 40);
  }

  // Ordered subsequence match (e.g. "ghub" -> "GitHub")
  let qi = 0;
  let gaps = 0;
  for (let ti = 0; ti < tFold.length && qi < qFold.length; ti++) {
    if (tFold[ti] === qFold[qi]) {
      qi++;
    } else if (qi > 0) {
      gaps++;
    }
  }
  if (qi === qFold.length && gaps <= qFold.length * 3) {
    return Math.max(20, 70 - gaps * 3);
  }

  // Typo tolerance (Levenshtein <= 2) against individual words in target
  if (qFold.length >= 4) {
    const words = tFold.split(/[\s.,;:!?/_-]+/).filter((w) => w.length >= 3);
    const maxDist = qFold.length >= 6 ? 2 : 1;
    for (const w of words) {
      if (Math.abs(w.length - qFold.length) > maxDist) continue;
      if (boundedEditDistance(qFold, w, maxDist) <= maxDist) {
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

/**
 * Safely evaluates a simple arithmetic expression (e.g. "1450*1.20", "(250+50)/3")
 * without eval/Function. Requires at least one operator so plain numbers don't trigger.
 */
export function evaluateSimpleMath(raw: string): string | null {
  const s = raw.trim().replace(/,/g, ".").replace(/×/g, "*").replace(/÷/g, "/");
  if (s.length < 3 || s.length > 80) return null;
  if (!/[+\-*/%]/.test(s)) return null;
  if (!/^[\d.\s+\-*/%()]+$/.test(s)) return null;

  let pos = 0;
  const skipWs = () => {
    while (pos < s.length && s[pos] === " ") pos++;
  };

  const parseExpr = (): number => {
    let left = parseTerm();
    while (true) {
      skipWs();
      const ch = s[pos];
      if (ch === "+" || ch === "-") {
        pos++;
        const right = parseTerm();
        left = ch === "+" ? left + right : left - right;
      } else {
        break;
      }
    }
    return left;
  };

  const parseTerm = (): number => {
    let left = parseFactor();
    while (true) {
      skipWs();
      const ch = s[pos];
      if (ch === "*" || ch === "/" || ch === "%") {
        pos++;
        const right = parseFactor();
        if (ch === "*") left *= right;
        else if (ch === "/") {
          if (right === 0) return Number.NaN;
          left /= right;
        } else {
          if (right === 0) return Number.NaN;
          left %= right;
        }
      } else {
        break;
      }
    }
    return left;
  };

  const parseFactor = (): number => {
    skipWs();
    if (s[pos] === "+" || s[pos] === "-") {
      const sign = s[pos] === "-" ? -1 : 1;
      pos++;
      return sign * parseFactor();
    }
    if (s[pos] === "(") {
      pos++;
      const inner = parseExpr();
      skipWs();
      if (s[pos] !== ")") return Number.NaN;
      pos++;
      return inner;
    }
    const start = pos;
    let dots = 0;
    while (pos < s.length && ((s[pos] >= "0" && s[pos] <= "9") || s[pos] === ".")) {
      if (s[pos] === ".") dots++;
      if (dots > 1) return Number.NaN;
      pos++;
    }
    if (pos === start) return Number.NaN;
    return Number(s.slice(start, pos));
  };

  const val = parseExpr();
  skipWs();
  if (pos !== s.length || !Number.isFinite(val)) return null;
  const rounded = Math.round(val * 1_000_000) / 1_000_000;
  return Number.isInteger(rounded) ? String(rounded) : String(rounded);
}

/**
 * Parses TSV (Excel/Google Sheets) or Markdown table text into flat non-empty cell values
 * for sequential Tab-Chain form filling.
 */
export function parseTableCellsForTabFill(raw: string): string[] {
  const lines = raw
    .split(/\r?\n/)
    .map((l) => l.trim())
    .filter(Boolean);
  const cells: string[] = [];
  for (const line of lines) {
    if (/^\|?[\s:-]+(?:\|[\s:-]+)+\|?$/.test(line)) continue; // skip markdown separator row
    const parts = line.includes("\t")
      ? line.split("\t")
      : line.replace(/^\|/, "").replace(/\|$/, "").split("|");
    for (const p of parts) {
      const clean = p.trim();
      if (clean) cells.push(clean);
    }
  }
  return cells;
}

export interface FolderTreeNodeLike {
  id: string;
  parentId?: string | null;
}

export function getFolderPath<T extends FolderTreeNodeLike>(
  folders: readonly T[],
  folderId: string,
): T[] {
  const byId = new Map(folders.map((f) => [f.id, f]));
  const path: T[] = [];
  const seen = new Set<string>();
  let cur = byId.get(folderId);
  while (cur && !seen.has(cur.id)) {
    seen.add(cur.id);
    path.unshift(cur);
    cur = cur.parentId ? byId.get(cur.parentId) : undefined;
  }
  return path;
}

export function getFolderRootId<T extends FolderTreeNodeLike>(
  folders: readonly T[],
  folderId: string,
): string {
  return getFolderPath(folders, folderId)[0]?.id ?? folderId;
}

export function getDirectChildFolders<T extends FolderTreeNodeLike>(
  folders: readonly T[],
  parentId: string | null,
): T[] {
  return folders.filter((f) => (f.parentId ?? null) === parentId);
}

export function getFolderDescendantIds<T extends FolderTreeNodeLike>(
  folders: readonly T[],
  folderId: string,
): Set<string> {
  const ids = new Set<string>([folderId]);
  const queue = [folderId];
  while (queue.length > 0) {
    const cur = queue.shift();
    if (!cur) continue;
    for (const ch of folders) {
      if ((ch.parentId ?? null) === cur && !ids.has(ch.id)) {
        ids.add(ch.id);
        queue.push(ch.id);
      }
    }
  }
  return ids;
}

export function flattenFolderTree<T extends FolderTreeNodeLike>(
  folders: readonly T[],
): Array<{ folder: T; depth: number }> {
  const out: Array<{ folder: T; depth: number }> = [];
  const visited = new Set<string>();
  const folderIds = new Set(folders.map((f) => f.id));

  const walk = (parentId: string | null, depth: number) => {
    for (const f of folders) {
      const pid = f.parentId && folderIds.has(f.parentId) ? f.parentId : null;
      if (pid === parentId && !visited.has(f.id)) {
        visited.add(f.id);
        out.push({ folder: f, depth });
        walk(f.id, depth + 1);
      }
    }
  };

  walk(null, 0);
  return out;
}
