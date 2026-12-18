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
  let savedCustomSizes: Array<{ width: number; height: number }> = [];
  let resizedPresets: string[] = [];
  let pinnedPosCalls: Array<{ pinned: boolean }> = [];
  let updatedFontScales: string[] = [];
  let pasteModeCalls: Array<{ alwaysPlain: boolean | null; serialPaste: boolean | null }> = [];
  let mockAlwaysPlain = false;
  let mockSerialPaste = false;
  let appendedBlocks: Array<{ noteId: string; content: string }> = [];
  let pastedPlainFlags: boolean[] = [];
  let quickSlotCalls: Array<{ slot: number; noteId: string | null }> = [];
  let moveCalls: Array<{ dx: number; dy: number }> = [];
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
    savedCustomSizes = [];
    resizedPresets = [];
    pinnedPosCalls = [];
    updatedFontScales = [];
    pasteModeCalls = [];
    mockAlwaysPlain = false;
    mockSerialPaste = false;
    appendedBlocks = [];
    pastedPlainFlags = [];
    quickSlotCalls = [];
    moveCalls = [];
    copiedTexts = [];
    deletedBatchIds = [];
    upsertedSnippets = [];
    focusCalls = [];
    createdNotesFromClips = [];
    pinnedNoteCalls = [];

    host = document.createElement("div");
    document.body.appendChild(host);

    const folders = [
      { id: "work", name: "İş", isLocked: false, sortOrder: 0, color: "blue", parentId: null },
      {
        id: "sub-cust",
        name: "Müşteriler",
        isLocked: false,
        sortOrder: 1,
        color: "blue",
        parentId: "work",
      },
      {
        id: "sub-vip",
        name: "VIP",
        isLocked: false,
        sortOrder: 2,
        color: "blue",
        parentId: "sub-cust",
      },
      { id: "dev", name: "Kod", isLocked: false, sortOrder: 3, color: "green", parentId: null },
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
          const inp =
            (args.input as
              | { text?: string; suffix?: string; plainTextOnly?: boolean }
              | undefined) ?? args;
          if (
            String(inp.text ?? "").includes("{{girdi:") &&
            !args.templateInputs &&
            !(inp as { templateInputs?: unknown }).templateInputs
          ) {
            throw new Error("TEMPLATE_PROMPTS_REQUIRED:Ad");
          }
          pastedTexts.push(String(inp.text ?? ""));
          pastedSuffixes.push(String(inp.suffix ?? "none"));
          pastedPlainFlags.push(Boolean(inp.plainTextOnly));
          return { success: true, message: "ok", uipiManualCopy: false };
        }
        if (cmd === "notes_trash") {
          trashedNoteIds.push(String(args.id ?? ""));
          return null;
        }
        if (cmd === "preview_popup_custom_size") return null;
        if (cmd === "preview_popup_move") {
          moveCalls.push({ dx: Number(args.dx ?? 0), dy: Number(args.dy ?? 0) });
          return null;
        }
        if (cmd === "resize_popup_window") {
          resizedPresets.push(String(args.size ?? "md"));
          return {
            theme: "dark",
            backdrop: "mica",
            opacity: 92,
            autostartMinimized: true,
            trayDoubleClick: "popup",
            autoProfileSwitch: true,
            popupSize: String(args.size ?? "md"),
            popupCustomWidth: null,
            popupCustomHeight: null,
          };
        }
        if (cmd === "save_popup_pinned_position") {
          const pinned = Boolean(args.pinned);
          pinnedPosCalls.push({ pinned });
          return {
            theme: "dark",
            backdrop: "mica",
            opacity: 92,
            autostartMinimized: true,
            trayDoubleClick: "popup",
            autoProfileSwitch: true,
            popupSize: "md",
            popupPinnedPosition: pinned,
            popupCustomX: 120,
            popupCustomY: 80,
          };
        }
        if (cmd === "system_update_appearance") {
          const cfg = (args.cfg as { fontScale?: string } | undefined) ?? {};
          if (cfg.fontScale) updatedFontScales.push(cfg.fontScale);
          return {
            theme: "dark",
            backdrop: "mica",
            opacity: 92,
            autostartMinimized: true,
            trayDoubleClick: "popup",
            autoProfileSwitch: true,
            popupSize: "md",
            fontScale: cfg.fontScale ?? "md",
          };
        }
        if (cmd === "save_popup_custom_size") {
          const w = Number(args.width ?? 384);
          const h = Number(args.height ?? 490);
          savedCustomSizes.push({ width: w, height: h });
          return {
            theme: "dark",
            backdrop: "mica",
            opacity: 0.92,
            autostartMinimized: true,
            trayDoubleClick: "popup",
            autoProfileSwitch: true,
            popupSize: "md",
            popupCustomWidth: w,
            popupCustomHeight: h,
          };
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
        if (cmd === "save_popup_paste_modes") {
          const ap = args.alwaysPlain === null ? null : Boolean(args.alwaysPlain);
          const sp = args.serialPaste === null ? null : Boolean(args.serialPaste);
          if (ap !== null) mockAlwaysPlain = ap;
          if (sp !== null) mockSerialPaste = sp;
          pasteModeCalls.push({ alwaysPlain: ap, serialPaste: sp });
          return {
            theme: "dark",
            backdrop: "mica",
            opacity: 92,
            autostartMinimized: true,
            trayDoubleClick: "popup",
            autoProfileSwitch: true,
            popupSize: "md",
            popupAlwaysPlainPaste: mockAlwaysPlain,
            popupSerialPaste: mockSerialPaste,
          };
        }
        if (cmd === "save_popup_quick_slot_note") {
          const slot = Number(args.slot ?? 0);
          const noteId = args.noteId ? String(args.noteId) : null;
          quickSlotCalls.push({ slot, noteId });
          return {
            theme: "dark",
            backdrop: "mica",
            opacity: 92,
            autostartMinimized: true,
            trayDoubleClick: "popup",
            autoProfileSwitch: true,
            popupSize: "md",
            popupQuickSlotNoteIds: [slot === 0 ? noteId : null, null, null],
          };
        }
        if (cmd === "notes_upsert") return "n-upserted";
        if (cmd === "storage_create_note_block") {
          appendedBlocks.push({
            noteId: String(args.noteId ?? ""),
            content: String(args.content ?? ""),
          });
          return "b-appended";
        }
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

    // 23. Bottom resize grip drag shows live size HUD and persists custom dimensions
    const grip = host.querySelector('[data-testid="popup-resize-bottom"]') as HTMLDivElement;
    expect(grip).not.toBeNull();
    const downEv = new MouseEvent("pointerdown", { bubbles: true });
    Object.defineProperty(downEv, "screenX", { value: 100 });
    Object.defineProperty(downEv, "screenY", { value: 200 });
    grip.dispatchEvent(downEv);
    const moveEv = new MouseEvent("pointermove", { bubbles: true });
    Object.defineProperty(moveEv, "screenX", { value: 100 });
    Object.defineProperty(moveEv, "screenY", { value: 280 });
    window.dispatchEvent(moveEv);
    await flushUi(15);
    expect(host.querySelector('[data-testid="popup-resize-hud"]')?.textContent).toContain("×");
    window.dispatchEvent(new MouseEvent("pointerup", { bubbles: true }));
    await flushUi(30);
    expect(host.querySelector('[data-testid="popup-resize-hud"]')).toBeNull();
    expect(savedCustomSizes.length).toBe(1);
    expect(savedCustomSizes[0].height).toBeGreaterThan(400);

    // 24. Double-clicking resize grip resets to "md" preset
    grip.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    await flushUi(25);
    expect(resizedPresets).toContain("md");

    // 25. Ctrl+ArrowDown adjusts height with live HUD and persists
    window.dispatchEvent(
      new KeyboardEvent("keydown", { key: "ArrowDown", ctrlKey: true, bubbles: true }),
    );
    await flushUi(25);
    expect(host.querySelector('[data-testid="popup-resize-hud"]')?.textContent).toContain("×");
    await flushUi(260);
    expect(savedCustomSizes.length).toBeGreaterThanOrEqual(2);

    // 26. Pin window position button toggles state and persists
    const pinPosBtn = host.querySelector('[data-testid="popup-pin-pos-btn"]') as HTMLButtonElement;
    expect(pinPosBtn).not.toBeNull();
    pinPosBtn.click();
    await flushUi(25);
    expect(pinnedPosCalls).toEqual([{ pinned: true }]);
    expect(pinPosBtn.getAttribute("aria-pressed")).toBe("true");

    // 27. Ctrl+Wheel cycles font scale
    const popupBox = host.querySelector(".mini-popup") as HTMLDivElement;
    popupBox.dispatchEvent(
      new WheelEvent("wheel", { deltaY: -100, ctrlKey: true, bubbles: true, cancelable: true }),
    );
    await flushUi(25);
    expect(updatedFontScales).toContain("lg");

    // 28. Hovering multi-line note opens hover preview balloon
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    await flushUi(25);
    const devCard = host.querySelector('[data-note-id="n-dev-1"]') as HTMLElement;
    expect(devCard).not.toBeNull();
    devCard.dispatchEvent(new MouseEvent("mouseenter", { bubbles: true }));
    await flushUi(460);
    expect(host.querySelector('[data-testid="popup-purpose-dock"]')).toBeNull();
    await flushUi(600);
    expect(host.querySelector('[data-testid="popup-purpose-dock"]')?.textContent).toContain(
      "Komut 1",
    );
    expect(host.querySelector('[data-testid="popup-purpose-dock"]')?.textContent).not.toContain(
      "git status",
    );
    devCard.dispatchEvent(new MouseEvent("mouseleave", { bubbles: true }));
    await flushUi(15);
    expect(host.querySelector('[data-testid="popup-purpose-dock"]')).toBeNull();

    // 29. Always Plain Paste & Serial Paste toggles persist and affect paste behavior
    const plainBtn = host.querySelector(
      '[data-testid="popup-plain-paste-btn"]',
    ) as HTMLButtonElement;
    const serialBtn = host.querySelector(
      '[data-testid="popup-serial-paste-btn"]',
    ) as HTMLButtonElement;
    expect(plainBtn).not.toBeNull();
    expect(serialBtn).not.toBeNull();
    plainBtn.click();
    await flushUi(20);
    serialBtn.click();
    await flushUi(20);
    expect(pasteModeCalls.length).toBe(2);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft", bubbles: true }));
    await flushUi(25);
    const prevPlainLen = pastedPlainFlags.length;
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await flushUi(25);
    expect(pastedPlainFlags.slice(prevPlainLen)).toContain(true);

    // 30. Clip context menu -> Append to Existing Note
    (host.querySelector('[data-testid="popup-pano-btn"]') as HTMLButtonElement)?.click();
    await flushUi(25);
    const clipMain = host.querySelector(".p-item .p-item-main") as HTMLButtonElement;
    clipMain?.dispatchEvent(
      new MouseEvent("contextmenu", { bubbles: true, clientX: 40, clientY: 40 }),
    );
    await flushUi(20);
    (
      host.querySelector('[data-testid="popup-ctx-clip-append-note"]') as HTMLButtonElement
    )?.click();
    await flushUi(25);
    const modal = host.querySelector('[data-testid="popup-append-note-modal"]');
    expect(modal).not.toBeNull();
    (
      host.querySelector('[data-testid="popup-append-target-n-work-2"]') as HTMLButtonElement
    )?.click();
    await flushUi(30);
    expect(appendedBlocks.some((b) => b.noteId === "n-work-2")).toBe(true);

    // 31. Mode status bar is visible when Always Plain / Serial Paste are ON
    const statusBar = host.querySelector('[data-testid="popup-mode-status-bar"]');
    expect(statusBar?.textContent).toContain("Düz Metin");
    expect(statusBar?.textContent).toContain("Seri Mod");

    // 32. Calculator pill evaluates search math expression and pastes result
    searchEl.value = "1450*1.2";
    searchEl.dispatchEvent(new Event("input", { bubbles: true }));
    await flushUi(25);
    expect(host.querySelector('[data-testid="popup-calc-pill"]')?.textContent).toContain("1740");
    (host.querySelector('[data-testid="popup-calc-paste-btn"]') as HTMLButtonElement)?.click();
    await flushUi(25);
    expect(pastedTexts).toContain("1740");
    searchEl.value = "";
    searchEl.dispatchEvent(new Event("input", { bubbles: true }));
    await flushUi(20);

    // 33. Note context menu: Quick Slot 1 assignment + One-Time Edit & Paste
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", bubbles: true }));
    await flushUi(25);
    const workNoteMain = host.querySelector(
      '.p-note-card[data-note-id="n-work-2"] .p-item-main',
    ) as HTMLButtonElement;
    workNoteMain?.dispatchEvent(
      new MouseEvent("contextmenu", { bubbles: true, clientX: 50, clientY: 50 }),
    );
    await flushUi(20);
    (host.querySelector('[data-testid="popup-ctx-note-slot-0"]') as HTMLButtonElement)?.click();
    await flushUi(25);
    expect(quickSlotCalls).toEqual([{ slot: 0, noteId: "n-work-2" }]);

    workNoteMain?.dispatchEvent(
      new MouseEvent("contextmenu", { bubbles: true, clientX: 50, clientY: 50 }),
    );
    await flushUi(20);
    (host.querySelector('[data-testid="popup-ctx-note-edit-once"]') as HTMLButtonElement)?.click();
    await flushUi(25);
    const editInput = host.querySelector(
      '[data-testid="popup-one-time-edit-input"]',
    ) as HTMLTextAreaElement;
    expect(editInput).not.toBeNull();
    editInput.value = "Tek Seferlik Özel Metin";
    editInput.dispatchEvent(new Event("input", { bubbles: true }));
    (host.querySelector('[data-testid="popup-one-time-edit-paste"]') as HTMLButtonElement)?.click();
    await flushUi(25);
    expect(pastedTexts).toContain("Tek Seferlik Özel Metin");

    // 34. Top drag bar moves popup and automatically pins & saves position
    const dragBar = host.querySelector('[data-testid="popup-drag-bar"]') as HTMLDivElement;
    expect(dragBar).not.toBeNull();
    const dragDown = new MouseEvent("pointerdown", { bubbles: true, button: 0 });
    Object.defineProperty(dragDown, "screenX", { value: 200 });
    Object.defineProperty(dragDown, "screenY", { value: 100 });
    dragBar.dispatchEvent(dragDown);
    const dragMove = new MouseEvent("pointermove", { bubbles: true });
    Object.defineProperty(dragMove, "screenX", { value: 280 });
    Object.defineProperty(dragMove, "screenY", { value: 130 });
    window.dispatchEvent(dragMove);
    window.dispatchEvent(new MouseEvent("pointerup", { bubbles: true }));
    await flushUi(30);
    expect(moveCalls.length).toBeGreaterThanOrEqual(1);
    expect(pinnedPosCalls.some((c) => c.pinned === true)).toBe(true);

    // 35. Nested subcategories: sleek sub-rail, tree popover, dive-in, and Backspace up-navigation
    const subRailWrap = host.querySelector('[data-testid="popup-sub-rail-wrap"]');
    expect(subRailWrap).not.toBeNull();
    (
      host.querySelector('[data-testid="popup-subcat-chip-sub-cust"]') as HTMLButtonElement
    )?.click();
    await flushUi(25);
    expect(host.querySelector('[data-testid="popup-sub-back-btn"]')?.textContent).toContain("İş");
    (host.querySelector('[data-testid="popup-subcat-chip-sub-vip"]') as HTMLButtonElement)?.click();
    await flushUi(25);
    expect(host.querySelector('[data-testid="popup-sub-back-btn"]')?.textContent).toContain(
      "Müşteriler",
    );

    // Tree popover lists full nested hierarchy
    (host.querySelector('[data-testid="popup-subcat-tree-btn"]') as HTMLButtonElement)?.click();
    await flushUi(20);
    expect(host.querySelector('[data-testid="popup-subcat-tree-popover"]')).not.toBeNull();
    expect(host.querySelector('[data-testid="popup-tree-node-sub-vip"]')).not.toBeNull();
    (host.querySelector('[data-testid="popup-subcat-tree-btn"]') as HTMLButtonElement)?.click();
    await flushUi(20);

    // Backspace goes up one level from sub-vip to sub-cust
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Backspace", bubbles: true }));
    await flushUi(25);
    expect(host.querySelector('[data-testid="popup-sub-back-btn"]')?.textContent).toContain("İş");

    // Top-bar + Alt Kat. button opens inline subcategory creator even on root categories
    expect(host.querySelector('[data-testid="popup-top-subcat-btn"]')).not.toBeNull();
  });
});
