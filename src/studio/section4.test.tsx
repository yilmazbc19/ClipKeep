import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { QueueHud } from "../hud/QueueHud";
import { setLanguagePreference, t } from "../lib/i18n";
import {
  resolveDynamicVars,
  resolveTemplateVars,
  transformText,
  transformUppercase,
} from "../lib/panomEngines";
import { MiniPopup } from "../popup/MiniPopup";
import { SnippetPickerShell } from "../windows/SnippetPickerShell";
import { ClipboardView } from "./ClipboardView";
import { NoteListPane } from "./NoteListPane";
import { NoteWorkspace } from "./NoteWorkspace";
import { SettingsDialog } from "./SettingsDialog";
import { Sidebar } from "./Sidebar";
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

interface Section4MockOpts {
  failSensitiveCopy?: boolean;
  failBackup?: boolean;
  failPin?: boolean;
  vaultUnlocked?: boolean;
  peekSecretText?: string;
}

function installSection4MockTauri(opts: Section4MockOpts = {}) {
  const calls: Array<{ cmd: string; args: Record<string, unknown> | undefined }> = [];
  let activeProfileId = "all";
  let folders = [
    {
      id: "fld-work",
      name: "İş Klasörü",
      icon: "folder",
      color: "#4f46e5",
      isLocked: false,
      sortOrder: 0,
      profileId: "is",
      createdAt: 10,
      updatedAt: 10,
    },
    {
      id: "fld-genel",
      name: "Genel",
      icon: "folder",
      color: "#0ea5e9",
      isLocked: false,
      sortOrder: 1,
      profileId: null,
      createdAt: 10,
      updatedAt: 10,
    },
  ];
  const notes = [
    {
      id: "note-sec-1",
      folderId: "fld-work",
      title: "API Erişim Anahtarları",
      category: "genel",
      preview: "Gizli Not",
      isPinned: false,
      isFavorite: false,
      isLocked: false,
      targetDomains: [],
      tags: [],
      useCount: 1,
      createdAt: 100,
      updatedAt: 100,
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
    "note-sec-1": [
      {
        id: "blk-secret-1",
        noteId: "note-sec-1",
        blockOrder: 0,
        blockType: "secret",
        label: "Token",
        content: "sk_live_SUPER_SECRET_KEY_999",
        isLocked: true,
        isChecked: null,
        updatedAt: 100,
      },
    ],
  };

  const clips = [
    {
      id: "clip-secret-1",
      contentType: "text",
      preview: "••••••",
      charCount: 22,
      byteSize: 22,
      sourceApp: "1password.exe",
      sourceTitle: "Vault Secret",
      sensitivity: "secret",
      isPinned: false,
      useCount: 1,
      createdAt: 1_700_000_000_000,
      lastUsedAt: 1_700_000_000_000,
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
    },
  ];

  const profiles = [
    {
      id: "is",
      name: "İş",
      icon: "briefcase",
      color: "#4f46e5",
      processHints: ["code.exe"],
      domainHints: [],
      updatedAt: 10,
    },
    {
      id: "kisisel",
      name: "Kişisel",
      icon: "home",
      color: "#10b981",
      processHints: [],
      domainHints: [],
      updatedAt: 10,
    },
  ];

  const invoke = vi.fn(async (cmd: string, args?: Record<string, unknown>) => {
    calls.push({ cmd, args });
    switch (cmd) {
      case "storage_list_folders":
        return activeProfileId === "all"
          ? folders
          : folders.filter((f) => !f.profileId || f.profileId === activeProfileId);
      case "storage_delete_folder": {
        const id = String(args?.id ?? "");
        const reassign = args?.reassignToFolderId as string | null | undefined;
        const sendToTrash = Boolean(args?.sendToTrash);
        folders = folders.filter((f) => f.id !== id);
        if (sendToTrash) {
          notes.length = 0;
        } else if (reassign) {
          for (const n of notes) {
            if (n.folderId === id) n.folderId = reassign;
          }
        }
        return true;
      }
      case "notes_list_all":
        return notes;
      case "storage_read_note_blocks":
        return blocksByNote[String(args?.noteId ?? "")] ?? [];
      case "storage_list_clips_filtered":
        return clips;
      case "storage_search_clips":
        return [
          {
            ...clips[0],
            id: "clip-archive-hit",
            preview: "Eski Arşiv Kopyası Fatura #2025",
            sensitivity: "normal",
            sourceApp: "archive.exe",
          },
        ];
      case "storage_unified_search":
        return {
          clips: [clips[0]],
          notes,
          totp: [
            {
              id: "totp-hit-1",
              issuer: "GitHub",
              accountName: "dev@panom.app",
              algorithm: "sha1",
              digits: 6,
              period: 30,
              code: "123456",
              nextCode: "654321",
              remainingSecs: 15,
              useCount: 1,
              isLocked: false,
            },
          ],
        };
      case "storage_peek_secret_clip":
        return opts.peekSecretText ?? "REVEALED_SECRET_VALUE_42";
      case "storage_copy_clip_to_clipboard":
        return true;
      case "copy_sensitive_text_to_clipboard":
        if (opts.failSensitiveCopy) {
          throw { code: "E_WIN32", message: "Secure clipboard unavailable" };
        }
        return true;
      case "storage_toggle_pin":
        if (opts.failPin) {
          throw { code: "E_DATABASE", message: "DB read-only pin failure" };
        }
        return true;
      case "storage_create_backup":
        if (opts.failBackup) {
          throw { code: "E_IO", message: "Disk full during backup" };
        }
        return "C:\\backups\\ok.bak";
      case "storage_restore_backup":
        if (opts.failBackup) {
          throw { code: "E_CRYPTO", message: "Corrupted backup header" };
        }
        return true;
      case "storage_run_quota_sweep":
        return { removedRows: 4, orphanRemoved: 2 };
      case "release_run_security_audit":
        return {
          passed: true,
          scannedFiles: 6,
          scannedBytes: 64_000,
          plaintextLeaksFound: 0,
          dbWalShmChecked: true,
          blobsChecked: true,
          logsChecked: true,
          vaultConfigured: true,
          vaultUnlocked: opts.vaultUnlocked ?? true,
          ramPinnedKeys: true,
          workingSetMb: 19.4,
          privateMb: 7.2,
          findings: [],
        };
      case "snippets_sandbox_test":
        return {
          matched: true,
          trigger: ";mail",
          ambiguousCount: 0,
          outputText: "destek@panom.app",
          cursorPos: null,
          isSensitive: false,
          unresolvedPrompts: [],
          deleteChars: 5,
          elapsedUs: 12,
        };
      case "snippets_set_enabled":
        if (opts.failBackup) {
          throw { code: "E_DATABASE", message: "Snippet update rejected" };
        }
        return true;
      case "system_set_active_profile":
        activeProfileId = String(args?.profileId ?? "all");
        return activeProfileId;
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
          profiles,
          appRules: [],
          recentApps: [],
          activeProfileId,
          autostartOsEnabled: true,
          resolvedDark: true,
        };
      case "get_storage_diagnostics":
        return {
          sqliteVersion: "3.46.0",
          cipherSuite: "XChaCha20-Poly1305",
          strictDefensiveWal: true,
          schemaVersion: 11,
          dbBytes: 128 * 1024,
          blobsBytes: 16 * 1024,
          clipboardCount: clips.length,
          lockedBlocksCount: 1,
          ramPublicDocs: 5,
          ramVaultDocs: 1,
          localDekRamLocked: true,
          localDekProvider: "dpapi",
          vaultConfigured: true,
          vaultUnlocked: opts.vaultUnlocked ?? true,
          vaultAutoLockRemainingSecs: 300,
          failedUnlockAttempts: 0,
          quickCheckOk: true,
          lastSearchUs: 15,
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
          vaultUnlocked: opts.vaultUnlocked ?? true,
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
      case "get_input_telemetry":
        return {
          hookActive: true,
          hotkeyPopupRegistered: true,
          hotkeyQuickCaptureRegistered: true,
          config: {
            holdMs: 320,
            moveTolerancePx: 14,
            longPressButton: "both",
            popupHotkey: { modifiers: ["alt"], key: "V" },
            blacklistProcesses: [],
            suppressInFullscreen: true,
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
      case "snippets_list":
        return [
          {
            id: "sn-1",
            trigger: ";mail",
            title: "Destek Maili",
            expansion: "destek@panom.app",
            expansionPreview: "destek@panom.app",
            triggerMode: "boundary",
            pasteMode: "auto",
            isLocked: false,
            isEnabled: true,
            targetDomains: [],
            targetProcesses: [],
            useCount: 4,
            updatedAt: 100,
          },
        ];
      case "notes_delete":
      case "notes_empty_trash":
      case "templates_delete":
        if (opts.failBackup) {
          throw { code: "E_DATABASE", message: "Delete operation denied" };
        }
        return true;
      case "snippets_picker_get_session":
        return {
          active: false,
          trigger: "",
          deleteChars: 0,
          matches: [],
          promptFields: [],
        };
      case "notes_list_trashed":
        return [
          {
            id: "trash-1",
            title: "Silinecek Çöp Notu",
            preview: "Test içerik",
            categoryName: "Genel",
            deletedAt: 100,
            daysLeft: 12,
          },
        ];
      case "storage_list_backups":
      case "templates_list":
      case "app_rules_list":
      case "totp_list_live":
        return [];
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
      case "get_popup_context":
        return {
          processName: "code.exe",
          windowTitle: "VS Code",
          domain: null,
          isBrowser: false,
        };
      case "get_context_recommendations":
        return { clips: [], notes: [] };
      case "transforms_get_quick_actions_session":
        return { active: false };
      case "system_get_os_locale":
        return "en-US";
      case "system_set_ui_locale":
      case "hide_popup":
      case "sticky_session_start":
      case "transforms_close_quick_actions":
        return true;
      case "system_take_pending_studio_tab":
      case "system_take_pending_studio_note":
        return null;
      default:
        return null;
    }
  });

  (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = { invoke };
  return {
    calls,
    invoke,
    simulateTrayProfileChange: (id: string) => {
      activeProfileId = id;
      emitMockEvent("panom://profile-changed", id);
    },
  };
}

async function flushUi(ms = 35) {
  await new Promise((r) => setTimeout(r, ms));
}

describe("Section 4 E2E Workflows (FAZ-16 .. FAZ-25)", () => {
  const disposers: Array<() => void> = [];

  beforeEach(() => {
    document.body.innerHTML = "";
    eventListeners.clear();
    localStorage.clear();
    setLanguagePreference("tr", false);
    if (!HTMLDialogElement.prototype.showModal) {
      HTMLDialogElement.prototype.showModal = function (this: HTMLDialogElement) {
        this.setAttribute("open", "");
      };
      HTMLDialogElement.prototype.close = function (this: HTMLDialogElement) {
        this.removeAttribute("open");
      };
    }
  });

  afterEach(() => {
    for (const d of disposers.splice(0)) d();
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    vi.useRealTimers();
    vi.restoreAllMocks();
    document.body.innerHTML = "";
  });

  it("FAZ-16: secret block copy routes strictly to copySensitiveTextToClipboard with zero navigator.clipboard fallback & copyClip avoids double-write", async () => {
    const writeTextSpy = vi.fn(async () => {});
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText: writeTextSpy },
      configurable: true,
    });

    const mock = installSection4MockTauri({ failSensitiveCopy: false });
    const host = document.createElement("div");
    document.body.appendChild(host);

    let ctx!: ReturnType<typeof useStudio>;
    const Capture = () => {
      ctx = useStudio();
      return null;
    };

    const dispose = render(
      () => (
        <StudioProvider>
          <Capture />
          <NoteWorkspace />
          <ClipboardView />
        </StudioProvider>
      ),
      host,
    );
    disposers.push(dispose);
    await flushUi(70);

    // Click secret block Copy in NoteWorkspace
    const copyBtns = Array.from(host.querySelectorAll("button")).filter((b) =>
      b.textContent?.includes(t("common.copy")),
    );
    expect(copyBtns.length).toBeGreaterThan(0);
    copyBtns[0].click();
    await flushUi(30);

    expect(mock.calls.some((c) => c.cmd === "copy_sensitive_text_to_clipboard")).toBe(true);
    expect(writeTextSpy).not.toHaveBeenCalled();
    expect(ctx.toasts().some((x) => x.msg.includes("30"))).toBe(true);

    // copyClip in Tauri uses only storage_copy_clip_to_clipboard (no navigator.clipboard writeText)
    await ctx.copyClip(ctx.clips()[0]);
    expect(mock.calls.some((c) => c.cmd === "storage_copy_clip_to_clipboard")).toBe(true);
    expect(writeTextSpy).not.toHaveBeenCalled();

    // Now simulate failure -> MUST NOT silently fall back to navigator.clipboard.writeText
    dispose();
    const failMock = installSection4MockTauri({ failSensitiveCopy: true });
    let failCtx!: ReturnType<typeof useStudio>;
    const FailCapture = () => {
      failCtx = useStudio();
      return null;
    };
    const host2 = document.createElement("div");
    document.body.appendChild(host2);
    disposers.push(
      render(
        () => (
          <StudioProvider>
            <FailCapture />
          </StudioProvider>
        ),
        host2,
      ),
    );
    await flushUi(50);

    const ok = await failCtx.copyText("ULTRA_SECRET", true);
    expect(ok).toBe(false);
    expect(failMock.calls.some((c) => c.cmd === "copy_sensitive_text_to_clipboard")).toBe(true);
    expect(writeTextSpy).not.toHaveBeenCalled();
    expect(failCtx.toasts().some((x) => x.msg.includes("Secure clipboard unavailable"))).toBe(true);
  });

  it("FAZ-18: resolves active locale accurately (en -> INTELLIJ, tr -> İSTANBUL) and supports universal template vars", () => {
    setLanguagePreference("en", false);
    expect(transformUppercase("intellij")).toBe("INTELLIJ");
    expect(transformText("title", "upper")).toBe("TITLE");

    setLanguagePreference("tr", false);
    expect(transformUppercase("istanbul")).toBe("İSTANBUL");

    const now = new Date(2026, 5, 15, 9, 5);
    const dyn = resolveDynamicVars(
      "{{today}} | {{tomorrow}} | {{time}} | {{clipboard}}",
      "abc",
      now,
    );
    expect(dyn).toContain("09:05");
    expect(dyn).toContain("abc");
    expect(dyn).not.toContain("{{today}}");
    expect(dyn).not.toContain("{{tomorrow}}");

    const tpl = resolveTemplateVars("{{today}} {{time}} {{clipboard}}", "hello-world");
    expect(tpl).toContain("hello-world");
    expect(tpl).not.toContain("{{today}}");
    expect(tpl).not.toContain("{{time}}");
  });

  it("FAZ-19 & FAZ-20: syncs active profile across Sidebar/tray event and opens safe folder delete dialog with Move & Trash options", async () => {
    const mock = installSection4MockTauri();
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
            <Sidebar />
          </StudioProvider>
        ),
        host,
      ),
    );
    await flushUi(60);

    // FAZ-19 profile selector
    const profileSel = host.querySelector("#sidebar-profile-select") as HTMLSelectElement;
    expect(profileSel).toBeTruthy();
    expect(profileSel.value).toBe("all");
    profileSel.value = "is";
    profileSel.dispatchEvent(new Event("change", { bubbles: true }));
    await flushUi(40);
    expect(
      mock.calls.some((c) => c.cmd === "system_set_active_profile" && c.args?.profileId === "is"),
    ).toBe(true);

    mock.simulateTrayProfileChange("kisisel");
    await flushUi(40);
    expect(ctx.activeProfileId()).toBe("kisisel");

    // Reset profile back to all so both folders remain listed
    await ctx.switchActiveProfile("all");
    await flushUi(40);

    // FAZ-20: open context menu on İş Klasörü (has 1 note) and delete moving notes to Genel
    const moreBtns = host.querySelectorAll(".nav-row-more");
    expect(moreBtns.length).toBeGreaterThan(0);
    (moreBtns[0] as HTMLButtonElement).click();
    await flushUi(20);

    const delCtxBtn = Array.from(host.querySelectorAll(".ctx-item")).find((b) =>
      b.textContent?.includes(t("sidebar.deleteCat")),
    ) as HTMLButtonElement;
    expect(delCtxBtn).toBeTruthy();
    delCtxBtn.click();
    await flushUi(20);

    const dialog = host.querySelector(".confirm-dialog") as HTMLDialogElement;
    expect(dialog.hasAttribute("open")).toBe(true);
    expect(dialog.textContent).toContain("1");

    const targetSelect = host.querySelector("#delete-folder-target-select") as HTMLSelectElement;
    expect(targetSelect.value).toBe("fld-genel");

    const moveBtn = Array.from(dialog.querySelectorAll("button")).find(
      (b) => b.textContent?.trim() === t("ctx.deleteFolderMoveBtn"),
    ) as HTMLButtonElement;
    moveBtn.click();
    await flushUi(50);

    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "storage_delete_folder" &&
          c.args?.id === "fld-work" &&
          c.args?.reassignToFolderId === "fld-genel" &&
          c.args?.sendToTrash === false,
      ),
    ).toBe(true);

    // Also test sendToTrash path on remaining folder when a note exists in fld-genel
    const remMore = host.querySelectorAll(".nav-row-more");
    (remMore[0] as HTMLButtonElement).click();
    await flushUi(20);
    const delBtn2 = Array.from(host.querySelectorAll(".ctx-item")).find(
      (b) => b.textContent?.trim() === t("sidebar.deleteCat"),
    ) as HTMLButtonElement;
    delBtn2.click();
    await flushUi(20);
    const trashMoveBtn = Array.from(host.querySelectorAll(".confirm-dialog button")).find(
      (b) => b.textContent?.trim() === t("ctx.deleteFolderTrashBtn"),
    ) as HTMLButtonElement;
    trashMoveBtn.click();
    await flushUi(50);
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "storage_delete_folder" &&
          c.args?.id === "fld-genel" &&
          c.args?.sendToTrash === true,
      ),
    ).toBe(true);
  });

  it("FAZ-21 & FAZ-24 & FAZ-25: surfaces backup/snippet errors honestly, tests snippet sandbox, runs quota sweep & security audit", async () => {
    const mock = installSection4MockTauri({ failBackup: true });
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
            <SettingsDialog />
          </StudioProvider>
        ),
        host,
      ),
    );
    await flushUi(60);

    ctx.setSettingsTab("backup");
    ctx.setSettingsOpen(true);
    await flushUi(30);

    // Trigger instant backup -> MUST show real IO error and NOT success toast
    const instantBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("settings.instantBackupBtn")),
    ) as HTMLButtonElement;
    instantBtn.click();
    await flushUi(40);
    expect(ctx.toasts().some((x) => x.msg.includes("Disk full during backup"))).toBe(true);
    expect(ctx.toasts().some((x) => x.msg === t("settings.instantBackupDone"))).toBe(false);

    // FAZ-25 Quota Sweep
    const sweepBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("settings.quotaSweepBtn")),
    ) as HTMLButtonElement;
    sweepBtn.click();
    await flushUi(40);
    expect(mock.calls.some((c) => c.cmd === "storage_run_quota_sweep")).toBe(true);
    const sweepOut = host.querySelector('[data-testid="quota-sweep-result"]');
    expect(sweepOut?.textContent).toContain("4");
    expect(sweepOut?.textContent).toContain("2");

    // FAZ-24 Snippet Sandbox
    ctx.setSettingsTab("snippets");
    await flushUi(30);
    const sandboxInput = host.querySelector(
      `input[placeholder="${t("settings.snipSandboxPlaceholder")}"]`,
    ) as HTMLInputElement;
    sandboxInput.value = ";mail";
    sandboxInput.dispatchEvent(new Event("input", { bubbles: true }));
    const sandboxBtn = Array.from(host.querySelectorAll("button")).find(
      (b) => b.textContent?.trim() === t("settings.snipSandboxBtn"),
    ) as HTMLButtonElement;
    sandboxBtn.click();
    await flushUi(40);
    expect(mock.calls.some((c) => c.cmd === "snippets_sandbox_test")).toBe(true);
    expect(host.querySelector('[data-testid="snippet-sandbox-result"]')?.textContent).toContain(
      "destek@panom.app",
    );

    // FAZ-25 Security Audit Card
    ctx.setSettingsTab("security");
    await flushUi(30);
    const auditBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("settings.securityAuditBtn")),
    ) as HTMLButtonElement;
    auditBtn.click();
    await flushUi(40);
    expect(mock.calls.some((c) => c.cmd === "release_run_security_audit")).toBe(true);
    const card = host.querySelector('[data-testid="security-audit-card"]');
    expect(card?.textContent).toContain(t("settings.securityAuditPassed"));
    expect(card?.textContent).toContain(t("settings.securityAuditCounts", { files: 6, leaks: 0 }));

    // Verify StudioContext also blocks fake success toast on trash/template failures
    await ctx.purgeTrashedNote("trash-1");
    expect(ctx.trash().length).toBe(1);
    expect(ctx.toasts().some((x) => x.msg.includes("Delete operation denied"))).toBe(true);
    expect(ctx.toasts().some((x) => x.msg === t("ctx.trashPurged"))).toBe(false);
  });

  it("FAZ-22 & FAZ-23 & FAZ-24: localizes document.title live, runs 8s Secret Peek with vault-lock clear, and searches full clip archive", async () => {
    const mock = installSection4MockTauri({ vaultUnlocked: true, peekSecretText: "TOP_SECRET_99" });
    const host = document.createElement("div");
    document.body.appendChild(host);

    disposers.push(
      render(
        () => (
          <>
            <StudioApp />
            <StudioProvider>
              <NoteListPane />
              <ClipboardView />
            </StudioProvider>
          </>
        ),
        host,
      ),
    );
    await flushUi(70);

    // FAZ-22 reactive title
    expect(document.title).toBe("Panom Windows Stüdyo");
    setLanguagePreference("en", false);
    await flushUi(20);
    expect(document.title).toBe("Panom Windows Studio");
    setLanguagePreference("tr", false);
    await flushUi(20);

    // FAZ-23: Peek secret clip and auto-clear on vault-locked
    const peekBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("clip.peekBtn")),
    ) as HTMLButtonElement;
    expect(peekBtn).toBeTruthy();
    peekBtn.click();
    await flushUi(40);
    expect(
      mock.calls.some(
        (c) => c.cmd === "storage_peek_secret_clip" && c.args?.id === "clip-secret-1",
      ),
    ).toBe(true);
    expect(host.querySelector('[data-testid="peek-clip-text-clip-secret-1"]')?.textContent).toBe(
      "TOP_SECRET_99",
    );

    emitMockEvent("panom://vault-locked", null);
    await flushUi(30);
    expect(host.querySelector('[data-testid="peek-clip-text-clip-secret-1"]')).toBeNull();

    // FAZ-24: debounced storageSearchClips archive search & unified search in NoteListPane
    const clipSearch = host.querySelector(
      `input[aria-label="${t("clip.searchAria")}"]`,
    ) as HTMLInputElement;
    clipSearch.value = "Fatura";
    clipSearch.dispatchEvent(new Event("input", { bubbles: true }));

    const noteSearch = host.querySelector(
      `input[aria-label="${t("list.searchAria")}"]`,
    ) as HTMLInputElement;
    noteSearch.value = "API";
    noteSearch.dispatchEvent(new Event("input", { bubbles: true }));

    await flushUi(320);
    expect(mock.calls.some((c) => c.cmd === "storage_search_clips")).toBe(true);
    expect(mock.calls.some((c) => c.cmd === "storage_unified_search")).toBe(true);
    expect(host.textContent).toContain("Eski Arşiv Kopyası Fatura #2025");
    expect(host.querySelector('[data-testid="unified-archive-results"]')?.textContent).toContain(
      "GitHub",
    );

    // Verify QueueHud & SnippetPickerShell update document.title reactively too
    const hudHost = document.createElement("div");
    document.body.appendChild(hudHost);
    const dispHud = render(() => <QueueHud />, hudHost);
    await flushUi(30);
    setLanguagePreference("en", false);
    await flushUi(20);
    expect(document.title).toBe("Panom Queue HUD");
    dispHud();

    const pickerHost = document.createElement("div");
    document.body.appendChild(pickerHost);
    const dispPicker = render(() => <SnippetPickerShell />, pickerHost);
    await flushUi(30);
    expect(document.title).toBe("Panom Snippet Picker");
    dispPicker();
    setLanguagePreference("tr", false);

    // Verify MiniPopup also mounts, syncs panom://profile-changed, and clears Peek on panom://popup-hidden
    const popupHost = document.createElement("div");
    document.body.appendChild(popupHost);
    disposers.push(render(() => <MiniPopup />, popupHost));
    await flushUi(60);
    const beforeCalls = mock.calls.filter((c) => c.cmd === "storage_list_folders").length;
    emitMockEvent("panom://profile-changed", "is");
    await flushUi(40);
    const afterCalls = mock.calls.filter((c) => c.cmd === "storage_list_folders").length;
    expect(afterCalls).toBeGreaterThan(beforeCalls);

    const panoTopBtn = popupHost.querySelector(
      '[data-testid="popup-pano-btn"]',
    ) as HTMLButtonElement;
    expect(panoTopBtn).toBeTruthy();
    panoTopBtn.click();
    await flushUi(25);

    const popupPeekBtn = Array.from(popupHost.querySelectorAll("button")).find(
      (b) => b.getAttribute("aria-label") === t("clip.peekBtn"),
    ) as HTMLButtonElement;
    expect(popupPeekBtn).toBeTruthy();
    popupPeekBtn.click();
    await flushUi(40);
    expect(popupHost.textContent).toContain("TOP_SECRET_99");

    emitMockEvent("panom://popup-hidden", null);
    await flushUi(30);
    expect(popupHost.textContent).not.toContain("TOP_SECRET_99");
  });
});
