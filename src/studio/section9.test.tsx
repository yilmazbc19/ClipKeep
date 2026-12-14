import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { clearFullClipCache } from "../lib/clipContentResolver";
import { t } from "../lib/i18n";
import { formatQuotedFilePaths, parseClipFilePaths } from "../lib/panomEngines";
import { MiniPopup } from "../popup/MiniPopup";
import { StudioApp } from "./StudioApp";

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async () => () => {}),
  emit: vi.fn(async () => {}),
}));

interface Section9MockOpts {
  uipiManualCopy?: boolean;
  uipiSecretWipeSecs?: number | null;
  failTemplateSave?: boolean;
  failTrashPurge?: boolean;
  failGetClipContentOnce?: boolean;
}

function installSection9MockTauri(opts: Section9MockOpts = {}) {
  const calls: Array<{ cmd: string; args: Record<string, unknown> | undefined }> = [];
  let failedClipFetchOnce = false;

  const folders = [
    {
      id: "fld-1",
      name: "Genel",
      sortOrder: 0,
      isLocked: false,
      createdAt: 1,
      updatedAt: 1,
    },
  ];

  const notes = [
    {
      id: "note-1",
      folderId: "fld-1",
      title: "Giriş Notu",
      category: "fld-1",
      preview: "Merhaba",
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
      label: "Metin",
      content: "Merhaba Dünya",
      isChecked: null,
    },
  ];

  const clips = [
    {
      id: "clip-card",
      contentType: "secret",
      secretKind: "card",
      preview: "•••• •••• •••• 9010",
      charCount: 19,
      byteSize: 19,
      sourceApp: "chrome.exe",
      sourceTitle: "Ödeme",
      sensitivity: "masked",
      isPinned: false,
      useCount: 0,
      createdAt: 10005,
      lastUsedAt: 10005,
      imageWidth: null,
      imageHeight: null,
      hasThumbnail: false,
      expiresAt: null,
      localOnly: true,
      hasOcrText: false,
      ocrPreview: null,
      ocrIsSecret: false,
      ocrEntities: [],
      isLocked: false,
      isContentTruncated: false,
    },
    {
      id: "clip-tckn",
      contentType: "secret",
      secretKind: "tckn",
      preview: "10••••46 (tckn)",
      charCount: 11,
      byteSize: 11,
      sourceApp: "edge.exe",
      sourceTitle: "Kimlik",
      sensitivity: "masked",
      isPinned: false,
      useCount: 0,
      createdAt: 10004,
      lastUsedAt: 10004,
      imageWidth: null,
      imageHeight: null,
      hasThumbnail: false,
      expiresAt: null,
      localOnly: true,
      hasOcrText: false,
      ocrPreview: null,
      ocrIsSecret: false,
      ocrEntities: [],
      isLocked: false,
      isContentTruncated: false,
    },
    {
      id: "clip-vkn",
      contentType: "vkn",
      secretKind: null,
      preview: "VKN 1234567890",
      charCount: 14,
      byteSize: 14,
      sourceApp: "excel.exe",
      sourceTitle: "Fatura",
      sensitivity: "normal",
      isPinned: false,
      useCount: 0,
      createdAt: 10003,
      lastUsedAt: 10003,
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
      id: "clip-files",
      contentType: "files",
      secretKind: null,
      preview: "2 dosya · rapor.pdf, fatura.xlsx",
      charCount: 58,
      byteSize: 58,
      sourceApp: "explorer.exe",
      sourceTitle: "Belgeler",
      sensitivity: "normal",
      isPinned: false,
      useCount: 0,
      createdAt: 10002,
      lastUsedAt: 10002,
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
      id: "clip-plain",
      contentType: "text",
      secretKind: null,
      preview: "Sıradan metin örneği",
      charCount: 20,
      byteSize: 20,
      sourceApp: "notepad.exe",
      sourceTitle: "Not",
      sensitivity: "normal",
      isPinned: false,
      useCount: 0,
      createdAt: 10001,
      lastUsedAt: 10001,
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
  ];

  let trashed = [
    {
      id: "trash-urgent",
      title: "Acil Silinen Not",
      preview: "Kalan 2 gün",
      categoryName: "Genel",
      deletedAt: 100,
      daysLeft: 2,
    },
  ];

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
      case "storage_get_clip_content":
        if (opts.failGetClipContentOnce && !failedClipFetchOnce) {
          failedClipFetchOnce = true;
          throw new Error("Geçici okuma hatası");
        }
        if (String(args?.id ?? "") === "clip-files") {
          return "C:\\Belgeler\\rapor.pdf\nD:\\Projeler\\My Folder\\fatura.xlsx";
        }
        return null;
      case "notes_list_trashed":
        return trashed;
      case "notes_delete":
        if (opts.failTrashPurge) throw new Error("Silme hatası");
        trashed = trashed.filter((x) => x.id !== String(args?.id ?? ""));
        return true;
      case "storage_search_clips": {
        const q = String(args?.query ?? "").toLowerCase();
        return clips.filter(
          (c) =>
            c.preview.toLowerCase().includes(q) ||
            c.contentType.toLowerCase().includes(q) ||
            (c.sourceApp ?? "").toLowerCase().includes(q),
        );
      }
      case "notes_restore_version":
        return true;
      case "notes_list_versions":
        return [
          {
            id: "ver-1",
            noteId: "note-1",
            title: "Sürüm 1",
            createdAt: 1_760_000_000_000,
            blocks: [
              {
                blockType: "text",
                label: "Açık",
                content: "AcikSürümMetni",
                isLocked: false,
                isChecked: null,
              },
              {
                blockType: "secret",
                label: "Gizli",
                content: "SUPER_SECRET_PASSWORD_999",
                isLocked: true,
                isChecked: null,
              },
            ],
          },
        ];
      case "templates_save":
        if (opts.failTemplateSave) throw new Error("Şablon yazılamadı");
        return { id: "tpl-new" };
      case "paste_item":
        if (opts.uipiManualCopy) {
          return {
            success: false,
            method: "clipboardOnlyUipi",
            suffix: "none",
            charCount: 20,
            latencyUs: 120,
            restoreScheduled: false,
            secretWipeSecs: opts.uipiSecretWipeSecs ?? 15,
            snapshotTruncated: false,
            uipiManualCopy: true,
            targetProcess: "powershell.exe",
            message: "Hedef Yönetici (UIPI) penceresi: Metin panoya alındı, Ctrl+V ile yapıştırın",
          };
        }
        return {
          success: true,
          method: "clipboardCtrlV",
          suffix: "none",
          charCount: 20,
          latencyUs: 120,
          restoreScheduled: true,
          secretWipeSecs: null,
          snapshotTruncated: false,
          uipiManualCopy: false,
          targetProcess: "notepad.exe",
          message: "Yapıştırıldı",
        };
      case "copy_sensitive_text_to_clipboard":
      case "hide_popup":
      case "system_set_ui_locale":
        return true;
      case "snippets_list":
      case "storage_list_backups":
      case "templates_list":
      case "totp_list_live":
        return [];
      case "get_popup_context":
        return {
          processName: opts.uipiManualCopy ? "powershell.exe" : "notepad.exe",
          windowTitle: opts.uipiManualCopy ? "Administrator: PowerShell" : "Adsız",
          activeDomain: "",
          targetDecision: { windowTitle: "Adsız", processName: "notepad.exe" },
          searchFocusActive: false,
          isProtectedApp: false,
        };
      case "get_context_recommendations":
        return { recommended: [] };
      case "get_storage_diagnostics":
        return {
          sqliteVersion: "3.46.0",
          cipherSuite: "XChaCha20-Poly1305",
          strictDefensiveWal: true,
          schemaVersion: 12,
          dbBytes: 1024,
          blobsBytes: 512,
          clipboardCount: clips.length,
          lockedBlocksCount: 0,
          ramPublicDocs: 1,
          ramVaultDocs: 0,
          localDekRamLocked: false,
          localDekProvider: "dpapi",
          vaultConfigured: true,
          vaultUnlocked: true,
          vaultAutoLockRemainingSecs: null,
          failedUnlockAttempts: 0,
          quickCheckOk: true,
          lastSearchUs: 3,
          config: { maxHistoryItems: 100, maxDiskMb: 256, vaultAutoLockMins: 15 },
        };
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
      case "get_clipboard_monitor_telemetry":
        return {
          active: true,
          paused: false,
          pauseRemainingSecs: null,
          capturedCount: clips.length,
          dedupedCount: 0,
          skippedPrivacyMarkerCount: 0,
          skippedProcessCount: 0,
          skippedOversizeCount: 0,
          secretMaskedCount: 2,
          secretZeroTraceCount: 0,
          imageCapturedCount: 0,
          filesCapturedCount: 1,
          droppedBusyCount: 0,
          lastCaptureUs: 0,
          lastCapturedType: null,
          lastSourceApp: null,
          config: {
            enabled: true,
            debounceMs: 50,
            captureImages: true,
            captureFiles: true,
            maxTextKb: 2048,
            maxImageMb: 25,
            secretGuardPolicy: "maskedAutoWipe",
            secretWipeSecs: 30,
            ignoreIncognitoBrowsers: true,
            ignoredProcesses: [],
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
          pendingSecretWipeSecs: null,
          pendingSecretWipeUntilMs: null,
          lastLatencyUs: 0,
          recentPastes: [],
          sessionItems: [],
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
      case "get_input_telemetry":
        return {
          captureMode: "hybridRawFirst",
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
          config: {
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
            blacklist: [],
          },
        };
      default:
        return null;
    }
  });

  (window as unknown as { __TAURI_INTERNALS__: { invoke: typeof invoke } }).__TAURI_INTERNALS__ = {
    invoke,
  };
  return { calls, invoke };
}

function flushUi(ms = 45): Promise<void> {
  return new Promise((r) => setTimeout(r, ms));
}

describe("Section 9 Verification (FAZ-56 .. FAZ-60)", () => {
  let host: HTMLDivElement;
  let dispose: (() => void) | undefined;

  beforeEach(() => {
    clearFullClipCache();
    localStorage.clear();
    host = document.createElement("div");
    document.body.appendChild(host);
  });

  afterEach(() => {
    vi.useRealTimers();
    dispose?.();
    dispose = undefined;
    host.remove();
    delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  });

  it("FAZ-56 + FAZ-59 + FAZ-60 (MiniPopup): UIPI banner stays open with countdown, Finance/Files filters & lazy paths", async () => {
    // Pure file path helper unit verification (FAZ-60)
    const parsed = parseClipFilePaths("C:\\a.pdf\r\nD:\\My Docs\\b.xlsx\n");
    expect(parsed).toEqual([
      { fullPath: "C:\\a.pdf", name: "a.pdf", dir: "C:" },
      { fullPath: "D:\\My Docs\\b.xlsx", name: "b.xlsx", dir: "D:\\My Docs" },
    ]);
    expect(formatQuotedFilePaths(parsed)).toBe('"C:\\a.pdf"\n"D:\\My Docs\\b.xlsx"');

    const mock = installSection9MockTauri({ uipiManualCopy: true, uipiSecretWipeSecs: 15 });
    dispose = render(() => <MiniPopup />, host);
    await flushUi(80);

    const panoTopBtn = host.querySelector('[data-testid="popup-pano-btn"]') as HTMLButtonElement;
    expect(panoTopBtn).toBeTruthy();
    panoTopBtn.click();
    await flushUi(25);

    // B-3: Plural "files" clip headline starts with 📁
    expect(host.textContent).toContain("📁 2 dosya");

    // FAZ-59: Badges visible cleanly (Kart, TCKN, VKN, Dosya)
    expect(host.textContent).toContain(t("clip.badgeCard"));
    expect(host.textContent).toContain(t("clip.badgeTckn"));
    expect(host.textContent).toContain(t("clip.badgeVkn"));
    expect(host.textContent).toContain(t("clip.badgeFiles"));

    // Filter Finance/ID
    const financeFilter = Array.from(host.querySelectorAll(".pano-filter-row button")).find(
      (b) => b.textContent?.trim() === t("clip.filterFinance"),
    ) as HTMLButtonElement;
    expect(financeFilter).toBeTruthy();
    financeFilter.click();
    await flushUi(25);
    expect(host.querySelectorAll(".p-item").length).toBe(3);

    // Filter Dosyalar -> expand ClipExpandBody & test Copy Quoted Paths + Copy Paths
    const filesFilter = Array.from(host.querySelectorAll(".pano-filter-row button")).find(
      (b) => b.textContent?.trim() === t("clip.filterFiles"),
    ) as HTMLButtonElement;
    filesFilter.click();
    await flushUi(25);
    expect(host.querySelectorAll(".p-item").length).toBe(1);

    const expandBtn = host.querySelector(
      `button[aria-label="${t("popup.expandBtn")}"]`,
    ) as HTMLButtonElement;
    expandBtn.click();
    await flushUi(50);

    expect(host.querySelectorAll(".file-path-row").length).toBe(2);
    // B-10: Shift+Click on single file row copies quoted path `"C:\Belgeler\rapor.pdf"`
    const firstFileRow = host.querySelector(".file-path-row") as HTMLButtonElement;
    firstFileRow.dispatchEvent(new MouseEvent("click", { bubbles: true, shiftKey: true }));
    await flushUi(25);
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "copy_sensitive_text_to_clipboard" &&
          c.args?.text === '"C:\\Belgeler\\rapor.pdf"',
      ),
    ).toBe(true);
    const copyQuotedBtn = Array.from(host.querySelectorAll(".file-paths-head button")).find((b) =>
      b.textContent?.includes(t("clip.copyQuotedPathsBtn")),
    ) as HTMLButtonElement;
    copyQuotedBtn.click();
    await flushUi(25);
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "copy_sensitive_text_to_clipboard" &&
          c.args?.text === '"C:\\Belgeler\\rapor.pdf"\n"D:\\Projeler\\My Folder\\fatura.xlsx"' &&
          c.args?.sensitive === false,
      ),
    ).toBe(true);

    // Quick Yolları Kopyala button on card
    const copyPathsQuickBtn = Array.from(host.querySelectorAll("button.p-clip-action-btn")).find(
      (b) => b.textContent?.trim() === t("clip.copyPathsBtn"),
    ) as HTMLButtonElement;
    copyPathsQuickBtn.click();
    await flushUi(25);
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "copy_sensitive_text_to_clipboard" &&
          c.args?.text === "C:\\Belgeler\\rapor.pdf\nD:\\Projeler\\My Folder\\fatura.xlsx",
      ),
    ).toBe(true);

    // B-4: /dosya slash search shows files clip + quick Copy Paths button in search results
    const searchInput = host.querySelector(".search-box input") as HTMLInputElement;
    searchInput.value = "/dosya";
    searchInput.dispatchEvent(new Event("input", { bubbles: true }));
    await flushUi(25);
    expect(host.querySelectorAll(".p-item").length).toBe(1);
    const searchCopyPaths = Array.from(host.querySelectorAll("button.p-clip-action-btn")).find(
      (b) => b.textContent?.trim() === t("clip.copyPathsBtn"),
    ) as HTMLButtonElement;
    expect(searchCopyPaths).toBeTruthy();
    searchInput.value = "";
    searchInput.dispatchEvent(new Event("input", { bubbles: true }));
    await flushUi(20);

    // Switch back to Tümü and test FAZ-56 UIPI elevated window behavior
    const allFilter = Array.from(host.querySelectorAll(".pano-filter-row button")).find(
      (b) => b.textContent?.trim() === t("popup.filterAll"),
    ) as HTMLButtonElement;
    allFilter.click();
    await flushUi(20);

    vi.useFakeTimers();
    const firstClipMain = host.querySelector(".p-item-main") as HTMLButtonElement;
    firstClipMain.click();
    await vi.advanceTimersByTimeAsync(150);

    // Must NOT hide popup immediately on UIPI! Banner & 15s countdown must stay visible
    expect(mock.calls.some((c) => c.cmd === "hide_popup")).toBe(false);
    const banner = host.querySelector(".uipi-alert-banner");
    expect(banner).toBeTruthy();
    expect(banner?.textContent).toContain("powershell.exe");
    expect(banner?.textContent).toContain(t("popup.uipiWipeCountdown", { secs: 15 }));

    // Countdown ticks down cleanly after 1000ms
    await vi.advanceTimersByTimeAsync(1000);
    expect(host.querySelector(".uipi-alert-banner")?.textContent).toContain(
      t("popup.uipiWipeCountdown", { secs: 14 }),
    );

    // Remaining time past 2800ms auto-hides popup cleanly
    await vi.advanceTimersByTimeAsync(2000);
    expect(mock.calls.some((c) => c.cmd === "hide_popup")).toBe(true);
  });

  it("FAZ-57 + FAZ-58 + FAZ-59 (Studio): Masks version secrets, catches template error, 2-step trash purge, filters & copies file paths", async () => {
    const mock = installSection9MockTauri({ failTemplateSave: true });
    dispose = render(() => <StudioApp />, host);
    await flushUi(80);

    // FAZ-57a: Version history MUST mask secret/locked blocks as ••••••
    const getMoreBtn = () =>
      host.querySelector(`button[aria-label="${t("ws.moreActions")}"]`) as HTMLButtonElement;
    getMoreBtn().click();
    await flushUi(15);
    const versionsBtn = Array.from(host.querySelectorAll(".ctx-item")).find((b) =>
      b.textContent?.includes(t("ws.versionHistory")),
    ) as HTMLButtonElement;
    versionsBtn.click();
    await flushUi(40);
    expect(host.textContent).toContain("AcikSürümMetni");
    expect(host.textContent).toContain("••••••");
    expect(host.textContent).not.toContain("SUPER_SECRET_PASSWORD_999");

    // B-5: Restoring version works cleanly, clears dirty/modal state, and closes Versions modal
    const restoreVerBtn = Array.from(
      host.querySelectorAll(`dialog[aria-label="${t("modal.versionsAria")}"] button`),
    ).find((b) => b.textContent?.trim() === t("common.restore")) as HTMLButtonElement;
    restoreVerBtn.click();
    await flushUi(45);
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "notes_restore_version" &&
          c.args?.noteId === "note-1" &&
          c.args?.versionId === "ver-1",
      ),
    ).toBe(true);
    expect(host.querySelector(`dialog[aria-label="${t("modal.versionsAria")}"]`)).toBeNull();
    expect(host.textContent).not.toContain(t("ws.unsavedBadge"));

    // FAZ-57b: saveCurrentAsTemplate catches error and keeps modal open with error toast
    getMoreBtn().click();
    await flushUi(15);
    const saveTplMenuBtn = Array.from(host.querySelectorAll(".ctx-item")).find((b) =>
      b.textContent?.includes(t("ws.saveAsTemplate")),
    ) as HTMLButtonElement;
    saveTplMenuBtn.click();
    await flushUi(20);

    // B-8: Opening SaveTplModal focuses its input
    const saveTplInput = host.querySelector(
      `dialog[aria-label="${t("modal.saveTplAria")}"] input`,
    ) as HTMLInputElement;
    expect(document.activeElement).toBe(saveTplInput);

    const tplSubmitBtn = host.querySelector(
      `dialog[aria-label="${t("modal.saveTplAria")}"] button[type="submit"]`,
    ) as HTMLButtonElement;
    tplSubmitBtn.click();
    await flushUi(45);
    expect(host.querySelector(`dialog[aria-label="${t("modal.saveTplAria")}"]`)).toBeTruthy();
    expect(host.querySelector(".toast-host")?.textContent).toContain("Şablon yazılamadı");

    const cancelTplBtn = Array.from(
      host.querySelectorAll(`dialog[aria-label="${t("modal.saveTplAria")}"] button`),
    ).find((b) => b.textContent?.trim() === t("common.cancel")) as HTMLButtonElement;
    cancelTplBtn.click();
    await flushUi(20);

    // FAZ-58: TrashView 2-step purge confirmation
    const trashNav = Array.from(host.querySelectorAll("button.nav-row-btn")).find((b) =>
      b.textContent?.includes(t("sidebar.trash")),
    ) as HTMLButtonElement;
    trashNav.click();
    await flushUi(45);

    const firstPurgeBtn = Array.from(host.querySelectorAll(".clip-list-row button")).find(
      (b) => b.textContent?.trim() === t("trash.purge"),
    ) as HTMLButtonElement;
    firstPurgeBtn.click();
    await flushUi(20);
    // Must NOT call notes_delete on first click!
    expect(mock.calls.some((c) => c.cmd === "notes_delete")).toBe(false);
    expect(host.textContent).toContain(t("trash.purgeConfirmAsk"));

    // B-8: Escape clears pending purge confirmation cleanly
    const trashPane = host.querySelector(`main[aria-label="${t("trash.aria")}"]`) as HTMLElement;
    trashPane.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await flushUi(15);
    expect(host.textContent).not.toContain(t("trash.purgeConfirmAsk"));

    // Click Kalıcı Sil again and confirm
    const firstPurgeBtnAgain = Array.from(host.querySelectorAll(".clip-list-row button")).find(
      (b) => b.textContent?.trim() === t("trash.purge"),
    ) as HTMLButtonElement;
    firstPurgeBtnAgain.click();
    await flushUi(20);

    const confirmYesBtn = Array.from(host.querySelectorAll(".clip-list-row button")).find(
      (b) => b.textContent?.trim() === t("trash.confirmYes"),
    ) as HTMLButtonElement;
    confirmYesBtn.click();
    await flushUi(35);
    expect(mock.calls.some((c) => c.cmd === "notes_delete" && c.args?.id === "trash-urgent")).toBe(
      true,
    );
    // N-5: Focus moves intentionally to trash heading (not dropped arbitrarily) after list empties
    expect(document.activeElement).not.toBe(document.body);

    // FAZ-59 & FAZ-60 in ClipboardView
    const clipsNav = Array.from(host.querySelectorAll("button.nav-row-btn")).find((b) =>
      b.textContent?.includes(t("sidebar.recentClips")),
    ) as HTMLButtonElement;
    clipsNav.click();
    await flushUi(45);

    const studioFinanceBtn = Array.from(host.querySelectorAll(".studio-filter-strip button")).find(
      (b) => b.textContent?.trim() === t("clip.filterFinance"),
    ) as HTMLButtonElement;
    studioFinanceBtn.click();
    await flushUi(25);
    expect(host.querySelectorAll(".clip-list-row").length).toBe(3);

    const studioFilesBtn = Array.from(host.querySelectorAll(".studio-filter-strip button")).find(
      (b) => b.textContent?.trim() === t("clip.filterFiles"),
    ) as HTMLButtonElement;
    studioFilesBtn.click();
    await flushUi(25);
    expect(host.querySelectorAll(".clip-list-row").length).toBe(1);

    const studioCopyPaths = Array.from(host.querySelectorAll(".clip-list-row button")).find(
      (b) => b.textContent?.trim() === t("clip.copyPathsBtn"),
    ) as HTMLButtonElement;
    studioCopyPaths.click();
    await flushUi(35);
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "copy_sensitive_text_to_clipboard" &&
          c.args?.text === "C:\\Belgeler\\rapor.pdf\nD:\\Projeler\\My Folder\\fatura.xlsx",
      ),
    ).toBe(true);
  });

  it("Audit N-1..N-3: Retry failed file resolution, UIPI mouseleave re-arm & files drag prefetch", async () => {
    const mock = installSection9MockTauri({
      uipiManualCopy: true,
      uipiSecretWipeSecs: 10,
      failGetClipContentOnce: true,
    });
    dispose = render(() => <MiniPopup />, host);
    await flushUi(80);

    const panoTopBtn = host.querySelector('[data-testid="popup-pano-btn"]') as HTMLButtonElement;
    expect(panoTopBtn).toBeTruthy();
    panoTopBtn.click();
    await flushUi(25);

    // Isolate the files clip via Dosyalar filter
    const filesFilter = Array.from(host.querySelectorAll(".pano-filter-row button")).find(
      (b) => b.textContent?.trim() === t("clip.filterFiles"),
    ) as HTMLButtonElement;
    filesFilter.click();
    await flushUi(20);

    // N-1: First expand fails once -> exits Loading state & renders Retry button cleanly
    const expandBtn = host.querySelector(
      `button[aria-label="${t("popup.expandBtn")}"]`,
    ) as HTMLButtonElement;
    expandBtn.click();
    await flushUi(45);
    expect(host.textContent).not.toContain(t("common.loading"));
    const retryBtn = Array.from(host.querySelectorAll("button")).find(
      (b) => b.textContent?.trim() === t("common.retry"),
    ) as HTMLButtonElement;
    expect(retryBtn).toBeTruthy();

    // Retry succeeds & reveals real file paths
    retryBtn.click();
    await flushUi(45);
    expect(host.querySelectorAll(".file-path-row").length).toBe(2);

    // N-3: Dragging a prefetched files item carries real file paths cleanly
    let draggedText = "";
    const fileMain = host.querySelector(".p-item-main") as HTMLButtonElement;
    fileMain.dispatchEvent(new FocusEvent("focus", { bubbles: true }));
    await flushUi(20);
    const dragEv = new Event("dragstart", { bubbles: true, cancelable: true });
    Object.defineProperty(dragEv, "dataTransfer", {
      value: {
        setData: (_t: string, val: string) => {
          draggedText = val;
        },
      },
    });
    fileMain.dispatchEvent(dragEv);
    expect(draggedText).toBe("C:\\Belgeler\\rapor.pdf\nD:\\Projeler\\My Folder\\fatura.xlsx");

    // N-2: Hovering UIPI banner pauses auto-hide past 2800ms; mouseleave re-arms 1500ms hide cleanly
    vi.useFakeTimers();
    fileMain.click();
    await vi.advanceTimersByTimeAsync(150);
    const banner = host.querySelector(".uipi-alert-banner") as HTMLElement;
    expect(banner).toBeTruthy();

    banner.dispatchEvent(new MouseEvent("mouseenter", { bubbles: true }));
    await vi.advanceTimersByTimeAsync(3200);
    expect(mock.calls.some((c) => c.cmd === "hide_popup")).toBe(false);

    banner.dispatchEvent(new MouseEvent("mouseleave", { bubbles: true }));
    await vi.advanceTimersByTimeAsync(1600);
    expect(mock.calls.some((c) => c.cmd === "hide_popup")).toBe(true);
  });
});
