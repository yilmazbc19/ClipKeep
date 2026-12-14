import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { QueueHud } from "../hud/QueueHud";
import { setLanguagePreference, t } from "../lib/i18n";
import { copySensitiveTextToClipboard, parseTemplatePromptsRequiredError } from "../lib/ipc";
import {
  clearRememberedTemplatePrompts,
  prefillTemplatePromptValues,
} from "../lib/templatePrompts";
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

interface Section7MockOpts {
  vaultConfigured?: boolean;
  vaultUnlocked?: boolean;
  promptOnce?: boolean | number;
  hudSourceNoteId?: string | null;
  tabChainAborted?: boolean;
}

function installSection7MockTauri(opts: Section7MockOpts = {}) {
  const calls: Array<{ cmd: string; args: Record<string, unknown> | undefined }> = [];
  let vaultConfigured = opts.vaultConfigured ?? false;
  let vaultUnlocked = opts.vaultUnlocked ?? false;
  let promptRequiredLeft =
    typeof opts.promptOnce === "number" ? opts.promptOnce : opts.promptOnce ? 1 : 0;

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
      id: "note-a",
      folderId: "fld-1",
      title: "Çoklu Form Notu",
      category: "fld-1",
      preview: "{{girdi:Ad}} / {{girdi:IBAN}}",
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
      id: "note-totp",
      folderId: "fld-1",
      title: "TOTP Notu",
      category: "fld-1",
      preview: "Kod={{totp:GitHub}}",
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
    "note-a": [
      {
        id: "blk-a1",
        noteId: "note-a",
        blockOrder: 0,
        blockType: "text",
        label: "Ad",
        content: "{{girdi:Ad}}",
        isLocked: false,
        isChecked: null,
        updatedAt: 100,
      },
      {
        id: "blk-a2",
        noteId: "note-a",
        blockOrder: 1,
        blockType: "text",
        label: "IBAN",
        content: "{{girdi:IBAN}}",
        isLocked: false,
        isChecked: null,
        updatedAt: 100,
      },
    ],
    "note-totp": [
      {
        id: "blk-totp1",
        noteId: "note-totp",
        blockOrder: 0,
        blockType: "secret",
        label: "2FA",
        content: "Kod={{totp:GitHub}}",
        isLocked: false,
        isChecked: null,
        updatedAt: 99,
      },
    ],
  };

  const clips = [
    {
      id: "clip-img-1",
      contentType: "image",
      preview: "PNG 120x80",
      charCount: 0,
      byteSize: 2048,
      sourceApp: "mspaint.exe",
      sourceTitle: "Ekran Görüntüsü",
      sensitivity: "normal",
      isPinned: false,
      useCount: 0,
      createdAt: 10000,
      lastUsedAt: 10000,
      imageWidth: 120,
      imageHeight: 80,
      hasThumbnail: true,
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
      id: "clip-txt-1",
      contentType: "text",
      preview: "Merhaba Dünya",
      charCount: 13,
      byteSize: 13,
      sourceApp: "notepad.exe",
      sourceTitle: "Metin",
      sensitivity: "normal",
      isPinned: false,
      useCount: 0,
      createdAt: 9999,
      lastUsedAt: 9999,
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

  const makeHudSnap = () => ({
    active: Boolean(opts.hudSourceNoteId),
    paused: false,
    currentIndex: 0,
    total: opts.hudSourceNoteId ? 2 : 0,
    completedCount: 0,
    canUndoLastStep: false,
    anySensitive: false,
    sourceNoteId: opts.hudSourceNoteId ?? null,
    sourceTitle: opts.hudSourceNoteId ? "Çoklu Form Notu" : null,
    domainHint: null,
    targetHwnd: 0,
    targetProcess: opts.hudSourceNoteId ? "chrome.exe" : null,
    statusMessage: "",
    steps: opts.hudSourceNoteId
      ? [
          {
            index: 0,
            label: "Ad",
            preview: "{{girdi:Ad}}",
            isSensitive: false,
            done: false,
            skipped: false,
            active: true,
          },
          {
            index: 1,
            label: "IBAN",
            preview: "{{girdi:IBAN}}",
            isSensitive: false,
            done: false,
            skipped: false,
            active: false,
          },
        ]
      : [],
  });

  const makeStorageDiag = () => ({
    sqliteVersion: "3.46.0",
    cipherSuite: "XChaCha20-Poly1305",
    strictDefensiveWal: true,
    schemaVersion: 12,
    dbBytes: 1024 * 1024,
    blobsBytes: 1024 * 512,
    clipboardCount: clips.length,
    lockedBlocksCount: 0,
    ramPublicDocs: 1,
    ramVaultDocs: 0,
    localDekRamLocked: false,
    localDekProvider: "dpapi",
    vaultConfigured,
    vaultUnlocked,
    vaultAutoLockRemainingSecs: null,
    failedUnlockAttempts: 0,
    quickCheckOk: true,
    lastSearchUs: 10,
    config: {
      maxHistoryItems: 100,
      maxDiskMb: 256,
      vaultAutoLockMins: 15,
    },
  });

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
      case "get_storage_diagnostics":
        return makeStorageDiag();
      case "security_get_state":
        return {
          vaultConfigured,
          vaultUnlocked,
          privacyBlurActive: false,
          shieldEffectiveActive: true,
          config: { helloEnabled: false },
        };
      case "setup_vault":
        vaultConfigured = true;
        vaultUnlocked = true;
        return "PANOM-REC-8F3A-9921-ABCD";
      case "unlock_vault_recovery":
        vaultConfigured = true;
        vaultUnlocked = true;
        return true;
      case "unlock_vault":
        vaultUnlocked = true;
        return true;
      case "copy_sensitive_text_to_clipboard":
      case "storage_copy_clip_to_clipboard":
        return true;
      case "queue_start_from_note":
        if (promptRequiredLeft > 0 && !args?.templateInputs) {
          promptRequiredLeft -= 1;
          throw new Error("TEMPLATE_PROMPTS_REQUIRED:Ad|IBAN");
        }
        return makeHudSnap();
      case "queue_run_tab_chain": {
        if (promptRequiredLeft > 0 && !args?.templateInputs) {
          promptRequiredLeft -= 1;
          throw new Error("TEMPLATE_PROMPTS_REQUIRED:Ad|Parola");
        }
        const aborted = Boolean(opts.tabChainAborted);
        return {
          completedAll: !aborted,
          stepsExecuted: aborted ? 1 : 2,
          totalSteps: 2,
          abortedReason: aborted ? "UIPI target window protected" : null,
          pasteOutcome: null,
        };
      }
      case "queue_get_state":
        return makeHudSnap();
      case "set_queue_hud_prompt_focus":
      case "set_popup_search_focus":
      case "queue_resize_hud":
      case "open_window":
      case "hide_popup":
      case "system_set_ui_locale":
        return true;
      case "notes_upsert":
        return `note-imp-${calls.length}`;
      case "storage_create_note_block":
        return `blk-imp-${calls.length}`;
      case "paste_item":
        return {
          success: true,
          method: "clipboardCtrlV",
          suffix: "none",
          charCount: 20,
          latencyUs: 400,
          restoreScheduled: true,
          secretWipeSecs: null,
          message: "Yapıştırıldı",
        };
      case "get_popup_context":
        return {
          processName: "chrome.exe",
          windowTitle: "Form",
          activeDomain: "",
          searchFocusActive: false,
          isProtectedApp: false,
        };
      case "get_context_recommendations":
        return { recommendedNotes: [], recommendedClips: [] };
      case "transforms_get_quick_actions_session":
        return { active: false, text: "", detectedTypes: [] };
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
      case "totp_list_live":
      case "notes_list_trashed":
      case "snippets_list":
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

function makeMockFile(name: string, content: string, sizeOverride?: number): File {
  const file = new File([content], name, { type: "text/plain" });
  if (typeof sizeOverride === "number") {
    Object.defineProperty(file, "size", { value: sizeOverride });
  }
  return file;
}

describe("Section 7 UI & Workflow Regression Suite (FAZ-41 .. FAZ-45)", () => {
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
    vi.restoreAllMocks();
  });

  it("FAZ-41a: VaultModal auto-opens Setup when unconfigured, enforces validation & requires Recovery Key ack", async () => {
    const mock = installSection7MockTauri({ vaultConfigured: false, vaultUnlocked: false });
    dispose = render(() => <StudioApp />, host);
    await flushUi(80);

    // Open Settings -> Security -> Open Vault
    const settingsBtn = host.querySelector(
      `button[aria-label="${t("sidebar.settings")}"]`,
    ) as HTMLButtonElement;
    settingsBtn.click();
    await flushUi(30);

    const secTabBtn = Array.from(host.querySelectorAll("button.settings-tab-btn")).find((b) =>
      b.textContent?.includes(t("settings.tabSecurity")),
    ) as HTMLButtonElement;
    secTabBtn.click();
    await flushUi(25);

    const openVaultBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("settings.openVault")),
    ) as HTMLButtonElement;
    openVaultBtn.click();
    await flushUi(35);

    const dialog = host.querySelector(`dialog[aria-label="${t("modal.vaultAria")}"]`);
    expect(dialog).toBeTruthy();
    expect(dialog?.textContent).toContain(t("modal.vaultSetupTitle"));

    const pwdInput = dialog?.querySelector(
      `input[placeholder="${t("modal.vaultPlaceholder")}"]`,
    ) as HTMLInputElement;
    const confirmInput = dialog?.querySelector(
      `input[placeholder="${t("modal.vaultSetupConfirmPlaceholder")}"]`,
    ) as HTMLInputElement;
    expect(pwdInput).toBeTruthy();
    expect(confirmInput).toBeTruthy();

    // Mismatch case rejects setup_vault
    setInput(pwdInput, "secret123");
    setInput(confirmInput, "different");
    await flushUi(15);

    const submitSetupBtn = dialog?.querySelector('button[type="submit"]') as HTMLButtonElement;
    submitSetupBtn.click();
    await flushUi(25);
    expect(mock.calls.some((c) => c.cmd === "setup_vault")).toBe(false);
    expect(host.textContent).toContain(t("modal.vaultSetupMismatch"));

    // Matching >= 6 chars displays live strength feedback, verifies Settings unified button,
    // and reveals one-time recovery key with copy toast + .txt save + mandatory ack
    expect(dialog?.textContent).toContain(t("modal.vaultStrengthMedium"));
    expect(host.querySelector(`input[placeholder="${t("settings.newVaultPwd")}"]`)).toBeNull();
    setInput(confirmInput, "secret123");
    await flushUi(15);
    submitSetupBtn.click();
    await flushUi(45);

    const setupCall = mock.calls.find((c) => c.cmd === "setup_vault");
    expect(setupCall?.args?.password).toBe("secret123");

    const recKeyEl = dialog?.querySelector('[data-testid="vault-setup-recovery-key"]');
    expect(recKeyEl?.textContent?.trim()).toBe("PANOM-REC-8F3A-9921-ABCD");

    const copyRecBtn = Array.from(dialog?.querySelectorAll("button") ?? []).find((b) =>
      b.textContent?.includes(t("common.copy")),
    ) as HTMLButtonElement;
    const saveTxtBtn = Array.from(dialog?.querySelectorAll("button") ?? []).find((b) =>
      b.textContent?.includes(t("modal.vaultRecoverySaveTxt")),
    ) as HTMLButtonElement;
    expect(copyRecBtn).toBeTruthy();
    expect(saveTxtBtn).toBeTruthy();
    copyRecBtn.click();
    await flushUi(25);
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "copy_sensitive_text_to_clipboard" &&
          c.args?.text === "PANOM-REC-8F3A-9921-ABCD",
      ),
    ).toBe(true);

    const doneBtn = Array.from(dialog?.querySelectorAll("button") ?? []).find((b) =>
      b.textContent?.includes(t("modal.vaultDoneBtn")),
    ) as HTMLButtonElement;
    expect(doneBtn.disabled).toBe(true);

    const ackCheckbox = dialog?.querySelector('input[type="checkbox"]') as HTMLInputElement;
    ackCheckbox.checked = true;
    ackCheckbox.dispatchEvent(new Event("change", { bubbles: true }));
    await flushUi(20);

    expect(doneBtn.disabled).toBe(false);
    doneBtn.click();
    await flushUi(25);
    expect(host.querySelector(`dialog[aria-label="${t("modal.vaultAria")}"]`)).toBeNull();
  });

  it("FAZ-41b: VaultModal switches from Unlock to Recovery mode when configured", async () => {
    const mock = installSection7MockTauri({ vaultConfigured: true, vaultUnlocked: false });
    dispose = render(() => <StudioApp />, host);
    await flushUi(80);

    const settingsBtn = host.querySelector(
      `button[aria-label="${t("sidebar.settings")}"]`,
    ) as HTMLButtonElement;
    settingsBtn.click();
    await flushUi(25);

    const secTabBtn = Array.from(host.querySelectorAll("button.settings-tab-btn")).find((b) =>
      b.textContent?.includes(t("settings.tabSecurity")),
    ) as HTMLButtonElement;
    secTabBtn.click();
    await flushUi(25);

    const openVaultBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("settings.openVault")),
    ) as HTMLButtonElement;
    openVaultBtn.click();
    await flushUi(30);

    const dialog = host.querySelector(`dialog[aria-label="${t("modal.vaultAria")}"]`);
    expect(dialog?.textContent).toContain(t("modal.vaultTitle"));

    const forgotBtn = Array.from(dialog?.querySelectorAll("button") ?? []).find((b) =>
      b.textContent?.includes(t("modal.vaultForgotToggle")),
    ) as HTMLButtonElement;
    expect(forgotBtn).toBeTruthy();
    forgotBtn.click();
    await flushUi(25);

    const recInput = dialog?.querySelector(
      `input[placeholder="${t("modal.vaultRecoveryPlaceholder")}"]`,
    ) as HTMLInputElement;
    const newPwdInput = dialog?.querySelector(
      `input[placeholder="${t("modal.vaultNewPwdOptionalPlaceholder")}"]`,
    ) as HTMLInputElement;
    expect(recInput).toBeTruthy();
    expect(newPwdInput).toBeTruthy();

    setInput(recInput, "PANOM-REC-TEST-KEY");
    setInput(newPwdInput, "newvault99");
    await flushUi(15);

    const recSubmit = Array.from(dialog?.querySelectorAll("button") ?? []).find((b) =>
      b.textContent?.includes(t("modal.vaultRecoveryBtn")),
    ) as HTMLButtonElement;
    recSubmit.click();
    await flushUi(45);

    const recCall = mock.calls.find((c) => c.cmd === "unlock_vault_recovery");
    expect(recCall?.args).toEqual({
      recoveryKey: "PANOM-REC-TEST-KEY",
      newPassword: "newvault99",
    });
  });

  it("FAZ-42a: Studio startQueueForNote catches TEMPLATE_PROMPTS_REQUIRED and opens TemplatePromptModal", async () => {
    const mock = installSection7MockTauri({ promptOnce: true });
    dispose = render(() => <StudioApp />, host);
    await flushUi(80);

    const moreBtn = host.querySelector(
      `button[aria-label="${t("ws.moreActions")}"]`,
    ) as HTMLButtonElement;
    moreBtn.click();
    await flushUi(25);

    const queueMenuBtn = Array.from(host.querySelectorAll(".ctx-menu button.ctx-item")).find((b) =>
      b.textContent?.includes(t("ws.addToQueue")),
    ) as HTMLButtonElement;
    queueMenuBtn.click();
    await flushUi(40);

    const promptDlg = host.querySelector(`dialog[aria-label="${t("modal.tplPromptAria")}"]`);
    expect(promptDlg).toBeTruthy();

    const adInput = promptDlg?.querySelector('input[aria-label="Ad"]') as HTMLInputElement;
    const ibanInput = promptDlg?.querySelector('input[aria-label="IBAN"]') as HTMLInputElement;
    setInput(adInput, "Ahmet Yılmaz");
    setInput(ibanInput, "TR330006100519786457841326");
    await flushUi(15);

    const submitBtn = promptDlg?.querySelector('button[type="submit"]') as HTMLButtonElement;
    submitBtn.click();
    await flushUi(45);

    const qCalls = mock.calls.filter((c) => c.cmd === "queue_start_from_note");
    expect(qCalls.length).toBe(2);
    expect(qCalls[1]?.args).toMatchObject({
      noteId: "note-a",
      templateInputs: {
        Ad: "Ahmet Yılmaz",
        IBAN: "TR330006100519786457841326",
      },
    });
  });

  it("FAZ-42b: QueueHud gates Tab Chain on sourceNoteId, bridges prompt focus, and localizes idle text", async () => {
    // First: null sourceNoteId hides Tab Zinciri button even in EN locale
    setLanguagePreference("en");
    installSection7MockTauri({ hudSourceNoteId: null });
    dispose = render(() => <QueueHud />, host);
    await flushUi(70);

    expect(host.textContent).toContain(t("hud.noActiveQueue"));
    const hiddenTabBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("hud.tabChainBtn")),
    );
    expect(hiddenTabBtn).toBeUndefined();

    dispose();
    dispose = undefined;
    host.innerHTML = "";

    // Second: active queue with sourceNoteId shows Tab Chain button & prompt focus bridge
    setLanguagePreference("tr");
    const mock = installSection7MockTauri({ hudSourceNoteId: "note-a", promptOnce: true });
    dispose = render(() => <QueueHud />, host);
    await flushUi(70);

    const tabChainBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("hud.tabChainBtn")),
    ) as HTMLButtonElement;
    expect(tabChainBtn).toBeTruthy();
    // Select 180ms step delay & verify sensitive field masking + vault lock prompt memory wipe
    const delaySelect = host.querySelector(
      `select[aria-label="${t("hud.tabDelayAria")}"]`,
    ) as HTMLSelectElement;
    expect(delaySelect).toBeTruthy();
    delaySelect.value = "180";
    delaySelect.dispatchEvent(new Event("change", { bubbles: true }));
    await flushUi(15);

    tabChainBtn.click();
    await flushUi(45);

    expect(
      mock.calls.some((c) => c.cmd === "set_queue_hud_prompt_focus" && c.args?.enabled === true),
    ).toBe(true);

    const adInput = host.querySelector('input[aria-label="Ad"]') as HTMLInputElement;
    const parolaInput = host.querySelector('input[aria-label="Parola"]') as HTMLInputElement;
    expect(adInput).toBeTruthy();
    expect(adInput.type).toBe("text");
    expect(parolaInput).toBeTruthy();
    expect(parolaInput.type).toBe("password");

    setInput(adInput, "Mehmet");
    setInput(parolaInput, "Sifre123!");
    await flushUi(15);

    const hudFormSubmit = host.querySelector(
      'form.tpl-prompt-card button[type="submit"]',
    ) as HTMLButtonElement;
    hudFormSubmit.click();
    await flushUi(50);

    expect(
      mock.calls.some((c) => c.cmd === "set_queue_hud_prompt_focus" && c.args?.enabled === false),
    ).toBe(true);
    const chainCalls = mock.calls.filter((c) => c.cmd === "queue_run_tab_chain");
    expect(chainCalls.length).toBe(2);
    expect(chainCalls[1]?.args).toMatchObject({
      noteId: "note-a",
      delayMs: 180,
      templateInputs: { Ad: "Mehmet", Parola: "Sifre123!" },
    });
    expect(prefillTemplatePromptValues(["Ad", "Parola"])).toEqual({ Ad: "Mehmet", Parola: "" });
    clearRememberedTemplatePrompts();
    expect(prefillTemplatePromptValues(["Ad"])).toEqual({ Ad: "" });
  });

  it("FAZ-43: Clipboard copy uses single storage_copy_clip_to_clipboard IPC without browser writeText race", async () => {
    const mock = installSection7MockTauri({});
    const writeTextSpy = vi.fn(async () => {});
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText: writeTextSpy },
    });

    dispose = render(() => <StudioApp />, host);
    await flushUi(80);

    const clipsNavBtn = Array.from(host.querySelectorAll("button.nav-row-btn")).find((b) =>
      b.textContent?.includes(t("sidebar.recentClips")),
    ) as HTMLButtonElement;
    clipsNavBtn.click();
    await flushUi(45);

    const copyBtns = Array.from(host.querySelectorAll("button")).filter(
      (b) => b.textContent?.trim() === t("common.copy"),
    ) as HTMLButtonElement[];
    expect(copyBtns.length).toBeGreaterThanOrEqual(2);

    // Click Copy on first (image) clip and second (text) clip
    copyBtns[0].click();
    await flushUi(35);
    copyBtns[1].click();
    await flushUi(35);

    const copyCalls = mock.calls.filter((c) => c.cmd === "storage_copy_clip_to_clipboard");
    expect(copyCalls.map((c) => c.args?.id)).toEqual(["clip-img-1", "clip-txt-1"]);
    expect(writeTextSpy).not.toHaveBeenCalled();

    // Non-sensitive note copy IPC still routes through Rust internal_seq path + JSON prompt delimiter
    await copySensitiveTextToClipboard("plain note text", false);
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "copy_sensitive_text_to_clipboard" &&
          c.args?.text === "plain note text" &&
          c.args?.sensitive === false,
      ),
    ).toBe(true);
    expect(
      parseTemplatePromptsRequiredError('TEMPLATE_PROMPTS_REQUIRED_JSON:["Ad | Soyad","PIN"]'),
    ).toEqual(["Ad | Soyad", "PIN"]);
  });

  it("FAZ-44: Sidebar Tüm Notlar supports multi-file drop, file picker button, size/type guards", async () => {
    const mock = installSection7MockTauri({});
    dispose = render(() => <StudioApp />, host);
    await flushUi(80);

    const allNotesBtn = Array.from(host.querySelectorAll("button.nav-row-btn")).find((b) =>
      b.textContent?.includes(t("sidebar.allNotes")),
    ) as HTMLButtonElement;
    expect(allNotesBtn).toBeTruthy();

    // Unsupported extension (.pdf) is rejected cleanly
    const badExtEv = new Event("drop", { bubbles: true, cancelable: true }) as Event & {
      dataTransfer: { files: File[]; getData: () => string };
    };
    Object.defineProperty(badExtEv, "dataTransfer", {
      value: {
        files: [makeMockFile("contract.pdf", "binary")],
        getData: () => "",
      },
    });
    allNotesBtn.dispatchEvent(badExtEv);
    await flushUi(30);
    expect(mock.calls.some((c) => c.cmd === "notes_upsert")).toBe(false);
    expect(host.textContent).toContain(t("sidebar.unsupportedDropFile", { file: "contract.pdf" }));

    // Oversize file (> 512 KB) is rejected cleanly
    const hugeEv = new Event("drop", { bubbles: true, cancelable: true }) as Event & {
      dataTransfer: { files: File[]; getData: () => string };
    };
    Object.defineProperty(hugeEv, "dataTransfer", {
      value: {
        files: [makeMockFile("huge.txt", "abc", 600 * 1024)],
        getData: () => "",
      },
    });
    allNotesBtn.dispatchEvent(hugeEv);
    await flushUi(30);
    expect(mock.calls.some((c) => c.cmd === "notes_upsert")).toBe(false);
    expect(host.textContent).toContain(t("sidebar.dropFileTooLarge", { file: "huge.txt" }));

    // Multi-file valid drop (.md + .ts) imports into default folder fld-1 via clickable file input too
    const validEv = new Event("drop", { bubbles: true, cancelable: true }) as Event & {
      dataTransfer: { files: File[]; getData: () => string };
    };
    Object.defineProperty(validEv, "dataTransfer", {
      value: {
        files: [
          makeMockFile("readme.md", "# Başlık\nMerhaba"),
          makeMockFile("util.ts", "export const x = 1;"),
        ],
        getData: () => "",
      },
    });
    allNotesBtn.dispatchEvent(validEv);
    await flushUi(60);

    const upsertCalls = mock.calls.filter((c) => c.cmd === "notes_upsert");
    expect(upsertCalls.length).toBe(2);
    expect((upsertCalls[0]?.args?.input as Record<string, unknown>)?.folderId).toBe("fld-1");
    expect((upsertCalls[1]?.args?.input as Record<string, unknown>)?.folderId).toBe("fld-1");

    // Touch / keyboard accessible file picker input button imports into default folder
    const importBtn = host.querySelector(
      `button[aria-label="${t("sidebar.importFileBtn")}"]`,
    ) as HTMLButtonElement;
    expect(importBtn).toBeTruthy();
    const fileInput = host.querySelector('input[type="file"]') as HTMLInputElement;
    expect(fileInput).toBeTruthy();
    Object.defineProperty(fileInput, "files", {
      configurable: true,
      value: [makeMockFile("picked.json", '{"ok":true}')],
    });
    fileInput.dispatchEvent(new Event("change", { bubbles: true }));
    await flushUi(50);

    const upsAfterPick = mock.calls.filter((c) => c.cmd === "notes_upsert").length;
    expect(upsAfterPick).toBe(3);

    // Binary NUL-byte spoofed .txt & empty whitespace files are rejected, and >5 batch warns cleanly
    const guardEv = new Event("drop", { bubbles: true, cancelable: true }) as Event & {
      dataTransfer: { files: File[]; getData: () => string };
    };
    Object.defineProperty(guardEv, "dataTransfer", {
      value: {
        files: [
          makeMockFile("spoof.txt", "MZ\u0000ELF"),
          makeMockFile("empty.md", "   \n "),
          makeMockFile("a.txt", "1"),
          makeMockFile("b.txt", "2"),
          makeMockFile("c.txt", "3"),
          makeMockFile("overflow.txt", "6th file"),
        ],
        getData: () => "",
      },
    });
    allNotesBtn.dispatchEvent(guardEv);
    await flushUi(70);

    expect(host.textContent).toContain(t("sidebar.dropTooManyFiles", { max: 5 }));
    expect(host.textContent).toContain(t("sidebar.dropEmptyFile", { file: "empty.md" }));
    expect(host.textContent).toContain(t("sidebar.unsupportedDropFile", { file: "spoof.txt" }));
    // Only a.txt, b.txt, c.txt from the 5-file slice are imported (+3 = 6 total)
    expect(mock.calls.filter((c) => c.cmd === "notes_upsert").length).toBe(6);
  });

  it("FAZ-45: MiniPopup multi-block note renders Tab'la Doldur & Alt Alta Yapıştır with prompt focus bridge", async () => {
    const mock = installSection7MockTauri({ promptOnce: 2, tabChainAborted: true });
    dispose = render(() => <MiniPopup />, host);
    await flushUi(80);

    // Switch to Genel folder category so Çoklu Form Notu appears, then click it to open details
    const genelTab = Array.from(host.querySelectorAll("button.cat-chip")).find((b) =>
      b.textContent?.includes("Genel"),
    ) as HTMLButtonElement;
    expect(genelTab).toBeTruthy();
    genelTab.click();
    await flushUi(30);

    const noteCardBtn = Array.from(host.querySelectorAll("button.p-item-main")).find((b) =>
      b.textContent?.includes("Çoklu Form Notu"),
    ) as HTMLButtonElement;
    expect(noteCardBtn).toBeTruthy();
    noteCardBtn.click();
    await flushUi(35);

    const actionsWrap = host.querySelector(".p-note-detail-actions");
    expect(actionsWrap).toBeTruthy();

    const tabFillBtn = Array.from(actionsWrap?.querySelectorAll("button") ?? []).find((b) =>
      b.textContent?.includes(t("popup.tabFillBtn")),
    ) as HTMLButtonElement;
    const pasteAllBtn = Array.from(actionsWrap?.querySelectorAll("button") ?? []).find((b) =>
      b.textContent?.includes(t("popup.pasteAllBtn")),
    ) as HTMLButtonElement;
    expect(tabFillBtn).toBeTruthy();
    expect(pasteAllBtn).toBeTruthy();

    // Trigger Tab'la Doldur -> prompt required -> sets focus -> submits -> partial outcome keeps popup open
    tabFillBtn.click();
    await flushUi(45);

    expect(
      mock.calls.some((c) => c.cmd === "set_popup_search_focus" && c.args?.enabled === true),
    ).toBe(true);

    const adInput = host.querySelector('input[aria-label="Ad"]') as HTMLInputElement;
    const parolaInput = host.querySelector('input[aria-label="Parola"]') as HTMLInputElement;
    setInput(adInput, "Zeynep");
    setInput(parolaInput, "Gizli!");
    await flushUi(15);

    const submitBtn = host.querySelector(
      'form.tpl-prompt-card button[type="submit"]',
    ) as HTMLButtonElement;
    submitBtn.click();
    await flushUi(55);

    expect(
      mock.calls.some((c) => c.cmd === "set_popup_search_focus" && c.args?.enabled === false),
    ).toBe(true);
    const tabCalls = mock.calls.filter((c) => c.cmd === "queue_run_tab_chain");
    expect(tabCalls.length).toBe(2);
    expect(tabCalls[1]?.args).toMatchObject({
      noteId: "note-a",
      templateInputs: { Ad: "Zeynep", Parola: "Gizli!" },
    });
    // Aborted Tab Chain must keep popup open (hide_popup NOT called yet) & display partial message
    expect(mock.calls.some((c) => c.cmd === "hide_popup")).toBe(false);
    expect(host.textContent).toContain("UIPI target window protected");

    // Clicking Alt Alta Yapıştır pastes newline-joined blocks
    pasteAllBtn.click();
    await flushUi(45);
    const pasteCall = mock.calls.find((c) => c.cmd === "paste_item");
    expect(pasteCall).toBeTruthy();
    expect(
      (pasteCall?.args?.input as Record<string, unknown> | undefined)?.text ??
        pasteCall?.args?.text,
    ).toBe("{{girdi:Ad}}\n{{girdi:IBAN}}");

    // Pressing Escape while popupPrompt is open closes ONLY popupPrompt (keeps open note & popup intact)
    tabFillBtn.click();
    await flushUi(45);
    expect(host.querySelector("form.tpl-prompt-card")).toBeTruthy();
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await flushUi(25);
    expect(host.querySelector("form.tpl-prompt-card")).toBeNull();
    expect(host.querySelector(".p-note-detail-actions")).toBeTruthy();

    // Clicking TOTP note in MiniPopup under Tauri keeps raw {{totp:GitHub}} for Rust backend (never "000000")
    const backBtn = Array.from(host.querySelectorAll(".p-note-detail-actions button")).find((b) =>
      b.textContent?.includes(t("popup.backBtn")),
    ) as HTMLButtonElement;
    backBtn.click();
    await flushUi(25);
    const totpNoteBtn = Array.from(host.querySelectorAll("button.p-item-main")).find((b) =>
      b.textContent?.includes("TOTP Notu"),
    ) as HTMLButtonElement;
    expect(totpNoteBtn).toBeTruthy();
    totpNoteBtn.click();
    await flushUi(35);

    const totpPasteCall = mock.calls
      .filter((c) => c.cmd === "paste_item")
      .slice()
      .pop();
    expect((totpPasteCall?.args?.input as Record<string, unknown> | undefined)?.text).toBe(
      "Kod={{totp:GitHub}}",
    );
  });
});
