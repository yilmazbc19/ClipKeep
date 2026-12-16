import { render } from "solid-js/web";
import { afterEach, describe, expect, it, vi } from "vitest";
import { t } from "../lib/i18n";
import {
  decodeJwtLocal,
  describeCronLocal,
  parseDecodedQrKind,
  tableToJsonAndSql,
  testRegexLocal,
} from "../lib/panomEngines";
import { MiniPopup } from "../popup/MiniPopup";
import { StudioApp } from "./StudioApp";

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async () => () => {}),
  emit: vi.fn(async () => {}),
}));

function installSection12MockTauri() {
  const calls: Array<{ cmd: string; args: Record<string, unknown> | undefined }> = [];

  let appearance: Record<string, unknown> = {
    theme: "dark",
    backdrop: "mica",
    opacity: 0.92,
    autostartMinimized: true,
    trayDoubleClick: "popup",
    autoProfileSwitch: true,
    fontScale: "md",
    density: "comfortable",
    colorPalette: "sapphire",
    popupSize: "md",
    autoBackupEnabled: false,
    autoBackupDir: "",
    lastAutoBackupMs: 0,
    autoBackupPasswordSet: false,
  };

  let secCfg: Record<string, unknown> = {
    shieldMode: "whenVaultOrSecret",
    hideLockedCountsWhenLocked: true,
    startPopupBlurred: false,
    useSystemIdleLock: true,
    helloEnabled: false,
    helloReauthPolicy: "session",
    panicClearWinHistory: false,
    autoLockVaultOnMeeting: false,
  };

  let cbRules: unknown[] = [];

  const folders = [
    {
      id: "fld-work",
      name: "İş",
      sortOrder: 0,
      isLocked: false,
      color: "green",
      icon: null,
      createdAt: 1000,
      updatedAt: 1000,
    },
    {
      id: "fld-dev",
      name: "Geliştirici",
      sortOrder: 1,
      isLocked: false,
      color: "purple",
      icon: null,
      createdAt: 1001,
      updatedAt: 1001,
    },
  ];

  let notes = [
    {
      id: "note-login",
      folderId: "fld-work",
      title: "Portal Giriş",
      category: "fld-work",
      isLocked: false,
      isPinned: true,
      targetDomains: ["portal.example.com"],
      tags: ["portal", "hizli"],
      firstBlockPreview: "ali@example.com",
      blockCount: 2,
      useCount: 3,
      createdAt: 2000,
      updatedAt: 2000,
      needsUnlock: false,
      matchScore: 95,
    },
    {
      id: "note-api",
      folderId: "fld-dev",
      title: "API Anahtarım",
      category: "fld-dev",
      isLocked: false,
      isPinned: false,
      targetDomains: [],
      tags: [],
      firstBlockPreview: "https://api.example.com",
      blockCount: 1,
      useCount: 1,
      createdAt: 2001,
      updatedAt: 2001,
      needsUnlock: false,
      matchScore: 80,
    },
  ];

  const blocksByNote: Record<string, unknown[]> = {
    "note-login": [
      {
        id: "blk-u",
        noteId: "note-login",
        blockOrder: 0,
        blockType: "text",
        label: "E-posta",
        content: "ali@example.com",
        isLocked: false,
        isChecked: null,
      },
      {
        id: "blk-p",
        noteId: "note-login",
        blockOrder: 1,
        blockType: "todo",
        label: "Şifre",
        content: "S3cur3-Pass!",
        isLocked: false,
        isChecked: true,
      },
    ],
    "note-api": [
      {
        id: "blk-a",
        noteId: "note-api",
        blockOrder: 0,
        blockType: "url",
        label: "Endpoint",
        content: "https://api.example.com/v1",
        isLocked: false,
        isChecked: null,
      },
    ],
  };

  // Valid unsigned sample JWT (exp in year 2099)
  const sampleJwt =
    "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiJ1c2VyLTEyMyIsImV4cCI6NDA3MDkwODgwMH0.sig";

  let clips: Array<Record<string, unknown>> = [
    {
      id: "clip-jwt",
      contentType: "text",
      preview: sampleJwt,
      charCount: sampleJwt.length,
      byteSize: sampleJwt.length,
      sourceApp: "code.exe",
      sourceTitle: "VS Code",
      sourceDomain: null,
      sensitivity: "normal",
      isPinned: false,
      useCount: 1,
      createdAt: 5000,
      lastUsedAt: 5000,
      imageWidth: null,
      imageHeight: null,
      hasThumbnail: false,
      expiresAt: null,
      localOnly: false,
      hasOcrText: false,
      ocrPreview: null,
      ocrIsSecret: false,
      ocrEntities: [],
      tableTsv: "Ad\tRol\nAli\tAdmin",
      tableMarkdown: "| Ad | Rol |\n| --- | --- |\n| Ali | Admin |",
    },
    {
      id: "clip-burn",
      contentType: "text",
      preview: "Tek seferlik OTP: 839201",
      charCount: 24,
      byteSize: 24,
      sourceApp: "msedge.exe",
      sourceTitle: "Edge",
      sourceDomain: null,
      sensitivity: "normal",
      isPinned: false,
      useCount: 0,
      createdAt: 4999,
      lastUsedAt: 4999,
      imageWidth: null,
      imageHeight: null,
      hasThumbnail: false,
      expiresAt: null,
      localOnly: false,
      hasOcrText: false,
      ocrPreview: null,
      ocrIsSecret: false,
      ocrEntities: [],
    },
    {
      id: "clip-img",
      contentType: "image",
      preview: "Görsel · 320×180 · 12 KB",
      charCount: 0,
      byteSize: 12288,
      sourceApp: "mspaint.exe",
      sourceTitle: "Paint",
      sourceDomain: null,
      sensitivity: "normal",
      isPinned: false,
      useCount: 0,
      createdAt: 4998,
      lastUsedAt: 4998,
      imageWidth: 320,
      imageHeight: 180,
      hasThumbnail: true,
      expiresAt: null,
      localOnly: false,
      hasOcrText: false,
      ocrPreview: null,
      ocrIsSecret: false,
      ocrEntities: [],
    },
  ];

  const diag = {
    sqliteVersion: "3.54.1",
    cipherSuite: "AES-256-GCM-SIV",
    strictDefensiveWal: true,
    schemaVersion: 11,
    dbBytes: 65536,
    blobsBytes: 0,
    clipboardCount: clips.length,
    lockedBlocksCount: 0,
    ramPublicDocs: 5,
    ramVaultDocs: 0,
    localDekRamLocked: true,
    localDekProvider: "dpapi",
    vaultConfigured: true,
    vaultUnlocked: true,
    vaultAutoLockRemainingSecs: 900,
    failedUnlockAttempts: 0,
    quickCheckOk: true,
    lastSearchUs: 100,
    config: { maxHistoryItems: 500, maxDiskMb: 512, vaultAutoLockMins: 15 },
  };

  (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {
    invoke: async (cmd: string, args?: Record<string, unknown>) => {
      calls.push({ cmd, args });
      switch (cmd) {
        case "get_storage_diagnostics":
          return diag;
        case "storage_list_folders":
          return folders;
        case "notes_list_all":
          return notes;
        case "storage_read_note_blocks":
          return blocksByNote[String(args?.noteId ?? "")] ?? [];
        case "storage_list_clips_filtered":
          return clips;
        case "storage_update_clip_text": {
          const cid = String(args?.id ?? "");
          const nextText = String(args?.content ?? "");
          clips = clips.map((c) =>
            c.id === cid ? { ...c, preview: nextText, charCount: nextText.length } : c,
          );
          return clips.find((c) => c.id === cid);
        }
        case "storage_get_clip_content": {
          const cid = String(args?.id ?? "");
          return clips.find((c) => c.id === cid)?.preview ?? "";
        }
        case "storage_get_clip_thumbnail":
        case "storage_get_clip_image_data_url":
          return "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAoAAAAKCAYAAACNMs+9AAAAFUlEQVR42mP8z8BQz0AEYBxVSF+FABJADveWkH6oAAAAAElFTkSuQmCC";
        case "storage_apply_image_edit": {
          const edited = {
            ...clips[2],
            id: "clip-img-edited",
            preview: "Düzenlenen Görsel · 100×80 · 3 KB",
            imageWidth: 100,
            imageHeight: 80,
          };
          clips = [edited, ...clips];
          return edited;
        }
        case "storage_reorder_folders":
          return undefined;
        case "storage_create_note_from_clips":
          return "note-created-drop";
        case "notes_upsert": {
          const input = (args?.input ?? {}) as Record<string, unknown>;
          if (input.id) {
            notes = notes.map((n) =>
              n.id === input.id
                ? {
                    ...n,
                    folderId: String(input.folderId ?? n.folderId),
                    category: String(input.category ?? n.category),
                    title: String(input.title ?? n.title),
                    tags: Array.isArray(input.tags) ? (input.tags as string[]) : n.tags,
                    targetDomains: Array.isArray(input.targetDomains)
                      ? (input.targetDomains as string[])
                      : n.targetDomains,
                  }
                : n,
            );
            return String(input.id);
          }
          const nid = `note-created-${notes.length + 1}`;
          notes = [
            {
              id: nid,
              folderId: String(input.folderId ?? "fld-work"),
              title: String(input.title ?? "Yeni Not"),
              category: String(input.category ?? "fld-work"),
              isLocked: Boolean(input.isLocked),
              isPinned: false,
              targetDomains: Array.isArray(input.targetDomains)
                ? (input.targetDomains as string[])
                : [],
              tags: Array.isArray(input.tags) ? (input.tags as string[]) : [],
              firstBlockPreview: "",
              blockCount: 1,
              useCount: 0,
              createdAt: 3000,
              updatedAt: 3000,
              needsUnlock: false,
              matchScore: 90,
            },
            ...notes,
          ];
          blocksByNote[nid] = [];
          return nid;
        }
        case "storage_create_note_block": {
          const input = (args ?? {}) as Record<string, unknown>;
          const nid = String(input.noteId ?? "");
          const bid = `blk-created-${Date.now()}`;
          const cur = blocksByNote[nid] ?? [];
          blocksByNote[nid] = [
            ...cur,
            {
              id: bid,
              noteId: nid,
              blockOrder: cur.length,
              blockType: String(input.blockType ?? "text"),
              label: String(input.label ?? "İçerik"),
              content: String(input.content ?? ""),
              isLocked: Boolean(input.isLocked),
              isChecked: null,
            },
          ];
          return bid;
        }
        case "notes_delete_block":
          return true;
        case "notes_trash": {
          const nid = String(args?.id ?? "");
          notes = notes.filter((n) => n.id !== nid);
          return true;
        }
        case "notes_restore_trashed":
          return true;
        case "notes_toggle_block_checked":
          return true;
        case "set_popup_sticky_open":
        case "copy_sensitive_text_to_clipboard":
          return true;
        case "security_toggle_privacy_blur":
          return true;
        case "notes_toggle_pin": {
          const nid = String(args?.id ?? "");
          const isPinned = Boolean(args?.pinned);
          notes = notes.map((n) => (n.id === nid ? { ...n, isPinned } : n));
          return true;
        }
        case "notes_update_block":
          return true;
        case "paste_item":
        case "paste_item_burn": {
          if (cmd === "paste_item_burn") {
            const sid = String(
              (args?.input as Record<string, unknown> | undefined)?.storageItemId ?? "",
            );
            clips = clips.filter((c) => c.id !== sid);
          }
          return {
            success: true,
            method: "clipboardCtrlV",
            suffix: "none",
            charCount: 16,
            latencyUs: 600,
            restoreScheduled: false,
            secretWipeSecs: null,
            snapshotTruncated: false,
            uipiManualCopy: false,
            targetProcess: "notepad.exe",
            message: "Yapıştırıldı",
          };
        }
        case "queue_run_smart_form_fill":
          return {
            matchedCount: 2,
            discoveredFieldCount: 2,
            matchedFields: [
              { blockId: "blk-u", blockLabel: "E-posta", fieldLabel: "Email", score: 90 },
              { blockId: "blk-p", blockLabel: "Şifre", fieldLabel: "Password", score: 95 },
            ],
            outcome: {
              completedAll: true,
              stepsExecuted: 2,
              totalSteps: 2,
              abortedReason: null,
              pasteOutcome: {
                success: true,
                method: "clipboardCtrlV",
                suffix: "tab",
                charCount: 24,
                latencyUs: 900,
                restoreScheduled: true,
                secretWipeSecs: null,
                snapshotTruncated: false,
                uipiManualCopy: false,
                targetProcess: "chrome.exe",
                message: "2 alan eşleşti ve dolduruldu",
              },
            },
          };
        case "qr_generate_svg":
          return '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 21 21"><rect width="21" height="21" fill="#fff"/></svg>';
        case "qr_decode_from_screen_snip":
          return "WIFI:S:PanomLab;T:WPA;P:SecretPass;;";
        case "qr_decode_from_clipboard_image":
          return "https://panom.app/qr";
        case "rules_list_clipboard_rules":
          return cbRules;
        case "rules_save_clipboard_rules":
          cbRules = (args?.rules as unknown[]) ?? [];
          return cbRules;
        case "security_get_state":
          return {
            config: secCfg,
            privacyBlurActive: false,
            shieldEffectiveActive: false,
            shieldOsAppliedOk: true,
            monitorFallbackUsed: false,
            windowsBuild: 22631,
            activeMeetingApps: [],
            systemIdleSecs: 1,
            helloHardware: {
              consentAvailable: false,
              consentStatus: "Unavailable",
              keyCredSupported: false,
              tpmAvailable: false,
              backingMode: "none",
            },
            helloConfiguredBacking: null,
            helloUiPolicyEnforced: false,
            hotkeyPrivacyBlurRegistered: true,
            hotkeyPanicLockRegistered: true,
            lastHelloVerifiedAgeSecs: null,
            protectionCounts: { lockedFolders: 0, lockedNotes: 0, lockedBlocks: 0, lockedClips: 0 },
          };
        case "security_update_config":
          secCfg = { ...(args?.config as Record<string, unknown>) };
          return { config: secCfg, privacyBlurActive: false, shieldEffectiveActive: false };
        case "system_get_state":
          return {
            activeProfileId: "all",
            profiles: [
              {
                id: "work",
                name: "İş",
                icon: "briefcase",
                isBuiltin: true,
                autoApps: [],
                updatedAt: 0,
              },
            ],
            appRules: [],
            recentApps: [],
            appearance,
            autostartOsEnabled: true,
            inputPaused: false,
          };
        case "system_update_appearance":
          appearance = { ...(args?.cfg as Record<string, unknown>) };
          return appearance;
        case "resize_popup_window":
          appearance = { ...appearance, popupSize: String(args?.size ?? "md") };
          return appearance;
        case "get_popup_context":
          return {
            targetDecision: {
              windowTitle: "Portal - Google Chrome",
              processName: "chrome.exe",
              accepted: true,
              isPasswordField: false,
            },
            targetUipiElevated: false,
            clipboardPreview: null,
            clipboardBytes: 0,
            clipboardIsSensitive: false,
            matchedNotes: [],
          };
        case "totp_list_live":
          return [];
        case "snippets_list":
        case "templates_list":
        case "notes_list_trashed":
        case "storage_list_backups":
          return [];
        case "get_clipboard_monitor_telemetry":
          return {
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
              sensitiveAutoExpireMins: null,
            },
            capturedCount: clips.length,
            paused: false,
          };
        case "get_paste_telemetry":
          return { config: { restorePreviousClipboard: true, secretClearSecs: 30 } };
        case "get_input_telemetry":
          return {
            config: { holdMs: 420, toleranceDip: 8, blacklist: [], hotkeyOnlyPopup: true },
            hotkeyPopupRegistered: true,
          };
        case "get_ocr_telemetry":
          return {
            active: true,
            queueDepth: 0,
            processedCount: 0,
            config: { autoBackgroundOcr: true },
          };
        case "transforms_get_state":
          return { config: { quickActionsEnabled: true, smartSuggest: true, spellCheck: false } };
        case "queue_get_state":
          return { active: false, paused: false, currentIndex: 0, total: 0, steps: [] };
        default:
          return null;
      }
    },
  };

  return { calls };
}

async function flushUi(ms = 25) {
  await new Promise((r) => setTimeout(r, ms));
}

describe("Section 12 Verification (Multi-Theme, Folder Colors, Smart Fill, Rules, QR & Image Edit)", () => {
  let host: HTMLDivElement;
  let dispose: (() => void) | undefined;

  afterEach(() => {
    dispose?.();
    dispose = undefined;
    host?.remove();
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
  });

  it("Pure local Dev/Office helpers: JWT decode, Cron parser, RegEx tester, QR URI kinds & Table JSON/SQL", () => {
    const jwt = decodeJwtLocal(
      "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiJ1MSIsImV4cCI6NDA3MDkwODgwMH0.sig",
    );
    expect(jwt?.algorithm).toBe("HS256");
    expect(jwt?.subject).toBe("u1");
    expect(jwt?.status).toBe("valid");

    const cron = describeCronLocal("*/15 * * * *", new Date("2026-12-14T10:03:00Z"));
    expect(cron?.summary).toBe("*/15 min");
    expect(cron?.nextRuns.length).toBe(3);

    const reRes = testRegexLocal("\\bTR\\d+", "g", "IBAN: TR1234 ve TR9999");
    expect(reRes.valid).toBe(true);
    expect(reRes.matches.map((m) => m.text)).toEqual(["TR1234", "TR9999"]);

    const wifi = parseDecodedQrKind("WIFI:S:OfficeNet;T:WPA;P:Pass123;;");
    expect(wifi.kind).toBe("wifi");
    expect(wifi.wifiSsid).toBe("OfficeNet");
    expect(wifi.wifiPassword).toBe("Pass123");

    const tbl = tableToJsonAndSql("Ad\tPuan\nAli\t95\nVeli\t88", "skorlar");
    expect(tbl?.rowCount).toBe(2);
    expect(JSON.parse(tbl?.json ?? "[]")).toEqual([
      { Ad: "Ali", Puan: "95" },
      { Ad: "Veli", Puan: "88" },
    ]);
    expect(tbl?.sql).toContain('INSERT INTO "skorlar" ("Ad", "Puan") VALUES');
    expect(tbl?.sql).toContain("('Ali', 95)");
  });

  it("MiniPopup: folder-colored notes, folder reorder, S/M/L resize, burn-after-paste, bulk join, inline edit & Smart Form Fill", async () => {
    const mock = installSection12MockTauri();
    host = document.createElement("div");
    document.body.appendChild(host);
    dispose = render(() => <MiniPopup />, host);
    await flushUi(60);

    // Folder-colored note card in initial folder ("fld-work" -> "green")
    const noteCard = host.querySelector(".p-note-card") as HTMLElement;
    expect(noteCard?.getAttribute("data-folder-tone")).toBe("green");

    // Inline Note Edit + Smart Form Fill on open multi-block note
    (host.querySelector(".p-note-card .p-item-main") as HTMLButtonElement).click();
    await flushUi(25);
    const smartBtn = host.querySelector(
      '[data-testid="popup-smart-form-btn"]',
    ) as HTMLButtonElement;
    smartBtn.click();
    await flushUi(25);
    expect(mock.calls.some((c) => c.cmd === "queue_run_smart_form_fill")).toBe(true);

    // Inline Edit Note preserves existing tags & block isChecked state
    (host.querySelector('[data-testid="popup-inline-edit-btn"]') as HTMLButtonElement).click();
    await flushUi(15);
    const titleInput = host.querySelector(
      '[data-testid="popup-inline-edit-form"] input',
    ) as HTMLInputElement;
    titleInput.value = "Güncel Portal Giriş";
    titleInput.dispatchEvent(new Event("input", { bubbles: true }));
    (host.querySelector('[data-testid="popup-inline-edit-save"]') as HTMLButtonElement).click();
    await flushUi(30);
    const upsertCall = mock.calls.find((c) => c.cmd === "notes_upsert");
    const blockCall = mock.calls.filter((c) => c.cmd === "notes_update_block").at(-1);
    expect((upsertCall?.args?.input as Record<string, unknown> | undefined)?.tags).toEqual([
      "portal",
      "hizli",
    ]);
    expect((blockCall?.args?.input as Record<string, unknown> | undefined)?.isChecked).toBe(true);

    // Folder drag-and-drop reorder in .cat-strip triggers storage_reorder_folders
    const chips = Array.from(host.querySelectorAll(".cat-strip .cat-chip")) as HTMLButtonElement[];
    expect(chips.length).toBe(2);
    const dragData = new Map<string, string>();
    const makeDragEv = (type: string) => {
      const ev = new Event(type, { bubbles: true, cancelable: true });
      Object.defineProperty(ev, "dataTransfer", {
        value: {
          setData: (k: string, v: string) => dragData.set(k, v),
          getData: (k: string) => dragData.get(k) ?? "",
        },
      });
      return ev;
    };
    chips[1].dispatchEvent(makeDragEv("dragstart"));
    chips[0].dispatchEvent(makeDragEv("drop"));
    await flushUi(25);
    expect(mock.calls.some((c) => c.cmd === "storage_reorder_folders")).toBe(true);

    // Size preset L button updates dataset.popupSize & calls resize_popup_window
    (host.querySelector('[data-testid="popup-size-lg"]') as HTMLButtonElement).click();
    await flushUi(25);
    expect(mock.calls.some((c) => c.cmd === "resize_popup_window" && c.args?.size === "lg")).toBe(
      true,
    );
    expect(document.documentElement.dataset.popupSize).toBe("lg");

    // Burn After Paste removes burned clip immediately + Inline clip edit updates text
    (host.querySelector('[data-testid="popup-pano-btn"]') as HTMLButtonElement).click();
    await flushUi(25);
    const clipEditBtn = host.querySelector(
      '[data-testid="popup-clip-edit-clip-burn"]',
    ) as HTMLButtonElement;
    expect(clipEditBtn).toBeTruthy();
    clipEditBtn.click();
    await flushUi(20);
    const clipEditTextarea = host.querySelector(
      '[data-testid="popup-clip-edit-form"] textarea',
    ) as HTMLTextAreaElement;
    clipEditTextarea.value = "Düzenlenmiş OTP: 112233";
    clipEditTextarea.dispatchEvent(new Event("input", { bubbles: true }));
    (host.querySelector('[data-testid="popup-clip-edit-save"]') as HTMLButtonElement).click();
    await flushUi(25);
    expect(mock.calls.some((c) => c.cmd === "storage_update_clip_text")).toBe(true);

    // Search results render data-folder-tone for matched notes
    const searchInput = host.querySelector(".popup-search-input") as HTMLInputElement;
    if (searchInput) {
      searchInput.value = "Portal";
      searchInput.dispatchEvent(new Event("input", { bubbles: true }));
      await flushUi(25);
      const tintedMatch = host.querySelector('.p-item[data-folder-tone="green"]');
      expect(tintedMatch).toBeTruthy();
      searchInput.value = "";
      searchInput.dispatchEvent(new Event("input", { bubbles: true }));
      await flushUi(20);
    }

    const clipMains = Array.from(host.querySelectorAll(".p-item-main")) as HTMLButtonElement[];
    clipMains[1].dispatchEvent(new MouseEvent("contextmenu", { bubbles: true }));
    await flushUi(15);
    (host.querySelector('[data-testid="popup-ctx-burn-paste"]') as HTMLButtonElement).click();
    await flushUi(30);
    expect(mock.calls.some((c) => c.cmd === "paste_item_burn")).toBe(true);
  });

  it("Studio: 8 color palettes, Auto-Lock Meeting, Clipboard Rules, Folder Colors, Table JSON/SQL, QR & Image Redact", async () => {
    const mock = installSection12MockTauri();
    host = document.createElement("div");
    document.body.appendChild(host);
    dispose = render(() => <StudioApp />, host);
    await flushUi(70);

    // NoteListPane renders folder-tinted notes
    const firstNoteRow = host.querySelector(".note-row") as HTMLElement;
    expect(firstNoteRow?.getAttribute("data-folder-tone")).toBe("green");

    // Open Settings -> switch palette to emerald & toggle autoLockVaultOnMeeting
    const settingsBtn = Array.from(host.querySelectorAll("button")).find(
      (b) => b.getAttribute("aria-label") === t("sidebar.settings"),
    ) as HTMLButtonElement;
    settingsBtn.click();
    await flushUi(35);

    (host.querySelector('[data-testid="palette-swatch-emerald"]') as HTMLButtonElement).click();
    await flushUi(30);
    expect(document.documentElement.dataset.palette).toBe("emerald");
    expect(window.localStorage.getItem("panom_windows_palette")).toBe("emerald");
    const livePrev = host.querySelector('[data-testid="settings-live-theme-preview"]');
    expect(livePrev?.textContent).toContain(t("settings.palette_emerald"));
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "system_update_appearance" &&
          (c.args?.cfg as Record<string, unknown> | undefined)?.colorPalette === "emerald",
      ),
    ).toBe(true);

    // Navigate to Security tab -> Auto-Lock on Meeting
    const secTab = Array.from(host.querySelectorAll(".settings-tab-btn")).find((b) =>
      b.textContent?.includes(t("settings.tabSecurity")),
    ) as HTMLButtonElement;
    secTab?.click();
    await flushUi(25);
    (host.querySelector('[data-testid="toggle-autolock-meeting"]') as HTMLButtonElement).click();
    await flushUi(30);
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "security_update_config" &&
          (c.args?.config as Record<string, unknown> | undefined)?.autoLockVaultOnMeeting === true,
      ),
    ).toBe(true);

    // Navigate to Shortcuts / Rules tab -> add UTM preset clipboard rule and edit it in place
    const advTab = Array.from(host.querySelectorAll(".settings-tab-btn")).find((b) =>
      b.textContent?.includes(t("settings.tabShortcuts")),
    ) as HTMLButtonElement;
    advTab?.click();
    await flushUi(25);
    (host.querySelector('[data-testid="rules-preset-utm"]') as HTMLButtonElement).click();
    await flushUi(25);
    expect(mock.calls.some((c) => c.cmd === "rules_save_clipboard_rules")).toBe(true);
    const editRuleBtn = host.querySelector('[data-testid^="rules-edit-"]') as HTMLButtonElement;
    expect(editRuleBtn).toBeTruthy();
    editRuleBtn.click();
    await flushUi(15);
    (host.querySelector('[data-testid="rules-save-btn"]') as HTMLButtonElement).click();
    await flushUi(20);

    // Close Settings, go to ClipboardView -> inspect JWT, JSON/SQL table buttons, QR & ImageRedactModal
    const closeBtn = Array.from(host.querySelectorAll(".settings-modal button")).find(
      (b) => b.getAttribute("aria-label") === t("settings.closeAria"),
    ) as HTMLButtonElement;
    closeBtn?.click();
    await flushUi(20);

    const clipNavBtn = Array.from(host.querySelectorAll(".nav-row-btn")).find((b) =>
      b.textContent?.includes(t("sidebar.recentClips")),
    ) as HTMLButtonElement;
    clipNavBtn.click();
    await flushUi(30);

    expect(host.querySelector('[data-testid="clip-jwt-clip-jwt"]')).toBeTruthy();
    expect(host.querySelector('[data-testid="clip-table-json-clip-jwt"]')).toBeTruthy();
    expect(host.querySelector('[data-testid="clip-table-sql-clip-jwt"]')).toBeTruthy();

    // Inline edit clipboard text in Studio ClipboardView
    (host.querySelector('[data-testid="clip-edit-clip-burn"]') as HTMLButtonElement).click();
    await flushUi(20);
    const studioClipTa = host.querySelector(
      '[data-testid="clip-edit-form-clip-burn"] textarea',
    ) as HTMLTextAreaElement;
    studioClipTa.value = "Yeni Stüdyo Pano Metni";
    studioClipTa.dispatchEvent(new Event("input", { bubbles: true }));
    (host.querySelector('[data-testid="clip-edit-save-clip-burn"]') as HTMLButtonElement).click();
    await flushUi(25);
    expect(mock.calls.some((c) => c.cmd === "storage_update_clip_text")).toBe(true);

    // QR Modal opens cleanly & calls qr_generate_svg
    (host.querySelector('[data-testid="clip-qr-share-clip-jwt"]') as HTMLButtonElement).click();
    await flushUi(30);
    expect(mock.calls.some((c) => c.cmd === "qr_generate_svg")).toBe(true);
    expect(host.querySelector('[data-testid="qr-svg-container"] svg')).toBeTruthy();
    const closeQrBtn = Array.from(host.querySelectorAll("dialog[open] button")).find(
      (b) => b.textContent?.trim() === t("common.close"),
    ) as HTMLButtonElement;
    closeQrBtn?.click();
    await flushUi(20);

    // Sidebar folder row drag-and-drop works on the full <li> row
    const folderRows = Array.from(
      host.querySelectorAll('.sidebar-pane ul.sidebar-nav li.nav-row[draggable="true"]'),
    ) as HTMLLIElement[];
    expect(folderRows.length).toBe(2);
    const sbDrag = new Map<string, string>();
    const makeSbDrag = (type: string) => {
      const ev = new Event(type, { bubbles: true, cancelable: true });
      Object.defineProperty(ev, "dataTransfer", {
        value: {
          types: ["text/panom-folder"],
          setData: (k: string, v: string) => sbDrag.set(k, v),
          getData: (k: string) => sbDrag.get(k) ?? "",
        },
      });
      return ev;
    };
    folderRows[0].dispatchEvent(makeSbDrag("dragstart"));
    folderRows[1].dispatchEvent(makeSbDrag("dragover"));
    folderRows[1].dispatchEvent(makeSbDrag("drop"));
    await flushUi(25);
    expect(mock.calls.some((c) => c.cmd === "storage_reorder_folders")).toBe(true);

    // Image Redact Modal opens cleanly and commits selection on pointercapture loss/cancel
    (host.querySelector('[data-testid="clip-redact-clip-img"]') as HTMLButtonElement).click();
    await flushUi(30);
    expect(mock.calls.some((c) => c.cmd === "storage_get_clip_image_data_url")).toBe(true);
    const stage = host.querySelector('[data-testid="image-redact-stage"]') as HTMLDivElement;
    expect(stage).toBeTruthy();
    stage.getBoundingClientRect = () =>
      ({ left: 0, top: 0, width: 200, height: 100, right: 200, bottom: 100 }) as DOMRect;
    stage.dispatchEvent(new Event("pointerdown", { bubbles: true }));
    const moveEv = new Event("pointermove", { bubbles: true });
    Object.defineProperty(moveEv, "clientX", { value: 120 });
    Object.defineProperty(moveEv, "clientY", { value: 60 });
    stage.dispatchEvent(moveEv);
    stage.dispatchEvent(new Event("lostpointercapture", { bubbles: true }));
    await flushUi(20);
    expect(host.querySelectorAll(".redact-rect-box").length).toBeGreaterThanOrEqual(1);
  });

  it("12 themes, Sidebar quick theme picker, top-bar Quick Note with folder/type/tags & 1-click card Quick Edit", async () => {
    const mock = installSection12MockTauri();
    host = document.createElement("div");
    document.body.appendChild(host);
    dispose = render(() => <StudioApp />, host);
    await flushUi(60);

    // 1. Studio Sidebar exposes fast 12-theme palette selector + new palettes (obsidian, aurora, sunset, lavender)
    const sbSelect = host.querySelector(
      '[data-testid="sidebar-palette-select"]',
    ) as HTMLSelectElement;
    expect(sbSelect).toBeTruthy();
    expect(sbSelect.options.length).toBe(16);
    sbSelect.value = "obsidian";
    sbSelect.dispatchEvent(new Event("change", { bubbles: true }));
    await flushUi(30);
    expect(document.documentElement.dataset.palette).toBe("obsidian");
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "system_update_appearance" &&
          (c.args?.cfg as Record<string, unknown> | undefined)?.colorPalette === "obsidian",
      ),
    ).toBe(true);

    dispose?.();
    host.innerHTML = "";
    host.remove();
    host = document.createElement("div");
    document.body.appendChild(host);
    dispose = render(() => <MiniPopup />, host);
    await flushUi(60);

    // 2. Top-bar Quick Note (+ Not) sits beside Pano and opens even from Pano tab with category/type/tags/pin
    (host.querySelector('[data-testid="popup-pano-btn"]') as HTMLButtonElement).click();
    await flushUi(20);
    const topQuickBtn = host.querySelector(
      '[data-testid="popup-quick-note-toggle"]',
    ) as HTMLButtonElement;
    expect(topQuickBtn.closest(".popup-top-actions")).toBeTruthy();
    topQuickBtn.click();
    await flushUi(20);

    const qFolder = host.querySelector(
      '[data-testid="popup-quick-note-folder"]',
    ) as HTMLSelectElement;
    const qType = host.querySelector('[data-testid="popup-quick-note-type"]') as HTMLSelectElement;
    const qPin = host.querySelector('[data-testid="popup-quick-note-pin"]') as HTMLButtonElement;
    const qTitle = host.querySelector(
      `[data-testid="popup-quick-note-drawer"] input[placeholder="${t("popup.quickNoteTitlePh")}"]`,
    ) as HTMLInputElement;
    const qBody = host.querySelector(
      '[data-testid="popup-quick-note-drawer"] textarea',
    ) as HTMLTextAreaElement;
    const qTags = host.querySelector('[data-testid="popup-quick-note-tags"]') as HTMLInputElement;

    qFolder.value = "fld-dev";
    qFolder.dispatchEvent(new Event("change", { bubbles: true }));
    qType.value = "url";
    qType.dispatchEvent(new Event("change", { bubbles: true }));
    qPin.click();
    qTitle.value = "Prod Endpoint";
    qTitle.dispatchEvent(new Event("input", { bubbles: true }));
    qBody.value = "https://prod.example.com";
    qBody.dispatchEvent(new Event("input", { bubbles: true }));
    qTags.value = "api, prod";
    qTags.dispatchEvent(new Event("input", { bubbles: true }));
    (host.querySelector('[data-testid="popup-quick-note-save"]') as HTMLButtonElement).click();
    await flushUi(35);

    const createUpsert = mock.calls.find(
      (c) =>
        c.cmd === "notes_upsert" &&
        (c.args?.input as Record<string, unknown> | undefined)?.id === null,
    );
    expect((createUpsert?.args?.input as Record<string, unknown> | undefined)?.folderId).toBe(
      "fld-dev",
    );
    expect((createUpsert?.args?.input as Record<string, unknown> | undefined)?.tags).toEqual([
      "api",
      "prod",
    ]);
    expect(
      mock.calls.some((c) => c.cmd === "storage_create_note_block" && c.args?.blockType === "url"),
    ).toBe(true);
    expect(mock.calls.some((c) => c.cmd === "notes_toggle_pin" && c.args?.pinned === true)).toBe(
      true,
    );

    // 3. 1-click inline Quick Edit directly on a note card without opening the note first
    const catChips = Array.from(
      host.querySelectorAll(".cat-strip .cat-chip"),
    ) as HTMLButtonElement[];
    catChips[0].click();
    await flushUi(25);
    const callsBeforeEdit = mock.calls.length;
    const cardEditBtn = host.querySelector(
      '[data-testid="popup-note-card-edit-note-login"]',
    ) as HTMLButtonElement;
    expect(cardEditBtn).toBeTruthy();
    cardEditBtn.click();
    await flushUi(50);

    // Inline Edit focuses the last block textarea with caret placed at the very end
    const initialAreas = Array.from(
      host.querySelectorAll('[data-testid="popup-inline-edit-form"] textarea'),
    ) as HTMLTextAreaElement[];
    const tailArea = initialAreas[initialAreas.length - 1];
    expect(tailArea).toBeTruthy();
    expect(document.activeElement).toBe(tailArea);
    expect(tailArea.selectionStart).toBe(tailArea.value.length);
    expect(tailArea.selectionEnd).toBe(tailArea.value.length);

    // Typing sequential characters preserves the exact DOM textarea node and keeps focus inside popup
    for (const typed of [
      `${tailArea.value}\nÖ`,
      `${tailArea.value}\nÖn`,
      `${tailArea.value}\nÖnemli not: `,
    ]) {
      tailArea.value = typed;
      tailArea.dispatchEvent(new Event("input", { bubbles: true }));
      await flushUi(10);
      const currentTail = Array.from(
        host.querySelectorAll('[data-testid="popup-inline-edit-form"] textarea'),
      ).pop();
      expect(currentTail).toBe(tailArea);
      expect(document.activeElement).toBe(tailArea);
    }

    // Transient blur (e.g. clicking Pin or changing folder) does NOT drop focus mode before saving
    (host.querySelector('[data-testid="popup-inline-edit-pin"]') as HTMLButtonElement).click();
    const editFolder = host.querySelector(
      '[data-testid="popup-inline-edit-folder"]',
    ) as HTMLSelectElement;
    editFolder.value = "fld-dev";
    editFolder.dispatchEvent(new Event("change", { bubbles: true }));
    expect(
      mock.calls
        .slice(callsBeforeEdit)
        .some((c) => c.cmd === "set_popup_search_focus" && c.args?.enabled === false),
    ).toBe(false);

    (
      host.querySelector('[data-testid="popup-inline-edit-add-block"]') as HTMLButtonElement
    ).click();
    await flushUi(15);
    const editTextareas = Array.from(
      host.querySelectorAll('[data-testid="popup-inline-edit-form"] textarea'),
    ) as HTMLTextAreaElement[];
    expect(editTextareas.length).toBe(3);
    editTextareas[2].value = "Ek Güvenlik Kodu";
    editTextareas[2].dispatchEvent(new Event("input", { bubbles: true }));
    (host.querySelector('[data-testid="popup-inline-edit-save"]') as HTMLButtonElement).click();
    await flushUi(35);

    expect(
      mock.calls
        .slice(callsBeforeEdit)
        .some((c) => c.cmd === "set_popup_search_focus" && c.args?.enabled === false),
    ).toBe(true);

    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "notes_upsert" &&
          (c.args?.input as Record<string, unknown> | undefined)?.id === "note-login" &&
          (c.args?.input as Record<string, unknown> | undefined)?.folderId === "fld-dev",
      ),
    ).toBe(true);
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "storage_create_note_block" &&
          c.args?.noteId === "note-login" &&
          c.args?.content === "Ek Güvenlik Kodu",
      ),
    ).toBe(true);
  });

  it("MiniPopup usability upgrades: Sticky Open, expanded field paste/todo/copy, Copy-only, Note Filters, Context Badge, Duplicate/Trash+Undo & Privacy toggle", async () => {
    const mock = installSection12MockTauri();
    host = document.createElement("div");
    document.body.appendChild(host);
    dispose = render(() => <MiniPopup />, host);
    await flushUi(60);

    // 1. Pinned star badge & active-site context indicator ("Bu Site") appear cleanly on matching note
    //    and title sits on its own dedicated full-width top row above the action buttons row
    expect(host.querySelector('[data-testid="popup-note-pin-badge-note-login"]')).toBeTruthy();
    expect(host.querySelector('[data-testid="popup-note-ctx-badge-note-login"]')).toBeTruthy();
    expect(host.querySelector(".p-note-card .p-note-top-row .p-title")).toBeTruthy();
    expect(host.querySelector(".p-note-card .p-note-bottom-row .p-clip-actions")).toBeTruthy();
    expect(host.querySelector(".p-note-card .p-note-top-row .p-clip-actions")).toBeNull();

    // 2. Sticky Open toggle prevents hide_popup on single-field paste
    const stickyBtn = host.querySelector(
      '[data-testid="popup-sticky-toggle"]',
    ) as HTMLButtonElement;
    expect(stickyBtn).toBeTruthy();
    stickyBtn.click();
    await flushUi(15);
    expect(
      mock.calls.some((c) => c.cmd === "set_popup_sticky_open" && c.args?.enabled === true),
    ).toBe(true);

    // 3. Expand note card -> click single block to paste ONLY that field, copy-only, and toggle todo checkbox
    const expandBtn = Array.from(host.querySelectorAll(".p-note-card button")).find(
      (b) => b.getAttribute("aria-label") === t("popup.expandBtn"),
    ) as HTMLButtonElement;
    expect(expandBtn).toBeTruthy();
    expandBtn.click();
    await flushUi(20);

    (host.querySelector('[data-testid="popup-exp-paste-blk-u"]') as HTMLButtonElement).click();
    await flushUi(25);
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "paste_item" &&
          (c.args?.input as Record<string, unknown> | undefined)?.text === "ali@example.com",
      ),
    ).toBe(true);
    expect(mock.calls.some((c) => c.cmd === "hide_popup")).toBe(false);

    (host.querySelector('[data-testid="popup-exp-copy-blk-u"]') as HTMLButtonElement).click();
    await flushUi(20);
    expect(
      mock.calls.some(
        (c) => c.cmd === "copy_sensitive_text_to_clipboard" && c.args?.text === "ali@example.com",
      ),
    ).toBe(true);

    (host.querySelector('[data-testid="popup-exp-todo-blk-p"]') as HTMLButtonElement).click();
    await flushUi(20);
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "notes_toggle_block_checked" &&
          c.args?.blockId === "blk-p" &&
          c.args?.checked === false,
      ),
    ).toBe(true);

    // 4. Note filter bar filters cleanly & 1-click Copy / Pin work on cards
    (host.querySelector('[data-testid="popup-note-filter-secret"]') as HTMLButtonElement).click();
    await flushUi(15);
    expect(host.querySelectorAll(".p-note-card").length).toBe(0);
    (host.querySelector('[data-testid="popup-note-filter-context"]') as HTMLButtonElement).click();
    await flushUi(15);
    expect(host.querySelectorAll(".p-note-card").length).toBe(1);
    (host.querySelector('[data-testid="popup-note-filter-all"]') as HTMLButtonElement).click();
    await flushUi(15);

    (host.querySelector('[data-testid="popup-note-pin-note-login"]') as HTMLButtonElement).click();
    await flushUi(20);
    expect(
      mock.calls.some((c) => c.cmd === "notes_toggle_pin" && c.args?.id === "note-login"),
    ).toBe(true);

    // 5. Note Context Menu -> Duplicate & Move to Trash + Undo Restore
    const noteMain = host.querySelector(".p-note-card .p-item-main") as HTMLButtonElement;
    noteMain.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true }));
    await flushUi(15);
    (host.querySelector('[data-testid="popup-ctx-note-duplicate"]') as HTMLButtonElement).click();
    await flushUi(35);
    expect(mock.calls.some((c) => c.cmd === "notes_upsert")).toBe(true);

    const firstNoteMain = host.querySelector(".p-note-card .p-item-main") as HTMLButtonElement;
    firstNoteMain.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true }));
    await flushUi(15);
    (host.querySelector('[data-testid="popup-ctx-note-trash"]') as HTMLButtonElement).click();
    await flushUi(25);
    expect(mock.calls.some((c) => c.cmd === "notes_trash")).toBe(true);
    const undoBtn = host.querySelector('[data-testid="popup-note-undo-btn"]') as HTMLButtonElement;
    expect(undoBtn).toBeTruthy();
    undoBtn.click();
    await flushUi(25);
    expect(mock.calls.some((c) => c.cmd === "notes_restore_trashed")).toBe(true);

    // 6. Pano Clip Copy-only button & Footer Privacy Eye toggle
    (host.querySelector('[data-testid="popup-pano-btn"]') as HTMLButtonElement).click();
    await flushUi(25);
    (host.querySelector('[data-testid="popup-clip-copy-clip-burn"]') as HTMLButtonElement).click();
    await flushUi(20);
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "copy_sensitive_text_to_clipboard" &&
          String(c.args?.text ?? "").includes("839201"),
      ),
    ).toBe(true);

    const footerBlurBtn = host.querySelector(
      '[data-testid="popup-footer-blur-toggle"]',
    ) as HTMLButtonElement;
    footerBlurBtn.click();
    await flushUi(20);
    expect(footerBlurBtn.getAttribute("aria-pressed")).toBe("true");
    expect(mock.calls.some((c) => c.cmd === "security_toggle_privacy_blur")).toBe(true);

    // 7. Clicking anywhere on a note card (title, subtitle area, or Yapıştır pill) pastes on 1st click,
    //    and note .p-item-main does not set HTML5 draggable (which can swallow rapid clicks)
    const devFolderChip = Array.from(host.querySelectorAll(".cat-strip .cat-chip")).find((b) =>
      b.textContent?.includes("Geliştirici"),
    ) as HTMLButtonElement;
    expect(devFolderChip).toBeTruthy();
    devFolderChip.click();
    await flushUi(30);

    const apiMainBtn = host.querySelector(".p-note-card .p-item-main") as HTMLButtonElement;
    expect(apiMainBtn).toBeTruthy();
    expect(apiMainBtn.getAttribute("draggable")).not.toBe("true");

    const callsBeforeSub = mock.calls.length;
    (
      host.querySelector('[data-testid="popup-note-sub-paste-note-api"]') as HTMLButtonElement
    ).click();
    await flushUi(30);
    expect(
      mock.calls
        .slice(callsBeforeSub)
        .some(
          (c) =>
            c.cmd === "paste_item" &&
            (c.args?.input as Record<string, unknown> | undefined)?.text ===
              "https://api.example.com/v1",
        ),
    ).toBe(true);

    const callsBeforeBadge = mock.calls.length;
    (
      host.querySelector('[data-testid="popup-note-badge-paste-note-api"]') as HTMLButtonElement
    ).click();
    await flushUi(30);
    expect(
      mock.calls
        .slice(callsBeforeBadge)
        .some(
          (c) =>
            c.cmd === "paste_item" &&
            (c.args?.input as Record<string, unknown> | undefined)?.text ===
              "https://api.example.com/v1",
        ),
    ).toBe(true);
  });
});
