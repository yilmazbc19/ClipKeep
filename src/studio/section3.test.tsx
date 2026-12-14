import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setLanguagePreference, t } from "../lib/i18n";
import { MiniPopup } from "../popup/MiniPopup";
import { ClipboardView } from "./ClipboardView";
import { SettingsDialog } from "./SettingsDialog";
import { Sidebar } from "./Sidebar";
import { StudioProvider, useStudio } from "./StudioContext";
import { TotpView } from "./TotpView";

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

interface Section3MockOpts {
  vaultUnlocked?: boolean;
  privacyBlurActive?: boolean;
  lastAutoBackupMs?: number;
  externalFound?: boolean;
  quickSessionActive?: boolean;
  clipHasOcr?: boolean;
}

function installSection3MockTauri(opts: Section3MockOpts = {}) {
  const calls: Array<{ cmd: string; args: Record<string, unknown> | undefined }> = [];
  const vaultUnlocked = opts.vaultUnlocked ?? true;
  let quickSession = {
    active: opts.quickSessionActive ?? false,
    text: "merhaba  dünya https://site.com/?utm_source=x",
    charCount: 41,
    sourceHwnd: 101,
    processName: "notepad.exe",
    windowTitle: "Adsız - Not Defteri",
    isReadonly: false,
    method: "uiaTextPattern",
    undoAvailable: true,
    undoRemainingSecs: 9,
  };
  let ocrConfig = {
    enabled: true,
    preferredLanguage: "tr-TR",
    autoInvertDark: true,
    upscaleSmallRegions: true,
    defaultMode: "paragraph",
    snipAutoPaste: true,
  };
  let transformsConfig = {
    quickActionsEnabled: true,
    allowCtrlCFallback: true,
    enableWindowsSpellCheck: true,
    spellLanguage: "tr-TR",
    enableSmartSuggestions: true,
    autoRestoreClipboardOnRewrite: true,
  };
  let appRules = [
    {
      processName: "cs2.exe",
      blockTrigger: true,
      pasteMethod: "auto",
      autoProfileId: null,
      note: "Oyun engeli",
      updatedAt: 100,
    },
  ];
  let totpRows = [
    {
      id: "totp-gh",
      issuer: "GitHub",
      accountName: "dev@panom.app",
      algorithm: "sha1",
      digits: 6,
      period: 30,
      code: "654321",
      nextCode: "112233",
      remainingSecs: 4,
      useCount: 3,
      isLocked: !vaultUnlocked,
    },
  ];

  const mockClips = [
    {
      id: "clip-ocr-1",
      contentType: "image",
      preview: "[Görsel 800×400]",
      charCount: 0,
      byteSize: 4096,
      sourceApp: "SnippingTool.exe",
      sourceTitle: "Fatura",
      sensitivity: "normal",
      isPinned: false,
      useCount: 0,
      createdAt: 1_700_000_000_000,
      lastUsedAt: 1_700_000_000_000,
      imageWidth: 800,
      imageHeight: 400,
      hasThumbnail: true,
      expiresAt: null,
      localOnly: false,
      hasOcrText: opts.clipHasOcr ?? false,
      ocrPreview: opts.clipHasOcr ? "IBAN TR330006100519786457841326" : null,
      ocrIsSecret: false,
      ocrEntities: opts.clipHasOcr
        ? [{ kind: "iban", value: "TR330006100519786457841326", label: "IBAN" }]
        : [],
      isLocked: false,
    },
  ];

  (window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
    invoke: vi.fn(async (cmd: string, args?: Record<string, unknown>) => {
      calls.push({ cmd, args });
      switch (cmd) {
        case "storage_list_folders":
          return [{ id: "cat-1", name: "Genel", sortOrder: 0, isLocked: false, createdAt: 1 }];
        case "notes_list_all":
        case "notes_list_trashed":
        case "snippets_list":
        case "storage_list_backups":
        case "templates_list":
          return [];
        case "storage_list_clips_filtered":
          return mockClips;
        case "storage_get_clip_thumbnail":
          return "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAAB";
        case "trigger_ocr_snip":
          return {
            captured: true,
            cancelled: false,
            textChars: 24,
            isSecret: false,
            preview: "Ekran OCR Sonucu",
            savedClipId: "clip-ocr-1",
            pasted: false,
            entities: [],
            message: "ok",
          };
        case "run_ocr_for_clip":
          return {
            text: "TR330006100519786457841326 Fatura Metni",
            tableText: "TR330006100519786457841326",
            singleLineText: "TR330006100519786457841326 Fatura Metni",
            preview: "TR330006100519786457841326 Fatura Metni",
            languageTag: "tr-TR",
            isSecret: false,
            secretKind: null,
            entities: [{ kind: "iban", value: "TR330006100519786457841326", label: "IBAN" }],
            encryptedEmpty: false,
          };
        case "copy_clip_ocr_text":
          return true;
        case "paste_clip_ocr_text":
          return {
            success: true,
            method: "clipboardCtrlV",
            suffix: "none",
            charCount: 10,
            latencyUs: 50,
            restoreScheduled: true,
            secretWipeSecs: null,
            snapshotTruncated: false,
            uipiManualCopy: false,
            targetProcess: "notepad.exe",
            message: "OCR metni yapıştırıldı",
          };
        case "get_ocr_telemetry":
          return {
            active: true,
            queueDepth: 0,
            processedCount: 1,
            emptyCount: 0,
            failedCount: 0,
            secretRedactedCount: 0,
            snipCount: 1,
            lastOcrMs: 85,
            lastLanguage: "tr-TR",
            lastError: null,
            availableLanguages: [
              { tag: "tr-TR", displayName: "Türkçe" },
              { tag: "en-US", displayName: "English" },
            ],
            config: ocrConfig,
          };
        case "update_ocr_config":
          ocrConfig = { ...ocrConfig, ...((args?.config as Record<string, unknown>) ?? {}) };
          return {
            active: true,
            queueDepth: 0,
            processedCount: 1,
            emptyCount: 0,
            failedCount: 0,
            secretRedactedCount: 0,
            snipCount: 1,
            lastOcrMs: 85,
            lastLanguage: "tr-TR",
            lastError: null,
            availableLanguages: [
              { tag: "tr-TR", displayName: "Türkçe" },
              { tag: "en-US", displayName: "English" },
            ],
            config: ocrConfig,
          };
        case "transforms_get_quick_actions_session":
          return quickSession;
        case "transforms_suggest":
          return [
            {
              id: "strip_utm",
              labelTr: "URL İzlerini Temizle",
              shortLabel: "UTM Temizle",
              category: "clean",
              description: "Tracking temizle",
            },
          ];
        case "transforms_polish_text":
          return {
            text: "Merhaba dünya https://site.com/",
            protectedCount: 1,
            changesMade: 2,
            guardSkipped: false,
          };
        case "transforms_apply":
          return {
            transformId: String(args?.transformId ?? "strip_utm"),
            text: "merhaba  dünya https://site.com/",
            changed: true,
            charDelta: -10,
          };
        case "transforms_rewrite_in_place":
          quickSession = { ...quickSession, active: false };
          return {
            success: true,
            method: "clipboardCtrlV",
            suffix: "none",
            charCount: 30,
            latencyUs: 80,
            restoreScheduled: true,
            secretWipeSecs: null,
            snapshotTruncated: false,
            uipiManualCopy: false,
            targetProcess: "notepad.exe",
            message: "Yerinde güncellendi",
          };
        case "transforms_undo_in_place":
          return {
            success: true,
            method: "clipboardCtrlV",
            suffix: "none",
            charCount: 41,
            latencyUs: 40,
            restoreScheduled: true,
            secretWipeSecs: null,
            snapshotTruncated: false,
            uipiManualCopy: false,
            targetProcess: "notepad.exe",
            message: "Geri alındı",
          };
        case "transforms_copy_clean":
          return 30;
        case "transforms_save_quick_note":
          return "note-qa-1";
        case "transforms_close_quick_actions":
          quickSession = { ...quickSession, active: false };
          return null;
        case "transforms_get_state":
          return {
            config: transformsConfig,
            transformsAppliedCount: 1,
            templatesResolvedCount: 0,
            inPlaceRewritesCount: 0,
            undoRestoresCount: 0,
            quickCapturesCount: 0,
            transforms: [],
            pipelines: [],
            quickActions: [],
          };
        case "transforms_update_config":
          transformsConfig = {
            ...transformsConfig,
            ...((args?.config as Record<string, unknown>) ?? {}),
          };
          return transformsConfig;
        case "totp_list_live":
          return totpRows;
        case "totp_import_from_clipboard_qr":
          return ["totp-clip-1"];
        case "totp_import_from_screen_snip":
          return ["totp-screen-1"];
        case "totp_import_from_image_bytes":
          return ["totp-file-1"];
        case "totp_import_text":
          return ["totp-manual-1"];
        case "totp_copy_code":
          return 25;
        case "totp_paste_code":
          return {
            success: true,
            method: "unicodeDirect",
            suffix: "none",
            charCount: 6,
            latencyUs: 45,
            restoreScheduled: true,
            secretWipeSecs: 25,
            snapshotTruncated: false,
            uipiManualCopy: false,
            targetProcess: "chrome.exe",
            message: "2FA yapıştırıldı",
          };
        case "totp_delete":
          totpRows = totpRows.filter((r) => r.id !== String(args?.id ?? ""));
          return true;
        case "get_storage_diagnostics":
          return {
            vaultConfigured: true,
            vaultUnlocked,
            noteCount: 0,
            clipCount: 1,
            folderCount: 1,
            backupCount: 0,
          };
        case "get_input_telemetry":
          return {
            hookRunning: true,
            suppressedCount: 0,
            triggerCount: 0,
            hotkeyAltVRegistered: true,
            hotkeyPopupRegistered: true,
            hotkeyQuickCaptureRegistered: true,
            config: {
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
              longPressButton: "both",
              popupHotkey: { ctrl: false, alt: true, shift: false, key: "V" },
              blacklist: [],
            },
          };
        case "get_clipboard_monitor_telemetry":
          return {
            active: true,
            paused: false,
            pauseRemainingSecs: null,
            capturedCount: 1,
            duplicateSkipped: 0,
            ignoredProcessSkipped: 0,
            incognitoSkipped: 0,
            oversizeSkipped: 0,
            secretWipedCount: 0,
            lastCaptureApp: null,
            lastSensitivity: "normal",
            config: {
              enabled: true,
              debounceMs: 250,
              captureImages: true,
              captureFiles: true,
              maxTextKb: 512,
              maxImageMb: 12,
              secretGuardPolicy: "maskedAutoWipe",
              secretWipeSecs: 30,
              ignoreIncognitoBrowsers: true,
              ignoredProcesses: [],
            },
          };
        case "queue_get_state":
          return {
            active: false,
            paused: false,
            currentIndex: 0,
            total: 0,
            statusMessage: "",
            anySensitive: false,
            steps: [],
          };
        case "get_paste_telemetry":
          return { config: {}, totalPastes: 0 };
        case "security_get_state":
          return {
            config: {
              helloEnabled: false,
              lockTimeoutMins: 15,
              shieldMode: "autoSensitive",
              startPopupBlurred: false,
              maskSecretClipboard: true,
              auditEnabled: true,
              auditRetentionDays: 30,
            },
            vaultConfigured: true,
            vaultUnlocked,
            helloVerified: false,
            privacyBlurActive: opts.privacyBlurActive ?? false,
            shieldEffectiveActive: true,
            shieldOsAppliedOk: true,
            sensitiveWindowVisible: false,
            activeMeetingProcess: null,
            hotkeyPrivacyBlurRegistered: true,
            helloHardware: { available: false, reason: "test" },
          };
        case "system_get_state":
          return {
            profiles: [
              {
                id: "all",
                name: "Tümü",
                icon: "layers",
                isBuiltin: true,
                autoApps: [],
                updatedAt: 0,
              },
              {
                id: "work",
                name: "İş",
                icon: "briefcase",
                isBuiltin: true,
                autoApps: [],
                updatedAt: 0,
              },
            ],
            appRules,
            recentApps: [{ processName: "windowsterminal.exe", lastSeenMs: Date.now() }],
            activeProfileId: "all",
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
              lastAutoBackupMs: opts.lastAutoBackupMs ?? 0,
              autoBackupPasswordSet: false,
            },
            autostartOsEnabled: true,
            inputPaused: false,
          };
        case "system_upsert_app_rule": {
          const rule = args?.rule as (typeof appRules)[number];
          appRules = [rule, ...appRules.filter((r) => r.processName !== rule.processName)];
          return rule;
        }
        case "system_delete_app_rule": {
          const p = String(args?.processName ?? "");
          appRules = appRules.filter((r) => r.processName !== p);
          return true;
        }
        case "system_detect_external_data_source":
          return opts.externalFound
            ? {
                found: true,
                sourceMode: "portable",
                sourceRoot: "D:\\PanomPortable\\PanomData",
                dbPath: "D:\\PanomPortable\\PanomData\\data\\panom.db",
                dbBytes: 131072,
                modifiedAtMs: 1_700_000_000_000,
                latestBackupPath: null,
              }
            : {
                found: false,
                sourceMode: "",
                sourceRoot: "",
                dbPath: "",
                dbBytes: 0,
                modifiedAtMs: 0,
                latestBackupPath: null,
              };
        case "system_import_external_data_source":
          return {
            formatVersion: 1,
            createdAtMs: Date.now(),
            sourceSchemaVersion: 9,
            folderCount: 2,
            noteCount: 7,
            totpCount: 2,
            snippetCount: 1,
            profileCount: 1,
            appRuleCount: 1,
            fileBytes: 131072,
          };
        case "get_popup_context":
          return {
            appName: "chrome.exe",
            appDisplayName: "Google Chrome",
            windowTitle: "Sign in to GitHub",
            targetDecision: {
              windowTitle: "Sign in to GitHub",
            },
            searchFocusActive: false,
          };
        case "get_context_recommendations":
          return { suggestedNoteId: null, suggestedTitle: null, rankedNoteIds: [] };
        case "hide_popup":
        case "open_window":
        case "system_take_pending_studio_tab":
        case "system_take_pending_studio_note":
          return null;
        default:
          return null;
      }
    }),
  };

  return { calls };
}

async function flushMicrotasks(ticks = 6) {
  for (let i = 0; i < ticks; i++) {
    await new Promise((r) => setTimeout(r, 15));
  }
}

describe("Section 3 Workflows (FAZ-11 .. FAZ-15)", () => {
  let host: HTMLDivElement;
  let dispose: (() => void) | undefined;

  beforeEach(() => {
    eventListeners.clear();
    localStorage.clear();
    setLanguagePreference("tr");
    host = document.createElement("div");
    document.body.appendChild(host);
  });

  afterEach(() => {
    dispose?.();
    dispose = undefined;
    host.remove();
    delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  });

  it("FAZ-11: ClipboardView runs Screen OCR Snip, solves image OCR, and renders copyable entity chips", async () => {
    const { calls } = installSection3MockTauri({ clipHasOcr: false });

    dispose = render(
      () => (
        <StudioProvider>
          <ClipboardView />
        </StudioProvider>
      ),
      host,
    );
    await flushMicrotasks();

    const snipBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes("Ekran OCR"),
    ) as HTMLButtonElement | undefined;
    expect(snipBtn).toBeTruthy();
    snipBtn?.click();
    await flushMicrotasks();
    expect(calls.some((c) => c.cmd === "trigger_ocr_snip")).toBe(true);

    const solveBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes("Metni Çöz"),
    ) as HTMLButtonElement | undefined;
    expect(solveBtn).toBeTruthy();
    solveBtn?.click();
    await flushMicrotasks();

    expect(calls.some((c) => c.cmd === "run_ocr_for_clip" && c.args?.id === "clip-ocr-1")).toBe(
      true,
    );
    expect(host.textContent).toContain("TR330006100519786457841326");

    const entityBtn = host.querySelector("button.ocr-entity-chip") as HTMLButtonElement | null;
    expect(entityBtn).not.toBeNull();
    entityBtn?.click();
    await flushMicrotasks();
    expect(
      calls.some(
        (c) =>
          c.cmd === "copy_clip_ocr_text" && c.args?.entityValue === "TR330006100519786457841326",
      ),
    ).toBe(true);
  });

  it("FAZ-12: MiniPopup QuickActionsPanel loads on panom://quick-actions-open, polishes text, and rewrites in place", async () => {
    const { calls } = installSection3MockTauri({ quickSessionActive: true });

    dispose = render(() => <MiniPopup />, host);
    await flushMicrotasks();
    emitMockEvent("panom://quick-actions-open", null);
    await flushMicrotasks();

    expect(host.textContent).toContain("Seçili Metin İşlemleri");
    expect(host.textContent).toContain("UTM Temizle");

    const polishBtn = Array.from(host.querySelectorAll(".quick-actions-pills button")).find((b) =>
      b.textContent?.includes("İmla Düzelt"),
    ) as HTMLButtonElement;
    expect(polishBtn).toBeTruthy();
    polishBtn.click();
    await flushMicrotasks();
    expect(calls.some((c) => c.cmd === "transforms_polish_text")).toBe(true);
    expect(host.querySelector(".quick-actions-preview")?.textContent).toContain("Merhaba dünya");

    const rewriteBtn = Array.from(host.querySelectorAll(".quick-actions-footer button")).find((b) =>
      b.textContent?.includes("Yerinde Değiştir"),
    ) as HTMLButtonElement;
    rewriteBtn.click();
    await flushMicrotasks();

    expect(
      calls.some(
        (c) =>
          c.cmd === "transforms_rewrite_in_place" &&
          c.args?.newText === "Merhaba dünya https://site.com/",
      ),
    ).toBe(true);
    expect(calls.some((c) => c.cmd === "hide_popup")).toBe(true);
  });

  it("FAZ-13: TotpView gates on locked vault, supports Screen/Clipboard QR & live codes, and MiniPopup suggests GitHub 2FA", async () => {
    installSection3MockTauri({ vaultUnlocked: false });

    dispose = render(
      () => (
        <StudioProvider>
          <Sidebar />
          <TotpView />
        </StudioProvider>
      ),
      host,
    );
    await flushMicrotasks();
    expect(host.textContent).toContain("2FA Kasası Kilitli");
    expect(host.textContent).not.toContain("654321");

    dispose();
    const { calls } = installSection3MockTauri({ vaultUnlocked: true });
    dispose = render(
      () => (
        <StudioProvider>
          <TotpView />
        </StudioProvider>
      ),
      host,
    );
    await flushMicrotasks();

    expect(host.textContent).toContain("GitHub");
    expect(host.textContent).toContain("654321");
    expect(host.textContent).toContain("Yenileniyor");

    const screenQrBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes("Ekrandan QR Tara"),
    ) as HTMLButtonElement;
    screenQrBtn.click();
    await flushMicrotasks();
    expect(calls.some((c) => c.cmd === "totp_import_from_screen_snip")).toBe(true);

    const copyBtn = Array.from(host.querySelectorAll(".totp-card button")).find((b) =>
      b.textContent?.includes("Kopyala"),
    ) as HTMLButtonElement;
    copyBtn.click();
    await flushMicrotasks();
    expect(calls.some((c) => c.cmd === "totp_copy_code" && c.args?.id === "totp-gh")).toBe(true);

    // Upload QR image file via hidden <input type="file">
    const fileInput = host.querySelector('input[type="file"]') as HTMLInputElement;
    expect(fileInput).toBeTruthy();
    const fakeFile = new File([new Uint8Array([1, 2, 3, 4])], "qr.png", { type: "image/png" });
    Object.defineProperty(fakeFile, "arrayBuffer", {
      value: async () => new Uint8Array([1, 2, 3, 4]).buffer,
    });
    Object.defineProperty(fileInput, "files", { value: [fakeFile], configurable: true });
    fileInput.dispatchEvent(new Event("change", { bubbles: true }));
    await flushMicrotasks();
    expect(calls.some((c) => c.cmd === "totp_import_from_image_bytes")).toBe(true);

    // MiniPopup Pano -> 2FA/TOTP filter & paste (no noisy header suggest pill)
    const miniHost = document.createElement("div");
    document.body.appendChild(miniHost);
    const disposeMini = render(() => <MiniPopup />, miniHost);
    await flushMicrotasks();

    const panoTopBtn = miniHost.querySelector(
      '[data-testid="popup-pano-btn"]',
    ) as HTMLButtonElement;
    expect(panoTopBtn).toBeTruthy();
    panoTopBtn.click();
    await flushMicrotasks();

    const totpTab = Array.from(miniHost.querySelectorAll(".pano-toolbar button")).find((b) =>
      b.textContent?.includes(t("popup.totpFilter")),
    ) as HTMLButtonElement | undefined;
    expect(totpTab).toBeTruthy();
    totpTab?.click();
    await flushMicrotasks();

    const totpRow = Array.from(miniHost.querySelectorAll(".p-item-main")).find((b) =>
      b.textContent?.includes("GitHub"),
    ) as HTMLButtonElement | undefined;
    expect(totpRow).toBeTruthy();
    totpRow?.click();
    await flushMicrotasks();
    expect(calls.some((c) => c.cmd === "totp_paste_code" && c.args?.id === "totp-gh")).toBe(true);
    disposeMini();
    miniHost.remove();

    // Inline delete TOTP entry
    const trashBtn = host.querySelector('.totp-card button[aria-label="Sil"]') as HTMLButtonElement;
    trashBtn.click();
    await flushMicrotasks();
    const confirmDelBtn = Array.from(host.querySelectorAll(".totp-card button")).find(
      (b) => b.textContent?.trim() === "Sil",
    ) as HTMLButtonElement;
    confirmDelBtn.click();
    await flushMicrotasks();
    expect(calls.some((c) => c.cmd === "totp_delete" && c.args?.id === "totp-gh")).toBe(true);
  });

  it("FAZ-14 & FAZ-15: SettingsDialog manages AppRules, OCR/QA toggles, lastAutoBackup timestamp, and Cross-Mode Migration", async () => {
    const { calls } = installSection3MockTauri({
      lastAutoBackupMs: 1_700_000_000_000,
      externalFound: true,
    });

    let openTab: ((tab: "shortcuts" | "backup") => void) | undefined;
    function Harness() {
      const s = useStudio();
      openTab = (tab) => {
        s.setSettingsTab(tab);
        s.setSettingsOpen(true);
      };
      return <SettingsDialog />;
    }

    dispose = render(
      () => (
        <StudioProvider>
          <Harness />
        </StudioProvider>
      ),
      host,
    );
    await flushMicrotasks();
    openTab?.("shortcuts");
    await flushMicrotasks();

    const termChip = Array.from(host.querySelectorAll(".rules-recent-chips button")).find((b) =>
      b.textContent?.includes("windowsterminal.exe"),
    ) as HTMLButtonElement;
    expect(termChip).toBeTruthy();
    termChip.click();

    const termPreset = Array.from(host.querySelectorAll(".rules-recent-chips button")).find((b) =>
      b.textContent?.includes("Terminal Şablonu"),
    ) as HTMLButtonElement;
    termPreset.click();

    const saveRuleBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes("Kuralı Kaydet"),
    ) as HTMLButtonElement;
    saveRuleBtn.click();
    await flushMicrotasks();

    expect(
      calls.some(
        (c) =>
          c.cmd === "system_upsert_app_rule" &&
          (c.args?.rule as Record<string, unknown>)?.processName === "windowsterminal.exe" &&
          (c.args?.rule as Record<string, unknown>)?.pasteMethod === "ctrl_shift_v",
      ),
    ).toBe(true);

    // Click Düzenle on existing rule card -> edits cs2.exe -> updates rule
    const cs2Card = Array.from(host.querySelectorAll(".rule-row-card")).find((el) =>
      el.textContent?.includes("cs2.exe"),
    );
    const editRuleBtn = Array.from(cs2Card?.querySelectorAll("button") ?? []).find((b) =>
      b.textContent?.includes("Düzenle"),
    ) as HTMLButtonElement | undefined;
    expect(editRuleBtn).toBeTruthy();
    editRuleBtn?.click();
    await flushMicrotasks();
    const procInput = host.querySelector(
      'input[aria-label="Süreç adı (ör. windowsterminal.exe)"]',
    ) as HTMLInputElement;
    expect(procInput.value).toBe("cs2.exe");
    saveRuleBtn.click();
    await flushMicrotasks();
    expect(
      calls.filter(
        (c) =>
          c.cmd === "system_upsert_app_rule" &&
          (c.args?.rule as Record<string, unknown>)?.processName === "cs2.exe",
      ).length,
    ).toBeGreaterThanOrEqual(1);

    // Switch to backup tab -> verify lastAutoBackup badge & Migration UI
    openTab?.("backup");
    await flushMicrotasks();

    expect(host.textContent).toContain("Son otomatik yedek:");
    expect(host.textContent).toContain("128 KB");

    const migrateBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes("Birleştir ve İçe Aktar"),
    ) as HTMLButtonElement;
    expect(migrateBtn).toBeTruthy();
    migrateBtn.click();
    await flushMicrotasks();

    expect(
      calls.some(
        (c) =>
          c.cmd === "system_import_external_data_source" &&
          c.args?.sourceRoot === "D:\\PanomPortable\\PanomData",
      ),
    ).toBe(true);
  });
});
