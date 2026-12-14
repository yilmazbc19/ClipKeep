/* ==========================================================================
   Panom Windows — Yerel Motorlar & Yardımcı Fonksiyonlar
   Prototipler/shared-data.js ile %100 uyumlu
   ========================================================================== */

import { resolveActiveLocale } from "./i18n/locale";

export { resolveActiveLocale };

export function evaluateMath(raw: string): string | null {
  if (!raw) return null;
  const s = String(raw).trim();
  if (
    s.length < 3 ||
    s.length > 256 ||
    !/[+\-*/xX^%]/.test(s) ||
    !/^[0-9+\-*/xX^%.,()\s]+$/.test(s)
  ) {
    return null;
  }
  const expr = s.replace(/,/g, ".").replace(/[xX]/g, "*").replace(/\s+/g, "");
  let pos = 0;
  function parseExpr(): number {
    let l = parseTerm();
    while (pos < expr.length && (expr[pos] === "+" || expr[pos] === "-")) {
      const op = expr[pos++];
      l = op === "+" ? l + parseTerm() : l - parseTerm();
    }
    return l;
  }
  function parseTerm(): number {
    let l = parsePower();
    while (pos < expr.length && (expr[pos] === "*" || expr[pos] === "/" || expr[pos] === "%")) {
      const op = expr[pos++];
      const r = parsePower();
      if (op === "*") l *= r;
      else if (op === "/") {
        if (r === 0) throw new Error("div0");
        l /= r;
      } else l %= r;
    }
    return l;
  }
  function parsePower(): number {
    const b = parseFactor();
    if (pos < expr.length && expr[pos] === "^") {
      pos++;
      return b ** parsePower();
    }
    return b;
  }
  function parseFactor(): number {
    if (expr[pos] === "+") {
      pos++;
      return parseFactor();
    }
    if (expr[pos] === "-") {
      pos++;
      return -parseFactor();
    }
    if (expr[pos] === "(") {
      pos++;
      const v = parseExpr();
      if (expr[pos] !== ")") throw new Error("paren");
      pos++;
      return v;
    }
    const st = pos;
    while (pos < expr.length && /[0-9.]/.test(expr[pos])) pos++;
    if (st === pos) throw new Error("num");
    const num = Number(expr.slice(st, pos));
    if (!Number.isFinite(num)) throw new Error("nan");
    return num;
  }
  try {
    const val = parseExpr();
    if (pos !== expr.length || !Number.isFinite(val)) return null;
    return Number.isInteger(val) ? String(val) : Number(val.toFixed(4)).toString();
  } catch {
    return null;
  }
}

export function evaluateSmartUtility(raw: string): { label: string; value: string } | null {
  if (!raw) return null;
  const s = String(raw).trim();
  if (!s) return null;
  const low = s.toLocaleLowerCase(resolveActiveLocale());

  if (low === "uuid") {
    const uuidVal =
      typeof crypto !== "undefined" && typeof crypto.randomUUID === "function"
        ? crypto.randomUUID()
        : "00000000-0000-4000-8000-000000000000";
    return { label: "UUID", value: uuidVal };
  }
  if (low === "tarih" || low === "date") {
    const now = new Date();
    const pad2 = (n: number) => String(n).padStart(2, "0");
    return {
      label: "ISO",
      value: `${now.getFullYear()}-${pad2(now.getMonth() + 1)}-${pad2(now.getDate())}`,
    };
  }
  if (low === "saat" || low === "time") {
    const now = new Date();
    const pad2 = (n: number) => String(n).padStart(2, "0");
    return {
      label: "24h",
      value: `${pad2(now.getHours())}:${pad2(now.getMinutes())}:${pad2(now.getSeconds())}`,
    };
  }
  if (low === "epoch" || low === "timestamp") {
    return { label: "Epoch (s)", value: String(Math.floor(Date.now() / 1000)) };
  }

  const epochMatch = /^(?:epoch|ts|timestamp)\s+(\d{10}|\d{13})$/i.exec(s);
  const rawEpochDigits = epochMatch ? epochMatch[1] : /^(\d{10}|\d{13})$/.test(s) ? s : null;
  if (rawEpochDigits) {
    const num = Number(rawEpochDigits);
    const ms = rawEpochDigits.length === 10 ? num * 1000 : num;
    const d = new Date(ms);
    if (Number.isFinite(d.getTime()) && d.getFullYear() >= 1990 && d.getFullYear() <= 2100) {
      const pad2 = (n: number) => String(n).padStart(2, "0");
      const formatted = `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())} ${pad2(d.getHours())}:${pad2(d.getMinutes())}:${pad2(d.getSeconds())}`;
      return { label: "Epoch", value: formatted };
    }
  }

  const hex = extractHexColor(s);
  if (hex && s.replace(/\s+/g, "").toUpperCase() === hex) {
    const rgb = hexToRgbString(hex);
    if (rgb) return { label: "RGB", value: rgb };
  }

  const rgbMatch =
    /^rgba?\(\s*(\d{1,3})\s*,\s*(\d{1,3})\s*,\s*(\d{1,3})(?:\s*,\s*[\d.]+)?\s*\)$/i.exec(s);
  if (rgbMatch) {
    const r = Number(rgbMatch[1]);
    const g = Number(rgbMatch[2]);
    const b = Number(rgbMatch[3]);
    if (r <= 255 && g <= 255 && b <= 255) {
      const hexOut = `#${[r, g, b].map((v) => v.toString(16).padStart(2, "0").toUpperCase()).join("")}`;
      return { label: "HEX", value: hexOut };
    }
  }

  const unitMatch =
    /^(-?\d+(?:[.,]\d+)?)\s*(km|mi|mile|miles|kg|lb|lbs|c|f|gb|mb|kb|tb)(?:\s*(?:to|in|->)?\s*(km|mi|mile|miles|kg|lb|lbs|c|f|gb|mb|kb|tb))?$/i.exec(
      s,
    );
  if (unitMatch) {
    const val = Number(unitMatch[1].replace(",", "."));
    const from = unitMatch[2].toLowerCase();
    const to = unitMatch[3]?.toLowerCase();
    if (Number.isFinite(val)) {
      const fmt = (n: number) =>
        Number.isInteger(n) ? String(n) : Number(n.toFixed(4)).toString();
      if (from === "km" && (!to || to.startsWith("mi"))) {
        return { label: "mi", value: `${fmt(val * 0.621371)} mi` };
      }
      if (from.startsWith("mi") && (!to || to === "km")) {
        return { label: "km", value: `${fmt(val / 0.621371)} km` };
      }
      if (from === "kg" && (!to || to.startsWith("lb"))) {
        return { label: "lb", value: `${fmt(val * 2.20462)} lb` };
      }
      if (from.startsWith("lb") && (!to || to === "kg")) {
        return { label: "kg", value: `${fmt(val / 2.20462)} kg` };
      }
      if (from === "c" && (!to || to === "f")) {
        return { label: "°F", value: `${fmt((val * 9) / 5 + 32)} °F` };
      }
      if (from === "f" && (!to || to === "c")) {
        return { label: "°C", value: `${fmt(((val - 32) * 5) / 9)} °C` };
      }
      if (from === "gb" && (!to || to === "mb")) {
        return { label: "MB", value: `${fmt(val * 1024)} MB` };
      }
      if (from === "gb" && to === "tb") {
        return { label: "TB", value: `${fmt(val / 1024)} TB` };
      }
      if (from === "mb" && (!to || to === "gb")) {
        return { label: "GB", value: `${fmt(val / 1024)} GB` };
      }
      if (from === "mb" && to === "kb") {
        return { label: "KB", value: `${fmt(val * 1024)} KB` };
      }
      if (from === "tb" && (!to || to === "gb")) {
        return { label: "GB", value: `${fmt(val * 1024)} GB` };
      }
      if (from === "kb" && (!to || to === "mb")) {
        return { label: "MB", value: `${fmt(val / 1024)} MB` };
      }
    }
  }

  return null;
}

export function polishText(raw: string): string {
  if (!raw) return "";
  const prot: string[] = [];
  const hold = (str: string, re: RegExp) =>
    str.replace(re, (m) => {
      const i = prot.length;
      prot.push(m);
      return `___PROT_${i}___`;
    });
  let out = hold(String(raw), /(```|~~~)[\s\S]*?\1/g);
  out = hold(out, /`[^`\n]+`/g);
  out = hold(out, /https?:\/\/[^\s<>"']+/g);
  out = hold(out, /[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}/g);
  out = out.replace(/\r\n/g, "\n").replace(/\n{3,}/g, "\n\n");
  out = out
    .split("\n")
    .map((line) => {
      const l = line.replace(/\s+$/, "");
      const lead = (l.match(/^[ \t]*/) || [""])[0];
      const rest = l
        .slice(lead.length)
        .replace(/[ \t]{2,}/g, " ")
        .replace(/\s+([,;:!?]|\.(?!\.))/g, "$1");
      return lead + rest;
    })
    .join("\n");
  out = out.replace(
    /(^|[.!?]\s+)(\p{Ll})/gu,
    (_, p1, ch) => p1 + String(ch).toLocaleUpperCase(resolveActiveLocale()),
  );
  return out.replace(/___PROT_(\d+)___/g, (_, idx) => prot[Number(idx)] || "");
}

export function redactText(text: string): { text: string; count: number } {
  if (!text) return { text: "", count: 0 };
  let count = 0;
  const patterns = [
    /\b[A-Z]{2}\d{2}(?:[ ]?[A-Z0-9]{4}){2,7}(?:[ ]?[A-Z0-9]{1,3})?\b/g,
    /\b(?:\d{4}[- ]?){3}\d{4}\b/g,
    /(?:\+?\d{1,3}[-.\s]?)?\(?\d{3}\)?[-.\s]?\d{3}[-.\s]?(?:\d{4}|\d{2}[-.\s]?\d{2})/g,
    /[a-zA-Z0-9_.+-]+@[a-zA-Z0-9-]+\.[a-zA-Z0-9-.]+/g,
    /\b[1-9]\d{10}\b/g,
    /\b(?:sk_live_|ghp_|AIza)[A-Za-z0-9_-]{6,}\b/g,
  ];
  let out = String(text).replace(
    /\b(password|parola|şifre|pwd|secret|api[_-]?key|token)\s*[:=]\s*(\S+)/gi,
    (_, k, v) => {
      count++;
      return `${k}: ${"█".repeat(Math.min(12, Math.max(6, v.length)))}`;
    },
  );
  for (const re of patterns) {
    out = out.replace(re, (m) => {
      count++;
      return "█".repeat(Math.min(14, Math.max(6, m.length)));
    });
  }
  return { text: out, count };
}

export function redactionRoundTrip(text: string): {
  masked: string;
  tokens: Array<{ key: string; value: string }>;
} {
  const tokens: Array<{ key: string; value: string }> = [];
  const masked = String(text)
    .replace(/\b[A-Z]{2}\d{2}(?:[ ]?[A-Z0-9]{4}){2,7}\b/g, (m) => {
      const k = `[IBAN_${tokens.length + 1}]`;
      tokens.push({ key: k, value: m });
      return k;
    })
    .replace(/(?:\+?\d{1,3}[-.\s]?)?\(?\d{3}\)?[-.\s]?\d{3}[-.\s]?\d{4}/g, (m) => {
      const k = `[TEL_${tokens.length + 1}]`;
      tokens.push({ key: k, value: m });
      return k;
    });
  return { masked, tokens };
}

export function parseReceiptToTable(raw: string): { markdown: string; total: number } {
  const lines = String(raw || "")
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean);
  const priceRe =
    /(?:[$€£₺]|TL|EUR|USD)?\s*(\d{1,3}(?:[.,]\d{3})*(?:[.,]\d{1,2})?|\d+(?:[.,]\d{1,2})?)\s*(?:[$€£₺]|TL|EUR|USD)?$/;
  const rows: string[] = [];
  let sum = 0;
  let hasPrice = false;
  for (const line of lines) {
    if (/^(tarih|date|fiş|receipt)/i.test(line)) continue;
    const m = line.match(priceRe);
    if (m && m[1].replace(/\D/g, "").length <= 8) {
      const num = parseFloat(m[1].replace(/\./g, "").replace(",", "."));
      if (!Number.isNaN(num)) {
        sum += num;
        hasPrice = true;
        rows.push(
          `| ${line.slice(0, m.index).trim() || "Kalem"} | ${num.toFixed(2).replace(".", ",")} TL |`,
        );
        continue;
      }
    }
    rows.push(`| ${line} | — |`);
  }
  let md = `| Ürün / Açıklama | Tutar |\n|---|---|\n${rows.join("\n")}`;
  if (hasPrice) md += `\n| **Genel Toplam** | **${sum.toFixed(2).replace(".", ",")} TL** |`;
  return { markdown: md, total: sum };
}

export function summarize3Bullets(text: string): string {
  const sents = String(text || "")
    .split(/(?<=[.!?])\s+/)
    .map((s) => s.trim())
    .filter(Boolean);
  if (sents.length <= 3) return sents.map((s) => `• ${s}`).join("\n");
  const freq: Record<string, number> = {};
  for (const s of sents) {
    for (const w of s.toLowerCase().split(/\W+/)) {
      if (w.length > 3) freq[w] = (freq[w] || 0) + 1;
    }
  }
  const scored = sents
    .map((s, idx) => {
      let sc = 0;
      for (const w of s.toLowerCase().split(/\W+/)) {
        if (freq[w]) sc += freq[w];
      }
      return { idx, text: s, score: sc / Math.max(4, s.split(/\s+/).length) };
    })
    .sort((a, b) => b.score - a.score)
    .slice(0, 3)
    .sort((a, b) => a.idx - b.idx);
  return scored.map((x) => `• ${x.text}`).join("\n");
}

export function wrapText(text: string, type: string): string {
  const map: Record<string, [string, string]> = {
    quotes: ['"', '"'],
    parens: ["(", ")"],
    brackets: ["[", "]"],
    braces: ["{", "}"],
    code: ["`", "`"],
    codeblock: ["```\n", "\n```"],
  };
  const p = map[type] || ['"', '"'];
  return p[0] + text + p[1];
}

export function stripUtm(url: string): string {
  try {
    const u = new URL(url);
    for (const k of [
      "utm_source",
      "utm_medium",
      "utm_campaign",
      "utm_term",
      "utm_content",
      "fbclid",
      "gclid",
      "si",
      "ref",
    ]) {
      u.searchParams.delete(k);
    }
    return u.toString();
  } catch {
    return String(url).replace(/[?&](utm_[^&]+|fbclid=[^&]+|gclid=[^&]+|si=[^&]+)/g, "");
  }
}

export function maskValue(val: string, pre: number, suf: number): string {
  const s = String(val || "").trim();
  if (s.length <= pre + suf) return "••••••";
  return `${s.slice(0, pre)} •••• •••• ${s.slice(-suf)}`;
}

export interface DiffPart {
  kind: "same" | "add" | "del";
  text: string;
}

export function computeDiff(aStr: string, bStr: string): DiffPart[] {
  const a = Array.from(String(aStr || ""));
  const b = Array.from(String(bStr || ""));
  const n = a.length;
  const m = b.length;
  const dp: Int32Array[] = Array.from({ length: n + 1 }, () => new Int32Array(m + 1));
  for (let i = 1; i <= n; i++) {
    for (let j = 1; j <= m; j++) {
      dp[i][j] =
        a[i - 1] === b[j - 1] ? dp[i - 1][j - 1] + 1 : Math.max(dp[i - 1][j], dp[i][j - 1]);
    }
  }
  const parts: DiffPart[] = [];
  let x = n;
  let y = m;
  while (x > 0 || y > 0) {
    if (x > 0 && y > 0 && a[x - 1] === b[y - 1]) {
      parts.push({ kind: "same", text: a[x - 1] });
      x--;
      y--;
    } else if (y > 0 && (x === 0 || dp[x][y - 1] >= dp[x - 1][y])) {
      parts.push({ kind: "add", text: b[y - 1] });
      y--;
    } else {
      parts.push({ kind: "del", text: a[x - 1] });
      x--;
    }
  }
  parts.reverse();
  const merged: DiffPart[] = [];
  for (const p of parts) {
    const last = merged[merged.length - 1];
    if (last && last.kind === p.kind) last.text += p.text;
    else merged.push({ kind: p.kind, text: p.text });
  }
  return merged;
}

export function generateStrongPassword(len = 16): string {
  const n = Math.max(8, Math.min(28, Number(len) || 16));
  const lo = "abcdefghijkmnopqrstuvwxyz";
  const up = "ABCDEFGHJKLMNPQRSTUVWXYZ";
  const di = "23456789";
  const sy = "!@#$%&*?-_";
  const all = lo + up + di + sy;
  const buf = new Uint32Array(n);
  if (typeof window !== "undefined" && window.crypto?.getRandomValues) {
    window.crypto.getRandomValues(buf);
  } else {
    for (let k = 0; k < n; k++) buf[k] = Math.floor(Math.random() * 0xffffffff);
  }
  const out = [
    lo[buf[0] % lo.length],
    up[buf[1] % up.length],
    di[buf[2] % di.length],
    sy[buf[3] % sy.length],
  ];
  for (let i = 4; i < n; i++) out.push(all[buf[i] % all.length]);
  for (let j = n - 1; j > 0; j--) {
    const r = buf[j] % (j + 1);
    const t = out[j];
    out[j] = out[r];
    out[r] = t;
  }
  return out.join("");
}

export function transformText(raw: string, cmd: string): string {
  const s = String(raw || "");
  const locale = resolveActiveLocale();
  if (cmd === "upper") return s.toLocaleUpperCase(locale);
  if (cmd === "lower") return s.toLocaleLowerCase(locale);
  if (cmd === "title") return s.replace(/(^|\s)\S/g, (c) => c.toLocaleUpperCase(locale));
  if (cmd === "sort-asc")
    return s
      .split("\n")
      .sort((a, b) => a.localeCompare(b, locale))
      .join("\n");
  if (cmd === "dedup") return Array.from(new Set(s.split("\n"))).join("\n");
  if (cmd === "trim")
    return s
      .split("\n")
      .map((l) => l.trim().replace(/\s+/g, " "))
      .filter(Boolean)
      .join("\n");
  if (cmd === "split-sep")
    return s
      .split(/\s*(?:\/|\||;|,(?!\d{2}))\s*/)
      .filter(Boolean)
      .join("\n");
  if (cmd === "join-lines")
    return s
      .split("\n")
      .map((l) => l.trim())
      .filter(Boolean)
      .join(" ");
  return s;
}

export function escHtml(s: string): string {
  return String(s || "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

export function renderRichHtml(text: string): string {
  return escHtml(text)
    .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>")
    .replace(/==([^=]+)==/g, "<mark>$1</mark>")
    .replace(/\*([^*]+)\*/g, "<em>$1</em>")
    .replace(/\n/g, "<br>");
}

export function serializeRichNode(el: HTMLElement | null): string {
  let out = "";
  if (!el) return out;
  el.childNodes.forEach((c, idx) => {
    if (c.nodeType === 3) {
      out += c.textContent || "";
    } else if (c.nodeType === 1) {
      const elem = c as HTMLElement;
      const t = elem.tagName;
      const inner = serializeRichNode(elem);
      if (t === "STRONG" || t === "B") out += `**${inner}**`;
      else if (t === "EM" || t === "I") out += `*${inner}*`;
      else if (t === "MARK") out += `==${inner}==`;
      else if (t === "BR") out += "\n";
      else if (t === "DIV" || t === "P")
        out += `${idx > 0 && out.slice(-1) !== "\n" ? "\n" : ""}${inner}`;
      else out += inner;
    }
  });
  return out.replace(/\u00a0/g, " ");
}

export function resolveTemplateVars(
  text: string,
  liveClip?: string,
  totpCodeResolver?: (id: string) => string,
): string {
  const now = new Date();
  const locale = resolveActiveLocale();
  const todayFormatted = now.toLocaleDateString(locale);
  const timeFormatted = now.toLocaleTimeString(locale, { hour: "2-digit", minute: "2-digit" });
  const tomorrowFormatted = new Date(now.getTime() + 86_400_000).toLocaleDateString(locale);
  const yesterdayFormatted = new Date(now.getTime() - 86_400_000).toLocaleDateString(locale);
  return String(text || "")
    .replace(/\{\{(?:bugün|bugun|today|date)\}\}/gi, todayFormatted)
    .replace(/\{\{(?:yarın|yarin|tomorrow)\}\}/gi, tomorrowFormatted)
    .replace(/\{\{(?:dün|dun|yesterday)\}\}/gi, yesterdayFormatted)
    .replace(/\{\{(?:saat|zaman|time)\}\}/gi, timeFormatted)
    .replace(/\{\{(?:pano|clipboard)\}\}/gi, (liveClip || "").slice(0, 60))
    .replace(/\{\{uuid\}\}/gi, "550e8400-e29b-41d4-a716-446655440000")
    .replace(/\{\{(?:rastgele_sifre|rastgele_şifre|random_password)(?::\d+)?\}\}/gi, "••••••••••••")
    .replace(/\{\{(?:girdi|input):([^}]+)\}\}/gi, (_, k) => `[${String(k).trim()}]`)
    .replace(/\{\{totp:([^}]+)\}\}/gi, (_, id) =>
      totpCodeResolver ? totpCodeResolver(String(id)) : "000000",
    );
}

/** O(1) prefix-checked #RGB / #RRGGBB / #RRGGBBAA detector for card color swatches. */
export function extractHexColor(raw: string): string | null {
  const s = raw.trim();
  if (s.length < 4 || s.length > 9 || s.charCodeAt(0) !== 35) return null;
  if (/^#(?:[0-9a-fA-F]{3}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$/.test(s)) {
    return s.toUpperCase();
  }
  return null;
}

/** Converts a valid #RGB/#RRGGBB hex code into an `rgb(r, g, b)` or `rgba(...)` string. */
export function hexToRgbString(hex: string): string | null {
  const clean = extractHexColor(hex);
  if (!clean) return null;
  const body = clean.slice(1);
  if (body.length === 3) {
    const r = parseInt(body[0] + body[0], 16);
    const g = parseInt(body[1] + body[1], 16);
    const b = parseInt(body[2] + body[2], 16);
    return `rgb(${r}, ${g}, ${b})`;
  }
  const r = parseInt(body.slice(0, 2), 16);
  const g = parseInt(body.slice(2, 4), 16);
  const b = parseInt(body.slice(4, 6), 16);
  if (body.length === 8) {
    const a = Number((parseInt(body.slice(6, 8), 16) / 255).toFixed(2));
    return `rgba(${r}, ${g}, ${b}, ${a})`;
  }
  return `rgb(${r}, ${g}, ${b})`;
}

/** Returns space-stripped IBAN string if input is a plausible IBAN, else null. */
export function stripIbanSpaces(raw: string): string | null {
  const s = raw.trim();
  if (s.length < 15 || s.length > 44) return null;
  const compact = s.replace(/\s+/g, "").toUpperCase();
  return /^[A-Z]{2}\d{2}[A-Z0-9]{11,30}$/.test(compact) ? compact : null;
}

/** Extracts normalized digits (preserving optional leading `+`) for phone numbers. */
export function extractDigitsOnlyPhone(raw: string): string | null {
  const s = raw.trim();
  if (s.length < 7 || s.length > 26 || /[a-zA-Z]{3,}/.test(s)) return null;
  if (/^#/.test(s) || /^https?:\/\//i.test(s)) return null;
  if (!/^[+\d()\s.-]+$/.test(s)) return null;
  const hasPlus = s.startsWith("+");
  const digits = s.replace(/\D/g, "");
  if (digits.length < 7 || digits.length > 15) return null;
  return hasPlus ? `+${digits}` : digits;
}

export function inPlaceTransform(text: string, mode: string): string {
  if (mode === "polish") return polishText(text);
  if (mode === "redact") return redactText(text).text;
  if (mode === "formal") return `Sayın Yetkili, ${polishText(text)} Bilgilerinize sunarız.`;
  if (mode === "en") return `Note: ${polishText(text)}`;
  return text;
}

export function generateDeterministicQrSvg(payload: string): string {
  const size = 21;
  const cell = 8;
  const pad = 10;
  const total = size * cell + pad * 2;
  let hash = 2166136261;
  for (let i = 0; i < payload.length; i++) {
    hash ^= payload.charCodeAt(i);
    hash = Math.imul(hash, 16777619);
  }
  const isFinder = (r: number, c: number) =>
    (r < 7 && c < 7) || (r < 7 && c >= size - 7) || (r >= size - 7 && c < 7);
  const finderDark = (r: number, c: number) => {
    const lr = r >= size - 7 ? r - (size - 7) : r;
    const lc = c >= size - 7 ? c - (size - 7) : c;
    return (
      lr === 0 || lr === 6 || lc === 0 || lc === 6 || (lr >= 2 && lr <= 4 && lc >= 2 && lc <= 4)
    );
  };
  const rects: string[] = [];
  for (let r = 0; r < size; r++) {
    for (let c = 0; c < size; c++) {
      let dark = false;
      if (isFinder(r, c)) {
        dark = finderDark(r, c);
      } else {
        const bit = ((hash ^ (r * 31 + c * 17 + payload.length * 13)) >>> ((r + c) % 16)) & 1;
        dark = bit === 1 || (r === 6 && c % 2 === 0) || (c === 6 && r % 2 === 0);
      }
      if (dark) {
        rects.push(
          `<rect x="${pad + c * cell}" y="${pad + r * cell}" width="${cell - 0.5}" height="${cell - 0.5}" rx="1.5" fill="currentColor"/>`,
        );
      }
    }
  }
  return `<svg width="${total}" height="${total}" viewBox="0 0 ${total} ${total}" style="background:#fff;color:#0f172a;border-radius:14px;padding:4px;">${rects.join("")}</svg>`;
}

export interface CategoryVisualMeta {
  iconName: string;
  tone: "blue" | "green" | "orange" | "red" | "purple" | "indigo" | "teal" | "slate";
}

const CAT_META_KEY = "panom_cat_visual_meta_v1";

export function loadCategoryVisualMeta(): Record<string, CategoryVisualMeta> {
  try {
    const raw = localStorage.getItem(CAT_META_KEY);
    return raw ? (JSON.parse(raw) as Record<string, CategoryVisualMeta>) : {};
  } catch {
    return {};
  }
}

export function saveCategoryVisualMeta(id: string, meta: CategoryVisualMeta): void {
  try {
    const cur = loadCategoryVisualMeta();
    cur[id] = meta;
    localStorage.setItem(CAT_META_KEY, JSON.stringify(cur));
  } catch {
    // ignore storage quota errors
  }
}

export interface PersonaProfile {
  fullName: string;
  phone: string;
  email: string;
  identityNumber: string;
  address: string;
  billingAddress: string;
  iban: string;
  taxNumber: string;
}

export const DEFAULT_PERSONA_PROFILE: PersonaProfile = {
  fullName: "Ahmet Yılmaz",
  phone: "+90 532 418 72 90",
  email: "ahmet.yilmaz@panomtech.com",
  identityNumber: "28491053712",
  address: "Barbaros Mah. Atatürk Cad. No:42 D:9 Ataşehir / İstanbul",
  billingAddress: "Panom Yazılım A.Ş. Teknopark Bulvarı No:12 Pendik / İstanbul",
  iban: "TR33 0006 1005 1978 6457 8413 26",
  taxNumber: "7210498310",
};

const PERSONA_KEY = "panom_persona_profile_v1";

export function loadPersonaProfile(): PersonaProfile {
  try {
    const raw = localStorage.getItem(PERSONA_KEY);
    if (!raw) return { ...DEFAULT_PERSONA_PROFILE };
    return { ...DEFAULT_PERSONA_PROFILE, ...(JSON.parse(raw) as Partial<PersonaProfile>) };
  } catch {
    return { ...DEFAULT_PERSONA_PROFILE };
  }
}

export function savePersonaProfile(p: PersonaProfile): void {
  try {
    localStorage.setItem(PERSONA_KEY, JSON.stringify(p));
  } catch {
    // ignore
  }
}

export const LANGUAGES = [
  {
    code: "tr",
    name: "Türkçe",
    dir: "ltr",
    labels: {
      notes: "Notlar",
      clipboard: "Canlı Pano",
      totp: "2FA Kodları",
      settings: "Ayarlar",
      search: "Hızlı arama veya hesap (=)...",
    },
  },
  {
    code: "en",
    name: "English",
    dir: "ltr",
    labels: {
      notes: "Notes",
      clipboard: "Live Clipboard",
      totp: "2FA Codes",
      settings: "Settings",
      search: "Quick search or calc (=)...",
    },
  },
  {
    code: "de",
    name: "Deutsch",
    dir: "ltr",
    labels: {
      notes: "Notizen",
      clipboard: "Zwischenablage",
      totp: "2FA-Codes",
      settings: "Einstellungen",
      search: "Schnellsuche...",
    },
  },
  {
    code: "fr",
    name: "Français",
    dir: "ltr",
    labels: {
      notes: "Notes",
      clipboard: "Presse-papiers",
      totp: "Codes 2FA",
      settings: "Paramètres",
      search: "Recherche rapide...",
    },
  },
  {
    code: "es",
    name: "Español",
    dir: "ltr",
    labels: {
      notes: "Notas",
      clipboard: "Portapapeles",
      totp: "Códigos 2FA",
      settings: "Ajustes",
      search: "Búsqueda rápida...",
    },
  },
  {
    code: "it",
    name: "Italiano",
    dir: "ltr",
    labels: {
      notes: "Note",
      clipboard: "Appunti",
      totp: "Codici 2FA",
      settings: "Impostazioni",
      search: "Ricerca rapida...",
    },
  },
  {
    code: "pt",
    name: "Português",
    dir: "ltr",
    labels: {
      notes: "Notas",
      clipboard: "Área de Transf.",
      totp: "Códigos 2FA",
      settings: "Definições",
      search: "Pesquisa rápida...",
    },
  },
  {
    code: "ru",
    name: "Русский",
    dir: "ltr",
    labels: {
      notes: "Заметки",
      clipboard: "Буфер обмена",
      totp: "Коды 2FA",
      settings: "Настройки",
      search: "Быстрый поиск...",
    },
  },
  {
    code: "zh",
    name: "中文",
    dir: "ltr",
    labels: {
      notes: "笔记",
      clipboard: "实时剪贴板",
      totp: "双重验证码",
      settings: "设置",
      search: "快速搜索...",
    },
  },
  {
    code: "ar",
    name: "العربية (RTL)",
    dir: "rtl",
    labels: {
      notes: "الملاحظات",
      clipboard: "الحافظة الحية",
      totp: "رموز 2FA",
      settings: "الإعدادات",
      search: "بحث سريع أو حساب...",
    },
  },
  {
    code: "hi",
    name: "हिन्दी",
    dir: "ltr",
    labels: {
      notes: "नोट्स",
      clipboard: "क्लिपबोर्ड",
      totp: "2FA कोड",
      settings: "सेटिंग्स",
      search: "त्वरित खोज...",
    },
  },
  {
    code: "ja",
    name: "日本語",
    dir: "ltr",
    labels: {
      notes: "ノート",
      clipboard: "クリップボード",
      totp: "2FAコード",
      settings: "設定",
      search: "クイック検索...",
    },
  },
  {
    code: "ko",
    name: "한국어",
    dir: "ltr",
    labels: {
      notes: "노트",
      clipboard: "클립보드",
      totp: "2FA 코드",
      settings: "설정",
      search: "빠른 검색...",
    },
  },
];

export function attachSpecularGlow(): void {
  if (typeof document === "undefined") return;
  const doc = document as Document & { __panomGlowBound?: boolean };
  if (doc.__panomGlowBound) return;
  doc.__panomGlowBound = true;
  document.addEventListener(
    "pointermove",
    (e) => {
      const t = e.target as HTMLElement | null;
      const card = t?.closest?.(".glass-card, .launch-card, .field-btn") as HTMLElement | null;
      if (!card) return;
      const r = card.getBoundingClientRect();
      card.style.setProperty("--mx", `${e.clientX - r.left}px`);
      card.style.setProperty("--my", `${e.clientY - r.top}px`);
    },
    { passive: true },
  );
}

export type QuickTransformKind = "upper" | "lower" | "title" | "cleanSpaces" | "stripUtm";

export function transformUppercase(text: string): string {
  return String(text || "").toLocaleUpperCase(resolveActiveLocale());
}

export function transformLowercase(text: string): string {
  return String(text || "").toLocaleLowerCase(resolveActiveLocale());
}

export function transformTitleCase(text: string): string {
  const locale = resolveActiveLocale();
  return String(text || "")
    .toLocaleLowerCase(locale)
    .replace(/(^|\s)([^\s])/g, (_m, sep: string, ch: string) => sep + ch.toLocaleUpperCase(locale));
}

export function transformCleanWhitespace(text: string): string {
  return String(text || "")
    .replace(/\r\n/g, "\n")
    .split("\n")
    .map((line) => line.replace(/[ \t]+/g, " ").trim())
    .filter((line) => line.length > 0)
    .join("\n")
    .trim();
}

export function transformStripUtmUrl(text: string): string {
  return stripUtm(String(text || "").trim());
}

export function applyQuickTextTransform(text: string, kind: QuickTransformKind): string {
  switch (kind) {
    case "upper":
      return transformUppercase(text);
    case "lower":
      return transformLowercase(text);
    case "title":
      return transformTitleCase(text);
    case "cleanSpaces":
      return transformCleanWhitespace(text);
    case "stripUtm":
      return transformStripUtmUrl(text);
  }
}

export function resolveDynamicVars(raw: string, clipboardText = "", now = new Date()): string {
  if (!raw?.includes("{{")) return raw;
  const locale = resolveActiveLocale();
  const pad2 = (n: number) => String(n).padStart(2, "0");
  const todayStr = now.toLocaleDateString(locale);
  const tomorrowStr = new Date(now.getTime() + 86_400_000).toLocaleDateString(locale);
  const yesterdayStr = new Date(now.getTime() - 86_400_000).toLocaleDateString(locale);
  const timeStr = `${pad2(now.getHours())}:${pad2(now.getMinutes())}`;
  const isoStr = `${now.getFullYear()}-${pad2(now.getMonth() + 1)}-${pad2(now.getDate())}`;
  return String(raw).replace(/\{\{\s*([^}]+?)\s*\}\}/gi, (full, token: string) => {
    const key = token.trim().toLocaleLowerCase(locale);
    if (key === "bugün" || key === "bugun" || key === "tarih" || key === "date" || key === "today")
      return todayStr;
    if (key === "yarın" || key === "yarin" || key === "tomorrow") return tomorrowStr;
    if (key === "dün" || key === "dun" || key === "yesterday") return yesterdayStr;
    if (key === "iso" || key === "iso-tarih" || key === "iso-date") return isoStr;
    if (key === "saat" || key === "zaman" || key === "time") return timeStr;
    if (key === "pano" || key === "clipboard") return clipboardText;
    return full;
  });
}

export interface ParsedClipFilePath {
  fullPath: string;
  name: string;
  dir: string;
}

export function parseClipFilePaths(raw: string): ParsedClipFilePath[] {
  return String(raw || "")
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.length > 0 && !line.startsWith("🔒"))
    .map((fullPath) => {
      const normalized = fullPath.replace(/[/\\]+$/, "");
      const sepIdx = Math.max(normalized.lastIndexOf("\\"), normalized.lastIndexOf("/"));
      const name = sepIdx >= 0 ? normalized.slice(sepIdx + 1) : normalized;
      const dir = sepIdx > 0 ? normalized.slice(0, sepIdx) : "";
      return { fullPath, name: name || fullPath, dir };
    });
}

export function formatQuotedFilePaths(paths: ReadonlyArray<{ fullPath: string }>): string {
  return paths.map((p) => `"${p.fullPath}"`).join("\n");
}

export function resolveClipSemanticKind(clip: {
  type: string;
  secretKind?: string | null;
  preview?: string;
  title?: string;
}): "iban" | "tckn" | "vkn" | "card" | "otp" | "files" | null {
  if (clip.type === "files") return "files";
  if (clip.type === "iban") return "iban";
  if (clip.type === "vkn") return "vkn";
  if (clip.type === "otp" || clip.secretKind === "otp") return "otp";
  if (clip.secretKind === "tckn") return "tckn";
  if (clip.secretKind === "card") return "card";
  const sample = `${clip.preview ?? ""} ${clip.title ?? ""}`;
  if (sample.includes("(tckn)")) return "tckn";
  if (sample.includes("(otp)")) return "otp";
  if (/••••\s+••••\s+••••\s+\d{4}/.test(sample)) return "card";
  return null;
}

export function isFinanceOrIdentityClip(clip: {
  type: string;
  secretKind?: string | null;
  preview?: string;
  title?: string;
}): boolean {
  const k = resolveClipSemanticKind(clip);
  return k === "iban" || k === "tckn" || k === "vkn" || k === "card" || k === "otp";
}

export interface DecodedJwtInfo {
  headerPretty: string;
  payloadPretty: string;
  algorithm: string;
  subject: string | null;
  expUnix: number | null;
  status: "valid" | "expired" | "none";
  statusDetail: string;
}

function base64UrlToUtf8(seg: string): string | null {
  try {
    const norm = seg.replace(/-/g, "+").replace(/_/g, "/");
    const padded = norm + "=".repeat((4 - (norm.length % 4)) % 4);
    const bin = atob(padded);
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i += 1) bytes[i] = bin.charCodeAt(i);
    return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    return null;
  }
}

export function decodeJwtLocal(raw: string): DecodedJwtInfo | null {
  const trimmed = raw.trim();
  const parts = trimmed.split(".");
  if (parts.length !== 3 || !parts[0]?.startsWith("eyJ") || !parts[1]) return null;
  const hRaw = base64UrlToUtf8(parts[0]);
  const pRaw = base64UrlToUtf8(parts[1]);
  if (!hRaw || !pRaw) return null;
  try {
    const headerObj = JSON.parse(hRaw) as Record<string, unknown>;
    const payloadObj = JSON.parse(pRaw) as Record<string, unknown>;
    const expNum = typeof payloadObj.exp === "number" ? payloadObj.exp : null;
    const nowSec = Math.floor(Date.now() / 1000);
    let status: DecodedJwtInfo["status"] = "none";
    let statusDetail = "exp yok";
    if (expNum !== null) {
      const diff = expNum - nowSec;
      const iso = new Date(expNum * 1000).toISOString().replace("T", " ").slice(0, 19);
      if (diff <= 0) {
        status = "expired";
        statusDetail = `${iso} UTC`;
      } else {
        status = "valid";
        const mins = Math.floor(diff / 60);
        const hrs = Math.floor(mins / 60);
        statusDetail = hrs > 0 ? `+${hrs}h ${mins % 60}m` : `+${mins}m`;
      }
    }
    return {
      headerPretty: JSON.stringify(headerObj, null, 2),
      payloadPretty: JSON.stringify(payloadObj, null, 2),
      algorithm: String(headerObj.alg ?? "?"),
      subject: typeof payloadObj.sub === "string" ? payloadObj.sub : null,
      expUnix: expNum,
      status,
      statusDetail,
    };
  } catch {
    return null;
  }
}

export interface CronDescription {
  expression: string;
  summary: string;
  nextRuns: string[];
}

function parseCronField(tok: string, min: number, max: number): Set<number> | null {
  const out = new Set<number>();
  for (const part of tok.split(",")) {
    const [rangePart, stepStr] = part.split("/");
    const step = stepStr ? Number(stepStr) : 1;
    if (!Number.isInteger(step) || step <= 0) return null;
    let start = min;
    let end = max;
    if (rangePart !== "*") {
      if (rangePart.includes("-")) {
        const [a, b] = rangePart.split("-").map(Number);
        if (!Number.isInteger(a) || !Number.isInteger(b) || a < min || b > max || a > b) {
          return null;
        }
        start = a;
        end = b;
      } else {
        const v = Number(rangePart);
        if (!Number.isInteger(v) || v < min || v > max) return null;
        start = v;
        end = stepStr ? max : v;
      }
    }
    for (let v = start; v <= end; v += step) out.add(v);
  }
  return out.size > 0 ? out : null;
}

export function describeCronLocal(raw: string, now = new Date()): CronDescription | null {
  const expr = raw.trim().replace(/\s+/g, " ");
  const parts = expr.split(" ");
  if (parts.length !== 5) return null;
  const [mTok, hTok, domTok, monTok, dowTok] = parts;
  if (!/^[0-9*,/-]+$/.test(expr.replace(/\s+/g, ""))) return null;
  const mins = parseCronField(mTok, 0, 59);
  const hrs = parseCronField(hTok, 0, 23);
  const doms = parseCronField(domTok, 1, 31);
  const mons = parseCronField(monTok, 1, 12);
  const dows = parseCronField(dowTok, 0, 6);
  if (!mins || !hrs || !doms || !mons || !dows) return null;

  const summary =
    expr === "* * * * *"
      ? "Every 1 min"
      : mTok.startsWith("*/") && hTok === "*" && domTok === "*" && monTok === "*" && dowTok === "*"
        ? `*/${mTok.slice(2)} min`
        : `${hTok === "*" ? "*" : hTok.padStart(2, "0")}:${mTok === "*" ? "*" : mTok.padStart(2, "0")} · D:${domTok} M:${monTok} W:${dowTok}`;

  const nextRuns: string[] = [];
  const cursor = new Date(now.getTime());
  cursor.setSeconds(0, 0);
  cursor.setMinutes(cursor.getMinutes() + 1);
  const pad2 = (n: number) => String(n).padStart(2, "0");
  // Cap scan at 7 days (10080 minutes) for sub-millisecond performance
  for (let i = 0; i < 10080 && nextRuns.length < 3; i += 1) {
    if (
      mins.has(cursor.getMinutes()) &&
      hrs.has(cursor.getHours()) &&
      doms.has(cursor.getDate()) &&
      mons.has(cursor.getMonth() + 1) &&
      dows.has(cursor.getDay())
    ) {
      nextRuns.push(
        `${cursor.getFullYear()}-${pad2(cursor.getMonth() + 1)}-${pad2(cursor.getDate())} ${pad2(cursor.getHours())}:${pad2(cursor.getMinutes())}`,
      );
    }
    cursor.setMinutes(cursor.getMinutes() + 1);
  }

  return { expression: expr, summary, nextRuns };
}

export interface RegexMatchPreview {
  valid: boolean;
  error?: string;
  matches: Array<{ text: string; index: number; groups: string[] }>;
}

export function testRegexLocal(pattern: string, flags: string, sample: string): RegexMatchPreview {
  if (!pattern) return { valid: false, error: "Empty pattern", matches: [] };
  if (pattern.length > 512) return { valid: false, error: "Pattern too long", matches: [] };
  try {
    const cleanFlags = flags.replace(/[^gimsuy]/g, "");
    const re = new RegExp(pattern, cleanFlags.includes("g") ? cleanFlags : `${cleanFlags}g`);
    const matches: RegexMatchPreview["matches"] = [];
    let guard = 0;
    let m = re.exec(sample);
    while (m !== null && guard < 40) {
      matches.push({
        text: m[0],
        index: m.index,
        groups: m.slice(1).map((g) => g ?? ""),
      });
      if (m[0].length === 0) re.lastIndex += 1;
      guard += 1;
      m = re.exec(sample);
    }
    return { valid: true, matches };
  } catch (e) {
    return { valid: false, error: e instanceof Error ? e.message : String(e), matches: [] };
  }
}

export interface DecodedQrKind {
  kind: "wifi" | "vcard" | "url" | "otpauth" | "text";
  raw: string;
  summary: string;
  wifiSsid?: string;
  wifiPassword?: string;
  wifiType?: string;
  contactName?: string;
  contactPhone?: string;
  contactEmail?: string;
}

export function parseDecodedQrKind(raw: string): DecodedQrKind {
  const s = raw.trim();
  if (/^WIFI:/i.test(s)) {
    const getField = (key: string) => {
      const m = s.match(new RegExp(`(?:^|[;:])${key}:([^;]*)`, "i"));
      return m?.[1]?.replace(/\\([\\;:,])/g, "$1") ?? "";
    };
    const ssid = getField("S");
    const pass = getField("P");
    const sec = getField("T") || "WPA";
    return {
      kind: "wifi",
      raw: s,
      summary: `Wi-Fi: ${ssid || "?"} (${sec})`,
      wifiSsid: ssid,
      wifiPassword: pass,
      wifiType: sec,
    };
  }
  if (/^BEGIN:VCARD/i.test(s)) {
    const fn = s.match(/^FN:(.*)$/im)?.[1]?.trim() ?? "";
    const tel = s.match(/^TEL[^:]*:(.*)$/im)?.[1]?.trim() ?? "";
    const email = s.match(/^EMAIL[^:]*:(.*)$/im)?.[1]?.trim() ?? "";
    return {
      kind: "vcard",
      raw: s,
      summary: [fn, tel, email].filter(Boolean).join(" · ") || "vCard",
      contactName: fn,
      contactPhone: tel,
      contactEmail: email,
    };
  }
  if (/^otpauth(?:-migration)?:\/\//i.test(s)) {
    return { kind: "otpauth", raw: s, summary: "2FA / OTPAuth URI" };
  }
  if (/^https?:\/\//i.test(s)) {
    return { kind: "url", raw: s, summary: s };
  }
  return { kind: "text", raw: s, summary: s.slice(0, 120) };
}

export function tableToJsonAndSql(
  tsvOrMarkdown: string,
  tableName = "panom_table",
): { json: string; sql: string; rowCount: number } | null {
  const lines = tsvOrMarkdown
    .split(/\r?\n/)
    .map((l) => l.trimEnd())
    .filter((l) => l.trim().length > 0);
  if (lines.length < 2) return null;

  let rows: string[][];
  if (lines[0].includes("\t")) {
    rows = lines.map((l) => l.split("\t").map((c) => c.trim()));
  } else if (lines[0].includes("|")) {
    rows = lines
      .filter((l) => !/^\|?\s*[-:]+\s*(\|\s*[-:]+\s*)+\|?$/.test(l.trim()))
      .map((l) =>
        l
          .replace(/^\|/, "")
          .replace(/\|$/, "")
          .split("|")
          .map((c) => c.trim()),
      );
  } else {
    return null;
  }

  if (rows.length < 2 || rows[0].length === 0) return null;
  const headers = rows[0].map((h, idx) => h || `col_${idx + 1}`);
  const dataRows = rows.slice(1);
  if (dataRows.length === 0) return null;

  const objects = dataRows.map((cells) => {
    const obj: Record<string, string> = {};
    headers.forEach((h, idx) => {
      obj[h] = cells[idx] ?? "";
    });
    return obj;
  });

  const safeTable = tableName.replace(/[^A-Za-z0-9_]/g, "_") || "panom_table";
  const safeCols = headers.map((h) => `"${h.replace(/"/g, '""')}"`).join(", ");
  const sqlValues = dataRows
    .map((cells) => {
      const vals = headers.map((_, idx) => {
        const raw = cells[idx] ?? "";
        if (/^-?\d+(\.\d+)?$/.test(raw)) return raw;
        return `'${raw.replace(/'/g, "''")}'`;
      });
      return `(${vals.join(", ")})`;
    })
    .join(",\n  ");

  return {
    json: JSON.stringify(objects, null, 2),
    sql: `INSERT INTO "${safeTable}" (${safeCols}) VALUES\n  ${sqlValues};`,
    rowCount: dataRows.length,
  };
}
