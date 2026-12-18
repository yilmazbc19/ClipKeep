import { createSignal } from "solid-js";

export type UiComplexityMode = "simple" | "expert";

const UI_MODE_KEY = "panom_ui_mode";
const AUTO_SAVE_KEY = "panom_auto_save_notes";
const RECENT_SEARCHES_KEY = "panom_recent_searches";
const LOCAL_AI_KEY = "panom_local_ai_cfg";

export interface LocalAiConfig {
  enabled: boolean;
  provider: "ollama" | "openai";
  endpointUrl: string;
  model: string;
  apiKey: string;
}

const DEFAULT_LOCAL_AI: LocalAiConfig = {
  enabled: false,
  provider: "ollama",
  endpointUrl: "http://localhost:11434",
  model: "llama3.2",
  apiKey: "",
};

function loadUiMode(): UiComplexityMode {
  try {
    const raw = localStorage.getItem(UI_MODE_KEY);
    return raw === "simple" ? "simple" : "expert";
  } catch {
    return "expert";
  }
}

function loadAutoSave(): boolean {
  try {
    const raw = localStorage.getItem(AUTO_SAVE_KEY);
    return raw === null ? true : raw !== "false";
  } catch {
    return true;
  }
}

function loadRecentSearches(): string[] {
  try {
    const raw = localStorage.getItem(RECENT_SEARCHES_KEY);
    if (!raw) return [];
    const arr = JSON.parse(raw);
    return Array.isArray(arr)
      ? arr.filter((x): x is string => typeof x === "string" && x.trim().length > 0).slice(0, 5)
      : [];
  } catch {
    return [];
  }
}

function loadLocalAiConfig(): LocalAiConfig {
  try {
    const raw = localStorage.getItem(LOCAL_AI_KEY);
    if (!raw) return { ...DEFAULT_LOCAL_AI };
    const parsed = JSON.parse(raw) as Partial<LocalAiConfig>;
    return {
      enabled: Boolean(parsed.enabled),
      provider: parsed.provider === "openai" ? "openai" : "ollama",
      endpointUrl:
        typeof parsed.endpointUrl === "string" && parsed.endpointUrl.trim()
          ? parsed.endpointUrl.trim()
          : DEFAULT_LOCAL_AI.endpointUrl,
      model:
        typeof parsed.model === "string" && parsed.model.trim()
          ? parsed.model.trim()
          : DEFAULT_LOCAL_AI.model,
      apiKey: typeof parsed.apiKey === "string" ? parsed.apiKey : "",
    };
  } catch {
    return { ...DEFAULT_LOCAL_AI };
  }
}

const [uiModeSig, setUiModeSig] = createSignal<UiComplexityMode>(loadUiMode());
const [autoSaveSig, setAutoSaveSig] = createSignal<boolean>(loadAutoSave());
const [recentSearchesSig, setRecentSearchesSig] = createSignal<string[]>(loadRecentSearches());
const [localAiSig, setLocalAiSig] = createSignal<LocalAiConfig>(loadLocalAiConfig());

export const uiComplexityMode = uiModeSig;
export const isSimpleUiMode = () => uiModeSig() === "simple";

export function setUiComplexityMode(mode: UiComplexityMode) {
  setUiModeSig(mode);
  try {
    localStorage.setItem(UI_MODE_KEY, mode);
  } catch {
    // Ignore storage quota errors
  }
}

export const autoSaveNotesEnabled = autoSaveSig;

export function setAutoSaveNotesEnabled(enabled: boolean) {
  setAutoSaveSig(enabled);
  try {
    localStorage.setItem(AUTO_SAVE_KEY, enabled ? "true" : "false");
  } catch {
    // Ignore storage quota errors
  }
}

export const recentSearches = recentSearchesSig;

export function recordRecentSearch(query: string) {
  const q = query.trim();
  if (q.length < 2) return;
  const next = [q, ...recentSearchesSig().filter((x) => x.toLowerCase() !== q.toLowerCase())].slice(
    0,
    5,
  );
  setRecentSearchesSig(next);
  try {
    localStorage.setItem(RECENT_SEARCHES_KEY, JSON.stringify(next));
  } catch {
    // Ignore storage quota errors
  }
}

export function clearRecentSearches() {
  setRecentSearchesSig([]);
  try {
    localStorage.removeItem(RECENT_SEARCHES_KEY);
  } catch {
    // Ignore storage quota errors
  }
}

export const localAiConfig = localAiSig;

export function saveLocalAiConfig(patch: Partial<LocalAiConfig>) {
  const next: LocalAiConfig = { ...localAiSig(), ...patch };
  setLocalAiSig(next);
  try {
    localStorage.setItem(LOCAL_AI_KEY, JSON.stringify(next));
  } catch {
    // Ignore storage quota errors
  }
}

export type LocalAiAction = "summarize" | "formal" | "translate_en";

export async function runLocalAiTransform(action: LocalAiAction, text: string): Promise<string> {
  const cfg = localAiSig();
  if (!cfg.enabled) {
    throw new Error("Local AI is disabled");
  }
  const cleanText = text.trim().slice(0, 6000);
  if (!cleanText) {
    throw new Error("Empty text");
  }

  const promptPrefix =
    action === "summarize"
      ? "Summarize the following text into 3 concise bullet points in the same language:\n\n"
      : action === "formal"
        ? "Rewrite the following text in a clear, polite, professional tone in the same language:\n\n"
        : "Translate the following text to natural English:\n\n";

  const base = cfg.endpointUrl.replace(/\/+$/, "");
  if (cfg.provider === "ollama") {
    const res = await fetch(`${base}/api/generate`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        model: cfg.model || "llama3.2",
        prompt: `${promptPrefix}${cleanText}`,
        stream: false,
      }),
      signal: AbortSignal.timeout(25_000),
    });
    if (!res.ok) throw new Error(`Ollama HTTP ${res.status}`);
    const data = (await res.json()) as { response?: string };
    const out = (data.response ?? "").trim();
    if (!out) throw new Error("Empty AI response");
    return out;
  }

  const headers: Record<string, string> = { "Content-Type": "application/json" };
  if (cfg.apiKey.trim()) {
    headers.Authorization = `Bearer ${cfg.apiKey.trim()}`;
  }
  const res = await fetch(`${base}/v1/chat/completions`, {
    method: "POST",
    headers,
    body: JSON.stringify({
      model: cfg.model || "gpt-4o-mini",
      messages: [
        { role: "system", content: "Return only the transformed text without extra commentary." },
        { role: "user", content: `${promptPrefix}${cleanText}` },
      ],
      temperature: 0.3,
    }),
    signal: AbortSignal.timeout(25_000),
  });
  if (!res.ok) throw new Error(`AI HTTP ${res.status}`);
  const data = (await res.json()) as {
    choices?: Array<{ message?: { content?: string } }>;
  };
  const out = (data.choices?.[0]?.message?.content ?? "").trim();
  if (!out) throw new Error("Empty AI response");
  return out;
}
