import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setLanguagePreference } from "../lib/i18n";
import {
  clearThumbnailCache,
  getCachedClipThumbnail,
  getThumbnailCacheSize,
  loadClipThumbnail,
  normalizeThumbnailDataUrl,
} from "../lib/thumbnailCache";
import { MiniPopup } from "../popup/MiniPopup";
import { ClipboardView } from "./ClipboardView";
import { SettingsDialog } from "./SettingsDialog";
import { Sidebar } from "./Sidebar";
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

interface Section2MockOpts {
  pendingStudioNoteId?: string | null;
  privacyBlurActive?: boolean;
  queueActive?: boolean;
  monitorPaused?: boolean;
  clipLocked?: boolean;
  failCommands?: Set<string>;
}

function installSection2MockTauri(opts: Section2MockOpts = {}) {
  const calls: Array<{ cmd: string; args: Record<string, unknown> | undefined }> = [];
  let pendingNoteId = opts.pendingStudioNoteId ?? null;
  let queueActive = opts.queueActive ?? false;
  let monitorPaused = opts.monitorPaused ?? false;
  const failSet = opts.failCommands ?? new Set<string>();
  let savedAppearance = {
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
  };

  const mockNotes = [
    {
      id: "note-1",
      folderId: "cat-1",
      title: "Garanti Hesap",
      category: "cat-1",
      preview: "TR33 0006 1005 1978 6457 8413 26",
      isLocked: false,
      isPinned: false,
      targetDomains: [],
      tags: [],
      useCount: 1,
      updatedAt: 1_700_000_000_000,
    },
    {
      id: "note-2",
      folderId: "cat-2",
      title: "Banka Formu",
      category: "cat-2",
      preview: "Alan 1",
      isLocked: false,
      isPinned: false,
      targetDomains: [],
      tags: [],
      useCount: 2,
      updatedAt: 1_700_000_000_100,
    },
  ];

  const blocksByNote: Record<string, Array<Record<string, unknown>>> = {
    "note-1": [
      {
        id: "blk-1",
        noteId: "note-1",
        blockType: "text",
        label: "IBAN",
        content: "TR33 0006 1005 1978 6457 8413 26",
        isLocked: false,
        sortOrder: 0,
      },
    ],
    "note-2": [
      {
        id: "blk-2a",
        noteId: "note-2",
        blockType: "text",
        label: "Hesap No",
        content: "12345678",
        isLocked: false,
        sortOrder: 0,
      },
      {
        id: "blk-2b",
        noteId: "note-2",
        blockType: "text",
        label: "Şube",
        content: "Kadıköy",
        isLocked: false,
        sortOrder: 1,
      },
    ],
  };

  const mockClips = [
    {
      id: "clip-img-1",
      contentType: "image",
      preview: "[Görsel 640×180]",
      charCount: 0,
      byteSize: 2048,
      sourceApp: "SnippingTool.exe",
      sourceTitle: "Ekran Alıntısı",
      sensitivity: "normal",
      isPinned: false,
      useCount: 0,
      createdAt: 1_700_000_000_000,
      lastUsedAt: 1_700_000_000_000,
      imageWidth: 640,
      imageHeight: 180,
      hasThumbnail: true,
      expiresAt: null,
      localOnly: false,
      hasOcrText: false,
      ocrPreview: null,
      ocrIsSecret: false,
      ocrEntities: [],
      isLocked: opts.clipLocked ?? false,
    },
  ];

  (window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
    invoke: vi.fn(async (cmd: string, args?: Record<string, unknown>) => {
      calls.push({ cmd, args });
      switch (cmd) {
        case "storage_list_folders":
          return [
            { id: "cat-1", name: "İş", sortOrder: 0, isLocked: false, createdAt: 1 },
            { id: "cat-2", name: "Banka", sortOrder: 1, isLocked: false, createdAt: 2 },
          ];
        case "notes_list_all":
          return mockNotes;
        case "storage_read_note_blocks":
          return blocksByNote[String(args?.noteId ?? "")] ?? [];
        case "storage_list_clips_filtered":
          return mockClips;
        case "storage_get_clip_thumbnail": {
          const id = String(args?.id ?? "");
          if (id === "clip-img-1") return "iVBORw0KGgoAAAANSUhEUgAAAAEAAAAB";
          return `data:image/png;base64,thumb-${id}`;
        }
        case "notes_list_trashed":
        case "snippets_list":
        case "storage_list_backups":
        case "templates_list":
          return [];
        case "get_storage_diagnostics":
          return {
            vaultConfigured: true,
            vaultUnlocked: true,
            noteCount: 2,
            clipCount: 1,
            folderCount: 2,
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
            paused: monitorPaused,
            pauseRemainingSecs: monitorPaused ? 300 : null,
            capturedCount: 1,
            duplicateSkipped: 0,
            ignoredProcessSkipped: 0,
            incognitoSkipped: 0,
            oversizeSkipped: 0,
            secretWipedCount: 0,
            lastCaptureApp: "SnippingTool.exe",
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
        case "pause_clipboard_monitor": {
          monitorPaused = true;
          const mins = Number(args?.durationMins ?? 5);
          return {
            active: true,
            paused: true,
            pauseRemainingSecs: mins > 0 ? mins * 60 : null,
            capturedCount: 1,
            duplicateSkipped: 0,
            ignoredProcessSkipped: 0,
            incognitoSkipped: 0,
            oversizeSkipped: 0,
            secretWipedCount: 0,
            lastCaptureApp: null,
            lastSensitivity: null,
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
        }
        case "resume_clipboard_monitor":
          monitorPaused = false;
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
            lastSensitivity: null,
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
            active: queueActive,
            paused: false,
            currentIndex: 0,
            total: queueActive ? 2 : 0,
            statusMessage: "",
            anySensitive: false,
            steps: [],
          };
        case "queue_start_from_note":
          queueActive = true;
          return {
            active: true,
            paused: false,
            currentIndex: 0,
            total: 2,
            statusMessage: "ready",
            anySensitive: false,
            steps: [],
          };
        case "notes_toggle_pin":
        case "open_window":
        case "hide_popup":
        case "sticky_session_start":
        case "system_open_note_in_studio":
          return true;
        case "system_take_pending_studio_tab":
          return null;
        case "system_take_pending_studio_note": {
          const val = pendingNoteId;
          pendingNoteId = null;
          return val;
        }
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
            vaultUnlocked: true,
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
            profiles: [],
            appRules: [],
            recentApps: [],
            activeProfileId: null,
            appearance: savedAppearance,
            autostartOsEnabled: true,
            inputPaused: false,
          };
        case "system_update_appearance":
          if (failSet.has(cmd)) throw new Error("Simulated appearance failure");
          savedAppearance = {
            ...savedAppearance,
            ...((args?.cfg as Record<string, unknown>) ?? {}),
          };
          return savedAppearance;
        case "get_popup_context":
          return {
            appName: "chrome.exe",
            appDisplayName: "Google Chrome",
            windowTitle: "Bank",
            searchFocusActive: false,
          };
        case "get_context_recommendations":
          return {
            suggestedNoteId: null,
            suggestedTitle: null,
            rankedNoteIds: [],
          };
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

describe("Section 2 E2E Workflows (FAZ-07 .. FAZ-10)", () => {
  let host: HTMLDivElement;
  let dispose: (() => void) | undefined;

  beforeEach(() => {
    eventListeners.clear();
    clearThumbnailCache();
    localStorage.clear();
    setLanguagePreference("tr");
    document.documentElement.dataset.backdrop = "";
    document.documentElement.style.removeProperty("--glass-opacity");
    host = document.createElement("div");
    document.body.appendChild(host);
  });

  afterEach(() => {
    dispose?.();
    dispose = undefined;
    host.remove();
    clearThumbnailCache();
    delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  });

  it("FAZ-07: thumbnailCache normalizes URLs, dedupes concurrent loads, and caps LRU at 60", async () => {
    const { calls } = installSection2MockTauri();

    expect(normalizeThumbnailDataUrl(null)).toBeNull();
    expect(normalizeThumbnailDataUrl("   ")).toBeNull();
    expect(normalizeThumbnailDataUrl("data:image/webp;base64,ABC")).toBe(
      "data:image/webp;base64,ABC",
    );
    expect(normalizeThumbnailDataUrl("RAWBASE64")).toBe("data:image/png;base64,RAWBASE64");

    const [a, b] = await Promise.all([
      loadClipThumbnail("clip-img-1"),
      loadClipThumbnail("clip-img-1"),
    ]);
    expect(a).toBe("data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAAB");
    expect(b).toBe(a);
    const thumbCalls = calls.filter((c) => c.cmd === "storage_get_clip_thumbnail");
    expect(thumbCalls).toHaveLength(1);

    for (let i = 0; i < 65; i++) {
      await loadClipThumbnail(`bulk-${i}`);
    }
    expect(getThumbnailCacheSize()).toBe(60);
    expect(getCachedClipThumbnail("clip-img-1")).toBeNull();
    expect(getCachedClipThumbnail("bulk-64")).toBe("data:image/png;base64,thumb-bulk-64");
  });

  it("FAZ-07: ClipboardView & MiniPopup render real thumbnails and apply blur when privacyBlur is active", async () => {
    installSection2MockTauri({ privacyBlurActive: true });

    let navToClipboard: (() => void) | undefined;
    function Harness() {
      const s = useStudio();
      navToClipboard = () => s.setSection("clipboard");
      return <ClipboardView />;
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
    navToClipboard?.();
    await flushMicrotasks();

    const studioImg = host.querySelector("img.clip-thumb-studio") as HTMLImageElement | null;
    expect(studioImg).not.toBeNull();
    expect(studioImg?.src).toContain("data:image/png;base64,");
    expect(studioImg?.classList.contains("is-blurred")).toBe(true);

    dispose();
    const miniHost = document.createElement("div");
    document.body.appendChild(miniHost);
    dispose = render(() => <MiniPopup />, miniHost);
    await flushMicrotasks();

    emitMockEvent("panom://privacy-blur-changed", true);
    await flushMicrotasks();

    const panoTopBtn = miniHost.querySelector(
      '[data-testid="popup-pano-btn"]',
    ) as HTMLButtonElement;
    expect(panoTopBtn).not.toBeNull();
    panoTopBtn.click();
    await flushMicrotasks();

    const miniImg = miniHost.querySelector("img.clip-thumb-mini") as HTMLImageElement | null;
    expect(miniImg).not.toBeNull();
    expect(miniImg?.classList.contains("is-blurred")).toBe(true);

    // Click right-side expand button on clip to verify expanded thumbnail renders too (no hover!)
    const expandClipBtn = miniHost.querySelector(
      'button[aria-label="Genişlet"]',
    ) as HTMLButtonElement | null;
    expect(expandClipBtn).not.toBeNull();
    expandClipBtn?.click();
    await flushMicrotasks();
    const expandedImg = miniHost.querySelector(
      "img.clip-thumb-expanded",
    ) as HTMLImageElement | null;
    expect(expandedImg).not.toBeNull();
    expect(expandedImg?.classList.contains("is-blurred")).toBe(true);

    dispose();
    clearThumbnailCache();
    expect(getThumbnailCacheSize()).toBe(0);
    miniHost.remove();
  });

  it("FAZ-08: MiniPopup note context menu & detail header Queue button trigger HUD and Studio cold/warm selection", async () => {
    const { calls } = installSection2MockTauri({ pendingStudioNoteId: "note-2" });

    dispose = render(() => <MiniPopup />, host);
    await flushMicrotasks();

    const catBtns = Array.from(host.querySelectorAll("button.cat-chip"));
    const bankCat = catBtns.find((el) => el.textContent?.includes("Banka")) as HTMLButtonElement;
    expect(bankCat).toBeTruthy();
    bankCat.click();
    await flushMicrotasks();

    const noteMainBtn = host.querySelector(".p-note-card button.p-item-main") as HTMLButtonElement;
    expect(noteMainBtn).toBeTruthy();
    noteMainBtn.dispatchEvent(
      new MouseEvent("contextmenu", { bubbles: true, clientX: 80, clientY: 120 }),
    );
    await flushMicrotasks();

    const ctxItems = Array.from(
      host.querySelectorAll(".ctx-menu .ctx-item"),
    ) as HTMLButtonElement[];
    const labels = ctxItems.map((b) => b.textContent?.trim() ?? "");
    expect(labels.some((l) => l.includes("Aç"))).toBe(true);
    expect(labels.some((l) => l.includes("Tümünü Yapıştır"))).toBe(true);
    expect(labels.some((l) => l.includes("Kuyruğa Ekle"))).toBe(true);
    expect(labels.some((l) => l.includes("Sabitle"))).toBe(true);
    expect(labels.some((l) => l.includes("Stüdyo'da Düzenle"))).toBe(true);

    const queueCtxBtn = ctxItems.find((b) => b.textContent?.includes("Kuyruğa Ekle"));
    queueCtxBtn?.click();
    await flushMicrotasks();

    expect(
      calls.some((c) => c.cmd === "queue_start_from_note" && c.args?.noteId === "note-2"),
    ).toBe(true);
    expect(calls.some((c) => c.cmd === "open_window" && c.args?.kind === "queue_hud")).toBe(true);
    expect(calls.some((c) => c.cmd === "hide_popup")).toBe(true);

    // Also test opening multi-field note and using detail header "Kuyruğa Al" button
    noteMainBtn.click();
    await flushMicrotasks();
    const detailQueueBtn = Array.from(host.querySelectorAll(".p-note-detail-actions button")).find(
      (b) => b.textContent?.includes("Kuyruğa Al"),
    ) as HTMLButtonElement | undefined;
    expect(detailQueueBtn).toBeTruthy();

    // Right-click -> Edit in Studio
    const backBtn = Array.from(host.querySelectorAll(".p-note-detail-actions button")).find((b) =>
      b.textContent?.includes("Geri"),
    ) as HTMLButtonElement | undefined;
    backBtn?.click();
    await flushMicrotasks();

    const noteMainBtn2 = host.querySelector(".p-note-card button.p-item-main") as HTMLButtonElement;
    noteMainBtn2.dispatchEvent(
      new MouseEvent("contextmenu", { bubbles: true, clientX: 60, clientY: 90 }),
    );
    await flushMicrotasks();
    const editStudioBtn = Array.from(host.querySelectorAll(".ctx-menu .ctx-item")).find((b) =>
      b.textContent?.includes("Stüdyo'da Düzenle"),
    ) as HTMLButtonElement | undefined;
    editStudioBtn?.click();
    await flushMicrotasks();

    expect(
      calls.some((c) => c.cmd === "system_open_note_in_studio" && c.args?.noteId === "note-2"),
    ).toBe(true);

    // Mount Studio and verify cold-start pending note selection + warm event selection
    dispose();
    const studioHost = document.createElement("div");
    document.body.appendChild(studioHost);
    let selectedId: (() => string | null) | undefined;
    function StudioProbe() {
      const s = useStudio();
      selectedId = s.selectedNoteId;
      return <div />;
    }
    dispose = render(
      () => (
        <StudioProvider>
          <StudioProbe />
        </StudioProvider>
      ),
      studioHost,
    );
    await flushMicrotasks();

    expect(selectedId?.()).toBe("note-2");
    emitMockEvent("panom://studio-select-note", "note-1");
    await flushMicrotasks();
    expect(selectedId?.()).toBe("note-1");
    studioHost.remove();
  });

  it("FAZ-09: ClipboardView monitor pause/resume and Sidebar quick Queue HUD button sync live", async () => {
    const { calls } = installSection2MockTauri();

    dispose = render(
      () => (
        <StudioProvider>
          <div style={{ display: "flex" }}>
            <Sidebar />
            <ClipboardView />
          </div>
        </StudioProvider>
      ),
      host,
    );
    await flushMicrotasks();

    expect(host.textContent).toContain("Kayıt Aktif");
    expect(host.querySelector("button.sidebar-queue-btn")).toBeNull();

    const pauseBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes("5 dk Duraklat"),
    ) as HTMLButtonElement | undefined;
    expect(pauseBtn).toBeTruthy();
    pauseBtn?.click();
    await flushMicrotasks();

    expect(
      calls.some((c) => c.cmd === "pause_clipboard_monitor" && c.args?.durationMins === 5),
    ).toBe(true);
    expect(host.textContent).toContain("Duraklatıldı");

    const resumeBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes("Devam Et"),
    ) as HTMLButtonElement | undefined;
    expect(resumeBtn).toBeTruthy();
    resumeBtn?.click();
    await flushMicrotasks();

    expect(calls.some((c) => c.cmd === "resume_clipboard_monitor")).toBe(true);
    expect(host.textContent).toContain("Kayıt Aktif");

    emitMockEvent("panom://queue-updated", {
      active: true,
      paused: false,
      currentIndex: 0,
      total: 2,
      statusMessage: "",
      anySensitive: false,
      steps: [],
    });
    await flushMicrotasks();

    const hudBtn = host.querySelector("button.sidebar-queue-btn") as HTMLButtonElement | null;
    expect(hudBtn).not.toBeNull();
    hudBtn?.click();
    await flushMicrotasks();
    expect(calls.some((c) => c.cmd === "open_window" && c.args?.kind === "queue_hud")).toBe(true);
  });

  it("FAZ-10: SettingsDialog exposes backdrop, opacity slider (--glass-opacity), and trayDoubleClick", async () => {
    const { calls } = installSection2MockTauri();

    let openGeneralSettings: (() => void) | undefined;
    function Harness() {
      const s = useStudio();
      openGeneralSettings = () => {
        s.setSettingsTab("general");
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
    openGeneralSettings?.();
    await flushMicrotasks();

    const backdropSel = host.querySelector(
      'select[aria-label="Pencere efekti"]',
    ) as HTMLSelectElement | null;
    expect(backdropSel).not.toBeNull();
    if (backdropSel) {
      backdropSel.value = "acrylic";
      backdropSel.dispatchEvent(new Event("change", { bubbles: true }));
    }
    await flushMicrotasks();

    const opacitySlider = host.querySelector(
      'input[type="range"][aria-label="Saydamlık yüzdesi"]',
    ) as HTMLInputElement | null;
    expect(opacitySlider).not.toBeNull();
    if (opacitySlider) {
      opacitySlider.value = "0.78";
      opacitySlider.dispatchEvent(new Event("input", { bubbles: true }));
      opacitySlider.dispatchEvent(new Event("change", { bubbles: true }));
    }
    await flushMicrotasks();

    const traySel = host.querySelector(
      'select[aria-label="Tepsi çift tık eylemi"]',
    ) as HTMLSelectElement | null;
    expect(traySel).not.toBeNull();
    if (traySel) {
      traySel.value = "hud";
      traySel.dispatchEvent(new Event("change", { bubbles: true }));
    }
    await flushMicrotasks();

    expect(document.documentElement.dataset.backdrop).toBe("acrylic");
    expect(document.documentElement.style.getPropertyValue("--glass-opacity")).toBe("0.78");
    const appearCalls = calls.filter((c) => c.cmd === "system_update_appearance");
    const lastCfg = appearCalls[appearCalls.length - 1]?.args?.cfg as
      | Record<string, unknown>
      | undefined;
    expect(lastCfg?.backdrop).toBe("acrylic");
    expect(lastCfg?.opacity).toBe(0.78);
    expect(lastCfg?.trayDoubleClick).toBe("hud");
  });

  it("FAZ-07/08/10 Edge Cases: locked clip skips thumb IPC, search note open/back preserves query, and failed appearance rolls back", async () => {
    const { calls } = installSection2MockTauri({
      clipLocked: true,
      failCommands: new Set(["system_update_appearance"]),
    });

    dispose = render(() => <MiniPopup />, host);
    await flushMicrotasks();

    // Locked clip should not fire storage_get_clip_thumbnail IPC calls
    expect(calls.some((c) => c.cmd === "storage_get_clip_thumbnail")).toBe(false);
    expect(host.querySelector("img.clip-thumb")).toBeNull();

    // Search for "Banka", right-click search result note -> "Aç / Alanları Gör"
    const searchInput = host.querySelector(".search-box input") as HTMLInputElement;
    expect(searchInput).toBeTruthy();
    searchInput.value = "Banka";
    searchInput.dispatchEvent(new Event("input", { bubbles: true }));
    await flushMicrotasks();

    const searchNoteBtn = host.querySelector("button.p-item-main") as HTMLButtonElement | null;
    expect(searchNoteBtn).not.toBeNull();
    searchNoteBtn?.dispatchEvent(
      new MouseEvent("contextmenu", { bubbles: true, clientX: 50, clientY: 80 }),
    );
    await flushMicrotasks();

    const openDetailsBtn = Array.from(host.querySelectorAll(".ctx-menu .ctx-item")).find((b) =>
      b.textContent?.includes("Aç"),
    ) as HTMLButtonElement | undefined;
    expect(openDetailsBtn).toBeTruthy();
    openDetailsBtn?.click();
    await flushMicrotasks();

    // Note detail blocks & Queue button appear even while searchQuery === "Banka"
    expect(host.textContent).toContain("Hesap No");
    expect(host.textContent).toContain("Kadıköy");
    expect(
      Array.from(host.querySelectorAll(".p-note-detail-actions button")).some((b) =>
        b.textContent?.includes("Kuyruğa Al"),
      ),
    ).toBe(true);

    // Clicking Geri restores the active search results list
    const backBtn = Array.from(host.querySelectorAll(".p-note-detail-actions button")).find((b) =>
      b.textContent?.includes("Geri"),
    ) as HTMLButtonElement;
    backBtn.click();
    await flushMicrotasks();
    expect(host.textContent).toContain("Banka Formu");

    // Failed appearance update rolls back backdrop & opacity
    dispose();
    const sHost = document.createElement("div");
    document.body.appendChild(sHost);
    let openSettings: (() => void) | undefined;
    function SettingsHarness() {
      const s = useStudio();
      openSettings = () => {
        s.setSettingsTab("general");
        s.setSettingsOpen(true);
      };
      return <SettingsDialog />;
    }
    dispose = render(
      () => (
        <StudioProvider>
          <SettingsHarness />
        </StudioProvider>
      ),
      sHost,
    );
    await flushMicrotasks();
    openSettings?.();
    await flushMicrotasks();

    const backdropSel = sHost.querySelector(
      'select[aria-label="Pencere efekti"]',
    ) as HTMLSelectElement;
    backdropSel.value = "flat";
    backdropSel.dispatchEvent(new Event("change", { bubbles: true }));
    await flushMicrotasks();

    expect(document.documentElement.dataset.backdrop).toBe("mica");
    expect(document.documentElement.style.getPropertyValue("--glass-opacity")).toBe("0.92");

    // Drag opacity slider (live preview), then fail on commit -> must roll back to 0.92 / 92%
    const opSlider = sHost.querySelector(
      'input[type="range"][aria-label="Saydamlık yüzdesi"]',
    ) as HTMLInputElement;
    opSlider.value = "0.70";
    opSlider.dispatchEvent(new Event("input", { bubbles: true }));
    expect(document.documentElement.style.getPropertyValue("--glass-opacity")).toBe("0.7");
    expect(sHost.textContent).toContain("70%");

    opSlider.dispatchEvent(new Event("change", { bubbles: true }));
    await flushMicrotasks();
    expect(document.documentElement.style.getPropertyValue("--glass-opacity")).toBe("0.92");
    expect(sHost.textContent).toContain("92%");
    sHost.remove();
  });
});
