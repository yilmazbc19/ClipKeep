import type { ToneKind } from "../components/icons/Icons";
import { activeLanguageInfo, type TranslationKey, t } from "../lib/i18n";
import type { DecryptedClipSummary, OcrEntityChip } from "../lib/ipc";
import { resolveClipSemanticKind } from "../lib/panomEngines";

export type StudioSection = "notes" | "clipboard" | "totp" | "trash";

export type StudioMode = "view" | "edit";

export type NoteFilterKind = "all" | "pinned" | "todo" | "secrets" | "acil" | "musteri" | "kisisel";

export interface UiCategory {
  id: string;
  name: string;
  tone: ToneKind;
  locked: boolean;
  parentId?: string | null;
}

export interface UiBlock {
  id: string;
  label: string;
  value: string;
  type: "text" | "iban" | "secret" | "todo" | "url";
  locked: boolean;
  checked?: boolean;
}

export interface UiNote {
  id: string;
  categoryId: string;
  title: string;
  description: string;
  isLocked: boolean;
  isPinned: boolean;
  domains: string[];
  tags: string[];
  copyCount: number;
  updatedAt: string;
  blocks: UiBlock[];
}

export interface UiClip {
  id: string;
  type: string;
  title: string;
  content: string;
  preview: string;
  sourceApp: string;
  timeAgo: string;
  pinned: boolean;
  useCount: number;
  sensitivity: string;
  charCount?: number;
  isContentTruncated?: boolean;
  isLocked?: boolean;
  secretKind?: string | null;
  hasThumbnail?: boolean;
  imageWidth?: number | null;
  imageHeight?: number | null;
  hasOcrText?: boolean;
  ocrPreview?: string | null;
  ocrIsSecret?: boolean;
  ocrEntities?: OcrEntityChip[];
  tableTsv?: string | null;
  tableMarkdown?: string | null;
}

export interface PriorityTagDef {
  id: string;
  labelKey: TranslationKey;
  cls: string;
}

export const PRIORITY_TAGS: PriorityTagDef[] = [
  { id: "acil", labelKey: "ws.tagUrgent", cls: "urgent" },
  { id: "musteri", labelKey: "ws.tagClient", cls: "client" },
  { id: "kisisel", labelKey: "ws.tagPersonal", cls: "personal" },
];

export const CATEGORY_TONES: Array<{ id: ToneKind; labelKey: TranslationKey }> = [
  { id: "blue", labelKey: "tone.blue" },
  { id: "green", labelKey: "tone.green" },
  { id: "orange", labelKey: "tone.orange" },
  { id: "red", labelKey: "tone.red" },
  { id: "purple", labelKey: "tone.purple" },
  { id: "teal", labelKey: "tone.teal" },
  { id: "indigo", labelKey: "tone.indigo" },
  { id: "slate", labelKey: "tone.slate" },
];

export const DEFAULT_PREVIEW_CATEGORIES: UiCategory[] = [
  { id: "is", name: "İş", tone: "blue", locked: false },
  { id: "bankalar", name: "Bankalar", tone: "green", locked: false },
  { id: "mailler", name: "Mailler", tone: "indigo", locked: false },
  { id: "kasa", name: "Gizli Kasa", tone: "red", locked: true },
];

export const DEFAULT_PREVIEW_NOTES: UiNote[] = [
  {
    id: "preview-note-1",
    categoryId: "bankalar",
    title: "Garanti BBVA Hesap",
    description: "Şirket ve kişisel IBAN bilgileri",
    isLocked: false,
    isPinned: true,
    domains: ["garantibbva.com.tr"],
    tags: ["acil"],
    copyCount: 12,
    updatedAt: "14:20",
    blocks: [
      { id: "pb-1", label: "Alıcı Adı", value: "Ahmet Yılmaz", type: "text", locked: false },
      {
        id: "pb-2",
        label: "IBAN",
        value: "TR33 0006 1005 1978 6457 8413 26",
        type: "iban",
        locked: false,
      },
      { id: "pb-3", label: "Müşteri No", value: "84920144", type: "secret", locked: true },
    ],
  },
  {
    id: "preview-note-2",
    categoryId: "mailler",
    title: "İş Gmail Giriş",
    description: "Kurumsal e-posta erişimi",
    isLocked: true,
    isPinned: false,
    domains: ["mail.google.com"],
    tags: ["musteri"],
    copyCount: 8,
    updatedAt: "11:05",
    blocks: [
      {
        id: "pb-4",
        label: "E-posta",
        value: "ahmet.yilmaz@panomtech.com",
        type: "text",
        locked: false,
      },
      {
        id: "pb-5",
        label: "Şifre",
        value: "P@nom!2026#Secure99",
        type: "secret",
        locked: true,
      },
    ],
  },
  {
    id: "preview-note-3",
    categoryId: "is",
    title: "Sürüm Kontrol Listesi",
    description: "Yayın öncesi adımlar",
    isLocked: false,
    isPinned: false,
    domains: [],
    tags: ["kisisel"],
    copyCount: 3,
    updatedAt: "Dün",
    blocks: [
      {
        id: "pb-6",
        label: "Görev 1",
        value: "Otomatik yedeklemeyi doğrula",
        type: "todo",
        checked: true,
        locked: false,
      },
      {
        id: "pb-7",
        label: "Görev 2",
        value: "Release derlemesini test et",
        type: "todo",
        checked: false,
        locked: false,
      },
    ],
  },
];

export const DEFAULT_PREVIEW_CLIPS: UiClip[] = [
  {
    id: "clip-1",
    type: "text",
    title: "Merhaba Ahmet Bey, yarın saat 14:30 toplantısı için fatura adresini paylaşır mısınız?",
    content:
      "Merhaba Ahmet Bey, yarın saat 14:30 toplantısı için güncel IBAN ve fatura adresini paylaşır mısınız?",
    preview: "WhatsApp · az önce",
    sourceApp: "WhatsApp.exe",
    timeAgo: "az önce",
    pinned: true,
    useCount: 4,
    sensitivity: "normal",
  },
  {
    id: "clip-2",
    type: "iban",
    title: "TR33 0006 1005 1978 6457 8413 26",
    content: "TR33 0006 1005 1978 6457 8413 26",
    preview: "chrome · 4 dk",
    sourceApp: "chrome.exe",
    timeAgo: "4 dk",
    pinned: true,
    useCount: 7,
    sensitivity: "normal",
  },
  {
    id: "clip-3",
    type: "url",
    title: "https://panom.app/docs/kurulum?utm_source=test",
    content: "https://panom.app/docs/kurulum?utm_source=test",
    preview: "msedge · 12 dk",
    sourceApp: "msedge.exe",
    timeAgo: "12 dk",
    pinned: false,
    useCount: 1,
    sensitivity: "normal",
  },
];

export function formatClipHeadline(c: DecryptedClipSummary): string {
  if (c.sensitivity !== "normal") {
    return t("common.secretMasked");
  }
  const src = c.ocrPreview?.trim() || c.preview || "";
  const firstLine =
    src
      .split(/\r?\n/)
      .map((s) => s.trim())
      .find((s) => s.length > 0) ?? "";
  if (c.contentType === "image") {
    return firstLine ? `🖼 ${firstLine.slice(0, 78)}` : `${t("common.imageLabel")} · ${c.preview}`;
  }
  if (c.contentType === "files" || c.contentType === "file") {
    return firstLine
      ? `📁 ${firstLine.slice(0, 78)}`
      : `📁 ${c.sourceTitle || t("common.fileLabel").replace(/^📁\s*/, "")}`;
  }
  if (firstLine) return firstLine.slice(0, 96);
  return c.sourceTitle || c.sourceApp || t("common.clipDefault");
}

export function formatRelativeTime(ms?: number): string {
  if (!ms) return t("common.now");
  const diffSec = Math.max(0, Math.floor((Date.now() - ms) / 1000));
  if (diffSec < 60) return t("common.justNow");
  const mins = Math.floor(diffSec / 60);
  if (mins < 60) return t("common.minutesAgo", { n: mins });
  const hrs = Math.floor(mins / 60);
  if (hrs < 24) return t("common.hoursAgo", { n: hrs });
  return new Date(ms).toLocaleDateString(activeLanguageInfo().bcp47, {
    day: "2-digit",
    month: "2-digit",
  });
}

export function formatClipSubline(c: DecryptedClipSummary): string {
  const app = (c.sourceApp || "Windows").replace(/\.exe$/i, "");
  const rel = formatRelativeTime(c.lastUsedAt || c.createdAt);
  if (c.sensitivity !== "normal") {
    return t("common.secretSub", { app, rel });
  }
  const lines = (c.preview || "")
    .split(/\r?\n/)
    .map((s) => s.trim())
    .filter((s) => s.length > 0);
  const second = lines.length > 1 ? lines[1].slice(0, 52) : "";
  return second ? `${app} · ${rel} — ${second}` : `${app} · ${rel}`;
}

export function escapeHtml(raw: string): string {
  return raw
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

export function highlightMatchesHtml(rawText: string, query: string): string {
  const safe = escapeHtml(rawText);
  const q = query.trim();
  if (!q) return safe;
  const escapedQ = q.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const re = new RegExp(`(${escapedQ})`, "gi");
  return safe.replace(re, '<mark class="find-hit">$1</mark>');
}

export function mapClipSummaryToUiClip(c: DecryptedClipSummary): UiClip {
  return {
    id: c.id,
    type: c.contentType,
    title: formatClipHeadline(c),
    content: c.ocrPreview || c.preview,
    preview: formatClipSubline(c),
    sourceApp: c.sourceApp ?? "Windows",
    timeAgo: formatRelativeTime(c.lastUsedAt || c.createdAt),
    pinned: c.isPinned,
    useCount: c.useCount,
    sensitivity: c.sensitivity,
    charCount: c.charCount,
    isContentTruncated: c.isContentTruncated,
    isLocked: c.isLocked,
    secretKind: c.secretKind ?? null,
    hasThumbnail: c.hasThumbnail,
    imageWidth: c.imageWidth,
    imageHeight: c.imageHeight,
    hasOcrText: c.hasOcrText,
    ocrPreview: c.ocrPreview,
    ocrIsSecret: c.ocrIsSecret,
    ocrEntities: c.ocrEntities,
    tableTsv: c.tableTsv ?? null,
    tableMarkdown: c.tableMarkdown ?? null,
  };
}

export function getClipSemanticBadge(clip: {
  type: string;
  secretKind?: string | null;
  preview?: string;
  title?: string;
}): { labelKey: TranslationKey; cls: string } | null {
  switch (resolveClipSemanticKind(clip)) {
    case "iban":
      return { labelKey: "clip.badgeIban", cls: "badge info" };
    case "tckn":
      return { labelKey: "clip.badgeTckn", cls: "badge warn" };
    case "vkn":
      return { labelKey: "clip.badgeVkn", cls: "badge info" };
    case "card":
      return { labelKey: "clip.badgeCard", cls: "badge warn" };
    case "otp":
      return { labelKey: "clip.badgeOtp", cls: "badge accent" };
    case "files":
      return { labelKey: "clip.badgeFiles", cls: "badge" };
    default:
      return null;
  }
}
