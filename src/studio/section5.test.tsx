import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  clearFullClipCache,
  clipNeedsRemoteTextResolution,
  invalidateClipCache,
  resolveFullClipContent,
} from "../lib/clipContentResolver";
import { setLanguagePreference, t } from "../lib/i18n";
import { MiniPopup } from "../popup/MiniPopup";
import { NoteWorkspace } from "./NoteWorkspace";
import { StudioApp } from "./StudioApp";
import { StudioProvider, useStudio } from "./StudioContext";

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

interface Section5MockOpts {
  deleteReturnsFalse?: boolean;
  longText?: string;
  quickActionsFeatureEnabled?: boolean;
}

function installSection5MockTauri(opts: Section5MockOpts = {}) {
  const calls: Array<{ cmd: string; args: Record<string, unknown> | undefined }> = [];
  const fullLongText = opts.longText ?? `LONG_CLIP_${"X".repeat(1200)}_END`;
  const longUrlText = `https://example.com/item?utm_source=test&utm_medium=${"a".repeat(200)}&ref=keep_tail`;
  let inputCfg = {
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

  const clips = [
    {
      id: "clip-long-1",
      contentType: "text",
      preview: fullLongText.slice(0, 80),
      charCount: fullLongText.length,
      byteSize: fullLongText.length,
      sourceApp: "notepad.exe",
      sourceTitle: "Uzun Metin",
      sensitivity: "normal",
      isPinned: false,
      useCount: 0,
      createdAt: 1000,
      lastUsedAt: 1000,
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
      isContentTruncated: true,
    },
    {
      id: "clip-long-url",
      contentType: "url",
      preview: `${longUrlText.slice(0, 120)}…`,
      charCount: longUrlText.length,
      byteSize: longUrlText.length,
      sourceApp: "msedge.exe",
      sourceTitle: "Uzun URL",
      sensitivity: "normal",
      isPinned: false,
      useCount: 0,
      createdAt: 999,
      lastUsedAt: 999,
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
      isContentTruncated: true,
    },
  ];

  const notes = [
    {
      id: "note-secret-single",
      folderId: "fld-1",
      title: "Tek Gizli API",
      category: "genel",
      preview: "Gizli Tek Blok",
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
      id: "note-edit-1",
      folderId: "fld-1",
      title: "Düzenlenecek Not",
      category: "genel",
      preview: "İlk İçerik",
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
    "note-secret-single": [
      {
        id: "blk-s1",
        noteId: "note-secret-single",
        blockOrder: 0,
        blockType: "secret",
        label: "API Key",
        content: "sk_live_secret_token_xyz",
        isLocked: false,
        isChecked: null,
        updatedAt: 100,
      },
    ],
    "note-edit-1": [
      {
        id: "blk-e1",
        noteId: "note-edit-1",
        blockOrder: 0,
        blockType: "text",
        label: "İçerik",
        content: "Merhaba Dünya",
        isLocked: false,
        isChecked: null,
        updatedAt: 101,
      },
      {
        id: "blk-e2",
        noteId: "note-edit-1",
        blockOrder: 1,
        blockType: "text",
        label: "İkinci Alan",
        content: "Korunacak Odak Metni",
        isLocked: false,
        isChecked: null,
        updatedAt: 101,
      },
    ],
  };

  const invoke = vi.fn(async (cmd: string, args?: Record<string, unknown>) => {
    calls.push({ cmd, args });
    switch (cmd) {
      case "storage_list_folders":
        return [
          {
            id: "fld-1",
            name: "Genel",
            icon: "folder",
            color: "#4f46e5",
            isLocked: false,
            sortOrder: 0,
            profileId: null,
            createdAt: 10,
            updatedAt: 10,
          },
        ];
      case "notes_list_all":
        return notes;
      case "storage_read_note_blocks":
        return blocksByNote[String(args?.noteId ?? "")] ?? [];
      case "storage_list_clips_filtered":
        return clips;
      case "storage_get_clip_content":
        return String(args?.id ?? "") === "clip-long-url" ? longUrlText : fullLongText;
      case "storage_delete_clip":
        return !opts.deleteReturnsFalse;
      case "notes_delete_block":
        return true;
      case "paste_item":
        return { success: true, method: "uia", message: "ok" };
      case "notes_upsert":
        return "note-created-from-clip";
      case "storage_create_note_block":
        return "blk-created-from-clip";
      case "notes_reorder_blocks":
      case "notes_update_block":
      case "notes_save_version":
      case "sticky_session_start":
      case "hide_popup":
      case "system_set_ui_locale":
      case "transforms_close_quick_actions":
        return true;
      case "update_input_config":
        inputCfg = { ...inputCfg, ...(args?.config as typeof inputCfg) };
        return {
          captureMode: inputCfg.captureMode,
          rawInputActive: true,
          hookActive: true,
          hookSuspendedForApp: false,
          hotkeyAltVRegistered: true,
          hotkeyPopupRegistered: true,
          hotkeyCtrlShiftSpaceRegistered: true,
          hotkeyOcrRegistered: inputCfg.ocrHotkeyEnabled,
          hotkeyQuickActionsRegistered:
            inputCfg.quickActionsHotkeyEnabled && (opts.quickActionsFeatureEnabled ?? true),
          quickActionsFeatureEnabled: opts.quickActionsFeatureEnabled ?? true,
          hotkeyPrivacyBlurRegistered: inputCfg.privacyBlurHotkeyEnabled,
          hotkeyPanicLockRegistered: inputCfg.panicLockHotkeyEnabled,
          hotkeyQueueNextRegistered: inputCfg.queueNextHotkeyEnabled,
          hotkeyQuickCaptureRegistered: inputCfg.quickCaptureHotkeyEnabled,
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
        };
      case "get_input_telemetry":
        return {
          captureMode: inputCfg.captureMode,
          rawInputActive: true,
          hookActive: true,
          hookSuspendedForApp: false,
          hotkeyAltVRegistered: true,
          hotkeyPopupRegistered: true,
          hotkeyCtrlShiftSpaceRegistered: true,
          hotkeyOcrRegistered: inputCfg.ocrHotkeyEnabled,
          hotkeyQuickActionsRegistered:
            inputCfg.quickActionsHotkeyEnabled && (opts.quickActionsFeatureEnabled ?? true),
          quickActionsFeatureEnabled: opts.quickActionsFeatureEnabled ?? true,
          hotkeyPrivacyBlurRegistered: inputCfg.privacyBlurHotkeyEnabled,
          hotkeyPanicLockRegistered: inputCfg.panicLockHotkeyEnabled,
          hotkeyQueueNextRegistered: inputCfg.queueNextHotkeyEnabled,
          hotkeyQuickCaptureRegistered: inputCfg.quickCaptureHotkeyEnabled,
          activeProviders: [],
          recentTriggers: [],
          prefetchCount: 0,
          config: inputCfg,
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
      case "get_storage_diagnostics":
        return {
          sqliteVersion: "3.46.0",
          cipherSuite: "XChaCha20-Poly1305",
          strictDefensiveWal: true,
          schemaVersion: 11,
          dbBytes: 102400,
          blobsBytes: 0,
          clipboardCount: 1,
          lockedBlocksCount: 0,
          ramPublicDocs: 2,
          ramVaultDocs: 0,
          localDekRamLocked: true,
          localDekProvider: "dpapi",
          vaultConfigured: true,
          vaultUnlocked: true,
          vaultAutoLockRemainingSecs: 300,
          failedUnlockAttempts: 0,
          quickCheckOk: true,
          lastSearchUs: 10,
          config: {
            maxItems: 500,
            maxTextKb: 512,
            maxImageMb: 12,
            maxTotalMb: 250,
            retentionDays: 30,
            vaultTimeoutMinutes: 15,
          },
        };
      case "security_get_state":
        return {
          privacyBlurActive: false,
          shieldEffectiveActive: true,
          shieldOsAppliedOk: true,
          vaultConfigured: true,
          vaultUnlocked: true,
          activeMeetingApps: [],
          config: {
            helloEnabled: false,
            privacyBlurEnabled: false,
            captureShieldEnabled: true,
            autoLockOnIdleSecs: 900,
            useSystemIdleLock: true,
            lockOnSessionLock: true,
            helloReauthPolicy: "session",
            startPopupBlurred: false,
          },
        };
      case "get_paste_telemetry":
        return {
          queueActive: false,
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
      case "get_clipboard_monitor_telemetry":
        return {
          active: true,
          paused: false,
          pauseRemainingSecs: null,
          capturedCount: 1,
          skippedSelfWrite: 0,
          skippedBlacklist: 0,
          skippedPasswordField: 0,
          lastCapturedAt: null,
          config: { enabled: true, ignoreSensitiveApps: true },
        };
      case "get_popup_context":
        return {
          processName: "notepad.exe",
          windowTitle: "Adsız",
          domain: null,
          isBrowser: false,
        };
      case "get_context_recommendations":
        return { clips: [], notes: [] };
      case "transforms_get_quick_actions_session":
        return { active: false };
      case "queue_get_state":
        return {
          active: false,
          paused: false,
          items: [],
          currentIndex: 0,
          totalItems: 0,
          noteId: null,
          noteTitle: null,
          targetHwnd: 0,
          anySensitive: false,
        };
      case "system_get_os_locale":
        return "tr-TR";
      case "notes_list_trashed":
      case "snippets_list":
      case "storage_list_backups":
      case "templates_list":
      case "app_rules_list":
      case "totp_list_live":
        return [];
      case "ocr_get_telemetry":
        return null;
      case "transforms_get_state":
        return {
          config: {
            quickActionsEnabled: opts.quickActionsFeatureEnabled ?? true,
            enableSmartSuggestions: true,
            enableWindowsSpellCheck: false,
          },
          session: { active: false },
          templates: [],
          customCount: 0,
        };
      case "system_take_pending_studio_tab":
      case "system_take_pending_studio_note":
        return null;
      default:
        return null;
    }
  });

  (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = { invoke };
  return { calls, fullLongText };
}

async function flushUi(ms = 40) {
  await new Promise((r) => setTimeout(r, ms));
}

describe("Section 5 E2E Workflows (FAZ-26 .. FAZ-33)", () => {
  const disposers: Array<() => void> = [];

  beforeEach(() => {
    document.body.innerHTML = "";
    eventListeners.clear();
    localStorage.clear();
    clearFullClipCache();
    setLanguagePreference("tr", false);
  });

  afterEach(() => {
    for (const d of disposers.splice(0)) d();
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    clearFullClipCache();
    vi.restoreAllMocks();
    document.body.innerHTML = "";
  });

  it("FAZ-26 & FAZ-27 & FAZ-28: resolves full 1200+ char clip content, marks single-block secret notes sensitive, handles failed delete, and resets MiniPopup state on hide", async () => {
    const mock = installSection5MockTauri({ deleteReturnsFalse: true });
    const host = document.createElement("div");
    document.body.appendChild(host);

    disposers.push(render(() => <MiniPopup />, host));
    await flushUi(60);

    const panoTopBtn = host.querySelector('[data-testid="popup-pano-btn"]') as HTMLButtonElement;
    expect(panoTopBtn).toBeTruthy();
    expect(panoTopBtn.getAttribute("aria-pressed")).toBe("false");
    panoTopBtn.click();
    await flushUi(25);

    // FAZ-26: Expand long clip -> calls storage_get_clip_content and renders full text
    const expandBtn = Array.from(host.querySelectorAll("button")).find(
      (b) => b.getAttribute("aria-label") === t("popup.expandBtn"),
    ) as HTMLButtonElement;
    expect(expandBtn).toBeTruthy();
    expandBtn.click();
    await flushUi(40);
    expect(
      mock.calls.some((c) => c.cmd === "storage_get_clip_content" && c.args?.id === "clip-long-1"),
    ).toBe(true);
    expect(host.textContent).toContain("_END");

    // FAZ-26: Right-click Transform on long clip uses cached full text (doesn't truncate to 80 chars)
    const clipBtn = host.querySelector(".p-item-main") as HTMLButtonElement;
    clipBtn.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
    await flushUi(20);
    const upperMenuBtn = Array.from(host.querySelectorAll(".ctx-item")).find(
      (b) => b.textContent?.trim() === t("popup.txUpper"),
    ) as HTMLButtonElement;
    expect(upperMenuBtn).toBeTruthy();
    upperMenuBtn.click();
    await flushUi(40);
    const pasteTransformCall = mock.calls.find((c) => {
      if (c.cmd !== "paste_item") return false;
      const pi = c.args?.input as Record<string, unknown> | undefined;
      return typeof pi?.text === "string" && String(pi.text).endsWith("_END");
    });
    expect(pasteTransformCall).toBeTruthy();

    // FAZ-28: Deleting protected clip returns false -> keeps item & shows deleteFailed toast (never fake deleted)
    const delBtn = Array.from(host.querySelectorAll("button")).find(
      (b) => b.getAttribute("aria-label") === t("common.delete"),
    ) as HTMLButtonElement;
    delBtn.click();
    await flushUi(40);
    expect(host.textContent).toContain(t("ctx.deleteFailed"));
    expect(host.textContent).not.toContain(t("ctx.clipDeleted"));
    expect(host.querySelectorAll(".p-item").length).toBeGreaterThan(0);

    // FAZ-28: Set bulkDelMode & search query, then trigger panom://popup-hidden -> clears all transient UI state
    const bulkBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("popup.bulkSelect")),
    ) as HTMLButtonElement;
    expect(bulkBtn).toBeTruthy();
    bulkBtn.click();
    await flushUi(20);
    expect(bulkBtn.classList.contains("warn")).toBe(true);

    const searchEl = host.querySelector(
      `input[placeholder="${t("popup.searchPlaceholder")}"]`,
    ) as HTMLInputElement;
    searchEl.value = "Uzun";
    searchEl.dispatchEvent(new Event("input", { bubbles: true }));
    await flushUi(20);
    expect(searchEl.value).toBe("Uzun");

    emitMockEvent("panom://popup-hidden", null);
    await flushUi(30);
    expect(searchEl.value).toBe("");
    // On hide/reopen, Pano button resets unpressed & transient bulk mode is cleared
    expect(panoTopBtn.getAttribute("aria-pressed")).toBe("false");
    panoTopBtn.click();
    await flushUi(20);
    const bulkBtnAfter = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("popup.bulkSelect")),
    ) as HTMLButtonElement;
    expect(bulkBtnAfter.classList.contains("warn")).toBe(false);

    // FAZ-26 Search Expand: typing query and expanding inside search results MUST also render full resolved text (_END)
    searchEl.value = "LONG_CLIP";
    searchEl.dispatchEvent(new Event("input", { bubbles: true }));
    await flushUi(30);
    const searchExpandBtn = Array.from(host.querySelectorAll("button")).find(
      (b) => b.getAttribute("aria-label") === t("popup.expandBtn"),
    ) as HTMLButtonElement;
    expect(searchExpandBtn).toBeTruthy();
    searchExpandBtn.click();
    await flushUi(30);
    expect(host.querySelector('[data-testid="clip-expanded-clip-long-1"]')?.textContent).toContain(
      "_END",
    );

    // FAZ-26 Save as Note from context menu receives resolved full text
    const searchClipBtn = host.querySelector(".p-item-main") as HTMLButtonElement;
    searchClipBtn.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
    await flushUi(20);
    const saveNoteCtxBtn = Array.from(host.querySelectorAll(".ctx-item")).find((b) =>
      b.textContent?.includes(t("popup.saveAsNoteCtx")),
    ) as HTMLButtonElement;
    expect(saveNoteCtxBtn).toBeTruthy();
    saveNoteCtxBtn.click();
    await flushUi(40);
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "storage_create_note_block" && String(c.args?.content ?? "").endsWith("_END"),
      ),
    ).toBe(true);

    searchEl.value = "";
    searchEl.dispatchEvent(new Event("input", { bubbles: true }));
    await flushUi(20);

    // FAZ-27 Favorite Strip (B2 fix): pinned single-block secret note favorite chip MUST send isSensitive: true
    const favChipBtn = Array.from(host.querySelectorAll(".fav-chip")).find((b) =>
      b.textContent?.includes("Tek Gizli API"),
    ) as HTMLButtonElement;
    expect(favChipBtn).toBeTruthy();
    favChipBtn.click();
    await flushUi(30);
    expect(
      mock.calls.some((c) => {
        if (c.cmd !== "paste_item") return false;
        const pi = c.args?.input as Record<string, unknown> | undefined;
        return pi?.noteId === "note-secret-single" && pi?.isSensitive === true;
      }),
    ).toBe(true);

    // FAZ-27: Switch to "Genel" category and click single-block secret note -> paste_item gets isSensitive: true
    const genelTab = Array.from(host.querySelectorAll(".cat-strip button")).find((b) =>
      b.textContent?.includes("Genel"),
    ) as HTMLButtonElement;
    expect(genelTab).toBeTruthy();
    genelTab.click();
    await flushUi(30);

    const secretNoteRow = Array.from(host.querySelectorAll(".p-item")).find((el) =>
      el.textContent?.includes("Tek Gizli API"),
    ) as HTMLElement;
    expect(secretNoteRow).toBeTruthy();
    const secretNoteBtn = secretNoteRow.querySelector(".p-item-main") as HTMLButtonElement;
    expect(secretNoteBtn).toBeTruthy();
    secretNoteBtn.click();
    await flushUi(40);
    expect(
      mock.calls.some((c) => {
        if (c.cmd !== "paste_item") return false;
        const pi = c.args?.input as Record<string, unknown> | undefined;
        return pi?.noteId === "note-secret-single" && pi?.isSensitive === true;
      }),
    ).toBe(true);
  });

  it("FAZ-26 & G1: clipContentResolver handles 121-char ellipsis, emoji surrogate pairs, image guard, and cache invalidation", async () => {
    const mock = installSection5MockTauri({ longText: `${"X".repeat(120)}Y` });

    // 121-char string truncated to 120 + "…" (length 121 == charCount 121) MUST still trigger remote fetch
    expect(
      clipNeedsRemoteTextResolution({
        id: "clip-121",
        type: "text",
        content: `${"X".repeat(120)}…`,
        charCount: 121,
        sensitivity: "normal",
      }),
    ).toBe(true);

    // Surrogate-pair emoji string (80 emojis + 45 A = 125 Unicode scalars vs 201 UTF-16 length preview)
    const emojiPreview = `${"😀".repeat(80)}${"A".repeat(40)}…`;
    expect(emojiPreview.length).toBeGreaterThan(125);
    expect(
      clipNeedsRemoteTextResolution({
        id: "clip-emoji",
        type: "text",
        content: emojiPreview,
        charCount: 125,
        sensitivity: "normal",
      }),
    ).toBe(true);

    // Image clip with short ocrPreview and larger image preview charCount MUST NOT call storage_get_clip_content
    const imgResolved = await resolveFullClipContent({
      id: "clip-img-1",
      type: "image",
      content: "OK",
      charCount: 28,
      sensitivity: "normal",
    });
    expect(imgResolved).toBe("OK");
    expect(mock.calls.some((c) => c.cmd === "storage_get_clip_content")).toBe(false);

    // Fetch, hit LRU cache on 2nd call, then invalidate and verify re-fetch
    const first = await resolveFullClipContent({
      id: "clip-121",
      type: "text",
      content: `${"X".repeat(120)}…`,
      charCount: 121,
      sensitivity: "normal",
    });
    expect(first).toBe(`${"X".repeat(120)}Y`);
    const second = await resolveFullClipContent({
      id: "clip-121",
      type: "text",
      content: `${"X".repeat(120)}…`,
      charCount: 121,
      sensitivity: "normal",
    });
    expect(second).toBe(`${"X".repeat(120)}Y`);
    expect(mock.calls.filter((c) => c.cmd === "storage_get_clip_content").length).toBe(1);

    invalidateClipCache("clip-121");
    await resolveFullClipContent({
      id: "clip-121",
      type: "text",
      content: `${"X".repeat(120)}…`,
      charCount: 121,
      sensitivity: "normal",
    });
    expect(mock.calls.filter((c) => c.cmd === "storage_get_clip_content").length).toBe(2);
  });

  it("FAZ-29 & FAZ-31: switches compact panes in Notes, Clipboard, TOTP, and Trash cleanly and renders honest feature-disabled hotkey state", async () => {
    const mock = installSection5MockTauri({ quickActionsFeatureEnabled: false });
    const host = document.createElement("div");
    document.body.appendChild(host);

    disposers.push(render(() => <StudioApp />, host));
    await flushUi(60);

    // FAZ-29: Verify compact pane & drawer class transitions in single StudioApp instance
    const layout = host.querySelector(".studio-layout") as HTMLElement;
    expect(layout.classList.contains("compact-list")).toBe(true);

    const foldersBtn = Array.from(host.querySelectorAll(".compact-only-btn")).find((b) =>
      b.textContent?.includes(t("studio.compactFoldersBtn")),
    ) as HTMLButtonElement;
    foldersBtn.click();
    await flushUi(20);
    expect(layout.classList.contains("drawer-open")).toBe(true);

    const noteCard = host.querySelector(".note-row") as HTMLButtonElement;
    noteCard.click();
    await flushUi(20);
    expect(layout.classList.contains("compact-detail")).toBe(true);
    expect(layout.classList.contains("drawer-open")).toBe(false);

    const backBtn = Array.from(host.querySelectorAll(".compact-only-btn")).find((b) =>
      b.textContent?.includes(t("studio.compactListBtn")),
    ) as HTMLButtonElement;
    backBtn.click();
    await flushUi(20);
    expect(layout.classList.contains("compact-list")).toBe(true);

    // FAZ-29 A2 + H2: Check ClipboardView expand + TotpView + TrashView compact Folders button + Escape close
    const clipNavBtn = Array.from(host.querySelectorAll(".nav-row-btn")).find((b) =>
      b.textContent?.includes(t("sidebar.recentClips")),
    ) as HTMLButtonElement;
    clipNavBtn.click();
    await flushUi(30);
    const clipExpandBtn = Array.from(host.querySelectorAll(".clip-list-row button")).find(
      (b) => b.getAttribute("aria-label") === t("popup.expandBtn"),
    ) as HTMLButtonElement;
    expect(clipExpandBtn).toBeTruthy();
    clipExpandBtn.click();
    await flushUi(30);
    expect(host.querySelector('[data-testid="clip-expanded-clip-long-1"]')?.textContent).toContain(
      "_END",
    );

    const totpNavBtn = Array.from(host.querySelectorAll(".nav-row-btn")).find((b) =>
      b.textContent?.includes(t("sidebar.totp")),
    ) as HTMLButtonElement;
    totpNavBtn.click();
    await flushUi(20);
    const totpFoldersBtn = host.querySelector(
      "main[aria-label] .compact-only-btn",
    ) as HTMLButtonElement;
    expect(totpFoldersBtn).toBeTruthy();
    totpFoldersBtn.click();
    await flushUi(15);
    expect(layout.classList.contains("drawer-open")).toBe(true);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await flushUi(15);
    expect(layout.classList.contains("drawer-open")).toBe(false);

    const trashNavBtn = Array.from(host.querySelectorAll(".nav-row-btn")).find((b) =>
      b.textContent?.includes(t("sidebar.trash")),
    ) as HTMLButtonElement;
    trashNavBtn.click();
    await flushUi(20);
    expect(host.querySelector("main[aria-label] .compact-only-btn")).toBeTruthy();

    // FAZ-31: Open Settings -> Shortcuts from StudioApp Sidebar and check both toggle + feature-disabled badge
    const settingsBtn = host.querySelector(
      `button[aria-label="${t("sidebar.settings")}"]`,
    ) as HTMLButtonElement;
    expect(settingsBtn).toBeTruthy();
    settingsBtn.click();
    await flushUi(30);

    const shortcutsTabBtn = Array.from(host.querySelectorAll(".settings-tab-btn")).find((b) =>
      b.textContent?.includes(t("settings.tabShortcuts")),
    ) as HTMLButtonElement;
    expect(shortcutsTabBtn).toBeTruthy();
    shortcutsTabBtn.click();
    await flushUi(30);

    const ocrRow = host.querySelector('[data-testid="sys-hotkey-ocr"]') as HTMLElement;
    const qaRow = host.querySelector('[data-testid="sys-hotkey-quickActions"]') as HTMLElement;
    const blurRow = host.querySelector('[data-testid="sys-hotkey-privacyBlur"]') as HTMLElement;
    expect(ocrRow?.textContent).toContain("Alt + Shift + O");
    expect(blurRow?.textContent).toContain(t("settings.registered"));
    expect(qaRow?.textContent).toContain(t("settings.hkFeatureDisabled"));
    expect(qaRow?.textContent).not.toContain(t("settings.conflict"));
    expect(host.querySelector('[data-testid="hook-watchdog-stats"]')).toBeTruthy();

    const blurToggleBtn = blurRow.querySelector("button") as HTMLButtonElement;
    blurToggleBtn.click();
    await flushUi(40);
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "update_input_config" &&
          (c.args?.config as Record<string, unknown>)?.privacyBlurHotkeyEnabled === false,
      ),
    ).toBe(true);
  });

  it("FAZ-33: preserves exact DOM node focus & caret in title/domains/label/value AND keeps block #2 DOM node when deleting block #1", async () => {
    installSection5MockTauri();
    const host = document.createElement("div");
    document.body.appendChild(host);

    let ctx!: ReturnType<typeof useStudio>;
    const Capture = () => {
      ctx = useStudio();
      return null;
    };

    disposers.push(
      render(
        () => (
          <StudioProvider>
            <Capture />
            <NoteWorkspace />
          </StudioProvider>
        ),
        host,
      ),
    );
    await flushUi(60);

    ctx.selectNote("note-edit-1");
    await flushUi(20);
    const active = ctx.activeNote();
    expect(active).toBeTruthy();
    if (active) ctx.enterEditMode(active);
    await flushUi(30);

    // Check title & domainsInput mid-string caret stability
    const titleInput = host.querySelector(
      `input[aria-label="${t("ws.titleAria")}"]`,
    ) as HTMLInputElement;
    titleInput.focus();
    titleInput.value = "DüXzenlenecek Not";
    titleInput.setSelectionRange(3, 3);
    titleInput.dispatchEvent(new Event("input", { bubbles: true }));
    await flushUi(15);
    expect(document.activeElement).toBe(titleInput);
    expect(titleInput.selectionStart).toBe(3);

    const domainsInput = host.querySelector(
      `input[aria-label="${t("ws.domainsAria")}"]`,
    ) as HTMLInputElement;
    domainsInput.focus();
    domainsInput.value = "giXthub.com";
    domainsInput.setSelectionRange(3, 3);
    domainsInput.dispatchEvent(new Event("input", { bubbles: true }));
    await flushUi(15);
    expect(document.activeElement).toBe(domainsInput);
    expect(domainsInput.selectionStart).toBe(3);

    // Check block label & value mid-string caret stability
    const labelInput = host.querySelectorAll(
      `input[aria-label="${t("ws.blockLabelAria")}"]`,
    )[0] as HTMLInputElement;
    expect(labelInput).toBeTruthy();
    labelInput.focus();
    labelInput.value = "İçXerik";
    labelInput.setSelectionRange(3, 3);
    labelInput.dispatchEvent(new Event("input", { bubbles: true }));
    await flushUi(15);
    expect(document.activeElement).toBe(labelInput);
    expect(labelInput.selectionStart).toBe(3);

    // Delete block 0 while keeping block 1's exact <textarea> DOM identity intact via reconcile(key: "id")
    const areasBefore = host.querySelectorAll("textarea.block-editor");
    expect(areasBefore.length).toBe(2);
    const secondAreaRef = areasBefore[1] as HTMLTextAreaElement;
    const firstDeleteBtn = host.querySelector(
      `button[aria-label="${t("ws.deleteBlock")}"]`,
    ) as HTMLButtonElement;
    expect(firstDeleteBtn).toBeTruthy();
    firstDeleteBtn.click();
    await flushUi(25);

    const areasAfter = host.querySelectorAll("textarea.block-editor");
    expect(areasAfter.length).toBe(1);
    expect(areasAfter[0]).toBe(secondAreaRef);

    secondAreaRef.focus();
    secondAreaRef.value = "KoXrunacak Odak Metni";
    secondAreaRef.setSelectionRange(3, 3);
    secondAreaRef.dispatchEvent(new Event("input", { bubbles: true }));
    await flushUi(15);
    expect(host.querySelector("textarea.block-editor")).toBe(secondAreaRef);
    expect(document.activeElement).toBe(secondAreaRef);
    expect(secondAreaRef.selectionStart).toBe(3);
  });
});
