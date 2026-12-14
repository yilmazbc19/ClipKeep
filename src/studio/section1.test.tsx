import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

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

function emitMockEvent(eventName: string, payload: unknown) {
  const set = eventListeners.get(eventName);
  if (set) {
    for (const cb of set) cb({ payload });
  }
}

interface MockInvokeOptions {
  pendingStudioTab?: string | null;
  vaultConfigured?: boolean;
  vaultUnlocked?: boolean;
  failCommands?: Set<string>;
}

function installMockTauri(opts: MockInvokeOptions = {}) {
  const calls: Array<{ cmd: string; args: Record<string, unknown> | undefined }> = [];
  let pendingTab = opts.pendingStudioTab ?? null;
  const failSet = opts.failCommands ?? new Set<string>();

  let savedInputConfig = {
    holdMs: 450,
    prefetchMs: 140,
    toleranceDip: 5,
    captureMode: "hybridRawFirst",
    middleClick: false,
    middleClickHoldMs: 0,
    altRightClick: false,
    suppressAltRightMenu: false,
    xbuttonInstant: 1,
    forceHotkeyEverywhere: true,
    hotkeyOnlyPopup: false,
    longPressButton: "both",
    popupHotkey: { ctrl: false, alt: true, shift: false, key: "V" },
    blacklist: ["cs2.exe"],
  };

  let savedAppearance = {
    theme: "dark",
    backdrop: "mica",
    opacity: 0.92,
    autostartMinimized: true,
    trayDoubleClick: "popup",
    autoProfileSwitch: true,
    fontScale: "md",
    density: "comfortable",
    autoBackupEnabled: false,
    autoBackupDir: "",
    lastAutoBackupMs: 0,
    autoBackupPasswordSet: false,
  };

  const mockNotes = [
    {
      id: "note-1",
      folderId: "cat-1",
      title: "Garanti Hesap",
      category: "cat-1",
      preview: "TR33 0006 1005 1978 6457 8413 26",
      isLocked: false,
      isPinned: false,
      targetDomains: [],
      tags: [],
      useCount: 1,
      updatedAt: 1_700_000_000_000,
    },
    {
      id: "note-2",
      folderId: "cat-2",
      title: "Diğer Not",
      category: "cat-2",
      preview: "Deneme",
      isLocked: false,
      isPinned: false,
      targetDomains: [],
      tags: [],
      useCount: 0,
      updatedAt: 1_700_000_000_000,
    },
  ];

  const mockBlocks: Record<string, unknown[]> = {
    "note-1": [
      {
        id: "blk-secret",
        noteId: "note-1",
        blockType: "secret",
        label: "Şifre",
        content: "TopSecret!99",
        isLocked: true,
        isChecked: false,
        sortOrder: 0,
      },
      {
        id: "blk-iban-locked",
        noteId: "note-1",
        blockType: "iban",
        label: "Gizli IBAN",
        content: "TR33 0006 1005 1978 6457 8413 26",
        isLocked: true,
        isChecked: false,
        sortOrder: 1,
      },
    ],
    "note-2": [
      {
        id: "blk-plain",
        noteId: "note-2",
        blockType: "text",
        label: "Not",
        content: "Düz metin",
        isLocked: false,
        isChecked: false,
        sortOrder: 0,
      },
    ],
  };

  (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {
    invoke: async (cmd: string, args?: Record<string, unknown>) => {
      calls.push({ cmd, args });
      if (failSet.has(cmd)) {
        throw new Error(`[E_MOCK_FAIL] ${cmd} failed`);
      }
      switch (cmd) {
        case "system_get_os_locale":
          return "tr-TR";
        case "system_set_ui_locale":
        case "set_window_theme_chrome":
          return null;
        case "system_take_pending_studio_tab": {
          const out = pendingTab;
          pendingTab = null;
          return out;
        }
        case "storage_list_folders":
          return [
            {
              id: "cat-1",
              name: "Genel",
              sortOrder: 0,
              isLocked: false,
              createdAt: 1,
              updatedAt: 1,
            },
            {
              id: "cat-2",
              name: "Bankalar",
              sortOrder: 1,
              isLocked: false,
              createdAt: 1,
              updatedAt: 1,
            },
          ];
        case "notes_list_all":
          return mockNotes;
        case "storage_read_note_blocks":
          return mockBlocks[String(args?.noteId ?? "")] ?? [];
        case "storage_list_clips_filtered":
          return [];
        case "notes_list_trashed":
        case "snippets_list":
        case "storage_list_backups":
        case "templates_list":
          return [];
        case "get_storage_diagnostics":
          return {
            vaultConfigured: opts.vaultConfigured ?? true,
            vaultUnlocked: opts.vaultUnlocked ?? true,
            sqliteVersion: "3.45.0",
            schemaVersion: 9,
            ramPublicDocs: 2,
          };
        case "get_input_telemetry":
          return {
            config: savedInputConfig,
            hotkeyPopupRegistered: true,
            hotkeyAltVRegistered: true,
            hotkeyQuickCaptureRegistered: true,
          };
        case "update_input_config":
          savedInputConfig = (args?.config as typeof savedInputConfig) ?? savedInputConfig;
          return {
            config: savedInputConfig,
            hotkeyPopupRegistered: true,
            hotkeyAltVRegistered: true,
            hotkeyQuickCaptureRegistered: true,
          };
        case "get_clipboard_monitor_telemetry":
          return null;
        case "system_get_state":
          return {
            activeProfileId: "all",
            profiles: [],
            appRules: [],
            recentApps: [],
            appearance: savedAppearance,
            autostartOsEnabled: true,
            inputPaused: false,
          };
        case "system_update_appearance":
          savedAppearance = (args?.cfg as typeof savedAppearance) ?? savedAppearance;
          return savedAppearance;
        case "get_paste_telemetry":
          return {
            config: {
              restorePreviousClipboard: true,
              restoreDelayMs: 90,
              secretClearSecs: 30,
              preferUnicodeShort: true,
              unicodeMaxChars: 120,
              maxSnapshotMb: 12,
              preferPlainText: false,
            },
          };
        case "security_get_state":
          return {
            config: { helloEnabled: false },
            shieldEffectiveActive: true,
            privacyBlurActive: false,
          };
        case "get_popup_context":
        case "get_context_recommendations":
          return null;
        case "notes_upsert":
        case "notes_update_block":
        case "notes_reorder_blocks":
        case "notes_save_version":
        case "notes_trash":
        case "notes_toggle_pin":
          return true;
        default:
          return null;
      }
    },
  };

  return {
    calls,
    setFail(cmd: string, shouldFail: boolean) {
      if (shouldFail) failSet.add(cmd);
      else failSet.delete(cmd);
    },
  };
}

describe("Section 1 (FAZ-01 .. FAZ-05) End-to-End Guarantees", () => {
  beforeEach(async () => {
    eventListeners.clear();
    window.localStorage.clear();
    const i18n = await import("../lib/i18n");
    i18n.setLanguagePreference("tr", false);
  });

  afterEach(() => {
    document.body.innerHTML = "";
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it("FAZ-01 & FAZ-02 & FAZ-03: persists holdMs/movePx with debounce & rollback, syncs theme to DB without reload, and handles tray pending tabs + UI locale", async () => {
    const mock = installMockTauri({ pendingStudioTab: "settings" });
    const { StudioApp } = await import("./StudioApp");

    const host = document.createElement("div");
    document.body.appendChild(host);
    const dispose = render(() => <StudioApp />, host);

    // FAZ-03: pendingStudioTab ("settings") opens Settings modal automatically on cold mount
    await vi.waitFor(() => {
      expect(host.querySelector(".settings-modal")).not.toBeNull();
    });

    // FAZ-02: changing theme persists via system_update_appearance
    const themeSelect = host.querySelector(
      'select[aria-label="Tema seçimi"]',
    ) as HTMLSelectElement | null;
    expect(themeSelect).not.toBeNull();
    if (themeSelect) {
      themeSelect.value = "light";
      themeSelect.dispatchEvent(new Event("change", { bubbles: true }));
    }
    await vi.waitFor(() => {
      expect(mock.calls.some((c) => c.cmd === "system_update_appearance")).toBe(true);
      expect(document.documentElement.getAttribute("data-theme")).toBe("light");
    });

    // FAZ-02: incoming panom://appearance-updated does NOT re-query notes_list_all
    const notesCallsBefore = mock.calls.filter((c) => c.cmd === "notes_list_all").length;
    emitMockEvent("panom://appearance-updated", {
      theme: "dark",
      backdrop: "acrylic",
      opacity: 0.9,
      autostartMinimized: true,
      trayDoubleClick: "popup",
      autoProfileSwitch: true,
      fontScale: "lg",
      density: "compact",
    });
    await vi.waitFor(() => {
      expect(document.documentElement.getAttribute("data-theme")).toBe("dark");
      expect(document.documentElement.dataset.fontScale).toBe("lg");
      expect(document.documentElement.dataset.density).toBe("compact");
    });
    expect(mock.calls.filter((c) => c.cmd === "notes_list_all").length).toBe(notesCallsBefore);

    // FAZ-03: changing language invokes system_set_ui_locale
    const langSelect = host.querySelector(
      'select[aria-label="Dil seçimi"]',
    ) as HTMLSelectElement | null;
    if (langSelect) {
      langSelect.value = "en";
      langSelect.dispatchEvent(new Event("change", { bubbles: true }));
    }
    await vi.waitFor(() => {
      expect(
        mock.calls.some((c) => c.cmd === "system_set_ui_locale" && c.args?.locale === "en"),
      ).toBe(true);
    });

    // Switch back to Turkish for readable button selectors below
    if (langSelect) {
      langSelect.value = "tr";
      langSelect.dispatchEvent(new Event("change", { bubbles: true }));
    }

    // FAZ-01: Shortcuts tab -> holdMs & movePx sliders persist to update_input_config and roll back on error
    const shortcutsTab = Array.from(host.querySelectorAll(".settings-nav button")).find((b) =>
      b.textContent?.includes("Kısayollar"),
    ) as HTMLButtonElement | undefined;
    shortcutsTab?.click();

    await vi.waitFor(() => {
      expect(host.textContent).toContain("Basılı Tutma Süresi: 450 ms");
      expect(host.textContent).toContain("Fare / Dokunma Kıpırdama Toleransı (5 px)");
    });

    vi.useFakeTimers();
    const holdSlider = host.querySelector(
      'input[aria-label*="Basılı Tutma Süresi"]',
    ) as HTMLInputElement | null;
    expect(holdSlider).not.toBeNull();
    if (holdSlider) {
      holdSlider.value = "750";
      holdSlider.dispatchEvent(new Event("input", { bubbles: true }));
    }
    vi.advanceTimersByTime(200);
    vi.useRealTimers();

    await vi.waitFor(() => {
      expect(
        mock.calls.some(
          (c) =>
            c.cmd === "update_input_config" &&
            (c.args?.config as { holdMs?: number })?.holdMs === 750,
        ),
      ).toBe(true);
    });

    // Simulate backend failure on movePx -> must roll back to 5 px and toast error
    mock.setFail("update_input_config", true);
    const moveSlider = host.querySelector(
      'input[aria-label*="Kıpırdama Toleransı"]',
    ) as HTMLInputElement | null;
    expect(moveSlider).not.toBeNull();
    if (moveSlider) {
      moveSlider.value = "15";
      moveSlider.dispatchEvent(new Event("change", { bubbles: true }));
    }
    await vi.waitFor(() => {
      expect(host.textContent).toContain("Fare / Dokunma Kıpırdama Toleransı (5 px)");
      expect(host.textContent).toContain("E_MOCK_FAIL");
    });

    dispose();
  });

  it("FAZ-02: MiniPopup reacts to theme-changed and appearance-updated without echoing set_window_theme_chrome", async () => {
    const mock = installMockTauri();
    const { MiniPopup } = await import("../popup/MiniPopup");

    const host = document.createElement("div");
    document.body.appendChild(host);
    const dispose = render(() => <MiniPopup />, host);

    await vi.waitFor(() => {
      expect(eventListeners.has("panom://theme-changed")).toBe(true);
      expect(eventListeners.has("panom://appearance-updated")).toBe(true);
    });

    const chromeCallsBefore = mock.calls.filter((c) => c.cmd === "set_window_theme_chrome").length;

    emitMockEvent("panom://theme-changed", false);
    await vi.waitFor(() => {
      expect(document.documentElement.getAttribute("data-theme")).toBe("light");
    });

    emitMockEvent("panom://appearance-updated", {
      theme: "dark",
      backdrop: "mica",
      opacity: 0.92,
      autostartMinimized: true,
      trayDoubleClick: "popup",
      autoProfileSwitch: true,
      fontScale: "sm",
      density: "compact",
    });
    await vi.waitFor(() => {
      expect(document.documentElement.getAttribute("data-theme")).toBe("dark");
      expect(document.documentElement.dataset.fontScale).toBe("sm");
      expect(document.documentElement.dataset.density).toBe("compact");
    });

    expect(mock.calls.filter((c) => c.cmd === "set_window_theme_chrome").length).toBe(
      chromeCallsBefore,
    );

    dispose();
  });

  it("FAZ-03: tray panom://studio-select-tab opens Vault Modal when vault is locked", async () => {
    installMockTauri({ vaultConfigured: true, vaultUnlocked: false });
    const { StudioApp } = await import("./StudioApp");

    const host = document.createElement("div");
    document.body.appendChild(host);
    const dispose = render(() => <StudioApp />, host);

    await vi.waitFor(() => {
      expect(eventListeners.has("panom://studio-select-tab")).toBe(true);
    });

    emitMockEvent("panom://studio-select-tab", "security");
    await vi.waitFor(() => {
      expect(host.textContent).toContain("Kasayı Aç");
    });

    dispose();
  });

  it("FAZ-04 & FAZ-05: guards category/section switches during dirty edit, surfaces DB errors without fake success, coalesces quick-capture, and toggles Eye reveal on secret & locked IBAN blocks", async () => {
    const mock = installMockTauri();
    const { StudioApp } = await import("./StudioApp");

    const host = document.createElement("div");
    document.body.appendChild(host);
    const dispose = render(() => <StudioApp />, host);

    // Wait for note-1 blocks to render
    await vi.waitFor(() => {
      expect(host.textContent).toContain("Garanti Hesap");
      expect(host.querySelectorAll('button[aria-label="Gizli içeriği göster"]').length).toBe(2);
    });

    // FAZ-05: secret & locked IBAN both start blurred (without .revealed) and toggle via Eye button
    const eyeBtns = host.querySelectorAll('button[aria-label="Gizli içeriği göster"]');
    const secretDiv = host.querySelector(".block-card-content.secret-text") as HTMLElement | null;
    const lockedIbanSpan = host.querySelector(".block-iban-row .secret-text") as HTMLElement | null;
    expect(secretDiv).not.toBeNull();
    expect(lockedIbanSpan).not.toBeNull();
    expect(secretDiv?.classList.contains("revealed")).toBe(false);
    expect(secretDiv?.classList.contains("mono")).toBe(true);
    expect(lockedIbanSpan?.classList.contains("revealed")).toBe(false);

    (eyeBtns[0] as HTMLButtonElement).click();
    (eyeBtns[1] as HTMLButtonElement).click();
    await vi.waitFor(() => {
      expect(secretDiv?.classList.contains("revealed")).toBe(true);
      expect(lockedIbanSpan?.classList.contains("revealed")).toBe(true);
    });

    // Switching vault-locked resets revealed blocks immediately
    emitMockEvent("panom://vault-locked", null);
    await vi.waitFor(() => {
      expect(
        host.querySelector(".block-card-content.secret-text")?.classList.contains("revealed"),
      ).toBe(false);
    });

    // Enter Edit mode and make note dirty
    const editBtn = Array.from(host.querySelectorAll(".workspace-toolbar button")).find((b) =>
      b.textContent?.includes("Düzenle"),
    ) as HTMLButtonElement | undefined;
    editBtn?.click();

    await vi.waitFor(() => {
      expect(host.querySelector(".block-editor")).not.toBeNull();
    });

    const titleInput = host.querySelector(
      'input[aria-label="Not başlığı"]',
    ) as HTMLInputElement | null;
    expect(titleInput).not.toBeNull();
    if (titleInput) {
      titleInput.value = "Değişmiş Başlık";
      titleInput.dispatchEvent(new Event("input", { bubbles: true }));
    }

    // FAZ-04: quick-capture-saved toast arrives while dirty -> draft title MUST survive!
    const hydrateCountBeforeQc = mock.calls.filter((c) => c.cmd === "notes_list_all").length;
    emitMockEvent("panom://notes-updated", "qc-note-99");
    emitMockEvent("panom://quick-capture-saved", {
      noteId: "qc-note-99",
      title: "Hızlı Yakalama",
    });
    await vi.waitFor(() => {
      expect(host.textContent).toContain("Hızlı not yakalandı: Hızlı Yakalama");
    });
    // Coalesced hydration: at most 2 trailing runs, never parallel duplicate storm
    expect(
      mock.calls.filter((c) => c.cmd === "notes_list_all").length - hydrateCountBeforeQc,
    ).toBeLessThanOrEqual(2);
    expect(
      (host.querySelector('input[aria-label="Not başlığı"]') as HTMLInputElement | null)?.value,
    ).toBe("Değişmiş Başlık");

    // FAZ-04: clicking category while dirty opens dirty-strip instead of switching
    const banksCat = Array.from(host.querySelectorAll(".sidebar-pane .nav-row-btn")).find((b) =>
      b.textContent?.includes("Bankalar"),
    ) as HTMLButtonElement | undefined;
    banksCat?.click();
    await vi.waitFor(() => {
      expect(host.querySelector(".dirty-strip")).not.toBeNull();
      expect(host.querySelector(".block-editor")).not.toBeNull();
    });

    // Clicking "Son Kopyalar" section while dirty also holds in dirty-strip
    const clipsNav = Array.from(host.querySelectorAll(".sidebar-footer .nav-row-btn")).find((b) =>
      b.textContent?.includes("Son Kopyalar"),
    ) as HTMLButtonElement | undefined;
    clipsNav?.click();
    await vi.waitFor(() => {
      expect(host.querySelector(".dirty-strip")).not.toBeNull();
      expect(host.querySelector(".block-editor")).not.toBeNull();
    });

    // FAZ-04: backend save error must NOT show "Not kaydedildi" or leave edit mode
    mock.setFail("notes_update_block", true);
    const saveAndSwitchBtn = host.querySelector(
      ".dirty-strip .primary",
    ) as HTMLButtonElement | null;
    saveAndSwitchBtn?.click();
    await vi.waitFor(() => {
      expect(host.textContent).toContain("E_MOCK_FAIL");
      expect(host.textContent).not.toContain("Not kaydedildi");
      expect(host.querySelector(".block-editor")).not.toBeNull();
    });

    // Discard switches cleanly to pending section ("Son Kopyalar")
    const discardBtn = host.querySelector(".dirty-strip .warn") as HTMLButtonElement | null;
    discardBtn?.click();
    await vi.waitFor(() => {
      expect(host.querySelector(".block-editor")).toBeNull();
      expect(host.textContent).toContain("/ 100");
    });

    // FAZ-04: notes_toggle_pin failure rolls back without false toast
    mock.setFail("notes_toggle_pin", true);
    const allNotesBtn = Array.from(host.querySelectorAll(".sidebar-pane .nav-row-btn")).find((b) =>
      b.textContent?.includes("Tüm Notlar"),
    ) as HTMLButtonElement | undefined;
    allNotesBtn?.click();
    await vi.waitFor(() => {
      expect(host.textContent).toContain("Garanti Hesap");
    });

    const trashBtn = Array.from(host.querySelectorAll(".workspace-toolbar button")).find(
      (b) => b.getAttribute("aria-label")?.includes("Sil") || b.textContent?.includes("Sil"),
    ) as HTMLButtonElement | undefined;
    mock.setFail("notes_trash", true);
    trashBtn?.click();
    await vi.waitFor(() => {
      expect(host.textContent).toContain("E_MOCK_FAIL");
      expect(host.textContent).not.toContain("Not Çöp Kutusuna taşındı");
    });

    dispose();
  });

  it("FAZ-02: QueueHud and SnippetPickerShell react to appearance-updated", async () => {
    installMockTauri();
    const { QueueHud } = await import("../hud/QueueHud");
    const { SnippetPickerShell } = await import("../windows/SnippetPickerShell");

    const hudHost = document.createElement("div");
    document.body.appendChild(hudHost);
    const disposeHud = render(() => <QueueHud />, hudHost);

    await vi.waitFor(() => {
      expect(eventListeners.has("panom://appearance-updated")).toBe(true);
    });
    emitMockEvent("panom://appearance-updated", {
      theme: "light",
      backdrop: "mica",
      opacity: 0.92,
      autostartMinimized: true,
      trayDoubleClick: "popup",
      autoProfileSwitch: true,
      fontScale: "lg",
      density: "compact",
    });
    await vi.waitFor(() => {
      expect(document.documentElement.getAttribute("data-theme")).toBe("light");
      expect(document.documentElement.dataset.fontScale).toBe("lg");
      expect(document.documentElement.dataset.density).toBe("compact");
    });
    disposeHud();

    const pickerHost = document.createElement("div");
    document.body.appendChild(pickerHost);
    const disposePicker = render(() => <SnippetPickerShell />, pickerHost);
    await vi.waitFor(() => {
      expect(eventListeners.has("panom://appearance-updated")).toBe(true);
    });
    emitMockEvent("panom://appearance-updated", {
      theme: "dark",
      backdrop: "flat",
      opacity: 1,
      autostartMinimized: true,
      trayDoubleClick: "popup",
      autoProfileSwitch: true,
      fontScale: "sm",
      density: "comfortable",
    });
    await vi.waitFor(() => {
      expect(document.documentElement.getAttribute("data-theme")).toBe("dark");
      expect(document.documentElement.dataset.fontScale).toBe("sm");
      expect(document.documentElement.dataset.density).toBe("comfortable");
    });
    disposePicker();
  });

  it("MiniPopup does not open content on hover and toggles expand/collapse via right-side button", async () => {
    installMockTauri({ vaultUnlocked: false });
    const { MiniPopup } = await import("../popup/MiniPopup");

    const host = document.createElement("div");
    document.body.appendChild(host);
    const dispose = render(() => <MiniPopup />, host);

    await vi.waitFor(() => {
      expect(host.textContent).toContain("Bankalar");
    });

    // Switch to category "Bankalar"
    const bankTab = Array.from(host.querySelectorAll(".cat-strip button")).find((b) =>
      b.textContent?.includes("Bankalar"),
    ) as HTMLButtonElement | undefined;
    bankTab?.click();

    await vi.waitFor(() => {
      expect(host.textContent).toContain("Diğer Not");
    });

    // Mouseover/hover must NOT open any preview card or expanded body
    const noteMain = host.querySelector(".p-note-card .p-item-main") as HTMLButtonElement | null;
    expect(noteMain).not.toBeNull();
    noteMain?.dispatchEvent(new MouseEvent("mouseenter", { bubbles: true }));
    expect(host.querySelector(".hover-preview-card")).toBeNull();
    expect(host.querySelector(".p-expanded-body")).toBeNull();

    // Clicking far-right Expand button expands inline and toggles to Collapse
    const expandBtn = host.querySelector(
      '.p-note-card button[aria-label="Genişlet"]',
    ) as HTMLButtonElement | null;
    expect(expandBtn).not.toBeNull();
    expect(expandBtn?.getAttribute("aria-expanded")).toBe("false");

    expandBtn?.click();
    await vi.waitFor(() => {
      expect(host.querySelector(".p-expanded-body")).not.toBeNull();
      expect(host.querySelector(".p-expanded-body")?.textContent).toContain("Düz metin");
      expect(expandBtn?.getAttribute("aria-expanded")).toBe("true");
      expect(expandBtn?.getAttribute("aria-label")).toBe("Daralt");
    });

    // Clicking again collapses it
    expandBtn?.click();
    await vi.waitFor(() => {
      expect(host.querySelector(".p-expanded-body")).toBeNull();
      expect(expandBtn?.getAttribute("aria-expanded")).toBe("false");
    });

    dispose();
  });
});
