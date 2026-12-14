import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { QueueHud } from "../hud/QueueHud";
import { setLanguagePreference, t } from "../lib/i18n";
import {
  extractDigitsOnlyPhone,
  extractHexColor,
  hexToRgbString,
  stripIbanSpaces,
} from "../lib/panomEngines";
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
  emit: vi.fn(async () => {}),
}));

interface Section8MockOpts {
  domainMatch?: boolean;
  snapshotDomainMatch?: boolean;
  truncatedUrlClip?: boolean;
  failNotesUpsert?: boolean;
  totpRecords?: Array<{
    id: string;
    issuer: string;
    accountName: string;
    digits: number;
    period: number;
    algorithm: string;
    code: string;
    remainingSecs: number;
    isLocked: boolean;
  }>;
}

function installSection8MockTauri(opts: Section8MockOpts = {}) {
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
  ];

  const notes = [
    {
      id: "note-plain",
      folderId: "fld-1",
      title: "İletişim Şablonu",
      category: "fld-1",
      preview: "Merhaba Ekip",
      isPinned: true,
      isFavorite: false,
      isLocked: false,
      targetDomains: [],
      tags: [],
      useCount: 0,
      createdAt: 100,
      updatedAt: 100,
    },
    {
      id: "note-bank",
      folderId: "fld-1",
      title: "Garanti Hesap",
      category: "fld-1",
      preview: "TR33 0006 1005 1978 6457 8413 26",
      isPinned: false,
      isFavorite: false,
      isLocked: false,
      targetDomains: ["garantibbva.com.tr"],
      tags: ["todo"],
      useCount: 0,
      createdAt: 101,
      updatedAt: 101,
    },
    {
      id: "note-secret",
      folderId: "fld-1",
      title: "API Gizli",
      category: "fld-1",
      preview: "sk-live-999",
      isPinned: false,
      isFavorite: false,
      isLocked: false,
      targetDomains: [],
      tags: [],
      useCount: 0,
      createdAt: 99,
      updatedAt: 99,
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
    "note-plain": [
      {
        id: "blk-p1",
        noteId: "note-plain",
        blockOrder: 0,
        blockType: "text",
        label: "İçerik",
        content: "Merhaba Ekip",
        isLocked: false,
        isChecked: null,
        updatedAt: 100,
      },
    ],
    "note-bank": [
      {
        id: "blk-b1",
        noteId: "note-bank",
        blockOrder: 0,
        blockType: "iban",
        label: "IBAN",
        content: "TR33 0006 1005 1978 6457 8413 26",
        isLocked: false,
        isChecked: null,
        updatedAt: 101,
      },
      {
        id: "blk-b2",
        noteId: "note-bank",
        blockOrder: 1,
        blockType: "todo",
        label: "Onay",
        content: "Dekont yükle",
        isLocked: false,
        isChecked: false,
        updatedAt: 101,
      },
    ],
    "note-secret": [
      {
        id: "blk-s1",
        noteId: "note-secret",
        blockOrder: 0,
        blockType: "secret",
        label: "Anahtar",
        content: "sk-live-secret-key",
        isLocked: true,
        isChecked: null,
        updatedAt: 99,
      },
    ],
  };

  const clips = [
    {
      id: "clip-hex",
      contentType: "text",
      preview: "#2563EB",
      charCount: 7,
      byteSize: 7,
      sourceApp: "figma.exe",
      sourceTitle: "Palette",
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
      isContentTruncated: Boolean(opts.truncatedUrlClip),
    },
    {
      id: "clip-iban",
      contentType: "iban",
      preview: "TR33 0006 1005 1978 6457 8413 26",
      charCount: 32,
      byteSize: 32,
      sourceApp: "chrome.exe",
      sourceTitle: "Bank",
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
      isContentTruncated: Boolean(opts.truncatedUrlClip),
    },
    {
      id: "clip-phone",
      contentType: "text",
      preview: "+90 (555) 123-4567",
      charCount: 18,
      byteSize: 18,
      sourceApp: "whatsapp.exe",
      sourceTitle: "Contact",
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
      isContentTruncated: Boolean(opts.truncatedUrlClip),
    },
    {
      id: "clip-img-ocr",
      contentType: "image",
      preview: "Fatura PNG",
      charCount: 0,
      byteSize: 4096,
      sourceApp: "snippingtool.exe",
      sourceTitle: "Dekont",
      sensitivity: "normal",
      isPinned: false,
      useCount: 0,
      createdAt: 10002,
      lastUsedAt: 10002,
      imageWidth: 640,
      imageHeight: 400,
      hasThumbnail: false,
      expiresAt: null,
      localOnly: false,
      hasOcrText: true,
      ocrPreview: "Fatura No: INV-2026\nTR330006100519786457841326",
      ocrIsSecret: false,
      ocrEntities: [{ kind: "iban", label: "IBAN", value: "TR330006100519786457841326" }],
      isLocked: false,
      isContentTruncated: false,
    },
    {
      id: "clip-url",
      contentType: "url",
      preview: "https://example.com/offer?utm_source=x",
      charCount: 38,
      byteSize: 38,
      sourceApp: "chrome.exe",
      sourceTitle: "Browser",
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
      isContentTruncated: Boolean(opts.truncatedUrlClip),
    },
  ];

  let snippets = [
    {
      id: "snip-existing",
      trigger: ";mevcut",
      expansion: "Başka metin",
      label: "mevcut",
      folderId: null,
      isSecret: false,
      enabled: true,
      useCount: 2,
      createdAt: 10,
      updatedAt: 10,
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
        return blocksByNote[String(args?.noteId ?? "")] ?? [];
      case "storage_list_clips_filtered":
        return clips;
      case "snippets_list":
        return snippets;
      case "snippets_upsert": {
        const inp = args?.input as { trigger: string; expansion: string; id?: string | null };
        const id = inp.id ?? `snip-${calls.length}`;
        snippets = [
          ...snippets.filter((x) => x.id !== id),
          {
            id,
            trigger: inp.trigger,
            expansion: inp.expansion,
            label: inp.trigger.slice(1),
            folderId: null,
            isSecret: false,
            enabled: true,
            useCount: 0,
            createdAt: 20,
            updatedAt: 20,
          },
        ];
        return id;
      }
      case "snippets_delete":
        snippets = snippets.filter((x) => x.id !== String(args?.id ?? ""));
        return true;
      case "notes_toggle_pin":
      case "storage_toggle_pin":
      case "storage_delete_clip":
      case "notes_trash":
      case "notes_restore_trashed":
      case "notes_update_block":
      case "notes_save_version":
      case "copy_sensitive_text_to_clipboard":
      case "hide_popup":
      case "system_set_ui_locale":
        return true;
      case "notes_upsert":
        if (opts.failNotesUpsert) {
          throw new Error("DB write error");
        }
        return `note-new-${calls.length}`;
      case "storage_get_clip_content":
        if (String(args?.id ?? "") === "clip-url" && opts.truncatedUrlClip) {
          return "https://example.com/offer?utm_source=x&fbclid=FULLLONG999";
        }
        return null;
      case "storage_create_note_block":
        return `blk-new-${calls.length}`;
      case "run_ocr_for_clip":
        return {
          text: "Fatura No: INV-2026\nTR330006100519786457841326",
          tableText: "",
          singleLineText: "Fatura No: INV-2026 TR330006100519786457841326",
          preview: "Fatura No: INV-2026",
          languageTag: "tr",
          isSecret: false,
          secretKind: null,
          entities: [{ kind: "iban", label: "IBAN", value: "TR330006100519786457841326" }],
          encryptedEmpty: false,
        };
      case "paste_item":
        return {
          success: true,
          method: "clipboardCtrlV",
          suffix: "none",
          charCount: 10,
          latencyUs: 300,
          restoreScheduled: true,
          secretWipeSecs: null,
          message: "Yapıştırıldı",
        };
      case "get_popup_context":
        return {
          processName: opts.domainMatch || opts.snapshotDomainMatch ? "chrome.exe" : "notepad.exe",
          windowTitle: opts.domainMatch
            ? "garantibbva.com.tr - İnternet Şubesi"
            : opts.snapshotDomainMatch
              ? "Web Tarayıcı"
              : "Adsız",
          activeDomain: opts.domainMatch ? "garantibbva.com.tr" : "",
          targetDecision: opts.domainMatch
            ? {
                windowTitle: "garantibbva.com.tr - İnternet Şubesi",
                domain: "garantibbva.com.tr",
                processName: "chrome.exe",
              }
            : {
                windowTitle: opts.snapshotDomainMatch ? "Web Tarayıcı" : "Adsız",
                processName: opts.snapshotDomainMatch ? "chrome.exe" : "notepad.exe",
              },
          searchFocusActive: false,
          isProtectedApp: false,
        };
      case "get_context_recommendations":
        if (opts.domainMatch) {
          return {
            recommended: [{ itemType: "note", itemId: "note-bank", score: 100 }],
          };
        }
        if (opts.snapshotDomainMatch) {
          return {
            snapshot: {
              domain: "sub.garantibbva.com.tr",
              registrableDomain: "garantibbva.com.tr",
              appFamily: "browser",
            },
            recommended: [],
          };
        }
        return { recommended: [] };
      case "queue_get_state":
        return {
          active: true,
          paused: false,
          currentIndex: 0,
          total: 2,
          completedCount: 0,
          canUndoLastStep: false,
          anySensitive: false,
          sourceNoteId: "note-bank",
          sourceTitle: "Garanti Hesap",
          domainHint: null,
          targetHwnd: 123,
          targetProcess: "chrome.exe",
          statusMessage: "",
          steps: [
            {
              index: 0,
              label: "IBAN",
              maskedPreview: "TR33...",
              isSensitive: false,
              done: false,
              skipped: false,
              active: true,
              flowHint: "Tab",
            },
            {
              index: 1,
              label: "Onay",
              maskedPreview: "Dekont",
              isSensitive: false,
              done: false,
              skipped: false,
              active: false,
              flowHint: "Enter",
            },
          ],
        };
      case "get_storage_diagnostics":
        return {
          sqliteVersion: "3.46.0",
          cipherSuite: "XChaCha20-Poly1305",
          strictDefensiveWal: true,
          schemaVersion: 12,
          dbBytes: 1024 * 1024,
          blobsBytes: 512 * 1024,
          clipboardCount: clips.length,
          lockedBlocksCount: 0,
          ramPublicDocs: 3,
          ramVaultDocs: 0,
          localDekRamLocked: false,
          localDekProvider: "dpapi",
          vaultConfigured: true,
          vaultUnlocked: true,
          vaultAutoLockRemainingSecs: null,
          failedUnlockAttempts: 0,
          quickCheckOk: true,
          lastSearchUs: 5,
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
          secretMaskedCount: 0,
          secretZeroTraceCount: 0,
          imageCapturedCount: 1,
          filesCapturedCount: 0,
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
      case "transforms_get_quick_actions_session":
        return { active: false, text: "", detectedTypes: [] };
      case "totp_list_live":
        return opts.totpRecords ?? [];
      case "notes_list_trashed":
      case "storage_list_backups":
      case "templates_list":
        return [];
      case "system_take_pending_studio_note":
      case "system_take_pending_studio_tab":
        return null;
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

function setInput(el: HTMLInputElement, val: string) {
  el.value = val;
  el.dispatchEvent(new Event("input", { bubbles: true }));
}

describe("Section 8 Feature & Performance Verification (FAZ-46 .. FAZ-55)", () => {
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
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it("FAZ-46 + FAZ-51 + FAZ-52 + FAZ-53: Streamlined Mini Pano without suggest-band clutter, color/IBAN/phone actions, slash palette & fav manage", async () => {
    // Streamlined MiniPopup: keeps Pano + Close, omits topbar clutter & context-suggest-band even on domainMatch
    const mock = installSection8MockTauri({ domainMatch: true });
    dispose = render(() => <MiniPopup />, host);
    await flushUi(80);

    expect(host.querySelector(".context-suggest-band")).toBeNull();
    const topActionTexts = Array.from(host.querySelectorAll(".popup-top-actions button")).map(
      (b) => b.textContent?.trim() || b.getAttribute("aria-label") || "",
    );
    expect(topActionTexts).toEqual([
      t("popup.quickNoteShortBtn"),
      t("popup.panoCat"),
      t("popup.mainStudioBtn"),
      t("common.close"),
    ]);

    const panoTopBtn = host.querySelector('[data-testid="popup-pano-btn"]') as HTMLButtonElement;
    expect(panoTopBtn).toBeTruthy();
    panoTopBtn.click();
    await flushUi(25);

    expect(host.querySelector(".context-suggest-band")).toBeNull();

    // FAZ-51: #2563EB color swatch + RGB quick action button + IBAN/Tel buttons
    expect(host.querySelector(".color-swatch")).toBeTruthy();
    const rgbActionBtn = Array.from(host.querySelectorAll("button.p-clip-action-btn")).find(
      (b) => b.textContent?.trim() === "RGB",
    ) as HTMLButtonElement;
    expect(rgbActionBtn).toBeTruthy();
    rgbActionBtn.click();
    await flushUi(30);
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "paste_item" &&
          (c.args?.input as Record<string, unknown> | undefined)?.text === "rgb(37, 99, 235)",
      ),
    ).toBe(true);

    // FAZ-53: Fav strip right-click removes pinned favorite cleanly
    const favChip = host.querySelector("button.fav-chip") as HTMLButtonElement;
    expect(favChip).toBeTruthy();
    expect(favChip.textContent).toContain("İletişim Şablonu");
    favChip.dispatchEvent(
      new MouseEvent("contextmenu", { bubbles: true, clientX: 20, clientY: 20 }),
    );
    await flushUi(20);
    const favRemoveBtn = Array.from(host.querySelectorAll(".ctx-menu button.ctx-item")).find((b) =>
      b.textContent?.includes(t("popup.favRemoveBtn")),
    ) as HTMLButtonElement;
    expect(favRemoveBtn).toBeTruthy();
    favRemoveBtn.click();
    await flushUi(35);
    expect(mock.calls.some((c) => c.cmd === "notes_toggle_pin" && c.args?.pinned === false)).toBe(
      true,
    );
    expect(host.querySelector("button.fav-chip")).toBeNull();

    // FAZ-52: Clicking "/" slash button opens clickable slash chips and /resim filters images only
    const slashToggle = host.querySelector(
      `button[aria-label="${t("popup.slashBtnAria")}"]`,
    ) as HTMLButtonElement;
    expect(slashToggle).toBeTruthy();
    slashToggle.click();
    await flushUi(20);
    const imgChip = Array.from(host.querySelectorAll(".slash-palette button.slash-chip")).find(
      (b) => b.textContent?.includes("/resim"),
    ) as HTMLButtonElement;
    expect(imgChip).toBeTruthy();
    imgChip.click();
    await flushUi(30);
    expect(host.textContent).toContain("Fatura No: INV-2026");
    expect(host.textContent).not.toContain("#2563EB");

    // FAZ-52: /todo filters only notes containing todo blocks
    const searchInput = host.querySelector(
      `input[placeholder="${t("popup.searchPlaceholder")}"]`,
    ) as HTMLInputElement;
    setInput(searchInput, "/todo");
    await flushUi(30);
    expect(host.textContent).toContain("Garanti Hesap");
    expect(host.textContent).not.toContain("Fatura No: INV-2026");

    // FAZ-47: Locked/secret notes must block dragging while plain unlocked clips allow text/plain drag
    setInput(searchInput, "API Gizli");
    await flushUi(25);
    const secretNoteMain = Array.from(host.querySelectorAll("button.p-item-main")).find((b) =>
      b.textContent?.includes("API Gizli"),
    ) as HTMLButtonElement;
    expect(secretNoteMain?.draggable).toBe(false);
  });

  it("FAZ-47 + FAZ-48 + FAZ-50: Studio drag protection, ;snippet editor with conflict check, variable chips & preview", async () => {
    const mock = installSection8MockTauri({});
    dispose = render(() => <StudioApp />, host);
    await flushUi(80);

    // FAZ-47 (updated M-5): In view mode, normal note has draggable .block-drag-grip handle; whole card stays text-selectable; secret note omits drag grip
    const normalBlock = host.querySelector("article.block-card") as HTMLElement;
    expect(normalBlock?.getAttribute("draggable")).toBeNull();
    const normalGrip = host.querySelector("button.block-drag-grip") as HTMLButtonElement;
    expect(normalGrip?.draggable).toBe(true);

    // Switch to secret note and verify drag grip is absent
    const secretNoteRow = Array.from(host.querySelectorAll("button.note-row")).find((b) =>
      b.textContent?.includes("API Gizli"),
    ) as HTMLButtonElement;
    secretNoteRow.click();
    await flushUi(30);
    expect(host.querySelector("button.block-drag-grip")).toBeNull();

    // Switch back to plain note and enter Edit mode
    const plainNoteRow = Array.from(host.querySelectorAll("button.note-row")).find((b) =>
      b.textContent?.includes("İletişim Şablonu"),
    ) as HTMLButtonElement;
    plainNoteRow.click();
    await flushUi(30);

    const editBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("common.edit")),
    ) as HTMLButtonElement;
    editBtn.click();
    await flushUi(30);

    // FAZ-50: Click + Tarih & + Alan Sor chips to insert template tags & verify live preview
    const dateChip = Array.from(host.querySelectorAll("button.tpl-chip-btn")).find((b) =>
      b.textContent?.includes(t("ws.tplChipDate")),
    ) as HTMLButtonElement;
    expect(dateChip).toBeTruthy();
    dateChip.click();
    await flushUi(20);

    const promptChip = Array.from(host.querySelectorAll("button.tpl-chip-btn")).find((b) =>
      b.textContent?.includes(t("ws.tplChipPrompt")),
    ) as HTMLButtonElement;
    promptChip.click();
    await flushUi(20);

    const fieldInput = host.querySelector(
      `input[aria-label="${t("ws.tplPromptFieldAria")}"]`,
    ) as HTMLInputElement;
    setInput(fieldInput, "Müşteri");
    await flushUi(10);
    const insertBtn = Array.from(host.querySelectorAll(".tpl-prompt-inline button")).find((b) =>
      b.textContent?.includes(t("ws.tplInsertBtn")),
    ) as HTMLButtonElement;
    insertBtn.click();
    await flushUi(25);

    const editorTextarea = host.querySelector("textarea.block-editor") as HTMLTextAreaElement;
    expect(editorTextarea.value).toContain("{{bugün}}");
    expect(editorTextarea.value).toContain("{{girdi:Müşteri}}");
    expect(host.querySelector(".tpl-live-preview")?.textContent).toContain("[Müşteri]");

    // FAZ-48: Conflicting snippet ";mevcut" warns & disables Save Snippet button
    const snipInput = host.querySelector(
      `input[aria-label="${t("ws.snippetTriggerAria")}"]`,
    ) as HTMLInputElement;
    const applySnipBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("ws.snippetApplyBtn")),
    ) as HTMLButtonElement;
    setInput(snipInput, ";mevcut");
    await flushUi(20);
    expect(host.textContent).toContain(t("ws.snippetConflictBadge"));
    expect(applySnipBtn.disabled).toBe(true);

    // Unique snippet ";imza" calls snippets_upsert & clearing deletes it
    setInput(snipInput, "imza");
    await flushUi(15);
    expect(applySnipBtn.disabled).toBe(false);
    applySnipBtn.click();
    await flushUi(35);
    const upsertSnip = mock.calls.find((c) => c.cmd === "snippets_upsert");
    expect((upsertSnip?.args?.input as Record<string, unknown>)?.trigger).toBe(";imza");

    setInput(snipInput, "");
    await flushUi(15);
    applySnipBtn.click();
    await flushUi(35);
    expect(mock.calls.some((c) => c.cmd === "snippets_delete")).toBe(true);
  });

  it("FAZ-49: QueueHud renders live pipeline flow summary across queued steps", async () => {
    installSection8MockTauri({});
    dispose = render(() => <QueueHud />, host);
    await flushUi(60);

    const pipeline = host.querySelector(".hud-pipeline-strip");
    expect(pipeline).toBeTruthy();
    expect(pipeline?.textContent).toContain("1.IBAN [Tab]");
    expect(pipeline?.textContent).toContain("2.Onay [Enter]");
  });

  it("FAZ-51 + FAZ-54 + FAZ-55: Smart helpers, clipboard/note 4.5s Undo toast & OCR -> Note", async () => {
    // Pure zero-bloat formatter edge checks (FAZ-51)
    expect(extractHexColor(" #2563eb ")).toBe("#2563EB");
    expect(hexToRgbString("#2563EB")).toBe("rgb(37, 99, 235)");
    expect(stripIbanSpaces("tr33 0006 1005 1978 6457 8413 26")).toBe("TR330006100519786457841326");
    expect(extractDigitsOnlyPhone("+90 (555) 123-4567")).toBe("+905551234567");
    expect(extractDigitsOnlyPhone("https://a.com/1234567")).toBeNull();

    const mock = installSection8MockTauri({});
    dispose = render(() => <StudioApp />, host);
    await flushUi(80);

    // FAZ-54 Note Trash -> Undo action button calls notes_restore_trashed
    const plainNoteRow = Array.from(host.querySelectorAll("button.note-row")).find((b) =>
      b.textContent?.includes("İletişim Şablonu"),
    ) as HTMLButtonElement;
    plainNoteRow.dispatchEvent(
      new MouseEvent("contextmenu", { bubbles: true, clientX: 30, clientY: 30 }),
    );
    await flushUi(20);
    const trashCtxBtn = Array.from(host.querySelectorAll(".ctx-menu button.ctx-item")).find((b) =>
      b.textContent?.includes(t("common.delete")),
    ) as HTMLButtonElement;
    trashCtxBtn.click();
    await flushUi(45);

    const undoNoteBtn = Array.from(host.querySelectorAll(".toast-item button")).find((b) =>
      b.textContent?.includes(t("toast.undo")),
    ) as HTMLButtonElement;
    expect(undoNoteBtn).toBeTruthy();
    undoNoteBtn.click();
    await flushUi(35);
    expect(mock.calls.some((c) => c.cmd === "notes_restore_trashed")).toBe(true);

    // Open Clipboard view -> test FAZ-51 RGB copy, FAZ-55 OCR -> Note, and FAZ-54 Undo Clip Delete
    const clipsNavBtn = Array.from(host.querySelectorAll("button.nav-row-btn")).find((b) =>
      b.textContent?.includes(t("sidebar.recentClips")),
    ) as HTMLButtonElement;
    clipsNavBtn.click();
    await flushUi(45);

    expect(host.querySelector(".color-swatch")).toBeTruthy();
    const rgbStudioBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("smart.copyRgb")),
    ) as HTMLButtonElement;
    expect(rgbStudioBtn).toBeTruthy();
    rgbStudioBtn.click();
    await flushUi(25);
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "copy_sensitive_text_to_clipboard" &&
          c.args?.text === "rgb(37, 99, 235)" &&
          c.args?.sensitive === false,
      ),
    ).toBe(true);

    // FAZ-55: OCR -> Note creates note with OCR text + entity blocks
    const ocrToNoteBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("ocr.saveAsNoteBtn")),
    ) as HTMLButtonElement;
    expect(ocrToNoteBtn).toBeTruthy();
    ocrToNoteBtn.click();
    await flushUi(45);
    expect(mock.calls.some((c) => c.cmd === "notes_upsert")).toBe(true);
    expect(
      mock.calls.filter((c) => c.cmd === "storage_create_note_block").length,
    ).toBeGreaterThanOrEqual(2);

    // FAZ-54: Clip delete -> hides immediately WITHOUT calling storage_delete_clip yet; Undo restores cleanly!
    vi.useFakeTimers();
    const delButtons = Array.from(host.querySelectorAll(".clip-list-row button")).filter(
      (b) => b.textContent?.trim() === t("common.delete"),
    ) as HTMLButtonElement[];
    expect(delButtons.length).toBe(5);
    delButtons[0].click();
    await vi.advanceTimersByTimeAsync(100);

    expect(host.querySelectorAll(".clip-list-row").length).toBe(4);
    expect(mock.calls.some((c) => c.cmd === "storage_delete_clip")).toBe(false);

    const undoClipBtn = Array.from(host.querySelectorAll(".toast-item button")).find((b) =>
      b.textContent?.includes(t("toast.undo")),
    ) as HTMLButtonElement;
    expect(undoClipBtn).toBeTruthy();
    undoClipBtn.click();
    await vi.advanceTimersByTimeAsync(100);
    expect(host.querySelectorAll(".clip-list-row").length).toBe(5);

    // Now delete second time and let 4500ms expire -> commits real storage_delete_clip!
    const delButtons2 = Array.from(host.querySelectorAll(".clip-list-row button")).filter(
      (b) => b.textContent?.trim() === t("common.delete"),
    ) as HTMLButtonElement[];
    delButtons2[0].click();
    await vi.advanceTimersByTimeAsync(4600);
    expect(mock.calls.some((c) => c.cmd === "storage_delete_clip")).toBe(true);
  });

  it("Audit M-4, G-1, G-3, I-1: /sifre+TOTP, aliases, fav ×, truncated URL & clean header without suggest band", async () => {
    const mock = installSection8MockTauri({
      snapshotDomainMatch: true,
      truncatedUrlClip: true,
      totpRecords: [
        {
          id: "totp-gh",
          issuer: "GitHub",
          accountName: "dev@example.com",
          digits: 6,
          period: 30,
          algorithm: "SHA1",
          code: "654321",
          remainingSecs: 22,
          isLocked: false,
        },
      ],
    });
    dispose = render(() => <MiniPopup />, host);
    await flushUi(80);

    const panoTopBtn = host.querySelector('[data-testid="popup-pano-btn"]') as HTMLButtonElement;
    expect(panoTopBtn).toBeTruthy();
    panoTopBtn.click();
    await flushUi(25);

    expect(host.querySelector(".context-suggest-btn")).toBeNull();

    // I-1: Phone action button uses localized smart.phoneShort ("Tel" in tr, "Tél" in fr)
    const telBtn = Array.from(host.querySelectorAll("button.p-clip-action-btn")).find(
      (b) => b.textContent?.trim() === t("smart.phoneShort"),
    );
    expect(telBtn).toBeTruthy();

    // G-1: Clicking URL button on truncated clip resolves full text via storage_get_clip_content first
    const urlBtn = Array.from(host.querySelectorAll("button.p-clip-action-btn")).find(
      (b) => b.textContent?.trim() === "URL",
    ) as HTMLButtonElement;
    expect(urlBtn).toBeTruthy();
    urlBtn.click();
    await flushUi(45);
    expect(
      mock.calls.some((c) => c.cmd === "storage_get_clip_content" && c.args?.id === "clip-url"),
    ).toBe(true);
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "paste_item" &&
          (c.args?.input as Record<string, unknown>)?.text === "https://example.com/offer",
      ),
    ).toBe(true);

    // G-3: Inline × button unpins favorite chip directly
    const unpinBtn = host.querySelector(".fav-unpin-btn") as HTMLButtonElement;
    expect(unpinBtn).toBeTruthy();
    unpinBtn.click();
    await flushUi(35);
    expect(
      mock.calls.some((c) => c.cmd === "notes_toggle_pin" && c.args?.id === "note-plain"),
    ).toBe(true);

    // M-4: Bare "/" opens slash palette without blanking list; "/sifre" includes TOTP; "/image" alias matches image clip
    const searchInput = host.querySelector(".search-box input") as HTMLInputElement;
    setInput(searchInput, "/");
    await flushUi(25);
    expect(host.querySelector(".slash-palette")).toBeTruthy();
    expect(host.querySelectorAll(".p-item").length).toBeGreaterThan(0);

    setInput(searchInput, "/sifre");
    await flushUi(25);
    expect(host.textContent).toContain("654321");

    setInput(searchInput, "/image");
    await flushUi(25);
    expect(host.textContent).toContain("Fatura No: INV-2026");
    expect(host.textContent).not.toContain("#2563EB");
  });

  it("Audit M-3, M-5, G-4, H-03: Block drag grip, snippet body update, syntax check & 2FA account picker", async () => {
    const mock = installSection8MockTauri({
      totpRecords: [
        {
          id: "totp-cf",
          issuer: "Cloudflare",
          accountName: "ops@example.com",
          digits: 6,
          period: 30,
          algorithm: "SHA1",
          code: "112233",
          remainingSecs: 18,
          isLocked: false,
        },
        {
          id: "totp-aws",
          issuer: "AWS",
          accountName: "root@example.com",
          digits: 6,
          period: 30,
          algorithm: "SHA1",
          code: "998877",
          remainingSecs: 18,
          isLocked: false,
        },
      ],
    });
    dispose = render(() => <StudioApp />, host);
    await flushUi(80);

    // M-5: View-mode block-card is NOT whole-card draggable; .block-drag-grip IS draggable
    const card = host.querySelector("article.block-card") as HTMLElement;
    expect(card).toBeTruthy();
    expect(card.getAttribute("draggable")).toBeNull();
    const grip = host.querySelector("button.block-drag-grip") as HTMLButtonElement;
    expect(grip).toBeTruthy();
    expect(grip.draggable).toBe(true);

    // Enter Edit mode on İletişim Şablonu
    const plainRow = Array.from(host.querySelectorAll("button.note-row")).find((b) =>
      b.textContent?.includes("İletişim Şablonu"),
    ) as HTMLButtonElement;
    plainRow.click();
    await flushUi(25);
    const editBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("common.edit")),
    ) as HTMLButtonElement;
    editBtn.click();
    await flushUi(45);

    // G-4: + 2FA chip opens real TOTP picker instead of hardcoded GitHub
    const totpChip = Array.from(host.querySelectorAll("button.tpl-chip-btn")).find((b) =>
      b.textContent?.includes(t("ws.tplChipTotp")),
    ) as HTMLButtonElement;
    totpChip.click();
    await flushUi(20);
    const cfBtn = Array.from(host.querySelectorAll(".tpl-prompt-inline button")).find((b) =>
      b.textContent?.includes("Cloudflare"),
    ) as HTMLButtonElement;
    expect(cfBtn).toBeTruthy();
    cfBtn.click();
    await flushUi(20);
    const ta = host.querySelector("textarea.block-editor") as HTMLTextAreaElement;
    expect(ta.value).toContain("{{totp:Cloudflare}}");

    // H-03: Invalid snippet trigger with spaces disables Apply button & shows inline hint
    const snipInput = host.querySelector(
      `input[aria-label="${t("ws.snippetTriggerAria")}"]`,
    ) as HTMLInputElement;
    const applySnipBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("ws.snippetApplyBtn")),
    ) as HTMLButtonElement;
    setInput(snipInput, ";boşluk var");
    await flushUi(15);
    expect(applySnipBtn.disabled).toBe(true);
    expect(host.textContent).toContain(t("ws.snippetInvalidHint"));

    // M-3: Link ;selam, edit ONLY note body, click Save -> snippet expansion syncs automatically
    setInput(snipInput, ";selam");
    await flushUi(15);
    applySnipBtn.click();
    await flushUi(35);

    ta.value = "Güncel gövde metni";
    ta.dispatchEvent(new Event("input", { bubbles: true }));
    await flushUi(15);

    const saveBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("common.saveShortcut")),
    ) as HTMLButtonElement;
    saveBtn.click();
    await flushUi(50);

    const upserts = mock.calls.filter((c) => c.cmd === "snippets_upsert");
    expect(upserts.length).toBeGreaterThanOrEqual(2);
    const lastInp = upserts[upserts.length - 1]?.args?.input as Record<string, unknown>;
    expect(lastInp?.trigger).toBe(";selam");
    expect(lastInp?.expansion).toBe("Güncel gövde metni");
  });

  it("Audit M-2 & G-2: Rapid deletes preserve Undo toasts, skip tombstone resurrection & guard OCR note error", async () => {
    const mock = installSection8MockTauri({ failNotesUpsert: true });
    dispose = render(() => <StudioApp />, host);
    await flushUi(80);

    const clipsNavBtn = Array.from(host.querySelectorAll("button.nav-row-btn")).find((b) =>
      b.textContent?.includes(t("sidebar.recentClips")),
    ) as HTMLButtonElement;
    clipsNavBtn.click();
    await flushUi(45);

    // G-2: OCR -> Note when notes_upsert fails must NOT emit success toast
    const ocrToNoteBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("ocr.saveAsNoteBtn")),
    ) as HTMLButtonElement;
    ocrToNoteBtn.click();
    await flushUi(45);
    expect(host.querySelector(".toast-host")?.textContent ?? "").not.toContain(
      t("ctx.clipSavedAsNote", { title: "Dekont" }),
    );
    expect(host.querySelector(".toast-host")?.textContent ?? "").toContain("DB write error");

    // M-2: Delete 3 clips rapidly -> all 3 Undo action buttons stay intact, and panom://clipboard-updated won't resurrect them
    vi.useFakeTimers();
    for (let i = 0; i < 3; i++) {
      const delBtns = Array.from(host.querySelectorAll(".clip-list-row button")).filter(
        (b) => b.textContent?.trim() === t("common.delete"),
      ) as HTMLButtonElement[];
      delBtns[0].click();
      await vi.advanceTimersByTimeAsync(20);
    }
    const undoBtns = Array.from(host.querySelectorAll(".toast-item button")).filter((b) =>
      b.textContent?.includes(t("toast.undo")),
    );
    expect(undoBtns.length).toBe(3);

    const listeners = eventListeners.get("panom://clipboard-updated");
    for (const cb of listeners ?? []) {
      cb({ payload: null });
    }
    await vi.advanceTimersByTimeAsync(120);
    expect(host.querySelectorAll(".clip-list-row").length).toBe(2);

    // pagehide flushes pending deletes immediately before window closes
    window.dispatchEvent(new Event("pagehide"));
    await vi.advanceTimersByTimeAsync(20);
    expect(mock.calls.filter((c) => c.cmd === "storage_delete_clip").length).toBe(3);
  });
});
