import { isTauriRuntime, setWindowThemeChrome } from "./ipc";

export type ThemeMode = "dark" | "light";

export const COLOR_PALETTES = [
  "sapphire",
  "emerald",
  "amethyst",
  "amber",
  "rose",
  "cyan",
  "slate",
  "nord",
  "obsidian",
  "aurora",
  "sunset",
  "lavender",
  "crimson",
  "forest",
  "gold",
  "glacier",
] as const;

export type ColorPaletteId = (typeof COLOR_PALETTES)[number];

export const THEME_STORAGE_KEY = "panom_windows_theme";
export const PALETTE_STORAGE_KEY = "panom_windows_palette";

export function resolvePalette(raw?: string | null): ColorPaletteId {
  if (raw && (COLOR_PALETTES as readonly string[]).includes(raw)) {
    return raw as ColorPaletteId;
  }
  return "sapphire";
}

export function resolveInitialPalette(): ColorPaletteId {
  try {
    const saved = window.localStorage.getItem(PALETTE_STORAGE_KEY);
    if (saved) return resolvePalette(saved);
  } catch {
    // Ignore storage access errors in restricted contexts
  }
  return "sapphire";
}

export function applyPalette(palette: ColorPaletteId, persist = true): void {
  const normalized = resolvePalette(palette);
  if (typeof document !== "undefined") {
    document.documentElement.dataset.palette = normalized;
  }
  if (persist) {
    try {
      window.localStorage.setItem(PALETTE_STORAGE_KEY, normalized);
    } catch {
      // Ignore storage access errors
    }
  }
}

export function detectSystemTheme(): ThemeMode {
  if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
    return window.matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark";
  }
  return "dark";
}

export function resolveAppearanceTheme(raw?: string | null): ThemeMode {
  if (raw === "light" || raw === "dark") return raw;
  return detectSystemTheme();
}

export function resolveInitialTheme(): ThemeMode {
  try {
    const saved = window.localStorage.getItem(THEME_STORAGE_KEY);
    if (saved === "light" || saved === "dark") {
      return saved;
    }
  } catch {
    // Ignore storage access errors in restricted contexts
  }
  return detectSystemTheme();
}

export function applyTheme(theme: ThemeMode, persist = false, syncChrome = persist): void {
  if (typeof document !== "undefined") {
    document.documentElement.setAttribute("data-theme", theme);
  }
  if (syncChrome && isTauriRuntime()) {
    void setWindowThemeChrome(theme === "dark").catch(() => {});
  }
  if (persist) {
    try {
      window.localStorage.setItem(THEME_STORAGE_KEY, theme);
    } catch {
      // Ignore storage access errors
    }
  }
}

export function subscribeSystemTheme(onChange: (theme: ThemeMode) => void): () => void {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
    return () => {};
  }
  const mq = window.matchMedia("(prefers-color-scheme: light)");
  const listener = (ev: MediaQueryListEvent) => {
    try {
      if (window.localStorage.getItem(THEME_STORAGE_KEY)) return;
    } catch {
      // Ignore storage access errors
    }
    const next: ThemeMode = ev.matches ? "light" : "dark";
    applyTheme(next, false);
    onChange(next);
  };
  mq.addEventListener("change", listener);
  return () => mq.removeEventListener("change", listener);
}
