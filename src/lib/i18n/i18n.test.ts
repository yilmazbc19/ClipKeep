import { describe, expect, it } from "vitest";
import {
  activeLanguage,
  activeLanguageInfo,
  LOCALE_MAP,
  normalizeLocaleTag,
  SUPPORTED_LANGUAGES,
  setLanguagePreference,
  TRANSLATION_KEYS,
  t,
} from "./index";

function extractPlaceholders(text: string): string[] {
  const matches = text.match(/\{[a-zA-Z0-9_]+\}/g) ?? [];
  return [...matches].sort();
}

describe("13-Language i18n System (PosFly Parity)", () => {
  it("supports PosFly's exact 13 languages in canonical order", () => {
    const codes = SUPPORTED_LANGUAGES.map((l) => l.code);
    expect(codes).toEqual([
      "tr",
      "en",
      "de",
      "fr",
      "es",
      "it",
      "pt",
      "ru",
      "zh",
      "ar",
      "hi",
      "ja",
      "ko",
    ]);
    expect(SUPPORTED_LANGUAGES).toHaveLength(13);
    expect(SUPPORTED_LANGUAGES.find((l) => l.code === "ar")?.dir).toBe("rtl");
  });

  it("has 100% key parity, non-empty strings, matching placeholders, and no stray Turkish defaults", () => {
    const trDict = LOCALE_MAP.tr;
    for (const lang of SUPPORTED_LANGUAGES) {
      const dict = LOCALE_MAP[lang.code];
      expect(Object.keys(dict).sort()).toEqual([...TRANSLATION_KEYS].sort());

      for (const key of TRANSLATION_KEYS) {
        const val = dict[key];
        expect(typeof val, `${lang.code}.${key}`).toBe("string");
        expect(val.trim().length, `${lang.code}.${key} empty`).toBeGreaterThan(0);

        const expectedVars = extractPlaceholders(trDict[key]);
        const actualVars = extractPlaceholders(val);
        expect(actualVars, `${lang.code}.${key} placeholders`).toEqual(expectedVars);
      }

      if (lang.code !== "tr") {
        expect(dict["sidebar.settings"], `${lang.code} settings left in Turkish`).not.toBe(
          "Ayarlar",
        );
        expect(dict["sidebar.allNotes"], `${lang.code} allNotes left in Turkish`).not.toBe(
          "Tüm Notlar",
        );
        expect(dict["sidebar.trash"], `${lang.code} trash left in Turkish`).not.toBe("Çöp Kutusu");
        expect(dict["ws.addBlock"], `${lang.code} addBlock left in Turkish`).not.toBe("Alan Ekle");
      }
    }
  });

  it("normalizes BCP-47 tags and falls back to English for unsupported locales", () => {
    expect(normalizeLocaleTag("tr-TR")).toBe("tr");
    expect(normalizeLocaleTag("en_US")).toBe("en");
    expect(normalizeLocaleTag("zh-Hans-CN")).toBe("zh");
    expect(normalizeLocaleTag("ar-SA")).toBe("ar");
    expect(normalizeLocaleTag("ja-JP")).toBe("ja");
    expect(normalizeLocaleTag("sv-SE")).toBeNull();
    expect(normalizeLocaleTag("")).toBeNull();
  });

  it("switches languages dynamically and applies RTL for Arabic", () => {
    setLanguagePreference("en", false);
    expect(activeLanguage()).toBe("en");
    expect(activeLanguageInfo().dir).toBe("ltr");
    expect(document.documentElement.dir).toBe("ltr");
    expect(t("sidebar.settings")).toBe("Settings");

    setLanguagePreference("ar", false);
    expect(activeLanguage()).toBe("ar");
    expect(activeLanguageInfo().dir).toBe("rtl");
    expect(document.documentElement.dir).toBe("rtl");
    expect(document.documentElement.lang).toBe("ar-SA");
    expect(t("sidebar.settings")).toBe("الإعدادات");

    setLanguagePreference("ja", false);
    expect(document.documentElement.dir).toBe("ltr");
    expect(t("sidebar.settings")).toBe("設定");

    setLanguagePreference("tr", false);
  });
});
