import { render } from "solid-js/web";
import { afterEach, describe, expect, it, vi } from "vitest";
import { QueueHud } from "../hud/QueueHud";
import { t } from "../lib/i18n";
import { evaluateSmartUtility } from "../lib/panomEngines";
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

function installSection11MockTauri(opts?: {
  queueSteps?: number;
  queueNoteId?: string | null;
  monitorExpireMins?: number | null;
}) {
  const calls: Array<{ cmd: string; args: Record<string, unknown> | undefined }> = [];

  const monCfg: Record<string, unknown> = {
    enabled: true,
    debounceMs: 50,
    captureImages: true,
    captureFiles: true,
    maxTextKb: 2048,
    maxImageMb: 25,
    secretGuardPolicy: "maskedAutoWipe",
    secretWipeSecs: 30,
    ignoreIncognitoBrowsers: true,
    ignoredProcesses: ["keepass.exe"],
    sensitiveAutoExpireMins: opts?.monitorExpireMins ?? null,
  };

  const ocrCfg: Record<string, unknown> = {
    enabled: true,
    preferredLanguage: "tr-TR",
    autoInvertDark: true,
    upscaleSmallRegions: true,
    defaultMode: "paragraph",
    snipAutoPaste: true,
    autoOcrBackground: true,
  };

  let queueState = {
    active: (opts?.queueSteps ?? 0) > 0,
    paused: false,
    currentIndex: 0,
    total: opts?.queueSteps ?? 0,
    completedCount: 0,
    canUndoLastStep: false,
    anySensitive: false,
    sourceNoteId: opts?.queueNoteId ?? null,
    sourceTitle: "Pano Kuyruğu",
    domainHint: null,
    targetHwnd: 444,
    targetProcess: "notepad.exe",
    lockTargetWindow: false,
    statusMessage: "Hazır",
    steps: Array.from({ length: opts?.queueSteps ?? 0 }, (_, idx) => ({
      index: idx,
      blockId: null,
      label: `Öğe ${idx + 1}`,
      maskedPreview: `deger-${idx + 1}`,
      isSensitive: false,
      status: "pending",
      flowHint: idx + 1 < (opts?.queueSteps ?? 0) ? "Tab" : "Son",
    })),
  };

  const clips = [
    {
      id: "clip-tbl",
      contentType: "text",
      preview: "Ad\tTutar",
      charCount: 16,
      byteSize: 16,
      sourceApp: "chrome.exe",
      sourceTitle: "Tablo",
      sourceDomain: "example.com",
      sensitivity: "normal",
      isPinned: false,
      useCount: 1,
      createdAt: 200,
      lastUsedAt: 200,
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
      needsUnlock: false,
      isContentTruncated: false,
      secretKind: null,
      tableTsv: "Ad\tTutar\nAli\t100",
      tableMarkdown: "| Ad | Tutar |\n| --- | --- |\n| Ali | 100 |",
    },
    {
      id: "clip-json",
      contentType: "json",
      preview: '{"a":1}',
      charCount: 7,
      byteSize: 7,
      sourceApp: "code.exe",
      sourceTitle: "JSON",
      sourceDomain: null,
      sensitivity: "normal",
      isPinned: false,
      useCount: 1,
      createdAt: 100,
      lastUsedAt: 100,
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
      needsUnlock: false,
      isContentTruncated: false,
      secretKind: null,
    },
  ];

  (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {
    invoke: vi.fn(async (cmd: string, args?: Record<string, unknown>) => {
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
          return [
            {
              id: "n-drag-1",
              folderId: "fld-1",
              title: "Birinci Not",
              category: "fld-1",
              isLocked: false,
              isPinned: false,
              tags: [],
              targetDomains: [],
              updatedAt: 20,
              blockCount: 1,
            },
            {
              id: "n-drag-2",
              folderId: "fld-1",
              title: "İkinci Not",
              category: "fld-1",
              isLocked: false,
              isPinned: false,
              tags: [],
              targetDomains: [],
              updatedAt: 10,
              blockCount: 1,
            },
          ];
        case "storage_read_note_blocks":
          return [
            {
              id: `blk-${String(args?.noteId ?? "1")}`,
              noteId: String(args?.noteId ?? "n-drag-1"),
              blockOrder: 0,
              blockType: "text",
              isLocked: false,
              label: "İçerik",
              content: "Örnek",
            },
          ];
        case "notes_reorder":
          return null;
        case "storage_list_clips_filtered":
          return clips;
        case "storage_get_clip_content":
          return '{"a":1}';
        case "get_storage_diagnostics":
          return {
            clipboardCount: clips.length,
            vaultConfigured: true,
            vaultUnlocked: true,
            config: {
              maxHistoryItems: 500,
              maxDiskMb: 512,
              vaultAutoLockMins: 15,
              unpinnedRetentionDays: null,
            },
          };
        case "get_popup_context":
          return {
            processName: "notepad.exe",
            windowTitle: "Adsız",
            searchFocusActive: false,
            isProtectedApp: false,
            targetDecision: { processName: "notepad.exe", windowTitle: "Adsız", targetHwnd: 444 },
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
            },
            profiles: [{ id: "all", name: "Tümü", icon: "layers", isBuiltin: true, autoApps: [] }],
            activeProfileId: "all",
            autostartOsEnabled: false,
            appRules: [],
            recentApps: [],
          };
        case "get_clipboard_monitor_telemetry":
          return { paused: false, config: monCfg };
        case "update_clipboard_monitor_config":
          Object.assign(monCfg, (args?.config as Record<string, unknown>) ?? {});
          return { paused: false, config: monCfg };
        case "get_ocr_telemetry":
          return { active: true, queueDepth: 0, processedCount: 1, snipCount: 0, config: ocrCfg };
        case "update_ocr_config":
          Object.assign(ocrCfg, (args?.config as Record<string, unknown>) ?? {});
          return { active: true, queueDepth: 0, processedCount: 1, snipCount: 0, config: ocrCfg };
        case "ocr_list_languages":
          return [{ tag: "tr-TR", displayName: "Türkçe" }];
        case "transforms_get_state":
        case "snippets_get_state":
        case "sync_get_state":
        case "detection_get_state":
        case "get_input_telemetry":
        case "paste_get_telemetry":
          return {
            enabled: true,
            hotkeyQueueNextRegistered: true,
            config: {
              shortcutPresets: [],
              quickActionsEnabled: true,
              smartSuggestions: true,
              spellCheck: false,
            },
          };
        case "trigger_ocr_snip":
          return { captured: true, textChars: 14 };
        case "trigger_color_picker":
          return { cancelled: false, hex: "#2563EB", rgb: "rgb(37, 99, 235)", savedClipId: "c1" };
        case "transforms_apply":
          return { text: '{\n  "a": 1\n}', latencyUs: 50, truncated: false };
        case "notes_upsert":
          return "note-new-1";
        case "storage_create_note_block":
          return "blk-new-1";
        case "paste_item":
          return {
            success: true,
            method: "clipboardCtrlV",
            suffix: "none",
            charCount: 12,
            latencyUs: 50,
            restoreScheduled: true,
            secretWipeSecs: null,
            snapshotTruncated: false,
            uipiManualCopy: false,
            targetProcess: "notepad.exe",
            message: "Yapıştırıldı",
          };
        case "queue_start_from_clips":
        case "queue_get_state":
          return queueState;
        case "queue_set_target_lock":
          queueState = { ...queueState, lockTargetWindow: Boolean(args?.locked) };
          return queueState;
        case "queue_run_active_tab_chain":
          return {
            completedAll: true,
            stepsExecuted: 2,
            totalSteps: 2,
            abortedReason: null,
            pasteOutcome: {
              success: true,
              method: "clipboardCtrlV",
              suffix: "tab",
              charCount: 10,
              latencyUs: 60,
              restoreScheduled: true,
              secretWipeSecs: null,
              snapshotTruncated: false,
              uipiManualCopy: false,
              targetProcess: "notepad.exe",
              message: "Tamam",
            },
          };
        case "totp_list_live":
        case "notes_list_trashed":
        case "snippets_list":
        case "templates_list":
        case "storage_list_backups":
          return [];
        case "transforms_get_quick_actions_session":
          return { active: false };
        case "open_window":
        case "hide_popup":
        case "set_popup_search_focus":
        case "queue_resize_hud":
        case "set_queue_hud_prompt_focus":
          return true;
        default:
          return null;
      }
    }),
  };

  return { calls };
}

async function flushUi(ms = 35) {
  await Promise.resolve();
  await new Promise((r) => setTimeout(r, ms));
  await Promise.resolve();
}

describe("Section 11 Verification (FAZ-66 .. FAZ-70)", () => {
  const host = document.createElement("div");
  let dispose: (() => void) | undefined;

  afterEach(() => {
    dispose?.();
    dispose = undefined;
    host.innerHTML = "";
    host.remove();
    eventListeners.clear();
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    vi.restoreAllMocks();
  });

  it("FAZ-67: evaluateSmartUtility computes uuid, epoch dates, HEX<->RGB & units locally", () => {
    expect(evaluateSmartUtility("uuid")?.label).toBe("UUID");
    expect(evaluateSmartUtility("uuid")?.value.length).toBeGreaterThanOrEqual(32);
    expect(evaluateSmartUtility("#2563EB")).toEqual({ label: "RGB", value: "rgb(37, 99, 235)" });
    expect(evaluateSmartUtility("rgb(37, 99, 235)")).toEqual({ label: "HEX", value: "#2563EB" });
    expect(evaluateSmartUtility("100km")).toEqual({ label: "mi", value: "62.1371 mi" });
    expect(evaluateSmartUtility("30 c")).toEqual({ label: "°F", value: "86 °F" });
    expect(evaluateSmartUtility("2gb")?.value).toBe("2048 MB");
    expect(evaluateSmartUtility("100 mb")?.value).toBe("0.0977 GB");
    expect(evaluateSmartUtility("100 mb to kb")?.value).toBe("102400 KB");
    expect(evaluateSmartUtility("rgba(37, 99, 235, 0.5)")).toEqual({
      label: "HEX",
      value: "#2563EB",
    });
    expect(evaluateSmartUtility("epoch 1700000000")?.label).toBe("Epoch");
  });

  it("Ana Pano button, note drag-and-drop reorder handle & Quick Note input focus work in MiniPopup", async () => {
    document.body.appendChild(host);
    const mock = installSection11MockTauri();
    dispose = render(() => <MiniPopup />, host);
    await flushUi(50);

    // 1. Main Studio (Ana Pano) button sits right beside Pano and opens manager
    const mainBtn = host.querySelector(
      '[data-testid="popup-main-studio-btn"]',
    ) as HTMLButtonElement;
    expect(mainBtn).toBeTruthy();
    expect(mainBtn.textContent?.trim()).toBe(t("popup.mainStudioBtn"));
    mainBtn.click();
    await flushUi(25);
    expect(mock.calls.some((c) => c.cmd === "open_window" && c.args?.kind === "manager")).toBe(
      true,
    );

    // 2. Quick Note typing ("1" & Backspace) must NOT hijack slots or close popup
    const toggleQn = host.querySelector(
      '[data-testid="popup-quick-note-toggle"]',
    ) as HTMLButtonElement;
    toggleQn.click();
    await flushUi(20);
    const qnTitleInput = host.querySelector(
      `input[placeholder="${t("popup.quickNoteTitlePh")}"]`,
    ) as HTMLInputElement;
    expect(qnTitleInput).toBeTruthy();
    qnTitleInput.focus();
    const pasteCountBefore = mock.calls.filter((c) => c.cmd === "paste_item").length;
    qnTitleInput.dispatchEvent(new KeyboardEvent("keydown", { key: "1", bubbles: true }));
    qnTitleInput.dispatchEvent(new KeyboardEvent("keydown", { key: "Backspace", bubbles: true }));
    await flushUi(15);
    expect(mock.calls.filter((c) => c.cmd === "paste_item").length).toBe(pasteCountBefore);
    expect(host.querySelector('[data-testid="popup-quick-note-save"]')).toBeTruthy();

    // 3. Silky pointer-drag reorder swaps notes live across midpoints and sends notes_reorder
    const grips = Array.from(
      host.querySelectorAll('[data-testid="popup-note-drag-handle"]'),
    ) as HTMLButtonElement[];
    const noteCards = Array.from(host.querySelectorAll(".p-note-card")) as HTMLElement[];
    expect(grips.length).toBe(2);
    expect(noteCards.length).toBe(2);

    const mockRect = (top: number, height = 40): DOMRect =>
      ({
        top,
        bottom: top + height,
        height,
        left: 0,
        right: 300,
        width: 300,
        x: 0,
        y: top,
        toJSON() {},
      }) as DOMRect;

    noteCards[0].getBoundingClientRect = () => mockRect(100);
    noteCards[1].getBoundingClientRect = () => mockRect(148);

    const downEv = new Event("pointerdown", { bubbles: true, cancelable: true });
    Object.defineProperty(downEv, "button", { value: 0 });
    Object.defineProperty(downEv, "pointerType", { value: "mouse" });
    Object.defineProperty(downEv, "pointerId", { value: 1 });
    Object.defineProperty(downEv, "clientY", { value: 165 });
    grips[1].dispatchEvent(downEv);

    const moveEv = new Event("pointermove", { bubbles: true, cancelable: true });
    Object.defineProperty(moveEv, "clientY", { value: 108 });
    window.dispatchEvent(moveEv);

    window.dispatchEvent(new Event("pointerup", { bubbles: true }));
    await flushUi(35);

    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "notes_reorder" &&
          JSON.stringify(c.args?.orderedIds) === JSON.stringify(["n-drag-2", "n-drag-1"]),
      ),
    ).toBe(true);
  });

  it("FAZ-67 + FAZ-68 + FAZ-69 (MiniPopup): slash actions, smart result paste, inline quick note, TSV/MD table, Rust context transform & bulk queue", async () => {
    document.body.appendChild(host);
    const mock = installSection11MockTauri();
    dispose = render(() => <MiniPopup />, host);
    await flushUi(50);

    // 1. Smart utility result in search input ("100km") + click pastes 62.1371 mi
    const searchInput = host.querySelector(".search-box input") as HTMLInputElement;
    searchInput.value = "100km";
    searchInput.dispatchEvent(new Event("input", { bubbles: true }));
    await flushUi(20);
    const smartBtn = Array.from(host.querySelectorAll("button.p-note-btn")).find((b) =>
      b.textContent?.includes("62.1371 mi"),
    ) as HTMLButtonElement;
    expect(smartBtn).toBeTruthy();
    smartBtn.click();
    await flushUi(25);
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "paste_item" &&
          (c.args?.input as Record<string, unknown> | undefined)?.text === "62.1371 mi",
      ),
    ).toBe(true);

    // 2. Slash action chips (/ocr & /renk) & inline quick note (/not)
    searchInput.value = "/";
    searchInput.dispatchEvent(new Event("input", { bubbles: true }));
    await flushUi(20);
    const ocrSlash = Array.from(host.querySelectorAll(".slash-chip")).find((b) =>
      b.textContent?.includes("/ocr"),
    ) as HTMLButtonElement;
    expect(ocrSlash).toBeTruthy();
    ocrSlash.click();
    await flushUi(25);
    expect(mock.calls.some((c) => c.cmd === "trigger_ocr_snip")).toBe(true);

    searchInput.value = "/";
    searchInput.dispatchEvent(new Event("input", { bubbles: true }));
    await flushUi(20);
    const colorSlash = Array.from(host.querySelectorAll(".slash-chip")).find((b) =>
      b.textContent?.includes("/renk"),
    ) as HTMLButtonElement;
    expect(colorSlash).toBeTruthy();
    colorSlash.click();
    await flushUi(25);
    expect(mock.calls.some((c) => c.cmd === "trigger_color_picker")).toBe(true);

    // Inline quick note
    const qToggle = host.querySelector(
      '[data-testid="popup-quick-note-toggle"]',
    ) as HTMLButtonElement;
    qToggle.click();
    await flushUi(20);
    const qnTitleInput = host.querySelector(
      `[data-testid="popup-quick-note-drawer"] input[placeholder="${t("popup.quickNoteTitlePh")}"]`,
    ) as HTMLInputElement;
    qnTitleInput.value = "Yeni Hızlı Başlık";
    qnTitleInput.dispatchEvent(new Event("input", { bubbles: true }));
    const qnBodyTextarea = host.querySelector(
      '[data-testid="popup-quick-note-drawer"] textarea',
    ) as HTMLTextAreaElement;
    qnBodyTextarea.value = "Hızlı Not İçeriği";
    qnBodyTextarea.dispatchEvent(new Event("input", { bubbles: true }));
    await flushUi(15);
    (host.querySelector('[data-testid="popup-quick-note-save"]') as HTMLButtonElement).click();
    await flushUi(30);
    expect(mock.calls.some((c) => c.cmd === "notes_upsert")).toBe(true);
    expect(mock.calls.some((c) => c.cmd === "storage_create_note_block")).toBe(true);

    // 3. Switch to Pano -> verify TSV/MD table buttons & Rust context transform + Kuyruğa Al
    const panoTopBtn = host.querySelector('[data-testid="popup-pano-btn"]') as HTMLButtonElement;
    panoTopBtn.click();
    await flushUi(30);

    const tsvBtn = Array.from(host.querySelectorAll("button.p-clip-action-btn")).find(
      (b) => b.textContent?.trim() === t("popup.pasteTsvBtn"),
    ) as HTMLButtonElement;
    expect(tsvBtn).toBeTruthy();
    tsvBtn.click();
    await flushUi(25);
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "paste_item" &&
          (c.args?.input as Record<string, unknown> | undefined)?.text === "Ad\tTutar\nAli\t100",
      ),
    ).toBe(true);

    // Right-click second clip (JSON) & invoke Rust transforms_apply("json_pretty")
    const clipMains = Array.from(host.querySelectorAll(".p-item-main")) as HTMLButtonElement[];
    clipMains[1].dispatchEvent(
      new MouseEvent("contextmenu", { bubbles: true, clientX: 60, clientY: 120 }),
    );
    await flushUi(20);
    const jsonBtn = Array.from(host.querySelectorAll(".ctx-menu .ctx-item")).find(
      (b) => b.textContent?.trim() === t("popup.txJsonPretty"),
    ) as HTMLButtonElement;
    expect(jsonBtn).toBeTruthy();
    jsonBtn.click();
    await flushUi(30);
    expect(
      mock.calls.some((c) => c.cmd === "transforms_apply" && c.args?.transformId === "json_pretty"),
    ).toBe(true);

    // Bulk select -> Kuyruğa Al
    const bulkBtn = Array.from(host.querySelectorAll(".pano-toolbar button")).find((b) =>
      b.textContent?.includes(t("popup.bulkSelect")),
    ) as HTMLButtonElement;
    bulkBtn.click();
    await flushUi(15);
    (host.querySelectorAll(".p-item-main")[0] as HTMLButtonElement).click();
    (host.querySelectorAll(".p-item-main")[1] as HTMLButtonElement).click();
    await flushUi(15);
    (host.querySelector('[data-testid="popup-bulk-queue-btn"]') as HTMLButtonElement).click();
    await flushUi(35);
    expect(mock.calls.some((c) => c.cmd === "queue_start_from_clips")).toBe(true);
  });

  it("FAZ-68 (QueueHud): locks target window & runs active Tab chain on clip queue", async () => {
    document.body.appendChild(host);
    const mock = installSection11MockTauri({ queueSteps: 2, queueNoteId: null });
    dispose = render(() => <QueueHud />, host);
    await flushUi(45);

    const lockBtn = host.querySelector(
      '[data-testid="hud-lock-window-toggle"]',
    ) as HTMLButtonElement;
    expect(lockBtn).toBeTruthy();
    lockBtn.click();
    await flushUi(25);
    expect(
      mock.calls.some((c) => c.cmd === "queue_set_target_lock" && c.args?.locked === true),
    ).toBe(true);

    const chainBtn = host.querySelector('[data-testid="hud-tab-chain-btn"]') as HTMLButtonElement;
    expect(chainBtn).toBeTruthy();
    chainBtn.click();
    await flushUi(35);
    expect(mock.calls.some((c) => c.cmd === "queue_run_active_tab_chain")).toBe(true);
  });

  it("FAZ-69 + FAZ-70 (Settings): configures sensitive auto-expire mins & idle background OCR toggle", async () => {
    document.body.appendChild(host);
    const mock = installSection11MockTauri({ monitorExpireMins: null });
    dispose = render(() => <StudioApp />, host);
    await flushUi(60);

    const settingsBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes(t("sidebar.settings")),
    ) as HTMLButtonElement;
    settingsBtn.click();
    await flushUi(30);

    // Tab: Security -> select 15 min sensitive auto-expire
    const clipTabBtn = Array.from(host.querySelectorAll(".settings-tab-btn")).find((b) =>
      b.textContent?.includes(t("settings.tabSecurity")),
    ) as HTMLButtonElement;
    clipTabBtn.click();
    await flushUi(30);
    const expireSel = host.querySelector(
      `select[aria-label="${t("settings.sensitiveAutoExpireLabel")}"]`,
    ) as HTMLSelectElement;
    expect(expireSel).toBeTruthy();
    expireSel.value = "15";
    expireSel.dispatchEvent(new Event("change", { bubbles: true }));
    await flushUi(30);
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "update_clipboard_monitor_config" &&
          (c.args?.config as Record<string, unknown> | undefined)?.sensitiveAutoExpireMins === 15,
      ),
    ).toBe(true);

    // Tab: Shortcuts/OCR -> toggle idle background OCR
    const advTabBtn = Array.from(host.querySelectorAll(".settings-tab-btn")).find((b) =>
      b.textContent?.includes(t("settings.tabShortcuts")),
    ) as HTMLButtonElement;
    advTabBtn.click();
    await flushUi(30);
    const ocrBgRow = Array.from(host.querySelectorAll(".setting-row")).find((r) =>
      r.textContent?.includes(t("settings.ocrAutoBgLabel")),
    );
    const ocrBgBtn = ocrBgRow?.querySelector("button") as HTMLButtonElement;
    expect(ocrBgBtn).toBeTruthy();
    ocrBgBtn.click();
    await flushUi(30);
    expect(
      mock.calls.some(
        (c) =>
          c.cmd === "update_ocr_config" &&
          (c.args?.config as Record<string, unknown> | undefined)?.autoOcrBackground === false,
      ),
    ).toBe(true);
  });
});
