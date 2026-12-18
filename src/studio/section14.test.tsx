import { render } from "solid-js/web";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ImageRedactModal } from "../components/ImageRedactModal";
import {
  autoSaveNotesEnabled,
  clearRecentSearches,
  localAiConfig,
  recentSearches,
  recordRecentSearch,
  runLocalAiTransform,
  saveLocalAiConfig,
  setAutoSaveNotesEnabled,
  setUiComplexityMode,
  uiComplexityMode,
} from "../lib/uxPrefs";

describe("Section 14 UX, Annotations & Opt-In Local AI Verification", () => {
  afterEach(() => {
    document.body.innerHTML = "";
    localStorage.clear();
    setUiComplexityMode("expert");
    setAutoSaveNotesEnabled(true);
    clearRecentSearches();
    saveLocalAiConfig({ enabled: false });
    vi.restoreAllMocks();
  });

  it("persists Simple/Expert UI mode, Auto-Save preference, and Recent Searches", () => {
    setUiComplexityMode("simple");
    expect(uiComplexityMode()).toBe("simple");
    expect(localStorage.getItem("panom_ui_mode")).toBe("simple");

    setAutoSaveNotesEnabled(false);
    expect(autoSaveNotesEnabled()).toBe(false);
    expect(localStorage.getItem("panom_auto_save_notes")).toBe("false");

    recordRecentSearch("IBAN");
    recordRecentSearch("fatura");
    recordRecentSearch("iban");
    expect(recentSearches()).toEqual(["iban", "fatura"]);

    clearRecentSearches();
    expect(recentSearches()).toEqual([]);
  });

  it("renders Arrow, Box, and Step annotation tools in ImageRedactModal", async () => {
    const host = document.createElement("div");
    document.body.appendChild(host);
    const dispose = render(
      () => (
        <ImageRedactModal
          open={true}
          clipId="clip-1"
          fallbackUrl="data:image/png;base64,iVBORw0KGgo="
          onClose={() => {}}
        />
      ),
      host,
    );

    await new Promise((r) => setTimeout(r, 20));
    expect(host.querySelector('[data-testid="redact-tool-arrow"]')).not.toBeNull();
    expect(host.querySelector('[data-testid="redact-tool-box"]')).not.toBeNull();
    expect(host.querySelector('[data-testid="redact-tool-step"]')).not.toBeNull();
    dispose();
  });

  it("runs Opt-In Local AI transform via Ollama endpoint when enabled", async () => {
    await expect(runLocalAiTransform("summarize", "Hello world")).rejects.toThrow("disabled");

    saveLocalAiConfig({
      enabled: true,
      provider: "ollama",
      endpointUrl: "http://localhost:11434",
      model: "llama3.2",
    });
    expect(localAiConfig().enabled).toBe(true);

    vi.stubGlobal(
      "fetch",
      vi.fn(async () => ({
        ok: true,
        json: async () => ({ response: "• Summary bullet" }),
      })),
    );

    const out = await runLocalAiTransform("summarize", "Long email body text");
    expect(out).toBe("• Summary bullet");
  });
});
