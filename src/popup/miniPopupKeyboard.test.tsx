import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setLanguagePreference } from "../lib/i18n";
import { setActiveCategoryMemoryProfile } from "../lib/popupCategoryMemory";
import { MiniPopup } from "./MiniPopup";

type EventCallback = (event: { payload: unknown }) => void;
const eventListeners = new Map<string, Set<EventCallback>>();

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (eventName: string, cb: EventCallback) => {
    let set = eventListeners.get(eventName);
    if (!set) {
      set = new Set();
      eventListeners.set(eventName, set);
    }
    set.add(cb);
    return () => {
      set?.delete(cb);
    };
  }),
  emit: vi.fn(async (eventName: string, payload: unknown) => {
    const set = eventListeners.get(eventName);
    if (set) {
      for (const cb of set) cb({ payload });
    }
  }),
}));

function emitMockEvent(eventName: string, payload: unknown = null) {
  const set = eventListeners.get(eventName);
  if (set) {
    for (const cb of set) cb({ payload });
  }
}

async function flushUi(ms = 30) {
  await Promise.resolve();
  await new Promise((r) => setTimeout(r, ms));
}

describe("MiniPopup Zero-Mouse Keyboard Navigation", () => {
  let host: HTMLDivElement;
  let dispose: (() => void) | undefined;
  let pastedTexts: string[] = [];
  let pastedSuffixes: string[] = [];
  let trashedNoteIds: string[] = [];
  let copiedTexts: string[] = [];
  let deletedBatchIds: string[] = [];
  let upsertedSnippets: Array<{ trigger: string; body: string }> = [];
  let focusCalls: boolean[] = [];
  let createdNotesFromClips: Array<{ clipIds: string[]; folderId: string | null }> = [];
  let pinnedNoteCalls: Array<{ id: string; pinned: boolean }> = [];

  beforeEach(() => {
    globalThis.localStorage?.clear();
    setActiveCategoryMemoryProfile("default");
    setLanguagePreference("tr");
    eventListeners.clear();
    pastedTexts = [];
    pastedSuffixes = [];
    trashedNoteIds = [];
    copiedTexts = [];
    deletedBatchIds = [];
    upsertedSnippets = [];
    focusCalls = [];
    createdNotesFromClips = [];
    pinnedNoteCalls = [];

    host = document.createElement("div");
    document.body.appendChild(host);

    const folders = [
      { id: "work", name: "İş", isLocked: false, sortOrder: 0, color: "blue" },
      { id: "dev", name: "Kod", isLocked: false, sortOrder: 1, color: "green" },
    ];
    const notes = [
      {
        id: "n-work-1",
        folderId: "work",
        title: "Tek Blok Not",
        category: "work",
        lockScope: "none",
        isLocked: false,
        needsUnlock: false,
        isPinned: false,
        targetDomains: [],
        tags: [],
        blockCount: 1,
        todoTotal: 0,
        todoDone: 0,
        preview: "Merhaba İş",
        profileId: "prof-1",
        useCount: 1,
        updatedAt: 100,
      },
      {
        id: "n-work-2",
        folderId: "work",
        title: "İkinci İş Notu",
        category: "work",
        lockScope: "none",
        isLocked: false,
        needsUnlock: false,
        isPinned: false,
        targetDomains: [],
        tags: [],
        blockCount: 1,
        todoTotal: 0,
        todoDone: 0,
        preview: "İkinci Metin",
        profileId: "prof-1",
        useCount: 1,
        updatedAt: 100,
      },
      {
        id: "n-dev-1",
        folderId: "dev",
        title: "Çok Bloklu Kod",
        category: "dev",
        lockScope: "none",
        isLocked: false,
        needsUnlock: false,
        isPinned: false,
        targetDomains: [],
        tags: [],
        blockCount: 2,
        todoTotal: 0,
        todoDone: 0,
        preview: "git status",
        profileId: "prof-1",
        useCount: 1,
        updatedAt: 100,
      },
      {
        id: "n-dev-locked",
        folderId: "dev",
        title: "Kilitli Sır",
        category: "dev",
        lockScope: "vault",
        isLocked: true,
        needsUnlock: true,
        isPinned: false,
        targetDomains: [],
        tags: [],
        blockCount: 1,
        todoTotal: 0,
        todoDone: 0,
        preview: "",
        profileId: "prof-1",
        useCount: 0,
        updatedAt: 100,
      },
    ];
    const blocksByNote: Record<string, unknown[]> = {
      "n-work-1": [
        {
          id: "b-w1",
          noteId: "n-work-1",
          label: "İçerik",
          blockType: "text",
          isLocked: false,
          needsUnlock: false,
          content: "Merhaba İş",
          sortOrder: 0,
        },
      ],
      "n-work-2": [
        {
          id: "b-w2",
          noteId: "n-work-2",
          label: "İçerik",
          blockType: "text",
          isLocked: false,
          needsUnlock: false,
          content: "İkinci Metin",
          sortOrder: 0,
        },
      ],
      "n-dev-1": [
        {
          id: "b-d1",
          noteId: "n-dev-1",
          label: "Komut 1",
          blockType: "text",
          isLocked: false,
          needsUnlock: false,
          content: "git status",
          sortOrder: 0,
        },
        {
          id: "b-d2",
          noteId: "n-dev-1",
          label: "Komut 2",
          blockType: "text",
          isLocked: false,
          needsUnlock: false,
          content: "git diff",
          sortOrder: 1,
        },
      ],
      "n-dev-locked": [],
    };
    const clips = [
      {
        id: "c-1",
        contentType: "text",
        preview: "Fatura https://ornek.com/pay Mail: destek@ornek.com",
        charCount: 51,
        isContentTruncated: false,
        sourceApp: "Windows",
        sensitivity: "normal",
        pinned: false,
        isLocked: false,
        createdAt: 1000,
      },
    ];

    (window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
      invoke: vi.fn(async (cmd: string, args: Record<string, unknown> = {}) => {
        if (cmd === "get_popup_context") {
          return {
            searchFocusActive: false,
            stickyOpen: false,
            targetDecision: { windowTitle: "Editor", processName: "code.exe", domain: null },
          };
        }
        if (cmd === "storage_list_folders") return folders;
        if (cmd === "notes_list_all") return notes;
        if (cmd === "storage_read_note_blocks") {
          return blocksByNote[String(args.noteId ?? "")] ?? [];
        }
        if (cmd === "storage_list_clips_filtered") return clips;
        if (cmd === "get_storage_diagnostics") {
          return {
            vaultUnlocked: false,
            vaultConfigured: true,
            clipboardCount: clips.length,
            config: { maxHistoryItems: 100 },
          };
        }
        if (cmd === "transforms_get_quick_actions_session") return { active: false };
        if (cmd === "totp_list_live") return [];
        if (cmd === "system_get_state") {
          return {
            appearance: { theme: "dark", popupSize: "md", palette: "ocean", glassOpacity: 92 },
          };
        }
        if (cmd === "set_popup_search_focus") {
          focusCalls.push(Boolean(args.enabled));
          return null;
        }
        if (cmd === "paste_item") {
          const inp = (args.input as { text?: string; suffix?: string } | undefined) ?? args;
          if (
            String(inp.text ?? "").includes("{{girdi:") &&
            !args.templateInputs &&
            !(inp as { templateInputs?: unknown }).templateInputs
          ) {
            throw new Error("TEMPLATE_PROMPTS_REQUIRED:Ad");
          }
          pastedTexts.push(String(inp.text ?? ""));
          pastedSuffixes.push(String(inp.suffix ?? "none"));
          return { success: true, message: "ok", uipiManualCopy: false };
        }
        if (cmd === "notes_trash") {
          trashedNoteIds.push(String(args.id ?? ""));
          return null;
        }
        if (cmd === "copy_sensitive_text_to_clipboard") {
          copiedTexts.push(String(args.text ?? ""));
          return null;
        }
        if (cmd === "notes_toggle_pin") {
          pinnedNoteCalls.push({ id: String(args.id), pinned: Boolean(args.pinned) });
          return null;
        }
        if (cmd === "storage_create_note_from_clips") {
          createdNotesFromClips.push({
            clipIds: (args.clipIds as string[]) ?? [],
            folderId: (args.folderId as string | null) ?? null,
          });
          return "n-new";
        }
        if (cmd === "storage_delete_clips_batch") {
          deletedBatchIds.push(...((args.ids as string[]) ?? []));
          return null;
        }
        if (cmd === "snippets_list") return [];
        if (cmd === "snippets_upsert") {
          const inp = (args.input as { trigger?: string; expansion?: string } | undefined) ?? {};
          upsertedSnippets.push({ trigger: inp.trigger ?? "", body: inp.expansion ?? "" });
          return "s-new";
        }
        if (cmd === "notes_upsert" || cmd === "storage_create_note_block") return "n-upserted";
        if (cmd === "hide_popup" || cmd === "sticky_session_start") return null;
        return null;
      }),
    };
  });

  afterEach(() => {
    dispose?.();
    host.remove();
    delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  });

  it("navigates categories, pastes notes/all-blocks, pins, unlocks with Space, and remembers last category", async () => {
    dispose = render(() => <MiniPopup />, host);
    await flushUi(50);

    // 1. Opens on first note category ("İş") with first note selected
    const activeChip1 = host.querySelector(".cat-chip.active")?.textContent?.trim();
    expect(activeChip1).toBe("İş");
    expect(host.querySelector(".kbd-selected")?.textContent).toContain("Tek Blok Not");

    // 2. ArrowRight switches to "Kod" category
    emitMockEvent("panom://popup-nav-key", { action: "nextCategory" });
    await flushUi(25);
    expect(host.querySelector(".cat-chip.active")?.textContent?.trim()).toBe("Kod");
    expect(host.querySelector(".kbd-selected")?.textContent).toContain("Çok Bloklu Kod");

    // 3. Alt+Enter (pasteAll) pastes all blocks of multi-block note
    emitMockEvent("panom://popup-nav-key", { action: "pasteAll" });
    await flushUi(30);
    expect(pastedTexts[0]).toBe("git status\ngit diff");

    // 4. P (togglePin) pins the selected note
    emitMockEvent("panom://popup-nav-key", { action: "togglePin" });
    await flushUi(20);
    expect(pinnedNoteCalls).toEqual([{ id: "n-dev-1", pinned: true }]);

    // 5. ArrowDown moves to locked note, Space (togglePeek) opens unlock modal & bridges focus
    emitMockEvent("panom://popup-nav-key", { action: "arrowDown" });
    await flushUi(15);
    emitMockEvent("panom://popup-nav-key", { action: "togglePeek" });
    await flushUi(35);
    expect(host.querySelector("dialog[open]")).not.toBeNull();
    expect(focusCalls).toContain(true);

    // Esc closes unlock modal
    emitMockEvent("panom://popup-nav-key", { action: "back" });
    await flushUi(20);
    expect(host.querySelector("dialog[open]")).toBeNull();

    // 6. ArrowRight switches to Pano, Ctrl+S saves clip to remembered "dev" category!
    emitMockEvent("panom://popup-nav-key", { action: "nextCategory" });
    await flushUi(20);
    expect(host.querySelector('[data-testid="popup-pano-btn"]')?.getAttribute("aria-pressed")).toBe(
      "true",
    );
    emitMockEvent("panom://popup-nav-key", { action: "saveNote" });
    await flushUi(30);
    expect(createdNotesFromClips).toEqual([{ clipIds: ["c-1"], folderId: "dev" }]);

    // 7. Reopening popup remembers "dev" ("Kod") instead of resetting to "work" or "pano"
    emitMockEvent("panom://popup-context-refresh");
    await flushUi(45);
    expect(host.querySelector(".cat-chip.active")?.textContent?.trim()).toBe("Kod");
    expect(host.querySelector('[data-testid="popup-pano-btn"]')?.getAttribute("aria-pressed")).toBe(
      "false",
    );

    // 8. Native DOM keydown (activated window mode): ArrowLeft switches back to "İş", ArrowRight to "Kod"
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft", bubbles: true }));
    await flushUi(20);
    expect(host.querySelector(".cat-chip.active")?.textContent?.trim()).toBe("İş");
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    await flushUi(20);
    expect(host.querySelector(".cat-chip.active")?.textContent?.trim()).toBe("Kod");

    // 9. Switch to "İş", paste the 2nd note ("İkinci İş Notu"), then reopen -> focuses "İkinci İş Notu"
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft", bubbles: true }));
    await flushUi(20);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    await flushUi(20);
    expect(host.querySelector(".kbd-selected")?.textContent).toContain("İkinci İş Notu");
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await flushUi(30);
    expect(pastedTexts).toContain("İkinci Metin");

    emitMockEvent("panom://popup-context-refresh");
    await flushUi(45);
    expect(host.querySelector(".cat-chip.active")?.textContent?.trim()).toBe("İş");
    expect(host.querySelector(".kbd-selected")?.textContent).toContain("İkinci İş Notu");
    expect(
      host.querySelector('[data-testid="popup-note-last-badge-n-work-2"]')?.textContent?.trim(),
    ).toBe("Son");

    // 10. Tab switches Notes <-> Pano in one stroke
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", bubbles: true }));
    await flushUi(20);
    expect(host.querySelector('[data-testid="popup-pano-btn"]')?.getAttribute("aria-pressed")).toBe(
      "true",
    );
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", bubbles: true }));
    await flushUi(20);
    expect(host.querySelector(".cat-chip.active")?.textContent?.trim()).toBe("İş");
    expect(host.querySelector(".kbd-selected")?.textContent).toContain("İkinci İş Notu");

    // 11. Type-to-Search: pressing a letter starts search, Esc restores pre-search note ("İkinci İş Notu")
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "g", bubbles: true }));
    await flushUi(20);
    const searchEl = host.querySelector(".search-box input") as HTMLInputElement;
    expect(searchEl.value).toBe("g");
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await flushUi(20);
    expect(searchEl.value).toBe("");
    expect(host.querySelector(".kbd-selected")?.textContent).toContain("İkinci İş Notu");

    // 12. Ctrl+C copies selected note ("İkinci Metin") without pasting
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "c", ctrlKey: true, bubbles: true }));
    await flushUi(25);
    expect(copiedTexts).toContain("İkinci Metin");

    // 13. Sticky Open + multi-block note: pasting block 1 auto-advances selection to block 2
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    await flushUi(20);
    const stickyBtn = host.querySelector(
      '[data-testid="popup-sticky-toggle"]',
    ) as HTMLButtonElement;
    stickyBtn?.click();
    await flushUi(15);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await flushUi(25);
    expect(host.querySelector(".kbd-selected")?.textContent).toContain("git status");
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await flushUi(30);
    expect(pastedTexts).toContain("git status");
    expect(host.querySelector(".kbd-selected")?.textContent).toContain("git diff");

    // 14. Alt+1 jumps directly to category #1 ("İş"), Shift+ArrowUp selects both notes & Enter pastes joined
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "1", altKey: true, bubbles: true }));
    await flushUi(25);
    expect(host.querySelector(".cat-chip.active")?.textContent?.trim()).toBe("İş");
    window.dispatchEvent(
      new KeyboardEvent("keydown", { key: "ArrowUp", shiftKey: true, bubbles: true }),
    );
    await flushUi(20);
    expect(host.querySelectorAll(".kbd-multi-selected").length).toBe(2);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await flushUi(30);
    expect(pastedTexts).toContain("Merhaba İş\nİkinci Metin");

    // 15. F2 opens inline quick edit form for the selected note
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "F2", bubbles: true }));
    await flushUi(25);
    expect(host.querySelector('[data-testid="popup-inline-edit-form"]')).not.toBeNull();
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await flushUi(20);
    expect(host.querySelector('[data-testid="popup-inline-edit-form"]')).toBeNull();

    // 16. F1 opens Shortcut Guide & Esc closes it
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "F1", bubbles: true }));
    await flushUi(20);
    expect(host.querySelector('[data-testid="popup-kbd-help-card"]')).not.toBeNull();
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await flushUi(20);
    expect(host.querySelector('[data-testid="popup-kbd-help-card"]')).toBeNull();

    // 17. Context learning: pasting the same note twice in "code.exe" triggers "Link Here" suggestion
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await flushUi(25);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await flushUi(25);
    expect(host.querySelector('[data-testid="popup-ctx-suggest-banner"]')).not.toBeNull();
    (
      host.querySelector('[data-testid="popup-ctx-suggest-dismiss-btn"]') as HTMLButtonElement
    )?.click();
    await flushUi(15);
    expect(host.querySelector('[data-testid="popup-ctx-suggest-banner"]')).toBeNull();

    // 18. Tab to Pano & Clean 24h+ deletes old unpinned clips
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", bubbles: true }));
    await flushUi(20);
    (host.querySelector('[data-testid="popup-clean-24h-btn"]') as HTMLButtonElement)?.click();
    await flushUi(25);
    expect(deletedBatchIds).toContain("c-1");

    // 19. Quick Note with template chip (+ Tarih) + snippet shortcut (;deneme)
    (host.querySelector('[data-testid="popup-quick-note-toggle"]') as HTMLButtonElement)?.click();
    await flushUi(20);
    (host.querySelector('[data-testid="popup-tpl-chip-{{tarih}}"]') as HTMLButtonElement)?.click();
    const snipInput = host.querySelector(
      '[data-testid="popup-quick-note-snippet"]',
    ) as HTMLInputElement;
    snipInput.value = "deneme";
    snipInput.dispatchEvent(new Event("input", { bubbles: true }));
    (host.querySelector('[data-testid="popup-quick-note-save"]') as HTMLButtonElement)?.click();
    await flushUi(60);
    expect(upsertedSnippets).toEqual([{ trigger: ";deneme", body: "{{tarih}}" }]);

    // 20. Fuzzy search typo tolerance ("blokul" matches "Çok Bloklu Kod")
    searchEl.value = "blokul";
    searchEl.dispatchEvent(new Event("input", { bubbles: true }));
    await flushUi(25);
    expect(host.textContent).toContain("Çok Bloklu Kod");
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await flushUi(20);

    // 21. Pano tab: expand clip -> Entity chip ("Link") & Transform chip ("BÜYÜK") paste cleanly
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", bubbles: true }));
    await flushUi(20);
    const expandClipBtn = host.querySelector(
      '.p-item .p-clip-actions button[aria-expanded="false"]',
    ) as HTMLButtonElement;
    expandClipBtn?.click();
    await flushUi(20);
    (host.querySelector('[data-testid="popup-entity-chip-url"]') as HTMLButtonElement)?.click();
    await flushUi(25);
    expect(pastedTexts).toContain("https://ornek.com/pay");
    (host.querySelector('[data-testid="popup-tx-chip-upper"]') as HTMLButtonElement)?.click();
    await flushUi(25);
    expect(pastedTexts).toContain("FATURA HTTPS://ORNEK.COM/PAY MAİL: DESTEK@ORNEK.COM");

    // 22. Context menu "Paste Once & Trash" + Ctrl+Enter in template prompt
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", bubbles: true }));
    await flushUi(20);
    const firstNoteMain = host.querySelector(".p-note-card .p-item-main") as HTMLButtonElement;
    firstNoteMain?.dispatchEvent(
      new MouseEvent("contextmenu", { bubbles: true, clientX: 50, clientY: 50 }),
    );
    await flushUi(20);
    (host.querySelector('[data-testid="popup-ctx-note-burn"]') as HTMLButtonElement)?.click();
    await flushUi(30);
    expect(trashedNoteIds).toContain("n-work-1");
  });
});
