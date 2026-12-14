import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { clearFullClipCache } from "../lib/clipContentResolver";
import { setLanguagePreference, t } from "../lib/i18n";
import { MiniPopup } from "../popup/MiniPopup";
import { StudioApp } from "./StudioApp";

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

interface Section6MockOpts {
  clipCount?: number;
  maxHistoryItems?: number;
  failPasteUpdate?: boolean;
}

function makeMockClips(count: number) {
  return Array.from({ length: count }, (_, i) => {
    const preview = `Klip İçeriği #${i + 1}`;
    const len = Array.from(preview).length;
    return {
      id: `clip-${i + 1}`,
      contentType: "text",
      preview,
      charCount: len,
      byteSize: len,
      sourceApp: "notepad.exe",
      sourceTitle: `Klip #${i + 1}`,
      sensitivity: "normal",
      isPinned: i === 0,
      useCount: 0,
      createdAt: 10000 - i,
      lastUsedAt: 10000 - i,
      imageWidth: null,
      imageHeight: null,
      hasThumbnail: false,
      expiresAt: null,
      localOnly: false,
      hasOcrText: false,
      ocrPreview: null,
      ocrIsSecret: false,
      ocrEntities: [],
      isLocked: false,
      isContentTruncated: false,
    };
  });
}

function installSection6MockTauri(opts: Section6MockOpts = {}) {
  const calls: Array<{ cmd: string; args: Record<string, unknown> | undefined }> = [];
  const clips = makeMockClips(opts.clipCount ?? 12);

  let storageCfg = {
    maxHistoryItems: opts.maxHistoryItems ?? 100,
    maxDiskMb: 256,
    vaultAutoLockMins: 15,
  };

  let pasteCfg = {
    restorePreviousClipboard: true,
    restoreDelayMs: 90,
    secretClearSecs: 30,
    preferUnicodeShort: true,
    unicodeMaxChars: 120,
    maxSnapshotMb: 12,
    preferPlainText: false,
  };

  let monitorCfg = {
    enabled: true,
    debounceMs: 50,
    captureImages: true,
    captureFiles: true,
    maxTextKb: 2048,
    maxImageMb: 25,
    secretGuardPolicy: "maskedAutoWipe",
    secretWipeSecs: 30,
    ignoreIncognitoBrowsers: true,
    ignoredProcesses: ["keepassxc.exe", "bitwarden.exe"],
  };

  const inputCfg = {
    holdMs: 360,
    prefetchMs: 140,
    toleranceDip: 12,
    captureMode: "hybridRawFirst",
    middleClick: false,
    middleClickHoldMs: 0,
    altRightClick: false,
    suppressAltRightMenu: false,
    xbuttonInstant: 1,
    forceHotkeyEverywhere: true,
    longPressButton: "both",
    popupHotkey: { ctrl: false, alt: true, shift: false, key: "V" },
    ocrHotkeyEnabled: true,
    quickActionsHotkeyEnabled: true,
    privacyBlurHotkeyEnabled: true,
    panicLockHotkeyEnabled: true,
    queueNextHotkeyEnabled: true,
    quickCaptureHotkeyEnabled: true,
    blacklist: ["cs2.exe"],
  };

  const notes = [
    {
      id: "note-a",
      folderId: "fld-1",
      title: "Not Alfa",
      category: "fld-1",
      preview: "Birinci not içeriği",
      isPinned: false,
      isFavorite: false,
      isLocked: false,
      targetDomains: [],
      tags: [],
      useCount: 0,
      createdAt: 100,
      updatedAt: 100,
    },
    {
      id: "note-b",
      folderId: "fld-1",
      title: "Not Beta",
      category: "fld-1",
      preview: "İkinci not içeriği",
      isPinned: false,
      isFavorite: false,
      isLocked: false,
      targetDomains: [],
      tags: [],
      useCount: 0,
      createdAt: 101,
      updatedAt: 101,
    },
  ];

  const blocksByNote: Record<
    string,
    Array<{
      id: string;
      noteId: string;
      blockOrder: number;
      blockType: string;
      label: string | null;
      content: string;
      isLocked: boolean;
      isChecked: boolean | null;
      updatedAt: number;
    }>
  > = {
    "note-a": [
      {
        id: "blk-a1",
        noteId: "note-a",
        blockOrder: 0,
        blockType: "text",
        label: "İçerik",
        content: "Alfa Metin",
        isLocked: false,
        isChecked: null,
        updatedAt: 100,
      },
    ],
    "note-b": [
      {
        id: "blk-b1",
        noteId: "note-b",
        blockOrder: 0,
        blockType: "text",
        label: "İçerik",
        content: "Beta Metin",
        isLocked: false,
        isChecked: null,
        updatedAt: 101,
      },
    ],
  };

  const makeStorageDiag = () => ({
    sqliteVersion: "3.46.0",
    cipherSuite: "XChaCha20-Poly1305",
    strictDefensiveWal: true,
    schemaVersion: 12,
    dbBytes: 10485760,
    blobsBytes: 5242880,
    clipboardCount: clips.length,
    lockedBlocksCount: 0,
    ramPublicDocs: 2,
    ramVaultDocs: 0,
    localDekRamLocked: false,
    localDekProvider: "dpapi",
    vaultConfigured: false,
    vaultUnlocked: false,
    vaultAutoLockRemainingSecs: null,
    failedUnlockAttempts: 0,
    quickCheckOk: true,
    lastSearchUs: 12,
    config: storageCfg,
  });

  const makeInputTel = () => ({
    captureMode: inputCfg.captureMode,
    rawInputActive: true,
    hookActive: true,
    hookSuspendedForApp: false,
    hotkeyAltVRegistered: true,
    hotkeyPopupRegistered: true,
    hotkeyCtrlShiftSpaceRegistered: true,
    hotkeyOcrRegistered: true,
    hotkeyQuickActionsRegistered: true,
    quickActionsFeatureEnabled: true,
    hotkeyPrivacyBlurRegistered: true,
    hotkeyPanicLockRegistered: true,
    hotkeyQueueNextRegistered: true,
    hotkeyQuickCaptureRegistered: true,
    activeProviders: [],
    latency: {
      eventsAccepted: 0,
      idleMovesDropped: 0,
      ringOverflows: 0,
      hookReinstalls: 0,
      powerResumes: 0,
      lastNs: 0,
      avgNs: 0,
      maxNs: 0,
      p99UpperUs: 0,
      over1msCount: 0,
    },
    recentTriggers: [],
    prefetchCount: 0,
    config: inputCfg,
  });

  const makePasteTel = () => ({
    totalPastes: 0,
    unicodeDirectCount: 0,
    clipboardPasteCount: 0,
    uipiFallbackCount: 0,
    restoredCount: 0,
    secretWipeScheduledCount: 0,
    secretWipeCompletedCount: 0,
    pendingSecretWipeSecs: null,
    pendingSecretWipeUntilMs: null,
    lastLatencyUs: 0,
    recentPastes: [],
    sessionItems: [],
    config: pasteCfg,
  });

  const makeMonitorTel = () => ({
    active: true,
    paused: false,
    pauseRemainingSecs: null,
    capturedCount: clips.length,
    dedupedCount: 0,
    skippedPrivacyMarkerCount: 0,
    skippedProcessCount: 0,
    skippedOversizeCount: 0,
    secretMaskedCount: 0,
    secretZeroTraceCount: 0,
    imageCapturedCount: 0,
    filesCapturedCount: 0,
    droppedBusyCount: 0,
    lastCaptureUs: 0,
    lastCapturedType: null,
    lastSourceApp: null,
    config: monitorCfg,
  });

  const invoke = vi.fn(async (cmd: string, args?: Record<string, unknown>) => {
    calls.push({ cmd, args });
    switch (cmd) {
      case "storage_list_folders":
        return [
          {
            id: "fld-1",
            name: "Genel",
            sortOrder: 0,
            isLocked: false,
            createdAt: 1,
            updatedAt: 1,
          },
        ];
      case "notes_list_all":
        return notes;
      case "storage_read_note_blocks":
        return blocksByNote[String(args?.noteId ?? "")] ?? [];
      case "storage_list_clips_filtered": {
        const limit = typeof args?.limit === "number" ? args.limit : 100;
        const offset = typeof args?.offset === "number" ? args.offset : 0;
        return clips.slice(offset, offset + limit);
      }
      case "get_storage_diagnostics":
        return makeStorageDiag();
      case "update_storage_config":
        storageCfg = { ...storageCfg, ...(args?.config as typeof storageCfg) };
        return makeStorageDiag();
      case "get_clipboard_monitor_telemetry":
        return makeMonitorTel();
      case "update_clipboard_monitor_config":
        monitorCfg = { ...monitorCfg, ...(args?.config as typeof monitorCfg) };
        return makeMonitorTel();
      case "get_paste_telemetry":
        return makePasteTel();
      case "update_paste_config":
        if (opts.failPasteUpdate) {
          throw new Error("Simulated paste update failure");
        }
        pasteCfg = { ...pasteCfg, ...(args?.config as typeof pasteCfg) };
        return makePasteTel();
      case "get_input_telemetry":
        return makeInputTel();
      case "system_get_state":
        return {
          appearance: {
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
          },
          profiles: [],
          appRules: [],
          recentApps: [],
          activeProfileId: "all",
          autostartOsEnabled: true,
          resolvedDark: true,
        };
      case "security_get_state":
        return {
          vaultConfigured: false,
          vaultUnlocked: false,
          privacyBlurActive: false,
          shieldEffectiveActive: true,
          config: { helloEnabled: false },
        };
      case "get_popup_context":
        return {
          processName: "notepad.exe",
          windowTitle: "Adsız",
          activeDomain: "",
          searchFocusActive: false,
          isProtectedApp: false,
        };
      case "get_context_recommendations":
        return { recommendedNotes: [], recommendedClips: [] };
      case "transforms_get_quick_actions_session":
        return { active: false, text: "", detectedTypes: [] };
      case "totp_list_live":
      case "notes_list_trashed":
      case "snippets_list":
      case "storage_list_backups":
      case "templates_list":
        return [];
      case "queue_get_state":
        return { active: false, title: "", items: [], currentIdx: 0 };
      case "system_take_pending_studio_note":
      case "system_take_pending_studio_tab":
        return null;
      case "notes_upsert":
        return "note-created-from-popup";
      case "storage_create_note_block":
        return "blk-created";
      case "storage_get_clip_content": {
        const hit = clips.find((c) => c.id === String(args?.id ?? ""));
        return hit?.preview ?? "full clip content";
      }
      case "paste_item":
        return {
          success: true,
          method: "clipboardCtrlV",
          suffix: "none",
          charCount: 16,
          latencyUs: 500,
          restoreScheduled: true,
          secretWipeSecs: null,
        };
      case "paste_and_focus_back":
      case "hide_popup":
      case "notes_update_block":
      case "notes_save_version":
      case "system_set_ui_locale":
        return true;
      default:
        return null;
    }
  });

  Object.defineProperty(window, "__TAURI_INTERNALS__", {
    value: { invoke },
    configurable: true,
    writable: true,
  });

  return { calls, invoke };
}

async function flushUi(ms = 45) {
  await Promise.resolve();
  await new Promise((r) => setTimeout(r, ms));
}

describe("Section 6 FAZ-34..40 verification", () => {
  let host: HTMLDivElement;
  let dispose: (() => void) | null = null;

  beforeEach(() => {
    setLanguagePreference("tr");
    clearFullClipCache();
    eventListeners.clear();
    localStorage.clear();
    host = document.createElement("div");
    document.body.appendChild(host);
    Element.prototype.scrollIntoView = vi.fn();
  });

  afterEach(() => {
    dispose?.();
    dispose = null;
    host.remove();
    delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  });

  it("FAZ-34 + FAZ-37: MiniPopup renders 1..9 badges and handles Win32 quick-slot & nav-key events", async () => {
    const mock = installSection6MockTauri({ clipCount: 12 });
    dispose = render(() => <MiniPopup />, host);
    await flushUi(80);

    const panoTopBtn = host.querySelector('[data-testid="popup-pano-btn"]') as HTMLButtonElement;
    expect(panoTopBtn).toBeTruthy();
    panoTopBtn.click();
    await flushUi(25);

    const badges = host.querySelectorAll(".k-slot-badge");
    expect(badges.length).toBe(9);
    expect(badges[0]?.textContent?.trim()).toBe("1");
    expect(badges[8]?.textContent?.trim()).toBe("9");

    // Win32 hook emits panom://popup-quick-slot -> slot 1 + autoEnter
    emitMockEvent("panom://popup-quick-slot", {
      slotIndex: 1,
      plainTextOnly: false,
      withEnter: true,
    });
    await flushUi(30);

    const slotPaste = mock.calls.find(
      (c) =>
        c.cmd === "paste_item" &&
        (c.args?.input as Record<string, unknown>)?.storageItemId === "clip-2",
    );
    expect(slotPaste).toBeTruthy();
    expect((slotPaste?.args?.input as Record<string, unknown>)?.suffix).toBe("enter");
    expect((slotPaste?.args?.input as Record<string, unknown>)?.plainTextOnly).toBe(false);

    // Search-focused Ctrl+3 in WebView2 fires slot 3 with suffix="enter"
    const searchInput = host.querySelector("input.search-input, input") as HTMLInputElement | null;
    searchInput?.focus();
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "3", ctrlKey: true, bubbles: true }));
    await flushUi(30);
    const ctrlPaste = mock.calls.find(
      (c) =>
        c.cmd === "paste_item" &&
        (c.args?.input as Record<string, unknown>)?.storageItemId === "clip-3",
    );
    expect((ctrlPaste?.args?.input as Record<string, unknown>)?.suffix).toBe("enter");

    // Win32 nav-key events use Rust `action` field without needing WebView focus
    emitMockEvent("panom://popup-nav-key", { action: "end" });
    await flushUi(15);
    const rowsAfterEnd = Array.from(host.querySelectorAll(".p-item"));
    expect(rowsAfterEnd[rowsAfterEnd.length - 1]?.classList.contains("kbd-selected")).toBe(true);

    emitMockEvent("panom://popup-nav-key", { action: "home" });
    await flushUi(15);
    expect(rowsAfterEnd[0]?.classList.contains("kbd-selected")).toBe(true);

    emitMockEvent("panom://popup-nav-key", { action: "arrowDown" });
    await flushUi(15);
    expect(rowsAfterEnd[1]?.classList.contains("kbd-selected")).toBe(true);

    emitMockEvent("panom://popup-nav-key", { action: "confirm", withEnter: true });
    await flushUi(25);
    const navConfirmPaste = mock.calls.find(
      (c) =>
        c.cmd === "paste_item" &&
        (c.args?.input as Record<string, unknown>)?.storageItemId === "clip-2" &&
        (c.args?.input as Record<string, unknown>)?.suffix === "enter",
    );
    expect(navConfirmPaste).toBeTruthy();

    emitMockEvent("panom://popup-nav-key", { action: "back" });
    await flushUi(20);
    expect(mock.calls.some((c) => c.cmd === "hide_popup")).toBe(true);
  });

  it("FAZ-35 + FAZ-36: Delta sync avoids note N+1 reloads, persists crash draft, and guards context-menu edit switch", async () => {
    const mock = installSection6MockTauri({ clipCount: 5 });
    dispose = render(() => <StudioApp />, host);
    await flushUi(90);

    const callsAfterBoot = mock.calls.length;
    emitMockEvent("panom://clipboard-updated");
    await flushUi(45);

    const deltaCalls = mock.calls.slice(callsAfterBoot).map((c) => c.cmd);
    expect(deltaCalls).toContain("storage_list_clips_filtered");
    expect(deltaCalls).toContain("get_clipboard_monitor_telemetry");
    expect(deltaCalls).not.toContain("notes_list_all");
    expect(deltaCalls).not.toContain("storage_read_note_blocks");
    expect(deltaCalls).not.toContain("storage_list_folders");

    // Seed an unrelated draft key and verify panom://vault-locked purges plaintext drafts
    localStorage.setItem("panom.dirtyDraft.phantom", JSON.stringify({ updatedAt: 1 }));
    emitMockEvent("panom://vault-locked");
    await flushUi(20);
    expect(localStorage.getItem("panom.dirtyDraft.phantom")).toBeNull();

    // Enter edit mode on Not Alfa and make it dirty
    const editBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("common.edit")),
    ) as HTMLButtonElement;
    expect(editBtn).toBeTruthy();
    editBtn.click();
    await flushUi(25);

    const titleInput = host.querySelector(
      `input[aria-label="${t("ws.titleAria")}"]`,
    ) as HTMLInputElement;
    expect(titleInput).toBeTruthy();
    titleInput.value = "Kirli Taslak Alfa";
    titleInput.dispatchEvent(new Event("input", { bubbles: true }));
    await flushUi(20);

    // Local crash draft must exist while dirty
    const rawDraft = localStorage.getItem("panom.dirtyDraft.note-a");
    expect(rawDraft).toContain("Kirli Taslak Alfa");

    // Right-click Not Beta while Not Alfa is dirty -> must NOT overwrite Not Alfa
    const noteBetaBtn = Array.from(host.querySelectorAll("button.note-row")).find((b) =>
      b.textContent?.includes("Not Beta"),
    ) as HTMLButtonElement;
    expect(noteBetaBtn).toBeTruthy();
    noteBetaBtn.dispatchEvent(
      new MouseEvent("contextmenu", { bubbles: true, clientX: 50, clientY: 50 }),
    );
    await flushUi(20);

    expect(
      (host.querySelector(`input[aria-label="${t("ws.titleAria")}"]`) as HTMLInputElement)?.value,
    ).toBe("Kirli Taslak Alfa");

    // Click "Düzenle" inside Not Beta's context menu -> opens pendingTransition banner!
    const ctxEditBtn = Array.from(host.querySelectorAll(".ctx-menu button.ctx-item")).find((b) =>
      b.textContent?.includes(t("common.edit")),
    ) as HTMLButtonElement;
    expect(ctxEditBtn).toBeTruthy();
    ctxEditBtn.click();
    await flushUi(25);

    expect(host.textContent).toContain(t("ws.discardAndSwitch"));

    // Click Discard & Switch -> cleans up old localStorage draft and enters edit mode on Not Beta!
    const discardBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("ws.discardAndSwitch")),
    ) as HTMLButtonElement;
    discardBtn.click();
    await flushUi(30);

    expect(localStorage.getItem("panom.dirtyDraft.note-a")).toBeNull();
    const afterTitleInput = host.querySelector(
      `input[aria-label="${t("ws.titleAria")}"]`,
    ) as HTMLInputElement;
    expect(afterTitleInput?.value).toBe("Not Beta");

    // Make Not Beta dirty, then verify clicking + New Note is guarded (does not clobber editSnapshot)
    afterTitleInput.value = "Beta Kirli";
    afterTitleInput.dispatchEvent(new Event("input", { bubbles: true }));
    await flushUi(15);
    const newNoteBtn = Array.from(host.querySelectorAll("button.split-btn-main")).find((b) =>
      b.textContent?.includes(t("list.newBtn")),
    ) as HTMLButtonElement;
    expect(newNoteBtn).toBeTruthy();
    newNoteBtn.click();
    await flushUi(20);
    expect(host.textContent).toContain(t("ws.discardAndSwitch"));
    expect(
      (host.querySelector(`input[aria-label="${t("ws.titleAria")}"]`) as HTMLInputElement)?.value,
    ).toBe("Beta Kirli");
  });

  it("FAZ-38 + FAZ-39: Supports >100 dynamic limit with Load More and persists/rolls back Paste & Monitor settings", async () => {
    const mock = installSection6MockTauri({
      clipCount: 130,
      maxHistoryItems: 250,
      failPasteUpdate: true,
    });
    dispose = render(() => <StudioApp />, host);
    await flushUi(90);

    // Switch to Clipboard section
    const clipNavBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("sidebar.recentClips")),
    ) as HTMLButtonElement;
    clipNavBtn.click();
    await flushUi(30);

    expect(host.textContent).toContain("130 / 250");
    expect(host.querySelectorAll(".clip-list-row").length).toBe(50);

    const loadMoreBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("clip.loadMore", { n: 80 })),
    ) as HTMLButtonElement;
    expect(loadMoreBtn).toBeTruthy();
    expect(loadMoreBtn.textContent).not.toContain("{{n}}");
    loadMoreBtn.click();
    await flushUi(25);
    expect(host.querySelectorAll(".clip-list-row").length).toBe(100);

    // Open Settings -> General: verify restorePreviousClipboard rollback on IPC error
    const settingsBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("sidebar.settings")),
    ) as HTMLButtonElement;
    settingsBtn.click();
    await flushUi(30);

    const restoreBtn = Array.from(host.querySelectorAll("button")).find(
      (b) =>
        b.previousElementSibling?.textContent?.includes(t("settings.restoreClipboardLabel")) ||
        b.parentElement?.textContent?.includes(t("settings.restoreClipboardLabel")),
    ) as HTMLButtonElement;
    expect(restoreBtn).toBeTruthy();
    expect(restoreBtn.getAttribute("aria-pressed")).toBe("true");
    restoreBtn.click();
    await flushUi(35);
    // Rolled back to "true" because failPasteUpdate=true threw an error
    expect(restoreBtn.getAttribute("aria-pressed")).toBe("true");
    expect(host.textContent).toContain("Simulated paste update failure");

    // Toggle captureImages -> calls update_clipboard_monitor_config
    const captureImgBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.parentElement?.textContent?.includes(t("settings.captureImagesLabel")),
    ) as HTMLButtonElement;
    captureImgBtn.click();
    await flushUi(30);
    const monCall = mock.calls.find((c) => c.cmd === "update_clipboard_monitor_config");
    expect(monCall).toBeTruthy();
    expect((monCall?.args?.config as Record<string, unknown>)?.captureImages).toBe(false);

    // Check Advanced debounceMs selector in General tab
    const debounceSel = host.querySelector(
      `select[aria-label="${t("settings.debounceMsLabel")}"]`,
    ) as HTMLSelectElement;
    expect(debounceSel).toBeTruthy();
    debounceSel.value = "120";
    debounceSel.dispatchEvent(new Event("change", { bubbles: true }));
    await flushUi(25);
    const debounceCall = mock.calls
      .slice()
      .reverse()
      .find((c) => c.cmd === "update_clipboard_monitor_config");
    expect((debounceCall?.args?.config as Record<string, unknown>)?.debounceMs).toBe(120);

    // Check Security tab localized vaultAutoLockMins (no "0" Off option)
    const secTabBtn = Array.from(host.querySelectorAll("button.settings-tab-btn")).find((b) =>
      b.textContent?.includes(t("settings.tabSecurity")),
    ) as HTMLButtonElement;
    secTabBtn.click();
    await flushUi(25);
    const lockSel = host.querySelector(
      `select[aria-label="${t("settings.vaultAutoLockLabel")}"]`,
    ) as HTMLSelectElement;
    expect(lockSel).toBeTruthy();
    expect(Array.from(lockSel.options).some((o) => o.value === "0")).toBe(false);
    expect(
      Array.from(lockSel.options).some(
        (o) => o.textContent === t("settings.minutesShort", { n: 15 }),
      ),
    ).toBe(true);

    // Open Backup tab and change maxHistoryItems to 500
    const backupTabBtn = Array.from(host.querySelectorAll("button.settings-tab-btn")).find((b) =>
      b.textContent?.includes(t("settings.tabBackup")),
    ) as HTMLButtonElement;
    backupTabBtn.click();
    await flushUi(25);

    expect(host.querySelector('[data-testid="storage-usage-text"]')?.textContent).toContain(
      "256 MB",
    );
    const historySel = host.querySelector(
      `select[aria-label="${t("settings.maxHistoryItemsLabel")}"]`,
    ) as HTMLSelectElement;
    historySel.value = "500";
    historySel.dispatchEvent(new Event("change", { bubbles: true }));
    await flushUi(30);

    const stoCall = mock.calls.find((c) => c.cmd === "update_storage_config");
    expect(stoCall).toBeTruthy();
    expect((stoCall?.args?.config as Record<string, unknown>)?.maxHistoryItems).toBe(500);
  });

  it("FAZ-40: Saving a clip as note from MiniPopup passes a valid folderId instead of null", async () => {
    const mock = installSection6MockTauri({ clipCount: 4 });
    dispose = render(() => <MiniPopup />, host);
    await flushUi(80);

    const panoTopBtn = host.querySelector('[data-testid="popup-pano-btn"]') as HTMLButtonElement;
    expect(panoTopBtn).toBeTruthy();
    panoTopBtn.click();
    await flushUi(25);

    const firstClipBtn = host.querySelector(".p-item-main") as HTMLButtonElement;
    expect(firstClipBtn).toBeTruthy();
    firstClipBtn.dispatchEvent(
      new MouseEvent("contextmenu", { bubbles: true, clientX: 40, clientY: 40 }),
    );
    await flushUi(20);

    const saveAsNoteBtn = Array.from(host.querySelectorAll(".ctx-menu button.ctx-item")).find((b) =>
      b.textContent?.includes(t("popup.saveAsNoteCtx")),
    ) as HTMLButtonElement;
    expect(saveAsNoteBtn).toBeTruthy();
    saveAsNoteBtn.click();
    await flushUi(40);

    const upsertCall = mock.calls.find((c) => c.cmd === "notes_upsert");
    expect(upsertCall).toBeTruthy();
    expect((upsertCall?.args?.input as Record<string, unknown>)?.folderId).toBe("fld-1");
  });
});
