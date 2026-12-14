import {
  type LanguageCode,
  type LanguageInfo,
  type LanguagePreference,
  SUPPORTED_LANGUAGES,
} from "./types";

export const LANGUAGE_STORAGE_KEY = "panom_windows_lang";

const SUPPORTED_SET = new Set<string>(SUPPORTED_LANGUAGES.map((l) => l.code));

export function normalizeLocaleTag(raw?: string | null): LanguageCode | null {
  if (!raw) return null;
  const cleaned = raw.trim().toLowerCase().replace(/_/g, "-");
  if (!cleaned) return null;
  const primary = cleaned.split("-")[0] ?? "";
  if (SUPPORTED_SET.has(primary)) {
    return primary as LanguageCode;
  }
  return null;
}

export function getLanguageInfo(code: LanguageCode): LanguageInfo {
  return SUPPORTED_LANGUAGES.find((l) => l.code === code) ?? SUPPORTED_LANGUAGES[1];
}

export function detectBrowserLanguage(): LanguageCode {
  if (typeof navigator !== "undefined") {
    const candidates: string[] = [];
    if (Array.isArray(navigator.languages)) {
      candidates.push(...navigator.languages);
    }
    if (navigator.language) {
      candidates.push(navigator.language);
    }
    for (const tag of candidates) {
      const norm = normalizeLocaleTag(tag);
      if (norm) return norm;
    }
  }
  try {
    const intlLoc = Intl.DateTimeFormat().resolvedOptions().locale;
    const norm = normalizeLocaleTag(intlLoc);
    if (norm) return norm;
  } catch {
    // Ignore Intl errors in restricted runtimes
  }
  return "en";
}

export function readStoredPreference(): LanguagePreference {
  try {
    if (typeof window !== "undefined") {
      const saved = window.localStorage.getItem(LANGUAGE_STORAGE_KEY);
      if (saved === "auto") return "auto";
      const norm = normalizeLocaleTag(saved);
      if (norm) return norm;
    }
  } catch {
    // Ignore storage access errors
  }
  return "auto";
}

export function resolveActiveLocale(): string {
  const stored = readStoredPreference();
  if (stored !== "auto") {
    return getLanguageInfo(stored).bcp47;
  }
  if (typeof document !== "undefined") {
    const docCode = normalizeLocaleTag(document.documentElement?.lang);
    if (docCode) {
      return getLanguageInfo(docCode).bcp47;
    }
  }
  return getLanguageInfo(detectBrowserLanguage()).bcp47;
}
