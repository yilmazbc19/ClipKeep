import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  type Accessor,
  createContext,
  createEffect,
  createMemo,
  createSignal,
  type JSX,
  onCleanup,
  onMount,
  type Setter,
  useContext,
} from "solid-js";
import type { ToneKind } from "../components/icons/Icons";
import {
  clearFullClipCache,
  invalidateClipCache,
  invalidateClipIds,
  resolveFullClipContent,
} from "../lib/clipContentResolver";
import { activeLanguage, activeLanguageInfo, initI18n, t } from "../lib/i18n";
import {
  applyDocumentAppearance,
  type BackupEntry,
  type ClipboardMonitorConfig,
  type ClipboardMonitorTelemetrySnapshot,
  type CustomTemplateRecord,
  copySensitiveTextToClipboard,
  type DecryptedClipSummary,
  type FolderRecord,
  formatIpcError,
  getClipboardMonitorTelemetry,
  getInputTelemetry,
  getPasteTelemetry,
  getStorageDiagnostics,
  type HotkeyBinding,
  type InputConfig,
  isTauriRuntime,
  isVaultLockedError,
  type LongPressButtonMode,
  lockVault,
  type NoteBlockRecord,
  type NoteSummaryRecord,
  type NoteVersionRecord,
  notesCreateFromTemplate,
  notesDelete,
  notesDeleteBlock,
  notesEmptyTrash,
  notesListAll,
  notesListTrashed,
  notesListVersions,
  notesReorderBlocks,
  notesRestoreTrashed,
  notesRestoreVersion,
  notesSaveVersion,
  notesSetAllBlocksLocked,
  notesToggleBlockChecked,
  notesTogglePin,
  notesTrash,
  notesUpdateBlock,
  notesUpsert,
  type OcrSnipOutcome,
  openWindow,
  type PasteConfig,
  type PasteQueueSnapshot,
  PREVIEW_CLIPBOARD_MONITOR_TELEMETRY,
  parseTemplatePromptsRequiredError,
  pasteItemBurn,
  pasteRepeatLast,
  pauseClipboardMonitor,
  queueGetState,
  queueStartFromNote,
  resumeClipboardMonitor,
  runOcrForClip,
  type SnippetRecord,
  type StorageConfig,
  type StorageDiagnosticsSnapshot,
  type StoredOcrPayload,
  type SystemAppearanceConfig,
  securityGetState,
  snippetsDelete,
  snippetsList,
  snippetsUpsert,
  storageClearClips,
  storageCopyClipToClipboard,
  storageCreateFolder,
  storageCreateNoteBlock,
  storageCreateNoteFromClips,
  storageDeleteClip,
  storageDeleteClipsBatch,
  storageDeleteFolder,
  storageListBackups,
  storageListClipsFiltered,
  storageListFolders,
  storageReadNoteBlocks,
  storageReorderFolders,
  storageSetFolderLocked,
  storageSetNoteLocked,
  storageTogglePin,
  storageUpdateClipText,
  storageUpdateFolder,
  systemGetState,
  systemSetActiveProfile,
  systemTakePendingStudioNote,
  systemTakePendingStudioTab,
  systemUpdateAppearance,
  type TrashedNoteRecord,
  templatesDelete,
  templatesList,
  templatesSave,
  triggerOcrSnip,
  updateClipboardMonitorConfig,
  updateInputConfig,
  updatePasteConfig,
  updateStorageConfig,
  type WorkProfile,
} from "../lib/ipc";
import {
  evaluateMath,
  generateStrongPassword,
  loadCategoryVisualMeta,
  saveCategoryVisualMeta,
} from "../lib/panomEngines";
import { getFolderDescendantIds } from "../lib/smartTextHelpers";
import {
  clearRememberedTemplatePrompts,
  type PendingTemplatePromptRequest,
  prefillTemplatePromptValues,
  rememberTemplatePromptValues,
} from "../lib/templatePrompts";
import {
  applyPalette,
  applyTheme,
  type ColorPaletteId,
  resolveAppearanceTheme,
  resolveInitialTheme,
  subscribeSystemTheme,
  type ThemeMode,
} from "../lib/theme";
import { clearThumbnailCache } from "../lib/thumbnailCache";
import {
  DEFAULT_PREVIEW_CATEGORIES,
  DEFAULT_PREVIEW_CLIPS,
  DEFAULT_PREVIEW_NOTES,
  mapClipSummaryToUiClip,
  type NoteFilterKind,
  type StudioMode,
  type StudioSection,
  type UiBlock,
  type UiCategory,
  type UiClip,
  type UiNote,
} from "./types";

export type SettingsTab = "general" | "shortcuts" | "snippets" | "security" | "backup" | "sync";

export type PendingTransition =
  | { kind: "note"; noteId: string }
  | { kind: "editNote"; noteId: string }
  | { kind: "newNote" }
  | { kind: "category"; catId: string }
  | { kind: "section"; section: StudioSection };

export interface ToastItem {
  id: number;
  msg: string;
  actionLabel?: string;
  onAction?: () => void;
}

export interface StudioContextValue {
  theme: Accessor<ThemeMode>;
  toggleTheme: () => void;
  setThemeMode: (mode: ThemeMode) => void;
  setColorPalette: (palette: ColorPaletteId) => void;
  section: Accessor<StudioSection>;
  setSection: (sec: StudioSection) => void;
  studioMode: Accessor<StudioMode>;
  setStudioMode: Setter<StudioMode>;

  categories: Accessor<UiCategory[]>;
  activeCatId: Accessor<string>;
  setActiveCatId: (id: string) => void;
  catById: (id: string) => UiCategory;

  notes: Accessor<UiNote[]>;
  filteredNotes: Accessor<UiNote[]>;
  selectedNoteId: Accessor<string | null>;
  activeNote: Accessor<UiNote | undefined>;
  selectNote: (id: string) => void;
  isNoteLocked: (note: UiNote) => boolean;

  search: Accessor<string>;
  setSearch: Setter<string>;
  mathResult: Accessor<string | null>;
  noteFilter: Accessor<NoteFilterKind>;
  setNoteFilter: Setter<NoteFilterKind>;

  isDirty: Accessor<boolean>;
  pendingTransition: Accessor<PendingTransition | null>;
  setPendingTransition: Setter<PendingTransition | null>;
  discardAndSwitchPending: () => void;
  enterEditMode: (note: UiNote) => void;
  saveEditedNote: () => Promise<void>;
  cancelEditedNote: () => void;
  updateNote: (noteId: string, updater: (n: UiNote) => UiNote, skipPersist?: boolean) => void;

  createNoteRecord: (
    extra?: Partial<UiNote>,
    opts?: { skipEditFocus?: boolean },
  ) => Promise<UiNote | null>;
  createFromTemplate: (tpl: string) => Promise<void>;
  duplicateNote: (note: UiNote) => Promise<void>;
  trashSingleNote: (noteId: string) => Promise<void>;
  toggleNotePin: (noteId: string) => Promise<void>;
  toggleNoteLock: (noteId: string) => Promise<void>;
  moveNoteToFolder: (noteId: string, folderId: string) => Promise<void>;
  toggleBlockTodo: (noteId: string, blockId: string) => Promise<void>;
  addDraftBlock: (noteId: string, block?: Partial<UiBlock>) => Promise<void>;
  removeDraftBlock: (noteId: string, blockId: string) => Promise<void>;
  reorderDraftBlocks: (noteId: string, fromIdx: number, toIdx: number) => void;

  saveCategory: (input: {
    id: string | null;
    name: string;
    tone: ToneKind;
    locked: boolean;
    parentId?: string | null;
  }) => Promise<void>;
  reorderCategories: (orderedIds: string[]) => Promise<void>;
  toggleCategoryLock: (cat: UiCategory) => Promise<void>;
  deleteCategory: (
    cat: UiCategory,
    opts?: { reassignToFolderId?: string | null; sendToTrash?: boolean },
  ) => Promise<void>;
  profiles: Accessor<WorkProfile[]>;
  activeProfileId: Accessor<string>;
  switchActiveProfile: (profileId: string) => Promise<void>;

  clips: Accessor<UiClip[]>;
  canLoadMoreClips: () => boolean;
  loadMoreClips: () => Promise<void>;
  copyClip: (c: UiClip) => Promise<void>;
  updateClipText: (c: UiClip, nextContent: string) => Promise<boolean>;
  burnPasteClip: (c: UiClip) => Promise<void>;
  toggleClipPin: (c: UiClip) => Promise<void>;
  deleteSingleClip: (c: UiClip) => Promise<void>;
  deleteClipsBatch: (ids: string[]) => Promise<void>;
  clearAllClips: (includePinned: boolean) => Promise<void>;
  saveClipAsNote: (c: UiClip) => Promise<void>;
  createNoteFromClips: (ids: string[], openInEditor?: boolean) => Promise<string | null>;
  saveClipOcrAsNote: (c: UiClip, payload?: StoredOcrPayload | null) => Promise<void>;
  repeatLastNow: () => Promise<void>;
  upsertNoteSnippet: (
    trigger: string,
    expansion: string,
    opts?: { existingId?: string | null; isSecret?: boolean; overwriteExistingId?: string | null },
  ) => Promise<string | null>;
  deleteNoteSnippet: (id: string) => Promise<void>;

  trash: Accessor<TrashedNoteRecord[]>;
  restoreTrashedNote: (id: string) => Promise<void>;
  purgeTrashedNote: (id: string) => Promise<void>;
  emptyAllTrash: () => Promise<void>;

  customTemplates: Accessor<CustomTemplateRecord[]>;
  removeCustomTemplate: (id: string) => Promise<void>;
  saveCurrentAsTemplate: (name: string) => Promise<void>;

  versionsModalNote: Accessor<{
    noteId: string;
    title: string;
    versions: NoteVersionRecord[];
  } | null>;
  setVersionsModalNote: Setter<{
    noteId: string;
    title: string;
    versions: NoteVersionRecord[];
  } | null>;
  openVersionHistory: (note: UiNote) => Promise<void>;
  restoreNoteVersion: (noteId: string, versionId: string) => Promise<void>;
  diffModalPair: Accessor<{
    leftLabel: string;
    rightLabel: string;
    leftText: string;
    rightText: string;
  } | null>;
  setDiffModalPair: Setter<{
    leftLabel: string;
    rightLabel: string;
    leftText: string;
    rightText: string;
  } | null>;

  categoryModal: Accessor<{
    id: string | null;
    name: string;
    tone: ToneKind;
    locked: boolean;
    parentId?: string | null;
  } | null>;
  setCategoryModal: Setter<{
    id: string | null;
    name: string;
    tone: ToneKind;
    locked: boolean;
    parentId?: string | null;
  } | null>;

  vaultModalOpen: Accessor<boolean>;
  setVaultModalOpen: Setter<boolean>;
  pendingTemplatePrompt: Accessor<PendingTemplatePromptRequest | null>;
  setPendingTemplatePrompt: Setter<PendingTemplatePromptRequest | null>;
  saveTplModalOpen: Accessor<boolean>;
  setSaveTplModalOpen: Setter<boolean>;
  settingsOpen: Accessor<boolean>;
  setSettingsOpen: Setter<boolean>;
  settingsTab: Accessor<SettingsTab>;
  setSettingsTab: Setter<SettingsTab>;

  findOpen: Accessor<boolean>;
  setFindOpen: Setter<boolean>;
  findQuery: Accessor<string>;
  setFindQuery: Setter<string>;

  vaultConfigured: Accessor<boolean>;
  vaultUnlocked: Accessor<boolean>;
  helloEnabled: Accessor<boolean>;
  privacyBlur: Accessor<boolean>;
  captureShieldOn: Accessor<boolean>;
  setCaptureShieldOn: Setter<boolean>;

  snippets: Accessor<SnippetRecord[]>;
  backups: Accessor<BackupEntry[]>;
  monTel: Accessor<ClipboardMonitorTelemetrySnapshot | null>;
  setMonTel: Setter<ClipboardMonitorTelemetrySnapshot | null>;
  monitorPaused: Accessor<boolean>;
  pauseRemainingSecs: Accessor<number | null>;
  toggleClipboardMonitorPause: (minutes?: number) => Promise<void>;
  runScreenOcrSnip: () => Promise<void>;
  applyClipOcrState: (clipId: string, payload: StoredOcrPayload) => void;
  queueActive: Accessor<boolean>;
  holdMs: Accessor<number>;
  setHoldMs: Setter<number>;
  movePx: Accessor<number>;
  setMovePx: Setter<number>;
  blacklist: Accessor<string[]>;
  setBlacklist: Setter<string[]>;
  longPressButton: Accessor<LongPressButtonMode>;
  setLongPressButton: Setter<LongPressButtonMode>;
  hotkeyOnlyPopup: Accessor<boolean>;
  setHotkeyOnlyPopup: Setter<boolean>;
  popupHotkey: Accessor<HotkeyBinding>;
  setPopupHotkey: Setter<HotkeyBinding>;
  saveInputConfigPatch: (patch: Partial<InputConfig>, successToast?: string) => Promise<boolean>;
  hotkeyRegistered: Accessor<boolean>;
  setHotkeyRegistered: Setter<boolean>;
  quickCaptureRegistered: Accessor<boolean>;
  inputConfig: Accessor<InputConfig | null>;
  secondaryHotkeysReg: Accessor<{
    ocr: boolean;
    quickActions: boolean;
    privacyBlur: boolean;
    panicLock: boolean;
    queueNext: boolean;
    quickCapture: boolean;
    repeatLast: boolean;
  }>;
  quickActionsFeatureEnabled: Accessor<boolean>;
  hookWatchdogTelemetry: Accessor<{ reinstalls: number; avgUs: number }>;
  refreshInputTelemetry: () => Promise<void>;
  compactPane: Accessor<"list" | "detail">;
  setCompactPane: Setter<"list" | "detail">;
  compactNavOpen: Accessor<boolean>;
  setCompactNavOpen: Setter<boolean>;
  appearance: Accessor<SystemAppearanceConfig>;
  setAppearance: Setter<SystemAppearanceConfig>;
  autostartOs: Accessor<boolean>;
  setAutostartOs: Setter<boolean>;
  pasteConfig: Accessor<PasteConfig>;
  setPasteConfig: Setter<PasteConfig>;
  storageDiag: Accessor<StorageDiagnosticsSnapshot | null>;
  storageConfig: Accessor<StorageConfig>;
  storageMaxItems: () => number;
  monConfig: () => ClipboardMonitorConfig;
  saveStorageConfigPatch: (
    patch: Partial<StorageConfig>,
    successToast?: string,
  ) => Promise<boolean>;
  saveMonitorConfigPatch: (
    patch: Partial<ClipboardMonitorConfig>,
    successToast?: string,
  ) => Promise<boolean>;
  savePasteConfigPatch: (patch: Partial<PasteConfig>, successToast?: string) => Promise<boolean>;

  toasts: Accessor<ToastItem[]>;
  toast: (msg: string, opts?: { actionLabel: string; onAction: () => void }) => void;
  dismissToast: (id: number) => void;
  copyText: (text: string, sensitive?: boolean) => Promise<boolean>;
  copyEntireNote: (note: UiNote) => Promise<void>;
  startQueueForNote: (note: UiNote, templateInputs?: Record<string, string>) => Promise<void>;
  openMiniPopup: () => void;
  hydrateFromBackend: () => Promise<void>;
  toggleVaultState: () => Promise<void>;

  registerSearchRef: (el: HTMLInputElement | undefined) => void;
  registerTitleRef: (el: HTMLInputElement | undefined) => void;
  registerFindRef: (el: HTMLInputElement | undefined) => void;
}

const StudioContext = createContext<StudioContextValue>();

const CATEGORY_TONE_POOL: ToneKind[] = ["blue", "green", "indigo", "orange", "purple", "teal"];

export function StudioProvider(props: { children: JSX.Element }) {
  const inTauri = isTauriRuntime();

  const [theme, setTheme] = createSignal<ThemeMode>(resolveInitialTheme());
  const [section, setSection] = createSignal<StudioSection>("notes");
  const [studioMode, setStudioMode] = createSignal<StudioMode>("view");

  const [categories, setCategories] = createSignal<UiCategory[]>(
    inTauri ? [] : DEFAULT_PREVIEW_CATEGORIES,
  );
  const [activeCatId, setActiveCatId] = createSignal<string>("all");
  const [notes, setNotes] = createSignal<UiNote[]>(inTauri ? [] : DEFAULT_PREVIEW_NOTES);
  const [selectedNoteId, setSelectedNoteId] = createSignal<string | null>(
    inTauri ? null : DEFAULT_PREVIEW_NOTES[0].id,
  );

  const [search, setSearch] = createSignal("");
  const [noteFilter, setNoteFilter] = createSignal<NoteFilterKind>("all");
  const [isDirty, setIsDirty] = createSignal(false);
  const [editSnapshot, setEditSnapshot] = createSignal<UiNote | null>(null);
  const [pendingTransition, setPendingTransition] = createSignal<PendingTransition | null>(null);

  const [clips, setClips] = createSignal<UiClip[]>(inTauri ? [] : DEFAULT_PREVIEW_CLIPS);
  const [trash, setTrash] = createSignal<TrashedNoteRecord[]>([]);
  const [customTemplates, setCustomTemplates] = createSignal<CustomTemplateRecord[]>([]);

  const [versionsModalNote, setVersionsModalNote] = createSignal<{
    noteId: string;
    title: string;
    versions: NoteVersionRecord[];
  } | null>(null);
  const [diffModalPair, setDiffModalPair] = createSignal<{
    leftLabel: string;
    rightLabel: string;
    leftText: string;
    rightText: string;
  } | null>(null);
  const [categoryModal, setCategoryModal] = createSignal<{
    id: string | null;
    name: string;
    tone: ToneKind;
    locked: boolean;
    parentId?: string | null;
  } | null>(null);
  const [vaultModalOpen, setVaultModalOpen] = createSignal(false);
  const [pendingTemplatePrompt, setPendingTemplatePrompt] =
    createSignal<PendingTemplatePromptRequest | null>(null);
  const [saveTplModalOpen, setSaveTplModalOpen] = createSignal(false);
  const [settingsOpen, setSettingsOpen] = createSignal(false);
  const [settingsTab, setSettingsTab] = createSignal<SettingsTab>("general");

  const [findOpen, setFindOpen] = createSignal(false);
  const [findQuery, setFindQuery] = createSignal("");

  const [vaultConfigured, setVaultConfigured] = createSignal(false);
  const [vaultUnlocked, setVaultUnlocked] = createSignal(false);
  const [helloEnabled, setHelloEnabled] = createSignal(false);
  const [privacyBlur, setPrivacyBlur] = createSignal(false);
  const [captureShieldOn, setCaptureShieldOn] = createSignal(true);

  const [snippets, setSnippets] = createSignal<SnippetRecord[]>([]);
  const [backups, setBackups] = createSignal<BackupEntry[]>([]);
  const [storageDiag, setStorageDiag] = createSignal<StorageDiagnosticsSnapshot | null>(null);
  const [storageConfig, setStorageConfig] = createSignal<StorageConfig>({
    maxHistoryItems: 100,
    maxDiskMb: 256,
    vaultAutoLockMins: 15,
  });
  const storageMaxItems = () => Math.max(10, storageConfig().maxHistoryItems || 100);
  const [monTel, setMonTel] = createSignal<ClipboardMonitorTelemetrySnapshot | null>(null);
  const monConfig = (): ClipboardMonitorConfig =>
    monTel()?.config ?? PREVIEW_CLIPBOARD_MONITOR_TELEMETRY.config;
  const [pauseRemainingSecs, setPauseRemainingSecs] = createSignal<number | null>(null);
  const [queueActive, setQueueActive] = createSignal(false);
  const monitorPaused = () => Boolean(monTel()?.paused);

  createEffect(() => {
    const paused = monitorPaused();
    const rem = monTel()?.pauseRemainingSecs ?? null;
    setPauseRemainingSecs(rem);
    if (!paused || rem === null || rem <= 0) return;
    const timer = setInterval(() => {
      setPauseRemainingSecs((prev) => {
        if (prev === null || prev <= 0) return prev;
        const next = prev - 1;
        if (next === 0 && inTauri) {
          void getClipboardMonitorTelemetry()
            .then((snap) => setMonTel(snap))
            .catch(() => {});
        }
        return next;
      });
    }, 1000);
    onCleanup(() => clearInterval(timer));
  });
  const [inputConfig, setInputConfig] = createSignal<InputConfig | null>(null);
  const [holdMs, setHoldMs] = createSignal(0);
  const [movePx, setMovePx] = createSignal(5);
  const [blacklist, setBlacklist] = createSignal<string[]>([
    "valorant.exe",
    "cs2.exe",
    "keepassxc.exe",
  ]);
  const [longPressButton, setLongPressButton] = createSignal<LongPressButtonMode>("disabled");
  const [hotkeyOnlyPopup, setHotkeyOnlyPopup] = createSignal(true);
  const [popupHotkey, setPopupHotkey] = createSignal<HotkeyBinding>({
    ctrl: false,
    alt: true,
    shift: false,
    key: "V",
  });
  const [hotkeyRegistered, setHotkeyRegistered] = createSignal(true);
  const [quickCaptureRegistered, setQuickCaptureRegistered] = createSignal(true);
  const [secondaryHotkeysReg, setSecondaryHotkeysReg] = createSignal({
    ocr: true,
    quickActions: true,
    privacyBlur: true,
    panicLock: true,
    queueNext: true,
    quickCapture: true,
    repeatLast: true,
  });
  const [quickActionsFeatureEnabled, setQuickActionsFeatureEnabled] = createSignal(true);
  const [hookWatchdogTelemetry, setHookWatchdogTelemetry] = createSignal({
    reinstalls: 0,
    avgUs: 0,
  });
  const [compactPane, setCompactPane] = createSignal<"list" | "detail">("list");
  const [compactNavOpen, setCompactNavOpen] = createSignal(false);

  let lastTrackCat = activeCatId();
  createEffect(() => {
    const nextCat = activeCatId();
    if (nextCat !== lastTrackCat) {
      lastTrackCat = nextCat;
      setCompactNavOpen(false);
      if (section() === "notes") setCompactPane("list");
    }
  });
  let lastTrackSec = section();
  createEffect(() => {
    const nextSec = section();
    if (nextSec !== lastTrackSec) {
      lastTrackSec = nextSec;
      setCompactNavOpen(false);
    }
  });
  const [appearance, setAppearance] = createSignal<SystemAppearanceConfig>({
    theme: "system",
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
  });
  const [profiles, setProfiles] = createSignal<WorkProfile[]>([]);
  const [activeProfileId, setActiveProfileId] = createSignal<string>("all");
  const [autostartOs, setAutostartOs] = createSignal(true);
  const [pasteConfig, setPasteConfig] = createSignal<PasteConfig>({
    restorePreviousClipboard: true,
    restoreDelayMs: 90,
    secretClearSecs: 30,
    preferUnicodeShort: true,
    unicodeMaxChars: 120,
    maxSnapshotMb: 12,
    preferPlainText: false,
  });

  const [toasts, setToasts] = createSignal<ToastItem[]>([]);

  let toastSeq = 0;
  let suppressHydrateUntil = 0;
  let checkedDraftRecoveryOnBoot = false;
  let inputSaveQueue: Promise<boolean> = Promise.resolve(true);
  let storageSaveQueue: Promise<boolean> = Promise.resolve(true);
  let monitorSaveQueue: Promise<boolean> = Promise.resolve(true);
  let pasteSaveQueue: Promise<boolean> = Promise.resolve(true);
  let inFlightHydrate: Promise<void> | null = null;
  let hydrateQueued = false;
  let pendingQuickCaptureNoteId: string | null = null;
  let lastBackendFolders: FolderRecord[] = [];
  let lastBackendNotes: NoteSummaryRecord[] = [];
  let lastBlocksByNoteId = new Map<string, NoteBlockRecord[]>();
  let lastBackendClips: DecryptedClipSummary[] = [];
  let searchInputEl: HTMLInputElement | undefined;
  let titleInputEl: HTMLInputElement | undefined;
  let findInputEl: HTMLInputElement | undefined;
  const saveTimers = new Map<string, ReturnType<typeof setTimeout>>();

  const toastTimers = new Map<number, ReturnType<typeof setTimeout>>();
  const pendingClipDeletes = new Map<
    string,
    { timer: ReturnType<typeof setTimeout>; clip: UiClip; index: number }
  >();

  const dismissToast = (id: number) => {
    const h = toastTimers.get(id);
    if (h) {
      clearTimeout(h);
      toastTimers.delete(id);
    }
    setToasts((prev) => prev.filter((x) => x.id !== id));
  };

  const toast = (msg: string, opts?: { actionLabel: string; onAction: () => void }) => {
    const id = ++toastSeq;
    const item: ToastItem = opts
      ? { id, msg, actionLabel: opts.actionLabel, onAction: opts.onAction }
      : { id, msg };
    setToasts((prev) => {
      const actionItems = prev.filter((x) => Boolean(x.onAction && x.actionLabel));
      const passiveItems = prev.filter((x) => !(x.onAction && x.actionLabel));
      const keptActions = actionItems.slice(-3);
      const maxPassive = Math.max(0, 3 - keptActions.length);
      return [...keptActions, ...passiveItems.slice(-maxPassive), item].slice(-4);
    });
    const h = setTimeout(
      () => {
        dismissToast(id);
      },
      opts ? 4500 : 2600,
    );
    toastTimers.set(id, h);
  };

  const copyText = async (text: string, sensitive = false): Promise<boolean> => {
    if (inTauri) {
      try {
        await copySensitiveTextToClipboard(text, sensitive);
        return true;
      } catch (e) {
        toast(formatIpcError(e));
        return false;
      }
    }
    try {
      await navigator.clipboard?.writeText(text);
      return true;
    } catch (e) {
      if (sensitive) {
        toast(formatIpcError(e));
        return false;
      }
      return true;
    }
  };

  const applyAppearanceSnapshot = (cfg: SystemAppearanceConfig, syncChrome = false) => {
    setAppearance(cfg);
    applyDocumentAppearance(cfg);
    if (cfg.theme === "light" || cfg.theme === "dark") {
      if (cfg.theme !== theme()) {
        setTheme(cfg.theme);
        applyTheme(cfg.theme, true, syncChrome);
      }
    }
  };

  const setThemeMode = (mode: ThemeMode) => {
    const prevTheme = theme();
    const prevAppearance = appearance();
    setTheme(mode);
    applyTheme(mode, true, true);
    const nextAppearance: SystemAppearanceConfig = { ...prevAppearance, theme: mode };
    setAppearance(nextAppearance);
    if (inTauri) {
      void systemUpdateAppearance(nextAppearance)
        .then((saved) => setAppearance(saved))
        .catch((e) => {
          setTheme(prevTheme);
          applyTheme(prevTheme, true, true);
          setAppearance(prevAppearance);
          toast(formatIpcError(e));
        });
    }
  };

  const setColorPalette = (palette: ColorPaletteId) => {
    const prevAppearance = appearance();
    const nextAppearance: SystemAppearanceConfig = { ...prevAppearance, colorPalette: palette };
    setAppearance(nextAppearance);
    applyPalette(palette, true);
    applyDocumentAppearance(nextAppearance);
    if (inTauri) {
      void systemUpdateAppearance(nextAppearance)
        .then((saved) => {
          setAppearance(saved);
          applyDocumentAppearance(saved);
        })
        .catch((e) => {
          setAppearance(prevAppearance);
          applyDocumentAppearance(prevAppearance);
          toast(formatIpcError(e));
        });
    }
  };

  const syncInputSignalsFromConfig = (cfg: InputConfig) => {
    setInputConfig(cfg);
    setHoldMs(cfg.holdMs);
    setMovePx(cfg.toleranceDip);
    setBlacklist(cfg.blacklist ?? []);
    setHotkeyOnlyPopup(cfg.hotkeyOnlyPopup ?? true);
    if (cfg.longPressButton) setLongPressButton(cfg.longPressButton);
    if (cfg.popupHotkey) setPopupHotkey(cfg.popupHotkey);
  };

  const syncSecondaryRegFromTelemetry = (tel: {
    hotkeyOcrRegistered?: boolean;
    hotkeyQuickActionsRegistered?: boolean;
    quickActionsFeatureEnabled?: boolean;
    hotkeyPrivacyBlurRegistered?: boolean;
    hotkeyPanicLockRegistered?: boolean;
    hotkeyQueueNextRegistered?: boolean;
    hotkeyQuickCaptureRegistered?: boolean;
    hotkeyRepeatLastRegistered?: boolean;
    latency?: { hookReinstalls?: number; avgNs?: number };
    config?: InputConfig;
  }) => {
    setSecondaryHotkeysReg({
      ocr: Boolean(
        tel.hotkeyOcrRegistered ?? (inTauri ? false : (tel.config?.ocrHotkeyEnabled ?? true)),
      ),
      quickActions: Boolean(
        tel.hotkeyQuickActionsRegistered ??
          (inTauri ? false : (tel.config?.quickActionsHotkeyEnabled ?? true)),
      ),
      privacyBlur: Boolean(
        tel.hotkeyPrivacyBlurRegistered ??
          (inTauri ? false : (tel.config?.privacyBlurHotkeyEnabled ?? true)),
      ),
      panicLock: Boolean(
        tel.hotkeyPanicLockRegistered ??
          (inTauri ? false : (tel.config?.panicLockHotkeyEnabled ?? true)),
      ),
      queueNext: Boolean(
        tel.hotkeyQueueNextRegistered ??
          (inTauri ? false : (tel.config?.queueNextHotkeyEnabled ?? true)),
      ),
      quickCapture: Boolean(
        tel.hotkeyQuickCaptureRegistered ??
          (inTauri ? false : (tel.config?.quickCaptureHotkeyEnabled ?? true)),
      ),
      repeatLast: Boolean(
        tel.hotkeyRepeatLastRegistered ??
          (inTauri ? false : (tel.config?.repeatLastHotkeyEnabled ?? true)),
      ),
    });
    if (typeof tel.quickActionsFeatureEnabled === "boolean") {
      setQuickActionsFeatureEnabled(tel.quickActionsFeatureEnabled);
    }
    if (tel.latency) {
      setHookWatchdogTelemetry({
        reinstalls: tel.latency.hookReinstalls ?? 0,
        avgUs: Math.round((tel.latency.avgNs ?? 0) / 1000),
      });
    }
  };

  const DIRTY_DRAFT_PREFIX = "panom.dirtyDraft.";

  const isNoteSensitiveForDraft = (note: UiNote): boolean =>
    Boolean(
      note.isLocked ||
        catById(note.categoryId).locked ||
        note.blocks.some((b) => b.locked || b.type === "secret"),
    );

  const saveDirtyDraftToLocal = (note: UiNote) => {
    try {
      if (isNoteSensitiveForDraft(note)) {
        localStorage.removeItem(`${DIRTY_DRAFT_PREFIX}${note.id}`);
        return;
      }
      localStorage.setItem(
        `${DIRTY_DRAFT_PREFIX}${note.id}`,
        JSON.stringify({ updatedAt: Date.now(), note }),
      );
    } catch {
      // ignore storage quota errors for local draft crash backup
    }
  };

  const clearDirtyDraftFromLocal = (noteId: string | null | undefined) => {
    if (!noteId) return;
    try {
      localStorage.removeItem(`${DIRTY_DRAFT_PREFIX}${noteId}`);
    } catch {
      // ignore
    }
  };

  const clearAllDirtyDraftsFromLocal = () => {
    try {
      for (let idx = localStorage.length - 1; idx >= 0; idx -= 1) {
        const k = localStorage.key(idx);
        if (k?.startsWith(DIRTY_DRAFT_PREFIX)) {
          localStorage.removeItem(k);
        }
      }
    } catch {
      // ignore
    }
  };

  const saveStorageConfigPatch = (
    patch: Partial<StorageConfig>,
    successToast?: string,
  ): Promise<boolean> => {
    const run = storageSaveQueue.then(async (): Promise<boolean> => {
      const prevConfig = storageConfig();
      const prevMax = prevConfig.maxHistoryItems;
      const merged: StorageConfig = { ...prevConfig, ...patch };
      setStorageConfig(merged);
      try {
        if (inTauri) {
          const snap = await updateStorageConfig(merged);
          setStorageDiag(snap);
          if (snap?.config) {
            setStorageConfig(snap.config);
            if (snap.config.maxHistoryItems > prevMax) {
              await refreshClipsOnly(snap.config.maxHistoryItems);
            }
          }
        }
        if (successToast) toast(successToast);
        return true;
      } catch (e) {
        setStorageConfig(prevConfig);
        toast(formatIpcError(e));
        return false;
      }
    });
    storageSaveQueue = run.catch(() => false);
    return run;
  };

  const saveMonitorConfigPatch = (
    patch: Partial<ClipboardMonitorConfig>,
    successToast?: string,
  ): Promise<boolean> => {
    const run = monitorSaveQueue.then(async (): Promise<boolean> => {
      const prevTel = monTel();
      const prevCfg = prevTel?.config ?? PREVIEW_CLIPBOARD_MONITOR_TELEMETRY.config;
      const merged: ClipboardMonitorConfig = { ...prevCfg, ...patch };
      setMonTel((prev) =>
        prev
          ? { ...prev, config: merged }
          : { ...PREVIEW_CLIPBOARD_MONITOR_TELEMETRY, config: merged },
      );
      try {
        if (inTauri) {
          const snap = await updateClipboardMonitorConfig(merged);
          setMonTel(snap);
        }
        if (successToast) toast(successToast);
        return true;
      } catch (e) {
        if (prevTel) setMonTel(prevTel);
        else setMonTel((prev) => (prev ? { ...prev, config: prevCfg } : null));
        toast(formatIpcError(e));
        return false;
      }
    });
    monitorSaveQueue = run.catch(() => false);
    return run;
  };

  const savePasteConfigPatch = (
    patch: Partial<PasteConfig>,
    successToast?: string,
  ): Promise<boolean> => {
    const run = pasteSaveQueue.then(async (): Promise<boolean> => {
      const prevCfg = pasteConfig();
      const merged: PasteConfig = { ...prevCfg, ...patch };
      setPasteConfig(merged);
      try {
        if (inTauri) {
          const snap = await updatePasteConfig(merged);
          if (snap?.config) setPasteConfig(snap.config);
        }
        if (successToast) toast(successToast);
        return true;
      } catch (e) {
        setPasteConfig(prevCfg);
        toast(formatIpcError(e));
        return false;
      }
    });
    pasteSaveQueue = run.catch(() => false);
    return run;
  };

  const refreshInputTelemetry = async () => {
    if (!inTauri) return;
    try {
      const tel = await getInputTelemetry();
      if (tel?.config) {
        syncInputSignalsFromConfig(tel.config);
      }
      setHotkeyRegistered(Boolean(tel.hotkeyPopupRegistered ?? tel.hotkeyAltVRegistered));
      setQuickCaptureRegistered(Boolean(tel.hotkeyQuickCaptureRegistered));
      syncSecondaryRegFromTelemetry(tel);
    } catch {
      // ignore transient telemetry failure
    }
  };

  const saveInputConfigPatch = (
    patch: Partial<InputConfig>,
    successToast?: string,
  ): Promise<boolean> => {
    const run = inputSaveQueue.then(async (): Promise<boolean> => {
      const prevConfig = inputConfig();
      const prevHoldMs = holdMs();
      const prevMovePx = movePx();
      const prevBlacklist = blacklist();
      const prevLongPress = longPressButton();
      const prevHotkeyOnly = hotkeyOnlyPopup();
      const prevHotkey = popupHotkey();

      if (typeof patch.holdMs === "number") setHoldMs(patch.holdMs);
      if (typeof patch.toleranceDip === "number") setMovePx(patch.toleranceDip);
      if (typeof patch.hotkeyOnlyPopup === "boolean") setHotkeyOnlyPopup(patch.hotkeyOnlyPopup);
      if (patch.longPressButton) setLongPressButton(patch.longPressButton);
      if (patch.blacklist) setBlacklist(patch.blacklist);
      if (patch.popupHotkey) setPopupHotkey(patch.popupHotkey);

      try {
        let baseCfg = prevConfig;
        if (!baseCfg && inTauri) {
          const tel = await getInputTelemetry().catch(() => null);
          baseCfg = tel?.config ?? null;
        }
        const fallbackCfg: InputConfig = baseCfg ?? {
          holdMs: prevHoldMs,
          prefetchMs: 140,
          toleranceDip: prevMovePx,
          captureMode: "hybridRawFirst",
          middleClick: false,
          middleClickHoldMs: 0,
          altRightClick: false,
          suppressAltRightMenu: false,
          xbuttonInstant: null,
          forceHotkeyEverywhere: true,
          hotkeyOnlyPopup: prevHotkeyOnly,
          longPressButton: prevLongPress,
          popupHotkey: prevHotkey,
          blacklist: prevBlacklist,
        };
        const merged: InputConfig = { ...fallbackCfg, ...patch };
        const updated = await updateInputConfig(merged);
        syncInputSignalsFromConfig(updated.config);
        setHotkeyRegistered(Boolean(updated.hotkeyPopupRegistered ?? updated.hotkeyAltVRegistered));
        setQuickCaptureRegistered(Boolean(updated.hotkeyQuickCaptureRegistered));
        syncSecondaryRegFromTelemetry(updated);
        if (successToast) toast(successToast);
        return true;
      } catch (e) {
        if (prevConfig) {
          syncInputSignalsFromConfig(prevConfig);
        } else {
          setInputConfig(prevConfig);
          setHoldMs(prevHoldMs);
          setMovePx(prevMovePx);
          setBlacklist(prevBlacklist);
          setHotkeyOnlyPopup(prevHotkeyOnly);
          setLongPressButton(prevLongPress);
          setPopupHotkey(prevHotkey);
        }
        toast(formatIpcError(e));
        return false;
      }
    });
    inputSaveQueue = run.catch(() => false);
    return run;
  };

  const toggleTheme = () => {
    const next: ThemeMode = theme() === "dark" ? "light" : "dark";
    setThemeMode(next);
    toast(next === "dark" ? t("sidebar.themeDark") : t("sidebar.themeLight"));
  };

  const catById = (id: string): UiCategory =>
    categories().find((c) => c.id === id) ?? {
      id: "all",
      name: t("sidebar.allNotes"),
      tone: "blue",
      locked: false,
    };

  const isNoteLocked = (n: UiNote): boolean => {
    const cat = catById(n.categoryId);
    return (n.isLocked || cat.locked) && !vaultUnlocked();
  };

  const mathResult = createMemo(() => evaluateMath(search().trim()));

  const filteredNotes = createMemo(() => {
    const q = search().trim().toLowerCase();
    const cat = activeCatId();
    const flt = noteFilter();
    const allowedCats = cat !== "all" ? getFolderDescendantIds(categories(), cat) : null;

    return notes()
      .filter((n) => {
        if (allowedCats && !allowedCats.has(n.categoryId)) return false;
        if (flt === "pinned" && !n.isPinned) return false;
        if (flt === "todo" && !n.blocks.some((b) => b.type === "todo")) return false;
        if (
          flt === "secrets" &&
          !n.isLocked &&
          !n.blocks.some((b) => b.locked || b.type === "secret")
        ) {
          return false;
        }
        if (
          (flt === "acil" || flt === "musteri" || flt === "kisisel") &&
          !n.tags.some((t) => t.toLowerCase() === flt)
        ) {
          return false;
        }
        if (!q) return true;
        const locked = isNoteLocked(n);
        const hay = `${n.title} ${n.description} ${locked ? "" : n.blocks.map((b) => `${b.label} ${b.value}`).join(" ")}`;
        return hay.toLowerCase().includes(q);
      })
      .sort((a, b) => (b.isPinned ? 1 : 0) - (a.isPinned ? 1 : 0));
  });

  const activeNote = createMemo(() => {
    const id = selectedNoteId();
    const list = filteredNotes();
    if (id) {
      const exact = notes().find((n) => n.id === id);
      if (exact) return exact;
    }
    return list[0];
  });

  const persistNoteToDb = async (note: UiNote) => {
    if (!inTauri) return;
    suppressHydrateUntil = Date.now() + 1200;
    const resolvedIdByDraft = new Map<string, string>();
    try {
      await notesUpsert({
        id: note.id,
        folderId: note.categoryId,
        title: note.title || t("common.untitledNote"),
        category: note.categoryId,
        isLocked: note.isLocked,
        targetDomains: note.domains,
        tags: note.tags,
      });

      const snap = editSnapshot();
      if (snap && snap.id === note.id) {
        const keepIds = new Set(note.blocks.map((b) => b.id));
        for (const oldBlk of snap.blocks) {
          if (!oldBlk.id.startsWith("draft-blk-") && !keepIds.has(oldBlk.id)) {
            await notesDeleteBlock(oldBlk.id);
          }
        }
      }

      const finalBlocks: UiBlock[] = [];
      for (const blk of note.blocks) {
        if (blk.id.startsWith("draft-blk-")) {
          const realId = await storageCreateNoteBlock({
            noteId: note.id,
            title: note.title || t("common.untitledNote"),
            blockType: blk.type,
            label: blk.label,
            content: blk.value,
            isLocked: blk.locked,
          });
          resolvedIdByDraft.set(blk.id, realId);
          if (blk.type === "todo" && blk.checked) {
            await notesToggleBlockChecked(realId, true);
          }
          finalBlocks.push({ ...blk, id: realId });
        } else {
          await notesUpdateBlock({
            blockId: blk.id,
            blockType: blk.type,
            label: blk.label,
            content: blk.value,
            isLocked: blk.locked,
            isChecked: blk.type === "todo" ? !!blk.checked : null,
          });
          finalBlocks.push(blk);
        }
      }

      await notesReorderBlocks(
        note.id,
        finalBlocks.map((b) => b.id),
      );

      if (finalBlocks.some((b, idx) => b.id !== note.blocks[idx]?.id)) {
        setNotes((prev) => prev.map((x) => (x.id === note.id ? { ...x, blocks: finalBlocks } : x)));
      }
    } catch (e) {
      if (resolvedIdByDraft.size > 0) {
        setNotes((prev) =>
          prev.map((x) =>
            x.id === note.id
              ? {
                  ...x,
                  blocks: x.blocks.map((b) => ({
                    ...b,
                    id: resolvedIdByDraft.get(b.id) ?? b.id,
                  })),
                }
              : x,
          ),
        );
      }
      throw e;
    }
  };

  const schedulePersistNote = (note: UiNote) => {
    if (studioMode() === "edit") return;
    if (!inTauri) return;
    suppressHydrateUntil = Date.now() + 1200;
    const prev = saveTimers.get(note.id);
    if (prev) clearTimeout(prev);
    const h = setTimeout(() => {
      saveTimers.delete(note.id);
      const latest = notes().find((x) => x.id === note.id);
      if (latest) {
        void persistNoteToDb(latest).catch((e) => toast(formatIpcError(e)));
      }
    }, 300);
    saveTimers.set(note.id, h);
  };

  const updateNote = (noteId: string, updater: (n: UiNote) => UiNote, skipPersist = false) => {
    let next: UiNote | undefined;
    setNotes((prev) =>
      prev.map((n) => {
        if (n.id !== noteId) return n;
        next = updater(n);
        return next;
      }),
    );
    if (next && !skipPersist) {
      if (studioMode() === "edit" && selectedNoteId() === noteId) {
        setIsDirty(true);
        saveDirtyDraftToLocal(next);
      }
      schedulePersistNote(next);
    }
  };

  const applyPendingTransition = (tr: PendingTransition) => {
    if (tr.kind === "note") {
      setSection("notes");
      setSelectedNoteId(tr.noteId);
    } else if (tr.kind === "editNote") {
      setSection("notes");
      setSelectedNoteId(tr.noteId);
      const target = notes().find((x) => x.id === tr.noteId);
      if (target) {
        if (isNoteLocked(target)) {
          setVaultModalOpen(true);
        } else {
          setEditSnapshot(JSON.parse(JSON.stringify(target)) as UiNote);
          setIsDirty(false);
          setFindOpen(false);
          setStudioMode("edit");
        }
      }
    } else if (tr.kind === "newNote") {
      void createNoteRecord();
    } else if (tr.kind === "category") {
      setSection("notes");
      setActiveCatId(tr.catId);
    } else if (tr.kind === "section") {
      setSection(tr.section);
    }
  };

  const enterEditMode = (note: UiNote) => {
    if (studioMode() === "edit" && isDirty() && activeNote()?.id !== note.id) {
      setPendingTransition({ kind: "editNote", noteId: note.id });
      toast(t("ws.unsavedBadge"));
      return;
    }
    if (isNoteLocked(note)) {
      setVaultModalOpen(true);
      return;
    }
    setEditSnapshot(JSON.parse(JSON.stringify(note)) as UiNote);
    setIsDirty(false);
    setPendingTransition(null);
    setFindOpen(false);
    setStudioMode("edit");
  };

  const saveEditedNote = async () => {
    const n = activeNote();
    if (!n) return;
    try {
      await persistNoteToDb(n);
    } catch (e) {
      toast(formatIpcError(e));
      return;
    }
    if (inTauri) {
      await notesSaveVersion(n.id).catch(() => null);
    }
    clearDirtyDraftFromLocal(n.id);
    setIsDirty(false);
    setEditSnapshot(null);
    setStudioMode("view");
    const pending = pendingTransition();
    if (pending) {
      applyPendingTransition(pending);
      setPendingTransition(null);
    }
    toast(t("ctx.noteSaved"));
  };

  const cancelEditedNote = () => {
    const snap = editSnapshot();
    const editingId = snap?.id ?? activeNote()?.id;
    clearDirtyDraftFromLocal(editingId);
    if (snap) {
      setNotes((prev) => prev.map((x) => (x.id === snap.id ? snap : x)));
    }
    setIsDirty(false);
    setEditSnapshot(null);
    setStudioMode("view");
    const pending = pendingTransition();
    if (pending) {
      applyPendingTransition(pending);
      setPendingTransition(null);
    }
    toast(t("common.cancel"));
  };

  const discardAndSwitchPending = () => {
    cancelEditedNote();
  };

  const selectNote = (id: string) => {
    if (studioMode() === "edit" && isDirty()) {
      if (selectedNoteId() === id && section() === "notes") return;
      setPendingTransition({ kind: "note", noteId: id });
      toast(t("ws.unsavedBadge"));
      return;
    }
    setSection("notes");
    setCompactPane("detail");
    setCompactNavOpen(false);
    if (selectedNoteId() === id) {
      if (studioMode() !== "view") setStudioMode("view");
      return;
    }
    setSelectedNoteId(id);
    setStudioMode("view");
    setIsDirty(false);
    setEditSnapshot(null);
    setFindOpen(false);
  };

  const createNoteRecord = async (
    extra?: Partial<UiNote>,
    opts?: { skipEditFocus?: boolean },
  ): Promise<UiNote | null> => {
    const dirtyEditing = studioMode() === "edit" && isDirty();
    if (!extra && dirtyEditing) {
      setPendingTransition({ kind: "newNote" });
      toast(t("ws.unsavedBadge"));
      return null;
    }
    const realDefaultCat = categories().find((c) => !c.locked)?.id ?? categories()[0]?.id;
    const fallbackFolder = realDefaultCat ?? (inTauri ? "" : "genel");
    const resolvedExtraCat =
      extra?.categoryId && extra.categoryId !== "all" && extra.categoryId !== "pano"
        ? extra.categoryId
        : undefined;
    const targetCat =
      resolvedExtraCat ??
      (activeCatId() === "all" || activeCatId() === "pano" ? fallbackFolder : activeCatId());
    const draftNote: UiNote = {
      id: `note-${Date.now()}-${Math.floor(Math.random() * 1000)}`,
      categoryId: targetCat,
      title: t("ctx.newNoteTitle"),
      description: "",
      isLocked: false,
      isPinned: false,
      domains: [],
      tags: [],
      copyCount: 0,
      updatedAt: t("common.now"),
      blocks: [
        {
          id: `nb-${Date.now()}`,
          label: t("sidebar.contentBlockLabel"),
          value: "",
          type: "text",
          locked: false,
        },
      ],
      ...extra,
    };

    if (inTauri) {
      try {
        const realId = await notesUpsert({
          id: null,
          folderId: draftNote.categoryId || null,
          title: draftNote.title,
          category: draftNote.categoryId || "general",
          isLocked: draftNote.isLocked,
          targetDomains: draftNote.domains,
          tags: draftNote.tags,
        });
        draftNote.id = realId;
        const createdBlocks: UiBlock[] = [];
        for (const blk of draftNote.blocks) {
          const bid = await storageCreateNoteBlock({
            noteId: realId,
            title: draftNote.title,
            blockType: blk.type,
            label: blk.label,
            content: blk.value,
            isLocked: blk.locked,
          });
          createdBlocks.push({ ...blk, id: bid });
        }
        draftNote.blocks = createdBlocks;
        if (!draftNote.categoryId && realDefaultCat) {
          draftNote.categoryId = realDefaultCat;
        }
      } catch (e) {
        toast(formatIpcError(e));
        return null;
      }
    }

    setNotes((prev) => [draftNote, ...prev]);
    if (!dirtyEditing && !opts?.skipEditFocus) {
      setSection("notes");
      setSelectedNoteId(draftNote.id);
      setEditSnapshot(JSON.parse(JSON.stringify(draftNote)) as UiNote);
      setIsDirty(false);
      setStudioMode("edit");
      setTimeout(() => {
        titleInputEl?.focus();
        titleInputEl?.select();
      }, 25);
    }
    return draftNote;
  };

  const createFromTemplate = async (tplId: string) => {
    const custom = customTemplates().find((t) => t.id === tplId);
    if (custom) {
      if (inTauri) {
        const newId = await notesCreateFromTemplate(
          custom.id,
          activeCatId() === "all" ? null : activeCatId(),
        ).catch(() => "");
        if (newId) {
          await hydrateFromBackend();
          setSection("notes");
          setSelectedNoteId(newId);
          toast(t("ctx.tplSaved", { name: custom.name }));
          return;
        }
      }
      await createNoteRecord({
        title: custom.name,
        blocks: custom.blocks.map((b, i) => ({
          id: `ct-${Date.now()}-${i}`,
          label: b.label ?? `${t("sidebar.contentBlockLabel")} ${i + 1}`,
          value: b.content,
          type: (b.blockType as UiBlock["type"]) || "text",
          locked: Boolean(b.isLocked),
          checked: Boolean(b.isChecked),
        })),
      });
      return;
    }

    if (tplId === "bank") {
      await createNoteRecord({
        title: t("ctx.tplBankTitle"),
        blocks: [
          {
            id: `bb1-${Date.now()}`,
            label: t("ctx.tplBankRecipient"),
            value: "",
            type: "text",
            locked: false,
          },
          { id: `bb2-${Date.now()}`, label: "IBAN", value: "TR", type: "iban", locked: false },
        ],
      });
    } else if (tplId === "login") {
      await createNoteRecord({
        title: t("ctx.tplLoginTitle"),
        blocks: [
          {
            id: `lb1-${Date.now()}`,
            label: "URL",
            value: "https://",
            type: "url",
            locked: false,
          },
          {
            id: `lb2-${Date.now()}`,
            label: t("ctx.tplLoginEmail"),
            value: "",
            type: "text",
            locked: false,
          },
          {
            id: `lb3-${Date.now()}`,
            label: t("ctx.tplLoginPass"),
            value: generateStrongPassword(16),
            type: "secret",
            locked: true,
          },
        ],
      });
    } else if (tplId === "todo") {
      await createNoteRecord({
        title: t("ctx.tplTodoTitle"),
        blocks: [
          {
            id: `tb1-${Date.now()}`,
            label: t("ctx.tplTodo1"),
            value: t("ctx.tplTodo1Val"),
            type: "todo",
            checked: false,
            locked: false,
          },
        ],
      });
    } else {
      await createNoteRecord();
    }
  };

  const duplicateNote = async (note: UiNote) => {
    await createNoteRecord({
      title: `${note.title} (${t("ctx.copyPrefix")})`,
      categoryId: note.categoryId,
      isLocked: note.isLocked,
      domains: [...note.domains],
      tags: [...note.tags],
      blocks: note.blocks.map((b, i) => ({
        ...b,
        id: `dup-${Date.now()}-${i}`,
      })),
    });
    toast(t("ctx.noteDuplicated"));
  };

  const trashSingleNote = async (noteId: string) => {
    const target = notes().find((n) => n.id === noteId);
    if (!target) return;
    if (inTauri) {
      try {
        await notesTrash(noteId);
        clearDirtyDraftFromLocal(noteId);
        await hydrateFromBackend();
      } catch (e) {
        toast(formatIpcError(e));
        return;
      }
    } else {
      clearDirtyDraftFromLocal(noteId);
      setNotes((prev) => prev.filter((n) => n.id !== noteId));
      setTrash((prev) => [
        {
          id: target.id,
          title: target.title,
          preview: target.blocks[0]?.value ?? "",
          categoryName: catById(target.categoryId).name,
          deletedAt: Date.now(),
          daysLeft: 30,
        },
        ...prev,
      ]);
    }
    if (selectedNoteId() === noteId) {
      setStudioMode("view");
      setIsDirty(false);
      setEditSnapshot(null);
      setPendingTransition(null);
      setSelectedNoteId(notes()[0]?.id ?? null);
    }
    toast(t("ctx.noteTrashed"), {
      actionLabel: t("toast.undo"),
      onAction: () => void restoreTrashedNote(noteId),
    });
  };

  const toggleNotePin = async (noteId: string) => {
    const n = notes().find((x) => x.id === noteId);
    if (!n) return;
    const prevPin = n.isPinned;
    const nextPin = !prevPin;
    updateNote(noteId, (x) => ({ ...x, isPinned: nextPin }), true);
    if (inTauri) {
      try {
        await notesTogglePin(noteId, nextPin);
      } catch (e) {
        updateNote(noteId, (x) => ({ ...x, isPinned: prevPin }), true);
        toast(formatIpcError(e));
        return;
      }
    }
    toast(nextPin ? t("common.pinned") : t("common.unpin"));
  };

  const toggleNoteLock = async (noteId: string) => {
    const n = notes().find((x) => x.id === noteId);
    if (!n) return;
    if (!vaultConfigured() || !vaultUnlocked()) {
      setVaultModalOpen(true);
      return;
    }
    const nextLock = !n.isLocked;
    try {
      if (inTauri) {
        await storageSetNoteLocked(noteId, nextLock);
        await notesSetAllBlocksLocked(noteId, nextLock);
      }
      updateNote(
        noteId,
        (x) => ({
          ...x,
          isLocked: nextLock,
          blocks: x.blocks.map((b) => ({ ...b, locked: nextLock })),
        }),
        true,
      );
      toast(nextLock ? t("ws.encryptNote") : t("ws.removeLock"));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const moveNoteToFolder = async (noteId: string, folderId: string) => {
    const n = notes().find((x) => x.id === noteId);
    if (!n || n.categoryId === folderId) return;
    const prevCat = n.categoryId;
    updateNote(noteId, (x) => ({ ...x, categoryId: folderId }), true);
    if (inTauri) {
      try {
        await notesUpsert({
          id: n.id,
          folderId,
          title: n.title,
          category: folderId,
          isLocked: n.isLocked,
          targetDomains: n.domains,
          tags: n.tags,
        });
      } catch (e) {
        updateNote(noteId, (x) => ({ ...x, categoryId: prevCat }), true);
        toast(formatIpcError(e));
        return;
      }
    }
    toast(t("ctx.noteMoved"));
  };

  const toggleBlockTodo = async (noteId: string, blockId: string) => {
    const note = notes().find((n) => n.id === noteId);
    const blk = note?.blocks.find((b) => b.id === blockId);
    if (!blk) return;
    const nextChecked = !blk.checked;
    updateNote(
      noteId,
      (x) => ({
        ...x,
        blocks: x.blocks.map((b) => (b.id === blockId ? { ...b, checked: nextChecked } : b)),
      }),
      true,
    );
    if (inTauri && !blockId.startsWith("draft-blk-")) {
      try {
        await notesToggleBlockChecked(blockId, nextChecked);
      } catch (e) {
        updateNote(
          noteId,
          (x) => ({
            ...x,
            blocks: x.blocks.map((b) => (b.id === blockId ? { ...b, checked: !nextChecked } : b)),
          }),
          true,
        );
        toast(formatIpcError(e));
      }
    }
  };

  const addDraftBlock = async (noteId: string, partial?: Partial<UiBlock>) => {
    const note = notes().find((n) => n.id === noteId);
    if (!note) return;
    const label = partial?.label ?? `${t("common.fieldLabel")} ${note.blocks.length + 1}`;
    if (studioMode() === "edit") {
      const draftId = `draft-blk-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
      updateNote(noteId, (x) => ({
        ...x,
        blocks: [
          ...x.blocks,
          {
            id: draftId,
            label,
            value: partial?.value ?? "",
            type: partial?.type ?? "text",
            locked: Boolean(partial?.locked),
            checked: partial?.checked,
          },
        ],
      }));
      return;
    }

    let bid = `blk-${Date.now()}`;
    if (inTauri) {
      try {
        bid = await storageCreateNoteBlock({
          noteId,
          title: note.title,
          blockType: partial?.type ?? "text",
          label,
          content: partial?.value ?? "",
          isLocked: Boolean(partial?.locked),
        });
      } catch (e) {
        toast(formatIpcError(e));
        return;
      }
    }
    updateNote(
      noteId,
      (x) => ({
        ...x,
        blocks: [
          ...x.blocks,
          {
            id: bid,
            label,
            value: partial?.value ?? "",
            type: partial?.type ?? "text",
            locked: Boolean(partial?.locked),
            checked: partial?.checked,
          },
        ],
      }),
      true,
    );
  };

  const removeDraftBlock = async (noteId: string, blockId: string) => {
    const note = notes().find((n) => n.id === noteId);
    if (!note || note.blocks.length <= 1) return;
    if (studioMode() === "edit") {
      updateNote(noteId, (x) => ({
        ...x,
        blocks: x.blocks.filter((b) => b.id !== blockId),
      }));
      return;
    }
    if (inTauri) {
      try {
        await notesDeleteBlock(blockId);
      } catch (e) {
        toast(formatIpcError(e));
        return;
      }
    }
    updateNote(
      noteId,
      (x) => ({
        ...x,
        blocks: x.blocks.filter((b) => b.id !== blockId),
      }),
      true,
    );
  };

  const reorderDraftBlocks = (noteId: string, fromIdx: number, toIdx: number) => {
    if (fromIdx === toIdx || fromIdx < 0 || toIdx < 0) return;
    updateNote(noteId, (n) => {
      const next = [...n.blocks];
      const [moved] = next.splice(fromIdx, 1);
      if (!moved) return n;
      next.splice(toIdx, 0, moved);
      return { ...n, blocks: next };
    });
  };

  const saveCategory = async (input: {
    id: string | null;
    name: string;
    tone: ToneKind;
    locked: boolean;
    parentId?: string | null;
  }) => {
    const name = input.name.trim();
    if (!name) return;
    if (input.id) {
      const fid = input.id;
      try {
        if (inTauri) {
          await storageUpdateFolder(fid, name, { color: input.tone });
        }
      } catch (e) {
        toast(formatIpcError(e));
        return;
      }
      saveCategoryVisualMeta(fid, { iconName: "folder", tone: input.tone });
      setCategories((prev) =>
        prev.map((c) =>
          c.id === fid ? { ...c, name, tone: input.tone, locked: input.locked } : c,
        ),
      );
      toast(t("ctx.catUpdated"));
    } else {
      let newId = `cat-${Date.now()}`;
      try {
        if (inTauri) {
          newId = await storageCreateFolder(
            name,
            input.locked,
            null,
            input.tone,
            null,
            input.parentId ?? null,
          );
        }
      } catch (e) {
        toast(formatIpcError(e));
        return;
      }
      saveCategoryVisualMeta(newId, { iconName: "folder", tone: input.tone });
      setCategories((prev) => [
        ...prev,
        {
          id: newId,
          name,
          tone: input.tone,
          locked: input.locked,
          parentId: input.parentId ?? null,
        },
      ]);
      setActiveCatId(newId);
      setSection("notes");
      toast(t("ctx.catCreated"));
    }
    setCategoryModal(null);
  };

  const reorderCategories = async (orderedIds: string[]) => {
    const rank = new Map(orderedIds.map((id, i) => [id, i]));
    setCategories((prev) =>
      [...prev].sort((a, b) => (rank.get(a.id) ?? 9999) - (rank.get(b.id) ?? 9999)),
    );
    if (inTauri) {
      try {
        await storageReorderFolders(orderedIds);
      } catch (e) {
        toast(formatIpcError(e));
        await hydrateFromBackend();
      }
    }
  };

  const updateClipText = async (c: UiClip, nextContent: string): Promise<boolean> => {
    if (!nextContent.trim()) return false;
    try {
      if (inTauri) {
        const saved = await storageUpdateClipText(c.id, nextContent);
        invalidateClipCache(c.id);
        const mapped = mapClipSummaryToUiClip(saved);
        setClips((prev) => prev.map((x) => (x.id === c.id ? mapped : x)));
      } else {
        setClips((prev) =>
          prev.map((x) =>
            x.id === c.id
              ? {
                  ...x,
                  title: nextContent.split(/\r?\n/)[0]?.slice(0, 96) || x.title,
                  content: nextContent,
                  preview: nextContent.slice(0, 120),
                  charCount: nextContent.length,
                }
              : x,
          ),
        );
      }
      toast(t("clip.editedToast"));
      return true;
    } catch (e) {
      if (isVaultLockedError(e)) setVaultModalOpen(true);
      else toast(formatIpcError(e));
      return false;
    }
  };

  const burnPasteClip = async (c: UiClip) => {
    if (c.sensitivity !== "normal" && vaultConfigured() && !vaultUnlocked()) {
      setVaultModalOpen(true);
      return;
    }
    try {
      const out = await pasteItemBurn({
        storageItemId: c.id,
        isSensitive: c.sensitivity !== "normal" || Boolean(c.isLocked),
        plainTextOnly: true,
      });
      if (out.success && !out.uipiManualCopy) {
        setClips((prev) => prev.filter((x) => x.id !== c.id));
        toast(t("clip.burnedToast"));
      } else if (out.uipiManualCopy) {
        toast(t("ctx.uipiFallbackToast"));
      }
    } catch (e) {
      if (isVaultLockedError(e)) setVaultModalOpen(true);
      else toast(formatIpcError(e));
    }
  };

  const toggleCategoryLock = async (cat: UiCategory) => {
    if (!vaultConfigured() || !vaultUnlocked()) {
      setVaultModalOpen(true);
      return;
    }
    const nextLock = !cat.locked;
    try {
      if (inTauri) {
        await storageSetFolderLocked(cat.id, nextLock);
      }
      setCategories((prev) => prev.map((c) => (c.id === cat.id ? { ...c, locked: nextLock } : c)));
      toast(nextLock ? t("ctx.catLocked") : t("ctx.catUnlocked"));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const deleteCategory = async (
    cat: UiCategory,
    opts?: { reassignToFolderId?: string | null; sendToTrash?: boolean },
  ) => {
    try {
      if (inTauri) {
        await storageDeleteFolder(cat.id, opts);
        await hydrateFromBackend();
      } else {
        const sendToTrash = Boolean(opts?.sendToTrash);
        const targetId =
          opts?.reassignToFolderId ?? categories().find((c) => c.id !== cat.id)?.id ?? "genel";
        const movingNotes = notes().filter((n) => n.categoryId === cat.id);
        setCategories((prev) => prev.filter((c) => c.id !== cat.id));
        if (sendToTrash) {
          setNotes((prev) => prev.filter((n) => n.categoryId !== cat.id));
          if (movingNotes.length > 0) {
            setTrash((prev) => [
              ...movingNotes.map((n) => ({
                id: n.id,
                title: n.title,
                preview: n.description || n.blocks[0]?.value?.slice(0, 80) || "",
                categoryName: cat.name,
                deletedAt: Date.now(),
                daysLeft: 30,
              })),
              ...prev,
            ]);
          }
        } else {
          setNotes((prev) =>
            prev.map((n) => (n.categoryId === cat.id ? { ...n, categoryId: targetId } : n)),
          );
        }
      }
      if (activeCatId() === cat.id) setActiveCatId("all");
      toast(t("ctx.catDeleted"));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const switchActiveProfile = async (profileId: string) => {
    try {
      const active = await systemSetActiveProfile(profileId);
      setActiveProfileId(active);
      if (inTauri) {
        await hydrateFromBackend();
      }
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const copyClip = async (c: UiClip) => {
    try {
      if (inTauri) {
        await storageCopyClipToClipboard(c.id);
      } else {
        const full = await resolveFullClipContent(c, {
          onRequireVaultUnlock: () => setVaultModalOpen(true),
          onError: (msg) => toast(msg),
        });
        if (full === null) return;
        const ok = await copyText(full, c.sensitivity !== "normal" || Boolean(c.isLocked));
        if (!ok) return;
      }
      if (c.sensitivity !== "normal" || c.isLocked) {
        const secs = pasteConfig().secretClearSecs;
        toast(secs > 0 ? t("ctx.secretCopiedWipe", { secs }) : t("ctx.secretCopied"));
      } else {
        toast(t("ctx.clipCopied"));
      }
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const toggleClipPin = async (c: UiClip) => {
    const nextPin = !c.pinned;
    try {
      if (inTauri) await storageTogglePin(c.id, nextPin);
      setClips((prev) => prev.map((x) => (x.id === c.id ? { ...x, pinned: nextPin } : x)));
      toast(nextPin ? t("common.pinned") : t("common.unpin"));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const commitPendingClipDelete = async (clipId: string) => {
    const entry = pendingClipDeletes.get(clipId);
    if (!entry) return;
    pendingClipDeletes.delete(clipId);
    try {
      if (inTauri) {
        const deleted = await storageDeleteClip(entry.clip.id);
        if (!deleted) {
          setClips((prev) => {
            if (prev.some((x) => x.id === entry.clip.id)) return prev;
            const next = [...prev];
            next.splice(Math.min(entry.index, next.length), 0, entry.clip);
            return next;
          });
          toast(t("ctx.deleteFailed"));
          return;
        }
      }
      invalidateClipCache(entry.clip.id);
    } catch (e) {
      setClips((prev) => {
        if (prev.some((x) => x.id === entry.clip.id)) return prev;
        const next = [...prev];
        next.splice(Math.min(entry.index, next.length), 0, entry.clip);
        return next;
      });
      toast(formatIpcError(e));
    }
  };

  const deleteSingleClip = async (c: UiClip) => {
    if (c.isLocked && !vaultUnlocked()) {
      toast(t("ctx.deleteFailed"));
      return;
    }
    if (pendingClipDeletes.has(c.id)) return;
    const prevIdx = clips().findIndex((x) => x.id === c.id);
    setClips((prev) => prev.filter((x) => x.id !== c.id));
    const timer = setTimeout(() => {
      void commitPendingClipDelete(c.id);
    }, 4500);
    pendingClipDeletes.set(c.id, { timer, clip: c, index: Math.max(prevIdx, 0) });
    toast(t("ctx.clipDeleted"), {
      actionLabel: t("toast.undo"),
      onAction: () => {
        const entry = pendingClipDeletes.get(c.id);
        if (!entry) return;
        clearTimeout(entry.timer);
        pendingClipDeletes.delete(c.id);
        setClips((prev) => {
          if (prev.some((x) => x.id === entry.clip.id)) return prev;
          const next = [...prev];
          next.splice(Math.min(entry.index, next.length), 0, entry.clip);
          return next;
        });
        toast(t("toast.undone"));
      },
    });
  };

  const deleteClipsBatch = async (ids: string[]) => {
    if (ids.length === 0) return;
    try {
      const res = inTauri
        ? await storageDeleteClipsBatch(ids)
        : { deleted: ids.length, skippedLocked: 0 };
      invalidateClipIds(ids);
      if (inTauri) {
        await hydrateFromBackend();
      } else {
        const rm = new Set(ids);
        setClips((prev) => prev.filter((x) => !rm.has(x.id)));
      }
      toast(t("ctx.clipsDeleted", { n: res.deleted }));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const clearAllClips = async (includePinned: boolean) => {
    try {
      const res = inTauri
        ? await storageClearClips(includePinned)
        : {
            deleted: includePinned ? clips().length : clips().filter((c) => !c.pinned).length,
            skippedLocked: 0,
          };
      clearFullClipCache();
      if (inTauri) {
        await hydrateFromBackend();
      } else {
        setClips((prev) => (includePinned ? [] : prev.filter((c) => c.pinned)));
      }
      toast(includePinned ? t("ctx.clipsClearedAll") : t("ctx.clipsDeleted", { n: res.deleted }));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const saveClipAsNote = async (c: UiClip) => {
    const fullContent = await resolveFullClipContent(c, {
      onRequireVaultUnlock: () => setVaultModalOpen(true),
      onError: (msg) => toast(msg),
    });
    if (fullContent === null) return;
    const isSensitive = c.sensitivity !== "normal" || Boolean(c.isLocked);
    const noteTitle = c.title.slice(0, 60) || t("common.clipDefault");
    const targetFolderId =
      activeCatId() === "all" || activeCatId() === "pano"
        ? (categories().find((cat) => !cat.locked)?.id ??
          categories()[0]?.id ??
          (inTauri ? "" : "genel"))
        : activeCatId();
    await createNoteRecord({
      categoryId: targetFolderId,
      title: noteTitle,
      blocks: [
        {
          id: `clip-blk-${Date.now()}`,
          label: t("sidebar.contentBlockLabel"),
          value: fullContent,
          type: isSensitive ? "secret" : c.type === "iban" || c.type === "url" ? c.type : "text",
          locked: isSensitive,
        },
      ],
    });
    toast(t("ctx.clipSavedAsNote", { title: noteTitle }));
  };

  const saveClipOcrAsNote = async (c: UiClip, payload?: StoredOcrPayload | null) => {
    if ((c.isLocked || (c.ocrIsSecret && vaultConfigured())) && !vaultUnlocked()) {
      setVaultModalOpen(true);
      return;
    }
    let ocrData = payload ?? null;
    if (!ocrData && inTauri) {
      try {
        ocrData = await runOcrForClip(c.id);
        applyClipOcrState(c.id, ocrData);
      } catch (e) {
        toast(formatIpcError(e));
        return;
      }
    }
    const rawOcr = (ocrData?.text || ocrData?.preview || c.ocrPreview || "").trim();
    if (!rawOcr || ocrData?.encryptedEmpty) {
      toast(t("ocr.noTextFound"));
      return;
    }
    const isSensitive = Boolean(ocrData?.isSecret || c.ocrIsSecret || c.isLocked);
    const firstLine = rawOcr.split(/\r?\n/)[0]?.trim().slice(0, 48);
    const noteTitle = firstLine || c.title.slice(0, 48) || t("ocr.noteFallbackTitle");
    const targetFolderId =
      activeCatId() === "all" || activeCatId() === "pano"
        ? (categories().find((cat) => !cat.locked)?.id ??
          categories()[0]?.id ??
          (inTauri ? "" : "genel"))
        : activeCatId();
    const blocks: UiBlock[] = [
      {
        id: `ocr-blk-${Date.now()}`,
        label: t("ocr.textLabel"),
        value: rawOcr,
        type: isSensitive ? "secret" : "text",
        locked: isSensitive,
      },
    ];
    const entities = ocrData?.entities ?? c.ocrEntities ?? [];
    for (const ent of entities.slice(0, 5)) {
      blocks.push({
        id: `ocr-ent-${Date.now()}-${Math.floor(Math.random() * 1000)}`,
        label: ent.label,
        value: ent.value,
        type: isSensitive
          ? "secret"
          : ent.kind === "iban"
            ? "iban"
            : ent.kind === "url"
              ? "url"
              : "text",
        locked: isSensitive,
      });
    }
    const created = await createNoteRecord(
      {
        categoryId: targetFolderId,
        title: noteTitle,
        isLocked: isSensitive,
        blocks,
      },
      { skipEditFocus: true },
    );
    if (!created) return;
    toast(t("ctx.clipSavedAsNote", { title: noteTitle }));
  };

  const createNoteFromClips = async (
    ids: string[],
    openInEditor = true,
  ): Promise<string | null> => {
    if (ids.length === 0) return null;
    const selectedClips = ids
      .map((id) => clips().find((c) => c.id === id))
      .filter((c): c is UiClip => Boolean(c));
    if (selectedClips.length === 0) return null;
    if (selectedClips.some((c) => c.isLocked) && !vaultUnlocked()) {
      setVaultModalOpen(true);
      return null;
    }
    const targetFolderId =
      activeCatId() === "all" || activeCatId() === "pano"
        ? (categories().find((cat) => !cat.locked)?.id ??
          categories()[0]?.id ??
          (inTauri ? "" : "genel"))
        : activeCatId();

    const convertibleCount = selectedClips.filter(
      (c) => c.type !== "image" || Boolean(c.hasOcrText),
    ).length;

    try {
      let noteId: string;
      if (inTauri) {
        noteId = await storageCreateNoteFromClips({
          clipIds: selectedClips.map((c) => c.id),
          folderId: targetFolderId || null,
        });
        await hydrateFromBackend();
      } else {
        const blocks: UiBlock[] = [];
        for (let i = 0; i < selectedClips.length; i += 1) {
          const c = selectedClips[i];
          const text = await resolveFullClipContent(c, {
            onRequireVaultUnlock: () => setVaultModalOpen(true),
            onError: (msg) => toast(msg),
          });
          if (!text?.trim()) continue;
          const isSens = c.sensitivity !== "normal" || Boolean(c.isLocked);
          blocks.push({
            id: `clip-blk-${Date.now()}-${i}`,
            label: t("sidebar.contentBlockLabel"),
            value: text,
            type: isSens ? "secret" : c.type === "iban" || c.type === "url" ? c.type : "text",
            locked: isSens,
          });
        }
        if (blocks.length === 0) return null;
        const created = await createNoteRecord({
          categoryId: targetFolderId,
          title: selectedClips[0].title.slice(0, 36) || t("common.clipDefault"),
          blocks,
        });
        if (!created) return null;
        noteId = created.id;
      }
      if (openInEditor) {
        setSection("notes");
        setSelectedNoteId(noteId);
        setCompactPane("detail");
        setStudioMode("edit");
      }
      toast(
        t("clip.createdNoteToast", {
          n: convertibleCount > 0 ? convertibleCount : selectedClips.length,
        }),
      );
      return noteId;
    } catch (e) {
      toast(formatIpcError(e));
      return null;
    }
  };

  const repeatLastNow = async () => {
    try {
      const out = await pasteRepeatLast();
      toast(out.message);
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const upsertNoteSnippet = async (
    triggerRaw: string,
    expansion: string,
    opts?: { existingId?: string | null; isSecret?: boolean; overwriteExistingId?: string | null },
  ): Promise<string | null> => {
    const clean = triggerRaw.trim();
    if (!clean) return null;
    const normalized = clean.startsWith(";") ? clean : `;${clean}`;
    const targetId = opts?.overwriteExistingId ?? opts?.existingId ?? null;
    const conflict = snippets().find(
      (x) => x.trigger.toLowerCase() === normalized.toLowerCase() && x.id !== targetId,
    );
    if (conflict && !opts?.overwriteExistingId) {
      toast(t("ws.snippetConflictToast", { trigger: normalized }));
      return null;
    }
    const id = await snippetsUpsert({
      id: targetId,
      trigger: normalized,
      title: normalized.slice(1) || normalized,
      expansion,
      isLocked: Boolean(opts?.isSecret),
      isEnabled: true,
    });
    const list = await snippetsList().catch(() => null);
    if (list) setSnippets(list);
    else {
      setSnippets((prev) => {
        const rest = prev.filter((x) => x.id !== id);
        return [
          {
            id,
            trigger: normalized,
            title: normalized.slice(1) || normalized,
            expansion,
            expansionPreview: expansion.slice(0, 80),
            category: "general",
            triggerMode: "boundary",
            pasteMode: "auto",
            deleteMode: "auto",
            targetDomains: [],
            targetApps: [],
            profileId: null,
            isLocked: Boolean(opts?.isSecret),
            needsUnlock: false,
            isEnabled: true,
            useCount: 0,
            updatedAt: Date.now(),
            hasCursorMarker: false,
            hasSecretTemplate: false,
          },
          ...rest,
        ];
      });
    }
    toast(t("ws.snippetSavedToast", { trigger: normalized }));
    return id;
  };

  const deleteNoteSnippet = async (id: string) => {
    await snippetsDelete(id);
    setSnippets((prev) => prev.filter((x) => x.id !== id));
    toast(t("ws.snippetRemovedToast"));
  };

  const restoreTrashedNote = async (id: string) => {
    try {
      if (inTauri) {
        await notesRestoreTrashed(id);
        await hydrateFromBackend();
      } else {
        const tr = trash().find((x) => x.id === id);
        if (!tr) return;
        setTrash((prev) => prev.filter((x) => x.id !== id));
        await createNoteRecord({
          title: tr.title,
          blocks: [
            {
              id: `rest-${Date.now()}`,
              label: t("sidebar.contentBlockLabel"),
              value: tr.preview,
              type: "text",
              locked: false,
            },
          ],
        });
      }
      toast(t("ctx.trashRestored"));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const purgeTrashedNote = async (id: string) => {
    try {
      if (inTauri) {
        await notesDelete(id);
      }
      setTrash((prev) => prev.filter((x) => x.id !== id));
      toast(t("ctx.trashPurged"));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const emptyAllTrash = async () => {
    try {
      if (inTauri) {
        await notesEmptyTrash();
      }
      setTrash([]);
      toast(t("ctx.trashEmptied"));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const openVersionHistory = async (note: UiNote) => {
    try {
      const versions = await notesListVersions(note.id);
      setVersionsModalNote({ noteId: note.id, title: note.title, versions });
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const restoreNoteVersion = async (noteId: string, versionId: string) => {
    try {
      const ok = await notesRestoreVersion(noteId, versionId);
      if (!ok) return;
    } catch (e) {
      toast(formatIpcError(e));
      return;
    }
    if (!inTauri) {
      const ver = versionsModalNote()?.versions.find((v) => v.id === versionId);
      if (ver) {
        updateNote(
          noteId,
          (n) => ({
            ...n,
            title: ver.title,
            blocks: ver.blocks.map((b, i) => ({
              id: `ver-${Date.now()}-${i}`,
              label: b.label ?? `${t("sidebar.contentBlockLabel")} ${i + 1}`,
              value: b.content,
              type: (b.blockType as UiBlock["type"]) || "text",
              locked: Boolean(b.isLocked),
              checked: Boolean(b.isChecked),
            })),
          }),
          true,
        );
      }
    } else {
      await hydrateFromBackend();
    }
    clearDirtyDraftFromLocal(noteId);
    setIsDirty(false);
    setEditSnapshot(null);
    setVersionsModalNote(null);
    setStudioMode("view");
    toast(t("ctx.versionRestored"));
  };

  const saveCurrentAsTemplate = async (name: string) => {
    const n = activeNote();
    const cleanName = name.trim();
    if (!n || !cleanName) return;
    try {
      await templatesSave({
        name: cleanName,
        icon: "file-text",
        categoryHint: n.categoryId,
        blocks: n.blocks.map((b) => ({
          blockType: b.type,
          label: b.label,
          content: b.value,
          isLocked: b.locked,
          isChecked: b.type === "todo" ? !!b.checked : null,
        })),
      });
      const list = await templatesList().catch(() => []);
      setCustomTemplates(list);
      setSaveTplModalOpen(false);
      toast(t("ctx.tplSaved", { name: cleanName }));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const removeCustomTemplate = async (id: string) => {
    try {
      await templatesDelete(id);
      setCustomTemplates((prev) => prev.filter((x) => x.id !== id));
      toast(t("ctx.tplDeleted"));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const copyEntireNote = async (note: UiNote) => {
    const txt = note.blocks
      .filter((b) => !(b.locked && !vaultUnlocked()))
      .map((b) => (b.label ? `${b.label}: ${b.value}` : b.value))
      .join("\n");
    const hasSensitive = note.isLocked || note.blocks.some((b) => b.locked || b.type === "secret");
    const ok = await copyText(txt, hasSensitive);
    if (!ok) return;
    if (hasSensitive) {
      const secs = pasteConfig().secretClearSecs;
      toast(secs > 0 ? t("ctx.secretCopiedWipe", { secs }) : t("ctx.secretCopied"));
    } else {
      toast(t("ctx.allNoteCopied"));
    }
  };

  const startQueueForNote = async (note: UiNote, templateInputs?: Record<string, string>) => {
    const items = note.blocks
      .filter((b) => !(b.locked && !vaultUnlocked()))
      .map((b) => ({
        label: b.label,
        value: b.value,
        isSensitive: b.locked || b.type === "secret",
      }));
    if (items.length === 0) {
      toast(t("hud.noActiveQueue"));
      return;
    }
    if (inTauri) {
      try {
        await queueStartFromNote({ noteId: note.id, templateInputs: templateInputs ?? null });
      } catch (e) {
        const promptFields = parseTemplatePromptsRequiredError(e);
        if (promptFields) {
          setPendingTemplatePrompt({
            title: note.title,
            fields: promptFields,
            initialValues: prefillTemplatePromptValues(promptFields),
            onSubmit: async (vals) => {
              rememberTemplatePromptValues(promptFields, vals);
              setPendingTemplatePrompt(null);
              await startQueueForNote(note, vals);
            },
            onCancel: () => setPendingTemplatePrompt(null),
          });
          return;
        }
        toast(formatIpcError(e));
        return;
      }
    }
    setQueueActive(true);
    toast(t("ctx.queueStarted", { title: note.title }));
  };

  const toggleClipboardMonitorPause = async (minutes = 5) => {
    try {
      if (monitorPaused()) {
        const snap = await resumeClipboardMonitor();
        setMonTel(snap);
        toast(t("ctx.monitorResumedToast"));
      } else {
        const snap = await pauseClipboardMonitor(minutes);
        setMonTel(snap);
        toast(t("ctx.monitorPausedToast", { mins: minutes }));
      }
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const runScreenOcrSnip = async () => {
    try {
      const outcome = await triggerOcrSnip();
      if (outcome.captured) {
        toast(t("ocr.snipCapturedToast", { chars: outcome.textChars }));
        await hydrateFromBackend();
      } else if (outcome.message) {
        toast(outcome.message);
      }
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const applyClipOcrState = (clipId: string, payload: StoredOcrPayload) => {
    setClips((prev) =>
      prev.map((x) =>
        x.id === clipId
          ? {
              ...x,
              hasOcrText: !payload.encryptedEmpty,
              ocrPreview: payload.preview,
              ocrIsSecret: payload.isSecret,
              ocrEntities: payload.entities,
            }
          : x,
      ),
    );
  };

  const openMiniPopup = () => {
    if (inTauri) {
      void openWindow("popup").catch((e) => toast(formatIpcError(e)));
    } else {
      window.open("/?view=popup", "_blank", "width=400,height=540");
    }
  };

  const toggleVaultState = async () => {
    if (!vaultConfigured() || !vaultUnlocked()) {
      setVaultModalOpen(true);
      return;
    }
    try {
      await lockVault();
      setVaultUnlocked(false);
      clearRememberedTemplatePrompts();
      toast(t("ctx.vaultLockedToast"));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const rebuildStudioListsFromCache = () => {
    const folders = lastBackendFolders;
    const editingDirtyId = studioMode() === "edit" && isDirty() ? selectedNoteId() : null;
    const preservedDirtyNote = editingDirtyId
      ? notes().find((n) => n.id === editingDirtyId)
      : undefined;

    const mappedNotes: UiNote[] = lastBackendNotes.map((n) => {
      if (preservedDirtyNote && n.id === preservedDirtyNote.id) {
        return preservedDirtyNote;
      }
      const blks = lastBlocksByNoteId.get(n.id) ?? [];
      return {
        id: n.id,
        categoryId: n.folderId ?? folders[0]?.id ?? "genel",
        title: n.title,
        description: n.preview ?? "",
        isLocked: n.isLocked,
        isPinned: n.isPinned,
        domains: n.targetDomains ?? [],
        tags: n.tags ?? [],
        copyCount: n.useCount ?? 0,
        updatedAt: n.updatedAt
          ? new Date(n.updatedAt).toLocaleTimeString(activeLanguageInfo().bcp47, {
              hour: "2-digit",
              minute: "2-digit",
            })
          : t("common.now"),
        blocks:
          blks.length > 0
            ? blks.map((b) => ({
                id: b.id,
                label: b.label ?? t("common.fieldLabel"),
                value: b.content,
                type: (b.blockType as UiBlock["type"]) || "text",
                locked: b.isLocked,
                checked: b.isChecked ?? false,
              }))
            : [
                {
                  id: `b-${n.id}`,
                  label: t("sidebar.contentBlockLabel"),
                  value: n.preview ?? "",
                  type: "text",
                  locked: n.isLocked,
                },
              ],
      };
    });
    if (preservedDirtyNote && !mappedNotes.some((x) => x.id === preservedDirtyNote.id)) {
      mappedNotes.unshift(preservedDirtyNote);
    }

    setNotes(mappedNotes);
    if (mappedNotes.length === 0) {
      setSelectedNoteId(null);
    } else if (!selectedNoteId() || !mappedNotes.some((x) => x.id === selectedNoteId())) {
      setSelectedNoteId(mappedNotes[0].id);
    }

    setClips(
      lastBackendClips.filter((x) => !pendingClipDeletes.has(x.id)).map(mapClipSummaryToUiClip),
    );
  };

  createEffect(() => {
    void activeLanguage();
    if (inTauri && (lastBackendNotes.length > 0 || lastBackendClips.length > 0)) {
      rebuildStudioListsFromCache();
    }
  });

  const canLoadMoreClips = () =>
    inTauri &&
    clips().length < storageMaxItems() &&
    (storageDiag()?.clipboardCount ?? 0) > clips().length;

  const loadMoreClips = async () => {
    if (!inTauri || clips().length >= storageMaxItems()) return;
    try {
      const remainingAllowed = Math.max(1, storageMaxItems() - clips().length);
      const batch = Math.min(100, remainingAllowed);
      const nextPage = await storageListClipsFiltered({
        limit: batch,
        offset: lastBackendClips.length,
      }).catch(() => []);
      if (nextPage.length > 0) {
        const seen = new Set(lastBackendClips.map((x) => x.id));
        lastBackendClips = [...lastBackendClips, ...nextPage.filter((x) => !seen.has(x.id))];
        setClips(
          lastBackendClips.filter((x) => !pendingClipDeletes.has(x.id)).map(mapClipSummaryToUiClip),
        );
      }
    } catch {
      // ignore transient error
    }
  };

  async function refreshClipsOnly(explicitMax?: number): Promise<void> {
    if (!inTauri) return;
    try {
      const configuredMax = explicitMax ?? storageMaxItems();
      const loadedFloor = Math.max(200, lastBackendClips.length);
      const limit = Math.min(configuredMax, loadedFloor);
      const [freshClips, freshDiag, freshMon] = await Promise.all([
        storageListClipsFiltered({ limit, offset: 0 }).catch(() => null),
        getStorageDiagnostics().catch(() => null),
        getClipboardMonitorTelemetry().catch(() => null),
      ]);
      if (freshClips) {
        lastBackendClips = freshClips;
        setClips(
          freshClips.filter((x) => !pendingClipDeletes.has(x.id)).map(mapClipSummaryToUiClip),
        );
      }
      if (freshDiag) {
        setStorageDiag(freshDiag);
        if (freshDiag.config) setStorageConfig(freshDiag.config);
      }
      if (freshMon) setMonTel(freshMon);
    } catch {
      // keep existing clips intact if transient refresh fails
    }
  }

  async function runHydratePass() {
    const tpls = await templatesList().catch(() => [] as CustomTemplateRecord[]);
    setCustomTemplates(tpls);
    if (!inTauri) return;
    try {
      const requestedLimit = Math.min(storageMaxItems(), Math.max(200, lastBackendClips.length));
      const [
        foldersInit,
        backendNotes,
        backendClipsInit,
        trashedList,
        storageDiagSnap,
        inputTel,
        snips,
        baks,
        mon,
        sysState,
        pasteTel,
        secState,
        queueState,
      ] = await Promise.all([
        storageListFolders().catch(() => [] as FolderRecord[]),
        notesListAll().catch(() => [] as NoteSummaryRecord[]),
        storageListClipsFiltered({ limit: requestedLimit, offset: 0 }).catch(
          () => [] as DecryptedClipSummary[],
        ),
        notesListTrashed().catch(() => [] as TrashedNoteRecord[]),
        getStorageDiagnostics().catch(() => null),
        getInputTelemetry().catch(() => null),
        snippetsList().catch(() => [] as SnippetRecord[]),
        storageListBackups().catch(() => [] as BackupEntry[]),
        getClipboardMonitorTelemetry().catch(() => null),
        systemGetState().catch(() => null),
        getPasteTelemetry().catch(() => null),
        securityGetState().catch(() => null),
        queueGetState().catch(() => null),
      ]);

      const cfgMax = storageDiagSnap?.config?.maxHistoryItems ?? requestedLimit;
      const targetSlice = Math.min(cfgMax, Math.max(200, lastBackendClips.length));
      const backendClips =
        targetSlice !== requestedLimit
          ? await storageListClipsFiltered({ limit: targetSlice, offset: 0 }).catch(
              () => backendClipsInit,
            )
          : backendClipsInit;

      let folders = foldersInit;
      if (folders.length === 0) {
        const defaultCatName = t("common.generalCategory");
        const fid = await storageCreateFolder(defaultCatName, false).catch(() => "");
        if (fid) {
          saveCategoryVisualMeta(fid, { iconName: "folder", tone: "blue" });
          folders = [
            {
              id: fid,
              name: defaultCatName,
              sortOrder: 0,
              isLocked: false,
              createdAt: Date.now(),
              updatedAt: Date.now(),
            },
          ];
        }
      }

      const vMeta = loadCategoryVisualMeta();
      const validTones = new Set([
        "blue",
        "green",
        "orange",
        "red",
        "purple",
        "indigo",
        "teal",
        "slate",
      ]);
      setCategories(
        folders.map((f, idx) => {
          const dbTone = f.color && validTones.has(f.color) ? f.color : null;
          return {
            id: f.id,
            name: f.name,
            tone: (dbTone ??
              vMeta[f.id]?.tone ??
              (f.isLocked
                ? "red"
                : CATEGORY_TONE_POOL[idx % CATEGORY_TONE_POOL.length])) as ToneKind,
            locked: f.isLocked,
            parentId: f.parentId ?? null,
          };
        }),
      );

      if (storageDiagSnap) {
        setStorageDiag(storageDiagSnap);
        if (storageDiagSnap.config) setStorageConfig(storageDiagSnap.config);
        setVaultConfigured(storageDiagSnap.vaultConfigured);
        setVaultUnlocked(storageDiagSnap.vaultUnlocked);
      }
      if (secState) {
        setHelloEnabled(Boolean(secState.config.helloEnabled));
        setPrivacyBlur(Boolean(secState.privacyBlurActive));
        setCaptureShieldOn(Boolean(secState.shieldEffectiveActive));
      }
      if (inputTel?.config) {
        syncInputSignalsFromConfig(inputTel.config);
        setHotkeyRegistered(
          Boolean(inputTel.hotkeyPopupRegistered ?? inputTel.hotkeyAltVRegistered),
        );
        setQuickCaptureRegistered(Boolean(inputTel.hotkeyQuickCaptureRegistered));
        syncSecondaryRegFromTelemetry(inputTel);
      }
      if (sysState) {
        applyAppearanceSnapshot(sysState.appearance, false);
        setAutostartOs(sysState.autostartOsEnabled);
        setProfiles(sysState.profiles ?? []);
        setActiveProfileId(sysState.activeProfileId || "all");
      }
      if (pasteTel?.config) setPasteConfig(pasteTel.config);

      const blockPairs = await Promise.all(
        backendNotes.map(async (n) => {
          const blks = await storageReadNoteBlocks(n.id).catch(() => [] as NoteBlockRecord[]);
          return [n.id, blks] as const;
        }),
      );
      lastBackendFolders = folders;
      lastBackendNotes = backendNotes;
      lastBlocksByNoteId = new Map(blockPairs);
      lastBackendClips = backendClips;
      rebuildStudioListsFromCache();

      if (!checkedDraftRecoveryOnBoot && studioMode() !== "edit") {
        checkedDraftRecoveryOnBoot = true;
        try {
          let recoveredOnce = false;
          for (let idx = localStorage.length - 1; idx >= 0; idx -= 1) {
            const k = localStorage.key(idx);
            if (!k?.startsWith(DIRTY_DRAFT_PREFIX)) continue;
            const raw = localStorage.getItem(k);
            if (!raw) {
              localStorage.removeItem(k);
              continue;
            }
            const parsed = JSON.parse(raw) as { updatedAt?: number; note?: UiNote };
            const draft = parsed?.note;
            if (!draft?.id) {
              localStorage.removeItem(k);
              continue;
            }
            const existing = notes().find((n) => n.id === draft.id);
            if (!existing || isNoteLocked(existing) || isNoteSensitiveForDraft(draft)) {
              localStorage.removeItem(k);
              continue;
            }
            if (!recoveredOnce) {
              recoveredOnce = true;
              setEditSnapshot(JSON.parse(JSON.stringify(existing)) as UiNote);
              setNotes((prev) => prev.map((x) => (x.id === draft.id ? draft : x)));
              setSelectedNoteId(draft.id);
              setIsDirty(true);
              setStudioMode("edit");
              toast(t("ws.unsavedBadge"));
            }
          }
        } catch {
          // ignore malformed localStorage draft
        }
      }

      if (pendingQuickCaptureNoteId && !(studioMode() === "edit" && isDirty())) {
        const targetId = pendingQuickCaptureNoteId;
        pendingQuickCaptureNoteId = null;
        if (notes().some((x) => x.id === targetId)) {
          setSelectedNoteId(targetId);
        }
      }

      setTrash(trashedList);
      setSnippets(snips);
      setBackups(baks);
      if (mon) setMonTel(mon);
      if (queueState) setQueueActive(Boolean(queueState.active));
    } catch (e) {
      toast(t("ctx.loadWarning", { err: formatIpcError(e) }));
    }
  }

  function hydrateFromBackend(): Promise<void> {
    if (inFlightHydrate) {
      hydrateQueued = true;
      return inFlightHydrate;
    }
    inFlightHydrate = (async () => {
      do {
        hydrateQueued = false;
        await runHydratePass();
      } while (hydrateQueued);
    })().finally(() => {
      inFlightHydrate = null;
    });
    return inFlightHydrate;
  }

  const applyStudioSelectTab = (tab: string) => {
    if (tab === "settings") {
      setSettingsTab("general");
      setSettingsOpen(true);
    } else if (tab === "security") {
      if (vaultConfigured() && !vaultUnlocked()) {
        setVaultModalOpen(true);
      } else {
        setSettingsTab("security");
        setSettingsOpen(true);
      }
    } else if (tab === "clipboard" || tab === "totp" || tab === "trash") {
      setSection(tab);
    }
  };

  const applyStudioSelectNote = (noteId: string) => {
    const cleanId = noteId.trim();
    if (!cleanId) return;
    const target = notes().find((x) => x.id === cleanId);
    if (!target) {
      pendingQuickCaptureNoteId = cleanId;
      void hydrateFromBackend();
      return;
    }
    setActiveCatId(target.categoryId);
    setNoteFilter("all");
    selectNote(target.id);
  };

  onMount(() => {
    initI18n();
    applyTheme(theme(), false, true);
    applyDocumentAppearance(appearance());
    const unsubTheme = subscribeSystemTheme((next) => setTheme(next));
    void hydrateFromBackend().then(() => {
      if (inTauri) {
        void systemTakePendingStudioTab()
          .then((tab) => {
            if (tab) applyStudioSelectTab(tab);
          })
          .catch(() => {});
        void systemTakePendingStudioNote()
          .then((noteId) => {
            if (noteId) applyStudioSelectNote(noteId);
          })
          .catch(() => {});
      }
    });

    const unlisteners: UnlistenFn[] = [];
    if (inTauri) {
      void Promise.all([
        listen<string>("panom://studio-select-tab", (ev) => {
          applyStudioSelectTab(ev.payload);
          void systemTakePendingStudioTab().catch(() => {});
        }),
        listen<string>("panom://studio-select-note", (ev) => {
          if (ev.payload) applyStudioSelectNote(ev.payload);
          void systemTakePendingStudioNote().catch(() => {});
        }),
        listen<{ noteId?: string; title?: string }>("panom://quick-capture-saved", (ev) => {
          const title = ev.payload?.title || t("ctx.newNoteTitle");
          pendingQuickCaptureNoteId = ev.payload?.noteId ?? null;
          toast(t("ctx.quickCaptureSaved", { title }));
          void hydrateFromBackend();
        }),
        listen("panom://notes-updated", () => {
          if (saveTimers.size > 0 || Date.now() < suppressHydrateUntil) return;
          void hydrateFromBackend();
        }),
        listen<ClipboardMonitorTelemetrySnapshot>("panom://clipboard-monitor-status", (ev) => {
          if (ev.payload) setMonTel(ev.payload);
        }),
        listen<OcrSnipOutcome>("panom://ocr-snip-finished", () => void hydrateFromBackend()),
        listen<PasteQueueSnapshot>("panom://queue-updated", (ev) => {
          if (ev.payload) setQueueActive(Boolean(ev.payload.active));
        }),
        listen<string>("panom://repeat-last-error", (ev) => {
          if (ev.payload) toast(ev.payload);
        }),
        listen("panom://clipboard-updated", () => void refreshClipsOnly()),
        listen("panom://clipboard-expired", () => {
          clearFullClipCache();
          void refreshClipsOnly();
        }),
        listen("panom://clipboard-secret-wiped", () => {
          clearFullClipCache();
          void refreshClipsOnly();
        }),
        listen<SystemAppearanceConfig | null>("panom://appearance-updated", (ev) => {
          if (ev.payload && typeof ev.payload === "object" && "theme" in ev.payload) {
            applyAppearanceSnapshot(ev.payload, false);
          } else {
            void systemGetState()
              .then((sys) => {
                applyAppearanceSnapshot(sys.appearance, false);
                setAutostartOs(sys.autostartOsEnabled);
              })
              .catch(() => {});
          }
        }),
        listen<boolean>("panom://theme-changed", (ev) => {
          const next = resolveAppearanceTheme(ev.payload ? "dark" : "light");
          if (next !== theme()) {
            setTheme(next);
            applyTheme(next, true, false);
          }
        }),
        listen<boolean>("panom://privacy-blur-changed", (ev) =>
          setPrivacyBlur(Boolean(ev.payload)),
        ),
        listen("panom://vault-locked", () => {
          setVaultUnlocked(false);
          setQueueActive(false);
          clearRememberedTemplatePrompts();
          clearThumbnailCache();
          clearFullClipCache();
          clearAllDirtyDraftsFromLocal();
          void hydrateFromBackend();
        }),
        listen<StorageDiagnosticsSnapshot | null>("panom://storage-config-updated", (ev) => {
          if (ev.payload) {
            setStorageDiag(ev.payload);
            if (ev.payload.config) setStorageConfig(ev.payload.config);
          }
        }),
        listen<ClipboardMonitorTelemetrySnapshot | null>("panom://monitor-config-updated", (ev) => {
          if (ev.payload) setMonTel(ev.payload);
        }),
        listen<{ config?: PasteConfig } | null>("panom://paste-config-updated", (ev) => {
          if (ev.payload?.config) setPasteConfig(ev.payload.config);
        }),
        listen("panom://security-updated", () => void hydrateFromBackend()),
        listen<string | null>("panom://profile-changed", (ev) => {
          clearFullClipCache();
          if (typeof ev.payload === "string" && ev.payload.trim()) {
            setActiveProfileId(ev.payload.trim());
          }
          void hydrateFromBackend();
        }),
      ]).then((fns) => unlisteners.push(...fns));
    }

    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
        if (section() === "notes" && studioMode() === "edit") {
          e.preventDefault();
          void saveEditedNote().then(() => {
            window.dispatchEvent(new CustomEvent("panom:save-snippet-sync"));
          });
        }
      }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "f") {
        if (section() === "notes" && studioMode() === "view" && activeNote()) {
          e.preventDefault();
          setFindOpen(true);
          setTimeout(() => findInputEl?.focus(), 20);
        }
      }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        searchInputEl?.focus();
        searchInputEl?.select();
      }
      if (e.key === "Escape") {
        setFindOpen(false);
        setCompactNavOpen(false);
      }
    };

    const flushPendingClipDeletes = () => {
      for (const entry of pendingClipDeletes.values()) {
        clearTimeout(entry.timer);
        if (inTauri) void storageDeleteClip(entry.clip.id).catch(() => {});
      }
      pendingClipDeletes.clear();
    };

    const onBeforeUnload = (e: BeforeUnloadEvent) => {
      if (studioMode() === "edit" && isDirty()) {
        e.preventDefault();
        e.returnValue = "";
      }
    };

    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("beforeunload", onBeforeUnload);
    window.addEventListener("pagehide", flushPendingClipDeletes);
    onCleanup(() => {
      unsubTheme();
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("beforeunload", onBeforeUnload);
      window.removeEventListener("pagehide", flushPendingClipDeletes);
      for (const h of saveTimers.values()) clearTimeout(h);
      for (const h of toastTimers.values()) clearTimeout(h);
      flushPendingClipDeletes();
      for (const fn of unlisteners) fn();
    });
  });

  const value: StudioContextValue = {
    theme,
    toggleTheme,
    setThemeMode,
    setColorPalette,
    section,
    setSection: (nextSec: StudioSection) => {
      if (nextSec !== "notes" && studioMode() === "edit" && isDirty()) {
        setPendingTransition({ kind: "section", section: nextSec });
        toast(t("ws.unsavedBadge"));
        return;
      }
      setSection(nextSec);
    },
    studioMode,
    setStudioMode,
    categories,
    activeCatId,
    setActiveCatId: (id: string) => {
      if (studioMode() === "edit" && isDirty()) {
        if (section() === "notes" && activeCatId() === id) return;
        setPendingTransition({ kind: "category", catId: id });
        toast(t("ws.unsavedBadge"));
        return;
      }
      setActiveCatId(id);
      setSection("notes");
    },
    catById,
    notes,
    filteredNotes,
    selectedNoteId,
    activeNote,
    selectNote,
    isNoteLocked,
    search,
    setSearch,
    mathResult,
    noteFilter,
    setNoteFilter,
    isDirty,
    pendingTransition,
    setPendingTransition,
    discardAndSwitchPending,
    enterEditMode,
    saveEditedNote,
    cancelEditedNote,
    updateNote,
    createNoteRecord,
    createFromTemplate,
    duplicateNote,
    trashSingleNote,
    toggleNotePin,
    toggleNoteLock,
    moveNoteToFolder,
    toggleBlockTodo,
    addDraftBlock,
    removeDraftBlock,
    reorderDraftBlocks,
    saveCategory,
    reorderCategories,
    toggleCategoryLock,
    deleteCategory,
    profiles,
    activeProfileId,
    switchActiveProfile,
    clips,
    canLoadMoreClips,
    loadMoreClips,
    copyClip,
    updateClipText,
    burnPasteClip,
    toggleClipPin,
    deleteSingleClip,
    deleteClipsBatch,
    clearAllClips,
    saveClipAsNote,
    createNoteFromClips,
    saveClipOcrAsNote,
    repeatLastNow,
    upsertNoteSnippet,
    deleteNoteSnippet,
    trash,
    restoreTrashedNote,
    purgeTrashedNote,
    emptyAllTrash,
    customTemplates,
    removeCustomTemplate,
    saveCurrentAsTemplate,
    versionsModalNote,
    setVersionsModalNote,
    openVersionHistory,
    restoreNoteVersion,
    diffModalPair,
    setDiffModalPair,
    categoryModal,
    setCategoryModal,
    vaultModalOpen,
    setVaultModalOpen,
    pendingTemplatePrompt,
    setPendingTemplatePrompt,
    saveTplModalOpen,
    setSaveTplModalOpen,
    settingsOpen,
    setSettingsOpen,
    settingsTab,
    setSettingsTab,
    findOpen,
    setFindOpen,
    findQuery,
    setFindQuery,
    vaultConfigured,
    vaultUnlocked,
    helloEnabled,
    privacyBlur,
    captureShieldOn,
    setCaptureShieldOn,
    snippets,
    backups,
    monTel,
    setMonTel,
    monitorPaused,
    pauseRemainingSecs,
    toggleClipboardMonitorPause,
    runScreenOcrSnip,
    applyClipOcrState,
    queueActive,
    holdMs,
    setHoldMs,
    movePx,
    setMovePx,
    blacklist,
    setBlacklist,
    longPressButton,
    setLongPressButton,
    hotkeyOnlyPopup,
    setHotkeyOnlyPopup,
    popupHotkey,
    setPopupHotkey,
    saveInputConfigPatch,
    hotkeyRegistered,
    setHotkeyRegistered,
    quickCaptureRegistered,
    inputConfig,
    secondaryHotkeysReg,
    quickActionsFeatureEnabled,
    hookWatchdogTelemetry,
    refreshInputTelemetry,
    compactPane,
    setCompactPane,
    compactNavOpen,
    setCompactNavOpen,
    appearance,
    setAppearance,
    autostartOs,
    setAutostartOs,
    pasteConfig,
    setPasteConfig,
    storageDiag,
    storageConfig,
    storageMaxItems,
    monConfig,
    saveStorageConfigPatch,
    saveMonitorConfigPatch,
    savePasteConfigPatch,
    toasts,
    toast,
    dismissToast,
    copyText,
    copyEntireNote,
    startQueueForNote,
    openMiniPopup,
    hydrateFromBackend,
    toggleVaultState,
    registerSearchRef: (el) => {
      searchInputEl = el;
    },
    registerTitleRef: (el) => {
      titleInputEl = el;
    },
    registerFindRef: (el) => {
      findInputEl = el;
    },
  };

  return <StudioContext.Provider value={value}>{props.children}</StudioContext.Provider>;
}

export function useStudio(): StudioContextValue {
  const ctx = useContext(StudioContext);
  if (!ctx) throw new Error("useStudio must be used inside StudioProvider");
  return ctx;
}
