import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { QueueHud } from "../hud/QueueHud";
import { clearFullClipCache } from "../lib/clipContentResolver";
import { t } from "../lib/i18n";
import { computeTextDiff } from "../lib/textDiff";
import { MiniPopup } from "../popup/MiniPopup";
import { StudioApp } from "./StudioApp";

type EventCb = (ev: { payload: unknown }) => void;
const eventListeners = new Map<string, EventCb[]>();

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (event: string, cb: EventCb) => {
    const arr = eventListeners.get(event) ?? [];
    arr.push(cb);
    eventListeners.set(event, arr);
    return () => {
      const next = (eventListeners.get(event) ?? []).filter((f) => f !== cb);
      eventListeners.set(event, next);
    };
  }),
  emit: vi.fn(async () => {}),
}));

function emitMockEvent(event: string, payload?: unknown) {
  for (const cb of eventListeners.get(event) ?? []) {
    cb({ payload });
  }
}

function installSection10MockTauri() {
  const calls: Array<{ cmd: string; args: Record<string, unknown> | undefined }> = [];

  const folders = [
    {
      id: "fld-1",
      name: "Genel",
      sortOrder: 0,
      isLocked: false,
      createdAt: 1,
      updatedAt: 1,
    },
    {
      id: "fld-2",
      name: "İş Akışı",
      sortOrder: 1,
      isLocked: false,
      createdAt: 2,
      updatedAt: 2,
    },
  ];

  const notes = [
    {
      id: "note-1",
      folderId: "fld-1",
      title: "Banka Formu",
      category: "fld-1",
      preview: "TR120001",
      isPinned: false,
      isFavorite: false,
      isLocked: false,
      targetDomains: [],
      tags: [],
      useCount: 0,
      createdAt: 100,
      updatedAt: 100,
    },
  ];

  const blocks = [
    {
      id: "blk-1",
      noteId: "note-1",
      blockOrder: 0,
      blockType: "text",
      isLocked: false,
      label: "Açık",
      content: "Satir Bir\nSatir Iki Yeni",
      isChecked: null,
    },
    {
      id: "blk-2",
      noteId: "note-1",
      blockOrder: 1,
      blockType: "secret",
      isLocked: true,
      label: "Şifre",
      content: "CURRENT_SECRET_VALUE",
      isChecked: null,
    },
  ];

  const clips = [
    {
      id: "clip-a",
      contentType: "text",
      secretKind: null,
      preview: "Merhaba Dunya\nEski Satir\nOrtak Son",
      charCount: 34,
      byteSize: 34,
      sourceApp: "notepad.exe",
      sourceTitle: "Taslak A",
      sensitivity: "normal",
      isPinned: false,
      useCount: 0,
      createdAt: 10005,
      lastUsedAt: 10005,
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
    },
    {
      id: "clip-b",
      contentType: "text",
      secretKind: null,
      preview: "Merhaba Dunya\nYeni Guncel Satir\nOrtak Son",
      charCount: 40,
      byteSize: 40,
      sourceApp: "code.exe",
      sourceTitle: "Taslak B",
      sensitivity: "normal",
      isPinned: false,
      useCount: 0,
      createdAt: 10004,
      lastUsedAt: 10004,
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
    },
    {
      id: "clip-sec",
      contentType: "secret",
      secretKind: "password",
      preview: "••••••••",
      charCount: 16,
      byteSize: 16,
      sourceApp: "keepass.exe",
      sourceTitle: "Kasa",
      sensitivity: "password",
      isPinned: false,
      useCount: 0,
      createdAt: 10003,
      lastUsedAt: 10003,
      imageWidth: null,
      imageHeight: null,
      hasThumbnail: false,
      expiresAt: null,
      localOnly: true,
      hasOcrText: false,
      ocrPreview: null,
      ocrIsSecret: false,
      ocrEntities: [],
      isLocked: true,
      isContentTruncated: false,
    },
  ];

  let storageCfg: {
    maxHistoryItems: number;
    maxDiskMb: number;
    vaultAutoLockMins: number;
    unpinnedRetentionDays?: number | null;
  } = {
    maxHistoryItems: 100,
    maxDiskMb: 256,
    vaultAutoLockMins: 15,
    unpinnedRetentionDays: null,
  };

  let inputCfg = {
    holdMs: 0,
    prefetchMs: 140,
    toleranceDip: 5,
    captureMode: "hybridRawFirst",
    middleClick: false,
    middleClickHoldMs: 0,
    altRightClick: false,
    suppressAltRightMenu: false,
    xbuttonInstant: null,
    forceHotkeyEverywhere: true,
    hotkeyOnlyPopup: true,
    longPressButton: "disabled",
    popupHotkey: { ctrl: false, alt: true, shift: false, key: "V" },
    ocrHotkeyEnabled: true,
    quickActionsHotkeyEnabled: true,
    privacyBlurHotkeyEnabled: true,
    panicLockHotkeyEnabled: true,
    queueNextHotkeyEnabled: true,
    quickCaptureHotkeyEnabled: true,
    repeatLastHotkeyEnabled: true,
    blacklist: [],
  };

  const queueState = {
    active: true,
    paused: false,
    currentIndex: 0,
    total: 2,
    completedCount: 0,
    canUndoLastStep: false,
    anySensitive: false,
    sourceNoteId: "note-1",
    sourceTitle: "Banka Formu",
    domainHint: null,
    targetHwnd: 42,
    targetProcess: "excel.exe",
    statusMessage: "Hazır",
    steps: [
      {
        index: 0,
        blockId: "blk-1",
        label: "Adım 1",
        maskedPreview: "Deger 1",
        isSensitive: false,
        status: "pending",
        flowHint: "Tab",
      },
      {
        index: 1,
        blockId: "blk-2",
        label: "Adım 2",
        maskedPreview: "Deger 2",
        isSensitive: false,
        status: "pending",
        flowHint: "Enter",
      },
    ],
  };

  const invoke = vi.fn(async (cmd: string, args?: Record<string, unknown>) => {
    calls.push({ cmd, args });
    switch (cmd) {
      case "storage_list_folders":
        return folders;
      case "notes_list_all":
        return notes;
      case "storage_read_note_blocks":
        return blocks;
      case "storage_list_clips_filtered":
        return clips;
      case "storage_create_note_from_clips":
        return "note-created-batch-1";
      case "storage_preview_retention_purge":
        return Number(args?.days ?? 0) === 1 ? 4 : 0;
      case "update_storage_config":
        storageCfg = { ...storageCfg, ...((args?.config as typeof storageCfg) ?? {}) };
        return {
          sqliteVersion: "3.46.0",
          cipherSuite: "XChaCha20-Poly1305",
          strictDefensiveWal: true,
          schemaVersion: 10,
          dbBytes: 1024,
          blobsBytes: 512,
          clipboardCount: clips.length,
          lockedBlocksCount: 1,
          ramPublicDocs: 2,
          ramVaultDocs: 0,
          localDekRamLocked: false,
          localDekProvider: "dpapi",
          vaultConfigured: true,
          vaultUnlocked: true,
          vaultAutoLockRemainingSecs: null,
          failedUnlockAttempts: 0,
          quickCheckOk: true,
          lastSearchUs: 3,
          config: storageCfg,
        };
      case "get_storage_diagnostics":
        return {
          sqliteVersion: "3.46.0",
          cipherSuite: "XChaCha20-Poly1305",
          strictDefensiveWal: true,
          schemaVersion: 10,
          dbBytes: 1024,
          blobsBytes: 512,
          clipboardCount: clips.length,
          lockedBlocksCount: 1,
          ramPublicDocs: 2,
          ramVaultDocs: 0,
          localDekRamLocked: false,
          localDekProvider: "dpapi",
          vaultConfigured: true,
          vaultUnlocked: true,
          vaultAutoLockRemainingSecs: null,
          failedUnlockAttempts: 0,
          quickCheckOk: true,
          lastSearchUs: 3,
          config: storageCfg,
        };
      case "get_input_telemetry":
      case "update_input_config":
        if (cmd === "update_input_config" && args?.config) {
          inputCfg = { ...inputCfg, ...(args.config as typeof inputCfg) };
        }
        return {
          captureMode: inputCfg.captureMode,
          rawInputActive: false,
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
          hotkeyRepeatLastRegistered: inputCfg.repeatLastHotkeyEnabled,
          activeProviders: [],
          latency: { hookReinstalls: 0, avgNs: 4000 },
          recentTriggers: [],
          prefetchCount: 0,
          config: inputCfg,
        };
      case "notes_list_versions":
        return [
          {
            id: "ver-prev",
            noteId: "note-1",
            title: "Eski Banka v2",
            createdAt: 1_760_000_000_000,
            blocks: [
              {
                blockType: "text",
                label: "Açık",
                content: "Satir Bir\nSatir Iki Eski",
                isLocked: false,
                isChecked: null,
              },
              {
                blockType: "secret",
                label: "Şifre",
                content: "OLD_SECRET_DO_NOT_LEAK",
                isLocked: true,
                isChecked: null,
              },
            ],
          },
          {
            id: "ver-older",
            noteId: "note-1",
            title: "İlk Taslak v1",
            createdAt: 1_750_000_000_000,
            blocks: [
              {
                blockType: "text",
                label: "Açık",
                content: "Satir Bir\nIlk Satir",
                isLocked: false,
                isChecked: null,
              },
              {
                blockType: "secret",
                label: "Şifre",
                content: "OLDER_SECRET_HIDDEN",
                isLocked: true,
                isChecked: null,
              },
            ],
          },
        ];
      case "paste_repeat_last":
        return {
          success: true,
          method: "unicodeDirect",
          suffix: "none",
          charCount: 14,
          latencyUs: 80,
          restoreScheduled: false,
          secretWipeSecs: null,
          snapshotTruncated: false,
          uipiManualCopy: false,
          targetProcess: "notepad.exe",
          message: "Tekrar yapıştırıldı",
        };
      case "read_live_clipboard_diff_text":
        return "Merhaba Dunya\nCanli Pano Satiri\nOrtak Son";
      case "queue_paste_next":
        return {
          success: true,
          method: "unicodeDirect",
          suffix: args?.stepSeparator === "enter" ? "enter" : "tab",
          charCount: 7,
          latencyUs: 50,
          restoreScheduled: false,
          secretWipeSecs: null,
          snapshotTruncated: false,
          uipiManualCopy: false,
          targetProcess: "excel.exe",
          message: "Adım basıldı",
        };
      case "queue_get_state":
        return queueState;
      case "queue_run_tab_chain":
        return {
          completedAll: true,
          stepsExecuted: 2,
          totalSteps: 2,
          abortedReason: null,
          pasteOutcome: {
            success: true,
            method: "clipboardCtrlV",
            suffix: "enter",
            charCount: 14,
            latencyUs: 80,
            restoreScheduled: true,
            secretWipeSecs: null,
            snapshotTruncated: false,
            uipiManualCopy: false,
            targetProcess: "excel.exe",
            message: "Zincir tamamlandı",
          },
        };
      case "queue_resize_hud":
      case "set_queue_hud_prompt_focus":
      case "copy_sensitive_text_to_clipboard":
      case "hide_popup":
        return true;
      case "notes_list_trashed":
      case "snippets_list":
      case "storage_list_backups":
      case "templates_list":
      case "totp_list_live":
        return [];
      case "get_popup_context":
        return {
          processName: "notepad.exe",
          windowTitle: "Adsız",
          activeDomain: "",
          targetDecision: { windowTitle: "Adsız", processName: "notepad.exe" },
          searchFocusActive: false,
          isProtectedApp: false,
        };
      case "get_context_recommendations":
        return { recommended: [] };
      case "security_get_state":
        return {
          vaultConfigured: true,
          vaultUnlocked: true,
          privacyBlurActive: false,
          shieldEffectiveActive: true,
          config: { helloEnabled: false },
        };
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
          },
          profiles: [{ id: "all", name: "Tümü", icon: "layers", isBuiltin: true, autoApps: [] }],
          activeProfileId: "all",
          autostartOsEnabled: false,
          appRules: [],
          recentApps: [],
        };
      case "get_clipboard_monitor_telemetry":
        return {
          paused: false,
          config: {
            captureImages: true,
            captureFiles: true,
            debounceMs: 60,
            maxTextKb: 512,
            ignoreProtectedApps: true,
          },
        };
      case "get_paste_telemetry":
        return {
          totalPastes: 0,
          unicodeDirectCount: 0,
          clipboardPasteCount: 0,
          uipiFallbackCount: 0,
          restoredCount: 0,
          secretWipeScheduledCount: 0,
          secretWipeCompletedCount: 0,
          lastLatencyUs: 0,
          recentPastes: [],
          sessionItems: [],
          config: {
            restorePreviousClipboard: true,
            restoreDelayMs: 140,
            secretClearSecs: 30,
            preferUnicodeShort: true,
            unicodeMaxChars: 16,
            maxSnapshotMb: 12,
            preferPlainText: true,
          },
        };
      default:
        return null;
    }
  });

  (window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = { invoke };
  return { calls, invoke };
}

async function flushUi(ms = 35) {
  await Promise.resolve();
  await new Promise((r) => setTimeout(r, ms));
  await Promise.resolve();
}

describe("Section 10 End-to-End Verification (FAZ-60b + FAZ-61 .. FAZ-65)", () => {
  let host: HTMLDivElement;
  let dispose: (() => void) | undefined;

  beforeEach(() => {
    eventListeners.clear();
    clearFullClipCache();
    localStorage.clear();
    host = document.createElement("div");
    document.body.appendChild(host);
  });

  afterEach(() => {
    dispose?.();
    dispose = undefined;
    host.remove();
    delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
    vi.restoreAllMocks();
  });

  it("FAZ-62 Pure Diff Engine: handles identical strings, inline word spans, and large input guard", () => {
    const eqRes = computeTextDiff("a\nb\nc", "a\nb\nc");
    expect(eqRes.identical).toBe(true);
    expect(eqRes.addedLines).toBe(0);
    expect(eqRes.removedLines).toBe(0);

    const modRes = computeTextDiff(
      "Header\nToplam 100 TL\nFooter",
      "Header\nToplam 250 TL\nEklendi\nFooter",
    );
    expect(modRes.identical).toBe(false);
    expect(modRes.removedLines).toBe(1);
    expect(modRes.addedLines).toBe(2);
    const modRow = modRes.rows.find((r) => r.kind === "modify");
    expect(modRow?.leftSpans?.some((sp) => sp.kind === "del" && sp.text === "100")).toBe(true);
    expect(modRow?.rightSpans?.some((sp) => sp.kind === "add" && sp.text === "250")).toBe(true);

    const bigLeft = Array.from({ length: 4100 }, (_, i) => `L-${i}`).join("\n");
    const bigRight = Array.from({ length: 4100 }, (_, i) => `R-${i}`).join("\n");
    const guardRes = computeTextDiff(bigLeft, bigRight);
    expect(guardRes.truncated).toBe(true);
  });

  it("FAZ-60b + FAZ-61 (MiniPopup): moves Pano button to top row, never defaults to Pano on open, and creates note from selected clips", async () => {
    const mock = installSection10MockTauri();
    dispose = render(() => <MiniPopup />, host);
    await flushUi(80);

    // .cat-strip must contain ONLY folders (Genel, İş Akışı) and NOT "Pano"
    const stripLabels = Array.from(host.querySelectorAll(".cat-strip button")).map((b) =>
      b.textContent?.trim(),
    );
    expect(stripLabels).toEqual(["Genel", "İş Akışı"]);

    // Top row Pano button exists and is NOT pressed on mount
    const panoTopBtn = host.querySelector('[data-testid="popup-pano-btn"]') as HTMLButtonElement;
    expect(panoTopBtn).toBeTruthy();
    expect(panoTopBtn.getAttribute("aria-pressed")).toBe("false");
    // Shows folder's note on initial open instead of clipboard items
    expect(host.textContent).toContain("Banka Formu");

    // Click top Pano button -> switch to clips, select two in Toplu Seçim mode, and convert to a note!
    panoTopBtn.click();
    await flushUi(30);
    expect(panoTopBtn.getAttribute("aria-pressed")).toBe("true");
    expect(host.textContent).toContain("Merhaba Dunya");

    const topActionLabels = Array.from(host.querySelectorAll(".popup-top-actions button")).map(
      (b) => b.textContent?.trim() || b.getAttribute("aria-label") || "",
    );
    expect(topActionLabels).toEqual([
      t("popup.quickNoteShortBtn"),
      t("popup.panoCat"),
      t("popup.mainStudioBtn"),
      t("common.close"),
    ]);
    expect(host.querySelector(".context-suggest-band")).toBeNull();

    const bulkBtn = Array.from(host.querySelectorAll(".pano-toolbar button")).find((b) =>
      b.textContent?.includes(t("popup.bulkSelect")),
    ) as HTMLButtonElement;
    bulkBtn.click();
    await flushUi(20);

    const clipMains = Array.from(host.querySelectorAll(".p-item-main")) as HTMLButtonElement[];
    clipMains[0]?.click();
    clipMains[1]?.click();
    await flushUi(20);

    const makeNoteBtn = host.querySelector(
      '[data-testid="popup-join-create-note-btn"]',
    ) as HTMLButtonElement;
    expect(makeNoteBtn).toBeTruthy();
    makeNoteBtn.click();
    await flushUi(45);

    const createCall = mock.calls.find((c) => c.cmd === "storage_create_note_from_clips");
    expect(createCall).toBeTruthy();
    expect(createCall?.args?.clipIds).toEqual(["clip-a", "clip-b"]);

    // When popup reopens (panom://popup-context-refresh), Pano MUST reset to unpressed
    expect(panoTopBtn.getAttribute("aria-pressed")).toBe("true");
    emitMockEvent("panom://popup-context-refresh");
    await flushUi(45);
    expect(panoTopBtn.getAttribute("aria-pressed")).toBe("false");
  });

  it("FAZ-61 + FAZ-62 + FAZ-63 + FAZ-64 (Studio): bulk note creation, clip & version Diff with secret masking, Ctrl+Alt+R & unpinned retention", async () => {
    const mock = installSection10MockTauri();
    dispose = render(() => <StudioApp />, host);
    await flushUi(90);

    // Switch to Clipboard section
    const clipNavBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("sidebar.recentClips")),
    ) as HTMLButtonElement;
    clipNavBtn.click();
    await flushUi(30);

    // Enable bulk mode and select clip-a + clip-b -> Compare (Diff) enables & opens DiffModal
    const selectBtn = Array.from(host.querySelectorAll("button")).find(
      (b) => b.textContent?.trim() === t("clip.bulkSelect"),
    ) as HTMLButtonElement;
    selectBtn.click();
    await flushUi(20);

    const rowButtons = Array.from(host.querySelectorAll(".clip-list-row")).map((row) =>
      Array.from(row.querySelectorAll("button")).find(
        (b) =>
          b.textContent?.trim() === t("clip.selectItem") ||
          b.textContent?.trim() === t("clip.selectedBadge"),
      ),
    ) as HTMLButtonElement[];
    rowButtons[0]?.click();
    rowButtons[2]?.click(); // clip-sec is locked/secret
    await flushUi(20);

    // Selecting secret clip keeps Diff disabled
    const diffBtnDisabled = host.querySelector(
      '[data-testid="clips-diff-btn"]',
    ) as HTMLButtonElement;
    expect(diffBtnDisabled.disabled).toBe(true);

    // Deselect secret clip, select clip-b -> Diff enables!
    rowButtons[2]?.click();
    rowButtons[1]?.click();
    await flushUi(20);

    const diffBtn = host.querySelector('[data-testid="clips-diff-btn"]') as HTMLButtonElement;
    expect(diffBtn.disabled).toBe(false);
    diffBtn.click();
    await flushUi(35);

    expect(host.querySelector('[data-testid="diff-stats-badge"]')?.textContent).toContain("+1");
    expect(host.querySelector('[data-testid="diff-view-side"]')).toBeTruthy();

    // Switch to Unified & Changes Only filter
    const unifiedBtn = Array.from(host.querySelectorAll(".diff-toolbar button")).find(
      (b) => b.textContent?.trim() === t("diff.viewUnified"),
    ) as HTMLButtonElement;
    unifiedBtn.click();
    await flushUi(15);
    expect(host.querySelector('[data-testid="diff-view-unified"]')).toBeTruthy();

    const closeDiffBtn = host.querySelector(
      `dialog[aria-label="${t("diff.title")}"] button[aria-label="${t("common.close")}"]`,
    ) as HTMLButtonElement;
    closeDiffBtn.click();
    await flushUi(15);

    // Selecting 1 non-secret clip exposes Live Clipboard diff button (A10-9):
    // clip-a and clip-b are currently selected -> deselect clip-a so only clip-b remains selected
    rowButtons[0]?.click();
    await flushUi(20);
    const liveDiffBtn = host.querySelector(
      '[data-testid="clip-diff-live-btn"]',
    ) as HTMLButtonElement;
    expect(liveDiffBtn).toBeTruthy();
    expect(liveDiffBtn.disabled).toBe(false);
    liveDiffBtn.click();
    await flushUi(30);
    expect(mock.calls.some((c) => c.cmd === "read_live_clipboard_diff_text")).toBe(true);
    const closeLiveDiff = host.querySelector(
      `dialog[aria-label="${t("diff.title")}"] button[aria-label="${t("common.close")}"]`,
    ) as HTMLButtonElement;
    closeLiveDiff.click();
    await flushUi(15);

    // Re-select clip-a so 2 clips (clip-a + clip-b) are selected -> Click Create Note from Selected
    rowButtons[0]?.click();
    await flushUi(15);
    const createNoteBtn = host.querySelector(
      '[data-testid="clips-create-note-btn"]',
    ) as HTMLButtonElement;
    createNoteBtn.click();
    await flushUi(50);
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "storage_create_note_from_clips" &&
          Array.isArray(c.args?.clipIds) &&
          (c.args?.clipIds as string[] | undefined)?.length === 2,
      ),
    ).toBe(true);

    // Select Banka Formu note row, open Version History, and click View Diff -> secret blocks remain masked
    const noteRow = Array.from(host.querySelectorAll("button.note-row")).find((b) =>
      b.textContent?.includes("Banka Formu"),
    ) as HTMLButtonElement;
    noteRow?.click();
    await flushUi(25);

    const moreBtn = host.querySelector(
      `button[aria-label="${t("ws.moreActions")}"]`,
    ) as HTMLButtonElement;
    expect(moreBtn).toBeTruthy();
    moreBtn.click();
    await flushUi(15);

    const verBtn = Array.from(host.querySelectorAll(".ctx-item")).find((b) =>
      b.textContent?.includes(t("ws.versionHistory")),
    ) as HTMLButtonElement;
    expect(verBtn).toBeTruthy();
    verBtn.click();
    await flushUi(45);

    const verDiffBtn = host.querySelector(
      '[data-testid="version-diff-ver-prev"]',
    ) as HTMLButtonElement;
    expect(verDiffBtn).toBeTruthy();
    verDiffBtn.click();
    await flushUi(30);

    const diffDialog = host.querySelector(`dialog[aria-label="${t("diff.title")}"]`);
    expect(diffDialog).toBeTruthy();
    expect(diffDialog?.querySelector('[data-testid="diff-stats-badge"]')).toBeTruthy();
    expect(diffDialog?.textContent).toContain("••••••");
    expect(diffDialog?.textContent).not.toContain("OLD_SECRET_DO_NOT_LEAK");
    expect(diffDialog?.textContent).not.toContain("CURRENT_SECRET_VALUE");
    const closeDiff2 = diffDialog?.querySelector(
      `button[aria-label="${t("common.close")}"]`,
    ) as HTMLButtonElement;
    closeDiff2.click();
    await flushUi(15);

    // Compare two saved historical versions A <-> B cleanly (A10-3)
    const verChk1 = host.querySelector(
      '[data-testid="version-select-ver-prev"]',
    ) as HTMLInputElement;
    const verChk2 = host.querySelector(
      '[data-testid="version-select-ver-older"]',
    ) as HTMLInputElement;
    expect(verChk1).toBeTruthy();
    expect(verChk2).toBeTruthy();
    verChk1.click();
    verChk2.click();
    await flushUi(15);
    const pairDiffBtn = host.querySelector(
      '[data-testid="versions-compare-pair-btn"]',
    ) as HTMLButtonElement;
    expect(pairDiffBtn.disabled).toBe(false);
    pairDiffBtn.click();
    await flushUi(25);
    const verPairDialog = host.querySelector(`dialog[aria-label="${t("diff.title")}"]`);
    expect(verPairDialog?.textContent).toContain("••••••");
    expect(verPairDialog?.textContent).not.toContain("OLDER_SECRET_HIDDEN");
    (
      verPairDialog?.querySelector(`button[aria-label="${t("common.close")}"]`) as HTMLButtonElement
    )?.click();
    await flushUi(15);

    // Close versions modal
    const closeVerModal = host.querySelector(
      `dialog[aria-label="${t("modal.versionsAria")}"] button[aria-label="${t("common.close")}"]`,
    ) as HTMLButtonElement;
    closeVerModal?.click();
    await flushUi(15);

    // Open Settings -> Shortcuts: verify Ctrl+Alt+R (repeatLast)
    const settingsBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("sidebar.settings")),
    ) as HTMLButtonElement;
    settingsBtn.click();
    await flushUi(35);

    const shortcutsTab = Array.from(host.querySelectorAll("button.settings-tab-btn")).find((b) =>
      b.textContent?.includes(t("settings.tabShortcuts")),
    ) as HTMLButtonElement;
    shortcutsTab.click();
    await flushUi(25);
    const repeatRow = host.querySelector('[data-testid="sys-hotkey-repeatLast"]');
    expect(repeatRow).toBeTruthy();
    expect(repeatRow?.textContent).toContain("Ctrl + Alt + R");

    const repeatBtn = host.querySelector(
      '[data-testid="repeat-last-now-btn"]',
    ) as HTMLButtonElement;
    expect(repeatBtn).toBeTruthy();
    repeatBtn.click();
    await flushUi(25);
    expect(mock.calls.some((c) => c.cmd === "paste_repeat_last")).toBe(true);
    emitMockEvent("panom://repeat-last-error", "Kasa kilitli hatasi testi");
    await flushUi(15);
    expect(host.textContent).toContain("Kasa kilitli hatasi testi");

    const hkOnlyToggle = host.querySelector(
      '[data-testid="hotkey-only-popup-toggle"]',
    ) as HTMLButtonElement;
    expect(hkOnlyToggle).toBeTruthy();
    expect(hkOnlyToggle.getAttribute("aria-pressed")).toBe("true");
    hkOnlyToggle.click();
    await flushUi(35);
    const updHkOnly = mock.calls.find(
      (c) =>
        c.cmd === "update_input_config" &&
        (c.args?.config as Record<string, unknown>)?.hotkeyOnlyPopup === false,
    );
    expect(updHkOnly).toBeTruthy();

    // Open Settings -> Backup/Storage: set unpinnedRetentionDays = 1 -> triggers update_storage_config & preview
    const backupTab = Array.from(host.querySelectorAll("button.settings-tab-btn")).find((b) =>
      b.textContent?.includes(t("settings.tabBackup")),
    ) as HTMLButtonElement;
    backupTab.click();
    await flushUi(25);

    const retSel = host.querySelector(
      `select[aria-label="${t("settings.unpinnedRetentionLabel")}"]`,
    ) as HTMLSelectElement;
    expect(retSel).toBeTruthy();
    retSel.value = "1";
    retSel.dispatchEvent(new Event("change", { bubbles: true }));
    await flushUi(45);

    // Safety confirmation bar appears BEFORE deleting older items when preview > 0 (A10-6)
    expect(host.querySelector('[data-testid="retention-confirm-bar"]')).toBeTruthy();
    expect(host.querySelector('[data-testid="retention-preview-count"]')?.textContent).toContain(
      "4",
    );
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "update_storage_config" &&
          (c.args?.config as Record<string, unknown>)?.unpinnedRetentionDays === 1,
      ),
    ).toBe(false);

    const applyRetentionBtn = host.querySelector(
      '[data-testid="retention-confirm-apply"]',
    ) as HTMLButtonElement;
    applyRetentionBtn.click();
    await flushUi(45);

    const updSto = mock.calls.find(
      (c) =>
        c.cmd === "update_storage_config" &&
        (c.args?.config as Record<string, unknown>)?.unpinnedRetentionDays === 1,
    );
    expect(updSto).toBeTruthy();
  });

  it("FAZ-65 (QueueHud): switches Tab <-> Enter separator, persists preference, and forwards stepSeparator", async () => {
    const mock = installSection10MockTauri();
    dispose = render(() => <QueueHud />, host);
    await flushUi(70);

    const toggleBtn = host.querySelector(
      '[data-testid="hud-separator-toggle"]',
    ) as HTMLButtonElement;
    expect(toggleBtn).toBeTruthy();
    expect(toggleBtn.getAttribute("aria-pressed")).toBe("false");
    expect(toggleBtn.textContent).toContain("Tab");

    toggleBtn.click();
    await flushUi(15);
    expect(toggleBtn.getAttribute("aria-pressed")).toBe("true");
    expect(toggleBtn.textContent).toContain("Enter");
    expect(localStorage.getItem("panom_hud_step_separator")).toBe("enter");

    const chainBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("hud.tabChainBtn")),
    ) as HTMLButtonElement;
    chainBtn.click();
    await flushUi(35);

    const chainCall = mock.calls.find((c) => c.cmd === "queue_run_tab_chain");
    expect(chainCall).toBeTruthy();
    expect(chainCall?.args?.stepSeparator).toBe("enter");

    // Manual paste next forwards stepSeparator (A10-8)
    const manualNextBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("hud.pasteNext")),
    ) as HTMLButtonElement;
    manualNextBtn.click();
    await flushUi(35);
    const nextCall = mock.calls.find((c) => c.cmd === "queue_paste_next");
    expect(nextCall?.args?.stepSeparator).toBe("enter");
  });

  it("A10-7 + A10-8: linear Myers diff handles >450 lines accurately & QueueHud Enter toggle shows on clip queues", async () => {
    const { computeTextDiff } = await import("../lib/textDiff");
    const linesA = Array.from({ length: 620 }, (_, i) => `common_line_${i}`);
    const linesB = [...linesA];
    linesA[12] = "old_header_alpha";
    linesB[12] = "new_header_beta";
    linesB.splice(600, 0, "inserted_tail_line");
    const res = computeTextDiff(linesA.join("\n"), linesB.join("\n"));
    expect(res.truncated).toBe(false);
    expect(res.addedLines).toBe(2);
    expect(res.removedLines).toBe(1);
    expect(res.unchangedLines).toBe(619);

    const overCapA = Array.from({ length: 4005 }, (_, i) => `l${i}`).join("\n");
    const overCapB = overCapA.replace("l5", "modified_5");
    const capped = computeTextDiff(overCapA, overCapB);
    expect(capped.truncated).toBe(true);
    expect(capped.truncatedLinesCount).toBe(5);

    localStorage.setItem("panom_hud_step_separator", "tab");
    const mock = installSection10MockTauri();
    const origInvoke = (
      window as unknown as { __TAURI_INTERNALS__?: { invoke?: typeof mock.invoke } }
    ).__TAURI_INTERNALS__?.invoke;
    if ((window as unknown as { __TAURI_INTERNALS__?: { invoke?: unknown } }).__TAURI_INTERNALS__) {
      (
        window as unknown as { __TAURI_INTERNALS__: { invoke: unknown } }
      ).__TAURI_INTERNALS__.invoke = async (cmd: string, args?: Record<string, unknown>) => {
        const out = await origInvoke?.(cmd, args);
        if (cmd === "queue_get_state" && out && typeof out === "object") {
          return { ...(out as Record<string, unknown>), sourceNoteId: null };
        }
        return out;
      };
    }
    dispose = render(() => <QueueHud />, host);
    await flushUi(70);
    const clipSepToggle = host.querySelector('[data-testid="hud-separator-toggle"]');
    expect(clipSepToggle).toBeTruthy();
  });
});
