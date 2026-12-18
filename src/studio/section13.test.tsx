import { render } from "solid-js/web";
import { afterEach, describe, expect, it, vi } from "vitest";
import { foldTurkishChars, fuzzyMatchScore, parseSearchOperators } from "../lib/smartTextHelpers";
import { MiniPopup } from "../popup/MiniPopup";
import { StudioApp } from "./StudioApp";

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async () => () => {}),
  emit: vi.fn(async () => {}),
}));

describe("Section 13 Usability & Sync UI Verification", () => {
  afterEach(() => {
    document.body.innerHTML = "";
    localStorage.clear();
  });

  it("supports Turkish-tolerant fuzzy search and structured search operators", () => {
    expect(foldTurkishChars("Şifre İstanbul ĞÜÇÖ")).toBe("sifre istanbul guco");
    expect(fuzzyMatchScore("sifre", "Banka Şifresi")).toBeGreaterThan(80);
    expect(fuzzyMatchScore("istanbul", "İstanbul Ofis")).toBeGreaterThan(80);

    const parsed = parseSearchOperators("app:chrome type:iban pinned:true fatura");
    expect(parsed.app).toBe("chrome");
    expect(parsed.type).toBe("iban");
    expect(parsed.pinnedOnly).toBe(true);
    expect(parsed.text).toBe("fatura");
  });

  it("opens Ctrl+K Command Palette and Sync Settings tab in StudioApp", async () => {
    const host = document.createElement("div");
    document.body.appendChild(host);
    const dispose = render(() => <StudioApp />, host);

    await new Promise((r) => setTimeout(r, 80));

    window.dispatchEvent(new KeyboardEvent("keydown", { key: "k", ctrlKey: true, bubbles: true }));
    await new Promise((r) => setTimeout(r, 30));

    const cmdInput = host.querySelector<HTMLInputElement>("dialog input.input");
    expect(cmdInput).not.toBeNull();
    if (cmdInput) {
      cmdInput.value = "Sync";
      cmdInput.dispatchEvent(new Event("input", { bubbles: true }));
      await new Promise((r) => setTimeout(r, 30));
    }

    const activeCmdBtn = host.querySelector<HTMLButtonElement>("dialog .ctx-item.active");
    expect(activeCmdBtn).not.toBeNull();
    activeCmdBtn?.click();
    await new Promise((r) => setTimeout(r, 60));

    const settingsModal = host.querySelector(".settings-modal");
    expect(settingsModal).not.toBeNull();

    const searchInput = settingsModal?.querySelector<HTMLInputElement>('input[type="search"]');
    expect(searchInput).not.toBeNull();

    dispose();
  });

  it("shows KeyTips bar in MiniPopup when holding Alt and hides on keyup", async () => {
    vi.useFakeTimers();
    const host = document.createElement("div");
    document.body.appendChild(host);
    const dispose = render(() => <MiniPopup />, host);

    await vi.advanceTimersByTimeAsync(50);

    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Alt", bubbles: true }));
    await vi.advanceTimersByTimeAsync(400);
    expect(host.querySelector('[data-testid="popup-keytips-bar"]')).not.toBeNull();

    window.dispatchEvent(new KeyboardEvent("keyup", { key: "Alt", bubbles: true }));
    await vi.advanceTimersByTimeAsync(20);
    expect(host.querySelector('[data-testid="popup-keytips-bar"]')).toBeNull();

    vi.useRealTimers();
    dispose();
  });
});
