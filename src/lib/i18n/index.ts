import { emit, listen } from "@tauri-apps/api/event";
import { createSignal } from "solid-js";
import { isTauriRuntime, systemGetOsLocale, systemSetUiLocale } from "../ipc";
import {
  detectBrowserLanguage,
  getLanguageInfo,
  LANGUAGE_STORAGE_KEY,
  normalizeLocaleTag,
  readStoredPreference,
} from "./locale";
import { en } from "./locales/en";
import type {
  LanguageCode,
  LanguageInfo,
  LanguagePreference,
  LocaleDictionary,
  TranslationKey,
} from "./types";

export {
  detectBrowserLanguage,
  getLanguageInfo,
  LANGUAGE_STORAGE_KEY,
  normalizeLocaleTag,
  readStoredPreference,
  resolveActiveLocale,
} from "./locale";
export {
  type LanguageCode,
  type LanguageInfo,
  type LanguagePreference,
  type LocaleDictionary,
  SUPPORTED_LANGUAGES,
  TRANSLATION_KEYS,
  type TranslationKey,
} from "./types";

export const LOCALE_MAP = {
  en,
} as Record<LanguageCode, LocaleDictionary>;

const localeLoaders = import.meta.glob(["./locales/*.ts", "!./locales/en.ts"]) as Record<
  string,
  () => Promise<Record<string, LocaleDictionary>>
>;
const inflightLocales = new Map<LanguageCode, Promise<void>>();
const [localeRevision, setLocaleRevision] = createSignal(0);

export function registerLoadedLocales(
  dicts: Partial<Record<LanguageCode, LocaleDictionary>>,
): void {
  let changed = false;
  for (const [code, dict] of Object.entries(dicts) as [LanguageCode, LocaleDictionary][]) {
    if (dict && LOCALE_MAP[code] !== dict) {
      LOCALE_MAP[code] = dict;
      changed = true;
    }
  }
  if (changed) {
    setLocaleRevision((r) => r + 1);
  }
}

export async function ensureLocaleLoaded(code: LanguageCode): Promise<void> {
  if (LOCALE_MAP[code]) return;
  const existing = inflightLocales.get(code);
  if (existing) return existing;

  const loader = localeLoaders[`./locales/${code}.ts`];
  if (!loader) return;

  const promise = loader()
    .then((mod) => {
      const dict = mod[code] ?? mod.default;
      if (dict) {
        LOCALE_MAP[code] = dict;
        setLocaleRevision((r) => r + 1);
      }
    })
    .catch(() => {})
    .finally(() => {
      inflightLocales.delete(code);
    });
  inflightLocales.set(code, promise);
  return promise;
}

const [languagePref, setLanguagePrefSignal] = createSignal<LanguagePreference>(
  readStoredPreference(),
);
const [detectedOsLang, setDetectedOsLang] = createSignal<LanguageCode>(detectBrowserLanguage());

export { detectedOsLang, languagePref };

export function activeLanguage(): LanguageCode {
  const pref = languagePref();
  return pref === "auto" ? detectedOsLang() : pref;
}

export function activeLanguageInfo(): LanguageInfo {
  return getLanguageInfo(activeLanguage());
}

export function applyDocumentLocale(info: LanguageInfo): void {
  if (typeof document === "undefined") return;
  document.documentElement.lang = info.bcp47;
  document.documentElement.dir = info.dir;
}

export function setLanguagePreference(pref: LanguagePreference, emitEvent = true): void {
  const clean: LanguagePreference = pref === "auto" ? "auto" : (normalizeLocaleTag(pref) ?? "en");
  setLanguagePrefSignal(clean);
  try {
    if (typeof window !== "undefined") {
      window.localStorage.setItem(LANGUAGE_STORAGE_KEY, clean);
    }
  } catch {
    // Ignore storage write errors
  }
  const code = clean === "auto" ? detectedOsLang() : clean;
  applyDocumentLocale(getLanguageInfo(code));
  void ensureLocaleLoaded(code);
  if (isTauriRuntime()) {
    void systemSetUiLocale(code).catch(() => {});
  }
  if (emitEvent && isTauriRuntime()) {
    void emit("panom://language-changed", clean).catch(() => {});
  }
}

export function t(key: TranslationKey, params?: Record<string, string | number>): string {
  localeRevision();
  const code = activeLanguage();
  const dict = LOCALE_MAP[code] ?? en;
  let msg = dict[key] ?? en[key] ?? key;
  if (params) {
    for (const [k, v] of Object.entries(params)) {
      const val = String(v);
      msg = msg.replaceAll(`{{${k}}}`, val).replaceAll(`{${k}}`, val);
    }
  }
  return msg;
}

let i18nInitialized = false;
let initialLocaleReady: Promise<void> | null = null;

export function readyI18n(): Promise<void> {
  return initialLocaleReady ?? ensureLocaleLoaded(activeLanguage());
}

export function initI18n(): void {
  const initialInfo = activeLanguageInfo();
  applyDocumentLocale(initialInfo);
  initialLocaleReady = ensureLocaleLoaded(initialInfo.code);
  if (isTauriRuntime()) {
    void systemSetUiLocale(initialInfo.code).catch(() => {});
  }
  if (typeof window !== "undefined" && !i18nInitialized) {
    i18nInitialized = true;
    window.addEventListener("storage", (ev) => {
      if (ev.key === LANGUAGE_STORAGE_KEY) {
        const next = readStoredPreference();
        setLanguagePrefSignal(next);
        const code = next === "auto" ? detectedOsLang() : next;
        applyDocumentLocale(getLanguageInfo(code));
        void ensureLocaleLoaded(code);
      }
    });
    if (isTauriRuntime()) {
      void systemGetOsLocale()
        .then((raw) => {
          const norm = normalizeLocaleTag(raw) ?? "en";
          setDetectedOsLang(norm);
          if (languagePref() === "auto") {
            applyDocumentLocale(getLanguageInfo(norm));
            void ensureLocaleLoaded(norm);
            void systemSetUiLocale(norm).catch(() => {});
          }
        })
        .catch(() => {});
      void listen<string>("panom://language-changed", (event) => {
        const val = event.payload === "auto" ? "auto" : normalizeLocaleTag(event.payload);
        if (val) {
          setLanguagePrefSignal(val);
          const code = val === "auto" ? detectedOsLang() : val;
          applyDocumentLocale(getLanguageInfo(code));
          void ensureLocaleLoaded(code);
        }
      }).catch(() => {});
    }
  }
}
