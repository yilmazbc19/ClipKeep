import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  createEffect,
  createMemo,
  createSignal,
  For,
  Index,
  onCleanup,
  onMount,
  Show,
} from "solid-js";
import { ClipExpandBody } from "../components/ClipExpandBody";
import { ClipThumbnail } from "../components/ClipThumbnail";
import { ImageRedactModal } from "../components/ImageRedactModal";
import { SfIcon } from "../components/icons/Icons";
import { QrModal } from "../components/QrModal";
import { UpdateModal } from "../components/UpdateModal";
import {
  clearFullClipCache,
  clipNeedsRemoteTextResolution,
  copyResolvedClipFilePaths,
  invalidateClipCache,
  invalidateClipIds,
  resolveFullClipContent,
} from "../lib/clipContentResolver";
import { initI18n, LANGUAGE_STORAGE_KEY, t } from "../lib/i18n";
import {
  applyDocumentAppearance,
  copySensitiveTextToClipboard,
  type DecryptedClipSummary,
  type FolderRecord,
  type FontScaleMode,
  formatIpcError,
  getPopupContext,
  getStorageDiagnostics,
  hidePopup,
  isTauriRuntime,
  type NoteSummaryRecord,
  notesDeleteBlock,
  notesListAll,
  notesReorder,
  notesRestoreTrashed,
  notesToggleBlockChecked,
  notesTogglePin,
  notesTrash,
  notesUpdateBlock,
  notesUpsert,
  type OcrEntityChip,
  openWindow,
  type PasteOutcome,
  type PopupContextSnapshot,
  type PopupSizePreset,
  parseTemplatePromptsRequiredError,
  pasteItem,
  pasteItemBurn,
  previewPopupCustomSize,
  previewPopupMove,
  type QuickActionsSessionSnapshot,
  qrDecodeFromClipboardImage,
  qrDecodeFromScreenSnip,
  queueRunSmartFormFill,
  queueRunTabChain,
  queueStartFromClips,
  queueStartFromNote,
  resizePopupWindow,
  runOcrForClip,
  type StoredOcrPayload,
  type SystemAppearanceConfig,
  savePopupCustomSize,
  savePopupPasteModes,
  savePopupPinnedPosition,
  savePopupQuickSlotNote,
  securityTogglePrivacyBlur,
  setPopupSearchFocus,
  setPopupStickyOpen,
  snippetsList,
  snippetsUpsert,
  stickySessionStart,
  storageClearClips,
  storageCreateFolder,
  storageCreateNoteBlock,
  storageCreateNoteFromClips,
  storageDeleteClip,
  storageDeleteClipsBatch,
  storageListClipsFiltered,
  storageListFolders,
  storageReadNoteBlocks,
  storageReorderFolders,
  storageTogglePin,
  storageUpdateClipText,
  systemDetectBackupPresets,
  systemGetState,
  systemOpenNoteInStudio,
  systemUpdateAppearance,
  type TotpLiveRecord,
  totpListLive,
  totpPasteCode,
  transformsApply,
  transformsCloseQuickActions,
  transformsGetQuickActionsSession,
  triggerColorPicker,
  triggerOcrSnip,
  unlockVault,
} from "../lib/ipc";
import {
  applyQuickTextTransform,
  decodeJwtLocal,
  describeCronLocal,
  evaluateMath,
  evaluateSmartUtility,
  extractDigitsOnlyPhone,
  extractHexColor,
  hexToRgbString,
  isFinanceOrIdentityClip,
  parseDecodedQrKind,
  type QuickTransformKind,
  resolveDynamicVars,
  resolveTemplateVars,
  stripIbanSpaces,
  stripUtm,
  tableToJsonAndSql,
} from "../lib/panomEngines";
import {
  dismissContextNoteSuggestion,
  getLastUsedNoteId,
  isContextNoteSuggestionDismissed,
  pickInitialCategoryId,
  pickInitialNoteIndex,
  recordCategoryUse,
  recordContextNoteUse,
  recordNoteUse,
  setActiveCategoryMemoryProfile,
  sortNotesByContextAndPin,
} from "../lib/popupCategoryMemory";
import {
  evaluateSimpleMath,
  flattenFolderTree,
  fuzzyMatchScore,
  getDirectChildFolders,
  getFolderDescendantIds,
  getFolderPath,
  getFolderRootId,
  parseTableCellsForTabFill,
} from "../lib/smartTextHelpers";
import {
  clearRememberedTemplatePrompts,
  formatTabChainOutcomeMessage,
  isSensitivePromptField,
  prefillTemplatePromptValues,
  rememberTemplatePromptValues,
} from "../lib/templatePrompts";
import {
  applyPalette,
  applyTheme,
  COLOR_PALETTES,
  resolveAppearanceTheme,
  resolveInitialPalette,
  resolveInitialTheme,
  THEME_STORAGE_KEY,
} from "../lib/theme";
import { clearThumbnailCache } from "../lib/thumbnailCache";
import { createSecretPeekController } from "../lib/useSecretPeek";
import {
  DEFAULT_PREVIEW_CATEGORIES,
  DEFAULT_PREVIEW_CLIPS,
  DEFAULT_PREVIEW_NOTES,
  formatClipHeadline,
  formatClipSubline,
  getClipSemanticBadge,
} from "../studio/types";
import { ClipSmartStrip } from "./ClipSmartStrip";
import { QuickActionsPanel } from "./QuickActionsPanel";
import { ShortcutHelpCard } from "./ShortcutHelpCard";

interface PopCategory {
  id: string;
  name: string;
  locked?: boolean;
  parentId?: string | null;
  color?: string | null;
  tone?: string | null;
}

interface PopBlock {
  id: string;
  label: string;
  value: string;
  type: string;
  locked: boolean;
  isChecked?: boolean | null;
}

interface PopNote {
  id: string;
  categoryId: string;
  title: string;
  isLocked: boolean;
  isPinned: boolean;
  domains: string[];
  tags?: string[];
  blocks: PopBlock[];
}

interface PopClip {
  id: string;
  type: string;
  title: string;
  content: string;
  preview: string;
  sourceApp: string;
  sensitivity: string;
  charCount?: number;
  isContentTruncated?: boolean;
  pinned: boolean;
  isLocked?: boolean;
  secretKind?: string | null;
  hasThumbnail?: boolean;
  imageWidth?: number | null;
  imageHeight?: number | null;
  hasOcrText?: boolean;
  ocrPreview?: string | null;
  ocrIsSecret?: boolean;
  ocrEntities?: OcrEntityChip[];
  tableTsv?: string | null;
  tableMarkdown?: string | null;
}

export function MiniPopup() {
  const inTauri = isTauriRuntime();

  const [categories, setCategories] = createSignal<PopCategory[]>(
    inTauri ? [] : DEFAULT_PREVIEW_CATEGORIES,
  );
  const [clips, setClips] = createSignal<PopClip[]>(inTauri ? [] : DEFAULT_PREVIEW_CLIPS);
  const [notes, setNotes] = createSignal<PopNote[]>(inTauri ? [] : DEFAULT_PREVIEW_NOTES);
  const [popupCtx, setPopupCtx] = createSignal<PopupContextSnapshot | null>(null);

  const [activeCatId, setActiveCatId] = createSignal(
    inTauri ? "" : (DEFAULT_PREVIEW_CATEGORIES[0]?.id ?? ""),
  );
  const [openNoteId, setOpenNoteId] = createSignal<string | null>(null);
  const [searchQuery, setSearchQuery] = createSignal("");
  const [vaultUnlocked, setVaultUnlocked] = createSignal(false);
  const [blurOn, setBlurOn] = createSignal(false);
  const [unlockedNoteIds, setUnlockedNoteIds] = createSignal<Record<string, boolean>>({});

  const [clipFilter, setClipFilter] = createSignal<
    "all" | "pinned" | "finance" | "files" | "url" | "image" | "code" | "numbers" | "totp"
  >("all");
  const [kbdHelpOpen, setKbdHelpOpen] = createSignal(false);
  const [altKeyTips, setAltKeyTips] = createSignal(false);
  const [ctxBindSuggestion, setCtxBindSuggestion] = createSignal<{
    ctxKey: string;
    note: PopNote;
  } | null>(null);
  const [quickNoteSnippet, setQuickNoteSnippet] = createSignal("");
  const [inlineEditSnippet, setInlineEditSnippet] = createSignal("");
  const [totps, setTotps] = createSignal<TotpLiveRecord[]>([]);
  const [quickSession, setQuickSession] = createSignal<QuickActionsSessionSnapshot | null>(null);
  const [stickyOpen, setStickyOpen] = createSignal(false);
  const [noteFilter, setNoteFilter] = createSignal<
    "all" | "pinned" | "todo" | "secret" | "context"
  >("all");
  const [peekedBlockIds, setPeekedBlockIds] = createSignal<Record<string, boolean>>({});
  const [undoNoteToast, setUndoNoteToast] = createSignal<{ id: string; title: string } | null>(
    null,
  );
  const peekBlockTimers = new Map<string, ReturnType<typeof setTimeout>>();
  let undoNoteTimer: ReturnType<typeof setTimeout> | undefined;
  const [bulkDelMode, setBulkDelMode] = createSignal(false);
  const [bulkDelIds, setBulkDelIds] = createSignal<string[]>([]);
  const [clearConfirmOpen, setClearConfirmOpen] = createSignal(false);
  const [quickNoteOpen, setQuickNoteOpen] = createSignal(false);
  const [quickNoteFolderId, setQuickNoteFolderId] = createSignal("");
  const [quickNoteTitle, setQuickNoteTitle] = createSignal("");
  const [quickNotePurpose, setQuickNotePurpose] = createSignal("");
  const [quickNoteBody, setQuickNoteBody] = createSignal("");
  const [quickNoteType, setQuickNoteType] = createSignal("text");
  const [quickNotePinned, setQuickNotePinned] = createSignal(false);
  const [quickNoteLocked, setQuickNoteLocked] = createSignal(false);
  const [quickNoteTags, setQuickNoteTags] = createSignal("");
  const [quickNoteDomains, setQuickNoteDomains] = createSignal("");
  const [ptrDragNoteId, setPtrDragNoteId] = createSignal<string | null>(null);
  const [ptrDragDy, setPtrDragDy] = createSignal(0);
  const [popupSize, setPopupSize] = createSignal<PopupSizePreset>("md");
  const [hasCustomSize, setHasCustomSize] = createSignal(false);
  const [popupPinnedPos, setPopupPinnedPos] = createSignal(false);
  const [alwaysPlainPaste, setAlwaysPlainPaste] = createSignal(false);
  const [serialPaste, setSerialPaste] = createSignal(false);
  const [quickSlotNoteIds, setQuickSlotNoteIds] = createSignal<Array<string | null>>([
    null,
    null,
    null,
  ]);
  const [oneTimeEditDraft, setOneTimeEditDraft] = createSignal<{
    text: string;
    isSensitive: boolean;
  } | null>(null);
  const [subcatTreeOpen, setSubcatTreeOpen] = createSignal(false);
  const [subcatCreateOpen, setSubcatCreateOpen] = createSignal(false);
  const [subcatNewName, setSubcatNewName] = createSignal("");
  const [dropShelfItems, setDropShelfItems] = createSignal<
    Array<{ id: string; label: string; text: string }>
  >([]);
  const [appRulesCache, setAppRulesCache] = createSignal<
    Array<{
      processName: string;
      forcePlainPaste?: boolean;
      popupSize?: PopupSizePreset | null;
    }>
  >([]);
  const [appendClipDraft, setAppendClipDraft] = createSignal<{
    content: string;
    isSensitive: boolean;
  } | null>(null);
  const [resizingSize, setResizingSize] = createSignal<{ w: number; h: number } | null>(null);
  const [hoverPreview, setHoverPreview] = createSignal<{ title: string; body: string } | null>(
    null,
  );
  const [dragFolderId, setDragFolderId] = createSignal<string | null>(null);
  const [dropFolderId, setDropFolderId] = createSignal<string | null>(null);
  let popupBodyRef: HTMLDivElement | undefined;
  const [joinSep, setJoinSep] = createSignal<"newline" | "comma" | "bullet">("newline");
  const [inlineEditNoteId, setInlineEditNoteId] = createSignal<string | null>(null);
  const [inlineEditTitle, setInlineEditTitle] = createSignal("");
  const [inlineEditFolderId, setInlineEditFolderId] = createSignal("");
  const [inlineEditPinned, setInlineEditPinned] = createSignal(false);
  const [inlineEditTags, setInlineEditTags] = createSignal("");
  const [inlineEditDomains, setInlineEditDomains] = createSignal("");
  const [inlineEditBlocks, setInlineEditBlocks] = createSignal<PopBlock[]>([]);
  const [editingClipId, setEditingClipId] = createSignal<string | null>(null);
  const [editingClipText, setEditingClipText] = createSignal("");
  const [qrModalPayload, setQrModalPayload] = createSignal<{
    title: string;
    payload: string;
  } | null>(null);
  const [redactClipId, setRedactClipId] = createSignal<string | null>(null);
  let quickNoteTitleRef: HTMLInputElement | undefined;
  let quickNoteBodyRef: HTMLTextAreaElement | undefined;

  const isPopupTextInputEl = (el: EventTarget | Element | null) =>
    el instanceof HTMLInputElement ||
    el instanceof HTMLTextAreaElement ||
    el instanceof HTMLSelectElement;

  const hasActiveInlineEditorOrPrompt = () =>
    inlineEditNoteId() !== null ||
    quickNoteOpen() ||
    editingClipId() !== null ||
    popupPrompt() !== null ||
    unlockModalNote() !== null;

  const syncPopupInputFocusOnBlur = () => {
    setTimeout(() => {
      if (hasActiveInlineEditorOrPrompt()) return;
      if (!isPopupTextInputEl(document.activeElement)) {
        if (inTauri) void setPopupSearchFocus(false);
      }
    }, 0);
  };

  const focusInlineTextareaAtEnd = (containerSelector: string, stillActive: () => boolean) => {
    const applyFocus = () => {
      if (!stillActive()) return;
      const container = document.querySelector(containerSelector) as HTMLElement | null;
      if (!container) return;
      const active = document.activeElement;
      if (active && container.contains(active) && isPopupTextInputEl(active)) return;
      const areas = Array.from(container.querySelectorAll("textarea")) as HTMLTextAreaElement[];
      const targetTa = areas[areas.length - 1];
      if (!targetTa) return;
      targetTa.focus({ preventScroll: false });
      const end = targetTa.value.length;
      targetTa.setSelectionRange?.(end, end);
      targetTa.scrollTop = targetTa.scrollHeight;
      targetTa.scrollIntoView?.({ block: "nearest" });
    };
    const raf =
      typeof requestAnimationFrame === "function"
        ? requestAnimationFrame
        : (fn: FrameRequestCallback) => setTimeout(() => fn(0), 0);
    raf(() => applyFocus());
    if (inTauri) {
      void setPopupSearchFocus(true)
        .then(() => {
          setTimeout(applyFocus, 25);
        })
        .catch(() => {});
    }
  };

  const openInlineQuickNote = () => {
    const active = activeCatId();
    const fallbackFolder = categories().find((cat) => !cat.locked)?.id ?? categories()[0]?.id ?? "";
    setQuickNoteFolderId(
      active && active !== "pano" && categories().some((cat) => cat.id === active)
        ? active
        : fallbackFolder,
    );
    setQuickNoteType("text");
    setQuickNotePinned(false);
    setQuickNoteLocked(false);
    setQuickNoteTags("");
    setQuickNoteDomains("");
    setQuickNoteSnippet("");
    setOpenNoteId(null);
    setInlineEditNoteId(null);
    setQuickNoteOpen(true);
    if (inTauri) void setPopupSearchFocus(true);
    queueMicrotask(() => quickNoteTitleRef?.focus());
  };

  const [selectedIdx, setSelectedIdx] = createSignal(0);
  const [kbdMultiIds, setKbdMultiIds] = createSignal<string[]>([]);
  const [lastUsedNoteId, setLastUsedNoteId] = createSignal<string | null>(null);
  const [storageMaxItems, setStorageMaxItems] = createSignal(100);
  const [popupTotalClips, setPopupTotalClips] = createSignal<number | null>(null);
  const [visiblePopupLimit, setVisiblePopupLimit] = createSignal(60);

  const [clipCtxMenu, setClipCtxMenu] = createSignal<{
    x: number;
    y: number;
    clip: PopClip;
  } | null>(null);
  const [noteCtxMenu, setNoteCtxMenu] = createSignal<{
    x: number;
    y: number;
    note: PopNote;
  } | null>(null);
  const [favCtxMenu, setFavCtxMenu] = createSignal<{
    x: number;
    y: number;
    fav: {
      id: string;
      title: string;
      content: string;
      sensitive: boolean;
      isNote?: boolean;
      note?: PopNote;
    };
  } | null>(null);
  const [slashPaletteOpen, setSlashPaletteOpen] = createSignal(false);
  const [unlockModalNote, setUnlockModalNote] = createSignal<PopNote | null>(null);
  const [unlockPin, setUnlockPin] = createSignal("");
  const [expandedNoteIds, setExpandedNoteIds] = createSignal<Record<string, boolean>>({});
  const [expandedClipIds, setExpandedClipIds] = createSignal<Record<string, boolean>>({});
  const [resolvedClipTexts, setResolvedClipTexts] = createSignal<Record<string, string | null>>({});
  const [popupPrompt, setPopupPrompt] = createSignal<{
    title?: string;
    fields: string[];
    values: Record<string, string>;
    onSubmit: (vals: Record<string, string>, autoEnter?: boolean) => Promise<void>;
  } | null>(null);
  const [toastMsg, setToastMsg] = createSignal<string | null>(null);
  const toast = (msg: string) => {
    setToastMsg(msg);
    setTimeout(() => setToastMsg(null), 2200);
  };

  const peekCtrl = createSecretPeekController({
    onRequireVaultUnlock: () => toast(t("clip.peekVaultLocked")),
    onError: (msg) => toast(msg),
  });

  const [uipiBanner, setUipiBanner] = createSignal<{
    msg: string;
    wipeSecs: number | null;
    targetProcess: string | null;
  } | null>(null);
  let uipiHideTimer: ReturnType<typeof setTimeout> | undefined;
  let uipiCountdownTimer: ReturnType<typeof setInterval> | undefined;
  let uipiSeq = 0;

  const clearUipiBanner = () => {
    ++uipiSeq;
    if (uipiHideTimer) {
      clearTimeout(uipiHideTimer);
      uipiHideTimer = undefined;
    }
    if (uipiCountdownTimer) {
      clearInterval(uipiCountdownTimer);
      uipiCountdownTimer = undefined;
    }
    setUipiBanner(null);
  };

  const scheduleUipiAutoHide = (ms: number, targetSeq = uipiSeq) => {
    if (uipiHideTimer) {
      clearTimeout(uipiHideTimer);
    }
    uipiHideTimer = setTimeout(() => {
      if (targetSeq !== uipiSeq) return;
      hidePopupAndClear();
    }, ms);
  };

  const clearPeekedBlocks = () => {
    for (const tm of peekBlockTimers.values()) clearTimeout(tm);
    peekBlockTimers.clear();
    setPeekedBlockIds({});
  };

  const togglePeekBlock = (blockId: string) => {
    const currentlyShown = Boolean(peekedBlockIds()[blockId]);
    const existing = peekBlockTimers.get(blockId);
    if (existing) {
      clearTimeout(existing);
      peekBlockTimers.delete(blockId);
    }
    if (currentlyShown) {
      setPeekedBlockIds((prev) => {
        const next = { ...prev };
        delete next[blockId];
        return next;
      });
      return;
    }
    setPeekedBlockIds((prev) => ({ ...prev, [blockId]: true }));
    peekBlockTimers.set(
      blockId,
      setTimeout(() => {
        peekBlockTimers.delete(blockId);
        setPeekedBlockIds((prev) => {
          if (!prev[blockId]) return prev;
          const next = { ...prev };
          delete next[blockId];
          return next;
        });
      }, 8000),
    );
  };

  const toggleStickyPopup = (explicit?: boolean) => {
    const next = explicit ?? !stickyOpen();
    setStickyOpen(next);
    if (inTauri) void setPopupStickyOpen(next).catch(() => {});
  };

  const togglePopupPrivacyBlur = () => {
    setBlurOn((b) => !b);
    if (inTauri) void securityTogglePrivacyBlur().catch((err) => toast(formatIpcError(err)));
  };

  const maybeHideAfterAction = async () => {
    if (inTauri && !stickyOpen() && !serialPaste()) {
      await hidePopup();
    }
  };

  const resetTransientPopupState = () => {
    clearUipiBanner();
    peekCtrl.clearAll();
    clearPeekedBlocks();
    if (undoNoteTimer) {
      clearTimeout(undoNoteTimer);
      undoNoteTimer = undefined;
    }
    setUndoNoteToast(null);
    setStickyOpen(false);
    setNoteFilter("all");
    setSearchQuery("");
    setBulkDelMode(false);
    setBulkDelIds([]);
    setClearConfirmOpen(false);
    setQuickNoteOpen(false);
    setQuickNoteTitle("");
    setQuickNotePurpose("");
    setQuickNoteBody("");
    setQuickNoteTags("");
    setQuickNoteDomains("");
    setQuickNotePinned(false);
    setQuickNoteLocked(false);
    setQuickNoteSnippet("");
    setInlineEditNoteId(null);
    setInlineEditSnippet("");
    setKbdHelpOpen(false);
    setCtxBindSuggestion(null);
    setEditingClipId(null);
    setEditingClipText("");
    setPtrDragNoteId(null);
    setPtrDragDy(0);
    setClipCtxMenu(null);
    setNoteCtxMenu(null);
    setFavCtxMenu(null);
    setSlashPaletteOpen(false);
    setExpandedNoteIds({});
    setExpandedClipIds({});
    setResolvedClipTexts({});
    setOpenNoteId(null);
    setKbdMultiIds([]);
    userMovedSelection = false;
    preSearchCaptured = false;
    preSearchSelectedNoteId = null;
    preSearchSelectedIdx = 0;
    applyInitialCategoryAndNoteFocus();
    if (popupPrompt()) {
      setPopupPrompt(null);
      void setPopupSearchFocus(false);
    }
  };

  const hidePopupAndClear = () => {
    if (inTauri && stickyOpen()) {
      void setPopupStickyOpen(false).catch(() => {});
    }
    resetTransientPopupState();
    void hidePopup();
  };

  let catStripRef: HTMLDivElement | undefined;
  let subStripRef: HTMLDivElement | undefined;
  let catRowWrapRef: HTMLDivElement | undefined;
  const [subPointerLeft, setSubPointerLeft] = createSignal(64);
  let searchInputRef: HTMLInputElement | undefined;
  let unlockInputRef: HTMLInputElement | undefined;
  let lastBackendFolders: FolderRecord[] = [];
  let lastBackendClips: DecryptedClipSummary[] = [];
  let userMovedSelection = false;
  let preSearchCaptured = false;
  let preSearchSelectedNoteId: string | null = null;
  let preSearchSelectedIdx = 0;
  const cachedNoteBlocks = new Map<
    string,
    { updatedAt: number; isLocked: boolean; blocks: PopBlock[] }
  >();

  const scrollSelectedIntoView = () => {
    setTimeout(
      () => document.querySelector(".kbd-selected")?.scrollIntoView?.({ block: "nearest" }),
      0,
    );
  };

  const capturePreSearchSelection = () => {
    if (preSearchCaptured || searchQuery().trim().length > 0) return;
    preSearchCaptured = true;
    preSearchSelectedIdx = selectedIdx();
    preSearchSelectedNoteId =
      activeCatId() !== "pano" && !openNoteId()
        ? (visibleCatNotes()[preSearchSelectedIdx]?.id ?? null)
        : null;
  };

  const restorePreSearchSelection = () => {
    if (!preSearchCaptured) return;
    preSearchCaptured = false;
    const targetId = preSearchSelectedNoteId;
    const fallbackIdx = preSearchSelectedIdx;
    preSearchSelectedNoteId = null;
    preSearchSelectedIdx = 0;
    if (targetId && activeCatId() !== "pano") {
      const idx = visibleCatNotes().findIndex((n) => n.id === targetId);
      if (idx >= 0) {
        setSelectedIdx(idx);
        scrollSelectedIntoView();
        return;
      }
    }
    const count = visibleNavCount();
    if (count > 0) {
      setSelectedIdx(Math.min(fallbackIdx, count - 1));
      scrollSelectedIntoView();
    }
  };

  const applyInitialCategoryAndNoteFocus = () => {
    const nextCat = pickInitialCategoryId(categories());
    setActiveCatId(nextCat);
    setLastUsedNoteId(getLastUsedNoteId(nextCat));
    setSelectedIdx(nextCat === "pano" ? 0 : pickInitialNoteIndex(nextCat, visibleCatNotes()));
    scrollActiveCategoryIntoView();
    scrollSelectedIntoView();
  };

  const openUnlockModalForNote = (n: PopNote) => {
    setUnlockPin("");
    setUnlockModalNote(n);
    if (inTauri) void setPopupSearchFocus(true);
    setTimeout(() => unlockInputRef?.focus(), 20);
  };

  const closeUnlockModal = () => {
    setUnlockModalNote(null);
    syncPopupInputFocusOnBlur();
  };

  const scrollActiveCategoryIntoView = () => {
    setTimeout(() => {
      catStripRef?.querySelector(".cat-chip.active")?.scrollIntoView?.({
        block: "nearest",
        inline: "nearest",
      });
    }, 0);
  };

  const formatPopupListsFromCache = () => {
    if (inTauri) {
      const nextCats = lastBackendFolders.map((f) => ({
        id: f.id,
        name: f.name,
        locked: f.isLocked,
        parentId: f.parentId ?? null,
        color: f.color ?? null,
      }));
      setCategories(nextCats);
      if (
        activeCatId() !== "pano" &&
        (!activeCatId() || !nextCats.some((c) => c.id === activeCatId()))
      ) {
        setActiveCatId(pickInitialCategoryId(nextCats));
      }
      if (!userMovedSelection && activeCatId() !== "pano" && activeContextKey()) {
        const ctxNote = notes().find((n) => !isPopNoteLocked(n) && noteMatchesContext(n));
        if (ctxNote && nextCats.some((c) => c.id === ctxNote.categoryId && !c.locked)) {
          setActiveCatId(ctxNote.categoryId);
        }
      }
      setClips(
        lastBackendClips.map((c) => ({
          id: c.id,
          type: c.contentType,
          title: formatClipHeadline(c),
          content: c.ocrPreview || c.preview,
          preview: formatClipSubline(c),
          sourceApp: c.sourceApp ?? "Windows",
          sensitivity: c.sensitivity,
          charCount: c.charCount,
          isContentTruncated: c.isContentTruncated,
          pinned: c.isPinned,
          isLocked: c.isLocked,
          secretKind: c.secretKind ?? null,
          hasThumbnail: c.hasThumbnail,
          imageWidth: c.imageWidth,
          imageHeight: c.imageHeight,
          hasOcrText: c.hasOcrText,
          ocrPreview: c.ocrPreview,
          ocrIsSecret: c.ocrIsSecret,
          ocrEntities: c.ocrEntities,
          tableTsv: c.tableTsv ?? null,
          tableMarkdown: c.tableMarkdown ?? null,
        })),
      );
    } else {
      setCategories(DEFAULT_PREVIEW_CATEGORIES);
      if (
        activeCatId() !== "pano" &&
        (!activeCatId() || !DEFAULT_PREVIEW_CATEGORIES.some((c) => c.id === activeCatId()))
      ) {
        setActiveCatId(DEFAULT_PREVIEW_CATEGORIES[0]?.id ?? "");
      }
    }
  };

  const isPopNoteLocked = (n: PopNote) =>
    n.isLocked && !vaultUnlocked() && !unlockedNoteIds()[n.id];

  const canReadPopBlock = (n: PopNote, b: PopBlock) =>
    !(b.locked && !vaultUnlocked() && !unlockedNoteIds()[n.id]);

  const toggleExpandedNote = (id: string) =>
    setExpandedNoteIds((prev) => ({ ...prev, [id]: !prev[id] }));

  const resolvePopupClipText = (clip: PopClip, forceRetry = false, silent = false) => {
    if (
      clip.sensitivity !== "normal" ||
      clip.isLocked ||
      !clipNeedsRemoteTextResolution(clip) ||
      (!forceRetry && clip.id in resolvedClipTexts())
    ) {
      return;
    }
    if (forceRetry) {
      setResolvedClipTexts((prev) => {
        const next = { ...prev };
        delete next[clip.id];
        return next;
      });
    }
    void resolveFullClipContent(clip, {
      onRequireVaultUnlock: () => {
        if (!silent) toast(t("clip.peekVaultLocked"));
      },
      onError: (msg) => {
        if (!silent) toast(msg);
      },
    }).then((full) => {
      setResolvedClipTexts((prev) => ({ ...prev, [clip.id]: full }));
    });
  };

  const prefetchClipIfFiles = (clip: PopClip) => {
    if (clip.type === "files" && resolvedClipTexts()[clip.id] === undefined) {
      resolvePopupClipText(clip, false, true);
    }
  };

  const toggleExpandedClip = (id: string) => {
    const nextOpen = !expandedClipIds()[id];
    setExpandedClipIds((prev) => ({ ...prev, [id]: nextOpen }));
    if (nextOpen) {
      const clip = clips().find((x) => x.id === id);
      if (clip) {
        resolvePopupClipText(clip, resolvedClipTexts()[id] === null);
      }
    }
  };

  async function refreshPopupTotps(unlocked: boolean) {
    if (!inTauri || !unlocked) {
      setTotps([]);
      return;
    }
    try {
      const list = await totpListLive();
      setTotps(Array.isArray(list) ? list : []);
    } catch {
      // keep clean on locked/transient errors
    }
  }

  async function refreshQuickSession() {
    if (!inTauri) return;
    try {
      const sess = await transformsGetQuickActionsSession();
      setQuickSession(sess.active && sess.text ? sess : null);
    } catch {
      // ignore transient IPC errors
    }
  }

  async function refreshPopupClipsOnly(explicitMax?: number) {
    if (!inTauri) return;
    try {
      const configuredMax = explicitMax ?? storageMaxItems();
      const loadedTarget = Math.min(configuredMax, Math.max(200, visiblePopupLimit()));
      const [backendClips, diag] = await Promise.all([
        storageListClipsFiltered({ limit: loadedTarget, offset: 0 }).catch(() => null),
        getStorageDiagnostics().catch(() => null),
      ]);
      if (diag?.config?.maxHistoryItems) {
        setStorageMaxItems(diag.config.maxHistoryItems);
        setPopupTotalClips(diag.clipboardCount);
      }
      if (backendClips) {
        lastBackendClips = backendClips;
        formatPopupListsFromCache();
      }
    } catch {
      // ignore transient error
    }
  }

  async function hydratePopup() {
    if (!inTauri) return;
    try {
      const requestedInit = Math.min(storageMaxItems(), 200);
      const [ctx, folders, backendNotes, backendClips, diag, qaSess] = await Promise.all([
        getPopupContext().catch(() => null),
        storageListFolders().catch(() => [] as FolderRecord[]),
        notesListAll().catch(() => [] as NoteSummaryRecord[]),
        storageListClipsFiltered({ limit: requestedInit, offset: 0 }).catch(
          () => [] as DecryptedClipSummary[],
        ),
        getStorageDiagnostics().catch(() => null),
        transformsGetQuickActionsSession().catch(() => null),
      ]);

      if (ctx) {
        setPopupCtx(ctx);
        if (ctx.searchFocusActive && document.activeElement !== searchInputRef) {
          setTimeout(() => popupBodyRef?.focus({ preventScroll: true }), 15);
        }
      }
      const isUnlocked = diag ? diag.vaultUnlocked : vaultUnlocked();
      if (diag) {
        setVaultUnlocked(diag.vaultUnlocked);
        setPopupTotalClips(diag.clipboardCount);
      }
      setQuickSession(qaSess?.active && qaSess.text ? qaSess : null);
      void refreshPopupTotps(isUnlocked || !(diag?.vaultConfigured ?? true));

      const diagMax = diag?.config?.maxHistoryItems;
      const effectiveMax = typeof diagMax === "number" && diagMax > 0 ? diagMax : 100;
      setStorageMaxItems(effectiveMax);
      const targetSlice = Math.min(effectiveMax, Math.max(200, visiblePopupLimit()));
      const hydratedClips =
        targetSlice !== requestedInit
          ? await storageListClipsFiltered({ limit: targetSlice, offset: 0 }).catch(
              () => backendClips,
            )
          : backendClips;

      const detectedProfileId = backendNotes.find((n) => Boolean(n.profileId))?.profileId;
      if (detectedProfileId) setActiveCategoryMemoryProfile(detectedProfileId);

      lastBackendFolders = folders;
      lastBackendClips = hydratedClips;
      formatPopupListsFromCache();

      const mappedNotes: PopNote[] = await Promise.all(
        backendNotes.map(async (n) => {
          const cached = cachedNoteBlocks.get(n.id);
          let resolvedBlocks: PopBlock[];
          if (
            cached &&
            cached.updatedAt === n.updatedAt &&
            cached.isLocked === n.isLocked &&
            (!n.isLocked || vaultUnlocked() || unlockedNoteIds()[n.id])
          ) {
            resolvedBlocks = cached.blocks;
          } else {
            const blks = await storageReadNoteBlocks(n.id).catch(() => []);
            resolvedBlocks =
              blks.length > 0
                ? blks.map((b) => ({
                    id: b.id,
                    label: b.label ?? t("sidebar.contentBlockLabel"),
                    value: b.content,
                    type: b.blockType,
                    locked: b.isLocked,
                    isChecked: b.isChecked ?? null,
                  }))
                : [
                    {
                      id: `b-${n.id}`,
                      label: t("sidebar.contentBlockLabel"),
                      value: n.preview ?? "",
                      type: "text",
                      locked: n.isLocked,
                      isChecked: null,
                    },
                  ];
            cachedNoteBlocks.set(n.id, {
              updatedAt: n.updatedAt,
              isLocked: n.isLocked,
              blocks: resolvedBlocks,
            });
          }
          return {
            id: n.id,
            categoryId: n.folderId ?? folders[0]?.id ?? "genel",
            title: n.title,
            isLocked: n.isLocked,
            isPinned: Boolean(n.isPinned),
            domains: n.targetDomains ?? [],
            tags: n.tags ?? [],
            blocks: resolvedBlocks,
          };
        }),
      );
      setNotes(mappedNotes);
      setLastUsedNoteId(getLastUsedNoteId(activeCatId()));
      if (!userMovedSelection && !openNoteId() && !isSearchActive() && activeCatId() !== "pano") {
        setSelectedIdx(pickInitialNoteIndex(activeCatId(), visibleCatNotes()));
        scrollSelectedIntoView();
      }
    } catch {
      // ignore transient IPC error during popup open
    }
  }

  let latestAppearanceCfg: SystemAppearanceConfig | null = null;
  let resizeHudTimer: number | undefined;
  let resizeSaveTimer: number | undefined;
  let moveSyncTimer: number | undefined;
  let hoverPreviewTimer: number | undefined;

  const clearHoverPreview = () => {
    if (hoverPreviewTimer !== undefined) {
      window.clearTimeout(hoverPreviewTimer);
      hoverPreviewTimer = undefined;
    }
    setHoverPreview(null);
  };

  const scheduleHoverPreview = (n: PopNote) => {
    clearHoverPreview();
    if (isPopNoteLocked(n) || openNoteId() || inlineEditNoteId()) return;
    const defaultLabel = t("sidebar.contentBlockLabel").trim().toLowerCase();
    const genericDefaults = new Set(["", "içerik", "content", "alan", "field", defaultLabel]);
    const purposes: string[] = [];
    for (const b of n.blocks) {
      if (!canReadPopBlock(n, b)) continue;
      const lbl = (b.label ?? "").trim();
      if (!lbl || genericDefaults.has(lbl.toLowerCase())) continue;
      if (!purposes.includes(lbl)) purposes.push(lbl);
    }
    if (purposes.length === 0) return;
    const summary = purposes.join(" · ");
    hoverPreviewTimer = window.setTimeout(() => {
      hoverPreviewTimer = undefined;
      if (isPopNoteLocked(n) || openNoteId() || inlineEditNoteId()) return;
      setHoverPreview({ title: n.title, body: summary });
    }, 1000);
  };

  const togglePinPopupPosition = async () => {
    const nextPinned = !popupPinnedPos();
    setPopupPinnedPos(nextPinned);
    try {
      const saved = await savePopupPinnedPosition(nextPinned);
      applyPopupAppearance(saved);
      toast(nextPinned ? t("popup.pinPosOnToast") : t("popup.pinPosOffToast"));
    } catch (err) {
      setPopupPinnedPos(!nextPinned);
      toast(formatIpcError(err));
    }
  };

  const stepPopupHeight = (deltaH: number) => {
    const curW = Math.round(
      Math.max(
        300,
        Math.min(760, window.innerWidth || latestAppearanceCfg?.popupCustomWidth || 380),
      ),
    );
    const curH = Math.round(
      Math.max(
        320,
        Math.min(860, window.innerHeight || latestAppearanceCfg?.popupCustomHeight || 460),
      ),
    );
    const nextH = Math.round(Math.max(320, Math.min(860, curH + deltaH)));
    setResizingSize({ w: curW, h: nextH });
    if (resizeHudTimer !== undefined) window.clearTimeout(resizeHudTimer);
    resizeHudTimer = window.setTimeout(() => {
      resizeHudTimer = undefined;
      setResizingSize(null);
    }, 900);
    if (inTauri) {
      void previewPopupCustomSize(curW, nextH).catch(() => {});
      if (resizeSaveTimer !== undefined) window.clearTimeout(resizeSaveTimer);
      resizeSaveTimer = window.setTimeout(() => {
        resizeSaveTimer = undefined;
        void savePopupCustomSize(curW, nextH)
          .then((saved) => applyPopupAppearance(saved))
          .catch(() => {});
      }, 220);
    } else {
      void savePopupCustomSize(curW, nextH)
        .then((saved) => applyPopupAppearance(saved))
        .catch(() => {});
    }
  };

  const cycleFontScale = async (nextScale: FontScaleMode) => {
    const baseCfg: SystemAppearanceConfig = latestAppearanceCfg ?? {
      theme: resolveInitialTheme(),
      backdrop: "mica",
      opacity: 96,
      autostartMinimized: false,
      trayDoubleClick: "popup",
      autoProfileSwitch: true,
      fontScale: "md",
    };
    const optimistic: SystemAppearanceConfig = { ...baseCfg, fontScale: nextScale };
    latestAppearanceCfg = optimistic;
    applyDocumentAppearance(optimistic);
    toast(t("popup.fontZoomToast", { scale: nextScale.toUpperCase() }));
    try {
      const saved = await systemUpdateAppearance(optimistic);
      applyPopupAppearance(saved);
    } catch {
      // keep optimistic feedback if offline/preview
    }
  };

  const handlePopupWheelZoom = (ev: WheelEvent) => {
    if (!ev.ctrlKey || ev.altKey || ev.metaKey) return;
    ev.preventDefault();
    const order: FontScaleMode[] = ["sm", "md", "lg"];
    const cur = latestAppearanceCfg?.fontScale ?? "md";
    const idx = order.indexOf(cur);
    const dir = ev.deltaY < 0 ? 1 : -1;
    const nextIdx = Math.max(0, Math.min(order.length - 1, (idx >= 0 ? idx : 1) + dir));
    const nextScale = order[nextIdx];
    if (nextScale === cur && latestAppearanceCfg) return;
    void cycleFontScale(nextScale);
  };

  const toggleAlwaysPlainPaste = async () => {
    const next = !alwaysPlainPaste();
    setAlwaysPlainPaste(next);
    try {
      const saved = await savePopupPasteModes(next, undefined);
      applyPopupAppearance(saved);
      toast(next ? t("popup.alwaysPlainOnToast") : t("popup.alwaysPlainOffToast"));
    } catch (err) {
      setAlwaysPlainPaste(!next);
      toast(formatIpcError(err));
    }
  };

  const toggleSerialPaste = async () => {
    const next = !serialPaste();
    setSerialPaste(next);
    try {
      const saved = await savePopupPasteModes(undefined, next);
      applyPopupAppearance(saved);
      toast(next ? t("popup.serialPasteOnToast") : t("popup.serialPasteOffToast"));
    } catch (err) {
      setSerialPaste(!next);
      toast(formatIpcError(err));
    }
  };

  const appendClipToExistingNote = async (targetNote: PopNote) => {
    const draft = appendClipDraft();
    if (!draft) return;
    setAppendClipDraft(null);
    try {
      if (inTauri) {
        await storageCreateNoteBlock({
          noteId: targetNote.id,
          title: targetNote.title,
          blockType: draft.isSensitive ? "secret" : "text",
          label: t("sidebar.contentBlockLabel"),
          content: draft.content,
          isLocked: draft.isSensitive,
        });
        cachedNoteBlocks.delete(targetNote.id);
        await hydratePopup();
      } else {
        setNotes((prev) =>
          prev.map((n) =>
            n.id === targetNote.id
              ? {
                  ...n,
                  blocks: [
                    ...n.blocks,
                    {
                      id: `pblk-${Date.now()}`,
                      label: t("sidebar.contentBlockLabel"),
                      value: draft.content,
                      type: draft.isSensitive ? "secret" : "text",
                      locked: draft.isSensitive,
                    },
                  ],
                }
              : n,
          ),
        );
      }
      toast(t("popup.appendToNoteSuccess", { title: targetNote.title }));
    } catch (err) {
      toast(formatIpcError(err));
    }
  };

  const assignNoteQuickSlot = async (slot: number, note: PopNote) => {
    const already = quickSlotNoteIds()[slot] === note.id;
    const nextId = already ? null : note.id;
    try {
      const saved = await savePopupQuickSlotNote(slot, nextId);
      applyPopupAppearance(saved);
      toast(
        nextId
          ? t("popup.quickSlotAssignedToast", { title: note.title, slot: String(slot + 1) })
          : t("popup.quickSlotClearedToast", { slot: String(slot + 1) }),
      );
    } catch (err) {
      toast(formatIpcError(err));
    }
  };

  const matchedAppRule = createMemo(() => {
    const proc = (popupCtx()?.targetDecision?.processName ?? "").trim().toLowerCase();
    if (!proc) return null;
    return (
      appRulesCache().find((r) => {
        const rp = r.processName.trim().toLowerCase();
        return rp && (proc === rp || proc.endsWith(`\\${rp}`));
      }) ?? null
    );
  });

  const effectivePlainPaste = () =>
    alwaysPlainPaste() || Boolean(matchedAppRule()?.forcePlainPaste);

  const openOneTimeEditModal = (text: string, isSensitive: boolean) => {
    setOneTimeEditDraft({ text, isSensitive });
  };

  const liveCalcMatch = createMemo(() => {
    const q = searchQuery().trim();
    if (q) {
      const res = evaluateSimpleMath(q);
      if (res !== null) return { expr: q, val: res };
    }
    const topClip = clips()[0];
    if (topClip && !topClip.isLocked && topClip.type !== "image" && topClip.type !== "files") {
      const raw = (resolvedClipTexts()[topClip.id] ?? topClip.content).trim();
      const res = evaluateSimpleMath(raw);
      if (res !== null) return { expr: raw, val: res };
    }
    return null;
  });

  const startPopupWindowDrag = (ev: PointerEvent) => {
    if (ev.button !== 0) return;
    ev.preventDefault();
    let lastX = ev.screenX;
    let lastY = ev.screenY;
    let moved = false;
    const onMove = (me: PointerEvent) => {
      const dx = me.screenX - lastX;
      const dy = me.screenY - lastY;
      if (dx === 0 && dy === 0) return;
      lastX = me.screenX;
      lastY = me.screenY;
      moved = true;
      const dpr = window.devicePixelRatio || 1;
      void previewPopupMove(dx * dpr, dy * dpr).catch(() => {});
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
      if (moved) {
        setPopupPinnedPos(true);
        void savePopupPinnedPosition(true)
          .then((saved) => {
            applyPopupAppearance(saved);
            toast(t("popup.pinPosOnToast"));
          })
          .catch(() => {});
      }
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
  };

  const applyPopupAppearance = (cfg: SystemAppearanceConfig) => {
    latestAppearanceCfg = cfg;
    applyDocumentAppearance(cfg);
    if (cfg.popupSize === "sm" || cfg.popupSize === "md" || cfg.popupSize === "lg") {
      setPopupSize(cfg.popupSize);
    }
    setHasCustomSize(
      typeof cfg.popupCustomWidth === "number" && typeof cfg.popupCustomHeight === "number",
    );
    setPopupPinnedPos(Boolean(cfg.popupPinnedPosition));
    setAlwaysPlainPaste(Boolean(cfg.popupAlwaysPlainPaste));
    setSerialPaste(Boolean(cfg.popupSerialPaste));
    if (Array.isArray(cfg.popupQuickSlotNoteIds)) {
      setQuickSlotNoteIds([
        cfg.popupQuickSlotNoteIds[0] ?? null,
        cfg.popupQuickSlotNoteIds[1] ?? null,
        cfg.popupQuickSlotNoteIds[2] ?? null,
      ]);
    }
    if (cfg.theme === "light" || cfg.theme === "dark") {
      applyTheme(cfg.theme, true, false);
    }
  };

  onMount(() => {
    initI18n();
    createEffect(() => {
      document.title = t("win.popupTitle");
    });
    document.documentElement.classList.add("popup-window");
    document.body.classList.add("popup-window");
    applyTheme(resolveInitialTheme(), false, false);
    applyDocumentAppearance();
    void hydratePopup();
    if (inTauri) {
      void systemGetState()
        .then((sys) => {
          applyPopupAppearance(sys.appearance);
          if (Array.isArray(sys.appRules)) setAppRulesCache(sys.appRules);
        })
        .catch(() => {});
    }

    const unlisteners: UnlistenFn[] = [];
    if (inTauri) {
      void Promise.all([
        listen("panom://popup-context-refresh", () => {
          resetTransientPopupState();
          setTimeout(() => popupBodyRef?.focus({ preventScroll: true }), 15);
          void hydratePopup();
        }),
        listen("panom://popup-hidden", () => {
          resetTransientPopupState();
        }),
        listen("panom://popup-focus-search", () => {
          setTimeout(() => searchInputRef?.focus(), 20);
        }),
        listen<boolean>("panom://theme-changed", (ev) => {
          applyTheme(resolveAppearanceTheme(ev.payload ? "dark" : "light"), false, false);
        }),
        listen<SystemAppearanceConfig | null>("panom://appearance-updated", (ev) => {
          if (ev.payload && typeof ev.payload === "object" && "theme" in ev.payload) {
            applyPopupAppearance(ev.payload);
          }
        }),
        listen("panom://language-changed", () => {
          queueMicrotask(() => formatPopupListsFromCache());
        }),
        listen<{ slotIndex: number; plainTextOnly?: boolean; withEnter?: boolean }>(
          "panom://popup-quick-slot",
          (ev) => {
            const p = ev.payload;
            if (!p || clipCtxMenu() || noteCtxMenu() || unlockModalNote()) return;
            const count = visibleNavCount();
            if (p.slotIndex >= 0 && p.slotIndex < count) {
              void triggerNavIndex(p.slotIndex, {
                plainTextOnly: Boolean(p.plainTextOnly),
                autoEnter: Boolean(p.withEnter),
              });
            }
          },
        ),
        listen<{
          action:
            | "arrowUp"
            | "arrowDown"
            | "resizeShorter"
            | "resizeTaller"
            | "shiftArrowUp"
            | "shiftArrowDown"
            | "prevCategory"
            | "nextCategory"
            | "switchTab"
            | "copySelected"
            | "quickEdit"
            | "jumpCategory"
            | "home"
            | "end"
            | "back"
            | "togglePeek"
            | "togglePin"
            | "trash"
            | "saveNote"
            | "pasteAll"
            | "tabChain"
            | "confirm";
          plainTextOnly?: boolean;
          withEnter?: boolean;
          slotIndex?: number;
        }>("panom://popup-nav-key", (ev) => {
          const p = ev.payload;
          if (!p) return;
          handlePopupNavAction(p.action, {
            plainTextOnly: Boolean(p.plainTextOnly),
            autoEnter: Boolean(p.withEnter),
            slotIndex: p.slotIndex,
          });
        }),
        listen<{ config?: { maxHistoryItems?: number }; clipboardCount?: number } | null>(
          "panom://storage-config-updated",
          (ev) => {
            const nextMax = ev.payload?.config?.maxHistoryItems;
            if (typeof nextMax === "number" && nextMax > 0) {
              setStorageMaxItems(nextMax);
              void refreshPopupClipsOnly(nextMax);
            }
          },
        ),
        listen<boolean>("panom://privacy-blur-changed", (ev) => setBlurOn(Boolean(ev.payload))),
        listen("panom://vault-locked", () => {
          peekCtrl.clearAll();
          clearRememberedTemplatePrompts();
          clearThumbnailCache();
          clearFullClipCache();
          cachedNoteBlocks.clear();
          setVaultUnlocked(false);
          resetTransientPopupState();
          setUnlockedNoteIds({});
          setOpenNoteId(null);
          setTotps([]);
          void hydratePopup();
        }),
        listen("panom://notes-updated", () => {
          cachedNoteBlocks.clear();
          void hydratePopup();
        }),
        listen<{ profileId?: string } | null>("panom://profile-changed", (ev) => {
          clearFullClipCache();
          cachedNoteBlocks.clear();
          if (ev.payload?.profileId) {
            setActiveCategoryMemoryProfile(ev.payload.profileId);
          }
          resetTransientPopupState();
          void hydratePopup();
        }),
        listen("panom://clipboard-updated", () => void refreshPopupClipsOnly()),
        listen("panom://clipboard-expired", () => {
          clearFullClipCache();
          void refreshPopupClipsOnly();
        }),
        listen("panom://clipboard-secret-wiped", () => {
          clearFullClipCache();
          void refreshPopupClipsOnly();
        }),
        listen("panom://ocr-snip-finished", () => void hydratePopup()),
        listen("panom://quick-actions-open", () => void refreshQuickSession()),
        listen("panom://totp-updated", () => void refreshPopupTotps(vaultUnlocked())),
        listen("tauri://move", () => {
          if (!popupPinnedPos()) return;
          if (moveSyncTimer !== undefined) window.clearTimeout(moveSyncTimer);
          moveSyncTimer = window.setTimeout(() => {
            moveSyncTimer = undefined;
            if (!popupPinnedPos()) return;
            void savePopupPinnedPosition(true)
              .then((saved) => applyPopupAppearance(saved))
              .catch(() => {});
          }, 320);
        }),
      ]).then((fns) => unlisteners.push(...fns));
    }

    const totpTimer = setInterval(() => {
      if (totps().length === 0) return;
      let needsSync = false;
      setTotps((prev) =>
        prev.map((item) => {
          const nextRem = item.remainingSecs - 1;
          if (nextRem <= 0) {
            needsSync = true;
            return { ...item, remainingSecs: 0 };
          }
          return { ...item, remainingSecs: nextRem };
        }),
      );
      if (needsSync && inTauri) {
        void refreshPopupTotps(vaultUnlocked());
      }
    }, 1000);

    const handleBackNavigation = () => {
      if (kbdHelpOpen()) {
        setKbdHelpOpen(false);
      } else if (popupPrompt()) {
        setPopupPrompt(null);
        if (inTauri) void setPopupSearchFocus(false);
      } else if (favCtxMenu()) setFavCtxMenu(null);
      else if (noteCtxMenu()) setNoteCtxMenu(null);
      else if (clipCtxMenu()) setClipCtxMenu(null);
      else if (unlockModalNote()) closeUnlockModal();
      else if (quickSession()) {
        setQuickSession(null);
        void transformsCloseQuickActions().catch(() => {});
      } else if (bulkDelMode()) {
        setBulkDelMode(false);
        setBulkDelIds([]);
      } else if (clearConfirmOpen()) {
        setClearConfirmOpen(false);
      } else if (quickNoteOpen()) {
        setQuickNoteOpen(false);
        syncPopupInputFocusOnBlur();
      } else if (inlineEditNoteId()) {
        setInlineEditNoteId(null);
        setInlineEditSnippet("");
        syncPopupInputFocusOnBlur();
      } else if (editingClipId()) {
        setEditingClipId(null);
        setEditingClipText("");
        syncPopupInputFocusOnBlur();
      } else if (kbdMultiIds().length > 0) {
        setKbdMultiIds([]);
      } else if (openNoteId()) {
        setOpenNoteId(null);
      } else if (subcatTreeOpen()) {
        setSubcatTreeOpen(false);
      } else if (subcatCreateOpen()) {
        setSubcatCreateOpen(false);
        setSubcatNewName("");
        syncPopupInputFocusOnBlur();
      } else if (searchQuery().trim().length > 0 || document.activeElement === searchInputRef) {
        setSearchQuery("");
        searchInputRef?.blur();
        popupBodyRef?.focus({ preventScroll: true });
        restorePreSearchSelection();
      } else {
        const curCat = categories().find((c) => c.id === activeCatId());
        if (curCat?.parentId) {
          setActiveCatId(curCat.parentId);
          setSelectedIdx(0);
          return;
        }
        hidePopupAndClear();
      }
    };

    const switchCategory = (delta: -1 | 1) => {
      const rootCats = categories().filter((c) => !c.parentId);
      const order = [...rootCats.map((c) => c.id), "pano"];
      if (order.length === 0) return;
      const curKey =
        activeCatId() === "pano" ? "pano" : getFolderRootId(categories(), activeCatId());
      const curIdx = order.indexOf(curKey);
      const nextIdx = curIdx < 0 ? 0 : (curIdx + delta + order.length) % order.length;
      const nextId = order[nextIdx];
      if (!nextId) return;
      setOpenNoteId(null);
      setKbdMultiIds([]);
      setSubcatTreeOpen(false);
      if (noteFilter() !== "all") setNoteFilter("all");
      userMovedSelection = true;
      setActiveCatId(nextId);
      setLastUsedNoteId(getLastUsedNoteId(nextId));
      setSelectedIdx(0);
      recordCategoryUse(nextId, 0.25);
      scrollActiveCategoryIntoView();
    };

    const getSelectedNote = (): PopNote | null => {
      const on = openNoteObj();
      if (on) return on;
      const idx = selectedIdx();
      if (isSearchActive()) {
        const m = searchMatches()[idx];
        return m?.kind === "note" ? m.item : null;
      }
      if (activeCatId() !== "pano") {
        return visibleCatNotes()[idx] ?? null;
      }
      return null;
    };

    const getSelectedClip = (): PopClip | null => {
      const idx = selectedIdx();
      if (isSearchActive()) {
        const m = searchMatches()[idx];
        return m?.kind === "clip" ? m.item : null;
      }
      if (activeCatId() === "pano" && clipFilter() !== "totp") {
        return renderedVisibleClips()[idx] ?? null;
      }
      return null;
    };

    const getNavItemIdAt = (idx: number): string | null => {
      if (openNoteObj()) return null;
      if (isSearchActive()) {
        const m = searchMatches()[idx];
        return m ? m.item.id : null;
      }
      if (activeCatId() === "pano") {
        return clipFilter() === "totp"
          ? (totps()[idx]?.id ?? null)
          : (renderedVisibleClips()[idx]?.id ?? null);
      }
      return visibleCatNotes()[idx]?.id ?? null;
    };

    const extendKbdMultiSelection = (delta: 1 | -1, count: number) => {
      if (count <= 0 || openNoteObj()) return;
      const curId = getNavItemIdAt(selectedIdx());
      const nextIdx = (selectedIdx() + delta + count) % count;
      const nextId = getNavItemIdAt(nextIdx);
      setKbdMultiIds((prev) => {
        const s = new Set(prev);
        if (curId) s.add(curId);
        if (nextId) s.add(nextId);
        return Array.from(s);
      });
      userMovedSelection = true;
      setSelectedIdx(nextIdx);
      scrollSelectedIntoView();
    };

    const triggerKbdMultiPaste = async (opts?: {
      plainTextOnly?: boolean;
      autoEnter?: boolean;
    }): Promise<boolean> => {
      const ids = kbdMultiIds();
      if (ids.length <= 1 || openNoteObj()) return false;
      const idSet = new Set(ids);
      const parts: string[] = [];
      let hasSecret = false;
      if (activeCatId() === "pano" && !isSearchActive()) {
        for (const c of renderedVisibleClips()) {
          if (!idSet.has(c.id)) continue;
          if (c.isLocked && !vaultUnlocked()) continue;
          if (c.sensitivity !== "normal") hasSecret = true;
          if (c.content) parts.push(c.content);
        }
      } else {
        const pool = isSearchActive()
          ? searchMatches()
              .filter((m): m is { kind: "note"; item: PopNote } => m.kind === "note")
              .map((m) => m.item)
          : visibleCatNotes();
        for (const n of pool) {
          if (!idSet.has(n.id) || isPopNoteLocked(n)) continue;
          const readable = n.blocks.filter((b) => canReadPopBlock(n, b));
          if (readable.some((b) => b.locked || b.type === "secret")) hasSecret = true;
          const txt = readable.map((b) => b.value).join("\n");
          if (txt) parts.push(txt);
        }
      }
      if (parts.length === 0) return false;
      setKbdMultiIds([]);
      await pasteIntoTarget(parts.join("\n"), hasSecret, undefined, undefined, opts);
      return true;
    };

    const handlePopupNavAction = (
      action:
        | "arrowUp"
        | "arrowDown"
        | "resizeShorter"
        | "resizeTaller"
        | "shiftArrowUp"
        | "shiftArrowDown"
        | "prevCategory"
        | "nextCategory"
        | "switchTab"
        | "copySelected"
        | "quickEdit"
        | "jumpCategory"
        | "home"
        | "end"
        | "back"
        | "togglePeek"
        | "togglePin"
        | "trash"
        | "saveNote"
        | "pasteAll"
        | "tabChain"
        | "confirm",
      opts?: { plainTextOnly?: boolean; autoEnter?: boolean; slotIndex?: number },
    ) => {
      if (action === "resizeShorter") {
        stepPopupHeight(-30);
        return;
      }
      if (action === "resizeTaller") {
        stepPopupHeight(30);
        return;
      }
      if (action === "back") {
        handleBackNavigation();
        return;
      }
      if (clipCtxMenu() || noteCtxMenu() || unlockModalNote()) return;
      if (action === "prevCategory") {
        switchCategory(-1);
        return;
      }
      if (action === "nextCategory") {
        switchCategory(1);
        return;
      }
      if (action === "jumpCategory") {
        const idx = opts?.slotIndex ?? -1;
        const target = categories()[idx];
        if (!target) return;
        userMovedSelection = true;
        setOpenNoteId(null);
        setKbdMultiIds([]);
        if (noteFilter() !== "all") setNoteFilter("all");
        setActiveCatId(target.id);
        setLastUsedNoteId(getLastUsedNoteId(target.id));
        setSelectedIdx(pickInitialNoteIndex(target.id, visibleCatNotes()));
        recordCategoryUse(target.id, 0.25);
        scrollActiveCategoryIntoView();
        scrollSelectedIntoView();
        return;
      }
      if (action === "quickEdit") {
        if (openNoteObj()) return;
        const n = getSelectedNote();
        if (n) {
          toggleInlineNoteEdit(n);
          return;
        }
        const c = getSelectedClip();
        if (c) void startInlineClipEdit(c);
        return;
      }
      if (action === "switchTab") {
        userMovedSelection = true;
        setOpenNoteId(null);
        setKbdMultiIds([]);
        if (noteFilter() !== "all") setNoteFilter("all");
        if (activeCatId() === "pano") {
          const preferred = pickInitialCategoryId(categories());
          const nextCat = preferred === "pano" ? (categories()[0]?.id ?? "") : preferred;
          setActiveCatId(nextCat);
          setLastUsedNoteId(getLastUsedNoteId(nextCat));
          setSelectedIdx(pickInitialNoteIndex(nextCat, visibleCatNotes()));
        } else {
          setActiveCatId("pano");
          setLastUsedNoteId(null);
          setSelectedIdx(0);
        }
        scrollActiveCategoryIntoView();
        scrollSelectedIntoView();
        return;
      }
      if (action === "copySelected") {
        const on = openNoteObj();
        if (on) {
          const blk = on.blocks[selectedIdx()];
          if (blk) {
            if (!canReadPopBlock(on, blk)) {
              openUnlockModalForNote(on);
            } else {
              void copyTextOnlyToClipboard(blk.value, blk.locked || blk.type === "secret");
            }
          }
          return;
        }
        if (isSearchActive()) {
          const m = searchMatches()[selectedIdx()];
          if (!m) return;
          if (m.kind === "clip") {
            void copyTextOnlyToClipboard(m.item.content, m.item.sensitivity !== "normal");
          } else if (m.kind === "totp") {
            void copyTextOnlyToClipboard(m.item.code, true);
          } else {
            void copyNoteAllToClipboardOnly(m.item);
          }
          return;
        }
        if (activeCatId() === "pano") {
          if (clipFilter() === "totp") {
            const rec = totps()[selectedIdx()];
            if (rec) void copyTextOnlyToClipboard(rec.code, true);
            return;
          }
          const c = renderedVisibleClips()[selectedIdx()];
          if (c) void copyTextOnlyToClipboard(c.content, c.sensitivity !== "normal");
          return;
        }
        const n = visibleCatNotes()[selectedIdx()];
        if (n) void copyNoteAllToClipboardOnly(n);
        return;
      }
      if (action === "togglePeek") {
        const on = openNoteObj();
        if (on) {
          const blk = on.blocks[selectedIdx()];
          if (blk) {
            if (!canReadPopBlock(on, blk)) {
              openUnlockModalForNote(on);
            } else {
              togglePeekBlock(blk.id);
            }
          }
          return;
        }
        const n = getSelectedNote();
        if (n) {
          if (isPopNoteLocked(n)) {
            openUnlockModalForNote(n);
            return;
          }
          setExpandedNoteIds((prev) => ({ ...prev, [n.id]: !prev[n.id] }));
          return;
        }
        const c = getSelectedClip();
        if (c) {
          setExpandedClipIds((prev) => ({ ...prev, [c.id]: !prev[c.id] }));
        }
        return;
      }
      if (action === "togglePin") {
        const n = getSelectedNote();
        if (n) {
          void togglePinPopupNote(n);
          return;
        }
        const c = getSelectedClip();
        if (c) void togglePinPopupClip(c);
        return;
      }
      if (action === "trash") {
        const n = getSelectedNote();
        if (n) {
          void trashPopupNoteWithUndo(n);
          return;
        }
        const c = getSelectedClip();
        if (c && inTauri) {
          void storageDeleteClip(c.id)
            .then(() => refreshPopupClipsOnly())
            .catch((e) => toast(formatIpcError(e)));
        }
        return;
      }
      if (action === "saveNote") {
        const c = getSelectedClip();
        if (c && inTauri) {
          const preferred = pickInitialCategoryId(categories());
          const targetFolderId =
            preferred && preferred !== "pano" ? preferred : (categories()[0]?.id ?? null);
          const targetFolderName =
            categories().find((cat) => cat.id === targetFolderId)?.name ??
            t("popup.quickNoteShortBtn");
          void storageCreateNoteFromClips({ clipIds: [c.id], folderId: targetFolderId })
            .then(async () => {
              if (targetFolderId) recordCategoryUse(targetFolderId, 0.5);
              await hydratePopup();
              toast(
                t("popup.clipDroppedFolderToast", {
                  folder: targetFolderName,
                }),
              );
            })
            .catch((e) => toast(formatIpcError(e)));
        }
        return;
      }
      if (action === "pasteAll") {
        const n = getSelectedNote();
        if (n) void pasteAllFromPopupNote(n);
        return;
      }
      if (action === "tabChain") {
        const n = getSelectedNote();
        if (n) void startQueueFromPopupNote(n);
        return;
      }

      const count = visibleNavCount();
      if (count <= 0) return;
      if (action === "arrowDown") moveSelection(1, count);
      else if (action === "arrowUp") moveSelection(-1, count);
      else if (action === "shiftArrowDown") extendKbdMultiSelection(1, count);
      else if (action === "shiftArrowUp") extendKbdMultiSelection(-1, count);
      else if (action === "home") setSelectionEdge(0);
      else if (action === "end") setSelectionEdge(count - 1);
      else if (action === "confirm") {
        if (kbdMultiIds().length > 1) {
          void triggerKbdMultiPaste(opts);
          return;
        }
        void triggerNavIndex(selectedIdx(), opts);
      }
    };

    const moveSelection = (delta: 1 | -1, count: number) => {
      if (kbdMultiIds().length > 0) setKbdMultiIds([]);
      userMovedSelection = true;
      setSelectedIdx((i) => (i + delta + count) % count);
      scrollSelectedIntoView();
    };

    const setSelectionEdge = (idx: number) => {
      userMovedSelection = true;
      setSelectedIdx(idx);
      scrollSelectedIntoView();
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.altKey && e.key.toLowerCase() === "b") {
        e.preventDefault();
        togglePopupPrivacyBlur();
        return;
      }
      if (e.key === "Escape") {
        handleBackNavigation();
        return;
      }
      if (clipCtxMenu() || noteCtxMenu() || unlockModalNote()) return;

      const searchFocused = document.activeElement === searchInputRef;
      const inputFocused =
        isPopupTextInputEl(document.activeElement) || isPopupTextInputEl(e.target);
      const nonSearchInputFocused = inputFocused && !searchFocused;
      if (nonSearchInputFocused) return;

      if (
        (e.key === "F1" || e.key === "?" || (e.key === "/" && e.shiftKey)) &&
        !inputFocused &&
        !e.ctrlKey &&
        !e.altKey
      ) {
        e.preventDefault();
        setKbdHelpOpen((v) => !v);
        return;
      }
      if (e.key === "/" && !inputFocused && !e.ctrlKey && !e.altKey) {
        e.preventDefault();
        capturePreSearchSelection();
        searchInputRef?.focus();
        return;
      }
      const count = visibleNavCount();
      const searchEmptyFocused = searchFocused && searchQuery().length === 0;
      if (
        (e.key === "ArrowDown" || e.key === "ArrowUp") &&
        e.ctrlKey &&
        !e.altKey &&
        !e.shiftKey &&
        !inputFocused
      ) {
        e.preventDefault();
        handlePopupNavAction(e.key === "ArrowDown" ? "resizeTaller" : "resizeShorter");
        return;
      }
      if (e.key === "ArrowDown" && count > 0) {
        e.preventDefault();
        handlePopupNavAction(e.shiftKey ? "shiftArrowDown" : "arrowDown");
        return;
      }
      if (e.key === "ArrowUp" && count > 0) {
        e.preventDefault();
        handlePopupNavAction(e.shiftKey ? "shiftArrowUp" : "arrowUp");
        return;
      }
      if (e.key === "F2" && !inputFocused && !e.shiftKey && !e.ctrlKey && !e.altKey) {
        e.preventDefault();
        handlePopupNavAction("quickEdit");
        return;
      }
      if (/^[1-9]$/.test(e.key) && e.altKey && !e.ctrlKey && !e.shiftKey && !inputFocused) {
        e.preventDefault();
        handlePopupNavAction("jumpCategory", { slotIndex: Number(e.key) - 1 });
        return;
      }
      if (e.key === "ArrowLeft" && (!inputFocused || searchEmptyFocused)) {
        e.preventDefault();
        if (searchEmptyFocused) {
          searchInputRef?.blur();
          if (inTauri) void setPopupSearchFocus(false);
        }
        handlePopupNavAction("prevCategory");
        return;
      }
      if (e.key === "ArrowRight" && (!inputFocused || searchEmptyFocused)) {
        e.preventDefault();
        if (searchEmptyFocused) {
          searchInputRef?.blur();
          if (inTauri) void setPopupSearchFocus(false);
        }
        handlePopupNavAction("nextCategory");
        return;
      }
      if (e.key === "Home" && !inputFocused && count > 0) {
        e.preventDefault();
        handlePopupNavAction("home");
        return;
      }
      if (e.key === "End" && !inputFocused && count > 0) {
        e.preventDefault();
        handlePopupNavAction("end");
        return;
      }
      if (e.key === "Backspace" && !inputFocused) {
        e.preventDefault();
        handlePopupNavAction("back");
        return;
      }
      if (e.key === " " && !inputFocused && !e.ctrlKey && !e.altKey) {
        e.preventDefault();
        handlePopupNavAction("togglePeek");
        return;
      }
      if (e.key.toLowerCase() === "p" && !inputFocused && !e.ctrlKey && !e.altKey) {
        e.preventDefault();
        handlePopupNavAction("togglePin");
        return;
      }
      if (e.key === "Delete" && !inputFocused && !e.ctrlKey && !e.altKey) {
        e.preventDefault();
        handlePopupNavAction("trash");
        return;
      }
      if (
        (e.key.toLowerCase() === "s" || e.key.toLowerCase() === "n") &&
        e.ctrlKey &&
        !e.shiftKey &&
        !e.altKey &&
        !inputFocused
      ) {
        e.preventDefault();
        handlePopupNavAction("saveNote");
        return;
      }
      if (
        e.key === "Tab" &&
        !e.ctrlKey &&
        !e.altKey &&
        !e.metaKey &&
        (!inputFocused || searchEmptyFocused)
      ) {
        e.preventDefault();
        if (searchEmptyFocused) {
          searchInputRef?.blur();
          if (inTauri) void setPopupSearchFocus(false);
        }
        handlePopupNavAction("switchTab");
        return;
      }
      if (
        e.key.toLowerCase() === "c" &&
        e.ctrlKey &&
        !e.shiftKey &&
        !e.altKey &&
        (!inputFocused || !(window.getSelection?.()?.toString() ?? ""))
      ) {
        e.preventDefault();
        handlePopupNavAction("copySelected");
        return;
      }
      if (
        !inputFocused &&
        !e.ctrlKey &&
        !e.altKey &&
        !e.metaKey &&
        e.key.length === 1 &&
        e.key.toLowerCase() !== "p" &&
        /^\p{L}$/u.test(e.key)
      ) {
        e.preventDefault();
        capturePreSearchSelection();
        setOpenNoteId(null);
        setSearchQuery((prev) => prev + e.key);
        searchInputRef?.focus();
        return;
      }
      if (e.key === "Enter") {
        if (e.altKey && !e.ctrlKey && !e.shiftKey && !inputFocused) {
          e.preventDefault();
          handlePopupNavAction("pasteAll");
          return;
        }
        if (e.ctrlKey && e.shiftKey && !e.altKey && !inputFocused) {
          e.preventDefault();
          handlePopupNavAction("tabChain");
          return;
        }
        const lowQuery = searchQuery().trim().toLowerCase();
        if (
          lowQuery === "/ocr" ||
          lowQuery === "/renk" ||
          lowQuery === "/studio" ||
          lowQuery === "/gizle" ||
          lowQuery === "/not"
        ) {
          e.preventDefault();
          void runSlashActionCommand(lowQuery);
          return;
        }
        if (count > 0) {
          e.preventDefault();
          handlePopupNavAction("confirm", {
            plainTextOnly: e.shiftKey,
            autoEnter: e.ctrlKey,
          });
          return;
        }
        const directCalc = mathRes() ?? smartUtilityRes()?.value ?? null;
        if (directCalc !== null) {
          e.preventDefault();
          void pasteIntoTarget(directCalc, false);
          return;
        }
      }
      if (/^[1-9]$/.test(e.key)) {
        if (!inputFocused || e.ctrlKey || e.altKey) {
          const idx = Number(e.key) - 1;
          if (idx < count) {
            e.preventDefault();
            void triggerNavIndex(idx, { plainTextOnly: e.shiftKey, autoEnter: e.ctrlKey });
          }
        }
      }
    };

    const onPointerDown = (e: PointerEvent) => {
      const target = e.target as HTMLElement | null;
      if ((clipCtxMenu() || noteCtxMenu() || favCtxMenu()) && !target?.closest(".ctx-menu")) {
        setClipCtxMenu(null);
        setNoteCtxMenu(null);
        setFavCtxMenu(null);
      }
    };

    const onStorage = (ev: StorageEvent) => {
      if (ev.key === THEME_STORAGE_KEY && (ev.newValue === "light" || ev.newValue === "dark")) {
        applyTheme(ev.newValue, false, false);
      }
      if (ev.key === LANGUAGE_STORAGE_KEY) {
        queueMicrotask(() => formatPopupListsFromCache());
      }
    };

    const onVisibility = () => {
      if (document.hidden) peekCtrl.clearAll();
    };
    const onWindowBlur = () => {
      setAltKeyTips(false);
      peekCtrl.clearAll();
    };
    let altTipTimer: ReturnType<typeof setTimeout> | undefined;
    const onAltKeyDown = (ev: KeyboardEvent) => {
      if (ev.key === "Alt" && !ev.ctrlKey && !ev.shiftKey && !ev.metaKey && !ev.repeat) {
        if (altTipTimer) clearTimeout(altTipTimer);
        altTipTimer = setTimeout(() => setAltKeyTips(true), 350);
      } else if (ev.key !== "Alt") {
        if (altTipTimer) {
          clearTimeout(altTipTimer);
          altTipTimer = undefined;
        }
        if (altKeyTips()) setAltKeyTips(false);
      }
    };
    const onAltKeyUp = (ev: KeyboardEvent) => {
      if (ev.key === "Alt") {
        if (altTipTimer) {
          clearTimeout(altTipTimer);
          altTipTimer = undefined;
        }
        setAltKeyTips(false);
      }
    };

    window.addEventListener("storage", onStorage);
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("keydown", onAltKeyDown);
    window.addEventListener("keyup", onAltKeyUp);
    window.addEventListener("blur", onWindowBlur);
    document.addEventListener("visibilitychange", onVisibility);
    document.addEventListener("pointerdown", onPointerDown);
    onCleanup(() => {
      if (altTipTimer) clearTimeout(altTipTimer);
      clearUipiBanner();
      peekCtrl.clearAll();
      clearPeekedBlocks();
      if (undoNoteTimer) {
        clearTimeout(undoNoteTimer);
        undoNoteTimer = undefined;
      }
      clearInterval(totpTimer);
      window.removeEventListener("storage", onStorage);
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("keydown", onAltKeyDown);
      window.removeEventListener("keyup", onAltKeyUp);
      window.removeEventListener("blur", onWindowBlur);
      document.removeEventListener("visibilitychange", onVisibility);
      document.removeEventListener("pointerdown", onPointerDown);
      for (const fn of unlisteners) fn();
      document.documentElement.classList.remove("popup-window");
      document.body.classList.remove("popup-window");
    });
  });

  createEffect(() => {
    void activeCatId();
    void clipFilter();
    void noteFilter();
    void searchQuery();
    void openNoteId();
    setSelectedIdx(0);
    setVisiblePopupLimit(60);
  });

  const visibleClips = createMemo(() => {
    const f = clipFilter();
    return clips().filter((c) => {
      if (f === "pinned") return c.pinned;
      if (f === "finance") return isFinanceOrIdentityClip(c);
      if (f === "files") return c.type === "files";
      if (f === "url") return c.type === "url" || /^https?:\/\//i.test(c.content);
      if (f === "image") return c.type === "image" || c.type === "image_ocr";
      if (f === "code") {
        return (
          c.type !== "image" &&
          c.type !== "files" &&
          (/[{};=>]|^(\$|npm |pnpm |git |cargo |SELECT |const |function |def |import )/m.test(
            c.content,
          ) ||
            Boolean(decodeJwtLocal(c.content)))
        );
      }
      if (f === "numbers") {
        return (
          c.type !== "image" &&
          c.type !== "files" &&
          (/\d{4,}/.test(c.content) || Boolean(extractDigitsOnlyPhone(c.content)))
        );
      }
      return true;
    });
  });

  const activeContextKey = (): string => {
    const td = popupCtx()?.targetDecision;
    const proc = td?.processName?.trim();
    return proc && proc.toLowerCase() !== "windows" ? proc : "";
  };

  const saveNoteSnippetLink = async (rawTrigger: string, title: string, body: string) => {
    const clean = rawTrigger.trim().replace(/^;+/, "");
    if (!clean || !body.trim() || !inTauri) return;
    const trigger = `;${clean}`;
    try {
      const existingList = await snippetsList().catch(() => []);
      const conflict = existingList.find(
        (s) => s.trigger.toLowerCase() === trigger.toLowerCase() && s.title !== title,
      );
      if (conflict) {
        toast(t("popup.snippetConflictToast", { trigger }));
        return;
      }
      const sameOwned = existingList.find(
        (s) => s.trigger.toLowerCase() === trigger.toLowerCase() && s.title === title,
      );
      await snippetsUpsert({
        id: sameOwned?.id ?? null,
        trigger,
        title: title || clean,
        expansion: body,
        isLocked: false,
      });
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const cleanOldUnpinnedClips24h = async () => {
    const cutoff = Date.now() - 24 * 60 * 60 * 1000;
    const oldIds = lastBackendClips
      .filter((c) => !c.isPinned && c.sensitivity === "normal" && c.createdAt < cutoff)
      .map((c) => c.id);
    if (oldIds.length === 0) {
      toast(t("popup.clipCleanedToast", { count: 0 }));
      return;
    }
    try {
      if (inTauri) {
        await storageDeleteClipsBatch(oldIds);
        await refreshPopupClipsOnly();
      } else {
        const set = new Set(oldIds);
        setClips((prev) => prev.filter((c) => !set.has(c.id)));
      }
      toast(t("popup.clipCleanedToast", { count: oldIds.length }));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const createStarterNotes = async () => {
    const targetFolderId =
      activeCatId() && activeCatId() !== "pano"
        ? activeCatId()
        : (categories().find((c) => !c.locked)?.id ?? categories()[0]?.id ?? null);
    const templates = [
      {
        title: t("popup.starterSigTitle"),
        body: t("popup.starterSigBody"),
        tags: ["imza", "hizli"],
      },
      {
        title: t("popup.starterAddrTitle"),
        body: "TR00 0000 0000 0000 0000 0000 00",
        tags: ["finans"],
      },
      {
        title: t("popup.starterFormTitle"),
        body: t("popup.starterFormBody"),
        tags: ["sablon"],
      },
    ];
    try {
      if (inTauri) {
        for (const tpl of templates) {
          const nid = await notesUpsert({
            id: null,
            folderId: targetFolderId,
            title: tpl.title,
            category: targetFolderId ?? "genel",
            isLocked: false,
            targetDomains: [],
            tags: tpl.tags,
          });
          await storageCreateNoteBlock({
            noteId: nid,
            title: tpl.title,
            label: t("sidebar.contentBlockLabel"),
            blockType: "text",
            isLocked: false,
            content: tpl.body,
          });
        }
        await hydratePopup();
      } else {
        const fid = targetFolderId ?? "genel";
        setNotes((prev) => [
          ...templates.map((tpl, i) => ({
            id: `starter-${Date.now()}-${i}`,
            categoryId: fid,
            title: tpl.title,
            isLocked: false,
            isPinned: false,
            domains: [],
            tags: tpl.tags,
            blocks: [
              {
                id: `starter-b-${i}`,
                label: t("sidebar.contentBlockLabel"),
                value: tpl.body,
                type: "text",
                locked: false,
                isChecked: null,
              },
            ],
          })),
          ...prev,
        ]);
      }
      toast(t("popup.starterCreatedToast"));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const renderedVisibleClips = createMemo(() => visibleClips().slice(0, visiblePopupLimit()));

  const renderSlotBadge = (idx: number) =>
    idx < 9 ? (
      <span class="k-slot-badge" aria-hidden="true">
        {idx + 1}
      </span>
    ) : null;

  const favoriteQuickItems = createMemo(() => {
    const out: Array<{
      id: string;
      title: string;
      content: string;
      sensitive: boolean;
      isNote?: boolean;
      note?: PopNote;
    }> = [];
    const seen = new Set<string>();
    for (const c of clips()) {
      if (c.pinned && !seen.has(c.id)) {
        seen.add(c.id);
        out.push({
          id: c.id,
          title: c.title,
          content: c.content,
          sensitive: c.sensitivity !== "normal" || Boolean(c.isLocked),
        });
      }
    }
    for (const n of notes()) {
      if (n.isPinned && !n.isLocked && n.blocks.length > 0 && !seen.has(n.id) && out.length < 5) {
        seen.add(n.id);
        out.push({
          id: n.id,
          title: n.title,
          content: n.blocks[0].value,
          sensitive: n.blocks.some((b) => b.locked || b.type === "secret"),
          isNote: true,
          note: n,
        });
      }
    }
    return out.slice(0, 5);
  });

  const indexedClips = createMemo(() =>
    clips().map((c) => ({
      item: c,
      low: `${c.title}\0${c.content}\0${c.ocrPreview ?? ""}\0${c.type}`.toLowerCase(),
    })),
  );

  const indexedNotes = createMemo(() =>
    notes().map((n) => {
      const locked = isPopNoteLocked(n);
      return {
        item: n,
        locked,
        hasSecret: Boolean(n.isLocked || n.blocks.some((b) => b.locked || b.type === "secret")),
        hasTodo: n.blocks.some((b) => b.type === "todo"),
        hasIban: n.blocks.some(
          (b) => b.type === "iban" || (!locked && stripIbanSpaces(b.value) !== null),
        ),
        hasLink: n.blocks.some((b) => b.type === "url" || /^https?:\/\//i.test(b.value.trim())),
        low: `${n.title}\0${locked ? "" : n.blocks.map((b) => `${b.label}\0${b.value}`).join("\0")}`.toLowerCase(),
      };
    }),
  );

  const parsedSlashQuery = createMemo(() => {
    const raw = searchQuery().trim();
    const low = raw.toLowerCase();
    type CanonicalSlash =
      | "/link"
      | "/resim"
      | "/sabit"
      | "/sifre"
      | "/todo"
      | "/2fa"
      | "/iban"
      | "/dosya";
    const SLASH_ALIASES: Array<[string, CanonicalSlash]> = [
      ["/link", "/link"],
      ["/url", "/link"],
      ["/resim", "/resim"],
      ["/image", "/resim"],
      ["/img", "/resim"],
      ["/sabit", "/sabit"],
      ["/pin", "/sabit"],
      ["/sifre", "/sifre"],
      ["/secret", "/sifre"],
      ["/pass", "/sifre"],
      ["/todo", "/todo"],
      ["/task", "/todo"],
      ["/2fa", "/2fa"],
      ["/otp", "/2fa"],
      ["/totp", "/2fa"],
      ["/iban", "/iban"],
      ["/dosya", "/dosya"],
      ["/files", "/dosya"],
      ["/file", "/dosya"],
    ];
    for (const [alias, canonical] of SLASH_ALIASES) {
      if (low === alias || low.startsWith(`${alias} `)) {
        return { cmd: canonical, term: low.slice(alias.length).trim() };
      }
    }
    if (low === "/") {
      return { cmd: null as CanonicalSlash | null, term: "" };
    }
    return { cmd: null as CanonicalSlash | null, term: low };
  });

  const isSearchActive = createMemo(() => {
    const p = parsedSlashQuery();
    return Boolean(p.cmd || p.term);
  });

  const mathRes = createMemo(() => evaluateMath(searchQuery().trim()));
  const smartUtilityRes = createMemo(() =>
    mathRes() === null ? evaluateSmartUtility(searchQuery().trim()) : null,
  );

  const searchMatches = createMemo(() => {
    const { cmd, term } = parsedSlashQuery();
    if (!cmd && !term) return [];
    const scored: Array<{
      score: number;
      entry:
        | { kind: "clip"; item: PopClip }
        | { kind: "note"; item: PopNote }
        | { kind: "totp"; item: TotpLiveRecord };
    }> = [];

    if (
      !cmd ||
      cmd === "/link" ||
      cmd === "/resim" ||
      cmd === "/sabit" ||
      cmd === "/sifre" ||
      cmd === "/iban" ||
      cmd === "/dosya"
    ) {
      for (const entry of indexedClips()) {
        const c = entry.item;
        if (cmd === "/link" && c.type !== "url" && !/^https?:\/\//i.test(c.content.trim())) {
          continue;
        }
        if (cmd === "/resim" && c.type !== "image" && c.type !== "image_ocr") continue;
        if (cmd === "/sabit" && !c.pinned) continue;
        if (cmd === "/sifre" && c.sensitivity === "normal" && !c.isLocked) continue;
        if (cmd === "/iban" && c.type !== "iban" && stripIbanSpaces(c.content) === null) continue;
        if (cmd === "/dosya" && c.type !== "files") continue;
        const s = term ? fuzzyMatchScore(term, entry.low) : 1;
        if (!term || s > 0) {
          scored.push({ score: s, entry: { kind: "clip", item: c } });
        }
      }
    }

    if (
      !cmd ||
      cmd === "/link" ||
      cmd === "/sabit" ||
      cmd === "/sifre" ||
      cmd === "/todo" ||
      cmd === "/iban"
    ) {
      for (const entry of indexedNotes()) {
        const n = entry.item;
        if (cmd === "/link" && !entry.hasLink) continue;
        if (cmd === "/sabit" && !n.isPinned) continue;
        if (cmd === "/sifre" && !entry.hasSecret) continue;
        if (cmd === "/todo" && !entry.hasTodo) continue;
        if (cmd === "/iban" && !entry.hasIban) continue;
        const s = term ? fuzzyMatchScore(term, entry.low) : 1;
        if (!term || s > 0) {
          scored.push({ score: s, entry: { kind: "note", item: n } });
        }
      }
    }

    if (!cmd || cmd === "/2fa" || cmd === "/sifre") {
      const showAllTotp = cmd === "/2fa" || cmd === "/sifre" || term === "2fa" || term === "totp";
      for (const rec of totps()) {
        if (rec.isLocked) continue;
        const hay = `${rec.issuer} ${rec.accountName}`.toLowerCase();
        const s = showAllTotp || !term ? 100 : fuzzyMatchScore(term, hay);
        if (showAllTotp || !term || s > 0) {
          if (cmd === "/2fa" || cmd === "/sifre" || term) {
            scored.push({ score: s, entry: { kind: "totp", item: rec } });
          }
        }
      }
    }
    if (term) {
      scored.sort((a, b) => b.score - a.score);
    }
    return scored.map((x) => x.entry);
  });

  const openNoteObj = createMemo(() => notes().find((n) => n.id === openNoteId()) ?? null);

  const noteMatchesContext = (n: PopNote): boolean => {
    const dec = popupCtx()?.targetDecision;
    if (!dec) return false;
    const hay = `${dec.windowTitle ?? ""} ${dec.processName ?? ""}`.toLowerCase();
    if (!hay.trim()) return false;
    const procBase = (dec.processName ?? "").replace(/\.exe$/i, "").toLowerCase();
    for (const rawDom of n.domains ?? []) {
      const dom = rawDom
        .trim()
        .toLowerCase()
        .replace(/^https?:\/\//, "")
        .split("/")[0];
      if (dom.length >= 2) {
        const stem = dom.split(".")[0] ?? dom;
        if (hay.includes(dom) || (stem.length >= 3 && hay.includes(stem))) return true;
      }
    }
    for (const rawTag of n.tags ?? []) {
      const tg = rawTag.trim().toLowerCase();
      if (tg.length >= 3 && (hay.includes(tg) || (procBase.length >= 3 && procBase.includes(tg)))) {
        return true;
      }
    }
    return false;
  };

  const activeRootCatId = createMemo(() => {
    const cid = activeCatId();
    if (!cid || cid === "pano") return cid;
    return getFolderRootId(categories(), cid);
  });

  const activeFolderPath = createMemo(() => {
    const cid = activeCatId();
    if (!cid || cid === "pano") return [];
    return getFolderPath(categories(), cid);
  });

  const activeParentCat = createMemo(() => {
    const cur = categories().find((c) => c.id === activeCatId());
    if (!cur?.parentId) return null;
    return categories().find((c) => c.id === cur.parentId) ?? null;
  });

  createEffect(() => {
    const rootId = activeRootCatId();
    if (!rootId || rootId === "pano" || categories().length === 0) return;
    requestAnimationFrame(() => {
      if (!catRowWrapRef || !catStripRef) return;
      const chip = catStripRef.querySelector<HTMLElement>(".cat-chip.active");
      if (!chip) return;
      const wrapRect = catRowWrapRef.getBoundingClientRect();
      const chipRect = chip.getBoundingClientRect();
      if (wrapRect.width <= 0) return;
      const center = chipRect.left - wrapRect.left + chipRect.width / 2;
      setSubPointerLeft(Math.max(20, Math.min(wrapRect.width - 20, Math.round(center))));
    });
  });

  const activeChildFolders = createMemo(() => {
    const cid = activeCatId();
    if (!cid || cid === "pano") return [];
    return getDirectChildFolders(categories(), cid);
  });

  const displayedSubFolders = createMemo(() => {
    const children = activeChildFolders();
    if (children.length > 0) return children;
    const parent = activeParentCat();
    if (parent) return getDirectChildFolders(categories(), parent.id);
    return [];
  });

  const countNotesRecursive = (folderId: string): number => {
    const scope = getFolderDescendantIds(categories(), folderId);
    return notes().filter((n) => scope.has(n.categoryId)).length;
  };

  const createPopupSubcategory = async () => {
    const name = subcatNewName().trim();
    const parentId = activeCatId();
    if (!name || !parentId || parentId === "pano") return;
    const parentCat = categories().find((c) => c.id === parentId);
    try {
      let newId = `sub-${Date.now()}`;
      if (inTauri) {
        newId = await storageCreateFolder(
          name,
          Boolean(parentCat?.locked),
          null,
          parentCat?.color ?? null,
          null,
          parentId,
        );
        await hydratePopup();
      } else {
        setCategories((prev) => [
          ...prev,
          {
            id: newId,
            name,
            locked: Boolean(parentCat?.locked),
            parentId,
            color: parentCat?.color ?? null,
            tone: parentCat?.tone ?? null,
          },
        ]);
      }
      setSubcatCreateOpen(false);
      setSubcatNewName("");
      syncPopupInputFocusOnBlur();
      setActiveCatId(newId);
      setSelectedIdx(0);
    } catch (err) {
      toast(formatIpcError(err));
    }
  };

  const catNotesAll = createMemo(() => {
    const cid = activeCatId();
    if (!cid) return notes();
    const scope = getFolderDescendantIds(categories(), cid);
    return notes().filter((n) => scope.has(n.categoryId));
  });

  const visibleCatNotes = createMemo(() => {
    const base = catNotesAll();
    const f = noteFilter();
    let filtered = base;
    if (f === "pinned") filtered = base.filter((n) => n.isPinned);
    else if (f === "todo") filtered = base.filter((n) => n.blocks.some((b) => b.type === "todo"));
    else if (f === "secret") {
      filtered = base.filter(
        (n) => n.isLocked || n.blocks.some((b) => b.locked || b.type === "secret"),
      );
    } else if (f === "context") {
      filtered = base.filter((n) => noteMatchesContext(n));
    }
    return sortNotesByContextAndPin(filtered, noteMatchesContext);
  });

  const isContextMatchedTotp = (rec: TotpLiveRecord): boolean => {
    const ctx = popupCtx();
    if (!ctx?.targetDecision) return false;
    const hay =
      `${ctx.targetDecision.windowTitle ?? ""} ${ctx.targetDecision.processName ?? ""}`.toLowerCase();
    if (!hay.trim()) return false;
    const issuer = rec.issuer.trim().toLowerCase();
    const acct = rec.accountName.trim().toLowerCase();
    return (issuer.length >= 2 && hay.includes(issuer)) || (acct.length >= 2 && hay.includes(acct));
  };

  const sortedTotps = createMemo(() => {
    const list = totps();
    if (list.length <= 1) return list;
    return [...list].sort(
      (a, b) => Number(isContextMatchedTotp(b)) - Number(isContextMatchedTotp(a)),
    );
  });

  const handlePopupResize = async (sz: PopupSizePreset) => {
    setPopupSize(sz);
    setHasCustomSize(false);
    try {
      const saved = await resizePopupWindow(sz);
      applyPopupAppearance(saved);
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const startPopupResizeDrag = (ev: PointerEvent, axis: "x" | "y" | "xy") => {
    ev.preventDefault();
    ev.stopPropagation();
    const startX = ev.screenX;
    const startY = ev.screenY;
    const startW = Math.max(300, Math.min(760, Math.round(window.innerWidth || 384)));
    const startH = Math.max(320, Math.min(860, Math.round(window.innerHeight || 490)));
    let curW = startW;
    let curH = startH;
    let lastPreviewAt = 0;

    setResizingSize({ w: curW, h: curH });

    const onMove = (mv: PointerEvent) => {
      const dx = axis === "x" || axis === "xy" ? mv.screenX - startX : 0;
      const dy = axis === "y" || axis === "xy" ? mv.screenY - startY : 0;
      curW = Math.max(300, Math.min(760, Math.round(startW + dx)));
      curH = Math.max(320, Math.min(860, Math.round(startH + dy)));
      setResizingSize({ w: curW, h: curH });
      const now = performance.now();
      if (inTauri && now - lastPreviewAt >= 16) {
        lastPreviewAt = now;
        void previewPopupCustomSize(curW, curH);
      }
    };

    const onEnd = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onEnd);
      window.removeEventListener("pointercancel", onEnd);
      setResizingSize(null);
      if (curW !== startW || curH !== startH) {
        setHasCustomSize(true);
        void savePopupCustomSize(curW, curH)
          .then((saved) => applyPopupAppearance(saved))
          .catch((e) => toast(formatIpcError(e)));
      }
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onEnd);
    window.addEventListener("pointercancel", onEnd);
  };

  const folderToneForCat = (catId: string): string | undefined => {
    const idx = categories().findIndex((c) => c.id === catId);
    const hit = categories()[idx];
    if (!hit) return undefined;
    if (hit.color) return hit.color;
    if (hit.tone) return hit.tone;
    if (hit.locked) return "red";
    const pool = ["blue", "green", "indigo", "orange", "purple", "teal"];
    return pool[Math.max(0, idx) % pool.length];
  };

  const handleReorderFolders = async (srcId: string, dstId: string) => {
    if (!srcId || !dstId || srcId === dstId) return;
    const ids = categories().map((c) => c.id);
    const from = ids.indexOf(srcId);
    const to = ids.indexOf(dstId);
    if (from < 0 || to < 0) return;
    ids.splice(from, 1);
    ids.splice(to, 0, srcId);
    const rank = new Map(ids.map((id, i) => [id, i]));
    setCategories((prev) =>
      [...prev].sort((a, b) => (rank.get(a.id) ?? 999) - (rank.get(b.id) ?? 999)),
    );
    if (inTauri) {
      try {
        await storageReorderFolders(ids);
      } catch (e) {
        toast(formatIpcError(e));
      }
    }
  };

  const startInlineNoteEdit = (note: PopNote) => {
    if (isPopNoteLocked(note)) {
      setUnlockPin("");
      setUnlockModalNote(note);
      return;
    }
    setQuickNoteOpen(false);
    setInlineEditTitle(note.title);
    setInlineEditFolderId(note.categoryId);
    setInlineEditPinned(note.isPinned);
    setInlineEditTags((note.tags ?? []).join(", "));
    setInlineEditDomains((note.domains ?? []).join(", "));
    setInlineEditBlocks(note.blocks.map((b) => ({ ...b })));
    setInlineEditSnippet("");
    setInlineEditNoteId(note.id);
    if (inTauri) {
      const joinedBody = note.blocks.map((b) => b.value).join("\n");
      void snippetsList()
        .then((list) => {
          if (inlineEditNoteId() !== note.id) return;
          const match = list.find((s) => s.title === note.title || s.expansion === joinedBody);
          if (match) setInlineEditSnippet(match.trigger);
        })
        .catch(() => {});
    }
    focusInlineTextareaAtEnd(
      '[data-testid="popup-inline-edit-form"]',
      () => inlineEditNoteId() === note.id,
    );
  };

  const toggleInlineNoteEdit = (note: PopNote) => {
    if (inlineEditNoteId() === note.id) {
      setInlineEditNoteId(null);
      setInlineEditSnippet("");
      syncPopupInputFocusOnBlur();
    } else {
      startInlineNoteEdit(note);
    }
  };

  const handleSaveInlineNoteEdit = async (note: PopNote) => {
    const nextTitle = inlineEditTitle().trim() || note.title;
    const targetFolderId = inlineEditFolderId() || note.categoryId;
    const nextPinned = inlineEditPinned();
    const nextTags = inlineEditTags()
      .split(",")
      .map((s) => s.trim())
      .filter((s) => s.length > 0);
    const nextDomains = inlineEditDomains()
      .split(",")
      .map((s) => s.trim())
      .filter((s) => s.length > 0);
    const nextBlocks = inlineEditBlocks().filter(
      (b) => b.value.trim().length > 0 || inlineEditBlocks().length === 1,
    );
    if (nextBlocks.length === 0) return;

    try {
      if (inTauri) {
        await notesUpsert({
          id: note.id,
          folderId: targetFolderId,
          title: nextTitle,
          category: targetFolderId,
          isLocked: note.isLocked,
          targetDomains: nextDomains,
          tags: nextTags,
        });
        if (nextPinned !== note.isPinned) {
          await notesTogglePin(note.id, nextPinned);
        }
        const keepIds = new Set(nextBlocks.map((b) => b.id));
        for (const oldBlk of note.blocks) {
          if (
            !keepIds.has(oldBlk.id) &&
            !oldBlk.id.startsWith("b-") &&
            !oldBlk.id.startsWith("new-blk-")
          ) {
            await notesDeleteBlock(oldBlk.id);
          }
        }
        for (const b of nextBlocks) {
          const effLocked = b.locked || b.type === "secret";
          if (b.id.startsWith("new-blk-") || b.id.startsWith(`b-${note.id}`)) {
            await storageCreateNoteBlock({
              noteId: note.id,
              title: nextTitle,
              blockType: b.type,
              label: b.label || undefined,
              content: b.value,
              isLocked: effLocked,
            });
          } else {
            await notesUpdateBlock({
              blockId: b.id,
              blockType: b.type,
              label: b.label || null,
              content: b.value,
              isLocked: effLocked,
              isChecked: b.isChecked ?? null,
            });
          }
        }
        await hydratePopup();
      } else {
        setNotes((prev) =>
          prev.map((x) =>
            x.id === note.id
              ? {
                  ...x,
                  categoryId: targetFolderId,
                  title: nextTitle,
                  isPinned: nextPinned,
                  tags: nextTags,
                  domains: nextDomains,
                  blocks: nextBlocks.map((b) => ({ ...b })),
                }
              : x,
          ),
        );
      }
      if (inlineEditSnippet().trim()) {
        await saveNoteSnippetLink(
          inlineEditSnippet(),
          nextTitle,
          nextBlocks.map((b) => b.value).join("\n"),
        );
      }
      setInlineEditNoteId(null);
      setInlineEditSnippet("");
      syncPopupInputFocusOnBlur();
      toast(t("popup.inlineEditedToast"));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const startInlineClipEdit = async (c: PopClip) => {
    if (c.type === "image" || c.type === "files") return;
    const full = await resolveFullClipContent(c, {
      onRequireVaultUnlock: () => toast(t("clip.peekVaultLocked")),
      onError: toast,
    });
    if (full === null) return;
    setEditingClipId(c.id);
    setEditingClipText(full);
    focusInlineTextareaAtEnd(
      '[data-testid="popup-clip-edit-form"]',
      () => editingClipId() === c.id,
    );
  };

  const saveInlineClipEdit = async (c: PopClip) => {
    const nextText = editingClipText();
    if (!nextText.trim()) return;
    try {
      if (inTauri) {
        const saved = await storageUpdateClipText(c.id, nextText);
        invalidateClipCache(c.id);
        setResolvedClipTexts((prev) => ({ ...prev, [c.id]: nextText }));
        setClips((prev) =>
          prev.map((x) =>
            x.id === c.id
              ? {
                  ...x,
                  title: formatClipHeadline(saved),
                  content: saved.ocrPreview || saved.preview,
                  preview: formatClipSubline(saved),
                  charCount: saved.charCount,
                  isContentTruncated: saved.isContentTruncated,
                }
              : x,
          ),
        );
      } else {
        setResolvedClipTexts((prev) => ({ ...prev, [c.id]: nextText }));
        setClips((prev) =>
          prev.map((x) =>
            x.id === c.id
              ? {
                  ...x,
                  title: nextText.split(/\r?\n/)[0]?.slice(0, 96) || x.title,
                  content: nextText,
                  preview: nextText.slice(0, 120),
                  charCount: nextText.length,
                }
              : x,
          ),
        );
      }
      setEditingClipId(null);
      setEditingClipText("");
      syncPopupInputFocusOnBlur();
      toast(t("clip.editedToast"));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const handleSmartFormFillNote = async (n: PopNote) => {
    if (isPopNoteLocked(n)) {
      setUnlockPin("");
      setUnlockModalNote(n);
      return;
    }
    try {
      const res = await queueRunSmartFormFill(n.id);
      const msg =
        res.matchedCount > 0
          ? t("form.smartMatchedToast", {
              matched: res.matchedCount,
              total: res.outcome.totalSteps,
            })
          : res.outcome.pasteOutcome.message;
      toast(msg);
      if (res.outcome.completedAll) await maybeHideAfterAction();
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const handleBurnPasteClip = async (c: PopClip) => {
    try {
      const out = await pasteItemBurn({
        storageItemId: c.id,
        isSensitive: c.sensitivity !== "normal" || Boolean(c.isLocked),
        plainTextOnly: true,
      });
      if (out.success && !out.uipiManualCopy) {
        setClips((prev) => prev.filter((x) => x.id !== c.id));
        toast(t("clip.burnedToast"));
        await maybeHideAfterAction();
      } else {
        await finishPasteOutcome(out, c.content);
      }
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const formatPopupClipsJoined = async () => {
    const ids = bulkDelIds();
    const items = ids
      .map((id) => clips().find((c) => c.id === id))
      .filter((c): c is PopClip => Boolean(c));
    if (items.some((c) => c.sensitivity !== "normal" || Boolean(c.isLocked))) {
      toast(t("clip.joinSecretBlocked"));
      return;
    }
    const parts: string[] = [];
    for (const c of items) {
      if (c.type === "image") continue;
      const full = await resolveFullClipContent(c, {
        onRequireVaultUnlock: () => toast(t("clip.peekVaultLocked")),
        onError: toast,
      });
      if (full && full.length > 0) parts.push(full);
    }
    if (parts.length === 0) return;
    const sep = joinSep();
    const joined =
      sep === "comma"
        ? parts.join(", ")
        : sep === "bullet"
          ? parts.map((p) => `- ${p}`).join("\n")
          : parts.join("\n");
    setBulkDelMode(false);
    setBulkDelIds([]);
    await pasteIntoTarget(joined, false);
  };

  const swapTwoNotesInVisibleCat = (idA: string, idB: string) => {
    const curVisible = visibleCatNotes();
    const idxA = curVisible.findIndex((n) => n.id === idA);
    const idxB = curVisible.findIndex((n) => n.id === idB);
    if (idxA < 0 || idxB < 0 || idxA === idxB) return;
    const nextVisible = [...curVisible];
    [nextVisible[idxA], nextVisible[idxB]] = [nextVisible[idxB], nextVisible[idxA]];
    const visibleIds = new Set(nextVisible.map((n) => n.id));
    let ptr = 0;
    setNotes((prev) => prev.map((n) => (visibleIds.has(n.id) ? nextVisible[ptr++] : n)));
  };

  const animateFlipSlideY = (el: HTMLElement | null | undefined, deltaY: number) => {
    if (!el || Math.abs(deltaY) < 0.5) return;
    el.style.transition = "none";
    el.style.transform = `translate3d(0, ${deltaY}px, 0)`;
    void el.offsetHeight;
    el.style.transition = "transform 210ms cubic-bezier(0.22, 1, 0.36, 1)";
    el.style.transform = "translate3d(0, 0, 0)";
    setTimeout(() => {
      if (
        el.style.transform === "translate3d(0, 0, 0)" ||
        el.style.transform === "translate3d(0px, 0px, 0px)"
      ) {
        el.style.transition = "";
        el.style.transform = "";
      }
    }, 230);
  };

  const startPointerNoteDrag = (ev: PointerEvent, noteId: string) => {
    if (ev.pointerType === "mouse" && ev.button !== 0) return;
    const curList = visibleCatNotes();
    if (curList.length <= 1) return;
    ev.preventDefault();
    ev.stopPropagation();

    const handleEl = ev.currentTarget as HTMLElement;
    try {
      handleEl.setPointerCapture?.(ev.pointerId);
    } catch {
      // Ignore capture errors in synthetic test environments
    }

    const initialOrder = curList.map((n) => n.id);
    let active = true;
    let startY = ev.clientY;
    let curDy = 0;

    setPtrDragNoteId(noteId);
    setPtrDragDy(0);

    const findNoteCard = (id: string): HTMLElement | null =>
      (popupBodyRef ?? document).querySelector<HTMLElement>(`.p-note-card[data-note-id="${id}"]`);

    const onMove = (moveEv: PointerEvent) => {
      if (!active) return;

      const body = popupBodyRef;
      const dragElBefore = findNoteCard(noteId);
      if (body && dragElBefore) {
        const bRect = body.getBoundingClientRect();
        if (bRect.height > 0) {
          let scrollStep = 0;
          if (moveEv.clientY < bRect.top + 34 && body.scrollTop > 0) {
            scrollStep = -Math.max(4, Math.round(((bRect.top + 34 - moveEv.clientY) / 34) * 14));
          } else if (
            moveEv.clientY > bRect.bottom - 34 &&
            body.scrollTop + body.clientHeight < body.scrollHeight
          ) {
            scrollStep = Math.max(
              4,
              Math.round(((moveEv.clientY - (bRect.bottom - 34)) / 34) * 14),
            );
          }
          if (scrollStep !== 0) {
            const natBefore = dragElBefore.getBoundingClientRect().top - curDy;
            body.scrollTop += scrollStep;
            const natAfter = dragElBefore.getBoundingClientRect().top - curDy;
            startY += natAfter - natBefore;
          }
        }
      }

      for (let guard = 0; guard < 8; guard++) {
        const vis = visibleCatNotes();
        const curIdx = vis.findIndex((x) => x.id === noteId);
        if (curIdx < 0) break;
        const prevId = curIdx > 0 ? vis[curIdx - 1].id : null;
        const nextId = curIdx + 1 < vis.length ? vis[curIdx + 1].id : null;
        const prevEl = prevId ? findNoteCard(prevId) : null;
        const nextEl = nextId ? findNoteCard(nextId) : null;
        const prevRect = prevEl?.getBoundingClientRect();
        const nextRect = nextEl?.getBoundingClientRect();

        let swapId: string | null = null;
        let sibEl: HTMLElement | null = null;
        let sibOldTop = 0;

        if (
          prevId &&
          prevRect &&
          prevRect.height > 0 &&
          moveEv.clientY < prevRect.top + prevRect.height * 0.55
        ) {
          swapId = prevId;
          sibEl = prevEl;
          sibOldTop = prevRect.top;
        } else if (
          nextId &&
          nextRect &&
          nextRect.height > 0 &&
          moveEv.clientY > nextRect.top + nextRect.height * 0.45
        ) {
          swapId = nextId;
          sibEl = nextEl;
          sibOldTop = nextRect.top;
        }

        if (!swapId) break;
        const dragEl = findNoteCard(noteId);
        const dragNatBefore = dragEl ? dragEl.getBoundingClientRect().top - curDy : 0;

        swapTwoNotesInVisibleCat(noteId, swapId);

        const dragElAfter = findNoteCard(noteId);
        const dragNatAfter = dragElAfter ? dragElAfter.getBoundingClientRect().top - curDy : 0;
        if (dragEl && dragElAfter && (dragNatBefore !== 0 || dragNatAfter !== 0)) {
          startY += dragNatAfter - dragNatBefore;
        }
        curDy = moveEv.clientY - startY;

        if (sibEl) {
          const sibNewTop = sibEl.getBoundingClientRect().top;
          animateFlipSlideY(sibEl, sibOldTop - sibNewTop);
        }
      }

      curDy = moveEv.clientY - startY;
      setPtrDragDy(curDy);
    };

    const cleanup = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onEnd);
      window.removeEventListener("pointercancel", onEnd);
      try {
        if (handleEl.hasPointerCapture?.(ev.pointerId)) {
          handleEl.releasePointerCapture(ev.pointerId);
        }
      } catch {
        // Ignore release failures
      }
    };

    const onEnd = async () => {
      if (!active) return;
      active = false;
      cleanup();
      setPtrDragNoteId(null);
      setPtrDragDy(0);
      const finalVisible = visibleCatNotes().map((n) => n.id);
      const changed =
        finalVisible.length === initialOrder.length &&
        finalVisible.some((id, i) => id !== initialOrder[i]);
      if (changed) {
        const persistOrder = catNotesAll().map((n) => n.id);
        try {
          await notesReorder(persistOrder);
          toast(t("popup.reorderedToast"));
        } catch (e) {
          toast(formatIpcError(e));
        }
      }
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onEnd);
    window.addEventListener("pointercancel", onEnd);
  };

  const reorderVisibleCatNotes = async (
    srcId: string,
    targetId: string,
    pos: "above" | "below",
  ) => {
    if (!srcId || !targetId || srcId === targetId) return;
    const curVisible = visibleCatNotes();
    const srcIdx = curVisible.findIndex((n) => n.id === srcId);
    const dstIdx = curVisible.findIndex((n) => n.id === targetId);
    if (srcIdx < 0 || dstIdx < 0) return;

    const reorderedVisible = [...curVisible];
    const [moved] = reorderedVisible.splice(srcIdx, 1);
    const adjustedTargetIdx = reorderedVisible.findIndex((n) => n.id === targetId);
    const insertAt = pos === "below" ? adjustedTargetIdx + 1 : adjustedTargetIdx;
    reorderedVisible.splice(insertAt, 0, moved);

    const visibleIds = new Set(reorderedVisible.map((n) => n.id));
    let ptr = 0;
    const nextAllNotes = notes().map((n) => (visibleIds.has(n.id) ? reorderedVisible[ptr++] : n));
    setNotes(nextAllNotes);
    try {
      await notesReorder(reorderedVisible.map((n) => n.id));
      toast(t("popup.reorderedToast"));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const visibleNavCount = createMemo(() => {
    if (openNoteObj()) return openNoteObj()?.blocks.length ?? 0;
    if (isSearchActive()) return searchMatches().length;
    if (activeCatId() === "pano") {
      return clipFilter() === "totp" ? totps().length : renderedVisibleClips().length;
    }
    return visibleCatNotes().length;
  });

  createEffect(() => {
    const n = visibleNavCount();
    if (n <= 0) {
      if (selectedIdx() !== 0) setSelectedIdx(0);
    } else if (selectedIdx() >= n) {
      setSelectedIdx(n - 1);
    }
  });

  const finishPasteOutcome = async (outcome: PasteOutcome, fallbackMsg: string) => {
    const msg = outcome.message || fallbackMsg;
    if (inTauri && (outcome.uipiManualCopy || !outcome.success)) {
      clearUipiBanner();
      const mySeq = ++uipiSeq;
      setUipiBanner({
        msg,
        wipeSecs: outcome.secretWipeSecs ?? null,
        targetProcess: outcome.targetProcess ?? null,
      });
      toast(msg);
      if ((outcome.secretWipeSecs ?? 0) > 0) {
        uipiCountdownTimer = setInterval(() => {
          if (mySeq !== uipiSeq) return;
          setUipiBanner((prev) => {
            if (!prev || prev.wipeSecs === null) return prev;
            if (prev.wipeSecs <= 1) {
              if (uipiCountdownTimer) {
                clearInterval(uipiCountdownTimer);
                uipiCountdownTimer = undefined;
              }
              return { ...prev, wipeSecs: null };
            }
            return { ...prev, wipeSecs: prev.wipeSecs - 1 };
          });
        }, 1000);
      }
      scheduleUipiAutoHide(2800, mySeq);
      return;
    }
    clearUipiBanner();
    toast(msg);
    await maybeHideAfterAction();
  };

  const pasteTotpFromPopup = async (rec: TotpLiveRecord, autoEnter = false) => {
    try {
      const out = await totpPasteCode(rec.id, autoEnter ? "enter" : "none");
      await finishPasteOutcome(out, t("totp.copiedToast", { secs: out.secretWipeSecs ?? 25 }));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const runSlashActionCommand = async (cmd: string) => {
    setSlashPaletteOpen(false);
    setSearchQuery("");
    setOpenNoteId(null);
    if (cmd === "/ocr") {
      try {
        const out = await triggerOcrSnip();
        if (out.captured) {
          toast(t("ocr.snipCapturedToast", { chars: out.textChars }));
          await hydratePopup();
        } else if (out.message) {
          toast(out.message);
        }
      } catch (e) {
        toast(formatIpcError(e));
      }
      return;
    }
    if (cmd === "/renk") {
      try {
        const res = await triggerColorPicker();
        if (!res.cancelled && res.hex) {
          toast(t("popup.colorPickedToast", { hex: res.hex }));
          await hydratePopup();
        }
      } catch (e) {
        toast(formatIpcError(e));
      }
      return;
    }
    if (cmd === "/studio") {
      void openWindow("manager");
      return;
    }
    if (cmd === "/gizle") {
      togglePopupPrivacyBlur();
      return;
    }
    if (cmd === "/qr") {
      try {
        const decoded = await qrDecodeFromScreenSnip();
        if (!decoded) return;
        const parsed = parseDecodedQrKind(decoded);
        const val =
          parsed.kind === "wifi" && parsed.wifiPassword ? parsed.wifiPassword : parsed.raw;
        await copySensitiveTextToClipboard(
          val,
          parsed.kind === "wifi" || parsed.kind === "otpauth",
        ).catch(() => {});
        toast(t("qr.decodedToast", { summary: parsed.summary }));
      } catch (e) {
        toast(formatIpcError(e));
      }
      return;
    }
    if (cmd === "/form") {
      const targetNote = notes().find((n) => n.blocks.length >= 2 && !isPopNoteLocked(n)) ?? null;
      if (targetNote) {
        await handleSmartFormFillNote(targetNote);
      } else {
        toast(t("hud.noActiveQueue"));
      }
      return;
    }
    if (cmd === "/not") {
      openInlineQuickNote();
      return;
    }
    if (cmd === "/tema") {
      const curPal =
        (document.documentElement.dataset.palette as (typeof COLOR_PALETTES)[number] | undefined) ??
        resolveInitialPalette();
      const idx = COLOR_PALETTES.indexOf(curPal);
      const nextPal = COLOR_PALETTES[(idx + 1) % COLOR_PALETTES.length];
      applyPalette(nextPal, true);
      if (inTauri) {
        void systemGetState()
          .then((sys) =>
            systemUpdateAppearance({ ...sys.appearance, colorPalette: nextPal }).then((saved) =>
              applyPopupAppearance(saved),
            ),
          )
          .catch(() => {});
      }
      toast(t(`settings.palette_${nextPal}` as never));
    }
  };

  const handleSaveInlineQuickNote = async () => {
    const body = quickNoteBody().trim();
    if (!body) return;
    const rawTitle = quickNoteTitle().trim();
    const title = rawTitle || body.split(/\r?\n/)[0].slice(0, 40) || t("popup.slashQuickNote");
    const chosenId = quickNoteFolderId();
    const targetFolderId =
      chosenId && chosenId !== "pano"
        ? chosenId
        : activeCatId() && activeCatId() !== "pano"
          ? activeCatId()
          : (categories().find((cat) => !cat.locked)?.id ?? null);
    const chosenFolderObj = categories().find((cat) => cat.id === targetFolderId);
    const effLocked =
      quickNoteLocked() || quickNoteType() === "secret" || Boolean(chosenFolderObj?.locked);
    if (effLocked && !vaultUnlocked()) {
      toast(t("popup.lockedNote"));
      return;
    }
    const parsedTags = quickNoteTags()
      .split(",")
      .map((s) => s.trim())
      .filter((s) => s.length > 0);
    const tags = parsedTags.length > 0 ? parsedTags : ["hizli"];
    const targetDomains = quickNoteDomains()
      .split(",")
      .map((s) => s.trim())
      .filter((s) => s.length > 0);
    const blockType = quickNoteType() || "text";
    const isPinned = quickNotePinned();

    try {
      if (inTauri) {
        const nid = await notesUpsert({
          id: null,
          folderId: targetFolderId,
          title,
          category: targetFolderId ?? "general",
          isLocked: effLocked,
          targetDomains,
          tags,
        });
        if (nid) {
          await storageCreateNoteBlock({
            noteId: nid,
            title,
            blockType,
            label: quickNotePurpose().trim() || t("sidebar.contentBlockLabel"),
            content: body,
            isLocked: effLocked,
          });
          if (isPinned) {
            await notesTogglePin(nid, true);
          }
        }
        await hydratePopup();
      } else {
        setNotes((prev) => [
          {
            id: `pnote-${Date.now()}`,
            categoryId: targetFolderId ?? "genel",
            title,
            isLocked: effLocked,
            isPinned,
            domains: targetDomains,
            tags,
            blocks: [
              {
                id: `pblk-${Date.now()}`,
                label: quickNotePurpose().trim() || t("sidebar.contentBlockLabel"),
                value: body,
                type: blockType,
                locked: effLocked,
                isChecked: blockType === "todo" ? false : null,
              },
            ],
          },
          ...prev,
        ]);
      }
      if (quickNoteSnippet().trim()) {
        await saveNoteSnippetLink(quickNoteSnippet(), title, body);
      }
      if (targetFolderId && targetFolderId !== "pano") {
        setActiveCatId(targetFolderId);
      }
      setQuickNoteTitle("");
      setQuickNotePurpose("");
      setQuickNoteBody("");
      setQuickNoteTags("");
      setQuickNoteDomains("");
      setQuickNoteSnippet("");
      setQuickNotePinned(false);
      setQuickNoteLocked(false);
      setQuickNoteOpen(false);
      syncPopupInputFocusOnBlur();
      toast(t("popup.quickNoteSavedToast"));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const handleQueueBulkClips = async () => {
    const clipIds = bulkDelIds().filter((id) => clips().some((c) => c.id === id));
    if (clipIds.length === 0) return;
    try {
      await queueStartFromClips(clipIds);
      setBulkDelMode(false);
      setBulkDelIds([]);
      if (inTauri) {
        await openWindow("queue_hud");
        hidePopupAndClear();
      } else {
        toast(t("popup.queueBtn"));
      }
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const pasteIntoTarget = async (
    text: string,
    isSecret: boolean,
    storageItemId?: string,
    noteId?: string,
    opts?: {
      plainTextOnly?: boolean;
      autoEnter?: boolean;
      templateInputs?: Record<string, string>;
      burnAfterPasteNote?: PopNote;
    },
  ): Promise<boolean> => {
    const liveClip = popupCtx()?.clipboardPreview || clips()[0]?.content || "";
    const resolved = inTauri
      ? text
      : resolveTemplateVars(resolveDynamicVars(text, liveClip), liveClip);

    if (popupPrompt()) {
      setPopupPrompt(null);
      if (inTauri) void setPopupSearchFocus(false);
    }

    try {
      const outcome = await pasteItem({
        text: resolved,
        isSensitive: isSecret,
        storageItemId: storageItemId ?? undefined,
        noteId: noteId ?? undefined,
        plainTextOnly: Boolean(opts?.plainTextOnly || effectivePlainPaste()),
        suffix: opts?.autoEnter ? "enter" : "none",
        templateInputs: opts?.templateInputs,
      });
      if (noteId) {
        const noteCatId = notes().find((x) => x.id === noteId)?.categoryId ?? activeCatId();
        if (noteCatId && noteCatId !== "pano") {
          recordNoteUse(noteCatId, noteId, 1.0);
          setLastUsedNoteId(noteId);
        }
        const ctxKey = activeContextKey();
        const noteObj = notes().find((x) => x.id === noteId);
        if (
          ctxKey &&
          noteObj &&
          !noteMatchesContext(noteObj) &&
          !isContextNoteSuggestionDismissed(ctxKey, noteObj.id)
        ) {
          if (recordContextNoteUse(ctxKey, noteObj.id) >= 2) {
            setCtxBindSuggestion({ ctxKey, note: noteObj });
          }
        }
      }
      await finishPasteOutcome(outcome, t("ctx.clipCopied"));
      if (opts?.burnAfterPasteNote) {
        await trashPopupNoteWithUndo(opts.burnAfterPasteNote);
      }
      if (serialPaste() && !openNoteId()) {
        const count = visibleNavCount();
        if (count > 1) {
          setSelectedIdx((i) => Math.min(count - 1, i + 1));
          scrollSelectedIntoView();
        }
      }
      return true;
    } catch (e) {
      const fields = parseTemplatePromptsRequiredError(e);
      if (fields && fields.length > 0) {
        if (inTauri) void setPopupSearchFocus(true);
        setPopupPrompt({
          title: t("modal.tplPromptTitle"),
          fields,
          values: prefillTemplatePromptValues(fields),
          onSubmit: async (vals, sendEnter) => {
            rememberTemplatePromptValues(fields, vals);
            await pasteIntoTarget(text, isSecret, storageItemId, noteId, {
              ...opts,
              autoEnter: Boolean(sendEnter || opts?.autoEnter),
              templateInputs: vals,
            });
          },
        });
        return false;
      }
      toast(formatIpcError(e));
      return false;
    }
  };

  const openNoteFromPopup = (
    n: PopNote,
    opts?: { plainTextOnly?: boolean; autoEnter?: boolean },
  ) => {
    if (isPopNoteLocked(n)) {
      setUnlockPin("");
      setUnlockModalNote(n);
      return;
    }
    if (n.blocks.length === 1) {
      const blk = n.blocks[0];
      const isSensitive = Boolean(blk.locked || blk.type === "secret");
      if (blk.locked && !vaultUnlocked() && !unlockedNoteIds()[n.id]) {
        setUnlockPin("");
        setUnlockModalNote(n);
        return;
      }
      void pasteIntoTarget(blk.value, isSensitive, undefined, n.id, opts);
      return;
    }
    setActiveCatId(n.categoryId);
    recordNoteUse(n.categoryId, n.id, 1.0);
    setLastUsedNoteId(n.id);
    setOpenNoteId(n.id);
    if (inTauri) void stickySessionStart(n.id).catch(() => {});
  };

  const openNoteCtxMenu = (ev: MouseEvent, note: PopNote) => {
    ev.preventDefault();
    ev.stopPropagation();
    setClipCtxMenu(null);
    setNoteCtxMenu({
      x: Math.max(8, Math.min(window.innerWidth - 230, ev.clientX)),
      y: Math.max(8, Math.min(window.innerHeight - 230, ev.clientY)),
      note,
    });
  };

  const openNoteDetailsFromCtx = (n: PopNote) => {
    if (isPopNoteLocked(n)) {
      setUnlockPin("");
      setUnlockModalNote(n);
      return;
    }
    setActiveCatId(n.categoryId);
    recordNoteUse(n.categoryId, n.id, 1.0);
    setLastUsedNoteId(n.id);
    setOpenNoteId(n.id);
    if (inTauri) void stickySessionStart(n.id).catch(() => {});
  };

  const pasteAllFromPopupNote = async (n: PopNote) => {
    if (isPopNoteLocked(n)) {
      setUnlockPin("");
      setUnlockModalNote(n);
      return;
    }
    const allowedBlocks = n.blocks.filter((b) => canReadPopBlock(n, b));
    const joined = allowedBlocks.map((b) => b.value).join("\n");
    if (!joined) {
      toast(t("popup.lockedNote"));
      return;
    }
    const hasSecret = allowedBlocks.some((b) => b.locked || b.type === "secret");
    await pasteIntoTarget(joined, hasSecret, undefined, n.id);
  };

  const runTabFillFromPopupNote = async (n: PopNote, templateInputs?: Record<string, string>) => {
    if (isPopNoteLocked(n)) {
      setUnlockPin("");
      setUnlockModalNote(n);
      return;
    }
    const allowedBlocks = n.blocks.filter((b) => canReadPopBlock(n, b));
    if (allowedBlocks.length === 0) {
      toast(t("hud.noActiveQueue"));
      return;
    }
    if (inTauri) {
      if (popupPrompt()) {
        setPopupPrompt(null);
        await setPopupSearchFocus(false).catch(() => {});
      }
      try {
        const outcome = await queueRunTabChain({ noteId: n.id, templateInputs });
        const msg = formatTabChainOutcomeMessage(outcome, t);
        if (!outcome.completedAll && outcome.pasteOutcome?.uipiManualCopy) {
          await finishPasteOutcome({ ...outcome.pasteOutcome, message: msg }, msg);
          return;
        }
        toast(msg);
        if (outcome.completedAll) await maybeHideAfterAction();
      } catch (e) {
        const fields = parseTemplatePromptsRequiredError(e);
        if (fields && fields.length > 0) {
          void setPopupSearchFocus(true);
          setPopupPrompt({
            title: n.title,
            fields,
            values: prefillTemplatePromptValues(fields),
            onSubmit: async (vals) => {
              rememberTemplatePromptValues(fields, vals);
              await runTabFillFromPopupNote(n, vals);
            },
          });
          return;
        }
        toast(formatIpcError(e));
      }
      return;
    }
    toast(t("ctx.queueStarted", { title: n.title }));
  };

  const startQueueFromPopupNote = async (n: PopNote, templateInputs?: Record<string, string>) => {
    if (isPopNoteLocked(n)) {
      setUnlockPin("");
      setUnlockModalNote(n);
      return;
    }
    const allowedBlocks = n.blocks.filter((b) => canReadPopBlock(n, b));
    if (allowedBlocks.length === 0) {
      toast(t("hud.noActiveQueue"));
      return;
    }
    if (inTauri) {
      if (popupPrompt()) {
        setPopupPrompt(null);
        await setPopupSearchFocus(false).catch(() => {});
      }
      try {
        await queueStartFromNote({ noteId: n.id, templateInputs });
        await openWindow("queue_hud");
        await hidePopup();
      } catch (e) {
        const fields = parseTemplatePromptsRequiredError(e);
        if (fields && fields.length > 0) {
          void setPopupSearchFocus(true);
          setPopupPrompt({
            title: n.title,
            fields,
            values: prefillTemplatePromptValues(fields),
            onSubmit: async (vals) => {
              rememberTemplatePromptValues(fields, vals);
              await startQueueFromPopupNote(n, vals);
            },
          });
          return;
        }
        toast(formatIpcError(e));
      }
      return;
    }
    toast(t("ctx.queueStarted", { title: n.title }));
  };

  const togglePinPopupNote = async (n: PopNote) => {
    const nextPin = !n.isPinned;
    try {
      if (inTauri) await notesTogglePin(n.id, nextPin);
      setNotes((prev) => prev.map((x) => (x.id === n.id ? { ...x, isPinned: nextPin } : x)));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const togglePinPopupClip = async (c: PopClip, explicitNext?: boolean) => {
    const nextPin = explicitNext ?? !c.pinned;
    try {
      if (inTauri) await storageTogglePin(c.id, nextPin);
      setClips((prev) => prev.map((x) => (x.id === c.id ? { ...x, pinned: nextPin } : x)));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const pastePopupClipOcrText = async (c: PopClip, payload?: StoredOcrPayload | null) => {
    if (c.isLocked) {
      toast(t("clip.peekVaultLocked"));
      return;
    }
    let ocrData = payload ?? null;
    if (!ocrData && inTauri) {
      try {
        ocrData = await runOcrForClip(c.id);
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
    await pasteIntoTarget(rawOcr, isSensitive, c.id);
  };

  const savePopupClipOcrAsNote = async (c: PopClip, payload?: StoredOcrPayload | null) => {
    if (c.isLocked) {
      toast(t("clip.peekVaultLocked"));
      return;
    }
    let ocrData = payload ?? null;
    if (!ocrData && inTauri) {
      try {
        ocrData = await runOcrForClip(c.id);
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
    const title =
      rawOcr.split(/\r?\n/)[0]?.trim().slice(0, 48) || c.title || t("ocr.noteFallbackTitle");
    const defaultFid = categories().find((cat) => cat.id !== "pano")?.id ?? null;
    const targetFolderId = activeCatId() !== "pano" ? activeCatId() : defaultFid;
    try {
      if (inTauri) {
        const nid = await notesUpsert({
          id: null,
          folderId: targetFolderId,
          title,
          category: targetFolderId ?? "general",
          isLocked: isSensitive,
          targetDomains: [],
          tags: ["ocr"],
        });
        if (nid) {
          await storageCreateNoteBlock({
            noteId: nid,
            title,
            blockType: isSensitive ? "secret" : "text",
            label: t("ocr.textLabel"),
            content: rawOcr,
            isLocked: isSensitive,
          });
          for (const ent of (ocrData?.entities ?? c.ocrEntities ?? []).slice(0, 5)) {
            await storageCreateNoteBlock({
              noteId: nid,
              title,
              blockType: isSensitive
                ? "secret"
                : ent.kind === "iban"
                  ? "iban"
                  : ent.kind === "url"
                    ? "url"
                    : "text",
              label: ent.label,
              content: ent.value,
              isLocked: isSensitive,
            });
          }
          await hydratePopup();
        }
      } else {
        setNotes((prev) => [
          {
            id: `ocr-note-${Date.now()}`,
            categoryId: targetFolderId ?? "genel",
            title,
            blocks: [
              {
                id: `ocr-blk-${Date.now()}`,
                label: t("ocr.textLabel"),
                value: rawOcr,
                type: isSensitive ? "secret" : "text",
                locked: isSensitive,
              },
            ],
            isLocked: isSensitive,
            isPinned: false,
            domains: [],
            tags: ["ocr"],
            updatedAt: Date.now(),
          },
          ...prev,
        ]);
      }
      toast(t("popup.savedToNoteToast"));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const editNoteInStudio = async (n: PopNote) => {
    try {
      if (inTauri) {
        await systemOpenNoteInStudio(n.id);
        await hidePopup();
      } else {
        await openWindow("manager");
      }
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const triggerNavIndex = async (
    idx: number,
    opts?: { plainTextOnly?: boolean; autoEnter?: boolean },
  ) => {
    if (openNoteObj()) {
      const on = openNoteObj();
      const blk = on?.blocks[idx];
      if (blk && on) {
        if (!canReadPopBlock(on, blk)) {
          setUnlockPin("");
          setUnlockModalNote(on);
          return;
        }
        await pasteIntoTarget(
          blk.value,
          blk.locked || blk.type === "secret",
          undefined,
          on.id,
          opts,
        );
        if (stickyOpen() && idx + 1 < on.blocks.length) {
          userMovedSelection = true;
          setSelectedIdx(idx + 1);
          scrollSelectedIntoView();
        }
      }
      return;
    }
    if (isSearchActive()) {
      const m = searchMatches()[idx];
      if (!m) return;
      if (m.kind === "clip") {
        await pasteIntoTarget(
          m.item.content,
          m.item.sensitivity !== "normal",
          m.item.id,
          undefined,
          opts,
        );
      } else if (m.kind === "totp") {
        await pasteTotpFromPopup(m.item, Boolean(opts?.autoEnter));
      } else {
        openNoteFromPopup(m.item, opts);
      }
      return;
    }
    if (activeCatId() === "pano") {
      recordCategoryUse("pano", 1.0);
      if (clipFilter() === "totp") {
        const rec = totps()[idx];
        if (rec) await pasteTotpFromPopup(rec, Boolean(opts?.autoEnter));
        return;
      }
      const c = renderedVisibleClips()[idx];
      if (c) {
        await pasteIntoTarget(c.content, c.sensitivity !== "normal", c.id, undefined, opts);
      }
      return;
    }
    const n = visibleCatNotes()[idx];
    if (n) {
      recordNoteUse(n.categoryId, n.id, 1.0);
      setLastUsedNoteId(n.id);
      openNoteFromPopup(n, opts);
    }
  };

  const createJoinedNoteFromSelection = async () => {
    const clipIds = bulkDelIds().filter((id) => clips().some((c) => c.id === id));
    if (clipIds.length === 0) return;
    const selected = clipIds
      .map((id) => clips().find((c) => c.id === id))
      .filter((c): c is PopClip => Boolean(c));
    if (selected.some((c) => c.isLocked) && !vaultUnlocked()) {
      toast(t("clip.peekVaultLocked"));
      return;
    }
    const defaultFid = categories().find((cat) => !cat.locked)?.id ?? (inTauri ? "" : "genel");
    const activeCatObj = categories().find((cat) => cat.id === activeCatId());
    const targetFolderId =
      activeCatId() && activeCatId() !== "pano" && (!activeCatObj?.locked || vaultUnlocked())
        ? activeCatId()
        : defaultFid;
    const convertible = selected.filter((c) => c.type !== "image" || Boolean(c.hasOcrText));
    try {
      if (inTauri) {
        await storageCreateNoteFromClips({
          clipIds,
          folderId: targetFolderId || null,
        });
        await hydratePopup();
      } else {
        const blocks: PopBlock[] = [];
        for (const clip of selected) {
          blocks.push({
            id: `pblk-${clip.id}`,
            label: t("sidebar.contentBlockLabel"),
            value: resolvedClipTexts()[clip.id] ?? clip.content,
            type: clip.sensitivity !== "normal" || clip.isLocked ? "secret" : "text",
            locked: Boolean(clip.isLocked),
          });
        }
        if (blocks.length > 0) {
          const nid = `pnote-${Date.now()}`;
          setNotes((prev) => [
            {
              id: nid,
              categoryId: targetFolderId || "genel",
              title: blocks[0].value.slice(0, 36) || t("common.clipDefault"),
              isLocked: false,
              isPinned: false,
              domains: [],
              blocks,
            },
            ...prev,
          ]);
        }
      }
      setBulkDelMode(false);
      setBulkDelIds([]);
      toast(
        t("clip.createdNoteToast", {
          n: convertible.length > 0 ? convertible.length : clipIds.length,
        }),
      );
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const handleDeleteSingleClip = async (c: PopClip) => {
    try {
      if (inTauri) {
        const deleted = await storageDeleteClip(c.id);
        if (!deleted) {
          toast(t("ctx.deleteFailed"));
          return;
        }
      }
      invalidateClipCache(c.id);
      setResolvedClipTexts((prev) => {
        if (!(c.id in prev)) return prev;
        const next = { ...prev };
        delete next[c.id];
        return next;
      });
      setClips((prev) => prev.filter((x) => x.id !== c.id));
      setBulkDelIds((prev) => prev.filter((id) => id !== c.id));
      toast(t("ctx.clipDeleted"));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const handleDeleteBulkClips = async () => {
    const ids = bulkDelIds();
    if (ids.length === 0) return;
    try {
      const res = inTauri
        ? await storageDeleteClipsBatch(ids)
        : { deleted: ids.length, skippedLocked: 0 };
      invalidateClipIds(ids);
      if (inTauri) await hydratePopup();
      else {
        const rm = new Set(ids);
        setClips((prev) => prev.filter((x) => !rm.has(x.id)));
      }
      setBulkDelMode(false);
      setBulkDelIds([]);
      toast(t("ctx.clipsDeleted", { n: res.deleted }));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const handleClearClips = async (includePinned: boolean) => {
    try {
      const res = inTauri
        ? await storageClearClips(includePinned)
        : {
            deleted: includePinned ? clips().length : clips().filter((c) => !c.pinned).length,
            skippedLocked: 0,
          };
      clearFullClipCache();
      setResolvedClipTexts({});
      if (inTauri) await hydratePopup();
      else setClips((prev) => (includePinned ? [] : prev.filter((c) => c.pinned)));
      setClearConfirmOpen(false);
      setBulkDelMode(false);
      setBulkDelIds([]);
      toast(includePinned ? t("ctx.clipsClearedAll") : t("ctx.clipsDeleted", { n: res.deleted }));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const unpinFavoriteQuickItem = async (fv: { id: string; isNote?: boolean; note?: PopNote }) => {
    if (fv.isNote && fv.note) {
      await togglePinPopupNote(fv.note);
    } else {
      const clip = clips().find((x) => x.id === fv.id);
      if (clip) await togglePinPopupClip(clip, false);
    }
    toast(t("popup.favRemovedToast"));
  };

  const resolveAndPasteSmartClip = async (
    c: PopClip,
    transform: (full: string) => string | null,
    fallbackText: string,
  ) => {
    let source = resolvedClipTexts()[c.id] ?? c.content;
    if (clipNeedsRemoteTextResolution(c) && !(c.id in resolvedClipTexts())) {
      const full = await resolveFullClipContent(c, {
        onRequireVaultUnlock: () => toast(t("popup.lockedNote")),
        onError: (msg) => toast(msg),
      });
      if (full === null) return;
      source = full;
      setResolvedClipTexts((prev) => ({ ...prev, [c.id]: full }));
    }
    const next = transform(source.trim()) ?? fallbackText;
    await pasteIntoTarget(next, false, c.id);
  };

  const copyTextOnlyToClipboard = async (text: string, isSensitive: boolean) => {
    try {
      await copySensitiveTextToClipboard(text, isSensitive);
      toast(t("popup.copiedOnlyToast"));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const copyClipToClipboardOnly = async (c: PopClip) => {
    if (c.type === "image" || c.type === "files") return;
    let source = resolvedClipTexts()[c.id] ?? c.content;
    if (clipNeedsRemoteTextResolution(c) && !(c.id in resolvedClipTexts())) {
      const full = await resolveFullClipContent(c, {
        onRequireVaultUnlock: () => toast(t("popup.lockedNote")),
        onError: (msg) => toast(msg),
      });
      if (full === null) return;
      source = full;
      setResolvedClipTexts((prev) => ({ ...prev, [c.id]: full }));
    }
    await copyTextOnlyToClipboard(source, c.sensitivity !== "normal" || Boolean(c.isLocked));
  };

  const copyNoteAllToClipboardOnly = async (n: PopNote) => {
    if (isPopNoteLocked(n)) {
      setUnlockPin("");
      setUnlockModalNote(n);
      return;
    }
    const readable = n.blocks.filter((b) => canReadPopBlock(n, b));
    if (readable.length === 0) {
      toast(t("popup.lockedNote"));
      return;
    }
    const text = readable.map((b) => b.value).join("\n");
    const isSec = readable.some((b) => b.locked || b.type === "secret");
    await copyTextOnlyToClipboard(text, isSec);
  };

  const duplicatePopupNote = async (n: PopNote) => {
    if (isPopNoteLocked(n)) {
      setUnlockPin("");
      setUnlockModalNote(n);
      return;
    }
    const copyTitle = `${n.title} ${t("popup.duplicateSuffix")}`;
    try {
      if (inTauri) {
        const nid = await notesUpsert({
          id: null,
          folderId: n.categoryId || null,
          title: copyTitle,
          category: n.categoryId || "general",
          isLocked: n.isLocked,
          targetDomains: [...(n.domains ?? [])],
          tags: [...(n.tags ?? [])],
        });
        if (nid) {
          for (const blk of n.blocks) {
            await storageCreateNoteBlock({
              noteId: nid,
              title: copyTitle,
              blockType: blk.type,
              label: blk.label,
              content: blk.value,
              isLocked: blk.locked || blk.type === "secret",
            });
          }
        }
        await hydratePopup();
      } else {
        setNotes((prev) => [
          {
            ...n,
            id: `pnote-dup-${Date.now()}`,
            title: copyTitle,
            isPinned: false,
            blocks: n.blocks.map((b, i) => ({ ...b, id: `pblk-dup-${Date.now()}-${i}` })),
          },
          ...prev,
        ]);
      }
      toast(t("popup.noteDuplicatedToast"));
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const trashPopupNoteWithUndo = async (n: PopNote) => {
    const snapshot = notes();
    setNotes((prev) => prev.filter((x) => x.id !== n.id));
    if (openNoteId() === n.id) setOpenNoteId(null);
    if (inlineEditNoteId() === n.id) setInlineEditNoteId(null);
    try {
      if (inTauri) await notesTrash(n.id);
      if (undoNoteTimer) clearTimeout(undoNoteTimer);
      setUndoNoteToast({ id: n.id, title: n.title });
      undoNoteTimer = setTimeout(() => {
        setUndoNoteToast(null);
        undoNoteTimer = undefined;
      }, 4500);
      toast(t("popup.noteTrashedToast"));
    } catch (e) {
      setNotes(snapshot);
      toast(formatIpcError(e));
    }
  };

  const undoLastTrashedNote = async () => {
    const entry = undoNoteToast();
    if (!entry) return;
    if (undoNoteTimer) {
      clearTimeout(undoNoteTimer);
      undoNoteTimer = undefined;
    }
    setUndoNoteToast(null);
    try {
      if (inTauri) {
        await notesRestoreTrashed(entry.id);
        await hydratePopup();
      }
    } catch (e) {
      toast(formatIpcError(e));
    }
  };

  const toggleExpandedNoteBlockTodo = async (note: PopNote, blk: PopBlock) => {
    const nextChecked = !blk.isChecked;
    setNotes((prev) =>
      prev.map((x) =>
        x.id === note.id
          ? {
              ...x,
              blocks: x.blocks.map((b) => (b.id === blk.id ? { ...b, isChecked: nextChecked } : b)),
            }
          : x,
      ),
    );
    if (inTauri) {
      try {
        await notesToggleBlockChecked(blk.id, nextChecked);
      } catch (e) {
        toast(formatIpcError(e));
      }
    }
  };

  const renderNoteCardTitle = (n: PopNote, locked: boolean) => {
    const ctxMatched = !locked && noteMatchesContext(n);
    return (
      <div class="p-title" style={{ display: "flex", "align-items": "center", gap: "4px" }}>
        <Show when={n.isPinned}>
          <span
            data-testid={`popup-note-pin-badge-${n.id}`}
            style={{ color: "var(--accent)", "flex-shrink": "0" }}
            aria-hidden="true"
          >
            ★
          </span>
        </Show>
        <span
          style={{ overflow: "hidden", "text-overflow": "ellipsis", "min-width": "0", flex: "1" }}
        >
          {n.title}
        </span>
        <Show when={lastUsedNoteId() === n.id}>
          <span
            class="badge-pill"
            data-testid={`popup-note-last-badge-${n.id}`}
            style={{
              "font-size": "9.5px",
              padding: "1px 5px",
              "flex-shrink": "0",
              opacity: "0.85",
            }}
          >
            {t("popup.lastUsedBadge")}
          </span>
        </Show>
        <Show when={ctxMatched}>
          <span class="p-note-ctx-badge" data-testid={`popup-note-ctx-badge-${n.id}`}>
            <span class="p-note-ctx-dot" aria-hidden="true" />
            {t("popup.contextMatchedBadge")}
          </span>
        </Show>
      </div>
    );
  };

  const renderNoteCardSub = (n: PopNote, locked: boolean) => {
    const metaTags = locked ? [] : (n.tags ?? []).slice(0, 2);
    const metaDomains = locked ? [] : (n.domains ?? []).slice(0, 1);
    return (
      <div class="p-sub" style={{ flex: "1", "min-width": "0" }}>
        {n.isLocked ? t("popup.lockedNote") : t("list.fieldsCount", { n: n.blocks.length })}
        <For each={metaTags}>{(tg) => <span class="p-note-meta-chip">#{tg}</span>}</For>
        <For each={metaDomains}>{(dom) => <span class="p-note-meta-chip">{dom}</span>}</For>
      </div>
    );
  };

  const pasteAndBurnNote = async (n: PopNote) => {
    if (isPopNoteLocked(n)) {
      openUnlockModalForNote(n);
      return;
    }
    const readable = n.blocks.filter((b) => canReadPopBlock(n, b));
    const joined = readable.map((b) => b.value).join("\n");
    if (!joined) {
      toast(t("popup.lockedNote"));
      return;
    }
    const isSec = readable.some((b) => b.locked || b.type === "secret");
    await pasteIntoTarget(joined, isSec, undefined, n.id, { burnAfterPasteNote: n });
  };

  const renderClipSmartStrip = (rawText: string, isSensitive: boolean, clipId?: string) => (
    <ClipSmartStrip
      rawText={rawText}
      isSensitive={isSensitive}
      clipId={clipId}
      onPasteText={(val, cid) => void pasteIntoTarget(val, false, cid)}
    />
  );

  const renderExpandedNoteBlocks = (note: PopNote) => (
    <div class="p-expanded-body">
      <Show
        when={!isPopNoteLocked(note)}
        fallback={
          <div class="p-expanded-locked">
            <span>{t("popup.lockedNote")}</span>
            <button
              type="button"
              class="btn xs"
              onClick={(ev) => {
                ev.stopPropagation();
                setUnlockPin("");
                setUnlockModalNote(note);
              }}
            >
              {t("modal.unlockBtn")}
            </button>
          </div>
        }
      >
        <div class="p-expanded-fields">
          <For each={note.blocks}>
            {(blk) => {
              const isSec = () => blk.locked || blk.type === "secret";
              const isMasked = () => (isSec() || blurOn()) && !peekedBlockIds()[blk.id];
              return (
                <div class="p-expanded-field-row">
                  <Show when={blk.type === "todo"}>
                    <button
                      type="button"
                      aria-pressed={Boolean(blk.isChecked)}
                      aria-label={blk.label || blk.value}
                      data-testid={`popup-exp-todo-${blk.id}`}
                      class={`p-expanded-todo-btn ${blk.isChecked ? "checked" : ""}`}
                      onClick={(ev) => {
                        ev.stopPropagation();
                        void toggleExpandedNoteBlockTodo(note, blk);
                      }}
                    >
                      {blk.isChecked ? "✓" : ""}
                    </button>
                  </Show>
                  <button
                    type="button"
                    data-testid={`popup-exp-paste-${blk.id}`}
                    class={`p-expanded-field-btn ${blk.type === "todo" && blk.isChecked ? "is-done" : ""}`}
                    title={t("popup.pasteBtn")}
                    onClick={(ev) => {
                      ev.stopPropagation();
                      void pasteIntoTarget(blk.value, isSec(), undefined, note.id, {
                        plainTextOnly: ev.shiftKey,
                        autoEnter: ev.ctrlKey,
                      });
                    }}
                  >
                    <Show when={note.blocks.length > 1 || blk.label}>
                      <span class="p-expanded-field-label">{blk.label}</span>
                    </Show>
                    <span class={isMasked() ? "secret-text" : ""}>{blk.value}</span>
                  </button>
                  <Show when={isSec()}>
                    <button
                      type="button"
                      class={`p-clip-action-btn ${peekedBlockIds()[blk.id] ? "active" : ""}`}
                      data-testid={`popup-exp-peek-${blk.id}`}
                      title={peekedBlockIds()[blk.id] ? t("clip.peekHideBtn") : t("clip.peekBtn")}
                      aria-label={
                        peekedBlockIds()[blk.id] ? t("clip.peekHideBtn") : t("clip.peekBtn")
                      }
                      onClick={(ev) => {
                        ev.stopPropagation();
                        togglePeekBlock(blk.id);
                      }}
                    >
                      <SfIcon name={peekedBlockIds()[blk.id] ? "eyeOff" : "eye"} size={11} />
                    </button>
                  </Show>
                  <button
                    type="button"
                    class="p-clip-action-btn"
                    data-testid={`popup-exp-copy-${blk.id}`}
                    title={t("popup.copyOnlyBtn")}
                    aria-label={t("popup.copyOnlyBtn")}
                    onClick={(ev) => {
                      ev.stopPropagation();
                      void copyTextOnlyToClipboard(blk.value, isSec());
                    }}
                  >
                    <SfIcon name="copy" size={11} />
                  </button>
                </div>
              );
            }}
          </For>
        </div>
      </Show>
    </div>
  );

  const renderNoteQuickActionButtons = (n: PopNote) => (
    <>
      <button
        type="button"
        class="p-clip-action-btn"
        data-testid={`popup-note-copy-${n.id}`}
        title={t("popup.copyOnlyBtn")}
        aria-label={t("popup.copyOnlyBtn")}
        onClick={(ev) => {
          ev.stopPropagation();
          void copyNoteAllToClipboardOnly(n);
        }}
      >
        <SfIcon name="copy" size={11} />
      </button>
      <button
        type="button"
        class={`p-clip-action-btn ${n.isPinned ? "active" : ""}`}
        data-testid={`popup-note-pin-${n.id}`}
        title={n.isPinned ? t("common.unpin") : t("common.pin")}
        aria-label={n.isPinned ? t("common.unpin") : t("common.pin")}
        onClick={(ev) => {
          ev.stopPropagation();
          void togglePinPopupNote(n);
        }}
      >
        <SfIcon name="star" size={11} />
      </button>
      <button
        type="button"
        class={`p-clip-action-btn ${inlineEditNoteId() === n.id ? "active" : ""}`}
        data-testid={`popup-note-card-edit-${n.id}`}
        title={t("popup.quickEditNoteTitle")}
        aria-label={t("popup.quickEditNoteTitle")}
        onClick={(ev) => {
          ev.stopPropagation();
          toggleInlineNoteEdit(n);
        }}
      >
        <SfIcon name="edit" size={11} />
      </button>
    </>
  );

  const fillQuickNoteFromClipboard = async () => {
    const latest = clips()[0];
    let text = "";
    if (latest && latest.type !== "image" && latest.type !== "files") {
      if (latest.isLocked || latest.sensitivity !== "normal") {
        toast(t("popup.lockedNote"));
        return;
      }
      const cached = resolvedClipTexts()[latest.id];
      if (typeof cached === "string" && cached.length > 0) {
        text = cached;
      } else if (clipNeedsRemoteTextResolution(latest)) {
        const full = await resolveFullClipContent(latest, {
          onRequireVaultUnlock: () => toast(t("popup.lockedNote")),
          onError: toast,
        });
        if (full === null) return;
        text = full;
        setResolvedClipTexts((prev) => ({ ...prev, [latest.id]: full }));
      } else {
        text = latest.content;
      }
    } else {
      text = popupCtx()?.clipboardPreview?.trim() ?? "";
    }
    if (!text.trim()) {
      toast(t("clip.emptyTitle"));
      return;
    }
    setQuickNoteBody(text);
    if (!quickNoteTitle().trim()) {
      setQuickNoteTitle(text.trim().split(/\r?\n/)[0].slice(0, 40));
    }
    quickNoteBodyRef?.focus();
  };

  const blockTypeOptions = () =>
    [
      ["text", t("ws.typeText")],
      ["secret", t("ws.typeSecret")],
      ["url", t("ws.typeUrl")],
      ["iban", t("ws.typeIban")],
      ["todo", t("ws.typeTodo")],
    ] as const;

  const renderInlineNoteEditor = (note: PopNote, inset = false) => (
    <fieldset
      aria-label={t("popup.quickEditNoteTitle")}
      class="popup-quick-card"
      data-testid="popup-inline-edit-form"
      style={inset ? { "margin-top": "5px" } : undefined}
      onClick={(ev) => ev.stopPropagation()}
      onKeyDown={(ev) => {
        if (ev.key === "Escape") {
          ev.stopPropagation();
          setInlineEditNoteId(null);
          setInlineEditSnippet("");
          syncPopupInputFocusOnBlur();
        }
      }}
    >
      <div class="popup-quick-row">
        <input
          class="input"
          data-testid="popup-inline-edit-title"
          style={{ flex: "1.4 1 120px" }}
          aria-label={t("popup.quickEditNoteTitle")}
          placeholder={t("popup.quickNoteTitlePh")}
          value={inlineEditTitle()}
          onFocus={() => {
            if (inTauri) void setPopupSearchFocus(true);
          }}
          onBlur={syncPopupInputFocusOnBlur}
          onInput={(e) => setInlineEditTitle(e.currentTarget.value)}
          onKeyDown={(e) => {
            if (e.ctrlKey && e.key === "Enter") {
              e.preventDefault();
              void handleSaveInlineNoteEdit(note);
            }
          }}
        />
        <select
          class="select"
          data-testid="popup-inline-edit-folder"
          aria-label={t("popup.quickNoteFolderAria")}
          style={{ flex: "1 1 95px" }}
          value={inlineEditFolderId()}
          onFocus={() => {
            if (inTauri) void setPopupSearchFocus(true);
          }}
          onBlur={syncPopupInputFocusOnBlur}
          onChange={(e) => setInlineEditFolderId(e.currentTarget.value)}
        >
          <For each={categories()}>{(cat) => <option value={cat.id}>{cat.name}</option>}</For>
        </select>
        <button
          type="button"
          data-testid="popup-inline-edit-pin"
          class={`btn xs ${inlineEditPinned() ? "primary" : ""}`}
          aria-pressed={inlineEditPinned()}
          title={t("popup.quickNotePinBtn")}
          onClick={() => setInlineEditPinned((v) => !v)}
        >
          ★
        </button>
      </div>
      <Index each={inlineEditBlocks()}>
        {(blk, bIdx) => (
          <div class="popup-edit-block-box">
            <div class="popup-quick-row">
              <input
                class="input"
                style={{ flex: "1.2 1 90px", height: "24px" }}
                aria-label={t("ws.blockLabelAria")}
                value={blk().label}
                onFocus={() => {
                  if (inTauri) void setPopupSearchFocus(true);
                }}
                onBlur={() => syncPopupInputFocusOnBlur()}
                onInput={(e) => {
                  const lbl = e.currentTarget.value;
                  setInlineEditBlocks((prev) =>
                    prev.map((item, idx) => (idx === bIdx ? { ...item, label: lbl } : item)),
                  );
                }}
              />
              <select
                class="select"
                style={{ flex: "0.9 1 78px", height: "24px" }}
                aria-label={t("ws.blockTypeAria")}
                value={blk().type}
                onFocus={() => {
                  if (inTauri) void setPopupSearchFocus(true);
                }}
                onBlur={() => syncPopupInputFocusOnBlur()}
                onChange={(e) => {
                  const nextType = e.currentTarget.value;
                  setInlineEditBlocks((prev) =>
                    prev.map((item, idx) =>
                      idx === bIdx
                        ? { ...item, type: nextType, locked: item.locked || nextType === "secret" }
                        : item,
                    ),
                  );
                }}
              >
                <For each={blockTypeOptions()}>
                  {([val, lbl]) => <option value={val}>{lbl}</option>}
                </For>
              </select>
              <button
                type="button"
                class={`btn xs ${blk().locked || blk().type === "secret" ? "primary" : ""}`}
                title={
                  blk().locked || blk().type === "secret" ? t("ws.blockSecret") : t("ws.blockOpen")
                }
                aria-label={
                  blk().locked || blk().type === "secret" ? t("ws.blockSecret") : t("ws.blockOpen")
                }
                aria-pressed={blk().locked || blk().type === "secret"}
                onClick={() =>
                  setInlineEditBlocks((prev) =>
                    prev.map((item, idx) =>
                      idx === bIdx ? { ...item, locked: !item.locked } : item,
                    ),
                  )
                }
              >
                <SfIcon name="lock" size={11} />
              </button>
              <Show when={inlineEditBlocks().length > 1}>
                <button
                  type="button"
                  class="btn xs"
                  aria-label={t("ws.deleteBlock")}
                  title={t("ws.deleteBlock")}
                  onClick={() =>
                    setInlineEditBlocks((prev) => prev.filter((_, idx) => idx !== bIdx))
                  }
                >
                  <SfIcon name="closeX" size={11} />
                </button>
              </Show>
            </div>
            <textarea
              class="textarea"
              rows={2}
              style={{ "font-size": "11.5px" }}
              value={blk().value}
              onFocus={() => {
                if (inTauri) void setPopupSearchFocus(true);
              }}
              onBlur={() => syncPopupInputFocusOnBlur()}
              onInput={(e) => {
                const val = e.currentTarget.value;
                setInlineEditBlocks((prev) =>
                  prev.map((item, idx) => (idx === bIdx ? { ...item, value: val } : item)),
                );
              }}
              onKeyDown={(e) => {
                if (e.ctrlKey && e.key === "Enter") {
                  e.preventDefault();
                  void handleSaveInlineNoteEdit(note);
                }
              }}
            />
          </div>
        )}
      </Index>
      <div class="popup-quick-row">
        <input
          class="input"
          data-testid="popup-inline-edit-tags"
          style={{ flex: "1 1 110px" }}
          placeholder={t("popup.quickNoteTagsPh")}
          value={inlineEditTags()}
          onFocus={() => {
            if (inTauri) void setPopupSearchFocus(true);
          }}
          onBlur={syncPopupInputFocusOnBlur}
          onInput={(e) => setInlineEditTags(e.currentTarget.value)}
        />
        <input
          class="input"
          data-testid="popup-inline-edit-domains"
          style={{ flex: "1 1 110px" }}
          placeholder={t("popup.quickNoteDomainsPh")}
          value={inlineEditDomains()}
          onFocus={() => {
            if (inTauri) void setPopupSearchFocus(true);
          }}
          onBlur={syncPopupInputFocusOnBlur}
          onInput={(e) => setInlineEditDomains(e.currentTarget.value)}
        />
        <input
          class="input"
          data-testid="popup-inline-edit-snippet"
          style={{ flex: "1 1 100px" }}
          placeholder={t("popup.snippetTriggerPh")}
          value={inlineEditSnippet()}
          onFocus={() => {
            if (inTauri) void setPopupSearchFocus(true);
          }}
          onBlur={syncPopupInputFocusOnBlur}
          onInput={(e) => setInlineEditSnippet(e.currentTarget.value)}
        />
      </div>
      <div style={{ display: "flex", gap: "4px", "flex-wrap": "wrap" }}>
        {(
          [
            [t("popup.tplChipAsk"), "{{girdi:Ad}}"],
            [t("popup.tplChipDate"), "{{tarih}}"],
            [t("popup.tplChipTime"), "{{saat}}"],
            [t("popup.tplChipClip"), "{{pano}}"],
            [t("popup.tplChipCounter"), "{{sayac:0001}}"],
          ] as const
        ).map(([lbl, tok]) => (
          <button
            type="button"
            class="btn xs"
            onClick={() =>
              setInlineEditBlocks((prev) => {
                if (prev.length === 0) return prev;
                const copy = [...prev];
                const last = copy[copy.length - 1];
                copy[copy.length - 1] = {
                  ...last,
                  value: last.value ? `${last.value} ${tok}` : tok,
                };
                return copy;
              })
            }
          >
            {lbl}
          </button>
        ))}
      </div>
      <div
        style={{
          display: "flex",
          gap: "6px",
          "justify-content": "space-between",
          "align-items": "center",
        }}
      >
        <button
          type="button"
          class="btn xs"
          data-testid="popup-inline-edit-add-block"
          onClick={() =>
            setInlineEditBlocks((prev) => [
              ...prev,
              {
                id: `new-blk-${Date.now()}-${prev.length}`,
                label: `${t("sidebar.contentBlockLabel")} ${prev.length + 1}`,
                value: "",
                type: "text",
                locked: false,
                isChecked: null,
              },
            ])
          }
        >
          {t("popup.addBlockBtn")}
        </button>
        <div style={{ display: "flex", gap: "6px" }}>
          <button
            type="button"
            class="btn xs"
            onClick={() => {
              setInlineEditNoteId(null);
              setInlineEditSnippet("");
              syncPopupInputFocusOnBlur();
            }}
          >
            {t("common.cancel")}
          </button>
          <button
            type="button"
            class="btn xs primary"
            data-testid="popup-inline-edit-save"
            onClick={() => void handleSaveInlineNoteEdit(note)}
          >
            {t("common.save")}
          </button>
        </div>
      </div>
    </fieldset>
  );

  return (
    <div class="mini-popup-root">
      <div
        class="mini-popup"
        role="dialog"
        aria-label={t("sidebar.miniPano")}
        onWheel={(ev) => handlePopupWheelZoom(ev)}
        onDragOver={(ev) => {
          if (ev.dataTransfer?.types?.includes("text/plain")) {
            ev.preventDefault();
          }
        }}
        onDrop={(ev) => {
          const txt = ev.dataTransfer?.getData("text/plain")?.trim();
          if (!txt) return;
          ev.preventDefault();
          setDropShelfItems((prev) => [
            { id: `drop-${Date.now()}`, label: txt.slice(0, 32), text: txt },
            ...prev.slice(0, 4),
          ]);
          toast(t("popup.dropSavedToast"));
        }}
      >
        <div class="popup-header">
          <div
            class="popup-drag-bar"
            data-testid="popup-drag-bar"
            aria-hidden="true"
            title={t("popup.dragMoveHint")}
            onPointerDown={(ev) => startPopupWindowDrag(ev)}
          >
            <span class="popup-drag-pill" aria-hidden="true" />
          </div>
          <div class="popup-top-row">
            <div
              style={{
                display: "flex",
                gap: "4px",
                "align-items": "center",
                "min-width": "0",
                flex: "1",
              }}
            >
              <div class="context-pill">
                <SfIcon name="sparkles" size={12} />
                <span>{t("sidebar.miniPano")}</span>
              </div>
              <button
                type="button"
                data-testid="popup-sticky-toggle"
                class={`popup-sticky-btn ${stickyOpen() ? "active" : ""}`}
                aria-pressed={stickyOpen()}
                title={t("popup.stickyOpenHint")}
                aria-label={t("popup.stickyOpenBtn")}
                onClick={() => toggleStickyPopup()}
              >
                <SfIcon name="pinTop" size={12} />
              </button>
              <button
                type="button"
                data-testid="popup-pin-pos-btn"
                class={`popup-sticky-btn ${popupPinnedPos() ? "active" : ""}`}
                aria-pressed={popupPinnedPos()}
                title={t("popup.pinPosBtn")}
                aria-label={t("popup.pinPosBtn")}
                onClick={() => void togglePinPopupPosition()}
              >
                <SfIcon name="pin" size={12} />
              </button>
              <button
                type="button"
                data-testid="popup-plain-paste-btn"
                class={`popup-sticky-btn ${alwaysPlainPaste() ? "active" : ""}`}
                aria-pressed={alwaysPlainPaste()}
                title={t("popup.alwaysPlainBtn")}
                aria-label={t("popup.alwaysPlainBtn")}
                style={{ "font-size": "9px", "font-weight": "800", "letter-spacing": "-0.02em" }}
                onClick={() => void toggleAlwaysPlainPaste()}
              >
                TXT
              </button>
              <button
                type="button"
                data-testid="popup-serial-paste-btn"
                class={`popup-sticky-btn ${serialPaste() ? "active" : ""}`}
                aria-pressed={serialPaste()}
                title={t("popup.serialPasteBtn")}
                aria-label={t("popup.serialPasteBtn")}
                onClick={() => void toggleSerialPaste()}
              >
                <SfIcon name="arrowDown" size={12} />
              </button>
              <button
                type="button"
                data-testid="popup-help-toggle"
                class={`btn xs ${kbdHelpOpen() ? "primary" : ""}`}
                title={t("popup.helpBtnTitle")}
                aria-label={t("popup.helpBtnTitle")}
                style={{ padding: "2px 6px", "font-weight": "700" }}
                onClick={() => setKbdHelpOpen((v) => !v)}
              >
                ?
              </button>
            </div>

            <div class="popup-top-actions">
              <button
                type="button"
                data-testid="popup-quick-note-toggle"
                class={`btn xs ${quickNoteOpen() ? "primary" : ""}`}
                aria-pressed={quickNoteOpen()}
                title={t("popup.slashQuickNote")}
                aria-label={t("popup.slashQuickNote")}
                onClick={() => {
                  if (quickNoteOpen()) {
                    setQuickNoteOpen(false);
                    syncPopupInputFocusOnBlur();
                  } else {
                    openInlineQuickNote();
                  }
                }}
              >
                {t("popup.quickNoteShortBtn")}
              </button>
              <button
                type="button"
                data-testid="popup-pano-btn"
                class={`btn xs ${activeCatId() === "pano" && !openNoteId() ? "primary" : ""}`}
                aria-pressed={activeCatId() === "pano" && !openNoteId()}
                onClick={() => {
                  if (activeCatId() === "pano" && !openNoteId()) {
                    const nextId = pickInitialCategoryId(categories());
                    setActiveCatId(nextId === "pano" ? (categories()[0]?.id ?? "") : nextId);
                  } else {
                    setActiveCatId("pano");
                    recordCategoryUse("pano", 0.25);
                    setOpenNoteId(null);
                  }
                }}
              >
                {t("popup.panoCat")}
              </button>
              <button
                type="button"
                data-testid="popup-main-studio-btn"
                class="btn xs"
                onClick={() => {
                  void openWindow("manager");
                  hidePopupAndClear();
                }}
              >
                {t("popup.mainStudioBtn")}
              </button>
              <button
                type="button"
                class="btn-icon"
                aria-label={t("common.close")}
                onClick={() => hidePopupAndClear()}
              >
                <SfIcon name="closeX" size={13} />
              </button>
            </div>
          </div>

          <div class="cat-strip-wrap" ref={catRowWrapRef}>
            <button
              type="button"
              class="btn-icon"
              onClick={() => {
                if (catStripRef) catStripRef.scrollLeft -= 120;
              }}
            >
              ‹
            </button>
            <div
              ref={catStripRef}
              class="cat-strip"
              onWheel={(e) => {
                e.preventDefault();
                if (catStripRef) catStripRef.scrollLeft += e.deltaY !== 0 ? e.deltaY : e.deltaX;
              }}
            >
              <For each={categories().filter((c) => !c.parentId)}>
                {(c) => (
                  <button
                    type="button"
                    data-folder-tone={folderToneForCat(c.id)}
                    draggable={true}
                    class={`cat-chip ${activeRootCatId() === c.id && !openNoteId() ? "active" : ""} ${dropFolderId() === c.id ? "drag-over-folder" : ""}`}
                    onDragStart={(ev) => {
                      setDragFolderId(c.id);
                      ev.dataTransfer?.setData("text/panom-folder", c.id);
                    }}
                    onDragEnd={() => {
                      setDragFolderId(null);
                      setDropFolderId(null);
                    }}
                    onDragOver={(ev) => {
                      ev.preventDefault();
                      setDropFolderId(c.id);
                    }}
                    onDragLeave={() => {
                      if (dropFolderId() === c.id) setDropFolderId(null);
                    }}
                    onDrop={async (ev) => {
                      ev.preventDefault();
                      setDropFolderId(null);
                      const srcFid =
                        dragFolderId() || ev.dataTransfer?.getData("text/panom-folder") || "";
                      if (srcFid && srcFid !== c.id) {
                        setDragFolderId(null);
                        await handleReorderFolders(srcFid, c.id);
                        return;
                      }
                      const droppedClipId = ev.dataTransfer?.getData("application/x-panom-clip");
                      if (droppedClipId) {
                        if (inTauri) {
                          try {
                            await storageCreateNoteFromClips({
                              clipIds: [droppedClipId],
                              folderId: c.id,
                            });
                            await hydratePopup();
                            toast(t("popup.clipDroppedFolderToast", { folder: c.name }));
                          } catch (err) {
                            toast(formatIpcError(err));
                          }
                        } else {
                          const clipObj = clips().find((x) => x.id === droppedClipId);
                          if (clipObj) {
                            setNotes((prev) => [
                              {
                                id: `pnote-${Date.now()}`,
                                categoryId: c.id,
                                title: clipObj.title,
                                isLocked: false,
                                isPinned: false,
                                domains: [],
                                blocks: [
                                  {
                                    id: `pblk-${Date.now()}`,
                                    label: t("sidebar.contentBlockLabel"),
                                    value: clipObj.content,
                                    type: "text",
                                    locked: false,
                                  },
                                ],
                              },
                              ...prev,
                            ]);
                            toast(t("popup.clipDroppedFolderToast", { folder: c.name }));
                          }
                        }
                      }
                    }}
                    onClick={() => {
                      setActiveCatId(c.id);
                      recordCategoryUse(c.id, 0.25);
                      setOpenNoteId(null);
                    }}
                  >
                    <span class="folder-color-dot" aria-hidden="true" />
                    <span>{c.name}</span>
                  </button>
                )}
              </For>
            </div>
            <button
              type="button"
              class="btn-icon"
              onClick={() => {
                if (catStripRef) catStripRef.scrollLeft += 120;
              }}
            >
              ›
            </button>
            <Show when={activeCatId() !== "pano" && !openNoteId()}>
              <button
                type="button"
                data-testid="popup-top-subcat-btn"
                class={`btn xs ${subcatCreateOpen() ? "primary" : ""}`}
                aria-pressed={subcatCreateOpen()}
                title={t("sidebar.addSubcategory")}
                aria-label={t("sidebar.addSubcategory")}
                style={{ "flex-shrink": "0" }}
                onClick={() => {
                  setSubcatCreateOpen((v) => !v);
                  setSubcatTreeOpen(false);
                }}
              >
                {t("popup.subcatAddBtn")}
              </button>
            </Show>
          </div>

          <Show
            when={
              activeCatId() !== "pano" &&
              !openNoteId() &&
              (activeFolderPath().length > 1 ||
                activeChildFolders().length > 0 ||
                subcatCreateOpen())
            }
          >
            <div
              class="popup-sub-rail-wrap"
              data-testid="popup-sub-rail-wrap"
              data-folder-tone={folderToneForCat(activeRootCatId())}
            >
              <span
                class="popup-sub-pointer"
                aria-hidden="true"
                style={{ left: `${subPointerLeft()}px` }}
              />
              <div class="popup-sub-rail" data-testid="popup-subcat-strip">
                <button
                  type="button"
                  class={`popup-tree-btn ${subcatTreeOpen() ? "active" : ""}`}
                  data-testid="popup-subcat-tree-btn"
                  title={t("popup.subcatTreeBtn")}
                  aria-label={t("popup.subcatTreeBtn")}
                  onClick={() => setSubcatTreeOpen((v) => !v)}
                >
                  <SfIcon name="folder" size={11} />
                </button>
                <button
                  type="button"
                  class="btn-icon popup-sub-scroll-btn"
                  data-testid="popup-sub-scroll-left"
                  aria-label="Sola kaydır"
                  onClick={() => {
                    if (subStripRef) subStripRef.scrollLeft -= 120;
                  }}
                >
                  ‹
                </button>
                <div
                  class="popup-sub-scroll"
                  ref={subStripRef}
                  onWheel={(e) => {
                    if (subStripRef) subStripRef.scrollLeft += e.deltaY !== 0 ? e.deltaY : e.deltaX;
                  }}
                >
                  <Show when={activeParentCat()}>
                    {(parent) => (
                      <button
                        type="button"
                        class="popup-sub-back-btn"
                        data-testid="popup-sub-back-btn"
                        onClick={() => {
                          setActiveCatId(parent().id);
                          setSelectedIdx(0);
                          setSubcatTreeOpen(false);
                        }}
                      >
                        ‹ {parent().name}
                      </button>
                    )}
                  </Show>
                  <Show when={activeChildFolders().length > 0}>
                    <span class="popup-subcat-chip active">
                      <span>
                        {activeParentCat()
                          ? `${categories().find((c) => c.id === activeCatId())?.name ?? ""} (${t("popup.subcatAll")})`
                          : t("popup.subcatAll")}
                      </span>
                      <span class="popup-subcat-count">{countNotesRecursive(activeCatId())}</span>
                    </span>
                  </Show>
                  <For each={displayedSubFolders()}>
                    {(ch) => (
                      <button
                        type="button"
                        class={`popup-subcat-chip ${ch.id === activeCatId() ? "active" : ""}`}
                        data-testid={`popup-subcat-chip-${ch.id}`}
                        onClick={(e) => {
                          setActiveCatId(ch.id);
                          setSelectedIdx(0);
                          setSubcatTreeOpen(false);
                          e.currentTarget.scrollIntoView?.({
                            block: "nearest",
                            inline: "nearest",
                            behavior: "smooth",
                          });
                        }}
                      >
                        <span>{ch.name}</span>
                        <span class="popup-subcat-count">{countNotesRecursive(ch.id)}</span>
                        <Show when={getDirectChildFolders(categories(), ch.id).length > 0}>
                          <span aria-hidden="true" style={{ opacity: "0.65" }}>
                            ›
                          </span>
                        </Show>
                      </button>
                    )}
                  </For>
                </div>
                <button
                  type="button"
                  class="btn-icon popup-sub-scroll-btn"
                  data-testid="popup-sub-scroll-right"
                  aria-label="Sağa kaydır"
                  onClick={() => {
                    if (subStripRef) subStripRef.scrollLeft += 120;
                  }}
                >
                  ›
                </button>
              </div>

              <Show when={subcatCreateOpen()}>
                <div style={{ display: "flex", gap: "4px", "margin-top": "5px" }}>
                  <input
                    type="text"
                    class="input"
                    data-testid="popup-subcat-input"
                    style={{ "font-size": "11.5px", padding: "3px 7px", flex: "1" }}
                    placeholder={t("popup.subcatAddPrompt", {
                      name: categories().find((c) => c.id === activeCatId())?.name ?? "",
                    })}
                    value={subcatNewName()}
                    onFocus={() => {
                      if (inTauri) void setPopupSearchFocus(true);
                    }}
                    onBlur={syncPopupInputFocusOnBlur}
                    onInput={(e) => setSubcatNewName(e.currentTarget.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        e.preventDefault();
                        void createPopupSubcategory();
                      }
                    }}
                  />
                  <button
                    type="button"
                    class="btn xs primary"
                    data-testid="popup-subcat-save-btn"
                    onClick={() => void createPopupSubcategory()}
                  >
                    {t("common.save")}
                  </button>
                </div>
              </Show>
            </div>
          </Show>

          <Show when={subcatTreeOpen()}>
            <div class="popup-tree-popover" data-testid="popup-subcat-tree-popover">
              <For each={flattenFolderTree(categories())}>
                {({ folder, depth }) => (
                  <button
                    type="button"
                    class={`popup-tree-row ${folder.id === activeCatId() ? "active" : ""}`}
                    data-testid={`popup-tree-node-${folder.id}`}
                    style={{ "padding-left": `${8 + depth * 14}px` }}
                    onClick={() => {
                      setActiveCatId(folder.id);
                      setSelectedIdx(0);
                      setSubcatTreeOpen(false);
                    }}
                  >
                    <span>
                      {depth > 0 ? "↳ " : ""}
                      {folder.name}
                    </span>
                    <span class="popup-subcat-count">{countNotesRecursive(folder.id)}</span>
                  </button>
                )}
              </For>
            </div>
          </Show>

          <Show when={quickSession()}>
            {(qs) => (
              <QuickActionsPanel
                session={qs()}
                blurOn={blurOn()}
                onToast={toast}
                onSessionChange={setQuickSession}
                onDidCompleteAction={() => {
                  void maybeHideAfterAction();
                }}
              />
            )}
          </Show>

          <div class="search-box">
            <span class="search-box-icon">
              <SfIcon name="search" size={13} />
            </span>
            <input
              ref={searchInputRef}
              class="input"
              style={{ height: "28px", "padding-inline-end": "30px" }}
              placeholder={t("popup.searchPlaceholder")}
              value={searchQuery()}
              onInput={(e) => {
                setOpenNoteId(null);
                setSearchQuery(e.currentTarget.value);
              }}
              onFocus={() => {
                capturePreSearchSelection();
                void setPopupSearchFocus(true);
              }}
              onBlur={syncPopupInputFocusOnBlur}
            />
            <button
              type="button"
              class={`btn xs search-slash-btn ${slashPaletteOpen() || searchQuery().trim().startsWith("/") ? "primary" : ""}`}
              aria-label={t("popup.slashBtnAria")}
              title={t("popup.slashBtnAria")}
              onClick={() => {
                setSlashPaletteOpen((v) => !v);
                searchInputRef?.focus();
              }}
            >
              /
            </button>
          </div>
          <Show when={slashPaletteOpen() || searchQuery().trim().startsWith("/")}>
            <div class="slash-palette" role="toolbar" aria-label={t("popup.slashBtnAria")}>
              {(
                [
                  ["/link", t("popup.slashLink")],
                  ["/resim", t("popup.slashImg")],
                  ["/sabit", t("popup.slashPin")],
                  ["/sifre", t("popup.slashSecret")],
                  ["/todo", t("popup.slashTodo")],
                  ["/2fa", t("popup.slashTotp")],
                  ["/iban", t("popup.slashIban")],
                  ["/dosya", t("clip.filterFiles")],
                ] as const
              ).map(([cmd, label]) => (
                <button
                  type="button"
                  class={`btn xs slash-chip ${parsedSlashQuery().cmd === cmd ? "primary" : ""}`}
                  onClick={() => {
                    setOpenNoteId(null);
                    setSearchQuery(`${cmd} `);
                    setSlashPaletteOpen(false);
                    searchInputRef?.focus();
                  }}
                >
                  <span class="mono">{cmd}</span>
                  <span>{label}</span>
                </button>
              ))}
              {(
                [
                  ["/ocr", t("popup.slashOcr")],
                  ["/qr", t("popup.slashQr")],
                  ["/form", t("form.smartFillBtn")],
                  ["/renk", t("popup.slashColor")],
                  ["/not", t("popup.slashQuickNote")],
                  ["/tema", t("popup.slashTheme")],
                  ["/gizle", t("popup.slashPrivacy")],
                  ["/studio", t("popup.slashStudio")],
                ] as const
              ).map(([cmd, label]) => (
                <button
                  type="button"
                  class="btn xs slash-chip"
                  onClick={() => void runSlashActionCommand(cmd)}
                >
                  <span class="mono">{cmd}</span>
                  <span>{label}</span>
                </button>
              ))}
            </div>
          </Show>
        </div>

        <div class="popup-body" ref={popupBodyRef} tabIndex={-1} style={{ outline: "none" }}>
          <ShortcutHelpCard open={kbdHelpOpen()} onClose={() => setKbdHelpOpen(false)} />
          <Show when={dropShelfItems().length > 0}>
            <div
              data-testid="popup-drop-shelf"
              style={{
                display: "flex",
                gap: "4px",
                "flex-wrap": "wrap",
                "margin-bottom": "6px",
              }}
            >
              <For each={dropShelfItems()}>
                {(item) => (
                  <button
                    type="button"
                    class="btn xs"
                    data-testid={`popup-drop-item-${item.id}`}
                    onClick={() => void pasteIntoTarget(item.text, false)}
                  >
                    <SfIcon name="file" size={11} />
                    <span>{item.label}</span>
                  </button>
                )}
              </For>
            </div>
          </Show>
          <Show when={liveCalcMatch()}>
            {(cm) => (
              <div
                class="popup-quick-card"
                data-testid="popup-calc-pill"
                style={{
                  "margin-bottom": "6px",
                  display: "flex",
                  "flex-direction": "row",
                  "align-items": "center",
                  "justify-content": "space-between",
                  gap: "8px",
                }}
              >
                <span class="mono" style={{ "font-size": "11.5px", "font-weight": "700" }}>
                  {t("popup.calcResultLabel", { expr: cm().expr, val: cm().val })}
                </span>
                <button
                  type="button"
                  class="btn xs primary"
                  data-testid="popup-calc-paste-btn"
                  onClick={() => void pasteIntoTarget(cm().val, false)}
                >
                  {t("popup.oneTimeEditPasteBtn")}
                </button>
              </div>
            )}
          </Show>
          <Show when={ctxBindSuggestion()}>
            {(sug) => (
              <div
                class="popup-quick-card"
                data-testid="popup-ctx-suggest-banner"
                style={{
                  "margin-bottom": "6px",
                  display: "flex",
                  "flex-direction": "row",
                  "align-items": "center",
                  "justify-content": "space-between",
                  gap: "6px",
                  "font-size": "11.5px",
                }}
              >
                <span style={{ overflow: "hidden", "text-overflow": "ellipsis" }}>
                  {t("popup.ctxSuggestBind", { ctx: sug().ctxKey })}{" "}
                  <strong>{sug().note.title}</strong>
                </span>
                <div style={{ display: "flex", gap: "4px", "flex-shrink": "0" }}>
                  <button
                    type="button"
                    class="btn xs primary"
                    data-testid="popup-ctx-suggest-bind-btn"
                    onClick={async () => {
                      const { ctxKey, note } = sug();
                      const nextDomains = Array.from(new Set([...(note.domains ?? []), ctxKey]));
                      try {
                        if (inTauri) {
                          await notesUpsert({
                            id: note.id,
                            folderId: note.categoryId,
                            title: note.title,
                            category: note.categoryId,
                            isLocked: note.isLocked,
                            targetDomains: nextDomains,
                            tags: note.tags ?? [],
                          });
                          await hydratePopup();
                        } else {
                          setNotes((prev) =>
                            prev.map((x) =>
                              x.id === note.id ? { ...x, domains: nextDomains } : x,
                            ),
                          );
                        }
                        setCtxBindSuggestion(null);
                        toast(t("popup.ctxBoundToast"));
                      } catch (e) {
                        toast(formatIpcError(e));
                      }
                    }}
                  >
                    {t("popup.ctxSuggestBindBtn")}
                  </button>
                  <button
                    type="button"
                    class="btn xs"
                    data-testid="popup-ctx-suggest-dismiss-btn"
                    onClick={() => {
                      dismissContextNoteSuggestion(sug().ctxKey, sug().note.id);
                      setCtxBindSuggestion(null);
                    }}
                  >
                    {t("popup.ctxSuggestDismiss")}
                  </button>
                </div>
              </div>
            )}
          </Show>
          <Show when={uipiBanner()}>
            {(ub) => (
              <div
                class="uipi-alert-banner"
                role="status"
                aria-live="assertive"
                onMouseEnter={() => {
                  if (uipiHideTimer) {
                    clearTimeout(uipiHideTimer);
                    uipiHideTimer = undefined;
                  }
                }}
                onMouseLeave={() => {
                  if (uipiBanner()) {
                    scheduleUipiAutoHide(1500);
                  }
                }}
              >
                <div class="uipi-alert-main">
                  <div class="uipi-alert-title">
                    {t("popup.uipiBannerTitle")}
                    {ub().targetProcess ? ` · ${ub().targetProcess}` : ""}
                  </div>
                  <div class="uipi-alert-sub">
                    {ub().msg}
                    <Show when={(ub().wipeSecs ?? 0) > 0}>
                      {" "}
                      ·{" "}
                      <span class="badge warn mono">
                        {t("popup.uipiWipeCountdown", { secs: ub().wipeSecs ?? 0 })}
                      </span>
                    </Show>
                  </div>
                </div>
                <button
                  type="button"
                  class="btn-icon"
                  aria-label={t("common.close")}
                  title={t("common.close")}
                  onClick={() => clearUipiBanner()}
                >
                  <SfIcon name="closeX" size={12} />
                </button>
              </div>
            )}
          </Show>

          {/* Çoklu Şablon Girdi Formu ({{girdi:...}}) */}
          <Show when={popupPrompt()}>
            {(pr) => (
              <form
                class="tpl-prompt-card"
                onKeyDown={(e) => {
                  if (e.ctrlKey && e.key === "Enter") {
                    e.preventDefault();
                    void pr().onSubmit(pr().values, true);
                  }
                }}
                onSubmit={(e) => {
                  e.preventDefault();
                  void pr().onSubmit(pr().values);
                }}
              >
                <div class="row-between">
                  <strong style={{ "font-size": "12px" }}>
                    {pr().title || t("modal.tplPromptTitle")}
                  </strong>
                  <button
                    type="button"
                    class="btn xs"
                    onClick={() => {
                      setPopupPrompt(null);
                      if (inTauri) void setPopupSearchFocus(false);
                    }}
                  >
                    {t("common.cancel")}
                  </button>
                </div>
                <div class="text-xs muted">{t("modal.tplPromptDesc")}</div>
                <For each={pr().fields}>
                  {(field) => (
                    <label class="col gap-xs">
                      <span class="text-xs">{field}</span>
                      <input
                        class="input"
                        type={isSensitivePromptField(field) ? "password" : "text"}
                        style={{ height: "28px" }}
                        aria-label={field}
                        placeholder={t("modal.tplPromptPlaceholder")}
                        value={pr().values[field] ?? ""}
                        onFocus={() => {
                          if (inTauri) void setPopupSearchFocus(true);
                        }}
                        onBlur={syncPopupInputFocusOnBlur}
                        onInput={(e) => {
                          const v = e.currentTarget.value;
                          setPopupPrompt((prev) =>
                            prev ? { ...prev, values: { ...prev.values, [field]: v } } : prev,
                          );
                        }}
                      />
                    </label>
                  )}
                </For>
                <div class="row justify-end" style={{ gap: "6px" }}>
                  <button
                    type="button"
                    class="btn xs"
                    data-testid="popup-tpl-submit-enter"
                    onClick={() => void pr().onSubmit(pr().values, true)}
                  >
                    {t("popup.tplPromptSubmitEnter")}
                  </button>
                  <button type="submit" class="btn xs primary">
                    {t("modal.tplPromptSubmit")}
                  </button>
                </div>
              </form>
            )}
          </Show>

          {/* Üstten Açılan Gelişmiş Hızlı Not Ekleme Kartı */}
          <Show when={!openNoteObj() && quickNoteOpen()}>
            <fieldset
              aria-label={t("popup.slashQuickNote")}
              class="popup-quick-card"
              data-testid="popup-quick-note-drawer"
              onKeyDown={(e) => {
                if (e.key === "Escape") {
                  e.stopPropagation();
                  setQuickNoteOpen(false);
                  syncPopupInputFocusOnBlur();
                }
              }}
            >
              <div class="popup-quick-row">
                <select
                  class="select"
                  data-testid="popup-quick-note-folder"
                  aria-label={t("popup.quickNoteFolderAria")}
                  style={{ flex: "1.2 1 110px" }}
                  value={quickNoteFolderId()}
                  onFocus={() => {
                    if (inTauri) void setPopupSearchFocus(true);
                  }}
                  onBlur={syncPopupInputFocusOnBlur}
                  onChange={(e) => setQuickNoteFolderId(e.currentTarget.value)}
                >
                  <For each={categories()}>
                    {(cat) => <option value={cat.id}>{cat.name}</option>}
                  </For>
                </select>
                <select
                  class="select"
                  data-testid="popup-quick-note-type"
                  aria-label={t("ws.blockTypeAria")}
                  style={{ flex: "0.9 1 82px" }}
                  value={quickNoteType()}
                  onFocus={() => {
                    if (inTauri) void setPopupSearchFocus(true);
                  }}
                  onBlur={syncPopupInputFocusOnBlur}
                  onChange={(e) => setQuickNoteType(e.currentTarget.value)}
                >
                  <For each={blockTypeOptions()}>
                    {([val, lbl]) => <option value={val}>{lbl}</option>}
                  </For>
                </select>
                <button
                  type="button"
                  data-testid="popup-quick-note-pin"
                  class={`btn xs ${quickNotePinned() ? "primary" : ""}`}
                  aria-pressed={quickNotePinned()}
                  title={t("popup.quickNotePinBtn")}
                  onClick={() => setQuickNotePinned((v) => !v)}
                >
                  ★
                </button>
                <button
                  type="button"
                  data-testid="popup-quick-note-lock"
                  class={`btn xs ${quickNoteLocked() || quickNoteType() === "secret" ? "primary" : ""}`}
                  aria-pressed={quickNoteLocked() || quickNoteType() === "secret"}
                  title={t("popup.quickNoteLockBtn")}
                  aria-label={t("popup.quickNoteLockBtn")}
                  onClick={() => setQuickNoteLocked((v) => !v)}
                >
                  <SfIcon name="lock" size={11} />
                </button>
                <button
                  type="button"
                  data-testid="popup-quick-note-from-clip"
                  class="btn xs"
                  onClick={() => void fillQuickNoteFromClipboard()}
                >
                  {t("popup.quickNoteFromClipBtn")}
                </button>
              </div>
              <input
                ref={quickNoteTitleRef}
                class="input"
                style={{ height: "26px", "font-size": "11.5px" }}
                placeholder={t("popup.quickNoteTitlePh")}
                value={quickNoteTitle()}
                onFocus={() => {
                  if (inTauri) void setPopupSearchFocus(true);
                }}
                onBlur={syncPopupInputFocusOnBlur}
                onInput={(e) => setQuickNoteTitle(e.currentTarget.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    quickNoteBodyRef?.focus();
                  }
                }}
              />
              <input
                class="input"
                data-testid="popup-quick-note-purpose"
                style={{ height: "26px", "font-size": "11.5px" }}
                placeholder={t("ws.purposePlaceholder")}
                value={quickNotePurpose()}
                onFocus={() => {
                  if (inTauri) void setPopupSearchFocus(true);
                }}
                onBlur={syncPopupInputFocusOnBlur}
                onInput={(e) => setQuickNotePurpose(e.currentTarget.value)}
              />
              <textarea
                ref={quickNoteBodyRef}
                class="textarea"
                rows={3}
                style={{ "font-size": "11.5px" }}
                placeholder={t("popup.quickNoteBodyPh")}
                value={quickNoteBody()}
                onFocus={() => {
                  if (inTauri) void setPopupSearchFocus(true);
                }}
                onBlur={syncPopupInputFocusOnBlur}
                onInput={(e) => setQuickNoteBody(e.currentTarget.value)}
                onKeyDown={(e) => {
                  if (e.ctrlKey && e.key === "Enter") {
                    e.preventDefault();
                    void handleSaveInlineQuickNote();
                  }
                }}
              />
              <div class="popup-quick-row">
                <input
                  class="input"
                  data-testid="popup-quick-note-tags"
                  style={{ flex: "1 1 110px" }}
                  placeholder={t("popup.quickNoteTagsPh")}
                  value={quickNoteTags()}
                  onFocus={() => {
                    if (inTauri) void setPopupSearchFocus(true);
                  }}
                  onBlur={syncPopupInputFocusOnBlur}
                  onInput={(e) => setQuickNoteTags(e.currentTarget.value)}
                />
                <input
                  class="input"
                  data-testid="popup-quick-note-domains"
                  style={{ flex: "1 1 110px" }}
                  placeholder={t("popup.quickNoteDomainsPh")}
                  value={quickNoteDomains()}
                  onFocus={() => {
                    if (inTauri) void setPopupSearchFocus(true);
                  }}
                  onBlur={syncPopupInputFocusOnBlur}
                  onInput={(e) => setQuickNoteDomains(e.currentTarget.value)}
                />
                <input
                  class="input"
                  data-testid="popup-quick-note-snippet"
                  style={{ flex: "1 1 100px" }}
                  placeholder={t("popup.snippetTriggerPh")}
                  value={quickNoteSnippet()}
                  onFocus={() => {
                    if (inTauri) void setPopupSearchFocus(true);
                  }}
                  onBlur={syncPopupInputFocusOnBlur}
                  onInput={(e) => setQuickNoteSnippet(e.currentTarget.value)}
                />
              </div>
              <div style={{ display: "flex", gap: "4px", "flex-wrap": "wrap" }}>
                {(
                  [
                    [t("popup.tplChipAsk"), "{{girdi:Ad}}"],
                    [t("popup.tplChipDate"), "{{tarih}}"],
                    [t("popup.tplChipTime"), "{{saat}}"],
                    [t("popup.tplChipClip"), "{{pano}}"],
                    [t("popup.tplChipCounter"), "{{sayac:0001}}"],
                  ] as const
                ).map(([lbl, tok]) => (
                  <button
                    type="button"
                    class="btn xs"
                    data-testid={`popup-tpl-chip-${tok}`}
                    onClick={() => {
                      setQuickNoteBody((prev) => (prev ? `${prev} ${tok}` : tok));
                      quickNoteBodyRef?.focus();
                    }}
                  >
                    {lbl}
                  </button>
                ))}
              </div>
              <div style={{ display: "flex", gap: "4px", "justify-content": "flex-end" }}>
                <button
                  type="button"
                  data-testid="popup-quick-note-save"
                  class="btn xs primary"
                  disabled={!quickNoteBody().trim()}
                  onClick={() => void handleSaveInlineQuickNote()}
                >
                  {t("popup.quickNoteSaveBtn")}
                </button>
                <button
                  type="button"
                  class="btn xs"
                  onClick={() => {
                    setQuickNoteOpen(false);
                    syncPopupInputFocusOnBlur();
                  }}
                >
                  {t("common.cancel")}
                </button>
              </div>
            </fieldset>
          </Show>

          {/* Çok Alanlı Açık Not */}
          <Show when={openNoteObj()}>
            {(on) => (
              <div style={{ display: "flex", "flex-direction": "column", gap: "6px" }}>
                <div class="p-note-detail-head">
                  <strong class="p-note-detail-title">{on().title}</strong>
                  <div class="p-note-detail-actions">
                    <Show when={on().blocks.length > 1}>
                      <button
                        type="button"
                        class="btn xs"
                        data-testid="popup-smart-form-btn"
                        onClick={() => void handleSmartFormFillNote(on())}
                      >
                        {t("form.smartFillBtn")}
                      </button>
                      <button
                        type="button"
                        class="btn xs"
                        onClick={() => void runTabFillFromPopupNote(on())}
                      >
                        {t("popup.tabFillBtn")}
                      </button>
                      <button
                        type="button"
                        class="btn xs"
                        onClick={() => void pasteAllFromPopupNote(on())}
                      >
                        {t("popup.pasteAllBtn")}
                      </button>
                    </Show>
                    <Show when={!isPopNoteLocked(on())}>
                      <button
                        type="button"
                        class={`btn xs ${inlineEditNoteId() === on().id ? "primary" : ""}`}
                        data-testid="popup-inline-edit-btn"
                        aria-label={t("common.edit")}
                        onClick={() => toggleInlineNoteEdit(on())}
                      >
                        <SfIcon name="edit" size={11} />
                      </button>
                    </Show>
                    <Show
                      when={
                        !on().isLocked && !on().blocks.some((b) => b.locked || b.type === "secret")
                      }
                    >
                      <button
                        type="button"
                        class="btn xs"
                        data-testid="popup-note-qr-btn"
                        aria-label="QR"
                        onClick={() =>
                          setQrModalPayload({
                            title: on().title,
                            payload: on()
                              .blocks.map((b) => b.value)
                              .join("\n"),
                          })
                        }
                      >
                        <SfIcon name="qr" size={11} />
                      </button>
                    </Show>
                    <Show when={on().blocks.length >= 1}>
                      <button
                        type="button"
                        class="btn xs primary"
                        onClick={() => void startQueueFromPopupNote(on())}
                      >
                        {t("popup.queueBtn")}
                      </button>
                    </Show>
                    <button
                      type="button"
                      class="btn xs"
                      onClick={() => {
                        setInlineEditNoteId(null);
                        setOpenNoteId(null);
                      }}
                    >
                      {t("popup.backBtn")}
                    </button>
                  </div>
                </div>
                <Show when={inlineEditNoteId() === on().id}>{renderInlineNoteEditor(on())}</Show>
                <For each={on().blocks}>
                  {(blk, idx) => (
                    <button
                      type="button"
                      class={`p-note-btn ${selectedIdx() === idx() ? "kbd-selected" : ""}`}
                      draggable={!blk.locked && blk.type !== "secret"}
                      onDragStart={(ev) => {
                        if (blk.locked || blk.type === "secret") {
                          ev.preventDefault();
                          return;
                        }
                        ev.dataTransfer?.setData("text/plain", blk.value);
                      }}
                      onClick={(ev) => {
                        if (!canReadPopBlock(on(), blk)) {
                          setUnlockPin("");
                          setUnlockModalNote(on());
                          return;
                        }
                        void pasteIntoTarget(
                          blk.value,
                          blk.locked || blk.type === "secret",
                          undefined,
                          on().id,
                          { plainTextOnly: ev.shiftKey, autoEnter: ev.ctrlKey },
                        );
                      }}
                    >
                      {renderSlotBadge(idx())}
                      <div style={{ "min-width": "0", flex: "1" }}>
                        <div class="p-sub">{blk.label}</div>
                        <div
                          class={`p-title ${blk.locked || blk.type === "secret" || blurOn() ? "secret-text" : ""}`}
                        >
                          {blk.value}
                        </div>
                      </div>
                      <span class="badge accent">{t("popup.pasteBtn")}</span>
                    </button>
                  )}
                </For>
              </div>
            )}
          </Show>

          <Show when={!openNoteObj() && !isSearchActive() && favoriteQuickItems().length > 0}>
            <section class="fav-strip" aria-label={t("popup.favoritesAria")}>
              <For each={favoriteQuickItems()}>
                {(fav) => (
                  <div class="fav-chip-group">
                    <button
                      type="button"
                      class="btn xs fav-chip"
                      title={fav.title}
                      onClick={(ev) => {
                        if (fav.isNote && fav.note) {
                          openNoteFromPopup(fav.note, {
                            plainTextOnly: ev.shiftKey,
                            autoEnter: ev.ctrlKey,
                          });
                        } else {
                          void pasteIntoTarget(fav.content, fav.sensitive, fav.id, undefined, {
                            plainTextOnly: ev.shiftKey,
                            autoEnter: ev.ctrlKey,
                          });
                        }
                      }}
                      onContextMenu={(ev) => {
                        ev.preventDefault();
                        ev.stopPropagation();
                        setClipCtxMenu(null);
                        setNoteCtxMenu(null);
                        setFavCtxMenu({
                          x: Math.max(8, Math.min(window.innerWidth - 210, ev.clientX)),
                          y: Math.max(8, Math.min(window.innerHeight - 150, ev.clientY)),
                          fav,
                        });
                      }}
                    >
                      📌 {fav.title}
                    </button>
                    <button
                      type="button"
                      class="btn xs fav-unpin-btn"
                      aria-label={t("popup.favRemoveBtn")}
                      title={t("popup.favRemoveBtn")}
                      onClick={(ev) => {
                        ev.stopPropagation();
                        void unpinFavoriteQuickItem(fav);
                      }}
                    >
                      ×
                    </button>
                  </div>
                )}
              </For>
            </section>
          </Show>

          <Show when={!openNoteObj() && mathRes() !== null}>
            <button
              type="button"
              class="p-note-btn"
              onClick={() => {
                const res = mathRes();
                if (res !== null) void pasteIntoTarget(res, false);
              }}
            >
              <span>{t("popup.calcResult")}</span>
              <strong class="mono">= {mathRes()}</strong>
            </button>
          </Show>

          <Show when={!openNoteObj() && smartUtilityRes()}>
            {(su) => (
              <button
                type="button"
                class="p-note-btn"
                onClick={() => void pasteIntoTarget(su().value, false)}
              >
                <span>
                  {t("popup.smartResult")} · {su().label}
                </span>
                <strong class="mono">{su().value}</strong>
              </button>
            )}
          </Show>

          <Show when={!openNoteObj() && decodeJwtLocal(searchQuery().trim())}>
            {(jwt) => (
              <div class="dev-inspector-card" data-testid="popup-jwt-inspector">
                <div
                  style={{
                    display: "flex",
                    "justify-content": "space-between",
                    "align-items": "center",
                  }}
                >
                  <span>
                    <strong>JWT</strong> · {jwt().algorithm} ({jwt().statusDetail})
                  </span>
                  <button
                    type="button"
                    class="btn xs primary"
                    onClick={() => void pasteIntoTarget(jwt().payloadPretty, false)}
                  >
                    {t("popup.pasteBtn")}
                  </button>
                </div>
                <pre class="dev-inspector-pre">{jwt().payloadPretty}</pre>
              </div>
            )}
          </Show>

          <Show when={!openNoteObj() && describeCronLocal(searchQuery().trim())}>
            {(cron) => (
              <div class="dev-inspector-card" data-testid="popup-cron-inspector">
                <div>
                  <strong>CRON</strong> · {cron().summary}
                </div>
                <Show when={cron().nextRuns.length > 0}>
                  <div class="mono">{cron().nextRuns.join(" | ")}</div>
                </Show>
              </div>
            )}
          </Show>

          {/* Arama Sonuçları */}
          <Show when={!openNoteObj() && isSearchActive()}>
            <For each={searchMatches()}>
              {(m, idx) => {
                if (m.kind === "totp") {
                  const rec = m.item;
                  const expiring = () => rec.remainingSecs <= 5;
                  return (
                    <div class={`p-item ${selectedIdx() === idx() ? "kbd-selected" : ""}`}>
                      <div class="p-item-wrap">
                        {renderSlotBadge(idx())}
                        <button
                          type="button"
                          class="p-item-main"
                          onClick={(ev) => void pasteTotpFromPopup(rec, ev.ctrlKey)}
                        >
                          <div class="p-title">
                            <SfIcon name="key" size={11} /> {rec.issuer || "TOTP"} ·{" "}
                            <span class={`mono ${blurOn() ? "secret-text" : ""}`}>{rec.code}</span>
                          </div>
                          <div class="p-sub">{rec.accountName}</div>
                        </button>
                        <div class="p-clip-actions">
                          <span class={`badge mono ${expiring() ? "warn" : ""}`}>
                            {t("popup.totpBadge")} · {rec.remainingSecs}s
                          </span>
                        </div>
                      </div>
                    </div>
                  );
                }
                const isExp = () =>
                  m.kind === "clip"
                    ? Boolean(expandedClipIds()[m.item.id])
                    : Boolean(expandedNoteIds()[m.item.id]);
                const noteLocked = () => m.kind === "note" && isPopNoteLocked(m.item);
                return (
                  <div
                    class={`p-item ${selectedIdx() === idx() ? "kbd-selected" : ""}`}
                    data-folder-tone={
                      m.kind === "note" ? folderToneForCat(m.item.categoryId) : undefined
                    }
                  >
                    {m.kind === "note" ? (
                      <div class="p-item-wrap p-note-wrap">
                        <div class="p-note-top-row">
                          {renderSlotBadge(idx())}
                          <button
                            type="button"
                            class="p-item-main"
                            onClick={(ev) => {
                              if (m.kind === "note") {
                                openNoteFromPopup(m.item, {
                                  plainTextOnly: ev.shiftKey,
                                  autoEnter: ev.ctrlKey,
                                });
                              }
                            }}
                            onContextMenu={(ev) => {
                              if (m.kind === "note") openNoteCtxMenu(ev, m.item);
                            }}
                          >
                            {renderNoteCardTitle(m.item, noteLocked())}
                          </button>
                        </div>
                        <div class="p-note-bottom-row">
                          <button
                            type="button"
                            class="p-note-sub-btn"
                            onClick={(ev) => {
                              if (m.kind === "note") {
                                openNoteFromPopup(m.item, {
                                  plainTextOnly: ev.shiftKey,
                                  autoEnter: ev.ctrlKey,
                                });
                              }
                            }}
                            onContextMenu={(ev) => {
                              if (m.kind === "note") openNoteCtxMenu(ev, m.item);
                            }}
                          >
                            {renderNoteCardSub(m.item, noteLocked())}
                          </button>
                          <div class="p-clip-actions">
                            <button
                              type="button"
                              class="badge p-badge-btn"
                              onClick={(ev) => {
                                ev.stopPropagation();
                                if (m.kind === "note") {
                                  openNoteFromPopup(m.item, {
                                    plainTextOnly: ev.shiftKey,
                                    autoEnter: ev.ctrlKey,
                                  });
                                }
                              }}
                              onContextMenu={(ev) => {
                                if (m.kind === "note") openNoteCtxMenu(ev, m.item);
                              }}
                            >
                              {m.item.blocks.length === 1
                                ? t("popup.pasteBtn")
                                : t("popup.openBtn")}
                            </button>
                            {!noteLocked() ? renderNoteQuickActionButtons(m.item) : null}
                            <button
                              type="button"
                              class={`p-clip-action-btn ${isExp() ? "active" : ""}`}
                              title={isExp() ? t("popup.collapseBtn") : t("popup.expandBtn")}
                              aria-label={isExp() ? t("popup.collapseBtn") : t("popup.expandBtn")}
                              aria-expanded={isExp()}
                              onClick={(ev) => {
                                ev.stopPropagation();
                                toggleExpandedNote(m.item.id);
                              }}
                            >
                              <SfIcon name={isExp() ? "arrowUp" : "chevronDown"} size={12} />
                            </button>
                          </div>
                        </div>
                      </div>
                    ) : (
                      <div class="p-item-wrap">
                        {renderSlotBadge(idx())}
                        <button
                          type="button"
                          class="p-item-main"
                          onClick={(ev) => {
                            if (m.kind === "clip") {
                              void pasteIntoTarget(
                                m.item.content,
                                m.item.sensitivity !== "normal",
                                m.item.id,
                                undefined,
                                { plainTextOnly: ev.shiftKey, autoEnter: ev.ctrlKey },
                              );
                            }
                          }}
                          onContextMenu={(ev) => {
                            if (m.kind === "clip") {
                              ev.preventDefault();
                              setNoteCtxMenu(null);
                              setClipCtxMenu({
                                x: Math.max(8, Math.min(window.innerWidth - 220, ev.clientX)),
                                y: Math.max(8, Math.min(window.innerHeight - 360, ev.clientY)),
                                clip: m.item,
                              });
                            }
                          }}
                        >
                          <div class="p-item-row-flex">
                            <Show when={m.kind === "clip" ? m.item : null}>
                              {(clipItem) => (
                                <ClipThumbnail
                                  clipId={clipItem().id}
                                  hasThumbnail={
                                    Boolean(clipItem().hasThumbnail) && !clipItem().isLocked
                                  }
                                  blurred={
                                    Boolean(clipItem().isLocked) ||
                                    clipItem().sensitivity !== "normal" ||
                                    blurOn()
                                  }
                                  variant="mini"
                                />
                              )}
                            </Show>
                            <div style={{ "min-width": "0", flex: "1" }}>
                              <div class="p-title">
                                {m.item.title}
                                <Show
                                  when={m.kind === "clip" ? getClipSemanticBadge(m.item) : null}
                                >
                                  {(sb) => (
                                    <span class={sb().cls} style={{ "margin-inline-start": "5px" }}>
                                      {t(sb().labelKey)}
                                    </span>
                                  )}
                                </Show>
                              </div>
                              <div class="p-sub">{m.item.preview}</div>
                            </div>
                          </div>
                        </button>
                        <div class="p-clip-actions">
                          <span class="badge">{t("popup.clipBadge")}</span>
                          <Show when={m.kind === "clip" && m.item.type === "files"}>
                            <button
                              type="button"
                              class="p-clip-action-btn"
                              title={t("clip.copyPathsBtn")}
                              onClick={(ev) => {
                                ev.stopPropagation();
                                if (m.kind !== "clip") return;
                                const clipItem = m.item;
                                void copyResolvedClipFilePaths(clipItem, {
                                  resolvedText: resolvedClipTexts()[clipItem.id] ?? undefined,
                                  onRequireVaultUnlock: () => toast(t("popup.lockedNote")),
                                  onError: toast,
                                  onResolved: (full) =>
                                    setResolvedClipTexts((prev) => ({
                                      ...prev,
                                      [clipItem.id]: full,
                                    })),
                                  onCopied: () => toast(t("clip.pathsCopiedToast")),
                                });
                              }}
                            >
                              {t("clip.copyPathsBtn")}
                            </button>
                          </Show>
                          <Show
                            when={
                              m.kind === "clip" &&
                              m.item.type !== "image" &&
                              m.item.type !== "files"
                            }
                          >
                            <button
                              type="button"
                              class="p-clip-action-btn"
                              title={t("popup.copyOnlyBtn")}
                              aria-label={t("popup.copyOnlyBtn")}
                              onClick={(ev) => {
                                ev.stopPropagation();
                                if (m.kind === "clip") void copyClipToClipboardOnly(m.item);
                              }}
                            >
                              <SfIcon name="copy" size={11} />
                            </button>
                          </Show>
                          <button
                            type="button"
                            class={`p-clip-action-btn ${isExp() ? "active" : ""}`}
                            title={isExp() ? t("popup.collapseBtn") : t("popup.expandBtn")}
                            aria-label={isExp() ? t("popup.collapseBtn") : t("popup.expandBtn")}
                            aria-expanded={isExp()}
                            onClick={(ev) => {
                              ev.stopPropagation();
                              toggleExpandedClip(m.item.id);
                            }}
                          >
                            <SfIcon name={isExp() ? "arrowUp" : "chevronDown"} size={12} />
                          </button>
                          <Show
                            when={
                              m.kind === "clip" &&
                              (m.item.sensitivity !== "normal" || Boolean(m.item.isLocked))
                            }
                          >
                            <button
                              type="button"
                              class={`p-clip-action-btn ${peekCtrl.isPeeking(m.item.id) ? "active" : ""}`}
                              title={
                                peekCtrl.isPeeking(m.item.id)
                                  ? t("clip.peekHideBtn")
                                  : t("clip.peekBtn")
                              }
                              aria-label={
                                peekCtrl.isPeeking(m.item.id)
                                  ? t("clip.peekHideBtn")
                                  : t("clip.peekBtn")
                              }
                              onClick={(ev) => {
                                ev.stopPropagation();
                                if (m.kind === "clip") {
                                  void peekCtrl.togglePeek(m.item.id, m.item.content);
                                }
                              }}
                            >
                              <SfIcon
                                name={peekCtrl.isPeeking(m.item.id) ? "eyeOff" : "eye"}
                                size={11}
                              />
                            </button>
                          </Show>
                        </div>
                      </div>
                    )}
                    <Show when={m.kind === "note" && inlineEditNoteId() === m.item.id}>
                      {m.kind === "note" ? renderInlineNoteEditor(m.item, true) : null}
                    </Show>
                    <Show when={isExp()}>
                      {m.kind === "clip" ? (
                        <ClipExpandBody
                          clip={m.item}
                          resolvedText={resolvedClipTexts()[m.item.id]}
                          peekedText={peekCtrl.peekedText(m.item.id)}
                          blurred={blurOn()}
                          compact
                          onToast={toast}
                          onRetryResolve={() =>
                            m.kind === "clip" && resolvePopupClipText(m.item, true)
                          }
                          onOcrExtracted={(payload) =>
                            setClips((prev) =>
                              prev.map((x) =>
                                x.id === m.item.id
                                  ? {
                                      ...x,
                                      hasOcrText: !payload.encryptedEmpty,
                                      ocrPreview: payload.preview,
                                      ocrIsSecret: payload.isSecret,
                                      ocrEntities: payload.entities,
                                    }
                                  : x,
                              ),
                            )
                          }
                          onSaveOcrAsNote={(payload) =>
                            void savePopupClipOcrAsNote(m.item, payload)
                          }
                        />
                      ) : (
                        renderExpandedNoteBlocks(m.item)
                      )}
                    </Show>
                  </div>
                );
              }}
            </For>
          </Show>

          {/* Çok Alanlı Açık Not taşındı (arama üstüne) */}

          {/* Pano Sekmesi (Son 100 Kopya) */}
          <Show when={!isSearchActive() && !openNoteObj() && activeCatId() === "pano"}>
            <div class="pano-toolbar">
              <div class="pano-filter-row">
                <span
                  title={t("popup.recentTitle")}
                  style={{
                    "font-size": "11px",
                    "font-weight": "600",
                    color: "var(--text-secondary)",
                    "white-space": "nowrap",
                  }}
                >
                  {clipFilter() === "all" && popupTotalClips() !== null
                    ? Math.max(visibleClips().length, popupTotalClips() ?? 0)
                    : visibleClips().length}
                  /{storageMaxItems()}
                </span>
                {(
                  [
                    ["all", t("popup.filterAll")],
                    ["pinned", "📌"],
                    ["finance", t("clip.filterFinance")],
                    ["files", t("clip.filterFiles")],
                    ["url", t("popup.filterLink")],
                    ["image", t("popup.filterImg")],
                    ["code", t("popup.clipFilterCode")],
                    ["numbers", t("popup.clipFilterNumbers")],
                  ] as const
                ).map(([fk, fl]) => (
                  <button
                    type="button"
                    class={`btn xs pano-toolbar-btn ${clipFilter() === fk ? "primary" : ""}`}
                    onClick={() => setClipFilter(fk)}
                  >
                    {fl}
                  </button>
                ))}
                <Show when={totps().length > 0}>
                  <button
                    type="button"
                    class={`btn xs pano-toolbar-btn ${clipFilter() === "totp" ? "primary" : ""}`}
                    onClick={() => setClipFilter("totp")}
                  >
                    {t("popup.totpFilter")}
                  </button>
                </Show>
              </div>

              <div
                style={{ display: "flex", gap: "3px", "align-items": "center", "flex-shrink": "0" }}
              >
                <button
                  type="button"
                  class={`btn xs pano-toolbar-btn ${bulkDelMode() ? "warn" : ""}`}
                  onClick={() => {
                    setBulkDelMode((m) => {
                      if (m) setBulkDelIds([]);
                      if (!m) setClearConfirmOpen(false);
                      return !m;
                    });
                  }}
                >
                  {bulkDelMode()
                    ? t("popup.bulkCount", { n: bulkDelIds().length })
                    : t("popup.bulkSelect")}
                </button>
                <Show when={clips().length > 0}>
                  <button
                    type="button"
                    data-testid="popup-clean-24h-btn"
                    class="btn xs pano-toolbar-btn"
                    onClick={() => void cleanOldUnpinnedClips24h()}
                  >
                    {t("popup.clipClean24h")}
                  </button>
                  <button
                    type="button"
                    class="btn xs pano-toolbar-btn danger"
                    onClick={() => setClearConfirmOpen((v) => !v)}
                  >
                    {t("popup.clear")}
                  </button>
                </Show>
              </div>
            </div>

            <Show when={clearConfirmOpen()}>
              <div class="pano-confirm-bar">
                <span>{t("popup.clearScope")}</span>
                <div style={{ display: "flex", gap: "4px" }}>
                  <button
                    type="button"
                    class="btn xs warn"
                    onClick={() => void handleClearClips(false)}
                  >
                    {t("clip.clearUnpinned")}
                  </button>
                  <button
                    type="button"
                    class="btn xs danger"
                    onClick={() => void handleClearClips(true)}
                  >
                    {t("clip.clearAll")}
                  </button>
                  <button type="button" class="btn xs" onClick={() => setClearConfirmOpen(false)}>
                    {t("common.cancel")}
                  </button>
                </div>
              </div>
            </Show>

            <Show when={bulkDelMode()}>
              <div class="pano-bulk-bar">
                <button
                  type="button"
                  class="btn xs"
                  onClick={() => {
                    const ids = visibleClips().map((x) => x.id);
                    if (bulkDelIds().length === ids.length && ids.length > 0) setBulkDelIds([]);
                    else setBulkDelIds(ids);
                  }}
                >
                  {bulkDelIds().length === visibleClips().length && visibleClips().length > 0
                    ? t("clip.deselectAll")
                    : t("clip.selectAll")}
                </button>
                <div style={{ display: "flex", gap: "4px", "flex-wrap": "wrap" }}>
                  <button
                    type="button"
                    data-testid="popup-join-create-note-btn"
                    class="btn xs accent"
                    disabled={bulkDelIds().length === 0}
                    onClick={() => void createJoinedNoteFromSelection()}
                  >
                    {t("clip.createNoteShort")}
                  </button>
                  <Show when={bulkDelIds().length >= 2}>
                    <select
                      class="select"
                      style={{ "min-height": "22px", padding: "1px 4px", "font-size": "10.5px" }}
                      aria-label={t("clip.joinSeparatorAria")}
                      value={joinSep()}
                      onChange={(e) =>
                        setJoinSep(e.currentTarget.value as "newline" | "comma" | "bullet")
                      }
                    >
                      <option value="newline">{t("clip.joinNewline")}</option>
                      <option value="comma">{t("clip.joinComma")}</option>
                      <option value="bullet">{t("clip.joinBullet")}</option>
                    </select>
                    <button
                      type="button"
                      data-testid="popup-bulk-join-paste-btn"
                      class="btn xs primary"
                      onClick={() => void formatPopupClipsJoined()}
                    >
                      {t("popup.bulkJoinPasteBtn")}
                    </button>
                  </Show>
                  <button
                    type="button"
                    data-testid="popup-bulk-queue-btn"
                    class="btn xs primary"
                    disabled={bulkDelIds().length === 0}
                    onClick={() => void handleQueueBulkClips()}
                  >
                    {t("popup.bulkQueueBtn")}
                  </button>
                  <button
                    type="button"
                    class="btn xs danger"
                    disabled={bulkDelIds().length === 0}
                    onClick={() => void handleDeleteBulkClips()}
                  >
                    {t("clip.deleteSelected", { n: bulkDelIds().length })}
                  </button>
                  <button
                    type="button"
                    class="btn xs"
                    onClick={() => {
                      setBulkDelMode(false);
                      setBulkDelIds([]);
                    }}
                  >
                    {t("common.cancel")}
                  </button>
                </div>
              </div>
            </Show>

            <Show
              when={clipFilter() !== "totp"}
              fallback={
                <For each={sortedTotps()}>
                  {(rec, idx) => {
                    const expiring = () => rec.remainingSecs <= 5;
                    const ctxHit = () => isContextMatchedTotp(rec);
                    return (
                      <div class={`p-item ${selectedIdx() === idx() ? "kbd-selected" : ""}`}>
                        <div class="p-item-wrap">
                          {renderSlotBadge(idx())}
                          <button
                            type="button"
                            class="p-item-main"
                            disabled={rec.isLocked}
                            onClick={(ev) => void pasteTotpFromPopup(rec, ev.ctrlKey)}
                          >
                            <div class="p-title">
                              {rec.issuer || "TOTP"} ·{" "}
                              <span class={`mono ${blurOn() || rec.isLocked ? "secret-text" : ""}`}>
                                {rec.isLocked ? "••••••" : rec.code}
                              </span>
                            </div>
                            <div class="p-sub">{rec.accountName}</div>
                          </button>
                          <div class="p-clip-actions">
                            <Show when={ctxHit()}>
                              <span class="badge accent">✓</span>
                            </Show>
                            <span class={`badge mono ${expiring() ? "warn" : ""}`}>
                              {rec.remainingSecs}s
                            </span>
                          </div>
                        </div>
                      </div>
                    );
                  }}
                </For>
              }
            >
              <Show
                when={visibleClips().length > 0}
                fallback={
                  <div class="empty-state" style={{ padding: "24px 12px" }}>
                    <div style={{ "font-size": "12.5px" }}>{t("popup.emptyClips")}</div>
                  </div>
                }
              >
                <For each={renderedVisibleClips()}>
                  {(c, idx) => {
                    const bulkChecked = () => bulkDelIds().includes(c.id);
                    const isExp = () => Boolean(expandedClipIds()[c.id]);
                    const canDragClip = () => c.sensitivity === "normal" && !c.isLocked;
                    const effectiveClipText = () => resolvedClipTexts()[c.id] ?? c.content;
                    const smartHex = () =>
                      canDragClip() ? extractHexColor(effectiveClipText()) : null;
                    const smartIban = () =>
                      canDragClip() ? stripIbanSpaces(effectiveClipText()) : null;
                    const smartPhone = () =>
                      canDragClip() && !smartIban()
                        ? extractDigitsOnlyPhone(effectiveClipText())
                        : null;
                    const smartUrl = () =>
                      canDragClip() && /^https?:\/\/\S+$/i.test(effectiveClipText().trim())
                        ? stripUtm(effectiveClipText().trim())
                        : null;
                    return (
                      <div
                        class={`p-item ${selectedIdx() === idx() ? "kbd-selected" : ""} ${bulkChecked() ? "join-selected" : ""}`}
                      >
                        <div class="p-item-wrap">
                          {renderSlotBadge(idx())}
                          <button
                            type="button"
                            class="p-item-main"
                            draggable={canDragClip()}
                            onPointerEnter={() => prefetchClipIfFiles(c)}
                            onFocus={() => prefetchClipIfFiles(c)}
                            onDragStart={(ev) => {
                              if (!canDragClip()) {
                                ev.preventDefault();
                                return;
                              }
                              ev.dataTransfer?.setData("application/x-panom-clip", c.id);
                              ev.dataTransfer?.setData("text/plain", effectiveClipText());
                            }}
                            onClick={(ev) => {
                              if (bulkDelMode()) {
                                setBulkDelIds((prev) =>
                                  prev.includes(c.id)
                                    ? prev.filter((x) => x !== c.id)
                                    : [...prev, c.id],
                                );
                                return;
                              }
                              void pasteIntoTarget(
                                c.content,
                                c.sensitivity !== "normal",
                                c.id,
                                undefined,
                                { plainTextOnly: ev.shiftKey, autoEnter: ev.ctrlKey },
                              );
                            }}
                            onContextMenu={(ev) => {
                              ev.preventDefault();
                              setClipCtxMenu({
                                x: Math.max(8, Math.min(window.innerWidth - 220, ev.clientX)),
                                y: Math.max(8, Math.min(window.innerHeight - 360, ev.clientY)),
                                clip: c,
                              });
                            }}
                          >
                            <div class="p-item-row-flex">
                              <ClipThumbnail
                                clipId={c.id}
                                hasThumbnail={Boolean(c.hasThumbnail) && !c.isLocked}
                                blurred={
                                  (Boolean(c.isLocked) || c.sensitivity !== "normal" || blurOn()) &&
                                  peekCtrl.peekedText(c.id) === null
                                }
                                variant="mini"
                              />
                              <div style={{ "min-width": "0", flex: "1" }}>
                                <div class="p-title">
                                  {bulkDelMode() ? (bulkChecked() ? "☑ " : "☐ ") : ""}
                                  {c.pinned ? "📌 " : ""}
                                  <Show when={smartHex()}>
                                    {(hx) => (
                                      <span
                                        class="color-swatch"
                                        style={{ background: hx() }}
                                        title={hx()}
                                        aria-hidden="true"
                                      />
                                    )}
                                  </Show>
                                  <Show
                                    when={peekCtrl.peekedText(c.id) !== null}
                                    fallback={c.title}
                                  >
                                    <span class="mono">{peekCtrl.peekedText(c.id)}</span>
                                  </Show>
                                  <Show when={getClipSemanticBadge(c)}>
                                    {(sb) => (
                                      <span
                                        class={sb().cls}
                                        style={{ "margin-inline-start": "5px" }}
                                      >
                                        {t(sb().labelKey)}
                                      </span>
                                    )}
                                  </Show>
                                </div>
                                <div
                                  class={`p-sub ${(c.isLocked || c.sensitivity !== "normal" || blurOn()) && peekCtrl.peekedText(c.id) === null ? "secret-text" : ""}`}
                                >
                                  {peekCtrl.isPeeking(c.id)
                                    ? t("clip.peekActiveBadge", {
                                        secs: peekCtrl.remainingSecs(c.id),
                                      })
                                    : c.preview}
                                </div>
                              </div>
                            </div>
                          </button>

                          <Show when={!bulkDelMode()}>
                            <div class="p-clip-actions">
                              <Show when={c.tableTsv}>
                                {(tsv) => (
                                  <button
                                    type="button"
                                    class="p-clip-action-btn"
                                    onClick={(ev) => {
                                      ev.stopPropagation();
                                      void pasteIntoTarget(tsv(), false, undefined, undefined, {
                                        plainTextOnly: true,
                                      });
                                    }}
                                  >
                                    {t("popup.pasteTsvBtn")}
                                  </button>
                                )}
                              </Show>
                              <Show when={c.tableMarkdown}>
                                {(md) => (
                                  <button
                                    type="button"
                                    class="p-clip-action-btn"
                                    onClick={(ev) => {
                                      ev.stopPropagation();
                                      void pasteIntoTarget(md(), false, undefined, undefined, {
                                        plainTextOnly: true,
                                      });
                                    }}
                                  >
                                    {t("popup.pasteMdTableBtn")}
                                  </button>
                                )}
                              </Show>
                              <Show when={c.tableTsv || c.tableMarkdown}>
                                {(() => {
                                  const conv = () =>
                                    tableToJsonAndSql(c.tableTsv ?? c.tableMarkdown ?? "");
                                  return (
                                    <Show when={conv()}>
                                      {(res) => (
                                        <>
                                          <button
                                            type="button"
                                            class="p-clip-action-btn"
                                            data-testid={`popup-clip-table-tab-fill-${c.id}`}
                                            onClick={(ev) => {
                                              ev.stopPropagation();
                                              const cells = parseTableCellsForTabFill(
                                                c.tableTsv ?? c.tableMarkdown ?? "",
                                              );
                                              if (cells.length > 0) {
                                                void queueRunSmartFormFill(cells.join("\n"))
                                                  .then(() => maybeHideAfterAction())
                                                  .catch((err) => toast(formatIpcError(err)));
                                              }
                                            }}
                                          >
                                            {t("popup.tableTabFillBtn")}
                                          </button>
                                          <button
                                            type="button"
                                            class="p-clip-action-btn"
                                            onClick={(ev) => {
                                              ev.stopPropagation();
                                              void pasteIntoTarget(
                                                res().json,
                                                false,
                                                undefined,
                                                undefined,
                                                {
                                                  plainTextOnly: true,
                                                },
                                              );
                                            }}
                                          >
                                            JSON
                                          </button>
                                          <button
                                            type="button"
                                            class="p-clip-action-btn"
                                            onClick={(ev) => {
                                              ev.stopPropagation();
                                              void pasteIntoTarget(
                                                res().sql,
                                                false,
                                                undefined,
                                                undefined,
                                                {
                                                  plainTextOnly: true,
                                                },
                                              );
                                            }}
                                          >
                                            SQL
                                          </button>
                                        </>
                                      )}
                                    </Show>
                                  );
                                })()}
                              </Show>
                              <Show when={smartHex()}>
                                {(hx) => {
                                  const rgb = () => hexToRgbString(hx());
                                  return (
                                    <Show when={rgb()}>
                                      {(rgbVal) => (
                                        <button
                                          type="button"
                                          class="p-clip-action-btn"
                                          title={t("smart.copyRgb")}
                                          onClick={(ev) => {
                                            ev.stopPropagation();
                                            void pasteIntoTarget(rgbVal(), false);
                                          }}
                                        >
                                          RGB
                                        </button>
                                      )}
                                    </Show>
                                  );
                                }}
                              </Show>
                              <Show
                                when={
                                  smartIban() && smartIban() !== effectiveClipText().trim()
                                    ? smartIban()
                                    : null
                                }
                              >
                                {(iban) => (
                                  <button
                                    type="button"
                                    class="p-clip-action-btn"
                                    title={t("smart.copyPlainIban")}
                                    onClick={(ev) => {
                                      ev.stopPropagation();
                                      void resolveAndPasteSmartClip(
                                        c,
                                        (raw) => stripIbanSpaces(raw),
                                        iban(),
                                      );
                                    }}
                                  >
                                    IBAN
                                  </button>
                                )}
                              </Show>
                              <Show when={smartUrl()}>
                                {(u) => (
                                  <button
                                    type="button"
                                    class="p-clip-action-btn"
                                    title={t("ws.cleanUrl")}
                                    onClick={(ev) => {
                                      ev.stopPropagation();
                                      void resolveAndPasteSmartClip(
                                        c,
                                        (raw) =>
                                          /^https?:\/\/\S+$/i.test(raw) ? stripUtm(raw) : null,
                                        u(),
                                      );
                                    }}
                                  >
                                    URL
                                  </button>
                                )}
                              </Show>
                              <Show when={smartPhone()}>
                                {(ph) => (
                                  <button
                                    type="button"
                                    class="p-clip-action-btn"
                                    title={t("smart.copyPhoneDigits")}
                                    onClick={(ev) => {
                                      ev.stopPropagation();
                                      void resolveAndPasteSmartClip(
                                        c,
                                        (raw) => extractDigitsOnlyPhone(raw),
                                        ph(),
                                      );
                                    }}
                                  >
                                    {t("smart.phoneShort")}
                                  </button>
                                )}
                              </Show>
                              <Show when={c.type === "files"}>
                                <button
                                  type="button"
                                  class="p-clip-action-btn"
                                  title={t("clip.copyPathsBtn")}
                                  onClick={(ev) => {
                                    ev.stopPropagation();
                                    void copyResolvedClipFilePaths(c, {
                                      resolvedText: resolvedClipTexts()[c.id] ?? undefined,
                                      onRequireVaultUnlock: () => toast(t("popup.lockedNote")),
                                      onError: toast,
                                      onResolved: (full) =>
                                        setResolvedClipTexts((prev) => ({ ...prev, [c.id]: full })),
                                      onCopied: () => toast(t("clip.pathsCopiedToast")),
                                    });
                                  }}
                                >
                                  {t("clip.copyPathsBtn")}
                                </button>
                              </Show>
                              <Show when={c.sensitivity !== "normal" || Boolean(c.isLocked)}>
                                <button
                                  type="button"
                                  class={`p-clip-action-btn ${peekCtrl.isPeeking(c.id) ? "active" : ""}`}
                                  title={
                                    peekCtrl.isPeeking(c.id)
                                      ? t("clip.peekHideBtn")
                                      : t("clip.peekBtn")
                                  }
                                  aria-label={
                                    peekCtrl.isPeeking(c.id)
                                      ? t("clip.peekHideBtn")
                                      : t("clip.peekBtn")
                                  }
                                  onClick={(ev) => {
                                    ev.stopPropagation();
                                    void peekCtrl.togglePeek(c.id, c.content);
                                  }}
                                >
                                  <SfIcon
                                    name={peekCtrl.isPeeking(c.id) ? "eyeOff" : "eye"}
                                    size={11}
                                  />
                                </button>
                              </Show>
                              <Show
                                when={c.type !== "image" && c.type !== "files" && canDragClip()}
                              >
                                <button
                                  type="button"
                                  class={`p-clip-action-btn ${editingClipId() === c.id ? "active" : ""}`}
                                  data-testid={`popup-clip-edit-${c.id}`}
                                  title={t("clip.editTextBtn")}
                                  aria-label={t("clip.editTextBtn")}
                                  onClick={(ev) => {
                                    ev.stopPropagation();
                                    if (editingClipId() === c.id) {
                                      setEditingClipId(null);
                                      syncPopupInputFocusOnBlur();
                                    } else {
                                      void startInlineClipEdit(c);
                                    }
                                  }}
                                >
                                  <SfIcon name="edit" size={11} />
                                </button>
                              </Show>
                              <Show when={c.type !== "image" && c.type !== "files"}>
                                <button
                                  type="button"
                                  class="p-clip-action-btn"
                                  data-testid={`popup-clip-copy-${c.id}`}
                                  title={t("popup.copyOnlyBtn")}
                                  aria-label={t("popup.copyOnlyBtn")}
                                  onClick={(ev) => {
                                    ev.stopPropagation();
                                    void copyClipToClipboardOnly(c);
                                  }}
                                >
                                  <SfIcon name="copy" size={11} />
                                </button>
                              </Show>
                              <button
                                type="button"
                                class={`p-clip-action-btn ${c.pinned ? "active" : ""}`}
                                title={c.pinned ? t("common.unpin") : t("common.pin")}
                                aria-label={c.pinned ? t("common.unpin") : t("common.pin")}
                                onClick={async (ev) => {
                                  ev.stopPropagation();
                                  const nextPin = !c.pinned;
                                  try {
                                    if (inTauri) await storageTogglePin(c.id, nextPin);
                                    setClips((prev) =>
                                      prev.map((x) =>
                                        x.id === c.id ? { ...x, pinned: nextPin } : x,
                                      ),
                                    );
                                  } catch (e) {
                                    toast(formatIpcError(e));
                                  }
                                }}
                              >
                                <SfIcon name="pinTop" size={11} />
                              </button>
                              <button
                                type="button"
                                class="p-clip-action-btn danger"
                                title={t("common.delete")}
                                aria-label={t("common.delete")}
                                onClick={(ev) => {
                                  ev.stopPropagation();
                                  void handleDeleteSingleClip(c);
                                }}
                              >
                                <SfIcon name="trash" size={11} />
                              </button>
                              <button
                                type="button"
                                class={`p-clip-action-btn ${isExp() ? "active" : ""}`}
                                title={isExp() ? t("popup.collapseBtn") : t("popup.expandBtn")}
                                aria-label={isExp() ? t("popup.collapseBtn") : t("popup.expandBtn")}
                                aria-expanded={isExp()}
                                onClick={(ev) => {
                                  ev.stopPropagation();
                                  toggleExpandedClip(c.id);
                                }}
                              >
                                <SfIcon name={isExp() ? "arrowUp" : "chevronDown"} size={12} />
                              </button>
                            </div>
                          </Show>
                        </div>
                        <Show when={editingClipId() === c.id}>
                          <div class="dev-inspector-card" data-testid="popup-clip-edit-form">
                            <textarea
                              class="textarea"
                              rows={3}
                              style={{ "font-size": "11.5px" }}
                              value={editingClipText()}
                              onFocus={() => {
                                if (inTauri) void setPopupSearchFocus(true);
                              }}
                              onBlur={syncPopupInputFocusOnBlur}
                              onInput={(e) => setEditingClipText(e.currentTarget.value)}
                            />
                            <div
                              style={{
                                display: "flex",
                                gap: "6px",
                                "justify-content": "flex-end",
                              }}
                            >
                              <button
                                type="button"
                                class="btn xs"
                                onClick={() => {
                                  setEditingClipId(null);
                                  syncPopupInputFocusOnBlur();
                                }}
                              >
                                {t("common.cancel")}
                              </button>
                              <button
                                type="button"
                                class="btn xs primary"
                                data-testid="popup-clip-edit-save"
                                disabled={!editingClipText().trim()}
                                onClick={() => void saveInlineClipEdit(c)}
                              >
                                {t("common.save")}
                              </button>
                            </div>
                          </div>
                        </Show>
                        <Show when={isExp()}>
                          <ClipExpandBody
                            clip={c}
                            resolvedText={resolvedClipTexts()[c.id]}
                            peekedText={peekCtrl.peekedText(c.id)}
                            blurred={blurOn()}
                            compact
                            onToast={toast}
                            onRetryResolve={() => resolvePopupClipText(c, true)}
                            onOcrExtracted={(payload) =>
                              setClips((prev) =>
                                prev.map((x) =>
                                  x.id === c.id
                                    ? {
                                        ...x,
                                        hasOcrText: !payload.encryptedEmpty,
                                        ocrPreview: payload.preview,
                                        ocrIsSecret: payload.isSecret,
                                        ocrEntities: payload.entities,
                                      }
                                    : x,
                                ),
                              )
                            }
                            onSaveOcrAsNote={(payload) => void savePopupClipOcrAsNote(c, payload)}
                          />
                          <Show when={c.type === "image" && !c.isLocked}>
                            <button
                              type="button"
                              class="btn xs"
                              data-testid={`popup-clip-ocr-paste-${c.id}`}
                              style={{ "margin-top": "4px" }}
                              onClick={() => void pastePopupClipOcrText(c)}
                            >
                              <SfIcon name="ocr" size={11} />
                              <span>{t("popup.ocrPasteBtn")}</span>
                            </button>
                          </Show>
                          {c.type !== "image" &&
                            c.type !== "files" &&
                            renderClipSmartStrip(
                              resolvedClipTexts()[c.id] ?? c.content,
                              Boolean(c.isLocked) || c.sensitivity !== "normal",
                              c.id,
                            )}
                        </Show>
                      </div>
                    );
                  }}
                </For>
                <Show
                  when={
                    visibleClips().length > visiblePopupLimit() ||
                    (inTauri &&
                      clipFilter() === "all" &&
                      popupTotalClips() !== null &&
                      clips().length < Math.min(storageMaxItems(), popupTotalClips() ?? 0))
                  }
                >
                  <button
                    type="button"
                    class="btn xs"
                    style={{ width: "100%", "margin-top": "4px" }}
                    onClick={async () => {
                      const nextLim = visiblePopupLimit() + 50;
                      setVisiblePopupLimit(nextLim);
                      if (
                        inTauri &&
                        nextLim > lastBackendClips.length &&
                        lastBackendClips.length < storageMaxItems()
                      ) {
                        const page = await storageListClipsFiltered({
                          limit: 100,
                          offset: lastBackendClips.length,
                        }).catch(() => []);
                        if (page.length > 0) {
                          const seen = new Set(lastBackendClips.map((x) => x.id));
                          lastBackendClips = [
                            ...lastBackendClips,
                            ...page.filter((x) => !seen.has(x.id)),
                          ];
                          formatPopupListsFromCache();
                        }
                      }
                    }}
                  >
                    {t("clip.loadMore", {
                      n: Math.max(
                        visibleClips().length - visiblePopupLimit(),
                        clipFilter() === "all" && popupTotalClips() !== null
                          ? Math.min(storageMaxItems(), popupTotalClips() ?? 0) -
                              visiblePopupLimit()
                          : 0,
                      ),
                    })}
                  </button>
                </Show>
              </Show>
            </Show>
          </Show>

          {/* Kategori Notları */}
          <Show when={!isSearchActive() && !openNoteObj() && activeCatId() !== "pano"}>
            <Show when={catNotesAll().length > 0}>
              <div class="pano-toolbar" data-testid="popup-notes-filter-bar">
                <div class="pano-filter-row">
                  <span
                    style={{
                      "font-size": "11px",
                      "font-weight": "600",
                      color: "var(--text-secondary)",
                      "white-space": "nowrap",
                    }}
                  >
                    {visibleCatNotes().length}/{catNotesAll().length}
                  </span>
                  {(
                    [
                      ["all", t("popup.filterAll")],
                      ["pinned", t("popup.noteFilterPinned")],
                      ["todo", t("popup.noteFilterTodo")],
                      ["secret", t("popup.noteFilterSecret")],
                      ["context", t("popup.noteFilterContext")],
                    ] as const
                  ).map(([fk, fl]) => (
                    <button
                      type="button"
                      data-testid={`popup-note-filter-${fk}`}
                      class={`btn xs pano-toolbar-btn ${noteFilter() === fk ? "primary" : ""}`}
                      onClick={() => setNoteFilter(fk)}
                    >
                      {fl}
                    </button>
                  ))}
                </div>
              </div>
            </Show>
            <Show when={catNotesAll().length > 0 && visibleCatNotes().length === 0}>
              <div class="empty-state" style={{ padding: "18px 10px", gap: "8px" }}>
                <div style={{ "font-size": "12px" }}>{t("popup.emptyFilteredNotes")}</div>
                <button type="button" class="btn xs" onClick={() => setNoteFilter("all")}>
                  {t("popup.filterAll")}
                </button>
              </div>
            </Show>
            <Show
              when={
                categories().length > 0 &&
                notes().length === 0 &&
                !quickNoteOpen() &&
                !openNoteObj()
              }
            >
              <div
                class="popup-quick-card"
                data-testid="popup-starter-notes-card"
                style={{ margin: "6px 0", padding: "12px", gap: "8px" }}
              >
                <strong style={{ "font-size": "12.5px" }}>{t("popup.starterCardTitle")}</strong>
                <div style={{ "font-size": "11.5px", color: "var(--text-secondary)" }}>
                  {t("popup.starterCardDesc")}
                </div>
                <div style={{ display: "flex", gap: "6px", "flex-wrap": "wrap" }}>
                  <button
                    type="button"
                    class="btn xs primary"
                    data-testid="popup-starter-notes-btn"
                    onClick={() => void createStarterNotes()}
                  >
                    {t("popup.starterCardBtn")}
                  </button>
                  <button
                    type="button"
                    class="btn xs"
                    data-testid="popup-onboard-cloud-btn"
                    onClick={async () => {
                      try {
                        const presets = await systemDetectBackupPresets();
                        const target = presets.find((p) => p.isCloud) ?? presets[0];
                        if (!target) {
                          void openWindow("manager");
                          return;
                        }
                        const sys = await systemGetState();
                        await systemUpdateAppearance({
                          ...sys.appearance,
                          autoBackupDir: target.path,
                        });
                        toast(`${t("popup.onboardCloudDone")}: ${target.label}`);
                      } catch (e) {
                        toast(formatIpcError(e));
                      }
                    }}
                  >
                    {t("popup.onboardCloudBtn")}
                  </button>
                </div>
              </div>
            </Show>
            <For each={visibleCatNotes()}>
              {(n, idx) => {
                const isExp = () => Boolean(expandedNoteIds()[n.id]);
                const noteLocked = () => isPopNoteLocked(n);
                const isPtrDragging = () => ptrDragNoteId() === n.id;
                return (
                  <article
                    data-note-id={n.id}
                    draggable={!noteLocked()}
                    onMouseEnter={() => scheduleHoverPreview(n)}
                    onMouseLeave={() => clearHoverPreview()}
                    onDragStart={(ev) => {
                      if (noteLocked()) {
                        ev.preventDefault();
                        return;
                      }
                      const joined = n.blocks
                        .filter((b) => canReadPopBlock(n, b))
                        .map((b) => b.value)
                        .join("\n");
                      if (joined) ev.dataTransfer?.setData("text/plain", joined);
                    }}
                    class={`p-item p-note-card ${selectedIdx() === idx() ? "kbd-selected" : ""} ${kbdMultiIds().includes(n.id) ? "kbd-multi-selected" : ""}`}
                    data-folder-tone={folderToneForCat(n.categoryId)}
                    classList={{
                      "ptr-dragging": isPtrDragging(),
                    }}
                    style={
                      isPtrDragging()
                        ? {
                            transform: `translate3d(0, ${ptrDragDy()}px, 0) scale(1.022)`,
                          }
                        : undefined
                    }
                  >
                    <div class="p-item-wrap p-note-wrap">
                      <div class="p-note-top-row">
                        <button
                          type="button"
                          data-testid="popup-note-drag-handle"
                          class="p-note-drag-grip"
                          title={t("popup.dragReorderTitle")}
                          aria-label={t("popup.dragReorderTitle")}
                          onClick={(ev) => ev.stopPropagation()}
                          onPointerDown={(ev) => startPointerNoteDrag(ev, n.id)}
                          onKeyDown={(ev) => {
                            if (ev.key === "ArrowUp" || ev.key === "ArrowDown") {
                              const cur = visibleCatNotes();
                              const curIdx = cur.findIndex((item) => item.id === n.id);
                              const nextIdx = ev.key === "ArrowUp" ? curIdx - 1 : curIdx + 1;
                              if (curIdx >= 0 && nextIdx >= 0 && nextIdx < cur.length) {
                                ev.preventDefault();
                                ev.stopPropagation();
                                void reorderVisibleCatNotes(
                                  n.id,
                                  cur[nextIdx].id,
                                  ev.key === "ArrowUp" ? "above" : "below",
                                );
                              }
                            }
                          }}
                        >
                          <SfIcon name="grip" size={12} />
                        </button>
                        {renderSlotBadge(idx())}
                        <button
                          type="button"
                          class="p-item-main"
                          onContextMenu={(ev) => openNoteCtxMenu(ev, n)}
                          onClick={(ev) => {
                            openNoteFromPopup(n, {
                              plainTextOnly: ev.shiftKey,
                              autoEnter: ev.ctrlKey,
                            });
                          }}
                        >
                          {renderNoteCardTitle(n, noteLocked())}
                        </button>
                      </div>
                      <div class="p-note-bottom-row">
                        <button
                          type="button"
                          class="p-note-sub-btn"
                          data-testid={`popup-note-sub-paste-${n.id}`}
                          onContextMenu={(ev) => openNoteCtxMenu(ev, n)}
                          onClick={(ev) => {
                            openNoteFromPopup(n, {
                              plainTextOnly: ev.shiftKey,
                              autoEnter: ev.ctrlKey,
                            });
                          }}
                        >
                          {renderNoteCardSub(n, noteLocked())}
                        </button>
                        <div class="p-clip-actions">
                          <button
                            type="button"
                            class="badge p-badge-btn"
                            data-testid={`popup-note-badge-paste-${n.id}`}
                            onContextMenu={(ev) => openNoteCtxMenu(ev, n)}
                            onClick={(ev) => {
                              ev.stopPropagation();
                              openNoteFromPopup(n, {
                                plainTextOnly: ev.shiftKey,
                                autoEnter: ev.ctrlKey,
                              });
                            }}
                          >
                            {n.blocks.length === 1 ? t("popup.pasteBtn") : t("popup.openBtn")}
                          </button>
                          <Show when={!noteLocked()}>{renderNoteQuickActionButtons(n)}</Show>
                          <button
                            type="button"
                            class={`p-clip-action-btn ${isExp() ? "active" : ""}`}
                            title={isExp() ? t("popup.collapseBtn") : t("popup.expandBtn")}
                            aria-label={isExp() ? t("popup.collapseBtn") : t("popup.expandBtn")}
                            aria-expanded={isExp()}
                            onClick={(ev) => {
                              ev.stopPropagation();
                              toggleExpandedNote(n.id);
                            }}
                          >
                            <SfIcon name={isExp() ? "arrowUp" : "chevronDown"} size={12} />
                          </button>
                        </div>
                      </div>
                    </div>
                    <Show when={inlineEditNoteId() === n.id}>
                      {renderInlineNoteEditor(n, true)}
                    </Show>
                    <Show when={isExp()}>{renderExpandedNoteBlocks(n)}</Show>
                  </article>
                );
              }}
            </For>
          </Show>
          <Show when={undoNoteToast()}>
            {(ut) => (
              <div class="pano-confirm-bar" data-testid="popup-note-undo-bar">
                <span>
                  {ut().title} · {t("popup.noteTrashedToast")}
                </span>
                <button
                  type="button"
                  class="btn xs primary"
                  data-testid="popup-note-undo-btn"
                  onClick={() => void undoLastTrashedNote()}
                >
                  {t("common.restore")}
                </button>
              </div>
            )}
          </Show>
        </div>

        <Show when={hoverPreview()}>
          {(hp) => (
            <div class="popup-purpose-dock" data-testid="popup-purpose-dock" role="tooltip">
              <Show when={hp().title}>
                <div class="popup-purpose-dock-title">💡 {hp().title}</div>
              </Show>
              <div class="popup-purpose-dock-text">{hp().body}</div>
            </div>
          )}
        </Show>

        <Show when={alwaysPlainPaste() || serialPaste()}>
          <div
            data-testid="popup-mode-status-bar"
            style={{
              display: "flex",
              gap: "6px",
              "align-items": "center",
              padding: "3px 12px",
              "font-size": "10.5px",
              "font-weight": "600",
              color: "var(--accent)",
              "border-top": "1px solid var(--border-subtle)",
              background: "var(--bg-subtle)",
            }}
          >
            <Show when={alwaysPlainPaste()}>
              <span>• {t("popup.modePlainActive")}</span>
            </Show>
            <Show when={serialPaste()}>
              <span>• {t("popup.modeSerialActive")}</span>
            </Show>
          </div>
        </Show>

        <div class="popup-footer-hint">
          <span>{t("popup.footerHints")}</span>
          <div style={{ display: "flex", "align-items": "center", gap: "4px" }}>
            <div class="popup-size-group">
              {(["sm", "md", "lg"] as const).map((sz) => (
                <button
                  type="button"
                  class={`popup-size-btn ${!hasCustomSize() && popupSize() === sz ? "active" : ""}`}
                  data-testid={`popup-size-${sz}`}
                  aria-pressed={!hasCustomSize() && popupSize() === sz}
                  onClick={() => void handlePopupResize(sz)}
                >
                  {sz === "sm" ? "S" : sz === "md" ? "M" : "L"}
                </button>
              ))}
            </div>
            <button
              type="button"
              class={`popup-size-btn ${blurOn() ? "active" : ""}`}
              data-testid="popup-footer-blur-toggle"
              aria-pressed={blurOn()}
              title={t("popup.footerPrivacyToggle")}
              aria-label={t("popup.footerPrivacyToggle")}
              onClick={() => togglePopupPrivacyBlur()}
            >
              <SfIcon name={blurOn() ? "eyeOff" : "eye"} size={11} />
            </button>
          </div>
          <span>{t("popup.footerKeys")}</span>
        </div>
      </div>

      {/* Sağ Tık Bağlam Menüsü */}
      <Show when={clipCtxMenu()}>
        {(cm) => {
          const c = cm().clip;
          return (
            <div
              class="ctx-menu"
              style={{
                left: `${cm().x}px`,
                top: `${cm().y}px`,
                "max-height": "348px",
                "overflow-y": "auto",
              }}
            >
              <button
                type="button"
                class="ctx-item"
                onClick={async () => {
                  const nextPin = !c.pinned;
                  try {
                    if (inTauri) await storageTogglePin(c.id, nextPin);
                    setClips((prev) =>
                      prev.map((x) => (x.id === c.id ? { ...x, pinned: nextPin } : x)),
                    );
                    setClipCtxMenu(null);
                  } catch (e) {
                    toast(formatIpcError(e));
                  }
                }}
              >
                <span>{c.pinned ? t("common.unpin") : t("common.pin")}</span>
              </button>
              <button
                type="button"
                class="ctx-item"
                onClick={async () => {
                  try {
                    const full = await resolveFullClipContent(c, {
                      onRequireVaultUnlock: () => toast(t("clip.peekVaultLocked")),
                      onError: (msg) => toast(msg),
                    });
                    if (full === null) return;
                    const isSensitive = c.sensitivity !== "normal" || Boolean(c.isLocked);
                    const defaultFid = categories().find((cat) => cat.id !== "pano")?.id ?? null;
                    const targetFolderId = activeCatId() !== "pano" ? activeCatId() : defaultFid;
                    if (inTauri) {
                      const nid = await notesUpsert({
                        id: null,
                        folderId: targetFolderId,
                        title: c.title || t("common.clipDefault"),
                        category: targetFolderId ?? "general",
                        isLocked: isSensitive,
                        targetDomains: [],
                        tags: ["pano"],
                      });
                      if (nid) {
                        await storageCreateNoteBlock({
                          noteId: nid,
                          title: c.title || t("common.clipDefault"),
                          blockType: isSensitive ? "secret" : "text",
                          label: t("sidebar.contentBlockLabel"),
                          content: full,
                          isLocked: isSensitive,
                        });
                      }
                      await hydratePopup();
                    } else {
                      setNotes((prev) => [
                        {
                          id: `pnote-${Date.now()}`,
                          categoryId: targetFolderId ?? "genel",
                          title: c.title || t("common.clipDefault"),
                          isLocked: isSensitive,
                          isPinned: false,
                          domains: [],
                          blocks: [
                            {
                              id: `pblk-${Date.now()}`,
                              label: t("sidebar.contentBlockLabel"),
                              value: full,
                              type: isSensitive ? "secret" : "text",
                              locked: isSensitive,
                            },
                          ],
                        },
                        ...prev,
                      ]);
                    }
                    setClipCtxMenu(null);
                    toast(t("popup.savedToNoteToast"));
                  } catch (e) {
                    toast(formatIpcError(e));
                  }
                }}
              >
                <span>{t("popup.saveAsNoteCtx")}</span>
              </button>
              <button
                type="button"
                data-testid="popup-ctx-clip-append-note"
                class="ctx-item"
                onClick={async () => {
                  setClipCtxMenu(null);
                  const full = await resolveFullClipContent(c, {
                    onRequireVaultUnlock: () => toast(t("clip.peekVaultLocked")),
                    onError: (msg) => toast(msg),
                  });
                  if (full === null) return;
                  setAppendClipDraft({
                    content: full,
                    isSensitive: c.sensitivity !== "normal" || Boolean(c.isLocked),
                  });
                }}
              >
                <span>{t("ctx.appendToNote")}</span>
              </button>
              <Show when={!c.isLocked && c.type !== "image" && c.type !== "files"}>
                <button
                  type="button"
                  data-testid="popup-ctx-clip-edit-once"
                  class="ctx-item"
                  onClick={async () => {
                    setClipCtxMenu(null);
                    const full = await resolveFullClipContent(c, {
                      onRequireVaultUnlock: () => toast(t("clip.peekVaultLocked")),
                      onError: (msg) => toast(msg),
                    });
                    if (full === null) return;
                    openOneTimeEditModal(full, c.sensitivity !== "normal" || Boolean(c.isLocked));
                  }}
                >
                  <span>{t("popup.oneTimeEditCtx")}</span>
                </button>
              </Show>
              <div class="ctx-sep" />
              <div class="ctx-label">{t("popup.transformSubmenu")}</div>
              {(
                [
                  ["upper", t("popup.txUpper")],
                  ["lower", t("popup.txLower")],
                  ["cleanSpaces", t("popup.txSpaces")],
                  ["stripUtm", t("popup.txUtm")],
                ] as Array<[QuickTransformKind, string]>
              ).map(([kind, lbl]) => (
                <button
                  type="button"
                  class="ctx-item"
                  onClick={async () => {
                    setClipCtxMenu(null);
                    const full = await resolveFullClipContent(c, {
                      onRequireVaultUnlock: () => toast(t("clip.peekVaultLocked")),
                      onError: (msg) => toast(msg),
                    });
                    if (full === null) return;
                    void pasteIntoTarget(
                      applyQuickTextTransform(full, kind),
                      c.sensitivity !== "normal" || Boolean(c.isLocked),
                      c.id,
                    );
                  }}
                >
                  <span>{lbl}</span>
                </button>
              ))}
              {(
                [
                  ["json_pretty", t("popup.txJsonPretty")],
                  ["json_minify", t("popup.txJsonMinify")],
                  ["lines_dedup", t("popup.txLinesDedup")],
                  ["lines_sort_tr", t("popup.txLinesSort")],
                  ["base64_encode", t("popup.txBase64Enc")],
                  ["base64_decode", t("popup.txBase64Dec")],
                  ["iban_grouped", t("popup.txIbanFmt")],
                  ["title_tr", t("popup.txTitleCase")],
                ] as const
              ).map(([txId, lbl]) => (
                <button
                  type="button"
                  class="ctx-item"
                  onClick={async () => {
                    setClipCtxMenu(null);
                    const full = await resolveFullClipContent(c, {
                      onRequireVaultUnlock: () => toast(t("clip.peekVaultLocked")),
                      onError: (msg) => toast(msg),
                    });
                    if (full === null) return;
                    try {
                      const out = await transformsApply(txId, full);
                      void pasteIntoTarget(
                        out.text,
                        c.sensitivity !== "normal" || Boolean(c.isLocked),
                        c.id,
                      );
                    } catch (err) {
                      toast(formatIpcError(err));
                    }
                  }}
                >
                  <span>{lbl}</span>
                </button>
              ))}
              <button
                type="button"
                class="ctx-item"
                data-testid="popup-ctx-burn-paste"
                onClick={() => {
                  setClipCtxMenu(null);
                  void handleBurnPasteClip(c);
                }}
              >
                <span>{t("clip.burnPasteBtn")}</span>
              </button>
              <Show when={c.type === "image"}>
                <button
                  type="button"
                  class="ctx-item"
                  onClick={() => {
                    setClipCtxMenu(null);
                    setRedactClipId(c.id);
                  }}
                >
                  <span>{t("redact.openBtn")}</span>
                </button>
                <button
                  type="button"
                  class="ctx-item"
                  onClick={async () => {
                    setClipCtxMenu(null);
                    try {
                      const raw = await qrDecodeFromClipboardImage(c.id);
                      const parsed = parseDecodedQrKind(raw);
                      await copySensitiveTextToClipboard(parsed.raw, false).catch(() => {});
                      toast(t("qr.decodedToast", { summary: parsed.summary }));
                    } catch (err) {
                      toast(formatIpcError(err));
                    }
                  }}
                >
                  <span>{t("qr.decodeBtn")}</span>
                </button>
              </Show>
              <Show when={c.type !== "image" && c.type !== "files" && !c.isLocked}>
                <button
                  type="button"
                  class="ctx-item"
                  onClick={() => {
                    setClipCtxMenu(null);
                    void startInlineClipEdit(c);
                  }}
                >
                  <span>{t("clip.editTextBtn")}</span>
                </button>
              </Show>
              <Show when={c.type !== "image" && c.sensitivity === "normal" && !c.isLocked}>
                <button
                  type="button"
                  class="ctx-item"
                  onClick={async () => {
                    setClipCtxMenu(null);
                    const full = await resolveFullClipContent(c, {
                      onRequireVaultUnlock: () => toast(t("clip.peekVaultLocked")),
                      onError: toast,
                    });
                    if (full) setQrModalPayload({ title: c.title, payload: full });
                  }}
                >
                  <span>{t("qr.shareBtn")}</span>
                </button>
              </Show>
              <div class="ctx-sep" />
              <button
                type="button"
                class="ctx-item danger"
                onClick={() => {
                  setClipCtxMenu(null);
                  void handleDeleteSingleClip(c);
                }}
              >
                <span>{t("common.delete")}</span>
              </button>
            </div>
          );
        }}
      </Show>

      {/* Üst Çubuk Favori Bağlam Menüsü */}
      <Show when={favCtxMenu()}>
        {(fm) => {
          const fv = fm().fav;
          return (
            <div class="ctx-menu" style={{ left: `${fm().x}px`, top: `${fm().y}px` }}>
              <button
                type="button"
                class="ctx-item"
                onClick={() => {
                  setFavCtxMenu(null);
                  if (fv.isNote && fv.note) {
                    openNoteFromPopup(fv.note);
                  } else {
                    void pasteIntoTarget(fv.content, fv.sensitive, fv.id);
                  }
                }}
              >
                <span>{t("popup.pasteBtn")}</span>
              </button>
              <button
                type="button"
                class="ctx-item danger"
                onClick={async () => {
                  setFavCtxMenu(null);
                  await unpinFavoriteQuickItem(fv);
                }}
              >
                <span>{t("popup.favRemoveBtn")}</span>
              </button>
            </div>
          );
        }}
      </Show>

      {/* Not Sağ Tık Bağlam Menüsü */}
      <Show when={noteCtxMenu()}>
        {(nm) => {
          const n = nm().note;
          return (
            <div class="ctx-menu" style={{ left: `${nm().x}px`, top: `${nm().y}px` }}>
              <button
                type="button"
                class="ctx-item"
                onClick={() => {
                  setNoteCtxMenu(null);
                  openNoteDetailsFromCtx(n);
                }}
              >
                <span>{t("popup.noteCtxOpen")}</span>
              </button>
              <button
                type="button"
                class="ctx-item"
                onClick={() => {
                  setNoteCtxMenu(null);
                  void pasteAllFromPopupNote(n);
                }}
              >
                <span>{t("popup.noteCtxPasteAll")}</span>
              </button>
              <button
                type="button"
                class="ctx-item"
                onClick={() => {
                  setNoteCtxMenu(null);
                  void startQueueFromPopupNote(n);
                }}
              >
                <span>{t("popup.noteCtxQueue")}</span>
              </button>
              <div class="ctx-sep" />
              <button
                type="button"
                class="ctx-item"
                onClick={() => {
                  setNoteCtxMenu(null);
                  void togglePinPopupNote(n);
                }}
              >
                <span>{n.isPinned ? t("common.unpin") : t("common.pin")}</span>
              </button>
              <Show when={!isPopNoteLocked(n)}>
                <button
                  type="button"
                  class="ctx-item"
                  data-testid="popup-ctx-quick-edit"
                  onClick={() => {
                    setNoteCtxMenu(null);
                    startInlineNoteEdit(n);
                  }}
                >
                  <span>{t("popup.quickEditNoteTitle")}</span>
                </button>
              </Show>
              <Show when={!isPopNoteLocked(n)}>
                <button
                  type="button"
                  class="ctx-item"
                  data-testid="popup-ctx-note-burn"
                  onClick={() => {
                    setNoteCtxMenu(null);
                    void pasteAndBurnNote(n);
                  }}
                >
                  <span>{t("popup.burnNoteBtn")}</span>
                </button>
                <button
                  type="button"
                  class="ctx-item"
                  data-testid="popup-ctx-note-copy"
                  onClick={() => {
                    setNoteCtxMenu(null);
                    void copyNoteAllToClipboardOnly(n);
                  }}
                >
                  <span>{t("popup.noteCtxCopyAll")}</span>
                </button>
                <button
                  type="button"
                  class="ctx-item"
                  data-testid="popup-ctx-note-duplicate"
                  onClick={() => {
                    setNoteCtxMenu(null);
                    void duplicatePopupNote(n);
                  }}
                >
                  <span>{t("popup.noteCtxDuplicate")}</span>
                </button>
                <button
                  type="button"
                  class="ctx-item"
                  data-testid="popup-ctx-note-edit-once"
                  onClick={() => {
                    setNoteCtxMenu(null);
                    const joined = n.blocks
                      .filter((b) => canReadPopBlock(n, b))
                      .map((b) => b.value)
                      .join("\n");
                    openOneTimeEditModal(
                      joined,
                      n.blocks.some((b) => b.locked || b.type === "secret"),
                    );
                  }}
                >
                  <span>{t("popup.oneTimeEditCtx")}</span>
                </button>
                <div class="ctx-sep" />
                {[0, 1, 2].map((slot) => {
                  const isAssigned = () => quickSlotNoteIds()[slot] === n.id;
                  return (
                    <button
                      type="button"
                      class="ctx-item"
                      data-testid={`popup-ctx-note-slot-${slot}`}
                      onClick={() => {
                        setNoteCtxMenu(null);
                        void assignNoteQuickSlot(slot, n);
                      }}
                    >
                      <span>
                        {isAssigned()
                          ? t("popup.noteCtxQuickSlotClear", { slot: String(slot + 1) })
                          : t("popup.noteCtxQuickSlot", { slot: String(slot + 1) })}
                      </span>
                    </button>
                  );
                })}
              </Show>
              <button
                type="button"
                class="ctx-item"
                onClick={() => {
                  setNoteCtxMenu(null);
                  void editNoteInStudio(n);
                }}
              >
                <span>{t("popup.noteCtxEditStudio")}</span>
              </button>
              <div class="ctx-sep" />
              <button
                type="button"
                class="ctx-item danger"
                data-testid="popup-ctx-note-trash"
                onClick={() => {
                  setNoteCtxMenu(null);
                  void trashPopupNoteWithUndo(n);
                }}
              >
                <span>{t("popup.noteCtxTrash")}</span>
              </button>
            </div>
          );
        }}
      </Show>

      {/* Kilitli Not Açma */}
      <Show when={unlockModalNote()}>
        {(n) => (
          <dialog
            open
            class="modal-backdrop"
            aria-label={t("popup.lockedNote")}
            onClick={(e) => {
              if (e.target === e.currentTarget) closeUnlockModal();
            }}
            onKeyDown={(e) => {
              if (e.key === "Escape") closeUnlockModal();
            }}
          >
            <div class="modal-dialog">
              <div class="modal-header">
                <h3>{t("popup.lockedNoteModal", { title: n().title })}</h3>
                <button type="button" class="btn-icon" onClick={() => closeUnlockModal()}>
                  <SfIcon name="closeX" size={14} />
                </button>
              </div>
              <div class="modal-body">
                <input
                  ref={unlockInputRef}
                  type="password"
                  class="input"
                  placeholder={t("popup.vaultPwdPlaceholder")}
                  value={unlockPin()}
                  onInput={(e) => setUnlockPin(e.currentTarget.value)}
                  onFocus={() => {
                    if (inTauri) void setPopupSearchFocus(true);
                  }}
                  onBlur={syncPopupInputFocusOnBlur}
                />
              </div>
              <div class="modal-footer">
                <button
                  type="button"
                  class="btn sm primary"
                  onClick={async () => {
                    if (inTauri) {
                      try {
                        await unlockVault(unlockPin().trim());
                        setVaultUnlocked(true);
                        void refreshPopupTotps(true);
                      } catch (e) {
                        toast(formatIpcError(e));
                        return;
                      }
                    }
                    setUnlockedNoteIds((p) => ({ ...p, [n().id]: true }));
                    setOpenNoteId(n().id);
                    closeUnlockModal();
                  }}
                >
                  {t("modal.unlockBtn")}
                </button>
              </div>
            </div>
          </dialog>
        )}
      </Show>

      <QrModal
        open={Boolean(qrModalPayload())}
        title={qrModalPayload()?.title}
        payload={qrModalPayload()?.payload ?? ""}
        onClose={() => setQrModalPayload(null)}
        onToast={toast}
      />

      <ImageRedactModal
        open={Boolean(redactClipId())}
        clipId={redactClipId()}
        onClose={() => setRedactClipId(null)}
        onSaved={() => void hydratePopup()}
        onToast={toast}
      />

      <div
        class="popup-kbd-hint-bar"
        style={{
          display: "flex",
          "align-items": "center",
          "justify-content": "space-between",
          gap: "8px",
          padding: "4px 12px 6px",
          "font-size": "10.5px",
          opacity: "0.72",
          "border-top": "1px solid var(--border-subtle, rgba(128,128,128,0.16))",
          "user-select": "none",
          "white-space": "nowrap",
          overflow: "hidden",
        }}
      >
        <span>{t("popup.kbdHintLeft")}</span>
        <span>{t("popup.kbdHintRight")}</span>
      </div>

      <Show when={oneTimeEditDraft()}>
        {(draft) => (
          <div class="modal-backdrop" data-testid="popup-one-time-edit-modal">
            <div
              class="modal-card"
              role="dialog"
              aria-modal="true"
              aria-label={t("popup.oneTimeEditTitle")}
              style={{ "max-width": "340px", width: "92%" }}
            >
              <div class="modal-head">
                <div class="modal-title">{t("popup.oneTimeEditTitle")}</div>
                <button
                  type="button"
                  class="icon-btn"
                  onClick={() => setOneTimeEditDraft(null)}
                  aria-label={t("common.close")}
                >
                  <SfIcon name="closeX" size={13} />
                </button>
              </div>
              <textarea
                data-testid="popup-one-time-edit-input"
                class="textarea mono"
                rows={4}
                value={draft().text}
                onFocus={() => {
                  if (inTauri) void setPopupSearchFocus(true);
                }}
                onBlur={syncPopupInputFocusOnBlur}
                onInput={(e) =>
                  setOneTimeEditDraft({
                    text: e.currentTarget.value,
                    isSensitive: draft().isSensitive,
                  })
                }
              />
              <div class="modal-footer">
                <button
                  type="button"
                  class="btn sm primary"
                  data-testid="popup-one-time-edit-paste"
                  onClick={() => {
                    const cur = oneTimeEditDraft();
                    setOneTimeEditDraft(null);
                    syncPopupInputFocusOnBlur();
                    if (cur) void pasteIntoTarget(cur.text, cur.isSensitive);
                  }}
                >
                  {t("popup.oneTimeEditPasteBtn")}
                </button>
              </div>
            </div>
          </div>
        )}
      </Show>

      <Show when={appendClipDraft()}>
        <div class="modal-backdrop" data-testid="popup-append-note-modal">
          <div
            class="modal-card"
            role="dialog"
            aria-modal="true"
            aria-label={t("popup.appendToNoteTitle")}
            style={{ "max-width": "320px", width: "90%" }}
          >
            <div class="modal-head">
              <div class="modal-title">{t("popup.appendToNoteTitle")}</div>
              <button
                type="button"
                class="icon-btn"
                onClick={() => setAppendClipDraft(null)}
                aria-label={t("common.close")}
              >
                <SfIcon name="closeX" size={13} />
              </button>
            </div>
            <div
              style={{
                display: "flex",
                "flex-direction": "column",
                gap: "6px",
                "max-height": "220px",
                "overflow-y": "auto",
              }}
            >
              <Show
                when={notes().some((n) => !isPopNoteLocked(n))}
                fallback={
                  <div class="muted" style={{ "font-size": "12px", padding: "8px 0" }}>
                    {t("popup.appendToNoteEmpty")}
                  </div>
                }
              >
                <For each={notes().filter((n) => !isPopNoteLocked(n))}>
                  {(targetNote) => (
                    <button
                      type="button"
                      class="btn sm"
                      data-testid={`popup-append-target-${targetNote.id}`}
                      style={{ "justify-content": "flex-start", "text-align": "left" }}
                      onClick={() => void appendClipToExistingNote(targetNote)}
                    >
                      <SfIcon name="note" size={12} />
                      <span
                        style={{
                          overflow: "hidden",
                          "text-overflow": "ellipsis",
                          "white-space": "nowrap",
                        }}
                      >
                        {targetNote.title}
                      </span>
                    </button>
                  )}
                </For>
              </Show>
            </div>
          </div>
        </div>
      </Show>

      <Show when={resizingSize()}>
        {(rs) => (
          <div class="popup-resize-hud" data-testid="popup-resize-hud">
            {rs().w} × {rs().h}
          </div>
        )}
      </Show>

      <div
        class="popup-resize-bottom"
        data-testid="popup-resize-bottom"
        aria-hidden="true"
        onPointerDown={(ev) => startPopupResizeDrag(ev, "y")}
        onDblClick={() => void handlePopupResize("md")}
      >
        <span class="popup-resize-pill" aria-hidden="true" />
      </div>
      <div
        class="popup-resize-right"
        data-testid="popup-resize-right"
        aria-hidden="true"
        onPointerDown={(ev) => startPopupResizeDrag(ev, "x")}
        onDblClick={() => void handlePopupResize("md")}
      />
      <div
        class="popup-resize-corner"
        data-testid="popup-resize-corner"
        aria-hidden="true"
        onPointerDown={(ev) => startPopupResizeDrag(ev, "xy")}
        onDblClick={() => void handlePopupResize("md")}
      />

      <Show when={altKeyTips()}>
        <div
          class="popup-keytips-bar"
          data-testid="popup-keytips-bar"
          style={{
            position: "fixed",
            left: "10px",
            right: "10px",
            bottom: "10px",
            padding: "6px 10px",
            "border-radius": "8px",
            background: "var(--bg-elevated, rgba(15, 23, 42, 0.94))",
            border: "1px solid var(--border-subtle, rgba(255,255,255,0.14))",
            "font-size": "11px",
            display: "flex",
            "flex-wrap": "wrap",
            gap: "8px",
            "z-index": "90",
            "pointer-events": "none",
          }}
        >
          <span>
            <strong>1–9</strong> {t("popup.keytipPaste")}
          </span>
          <span>
            <strong>Tab</strong> {t("popup.keytipSwitch")}
          </span>
          <span>
            <strong>F2</strong> {t("common.edit")}
          </span>
          <span>
            <strong>Alt+↵</strong> {t("popup.keytipAll")}
          </span>
          <span>
            <strong>Shift+↵</strong> {t("popup.keytipPlain")}
          </span>
          <span>
            <strong>F1</strong> {t("popup.keytipHelp")}
          </span>
        </div>
      </Show>

      <Show when={toastMsg()}>
        <div class="toast-host" style={{ left: "12px", right: "12px", bottom: "12px" }}>
          <div class="toast-item">
            <SfIcon name="check" size={13} />
            <span>{toastMsg()}</span>
          </div>
        </div>
      </Show>
      <UpdateModal preferTarget="popup" />
    </div>
  );
}
