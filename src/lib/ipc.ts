import { invoke } from "@tauri-apps/api/core";
import { resolveActiveLocale } from "./i18n/locale";
import { generateDeterministicQrSvg } from "./panomEngines";
import type { ColorPaletteId } from "./theme";

export interface DiagnosticsSnapshot {
  appVersion: string;
  phase: string;
  bootMs: number;
  uptimeSecs: number;
  portableMode: boolean;
  safeMode: boolean;
  rootDir: string;
  dataDir: string;
  logsDir: string;
  webview2Dir: string;
  openWindows: string[];
  popupIdleDestroySecs: number;
  dwmBackdropActive: boolean;
  storageStartupError: string | null;
}

export type WindowKind = "popup" | "manager" | "queue_hud" | "snippet_picker";

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export function formatIpcError(err: unknown): string {
  if (typeof err === "object" && err !== null && "message" in err) {
    const rec = err as { code?: unknown; message?: unknown };
    const prefix = typeof rec.code === "string" ? `[${rec.code}] ` : "";
    return `${prefix}${String(rec.message)}`;
  }
  if (err instanceof Error) {
    return err.message;
  }
  return String(err);
}

export function isVaultLockedError(err: unknown): boolean {
  if (err && typeof err === "object" && "code" in err) {
    const code = String((err as { code?: unknown }).code ?? "");
    if (code === "E_VAULT_LOCKED" || code === "VaultLocked") {
      return true;
    }
  }
  const low = formatIpcError(err).toLocaleLowerCase(resolveActiveLocale());
  return (
    low.includes("kasa kilitli") || low.includes("vaultlocked") || low.includes("e_vault_locked")
  );
}

export function isVaultNotConfiguredError(err: unknown): boolean {
  if (err && typeof err === "object" && "code" in err) {
    const code = String((err as { code?: unknown }).code ?? "");
    if (code === "E_VAULT_NOT_CONFIGURED" || code === "VaultNotConfigured") {
      return true;
    }
  }
  const low = formatIpcError(err).toLocaleLowerCase(resolveActiveLocale());
  return (
    low.includes("kasa henüz kurul") ||
    low.includes("kurulmamış") ||
    low.includes("e_vault_not_configured")
  );
}

/** Parses `TEMPLATE_PROMPTS_REQUIRED_JSON:[...]` or `TEMPLATE_PROMPTS_REQUIRED:A|B` preflight errors. */
export function parseTemplatePromptsRequiredError(err: unknown): string[] | null {
  const msg = formatIpcError(err);
  const jsonMarker = "TEMPLATE_PROMPTS_REQUIRED_JSON:";
  const jsonIdx = msg.indexOf(jsonMarker);
  if (jsonIdx >= 0) {
    try {
      const parsed = JSON.parse(msg.slice(jsonIdx + jsonMarker.length).trim());
      if (Array.isArray(parsed)) {
        const fields = parsed.map((s) => String(s ?? "").trim()).filter((s) => s.length > 0);
        if (fields.length > 0) return fields;
      }
    } catch {
      // fall through to pipe parser
    }
  }
  const marker = "TEMPLATE_PROMPTS_REQUIRED:";
  const idx = msg.indexOf(marker);
  if (idx < 0) return null;
  const tail = msg.slice(idx + marker.length).trim();
  const fields = tail
    .split("|")
    .map((s) => s.trim())
    .filter((s) => s.length > 0);
  return fields.length > 0 ? fields : null;
}

export async function getAppDiagnostics(): Promise<DiagnosticsSnapshot> {
  if (!isTauriRuntime()) {
    return {
      appVersion: "0.1.0-preview",
      phase: "FAZ-00 (Browser Preview)",
      bootMs: 0,
      uptimeSecs: 0,
      portableMode: false,
      safeMode: false,
      rootDir: "%LOCALAPPDATA%\\PanomWindows",
      dataDir: "%LOCALAPPDATA%\\PanomWindows\\data",
      logsDir: "%LOCALAPPDATA%\\PanomWindows\\logs",
      webview2Dir: "%LOCALAPPDATA%\\PanomWindows\\webview2",
      openWindows: ["manager"],
      popupIdleDestroySecs: 300,
      dwmBackdropActive: false,
      storageStartupError: null,
    };
  }
  return invoke<DiagnosticsSnapshot>("get_app_diagnostics");
}

export async function openWindow(kind: WindowKind): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("open_window", { kind });
}

export async function hidePopup(): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("hide_popup");
}

export async function closeQueueHud(): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("close_queue_hud");
}

export async function openLogsDir(): Promise<void> {
  if (!isTauriRuntime()) {
    throw new Error("Log klasörü yalnızca Tauri masaüstü uygulaması içinden açılabilir.");
  }
  await invoke("open_logs_dir");
}

export async function sanitizePreview(input: string): Promise<string> {
  if (!isTauriRuntime()) {
    throw new Error(
      "PrivacySanitizer yalnızca Tauri masaüstü çekirdeği çalışırken test edilebilir.",
    );
  }
  return invoke<string>("sanitize_preview", { input });
}

export type InputCaptureMode = "hybridRawFirst" | "rawInputOnly" | "hookOnly";
export type LongPressButtonMode = "both" | "rightOnly" | "leftOnly" | "disabled";
export type InputPointerKind = "mouse" | "touch" | "pen";
export interface HotkeyBinding {
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
  key: string;
}
export type TriggerSource =
  | "longPress"
  | "middleClick"
  | "altRightClick"
  | "xButton1"
  | "xButton2"
  | "globalHotkey";
export type SuppressionReason =
  | "fullscreenGame"
  | "presentationMode"
  | "busyNotificationState"
  | "blacklistedApp";

export interface InputConfig {
  holdMs: number;
  prefetchMs: number;
  toleranceDip: number;
  captureMode: InputCaptureMode;
  middleClick: boolean;
  middleClickHoldMs: number;
  altRightClick: boolean;
  suppressAltRightMenu: boolean;
  xbuttonInstant: number | null;
  forceHotkeyEverywhere: boolean;
  hotkeyOnlyPopup?: boolean;
  longPressButton?: LongPressButtonMode;
  popupHotkey?: HotkeyBinding;
  ocrHotkeyEnabled?: boolean;
  quickActionsHotkeyEnabled?: boolean;
  privacyBlurHotkeyEnabled?: boolean;
  panicLockHotkeyEnabled?: boolean;
  queueNextHotkeyEnabled?: boolean;
  quickCaptureHotkeyEnabled?: boolean;
  repeatLastHotkeyEnabled?: boolean;
  blacklist: string[];
}

export interface LatencySnapshot {
  eventsAccepted: number;
  idleMovesDropped: number;
  ringOverflows: number;
  hookReinstalls: number;
  powerResumes: number;
  lastNs: number;
  avgNs: number;
  maxNs: number;
  p99UpperUs: number;
  over1msCount: number;
}

export interface PrefetchEvent {
  x: number;
  y: number;
  dpi: number;
  pointer: InputPointerKind;
}

export interface TriggerRequest {
  x: number;
  y: number;
  dpi: number;
  source: TriggerSource;
  pointer: InputPointerKind;
  preHeated: boolean;
  forceEverywhere: boolean;
  foregroundProcess: string | null;
  uipiElevated: boolean;
  suppressedReason: SuppressionReason | null;
}

export interface InputTelemetrySnapshot {
  captureMode: InputCaptureMode;
  rawInputActive: boolean;
  hookActive: boolean;
  hookSuspendedForApp: boolean;
  hotkeyAltVRegistered: boolean;
  hotkeyPopupRegistered?: boolean;
  hotkeyQuickCaptureRegistered?: boolean;
  hotkeyCtrlShiftSpaceRegistered: boolean;
  hotkeyPrivacyBlurRegistered?: boolean;
  hotkeyPanicLockRegistered?: boolean;
  hotkeyOcrRegistered?: boolean;
  hotkeyQuickActionsRegistered?: boolean;
  quickActionsFeatureEnabled?: boolean;
  hotkeyQueueNextRegistered?: boolean;
  hotkeyRepeatLastRegistered?: boolean;
  activeProviders: string[];
  latency: LatencySnapshot;
  recentTriggers: TriggerRequest[];
  prefetchCount: number;
  config: InputConfig;
}

export interface BenchmarkResult {
  iterations: number;
  idleIterations: number;
  activeIterations: number;
  idleDropAvgNs: number;
  activePipelineAvgNs: number;
  p99UpperUs: number;
  maxNs: number;
}

export const PREVIEW_INPUT_TELEMETRY: InputTelemetrySnapshot = {
  captureMode: "hybridRawFirst",
  rawInputActive: false,
  hookActive: false,
  hookSuspendedForApp: false,
  hotkeyAltVRegistered: false,
  hotkeyPopupRegistered: false,
  hotkeyQuickCaptureRegistered: false,
  hotkeyCtrlShiftSpaceRegistered: false,
  hotkeyQueueNextRegistered: false,
  activeProviders: ["global_hotkey_alt_v"],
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
    holdMs: 0,
    prefetchMs: 140,
    toleranceDip: 5,
    captureMode: "hybridRawFirst",
    middleClick: false,
    middleClickHoldMs: 0,
    altRightClick: false,
    suppressAltRightMenu: false,
    xbuttonInstant: null,
    forceHotkeyEverywhere: true,
    hotkeyOnlyPopup: true,
    longPressButton: "disabled",
    popupHotkey: { ctrl: false, alt: true, shift: false, key: "V" },
    blacklist: ["valorant.exe", "cs2.exe", "keepassxc.exe"],
  },
};

export async function getInputTelemetry(): Promise<InputTelemetrySnapshot> {
  if (!isTauriRuntime()) {
    return PREVIEW_INPUT_TELEMETRY;
  }
  return invoke<InputTelemetrySnapshot>("get_input_telemetry");
}

export async function updateInputConfig(config: InputConfig): Promise<InputTelemetrySnapshot> {
  if (!isTauriRuntime()) {
    const b = config.popupHotkey;
    if (
      b?.ctrl &&
      !b.alt &&
      !b.shift &&
      ["C", "V", "X", "A", "Z", "S"].includes(b.key.toUpperCase())
    ) {
      throw new Error(
        "Ctrl+C/V/X/A/Z/S gibi temel Windows kısayolları atanamaz. Alt veya Ctrl+Shift kombinasyonu seçin.",
      );
    }
    return {
      ...PREVIEW_INPUT_TELEMETRY,
      captureMode: config.captureMode,
      hotkeyPopupRegistered: true,
      hotkeyAltVRegistered: true,
      config,
    };
  }
  return invoke<InputTelemetrySnapshot>("update_input_config", { config });
}

export async function resetInputTelemetry(): Promise<InputTelemetrySnapshot> {
  if (!isTauriRuntime()) {
    return PREVIEW_INPUT_TELEMETRY;
  }
  return invoke<InputTelemetrySnapshot>("reset_input_telemetry");
}

export async function runInputBenchmark(): Promise<BenchmarkResult> {
  if (!isTauriRuntime()) {
    return {
      iterations: 100_000,
      idleIterations: 50_000,
      activeIterations: 50_000,
      idleDropAvgNs: 0,
      activePipelineAvgNs: 0,
      p99UpperUs: 0,
      maxNs: 0,
    };
  }
  return invoke<BenchmarkResult>("run_input_benchmark");
}

export type FieldKind =
  | "password"
  | "otp2fa"
  | "email"
  | "search"
  | "url"
  | "codeEditor"
  | "chatInput"
  | "richText"
  | "plainText"
  | "unknown";

export type ProbeLayer =
  | "win32FastReject"
  | "win32FastAccept"
  | "uiaPrefetchHit"
  | "uiaCold"
  | "timeoutFallback";

export interface ScreenRect {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

export interface DetectionConfig {
  timeoutMs: number;
  prefetchTtlMs: number;
  allowlist: string[];
}

export interface DetectionDecision {
  x: number;
  y: number;
  accepted: boolean;
  isPasswordField: boolean;
  fieldKind: FieldKind;
  layer: ProbeLayer;
  latencyUs: number;
  timedOut: boolean;
  matchedDepth: number;
  targetHwnd: number;
  controlTypeId: number;
  ariaRole: string | null;
  fieldLabel: string | null;
  windowTitle: string | null;
  adapterId: string | null;
  processName: string | null;
  automationId: string | null;
  helpText: string | null;
  caretRect: ScreenRect | null;
  elementRect: ScreenRect | null;
  reason: string;
}

export interface DetectionTelemetrySnapshot {
  uiaInitialized: boolean;
  totalProbes: number;
  acceptedCount: number;
  rejectedCount: number;
  fastPathCount: number;
  prefetchHits: number;
  timeoutCount: number;
  avgLatencyUs: number;
  lastLatencyUs: number;
  recentProbes: DetectionDecision[];
  config: DetectionConfig;
}

export const PREVIEW_DETECTION_TELEMETRY: DetectionTelemetrySnapshot = {
  uiaInitialized: false,
  totalProbes: 0,
  acceptedCount: 0,
  rejectedCount: 0,
  fastPathCount: 0,
  prefetchHits: 0,
  timeoutCount: 0,
  avgLatencyUs: 0,
  lastLatencyUs: 0,
  recentProbes: [],
  config: {
    timeoutMs: 150,
    prefetchTtlMs: 600,
    allowlist: [],
  },
};

export type PasteMethod =
  | "unicodeDirect"
  | "clipboardCtrlV"
  | "clipboardCtrlShiftV"
  | "clipboardShiftInsert"
  | "clipboardOnlyUipi";

export type PasteSuffix = "none" | "enter" | "tab";

export interface PasteConfig {
  restorePreviousClipboard: boolean;
  restoreDelayMs: number;
  secretClearSecs: number;
  preferUnicodeShort: boolean;
  unicodeMaxChars: number;
  maxSnapshotMb: number;
  preferPlainText: boolean;
}

export interface PasteCommandInput {
  text?: string;
  useLiveClipboard?: boolean;
  sessionItemId?: number;
  storageItemId?: string;
  noteId?: string;
  isSensitive?: boolean;
  suffix?: PasteSuffix;
  plainTextOnly?: boolean;
  templateInputs?: Record<string, string>;
}

export interface SessionClipItem {
  id: number;
  preview: string;
  charCount: number;
  isSensitive: boolean;
  createdAtMs: number;
}

export interface PasteOutcome {
  success: boolean;
  method: PasteMethod;
  suffix: PasteSuffix;
  charCount: number;
  latencyUs: number;
  restoreScheduled: boolean;
  secretWipeSecs: number | null;
  snapshotTruncated: boolean;
  uipiManualCopy: boolean;
  targetProcess: string | null;
  message: string;
}

export interface PasteTelemetrySnapshot {
  totalPastes: number;
  unicodeDirectCount: number;
  clipboardPasteCount: number;
  uipiFallbackCount: number;
  restoredCount: number;
  secretWipeScheduledCount: number;
  secretWipeCompletedCount: number;
  pendingSecretWipeSecs: number | null;
  pendingSecretWipeUntilMs: number | null;
  lastLatencyUs: number;
  recentPastes: PasteOutcome[];
  sessionItems: SessionClipItem[];
  config: PasteConfig;
}

export interface PopupContextSnapshot {
  targetDecision: DetectionDecision | null;
  targetUipiElevated: boolean;
  clipboardPreview: string | null;
  clipboardBytes: number;
  clipboardIsSensitive: boolean;
  pasteConfig: PasteConfig;
  pendingSecretWipeSecs: number | null;
  pendingSecretWipeUntilMs: number | null;
  sessionItems: SessionClipItem[];
  dwmBackdropActive: boolean;
  searchFocusActive: boolean;
  ghostPeekActive: boolean;
}

export const PREVIEW_PASTE_CONFIG: PasteConfig = {
  restorePreviousClipboard: true,
  restoreDelayMs: 140,
  secretClearSecs: 30,
  preferUnicodeShort: true,
  unicodeMaxChars: 16,
  maxSnapshotMb: 12,
  preferPlainText: true,
};

export const PREVIEW_PASTE_TELEMETRY: PasteTelemetrySnapshot = {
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
  config: PREVIEW_PASTE_CONFIG,
};

export const PREVIEW_POPUP_CONTEXT: PopupContextSnapshot = {
  targetDecision: null,
  targetUipiElevated: false,
  clipboardPreview: "TR33 0006 1005 1978 6457 8413 26",
  clipboardBytes: 66,
  clipboardIsSensitive: false,
  pasteConfig: PREVIEW_PASTE_CONFIG,
  pendingSecretWipeSecs: null,
  pendingSecretWipeUntilMs: null,
  sessionItems: [],
  dwmBackdropActive: false,
  searchFocusActive: false,
  ghostPeekActive: false,
};

export async function getDetectionTelemetry(): Promise<DetectionTelemetrySnapshot> {
  if (!isTauriRuntime()) {
    return PREVIEW_DETECTION_TELEMETRY;
  }
  return invoke<DetectionTelemetrySnapshot>("get_detection_telemetry");
}

export async function updateDetectionConfig(
  config: DetectionConfig,
): Promise<DetectionTelemetrySnapshot> {
  if (!isTauriRuntime()) {
    return { ...PREVIEW_DETECTION_TELEMETRY, config };
  }
  return invoke<DetectionTelemetrySnapshot>("update_detection_config", { config });
}

export async function resetDetectionTelemetry(): Promise<DetectionTelemetrySnapshot> {
  if (!isTauriRuntime()) {
    return PREVIEW_DETECTION_TELEMETRY;
  }
  return invoke<DetectionTelemetrySnapshot>("reset_detection_telemetry");
}

export async function probePointNow(x: number, y: number): Promise<DetectionDecision> {
  if (!isTauriRuntime()) {
    return {
      x,
      y,
      accepted: false,
      isPasswordField: false,
      fieldKind: "unknown",
      layer: "timeoutFallback",
      latencyUs: 0,
      timedOut: false,
      matchedDepth: 0,
      targetHwnd: 0,
      controlTypeId: 0,
      ariaRole: null,
      fieldLabel: null,
      windowTitle: null,
      adapterId: null,
      processName: null,
      automationId: null,
      helpText: null,
      caretRect: null,
      elementRect: null,
      reason: "Önizleme modunda UIA yoklaması yalnızca Tauri içinde çalışır",
    };
  }
  return invoke<DetectionDecision>("probe_point_now", { x, y });
}

export async function probeWebviewElement(
  clientX: number,
  clientY: number,
): Promise<DetectionDecision> {
  if (!isTauriRuntime()) {
    return {
      x: Math.round(clientX),
      y: Math.round(clientY),
      accepted: false,
      isPasswordField: false,
      fieldKind: "unknown",
      layer: "timeoutFallback",
      latencyUs: 0,
      timedOut: false,
      matchedDepth: 0,
      targetHwnd: 0,
      controlTypeId: 0,
      ariaRole: null,
      fieldLabel: null,
      windowTitle: null,
      adapterId: null,
      processName: null,
      automationId: null,
      helpText: null,
      caretRect: null,
      elementRect: null,
      reason: "Önizleme modunda UIA yoklaması yalnızca Tauri içinde çalışır",
    };
  }
  return invoke<DetectionDecision>("probe_webview_element", { clientX, clientY });
}

export async function getPopupContext(): Promise<PopupContextSnapshot> {
  if (!isTauriRuntime()) {
    return PREVIEW_POPUP_CONTEXT;
  }
  return invoke<PopupContextSnapshot>("get_popup_context");
}

export async function pasteItem(input: PasteCommandInput): Promise<PasteOutcome> {
  if (!isTauriRuntime()) {
    const simulatedLen = input.text?.length ?? (input.useLiveClipboard ? 32 : 12);
    return {
      success: true,
      method: "clipboardCtrlV",
      suffix: input.suffix ?? "none",
      charCount: simulatedLen,
      latencyUs: 850,
      restoreScheduled: !input.isSensitive,
      secretWipeSecs: input.isSensitive ? 30 : null,
      snapshotTruncated: false,
      uipiManualCopy: false,
      targetProcess: "preview.exe",
      message: "Önizleme modunda yapıştırma simüle edildi",
    };
  }
  const invokeInput: Record<string, unknown> = {
    text: input.text ?? "",
    useLiveClipboard: input.useLiveClipboard ?? false,
    sessionItemId: input.sessionItemId ?? null,
    storageItemId: input.storageItemId ?? null,
    noteId: input.noteId ?? null,
    isSensitive: input.isSensitive ?? false,
    suffix: input.suffix ?? "none",
    plainTextOnly: input.plainTextOnly ?? null,
  };
  if (input.templateInputs !== undefined) {
    invokeInput.templateInputs = input.templateInputs;
  }
  return invoke<PasteOutcome>("paste_item", {
    input: invokeInput,
  });
}

export async function pasteItemBurn(input: PasteCommandInput): Promise<PasteOutcome> {
  if (!isTauriRuntime()) {
    return pasteItem(input);
  }
  const invokeInput: Record<string, unknown> = {
    text: input.text ?? "",
    useLiveClipboard: input.useLiveClipboard ?? false,
    sessionItemId: input.sessionItemId ?? null,
    storageItemId: input.storageItemId ?? null,
    noteId: input.noteId ?? null,
    isSensitive: input.isSensitive ?? false,
    suffix: input.suffix ?? "none",
    plainTextOnly: input.plainTextOnly ?? null,
    restoreClipboardOverride: false,
  };
  if (input.templateInputs !== undefined) {
    invokeInput.templateInputs = input.templateInputs;
  }
  return invoke<PasteOutcome>("paste_item_burn", {
    input: invokeInput,
  });
}

export async function pasteRepeatLast(): Promise<PasteOutcome> {
  if (!isTauriRuntime()) {
    return {
      success: true,
      method: "unicodeDirect",
      suffix: "none",
      charCount: 16,
      latencyUs: 95,
      restoreScheduled: false,
      secretWipeSecs: null,
      snapshotTruncated: false,
      uipiManualCopy: false,
      targetProcess: null,
      message: "Önizleme modunda son öğe tekrar basıldı",
    };
  }
  return invoke<PasteOutcome>("paste_repeat_last");
}

export async function readLiveClipboardDiffText(): Promise<string | null> {
  if (!isTauriRuntime()) {
    return "Pano Canlı İçeriği (Önizleme)";
  }
  return invoke<string | null>("read_live_clipboard_diff_text");
}

export async function clearClipboardNow(): Promise<boolean> {
  if (!isTauriRuntime()) return true;
  return invoke<boolean>("clear_clipboard_now");
}

export async function setPopupSearchFocus(enabled: boolean): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("set_popup_search_focus", { enabled });
}

export async function togglePopupGhostPeek(enabled: boolean): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("toggle_popup_ghost_peek", { enabled });
}

export async function setPopupStickyOpen(enabled: boolean): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("set_popup_sticky_open", { enabled });
}

export async function getPasteTelemetry(): Promise<PasteTelemetrySnapshot> {
  if (!isTauriRuntime()) {
    return PREVIEW_PASTE_TELEMETRY;
  }
  return invoke<PasteTelemetrySnapshot>("get_paste_telemetry");
}

export async function updatePasteConfig(config: PasteConfig): Promise<PasteTelemetrySnapshot> {
  if (!isTauriRuntime()) {
    return { ...PREVIEW_PASTE_TELEMETRY, config };
  }
  return invoke<PasteTelemetrySnapshot>("update_paste_config", { config });
}

export async function resetPasteTelemetry(): Promise<PasteTelemetrySnapshot> {
  if (!isTauriRuntime()) {
    return PREVIEW_PASTE_TELEMETRY;
  }
  return invoke<PasteTelemetrySnapshot>("reset_paste_telemetry");
}

export interface StorageConfig {
  maxHistoryItems: number;
  maxDiskMb: number;
  vaultAutoLockMins: number;
  unpinnedRetentionDays?: number | null;
}

export async function storagePreviewRetentionPurge(days: number | null): Promise<number> {
  if (!isTauriRuntime()) return 0;
  return invoke<number>("storage_preview_retention_purge", { days });
}

export async function storageCreateNoteFromClips(params: {
  clipIds: string[];
  title?: string | null;
  folderId?: string | null;
}): Promise<string> {
  if (!isTauriRuntime()) return `preview-note-${Date.now()}`;
  return invoke<string>("storage_create_note_from_clips", {
    clipIds: params.clipIds,
    title: params.title ?? null,
    folderId: params.folderId ?? null,
  });
}

export interface StorageDiagnosticsSnapshot {
  sqliteVersion: string;
  cipherSuite: string;
  strictDefensiveWal: boolean;
  schemaVersion: number;
  dbBytes: number;
  blobsBytes: number;
  clipboardCount: number;
  lockedBlocksCount: number;
  ramPublicDocs: number;
  ramVaultDocs: number;
  localDekRamLocked: boolean;
  localDekProvider: string;
  vaultConfigured: boolean;
  vaultUnlocked: boolean;
  vaultAutoLockRemainingSecs: number | null;
  failedUnlockAttempts: number;
  quickCheckOk: boolean;
  lastSearchUs: number;
  config: StorageConfig;
}

export interface SaveClipInput {
  content: string;
  contentType?: string;
  sensitivity?: string;
  sourceApp?: string;
  sourceTitle?: string;
  sourceDomain?: string;
  isPinned?: boolean;
}

export interface OcrEntityChip {
  kind: string;
  value: string;
  label: string;
}

export type OcrDefaultMode = "paragraph" | "tableTsv" | "singleLine";

export interface OcrConfig {
  enabled: boolean;
  preferredLanguage: string;
  autoInvertDark: boolean;
  upscaleSmallRegions: boolean;
  defaultMode: OcrDefaultMode;
  snipAutoPaste: boolean;
  autoOcrBackground?: boolean;
}

export interface OcrLanguageInfo {
  tag: string;
  displayName: string;
}

export interface OcrTelemetrySnapshot {
  active: boolean;
  queueDepth: number;
  processedCount: number;
  emptyCount: number;
  failedCount: number;
  secretRedactedCount: number;
  snipCount: number;
  lastOcrMs: number;
  lastLanguage: string | null;
  lastError: string | null;
  availableLanguages: OcrLanguageInfo[];
  config: OcrConfig;
}

export interface OcrSnipOutcome {
  captured: boolean;
  cancelled: boolean;
  textChars: number;
  isSecret: boolean;
  preview: string | null;
  savedClipId: string | null;
  pasted: boolean;
  entities: OcrEntityChip[];
  message: string;
}

export interface StoredOcrPayload {
  text: string;
  tableText: string;
  singleLineText: string;
  preview: string | null;
  languageTag: string;
  isSecret: boolean;
  secretKind: string | null;
  entities: OcrEntityChip[];
  encryptedEmpty: boolean;
}

export interface DecryptedClipSummary {
  id: string;
  contentType: string;
  preview: string;
  charCount: number;
  byteSize: number;
  sourceApp: string | null;
  sourceTitle: string | null;
  sourceDomain?: string | null;
  sensitivity: string;
  isPinned: boolean;
  useCount: number;
  createdAt: number;
  lastUsedAt: number;
  imageWidth: number | null;
  imageHeight: number | null;
  hasThumbnail: boolean;
  expiresAt: number | null;
  localOnly: boolean;
  hasOcrText: boolean;
  ocrPreview: string | null;
  ocrIsSecret: boolean;
  ocrEntities: OcrEntityChip[];
  isLocked?: boolean;
  needsUnlock?: boolean;
  isContentTruncated?: boolean;
  secretKind?: string | null;
  tableTsv?: string | null;
  tableMarkdown?: string | null;
}

export type SecretGuardPolicy = "maskedAutoWipe" | "zeroTraceWipeOnly" | "recordNormally";

export interface ClipboardMonitorConfig {
  enabled: boolean;
  debounceMs: number;
  captureImages: boolean;
  captureFiles: boolean;
  maxTextKb: number;
  maxImageMb: number;
  secretGuardPolicy: SecretGuardPolicy;
  secretWipeSecs: number;
  ignoreIncognitoBrowsers: boolean;
  ignoredProcesses: string[];
  sensitiveAutoExpireMins?: number | null;
}

export interface ClipboardMonitorTelemetrySnapshot {
  active: boolean;
  paused: boolean;
  pauseRemainingSecs: number | null;
  capturedCount: number;
  dedupedCount: number;
  skippedPrivacyMarkerCount: number;
  skippedProcessCount: number;
  skippedOversizeCount: number;
  secretMaskedCount: number;
  secretZeroTraceCount: number;
  imageCapturedCount: number;
  filesCapturedCount: number;
  droppedBusyCount: number;
  floodThrottledCount?: number;
  lastCaptureUs: number;
  lastCapturedType: string | null;
  lastSourceApp: string | null;
  config: ClipboardMonitorConfig;
}

export const PREVIEW_CLIPBOARD_MONITOR_TELEMETRY: ClipboardMonitorTelemetrySnapshot = {
  active: false,
  paused: false,
  pauseRemainingSecs: null,
  capturedCount: 0,
  dedupedCount: 0,
  skippedPrivacyMarkerCount: 0,
  skippedProcessCount: 0,
  skippedOversizeCount: 0,
  secretMaskedCount: 0,
  secretZeroTraceCount: 0,
  imageCapturedCount: 0,
  filesCapturedCount: 0,
  droppedBusyCount: 0,
  floodThrottledCount: 0,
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
    ignoredProcesses: ["keepassxc.exe", "bitwarden.exe", "1password.exe"],
    sensitiveAutoExpireMins: null,
  },
};

export interface QuotaSweepResult {
  removedRows: number;
  orphanRemoved: number;
}

export interface BackupEntry {
  path: string;
  fileName: string;
  sizeBytes: number;
  blobCount: number;
  createdAtMs: number;
}

export interface NoteBlockRecord {
  id: string;
  noteId: string;
  blockOrder: number;
  blockType: string;
  isLocked: boolean;
  label: string | null;
  content: string;
  isChecked: boolean | null;
}

export interface FolderRecord {
  id: string;
  name: string;
  sortOrder: number;
  isLocked: boolean;
  parentId?: string | null;
  profileId?: string | null;
  color?: string | null;
  icon?: string | null;
  createdAt: number;
  updatedAt: number;
}

export const PREVIEW_STORAGE_DIAG: StorageDiagnosticsSnapshot = {
  sqliteVersion: "3.54.1-preview",
  cipherSuite: "AES-256-GCM-SIV (RFC 8452) + Argon2id + BLAKE3-Keyed",
  strictDefensiveWal: true,
  schemaVersion: 1,
  dbBytes: 0,
  blobsBytes: 0,
  clipboardCount: 0,
  lockedBlocksCount: 0,
  ramPublicDocs: 0,
  ramVaultDocs: 0,
  localDekRamLocked: false,
  localDekProvider: "dpapi",
  vaultConfigured: false,
  vaultUnlocked: false,
  vaultAutoLockRemainingSecs: null,
  failedUnlockAttempts: 0,
  quickCheckOk: true,
  lastSearchUs: 0,
  config: {
    maxHistoryItems: 500,
    maxDiskMb: 512,
    vaultAutoLockMins: 15,
  },
};

let previewStorageState: StorageDiagnosticsSnapshot = {
  ...PREVIEW_STORAGE_DIAG,
  config: { ...PREVIEW_STORAGE_DIAG.config },
};

export async function getStorageDiagnostics(): Promise<StorageDiagnosticsSnapshot> {
  if (!isTauriRuntime()) {
    return {
      ...previewStorageState,
      config: { ...previewStorageState.config },
    };
  }
  return invoke<StorageDiagnosticsSnapshot>("get_storage_diagnostics");
}

export async function updateStorageConfig(
  config: StorageConfig,
): Promise<StorageDiagnosticsSnapshot> {
  if (!isTauriRuntime()) {
    previewStorageState = {
      ...previewStorageState,
      config: { ...config },
    };
    return {
      ...previewStorageState,
      config: { ...previewStorageState.config },
    };
  }
  return invoke<StorageDiagnosticsSnapshot>("update_storage_config", { config });
}

export async function setupVault(password: string): Promise<string> {
  if (!isTauriRuntime()) {
    previewStorageState = {
      ...previewStorageState,
      vaultConfigured: true,
      vaultUnlocked: true,
    };
    return "AAAA1111-BBBB2222-CCCC3333-DDDD4444-EEEE5555-FFFF6666-77778888-99990000";
  }
  return invoke<string>("setup_vault", { password });
}

export async function unlockVault(password: string): Promise<void> {
  if (!isTauriRuntime()) {
    previewStorageState = {
      ...previewStorageState,
      vaultConfigured: true,
      vaultUnlocked: true,
    };
    return;
  }
  await invoke("unlock_vault", { password });
}

export async function unlockVaultRecovery(
  recoveryKey: string,
  newPassword?: string,
): Promise<void> {
  if (!isTauriRuntime()) {
    previewStorageState = {
      ...previewStorageState,
      vaultConfigured: true,
      vaultUnlocked: true,
    };
    return;
  }
  await invoke("unlock_vault_recovery", {
    recoveryKey,
    newPassword: newPassword ?? null,
  });
}

export async function lockVault(): Promise<void> {
  if (!isTauriRuntime()) {
    previewStorageState = {
      ...previewStorageState,
      vaultUnlocked: previewSyncTelemetry.remoteVaultUnlocked,
    };
    return;
  }
  await invoke("lock_vault");
}

export async function changeVaultPassword(
  currentPassword: string,
  newPassword: string,
): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("change_vault_password", { currentPassword, newPassword });
}

export async function rotateRecoveryKey(): Promise<string> {
  if (!isTauriRuntime()) {
    return "1111AAAA-2222BBBB-3333CCCC-4444DDDD-5555EEEE-6666FFFF-77778888-99990000";
  }
  return invoke<string>("rotate_recovery_key");
}

export async function storageCreateBackup(): Promise<string> {
  if (!isTauriRuntime()) {
    return "%LOCALAPPDATA%\\PanomWindows\\backups\\panom_preview.bak";
  }
  return invoke<string>("storage_create_backup");
}

export async function storageVerifyBackup(path: string): Promise<boolean> {
  if (!isTauriRuntime()) return true;
  return invoke<boolean>("storage_verify_backup", { path });
}

export async function storageRunQuotaSweep(): Promise<QuotaSweepResult> {
  if (!isTauriRuntime()) {
    return { removedRows: 0, orphanRemoved: 0 };
  }
  return invoke<QuotaSweepResult>("storage_run_quota_sweep");
}

export async function storageSaveClip(input: SaveClipInput): Promise<DecryptedClipSummary> {
  if (!isTauriRuntime()) {
    return {
      id: "preview-id",
      contentType: input.contentType ?? "text",
      preview: input.content.slice(0, 60),
      charCount: input.content.length,
      byteSize: input.content.length,
      sourceApp: input.sourceApp ?? null,
      sourceTitle: input.sourceTitle ?? null,
      sensitivity: input.sensitivity ?? "normal",
      isPinned: input.isPinned ?? false,
      useCount: 1,
      createdAt: Date.now(),
      lastUsedAt: Date.now(),
      imageWidth: null,
      imageHeight: null,
      hasThumbnail: false,
      expiresAt: null,
      localOnly: false,
      hasOcrText: false,
      ocrPreview: null,
      ocrIsSecret: false,
      ocrEntities: [],
    };
  }
  return invoke<DecryptedClipSummary>("storage_save_clip", { input });
}

export async function storageSearchClips(
  query: string,
  limit?: number,
  options?: { contentType?: string; pinnedOnly?: boolean },
): Promise<DecryptedClipSummary[]> {
  if (!isTauriRuntime()) {
    return [];
  }
  return invoke<DecryptedClipSummary[]>("storage_search_clips", {
    query,
    contentType: options?.contentType ?? null,
    pinnedOnly: options?.pinnedOnly ?? false,
    limit: limit ?? 20,
  });
}

export async function storageGetClipContent(id: string): Promise<string> {
  if (!isTauriRuntime()) return "";
  return invoke<string>("storage_get_clip_content", { id });
}

export interface ClearClipsResult {
  deleted: number;
  skippedLocked: number;
}

export async function storageDeleteClip(
  id: string,
  wipeMatchingClipboard?: boolean,
): Promise<boolean> {
  if (!isTauriRuntime()) return true;
  return invoke<boolean>("storage_delete_clip", {
    id,
    wipeMatchingClipboard: wipeMatchingClipboard ?? false,
  });
}

export async function storageUpdateClipText(
  id: string,
  content: string,
): Promise<DecryptedClipSummary> {
  if (!isTauriRuntime()) {
    const trimmed = content.trim();
    const preview = trimmed.length > 120 ? `${trimmed.slice(0, 120)}…` : trimmed;
    return {
      id,
      contentType: "text",
      preview,
      charCount: content.length,
      byteSize: new TextEncoder().encode(content).length,
      sourceApp: null,
      sourceTitle: null,
      sensitivity: "normal",
      isPinned: false,
      useCount: 1,
      createdAt: Date.now(),
      lastUsedAt: Date.now(),
      imageWidth: null,
      imageHeight: null,
      hasThumbnail: false,
      expiresAt: null,
      localOnly: false,
      hasOcrText: false,
      ocrPreview: null,
      ocrIsSecret: false,
      ocrEntities: [],
    };
  }
  return invoke<DecryptedClipSummary>("storage_update_clip_text", { id, content });
}

export async function storageDeleteClipsBatch(ids: string[]): Promise<ClearClipsResult> {
  if (!isTauriRuntime()) {
    return { deleted: ids.length, skippedLocked: 0 };
  }
  return invoke<ClearClipsResult>("storage_delete_clips_batch", { ids });
}

export async function storageClearClips(includePinned?: boolean): Promise<ClearClipsResult> {
  if (!isTauriRuntime()) {
    return { deleted: includePinned ? 3 : 1, skippedLocked: 0 };
  }
  return invoke<ClearClipsResult>("storage_clear_clips", {
    includePinned: includePinned ?? false,
  });
}

export async function storageTogglePin(id: string, pinned: boolean): Promise<boolean> {
  if (!isTauriRuntime()) return true;
  return invoke<boolean>("storage_toggle_pin", { id, pinned });
}

export async function storageListBackups(): Promise<BackupEntry[]> {
  if (!isTauriRuntime()) return [];
  return invoke<BackupEntry[]>("storage_list_backups");
}

export async function storageRestoreBackup(path: string): Promise<StorageDiagnosticsSnapshot> {
  if (!isTauriRuntime()) return PREVIEW_STORAGE_DIAG;
  return invoke<StorageDiagnosticsSnapshot>("storage_restore_backup", { path });
}

export async function storageCreateFolder(
  name: string,
  isLocked: boolean,
  profileId?: string | null,
  color?: string | null,
  icon?: string | null,
  parentId?: string | null,
): Promise<string> {
  if (!isTauriRuntime()) return "preview-folder-id";
  return invoke<string>("storage_create_folder", {
    name,
    isLocked,
    profileId: profileId ?? null,
    color: color ?? null,
    icon: icon ?? null,
    parentId: parentId ?? null,
  });
}

export async function storageCreateNoteBlock(params: {
  noteId: string;
  title: string;
  blockType: string;
  label?: string;
  content: string;
  isLocked: boolean;
}): Promise<string> {
  if (!isTauriRuntime()) return "preview-block-id";
  return invoke<string>("storage_create_note_block", {
    noteId: params.noteId,
    title: params.title,
    blockType: params.blockType,
    label: params.label ?? null,
    content: params.content,
    isLocked: params.isLocked,
  });
}

export async function storageReadNoteBlocks(noteId: string): Promise<NoteBlockRecord[]> {
  if (!isTauriRuntime()) return PREVIEW_NOTE_BLOCKS[noteId] ?? [];
  return invoke<NoteBlockRecord[]>("storage_read_note_blocks", { noteId });
}

export const PREVIEW_FOLDERS: FolderRecord[] = [
  {
    id: "preview-fld-finans",
    name: "Finans",
    sortOrder: 0,
    isLocked: false,
    createdAt: 1700000000,
    updatedAt: 1700000000,
  },
];

export async function storageListFolders(): Promise<FolderRecord[]> {
  if (!isTauriRuntime()) return PREVIEW_FOLDERS;
  return invoke<FolderRecord[]>("storage_list_folders");
}

export async function storageDeleteFolder(
  id: string,
  options?: { reassignToFolderId?: string | null; sendToTrash?: boolean },
): Promise<boolean> {
  if (!isTauriRuntime()) return true;
  return invoke<boolean>("storage_delete_folder", {
    id,
    reassignToFolderId: options?.reassignToFolderId ?? null,
    sendToTrash: options?.sendToTrash ?? false,
  });
}

export async function storageReadNoteTitle(noteId: string): Promise<string> {
  if (!isTauriRuntime()) return "";
  return invoke<string>("storage_read_note_title", { noteId });
}

export async function getClipboardMonitorTelemetry(): Promise<ClipboardMonitorTelemetrySnapshot> {
  if (!isTauriRuntime()) {
    return PREVIEW_CLIPBOARD_MONITOR_TELEMETRY;
  }
  return invoke<ClipboardMonitorTelemetrySnapshot>("get_clipboard_monitor_telemetry");
}

export async function updateClipboardMonitorConfig(
  config: ClipboardMonitorConfig,
): Promise<ClipboardMonitorTelemetrySnapshot> {
  if (!isTauriRuntime()) {
    return { ...PREVIEW_CLIPBOARD_MONITOR_TELEMETRY, config };
  }
  return invoke<ClipboardMonitorTelemetrySnapshot>("update_clipboard_monitor_config", { config });
}

export async function pauseClipboardMonitor(
  durationMins: number,
): Promise<ClipboardMonitorTelemetrySnapshot> {
  if (!isTauriRuntime()) {
    return {
      ...PREVIEW_CLIPBOARD_MONITOR_TELEMETRY,
      paused: true,
      pauseRemainingSecs: durationMins > 0 ? durationMins * 60 : null,
    };
  }
  return invoke<ClipboardMonitorTelemetrySnapshot>("pause_clipboard_monitor", { durationMins });
}

export async function resumeClipboardMonitor(): Promise<ClipboardMonitorTelemetrySnapshot> {
  if (!isTauriRuntime()) {
    return PREVIEW_CLIPBOARD_MONITOR_TELEMETRY;
  }
  return invoke<ClipboardMonitorTelemetrySnapshot>("resume_clipboard_monitor");
}

export async function storageListClipsFiltered(params?: {
  contentType?: string;
  pinnedOnly?: boolean;
  limit?: number;
  offset?: number;
}): Promise<DecryptedClipSummary[]> {
  if (!isTauriRuntime()) {
    return [];
  }
  return invoke<DecryptedClipSummary[]>("storage_list_clips_filtered", {
    contentType: params?.contentType ?? null,
    pinnedOnly: params?.pinnedOnly ?? false,
    limit: params?.limit ?? 50,
    offset: params?.offset ?? 0,
  });
}

export async function storageGetClipThumbnail(id: string): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  return invoke<string | null>("storage_get_clip_thumbnail", { id });
}

export async function storagePeekSecretClip(id: string): Promise<string> {
  if (!isTauriRuntime()) return "";
  return invoke<string>("storage_peek_secret_clip", { id });
}

export async function storageCopyClipToClipboard(id: string): Promise<boolean> {
  if (!isTauriRuntime()) return true;
  return invoke<boolean>("storage_copy_clip_to_clipboard", { id });
}

export const PREVIEW_OCR_TELEMETRY: OcrTelemetrySnapshot = {
  active: true,
  queueDepth: 0,
  processedCount: 0,
  emptyCount: 0,
  failedCount: 0,
  secretRedactedCount: 0,
  snipCount: 0,
  lastOcrMs: 0,
  lastLanguage: "tr",
  lastError: null,
  availableLanguages: [{ tag: "tr", displayName: "Türkçe" }],
  config: {
    enabled: true,
    preferredLanguage: "tr-TR",
    autoInvertDark: true,
    upscaleSmallRegions: true,
    defaultMode: "paragraph",
    snipAutoPaste: true,
    autoOcrBackground: true,
  },
};

export async function copySensitiveTextToClipboard(
  text: string,
  sensitive = true,
): Promise<boolean> {
  if (!isTauriRuntime()) return true;
  return invoke<boolean>(
    "copy_sensitive_text_to_clipboard",
    sensitive ? { text } : { text, sensitive: false },
  );
}

export async function getOcrTelemetry(): Promise<OcrTelemetrySnapshot> {
  if (!isTauriRuntime()) return PREVIEW_OCR_TELEMETRY;
  return invoke<OcrTelemetrySnapshot>("get_ocr_telemetry");
}

export async function updateOcrConfig(config: OcrConfig): Promise<OcrTelemetrySnapshot> {
  if (!isTauriRuntime()) {
    return { ...PREVIEW_OCR_TELEMETRY, config };
  }
  return invoke<OcrTelemetrySnapshot>("update_ocr_config", { config });
}

export async function runOcrForClip(id: string): Promise<StoredOcrPayload> {
  if (!isTauriRuntime()) {
    return {
      text: "",
      tableText: "",
      singleLineText: "",
      preview: null,
      languageTag: "tr",
      isSecret: false,
      secretKind: null,
      entities: [],
      encryptedEmpty: true,
    };
  }
  return invoke<StoredOcrPayload>("run_ocr_for_clip", { id });
}

export async function pasteClipOcrText(
  id: string,
  mode: "default" | "paragraph" | "table" | "single_line" = "default",
  entityValue?: string,
): Promise<PasteOutcome> {
  if (!isTauriRuntime()) {
    return {
      success: true,
      method: "clipboardCtrlV",
      suffix: "none",
      charCount: 0,
      latencyUs: 0,
      restoreScheduled: false,
      secretWipeSecs: null,
      snapshotTruncated: false,
      uipiManualCopy: false,
      targetProcess: null,
      message: "Önizleme modunda OCR yapıştır simülasyonu.",
    };
  }
  return invoke<PasteOutcome>("paste_clip_ocr_text", {
    id,
    mode,
    entityValue: entityValue ?? null,
  });
}

export async function copyClipOcrText(
  id: string,
  mode: "default" | "paragraph" | "table" | "single_line" = "default",
  entityValue?: string,
): Promise<boolean> {
  if (!isTauriRuntime()) return true;
  return invoke<boolean>("copy_clip_ocr_text", {
    id,
    mode,
    entityValue: entityValue ?? null,
  });
}

export async function triggerOcrSnip(): Promise<OcrSnipOutcome> {
  if (!isTauriRuntime()) {
    return {
      captured: false,
      cancelled: true,
      textChars: 0,
      isSecret: false,
      preview: null,
      savedClipId: null,
      pasted: false,
      entities: [],
      message: "Önizleme modunda ekran OCR snip çalıştırılamaz.",
    };
  }
  return invoke<OcrSnipOutcome>("trigger_ocr_snip");
}

export interface ColorPickerOutcome {
  cancelled: boolean;
  hex: string | null;
  rgb: string | null;
  savedClipId: string | null;
}

export async function triggerColorPicker(): Promise<ColorPickerOutcome> {
  if (!isTauriRuntime()) {
    return {
      cancelled: false,
      hex: "#2563EB",
      rgb: "rgb(37, 99, 235)",
      savedClipId: null,
    };
  }
  return invoke<ColorPickerOutcome>("trigger_color_picker");
}

export async function openWindowsLanguageSettings(): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("open_windows_language_settings");
}

export type ContextIntent =
  | "general"
  | "iban"
  | "otp2fa"
  | "email"
  | "phone"
  | "address"
  | "tckn"
  | "vkn"
  | "card"
  | "password"
  | "url"
  | "code"
  | "chat"
  | "search";

export interface ContextConfig {
  enabled: boolean;
  enableBrowserOmniboxUia: boolean;
  enableSelfLearning: boolean;
  enableOcrSynergy: boolean;
  enableChatSecretGuard: boolean;
  halfLifeDays: number;
  maxRecommendations: number;
}

export interface ContextSnapshot {
  intent: ContextIntent;
  intentLabelTr: string;
  confidence: number;
  domain: string | null;
  registrableDomain: string | null;
  domainFromOmnibox: boolean;
  processName: string | null;
  windowTitle: string | null;
  workspaceHint: string | null;
  controlHint: string | null;
  providerTags: string[];
  isPasswordField: boolean;
  isChatOrSearchSurface: boolean;
  isIncognito: boolean;
  hasStrongContext: boolean;
  affinityKeysCount: number;
}

export interface RankedRecommendation {
  itemType: string;
  itemId: string;
  contentType: string;
  preview: string;
  score: number;
  reason: string;
  reasonBadges: string[];
  affinityUses: number;
  sourceDomain: string | null;
  isSecret: boolean;
  recommendedEntity: OcrEntityChip | null;
  totpCode?: string | null;
  totpNextCode?: string | null;
  totpRemainingSecs?: number | null;
  totpPeriod?: number | null;
}

export interface RankedContextResponse {
  snapshot: ContextSnapshot;
  recommended: RankedRecommendation[];
  lockedMatchHint: string | null;
  blockedSecretCount: number;
  evaluationUs: number;
  evaluatedAtMs: number;
}

export interface ContextTelemetrySnapshot {
  phase: string;
  config: ContextConfig;
  evaluationsCount: number;
  affinityHitsCount: number;
  blockedSecretCount: number;
  omniboxHitsCount: number;
  affinityRowsCount: number;
  lastEvalUs: number;
  lastIntent: string | null;
  providerIds: string[];
}

export interface ContextSimulationInput {
  processName?: string | null;
  windowTitle?: string | null;
  fieldKind?: FieldKind | null;
  isPasswordField?: boolean | null;
  fieldLabel?: string | null;
  automationId?: string | null;
  helpText?: string | null;
  explicitDomain?: string | null;
}

export const PREVIEW_CONTEXT_CONFIG: ContextConfig = {
  enabled: true,
  enableBrowserOmniboxUia: true,
  enableSelfLearning: true,
  enableOcrSynergy: true,
  enableChatSecretGuard: true,
  halfLifeDays: 7,
  maxRecommendations: 3,
};

export const PREVIEW_CONTEXT_TELEMETRY: ContextTelemetrySnapshot = {
  phase: "FAZ-07 Bağlam Okuyan Sıralama & Öz-Öğrenme",
  config: PREVIEW_CONTEXT_CONFIG,
  evaluationsCount: 4,
  affinityHitsCount: 2,
  blockedSecretCount: 1,
  omniboxHitsCount: 3,
  affinityRowsCount: 6,
  lastEvalUs: 185,
  lastIntent: "IBAN / Hesap",
  providerIds: ["browser_domain", "ide_workspace", "tr_finance_form"],
};

export const PREVIEW_CONTEXT_RANKING: RankedContextResponse = {
  snapshot: {
    intent: "iban",
    intentLabelTr: "IBAN / Hesap",
    confidence: 0.95,
    domain: "garantibbva.com.tr",
    registrableDomain: "garantibbva.com.tr",
    domainFromOmnibox: true,
    processName: "chrome.exe",
    windowTitle: "Garanti BBVA İnternet Bankacılığı - Chrome",
    workspaceHint: null,
    controlHint: "alici iban numarasi",
    providerTags: ["browser"],
    isPasswordField: false,
    isChatOrSearchSurface: false,
    isIncognito: false,
    hasStrongContext: true,
    affinityKeysCount: 3,
  },
  recommended: [
    {
      itemType: "clipboard",
      itemId: "preview-iban-1",
      contentType: "iban",
      preview: "TR33 0006 1005 1978 6457 8413 26",
      score: 14.8,
      reason: "IBAN uyumu · Öz-öğrenme 4×",
      reasonBadges: ["IBAN uyumu", "Bu sitede 4×"],
      affinityUses: 4,
      sourceDomain: "garantibbva.com.tr",
      isSecret: false,
      recommendedEntity: null,
    },
    {
      itemType: "clipboard",
      itemId: "preview-ocr-1",
      contentType: "image",
      preview: "[Ekran Alıntısı · Dekont]",
      score: 10.6,
      reason: "OCR IBAN çıkarımı",
      reasonBadges: ["OCR IBAN"],
      affinityUses: 1,
      sourceDomain: "garantibbva.com.tr",
      isSecret: false,
      recommendedEntity: {
        kind: "iban",
        value: "TR120006200119000006295812",
        label: "IBAN",
      },
    },
    {
      itemType: "note",
      itemId: "preview-note-bank",
      contentType: "note",
      preview: "Banka & IBAN Paketi",
      score: 10.1,
      reason: "Alan adı uyumu · Çok bloklu not",
      reasonBadges: ["Alan adı uyumu", "Çok bloklu"],
      affinityUses: 2,
      sourceDomain: "garantibbva.com.tr",
      isSecret: false,
      recommendedEntity: null,
    },
  ],
  lockedMatchHint: null,
  blockedSecretCount: 0,
  evaluationUs: 185,
  evaluatedAtMs: Date.now(),
};

let previewContextConfigState: ContextConfig = { ...PREVIEW_CONTEXT_CONFIG };

export async function getContextRecommendations(): Promise<RankedContextResponse> {
  if (!isTauriRuntime()) {
    return PREVIEW_CONTEXT_RANKING;
  }
  return invoke<RankedContextResponse>("get_context_recommendations");
}

export async function getContextTelemetry(): Promise<ContextTelemetrySnapshot> {
  if (!isTauriRuntime()) {
    return { ...PREVIEW_CONTEXT_TELEMETRY, config: previewContextConfigState };
  }
  return invoke<ContextTelemetrySnapshot>("get_context_telemetry");
}

export async function updateContextConfig(
  config: ContextConfig,
): Promise<ContextTelemetrySnapshot> {
  if (!isTauriRuntime()) {
    previewContextConfigState = { ...config };
    return { ...PREVIEW_CONTEXT_TELEMETRY, config: previewContextConfigState };
  }
  return invoke<ContextTelemetrySnapshot>("update_context_config", { config });
}

export async function forgetContextRecommendation(
  itemType: string,
  itemId: string,
): Promise<number> {
  if (!isTauriRuntime()) return 1;
  return invoke<number>("forget_context_recommendation", { itemType, itemId });
}

export async function resetContextLearning(): Promise<number> {
  if (!isTauriRuntime()) return 6;
  return invoke<number>("reset_context_learning");
}

export async function simulateContextRanking(
  input: ContextSimulationInput,
): Promise<RankedContextResponse> {
  if (!isTauriRuntime()) {
    const proc = (input.processName ?? "").toLowerCase();
    const label = (input.fieldLabel ?? "").toLowerCase();
    if (proc === "whatsapp.exe" || input.fieldKind === "chatInput") {
      return {
        ...PREVIEW_CONTEXT_RANKING,
        snapshot: {
          ...PREVIEW_CONTEXT_RANKING.snapshot,
          intent: "chat",
          intentLabelTr: "Sohbet / Mesaj",
          domain: input.explicitDomain ?? "web.whatsapp.com",
          processName: input.processName ?? "whatsapp.exe",
          windowTitle: input.windowTitle ?? "WhatsApp",
          isChatOrSearchSurface: true,
        },
        recommended: [],
        blockedSecretCount: 1,
      };
    }
    if (proc === "code.exe" || input.fieldKind === "codeEditor") {
      return {
        ...PREVIEW_CONTEXT_RANKING,
        snapshot: {
          ...PREVIEW_CONTEXT_RANKING.snapshot,
          intent: "code",
          intentLabelTr: "Kod / Terminal",
          domain: null,
          domainFromOmnibox: false,
          processName: "code.exe",
          windowTitle: input.windowTitle ?? "ranker.rs - Visual Studio Code",
          workspaceHint: ".rs",
        },
        recommended: [
          {
            itemType: "clipboard",
            itemId: "preview-code-1",
            contentType: "code",
            preview: "blake3::keyed_hash(local_dek.as_bytes(), key.as_bytes())",
            score: 9.2,
            reason: "Kod / JSON · Öz-öğrenme 2×",
            reasonBadges: ["Kod / JSON", "Bu sitede 2×"],
            affinityUses: 2,
            sourceDomain: null,
            isSecret: false,
            recommendedEntity: null,
          },
        ],
        blockedSecretCount: 0,
      };
    }
    if (input.fieldKind === "otp2fa" || label.includes("2fa") || label.includes("doğrulama")) {
      return {
        ...PREVIEW_CONTEXT_RANKING,
        snapshot: {
          ...PREVIEW_CONTEXT_RANKING.snapshot,
          intent: "otp2fa",
          intentLabelTr: "2FA / Doğrulama",
          domain: input.explicitDomain ?? "github.com",
          processName: input.processName ?? "firefox.exe",
          windowTitle: input.windowTitle ?? "Two-factor auth · GitHub",
        },
        lockedMatchHint: "Kasada potansiyel eşleşme var (1 2FA / 0 kilitli not — Kasa Kilitli)",
      };
    }
    return PREVIEW_CONTEXT_RANKING;
  }
  return invoke<RankedContextResponse>("simulate_context_ranking", { input });
}

// ---------------------------------------------------------------------------
// FAZ-08: Notes, Templates, Folders, Unified Search v2, TOTP/2FA & StickySession
// ---------------------------------------------------------------------------

export type TotpAlgorithm = "SHA1" | "SHA256" | "SHA512";

export interface TotpConfig {
  clockSkewSecs: number;
  preferNextCodeUnder3s: boolean;
  autoWipeSecs: number;
}

export interface TotpLiveRecord {
  id: string;
  issuer: string;
  accountName: string;
  algorithm: TotpAlgorithm;
  digits: number;
  period: number;
  code: string;
  nextCode: string;
  remainingSecs: number;
  useCount: number;
  isLocked: boolean;
}

export interface NoteSummaryRecord {
  id: string;
  folderId: string | null;
  title: string;
  category: string;
  lockScope: string;
  isLocked: boolean;
  needsUnlock: boolean;
  hasSecretBlock?: boolean;
  isPinned: boolean;
  targetDomains: string[];
  tags: string[];
  blockCount: number;
  todoTotal: number;
  todoDone: number;
  preview: string;
  profileId?: string | null;
  useCount: number;
  updatedAt: number;
}

export interface UpsertNoteInput {
  id: string | null;
  folderId: string | null;
  title: string;
  category: string;
  isLocked: boolean;
  targetDomains: string[];
  tags: string[];
  profileId?: string | null;
}

export interface UpdateNoteBlockInput {
  blockId: string;
  blockType: string;
  label: string | null;
  content: string;
  isLocked: boolean;
  isChecked: boolean | null;
}

export interface ParsedSearchQuery {
  freeText: string;
  contentTag: string | null;
  domainFilter: string | null;
  pinnedOnly: boolean;
  todoOnly: boolean;
  secretOnly: boolean;
  kindFilter: string | null;
}

export interface UnifiedSearchResponse {
  clips: DecryptedClipSummary[];
  notes: NoteSummaryRecord[];
  totp: TotpLiveRecord[];
  parsedQuery: ParsedSearchQuery;
  elapsedUs: number;
}

export interface StickySessionSnapshot {
  active: boolean;
  noteId: string | null;
  noteTitle: string | null;
  sourceProcess: string | null;
  sourceHwnd: number;
  pastedBlockIds: string[];
  nextBlockId: string | null;
  totalBlocks: number;
  remainingSecs: number;
  allDoneGrace: boolean;
  openEverywhere: boolean;
  shouldAutoOpenForContext: boolean;
}

export const PREVIEW_TOTP_CONFIG: TotpConfig = {
  clockSkewSecs: 0,
  preferNextCodeUnder3s: true,
  autoWipeSecs: 30,
};

export const PREVIEW_TOTP_RECORDS: TotpLiveRecord[] = [
  {
    id: "preview-totp-github",
    issuer: "GitHub",
    accountName: "dev@panom.tr",
    algorithm: "SHA1",
    digits: 6,
    period: 30,
    code: "482915",
    nextCode: "913704",
    remainingSecs: 19,
    useCount: 5,
    isLocked: false,
  },
  {
    id: "preview-totp-garanti",
    issuer: "Garanti BBVA",
    accountName: "kurumsal@panom.tr",
    algorithm: "SHA256",
    digits: 6,
    period: 30,
    code: "731209",
    nextCode: "604518",
    remainingSecs: 2,
    useCount: 3,
    isLocked: false,
  },
];

export const PREVIEW_NOTES: NoteSummaryRecord[] = [
  {
    id: "preview-note-bank",
    folderId: "preview-fld-finans",
    title: "Banka & IBAN Paketi",
    category: "iban",
    lockScope: "none",
    isLocked: false,
    needsUnlock: false,
    hasSecretBlock: false,
    isPinned: true,
    targetDomains: ["garantibbva.com.tr"],
    tags: ["bank", "iban"],
    blockCount: 2,
    todoTotal: 0,
    todoDone: 0,
    preview: "TR33 0006 1005 1978 6457 8413 26",
    useCount: 4,
    updatedAt: Date.now(),
  },
  {
    id: "preview-note-todo",
    folderId: null,
    title: "Günlük Kontrol Listesi",
    category: "todo",
    lockScope: "none",
    isLocked: false,
    needsUnlock: false,
    hasSecretBlock: false,
    isPinned: false,
    targetDomains: [],
    tags: ["todo"],
    blockCount: 2,
    todoTotal: 2,
    todoDone: 1,
    preview: "Fatura doğrulaması",
    useCount: 1,
    updatedAt: Date.now() - 60_000,
  },
];

export const PREVIEW_NOTE_BLOCKS: Record<string, NoteBlockRecord[]> = {
  "preview-note-bank": [
    {
      id: "preview-blk-iban",
      noteId: "preview-note-bank",
      blockOrder: 0,
      blockType: "iban",
      isLocked: false,
      label: "IBAN",
      content: "TR33 0006 1005 1978 6457 8413 26",
      isChecked: null,
    },
    {
      id: "preview-blk-holder",
      noteId: "preview-note-bank",
      blockOrder: 1,
      blockType: "text",
      isLocked: false,
      label: "Alıcı",
      content: "Panom Yazılım A.Ş.",
      isChecked: null,
    },
  ],
  "preview-note-todo": [
    {
      id: "preview-blk-t1",
      noteId: "preview-note-todo",
      blockOrder: 0,
      blockType: "todo",
      isLocked: false,
      label: "Kontrol 1",
      content: "Fatura doğrulaması",
      isChecked: true,
    },
    {
      id: "preview-blk-t2",
      noteId: "preview-note-todo",
      blockOrder: 1,
      blockType: "todo",
      isLocked: false,
      label: "Kontrol 2",
      content: "Dekont arşivle",
      isChecked: false,
    },
  ],
};

let previewTotpCfgState: TotpConfig = { ...PREVIEW_TOTP_CONFIG };
let previewStickyState: StickySessionSnapshot = {
  active: false,
  noteId: null,
  noteTitle: null,
  sourceProcess: null,
  sourceHwnd: 0,
  pastedBlockIds: [],
  nextBlockId: null,
  totalBlocks: 0,
  remainingSecs: 0,
  allDoneGrace: false,
  openEverywhere: false,
  shouldAutoOpenForContext: false,
};

export async function storageUpdateFolder(
  id: string,
  name: string,
  opts?: { color?: string | null; clearColor?: boolean; icon?: string | null },
): Promise<boolean> {
  if (!isTauriRuntime()) return true;
  return invoke<boolean>("storage_update_folder", {
    id,
    name,
    color: opts?.color ?? null,
    clearColor: opts?.clearColor ?? null,
    icon: opts?.icon ?? null,
  });
}

export async function storageReorderFolders(orderedIds: string[]): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke<void>("storage_reorder_folders", { orderedIds });
}

export async function notesListAll(params?: {
  folderId?: string | null;
  category?: string | null;
  pinnedOnly?: boolean;
}): Promise<NoteSummaryRecord[]> {
  if (!isTauriRuntime()) {
    let out = [...PREVIEW_NOTES];
    if (params?.pinnedOnly) out = out.filter((n) => n.isPinned);
    if (params?.category) out = out.filter((n) => n.category === params.category);
    if (params?.folderId) out = out.filter((n) => n.folderId === params.folderId);
    return out;
  }
  return invoke<NoteSummaryRecord[]>("notes_list_all", {
    folderId: params?.folderId ?? null,
    category: params?.category ?? null,
    pinnedOnly: params?.pinnedOnly ?? false,
  });
}

export async function notesUpsert(
  input: UpsertNoteInput,
  profileId?: string | null,
): Promise<string> {
  if (!isTauriRuntime()) return input.id ?? "preview-note-new";
  return invoke<string>("notes_upsert", {
    input,
    profileId: profileId ?? input.profileId ?? null,
  });
}

export async function notesDelete(id: string): Promise<boolean> {
  if (!isTauriRuntime()) return true;
  return invoke<boolean>("notes_delete", { id });
}

export interface TrashedNoteRecord {
  id: string;
  title: string;
  preview: string;
  categoryName: string;
  deletedAt: number;
  daysLeft: number;
}

export async function notesTrash(id: string): Promise<boolean> {
  if (!isTauriRuntime()) return true;
  return invoke<boolean>("notes_trash", { id });
}

export async function notesRestoreTrashed(id: string): Promise<boolean> {
  if (!isTauriRuntime()) return true;
  return invoke<boolean>("notes_restore_trashed", { id });
}

export interface NoteBlockDraft {
  blockType: string;
  label: string | null;
  content: string;
  isLocked?: boolean;
  isChecked?: boolean | null;
}

export interface NoteVersionRecord {
  id: string;
  noteId: string;
  title: string;
  blocks: NoteBlockDraft[];
  createdAt: number;
}

export interface CustomTemplateRecord {
  id: string;
  name: string;
  icon: string;
  categoryHint: string;
  blocks: NoteBlockDraft[];
  createdAt: number;
  updatedAt: number;
}

let previewTemplatesStore: CustomTemplateRecord[] = [];
const previewVersionsStore = new Map<string, NoteVersionRecord[]>();

export async function notesListTrashed(): Promise<TrashedNoteRecord[]> {
  if (!isTauriRuntime()) return [];
  return invoke<TrashedNoteRecord[]>("notes_list_trashed");
}

export async function notesEmptyTrash(): Promise<number> {
  if (!isTauriRuntime()) return 0;
  return invoke<number>("notes_empty_trash");
}

export async function notesSaveVersion(noteId: string): Promise<string | null> {
  if (!isTauriRuntime()) {
    const id = `ver-${Date.now()}`;
    const prev = previewVersionsStore.get(noteId) ?? [];
    previewVersionsStore.set(noteId, [
      { id, noteId, title: "Önizleme Sürümü", blocks: [], createdAt: Date.now() },
      ...prev.slice(0, 9),
    ]);
    return id;
  }
  return invoke<string | null>("notes_save_version", { noteId });
}

export async function notesListVersions(noteId: string): Promise<NoteVersionRecord[]> {
  if (!isTauriRuntime()) {
    return previewVersionsStore.get(noteId) ?? [];
  }
  return invoke<NoteVersionRecord[]>("notes_list_versions", { noteId });
}

export async function notesRestoreVersion(noteId: string, versionId: string): Promise<boolean> {
  if (!isTauriRuntime()) return true;
  return invoke<boolean>("notes_restore_version", { noteId, versionId });
}

export async function templatesList(): Promise<CustomTemplateRecord[]> {
  if (!isTauriRuntime()) return [...previewTemplatesStore];
  return invoke<CustomTemplateRecord[]>("templates_list");
}

export async function templatesSave(params: {
  id?: string | null;
  name: string;
  icon?: string;
  categoryHint?: string;
  blocks: NoteBlockDraft[];
}): Promise<CustomTemplateRecord> {
  if (!isTauriRuntime()) {
    const now = Date.now();
    const rec: CustomTemplateRecord = {
      id: params.id || `tpl-${now}`,
      name: params.name,
      icon: params.icon || "file-text",
      categoryHint: params.categoryHint || "",
      blocks: params.blocks,
      createdAt: now,
      updatedAt: now,
    };
    previewTemplatesStore = [rec, ...previewTemplatesStore.filter((t) => t.id !== rec.id)];
    return rec;
  }
  return invoke<CustomTemplateRecord>("templates_save", {
    id: params.id ?? null,
    name: params.name,
    icon: params.icon ?? "file-text",
    categoryHint: params.categoryHint ?? "",
    blocks: params.blocks,
  });
}

export async function templatesDelete(id: string): Promise<boolean> {
  if (!isTauriRuntime()) {
    previewTemplatesStore = previewTemplatesStore.filter((t) => t.id !== id);
    return true;
  }
  return invoke<boolean>("templates_delete", { id });
}

export async function notesTogglePin(id: string, pinned: boolean): Promise<boolean> {
  if (!isTauriRuntime()) return true;
  return invoke<boolean>("notes_toggle_pin", { id, pinned });
}

export async function notesCreateFromTemplate(
  templateId: string,
  folderId?: string | null,
): Promise<string> {
  if (!isTauriRuntime()) return `preview-tpl-${templateId}`;
  return invoke<string>("notes_create_from_template", {
    templateId,
    folderId: folderId ?? null,
  });
}

export async function notesUpdateBlock(input: UpdateNoteBlockInput): Promise<boolean> {
  if (!isTauriRuntime()) return true;
  return invoke<boolean>("notes_update_block", { input });
}

export async function notesDeleteBlock(blockId: string): Promise<boolean> {
  if (!isTauriRuntime()) return true;
  return invoke<boolean>("notes_delete_block", { blockId });
}

export async function notesReorder(orderedIds: string[]): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("notes_reorder", { orderedIds });
}

export async function notesReorderBlocks(noteId: string, orderedIds: string[]): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("notes_reorder_blocks", { noteId, orderedIds });
}

export async function notesToggleBlockChecked(blockId: string, checked: boolean): Promise<boolean> {
  if (!isTauriRuntime()) return true;
  return invoke<boolean>("notes_toggle_block_checked", { blockId, checked });
}

export async function storageUnifiedSearch(
  query: string,
  limit?: number,
): Promise<UnifiedSearchResponse> {
  if (!isTauriRuntime()) {
    const q = query.trim().toLowerCase();
    return {
      clips: [],
      notes: q
        ? PREVIEW_NOTES.filter(
            (n) => n.title.toLowerCase().includes(q) || n.preview.toLowerCase().includes(q),
          )
        : PREVIEW_NOTES,
      totp: q
        ? PREVIEW_TOTP_RECORDS.filter(
            (t) => t.issuer.toLowerCase().includes(q) || t.accountName.toLowerCase().includes(q),
          )
        : PREVIEW_TOTP_RECORDS,
      parsedQuery: {
        freeText: query,
        contentTag: null,
        domainFilter: null,
        pinnedOnly: false,
        todoOnly: false,
        secretOnly: false,
        kindFilter: null,
      },
      elapsedUs: 120,
    };
  }
  return invoke<UnifiedSearchResponse>("storage_unified_search", {
    query,
    limit: limit ?? null,
  });
}

export async function totpListLive(): Promise<TotpLiveRecord[]> {
  if (!isTauriRuntime()) return PREVIEW_TOTP_RECORDS;
  return invoke<TotpLiveRecord[]>("totp_list_live");
}

export async function totpImportText(
  raw: string,
  fallbackIssuer?: string,
  fallbackAccount?: string,
): Promise<string[]> {
  if (!isTauriRuntime()) return ["preview-totp-imported"];
  return invoke<string[]>("totp_import_text", {
    raw,
    fallbackIssuer: fallbackIssuer ?? null,
    fallbackAccount: fallbackAccount ?? null,
  });
}

export async function totpImportFromClipboardQr(): Promise<string[]> {
  if (!isTauriRuntime()) return ["preview-totp-clipboard"];
  return invoke<string[]>("totp_import_from_clipboard_qr");
}

export async function totpImportFromImageBytes(bytes: Uint8Array | number[]): Promise<string[]> {
  if (!isTauriRuntime()) return ["preview-totp-image"];
  const raw = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  return invoke<string[]>("totp_import_from_image_bytes", raw);
}

export async function totpImportFromScreenSnip(): Promise<string[]> {
  if (!isTauriRuntime()) return ["preview-totp-screen"];
  return invoke<string[]>("totp_import_from_screen_snip");
}

export async function totpCopyCode(id: string): Promise<number> {
  if (!isTauriRuntime()) return previewTotpCfgState.autoWipeSecs;
  return invoke<number>("totp_copy_code", { id });
}

export async function totpDelete(id: string): Promise<boolean> {
  if (!isTauriRuntime()) return true;
  return invoke<boolean>("totp_delete", { id });
}

export async function totpPasteCode(id: string, suffix?: PasteSuffix): Promise<PasteOutcome> {
  if (!isTauriRuntime()) {
    return {
      success: true,
      method: "unicodeDirect",
      suffix: suffix ?? "none",
      charCount: 6,
      latencyUs: 60,
      restoreScheduled: true,
      secretWipeSecs: previewTotpCfgState.autoWipeSecs,
      snapshotTruncated: false,
      uipiManualCopy: false,
      targetProcess: null,
      message: "Önizleme modunda 2FA kodu yapıştırıldı (gizli imha aktif).",
    };
  }
  return invoke<PasteOutcome>("totp_paste_code", {
    id,
    suffix: suffix ?? null,
  });
}

export async function totpGetConfig(): Promise<TotpConfig> {
  if (!isTauriRuntime()) return previewTotpCfgState;
  return invoke<TotpConfig>("totp_get_config");
}

export async function totpUpdateConfig(config: TotpConfig): Promise<TotpConfig> {
  if (!isTauriRuntime()) {
    previewTotpCfgState = { ...config };
    return previewTotpCfgState;
  }
  return invoke<TotpConfig>("totp_update_config", { config });
}

export async function stickySessionGet(): Promise<StickySessionSnapshot> {
  if (!isTauriRuntime()) return previewStickyState;
  return invoke<StickySessionSnapshot>("sticky_session_get");
}

export async function stickySessionStart(
  noteId: string,
  pastedBlockId?: string,
): Promise<StickySessionSnapshot> {
  if (!isTauriRuntime()) {
    previewStickyState = {
      active: true,
      noteId,
      noteTitle: "Banka & IBAN Paketi",
      sourceProcess: "chrome.exe",
      sourceHwnd: 101,
      pastedBlockIds: pastedBlockId ? [pastedBlockId] : [],
      nextBlockId: "preview-blk-holder",
      totalBlocks: 2,
      remainingSecs: 180,
      allDoneGrace: false,
      openEverywhere: previewStickyState.openEverywhere,
      shouldAutoOpenForContext: true,
    };
    return previewStickyState;
  }
  return invoke<StickySessionSnapshot>("sticky_session_start", {
    noteId,
    pastedBlockId: pastedBlockId ?? null,
  });
}

export async function stickySessionFinish(): Promise<void> {
  if (!isTauriRuntime()) {
    previewStickyState = {
      ...previewStickyState,
      active: false,
      noteId: null,
      noteTitle: null,
      pastedBlockIds: [],
      nextBlockId: null,
      totalBlocks: 0,
      remainingSecs: 0,
    };
    return;
  }
  await invoke("sticky_session_finish");
}

export async function stickySessionSetOpenEverywhere(
  enabled: boolean,
): Promise<StickySessionSnapshot> {
  if (!isTauriRuntime()) {
    previewStickyState = { ...previewStickyState, openEverywhere: enabled };
    return previewStickyState;
  }
  return invoke<StickySessionSnapshot>("sticky_session_set_open_everywhere", { enabled });
}

export async function setWindowThemeChrome(dark: boolean): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("set_window_theme_chrome", { dark });
}

export async function setStudioCaptureShield(enabled: boolean): Promise<boolean> {
  if (!isTauriRuntime()) {
    previewSecurityState = {
      ...previewSecurityState,
      shieldEffectiveActive: enabled,
      config: {
        ...previewSecurityState.config,
        shieldMode: enabled ? "always" : "off",
      },
    };
    return true;
  }
  return invoke<boolean>("set_studio_capture_shield", { enabled });
}

// ---------- FAZ-09: Metin Dönüşümleri, İmla Parlatma, Metin Cerrahı & Dinamik Şablon ----------

export type TransformCategory = "clean" | "case" | "format" | "lines" | "encode" | "polish";

export interface TransformDescriptor {
  id: string;
  labelTr: string;
  shortLabel: string;
  category: TransformCategory;
  description: string;
}

export interface PipelinePreset {
  id: string;
  labelTr: string;
  stepIds: string[];
}

export interface QuickActionDescriptor {
  id: string;
  labelTr: string;
  requiresWritable: boolean;
}

export interface TransformOutput {
  transformId: string;
  text: string;
  changed: boolean;
  charDelta: number;
}

export interface TransformsConfig {
  quickActionsEnabled: boolean;
  allowCtrlCFallback: boolean;
  enableWindowsSpellCheck: boolean;
  spellLanguage: string;
  enableSmartSuggestions: boolean;
  autoRestoreClipboardOnRewrite: boolean;
}

export interface TransformsStateSnapshot {
  config: TransformsConfig;
  transformsAppliedCount: number;
  templatesResolvedCount: number;
  inPlaceRewritesCount: number;
  undoRestoresCount: number;
  quickCapturesCount: number;
  transforms: TransformDescriptor[];
  pipelines: PipelinePreset[];
  quickActions: QuickActionDescriptor[];
}

export interface PolishOutcome {
  text: string;
  protectedCount: number;
  changesMade: number;
  guardSkipped: boolean;
}

export interface SpellIssue {
  word: string;
  startChar: number;
  lengthChars: number;
  action: string;
  replacement: string | null;
  suggestions: string[];
}

export interface SpellCheckReport {
  available: boolean;
  language: string;
  message: string;
  issues: SpellIssue[];
}

export type WrapType =
  | "doubleQuote"
  | "singleQuote"
  | "parens"
  | "brackets"
  | "braces"
  | "inlineCode"
  | "codeBlock";

export interface SurgeonResult {
  text: string;
  cursorStart: number;
  cursorEnd: number;
  modeUsed: string;
}

export interface TemplateResolveOutcome {
  text: string;
  isSensitive: boolean;
  secretWipeSecsHint: number | null;
  unresolvedPrompts: string[];
  resolvedVarCount: number;
}

export type SelectionCaptureMethod = "uiaTextPattern" | "win32Edit" | "clipboardCtrlC" | "none";

export interface CapturedSelectionResult {
  text: string;
  sourceHwnd: number;
  processName: string | null;
  windowTitle: string | null;
  isReadonly: boolean;
  isTerminal: boolean;
  method: SelectionCaptureMethod;
  message: string;
}

export interface QuickActionsSessionSnapshot {
  active: boolean;
  text: string;
  charCount: number;
  sourceHwnd: number;
  processName: string | null;
  windowTitle: string | null;
  isReadonly: boolean;
  method: SelectionCaptureMethod;
  undoAvailable: boolean;
  undoRemainingSecs: number | null;
}

export const PREVIEW_TRANSFORMS_LIST: TransformDescriptor[] = [
  {
    id: "polish",
    labelTr: "İmla Parlat (TR)",
    shortLabel: "İmla Parlat",
    category: "polish",
    description: "Kod/URL'leri koruyarak boşluk, noktalama ve Türkçe cümle başlarını düzeltir.",
  },
  {
    id: "clean_whitespace",
    labelTr: "Görünmez & Boşluk Temizle",
    shortLabel: "Temizle",
    category: "clean",
    description: "Zero-width, NBSP ve fazla boşlukları temizler.",
  },
  {
    id: "pdf_join",
    labelTr: "PDF Satır Birleştir",
    shortLabel: "PDF Birleştir",
    category: "clean",
    description: "PDF kırık satırlarını ve tireli bölmeleri paragrafta birleştirir.",
  },
  {
    id: "plain_text",
    labelTr: "Saf Metin",
    shortLabel: "Saf Metin",
    category: "clean",
    description: "Biçim ve CR karakterlerini düz UTF-8 satırlara çevirir.",
  },
  {
    id: "redact_secrets",
    labelTr: "Gizli Bilgileri Sansürle",
    shortLabel: "Sansürle",
    category: "clean",
    description: "IBAN, TCKN, kart, telefon ve API anahtarlarını PrivacySanitizer ile maskeler.",
  },
  {
    id: "url_clean_tracking",
    labelTr: "URL Takip Temizle (30+)",
    shortLabel: "URL Temizle",
    category: "format",
    description: "utm_*, fbclid, gclid, srsltid, mc_eid, igshid vb. izleme parametrelerini siler.",
  },
  {
    id: "iban_grouped",
    labelTr: "IBAN 4'lü Grupla",
    shortLabel: "IBAN 4'lü",
    category: "format",
    description: "TR00 0000 ... 4'lü bloklu biçime çevirir.",
  },
  {
    id: "iban_compact",
    labelTr: "IBAN Bitişik",
    shortLabel: "IBAN Bitişik",
    category: "format",
    description: "Banka formları için boşluksuz tek blok IBAN üretir.",
  },
  {
    id: "phone_tr_spaced",
    labelTr: "TR Telefon (05XX)",
    shortLabel: "05XX Biçim",
    category: "format",
    description: "05XX XXX XX XX okunur biçimine çevirir.",
  },
  {
    id: "phone_tr_e164",
    labelTr: "TR Telefon (+90 E.164)",
    shortLabel: "+90 E.164",
    category: "format",
    description: "+905XXXXXXXXX uluslararası biçime çevirir.",
  },
  {
    id: "json_pretty",
    labelTr: "JSON Güzelleştir",
    shortLabel: "JSON Pretty",
    category: "format",
    description: "Geçerli JSON verisini 2 boşluklu girintiler.",
  },
  {
    id: "json_minify",
    labelTr: "JSON Tek Satır",
    shortLabel: "JSON Minify",
    category: "format",
    description: "JSON verisini boşluksuz tek satıra sıkıştırır.",
  },
  {
    id: "upper_tr",
    labelTr: "BÜYÜK HARF (TR)",
    shortLabel: "BÜYÜK",
    category: "case",
    description: "Türkçe i→İ, ı→I kurallarıyla tümünü büyütür.",
  },
  {
    id: "lower_tr",
    labelTr: "küçük harf (TR)",
    shortLabel: "küçük",
    category: "case",
    description: "Türkçe İ→i, I→ı kurallarıyla tümünü küçültür.",
  },
  {
    id: "title_tr",
    labelTr: "Başlık Düzeni (TR)",
    shortLabel: "Başlık",
    category: "case",
    description: "Her kelimenin ilk harfini Türkçe kurallarla büyütür.",
  },
  {
    id: "snake_case",
    labelTr: "snake_case",
    shortLabel: "snake_case",
    category: "case",
    description: "Kelimeleri alt çizgiyle birleştirir.",
  },
  {
    id: "camel_case",
    labelTr: "camelCase",
    shortLabel: "camelCase",
    category: "case",
    description: "Değişken adı biçimi (`örnekMetin`).",
  },
  {
    id: "kebab_case",
    labelTr: "kebab-case",
    shortLabel: "kebab-case",
    category: "case",
    description: "Kelimeleri tire ile birleştirir.",
  },
  {
    id: "constant_case",
    labelTr: "CONSTANT_CASE",
    shortLabel: "CONST",
    category: "case",
    description: "Sabit adı biçimi (`ORNEK_SABIT`).",
  },
  {
    id: "slug_tr",
    labelTr: "Türkçe URL Slug",
    shortLabel: "Slug",
    category: "case",
    description: "ş/ğ/ü/ö/ç/ı karakterlerini ASCII'ye dönüştürüp slug üretir.",
  },
  {
    id: "lines_dedup",
    labelTr: "Tekrarlayan Satırları Sil",
    shortLabel: "Satır Dedup",
    category: "lines",
    description: "Mükerrer satırları ilk geçtiği sırayı koruyarak eler.",
  },
  {
    id: "lines_sort_tr",
    labelTr: "Satırları Sırala (A-Z)",
    shortLabel: "Sırala",
    category: "lines",
    description: "Satırları Türkçe alfabetik sıralar.",
  },
  {
    id: "lines_remove_empty",
    labelTr: "Boş Satırları Sil",
    shortLabel: "Boş Sil",
    category: "lines",
    description: "Yalnız boşluk içeren satırları kaldırır.",
  },
  {
    id: "lines_number",
    labelTr: "Satırları Numaralandır",
    shortLabel: "1. 2. 3.",
    category: "lines",
    description: "Her satırın başına `1. ` numarası ekler.",
  },
  {
    id: "lines_join_csv",
    labelTr: "Virgülle Birleştir",
    shortLabel: "CSV Birleştir",
    category: "lines",
    description: "Satırları `, ` ayracıyla tek satıra toplar.",
  },
  {
    id: "url_encode",
    labelTr: "URL Encode",
    shortLabel: "URL Enc",
    category: "encode",
    description: "RFC 3986 uyumlu yüzde kodlama.",
  },
  {
    id: "url_decode",
    labelTr: "URL Decode",
    shortLabel: "URL Dec",
    category: "encode",
    description: "Yüzde kodlanmış metni UTF-8 olarak çözer.",
  },
  {
    id: "base64_encode",
    labelTr: "Base64 Kodla",
    shortLabel: "B64 Enc",
    category: "encode",
    description: "UTF-8 metni standart Base64 dizisine çevirir.",
  },
  {
    id: "base64_decode",
    labelTr: "Base64 Çöz",
    shortLabel: "B64 Dec",
    category: "encode",
    description: "Base64 dizisini UTF-8 metne çözer.",
  },
];

let previewTransformsCfg: TransformsConfig = {
  quickActionsEnabled: true,
  allowCtrlCFallback: true,
  enableWindowsSpellCheck: true,
  spellLanguage: "tr-TR",
  enableSmartSuggestions: true,
  autoRestoreClipboardOnRewrite: true,
};

let previewQuickSession: QuickActionsSessionSnapshot = {
  active: false,
  text: "",
  charCount: 0,
  sourceHwnd: 0,
  processName: null,
  windowTitle: null,
  isReadonly: false,
  method: "none",
  undoAvailable: false,
  undoRemainingSecs: null,
};

function asciiFoldTr(input: string): string {
  return input
    .replaceAll("ç", "c")
    .replaceAll("Ç", "C")
    .replaceAll("ğ", "g")
    .replaceAll("Ğ", "G")
    .replaceAll("ı", "i")
    .replaceAll("I", "I")
    .replaceAll("i", "i")
    .replaceAll("İ", "I")
    .replaceAll("ö", "o")
    .replaceAll("Ö", "O")
    .replaceAll("ş", "s")
    .replaceAll("Ş", "S")
    .replaceAll("ü", "u")
    .replaceAll("Ü", "U");
}

function splitPreviewIdentifierWords(input: string): string[] {
  const normalized = asciiFoldTr(input);
  const words: string[] = [];
  let cur = "";
  const chars = [...normalized];
  for (let i = 0; i < chars.length; i++) {
    const ch = chars[i] ?? "";
    if (/[\p{L}\p{N}]/u.test(ch)) {
      const prev = i > 0 ? (chars[i - 1] ?? "") : "";
      const next = i + 1 < chars.length ? (chars[i + 1] ?? "") : "";
      const isUpper = ch >= "A" && ch <= "Z";
      const prevLowerOrDigit = (prev >= "a" && prev <= "z") || (prev >= "0" && prev <= "9");
      const prevUpper = prev >= "A" && prev <= "Z";
      const nextLower = next >= "a" && next <= "z";
      if (cur && isUpper && (prevLowerOrDigit || (prevUpper && nextLower))) {
        words.push(cur);
        cur = "";
      }
      cur += ch.toLowerCase();
    } else if (cur) {
      words.push(cur);
      cur = "";
    }
  }
  if (cur) words.push(cur);
  return words;
}

function previewExtractTrPhone10(input: string): string | null {
  const digits = input.replace(/\D/g, "");
  let body = "";
  if (digits.length === 14 && digits.startsWith("0090")) body = digits.slice(4);
  else if (digits.length === 13 && digits.startsWith("090")) body = digits.slice(3);
  else if (digits.length === 12 && digits.startsWith("90")) body = digits.slice(2);
  else if (digits.length === 11 && digits.startsWith("0")) body = digits.slice(1);
  else if (digits.length === 10) body = digits;
  else return null;
  if (!/^[52348]\d{9}$/.test(body)) return null;
  return body;
}

function normalizePromptKey(raw: string): string {
  return raw
    .trim()
    .replace(/\u0130/g, "i")
    .toLocaleLowerCase(resolveActiveLocale())
    .replace(/\u0307/g, "");
}

function previewApplyTransform(transformId: string, text: string): TransformOutput {
  const locale = resolveActiveLocale();
  let next = text;
  if (transformId === "upper_tr") {
    next = text.toLocaleUpperCase("tr-TR");
  } else if (transformId === "lower_tr") {
    next = text.toLocaleLowerCase("tr-TR");
  } else if (transformId === "title_tr") {
    next = text
      .split(/(\s+)/)
      .map((tok) => {
        if (/^\s+$/.test(tok) || !tok) return tok;
        const [first, ...rest] = [...tok];
        return `${(first ?? "").toLocaleUpperCase("tr-TR")}${rest.join("").toLocaleLowerCase("tr-TR")}`;
      })
      .join("");
  } else if (transformId === "snake_case") {
    next = splitPreviewIdentifierWords(text).join("_");
  } else if (transformId === "kebab_case") {
    next = splitPreviewIdentifierWords(text).join("-");
  } else if (transformId === "constant_case") {
    next = splitPreviewIdentifierWords(text).join("_").toUpperCase();
  } else if (transformId === "camel_case") {
    const words = splitPreviewIdentifierWords(text);
    next = words
      .map((w, idx) => (idx === 0 ? w : `${w.slice(0, 1).toUpperCase()}${w.slice(1)}`))
      .join("");
  } else if (transformId === "slug_tr") {
    next = asciiFoldTr(text)
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+|-+$/g, "");
  } else if (transformId === "clean_whitespace") {
    next = text
      .replace(/[\u200B-\u200D\uFEFF]/g, "")
      .replace(/\u00A0/g, " ")
      .replace(/\r\n?/g, "\n")
      .split("\n")
      .map((l) => l.trim().replace(/[ \t]+/g, " "))
      .join("\n")
      .trim();
  } else if (transformId === "plain_text") {
    next = text.replace(/[\u200B-\u200D\uFEFF]/g, "").replace(/\r\n?/g, "\n");
  } else if (transformId === "pdf_join") {
    next = text
      .replace(/\r\n?/g, "\n")
      .replace(/-\n(?=\p{L})/gu, "")
      .replace(/\n(?!\n)/g, " ")
      .replace(/[ \t]{2,}/g, " ")
      .trim();
  } else if (transformId === "polish") {
    next = text
      .replace(/\r\n?/g, "\n")
      .replace(/[ \t]+([,.;:!?])/g, "$1")
      .replace(/[ \t]{2,}/g, " ")
      .replace(/\n{3,}/g, "\n\n")
      .trim();
    if (next.length > 0) {
      const [first, ...rest] = [...next];
      next = `${(first ?? "").toLocaleUpperCase(locale)}${rest.join("")}`;
    }
  } else if (transformId === "redact_secrets") {
    next = text
      .replace(/\bTR\d{2}(?:\s?\d{4}){5}\s?\d{2}\b/gi, "[IBAN-MASKED]")
      .replace(/\b(?:\d[ -]?){13,19}\b/g, "[CARD-MASKED]")
      .replace(/\b(?:\+?90|0)?5\d{2}[ -]?\d{3}[ -]?\d{2}[ -]?\d{2}\b/g, "[TEL-MASKED]");
  } else if (transformId === "url_clean_tracking") {
    next = text.replace(/https?:\/\/[^\s"'<>]+/gi, (rawUrl) => {
      try {
        const u = new URL(rawUrl);
        for (const k of [...u.searchParams.keys()]) {
          const kl = k.toLowerCase();
          if (
            kl.startsWith("utm_") ||
            kl.startsWith("pd_rd_") ||
            kl.startsWith("pf_rd_") ||
            [
              "fbclid",
              "gclid",
              "gbraid",
              "wbraid",
              "srsltid",
              "mc_eid",
              "mc_cid",
              "igshid",
              "ttclid",
              "twclid",
              "li_fat_id",
              "yclid",
              "msclkid",
              "_hsenc",
              "_hsmi",
              "_ga",
              "_gl",
              "epik",
              "irclickid",
              "fb_action_ids",
            ].includes(kl) ||
            ((kl === "si" || kl === "feature") &&
              /youtube\.com|youtu\.be|spotify\.com$/i.test(u.hostname))
          ) {
            u.searchParams.delete(k);
          }
        }
        return u.toString();
      } catch {
        return rawUrl;
      }
    });
  } else if (transformId === "iban_grouped") {
    const clean = text.replace(/\s+/g, "").toUpperCase();
    if (/^[A-Z]{2}\d{2}[A-Z0-9]{11,30}$/.test(clean)) {
      next = clean.match(/.{1,4}/g)?.join(" ") ?? clean;
    }
  } else if (transformId === "iban_compact") {
    const clean = text.replace(/\s+/g, "").toUpperCase();
    if (/^[A-Z]{2}\d{2}[A-Z0-9]{11,30}$/.test(clean)) {
      next = clean;
    }
  } else if (transformId === "phone_tr_spaced") {
    const p10 = previewExtractTrPhone10(text);
    if (p10) {
      next = `0${p10.slice(0, 3)} ${p10.slice(3, 6)} ${p10.slice(6, 8)} ${p10.slice(8, 10)}`;
    }
  } else if (transformId === "phone_tr_e164") {
    const p10 = previewExtractTrPhone10(text);
    if (p10) next = `+90${p10}`;
  } else if (transformId === "json_pretty") {
    try {
      next = JSON.stringify(JSON.parse(text), null, 2);
    } catch {
      next = text;
    }
  } else if (transformId === "json_minify") {
    try {
      next = JSON.stringify(JSON.parse(text));
    } catch {
      next = text;
    }
  } else if (transformId === "lines_dedup") {
    const seen = new Set<string>();
    next = text
      .replace(/\r\n?/g, "\n")
      .split("\n")
      .filter((l) => {
        if (seen.has(l)) return false;
        seen.add(l);
        return true;
      })
      .join("\n");
  } else if (transformId === "lines_sort_tr") {
    next = text
      .replace(/\r\n?/g, "\n")
      .split("\n")
      .sort((a, b) => a.localeCompare(b, "tr-TR", { numeric: true, sensitivity: "base" }))
      .join("\n");
  } else if (transformId === "lines_remove_empty") {
    next = text
      .replace(/\r\n?/g, "\n")
      .split("\n")
      .filter((l) => l.trim().length > 0)
      .join("\n");
  } else if (transformId === "lines_number") {
    next = text
      .replace(/\r\n?/g, "\n")
      .split("\n")
      .map((l, idx) => `${idx + 1}. ${l}`)
      .join("\n");
  } else if (transformId === "lines_join_csv") {
    next = text
      .replace(/\r\n?/g, "\n")
      .split("\n")
      .map((l) => l.trim())
      .filter(Boolean)
      .join(", ");
  } else if (transformId === "url_encode") {
    next = encodeURIComponent(text);
  } else if (transformId === "url_decode") {
    try {
      next = decodeURIComponent(text);
    } catch {
      next = text;
    }
  } else if (transformId === "base64_encode") {
    const bytes = new TextEncoder().encode(text);
    let bin = "";
    for (const b of bytes) bin += String.fromCharCode(b);
    next = btoa(bin);
  } else if (transformId === "base64_decode") {
    try {
      const bin = atob(text.replace(/-/g, "+").replace(/_/g, "/").trim());
      const bytes = Uint8Array.from(bin, (c) => c.charCodeAt(0));
      next = new TextDecoder().decode(bytes);
    } catch {
      next = text;
    }
  }
  return {
    transformId,
    text: next,
    changed: next !== text,
    charDelta: [...next].length - [...text].length,
  };
}

/** 0-gecikmeli popup kart popover'ı için yerel akıllı dönüşüm önerisi seçici (Rust ile uyumlu). */
export function suggestClientTransforms(text: string): TransformDescriptor[] {
  const trimmed = text.trim();
  if (!trimmed) return [];
  const ids: string[] = [];
  const compact = trimmed.replace(/\s+/g, "").toUpperCase();
  if (/^https?:\/\//i.test(trimmed)) {
    if (previewApplyTransform("url_clean_tracking", trimmed).text !== trimmed) {
      ids.push("url_clean_tracking");
    }
    ids.push("url_decode", "redact_secrets");
  } else if (/^TR\d{24}$/.test(compact)) {
    ids.push(trimmed.includes(" ") ? "iban_compact" : "iban_grouped", "redact_secrets");
  } else if (previewExtractTrPhone10(trimmed) !== null) {
    ids.push(trimmed.startsWith("+") ? "phone_tr_spaced" : "phone_tr_e164", "redact_secrets");
  } else if (trimmed.startsWith("{") || trimmed.startsWith("[")) {
    let validJson = false;
    try {
      JSON.parse(trimmed);
      validJson = true;
    } catch {
      validJson = false;
    }
    if (validJson) {
      ids.push(trimmed.includes("\n") ? "json_minify" : "json_pretty", "redact_secrets");
    }
  }
  if (ids.length === 0) {
    const lines = trimmed.split(/\r?\n/);
    if (lines.length >= 3) {
      const allShort = lines.every((l) => l.trim().length < 55);
      ids.push(
        ...(allShort
          ? ["lines_dedup", "lines_sort_tr", "lines_join_csv"]
          : ["pdf_join", "polish", "clean_whitespace"]),
      );
    } else {
      const redacted = previewApplyTransform("redact_secrets", trimmed).text;
      if (redacted !== trimmed) ids.push("redact_secrets");
      ids.push("polish", "clean_whitespace");
      if (trimmed.split(/\s+/).length <= 8) ids.push("title_tr");
    }
  }
  return ids
    .slice(0, 3)
    .map((id) => PREVIEW_TRANSFORMS_LIST.find((d) => d.id === id))
    .filter((d): d is TransformDescriptor => Boolean(d));
}

export function extractClientTemplatePrompts(text: string): string[] {
  const found: string[] = [];
  const seen = new Set<string>();
  const re = /\{\{\s*(?:girdi|gİrdİ|GİRDİ|input)\s*:\s*([^}]+?)\s*\}\}/gi;
  for (const m of text.matchAll(re)) {
    const field = m[1]?.trim();
    const key = field ? normalizePromptKey(field) : "";
    if (field && key && !seen.has(key)) {
      seen.add(key);
      found.push(field);
    }
  }
  return found;
}

export async function transformsGetState(): Promise<TransformsStateSnapshot> {
  if (!isTauriRuntime()) {
    return {
      config: previewTransformsCfg,
      transformsAppliedCount: 4,
      templatesResolvedCount: 2,
      inPlaceRewritesCount: 1,
      undoRestoresCount: 0,
      quickCapturesCount: 1,
      transforms: PREVIEW_TRANSFORMS_LIST,
      pipelines: [
        {
          id: "pdf_polish",
          labelTr: "PDF Birleştir → Temizle → İmla Parlat",
          stepIds: ["pdf_join", "clean_whitespace", "polish"],
        },
        {
          id: "clean_redact",
          labelTr: "Boşluk Temizle → Gizli Bilgileri Sansürle",
          stepIds: ["clean_whitespace", "redact_secrets"],
        },
        {
          id: "clean_slug",
          labelTr: "Temizle → Türkçe URL Slug",
          stepIds: ["clean_whitespace", "slug_tr"],
        },
      ],
      quickActions: [
        { id: "save_note", labelTr: "Nota Kaydet", requiresWritable: false },
        { id: "save_locked_note", labelTr: "Kilitli Satır Yap", requiresWritable: false },
        { id: "clean_copy", labelTr: "Temiz Kopyala", requiresWritable: false },
        { id: "polish_rewrite", labelTr: "İmla Parlat (Yerinde)", requiresWritable: true },
        { id: "redact_rewrite", labelTr: "Sansürle (Yerinde)", requiresWritable: true },
      ],
    };
  }
  return invoke<TransformsStateSnapshot>("transforms_get_state");
}

export async function transformsUpdateConfig(config: TransformsConfig): Promise<TransformsConfig> {
  if (!isTauriRuntime()) {
    previewTransformsCfg = { ...config };
    return previewTransformsCfg;
  }
  return invoke<TransformsConfig>("transforms_update_config", { config });
}

export async function transformsApply(transformId: string, text: string): Promise<TransformOutput> {
  if (!isTauriRuntime()) {
    return previewApplyTransform(transformId, text);
  }
  return invoke<TransformOutput>("transforms_apply", { transformId, text });
}

export async function transformsApplyPipeline(
  stepIds: string[],
  text: string,
): Promise<TransformOutput> {
  if (!isTauriRuntime()) {
    let cur = text;
    for (const step of stepIds) {
      cur = previewApplyTransform(step, cur).text;
    }
    return {
      transformId: stepIds.join("+"),
      text: cur,
      changed: cur !== text,
      charDelta: [...cur].length - [...text].length,
    };
  }
  return invoke<TransformOutput>("transforms_apply_pipeline", { stepIds, text });
}

export async function transformsSuggest(text: string): Promise<TransformDescriptor[]> {
  if (!isTauriRuntime()) {
    return suggestClientTransforms(text);
  }
  return invoke<TransformDescriptor[]>("transforms_suggest", { text });
}

export async function transformsPolishText(text: string): Promise<PolishOutcome> {
  if (!isTauriRuntime()) {
    const out = previewApplyTransform("polish", text);
    return {
      text: out.text,
      protectedCount: (text.match(/https?:\/\/|`[^`]+`/gi) ?? []).length,
      changesMade: out.changed ? 1 : 0,
      guardSkipped: false,
    };
  }
  return invoke<PolishOutcome>("transforms_polish_text", { text });
}

export async function transformsCheckSpelling(
  text: string,
  language?: string,
): Promise<SpellCheckReport> {
  if (!isTauriRuntime()) {
    return {
      available: false,
      language: language ?? "tr-TR",
      message: "Önizleme modunda Windows yazım denetimi yalnız masaüstünde çalışır.",
      issues: [],
    };
  }
  return invoke<SpellCheckReport>("transforms_check_spelling", {
    text,
    language: language ?? null,
  });
}

export async function transformsApplyWrap(
  text: string,
  selStartChar: number,
  selEndChar: number,
  wrapType: WrapType,
  utf16Offsets = true,
): Promise<SurgeonResult> {
  if (!isTauriRuntime()) {
    const pairMap: Record<WrapType, [string, string]> = {
      doubleQuote: ['"', '"'],
      singleQuote: ["'", "'"],
      parens: ["(", ")"],
      brackets: ["[", "]"],
      braces: ["{", "}"],
      inlineCode: ["`", "`"],
      codeBlock: ["```\n", "\n```"],
    };
    const [open, close] = pairMap[wrapType];
    const start = Math.max(0, Math.min(selStartChar, selEndChar, text.length));
    const end = Math.max(start, Math.min(Math.max(selStartChar, selEndChar), text.length));
    let wrapStart = start;
    let wrapEnd = end;
    let modeUsed = "selection";
    if (start === end) {
      let s = start;
      let e = start;
      while (s > 0 && /[\p{L}\p{N}_]/u.test(text[s - 1] ?? "")) s--;
      while (e < text.length && /[\p{L}\p{N}_]/u.test(text[e] ?? "")) e++;
      if (e > s) {
        wrapStart = s;
        wrapEnd = e;
        modeUsed = "word";
      } else {
        modeUsed = "emptyPair";
      }
    }
    const wrapped = `${text.slice(0, wrapStart)}${open}${text.slice(wrapStart, wrapEnd)}${close}${text.slice(wrapEnd)}`;
    return {
      text: wrapped,
      cursorStart: wrapStart + open.length,
      cursorEnd: wrapStart + open.length + (wrapEnd - wrapStart),
      modeUsed,
    };
  }
  return invoke<SurgeonResult>("transforms_apply_wrap", {
    text,
    selStartChar,
    selEndChar,
    wrapType,
    utf16Offsets,
  });
}

export async function transformsExtractTemplatePrompts(text: string): Promise<string[]> {
  if (!isTauriRuntime()) {
    return extractClientTemplatePrompts(text);
  }
  return invoke<string[]>("transforms_extract_template_prompts", { text });
}

export async function transformsPreviewTemplate(
  text: string,
  inputs?: Record<string, string>,
): Promise<TemplateResolveOutcome> {
  if (!isTauriRuntime()) {
    const locale = resolveActiveLocale();
    const lowerMap = new Map<string, string>();
    for (const [k, v] of Object.entries(inputs ?? {})) {
      lowerMap.set(normalizePromptKey(k), v);
    }
    let count = 0;
    let sensitive = false;
    const formatLocalDate = (d: Date, fmt: string) =>
      fmt
        .replace("YYYY", String(d.getFullYear()))
        .replace("MM", String(d.getMonth() + 1).padStart(2, "0"))
        .replace("DD", String(d.getDate()).padStart(2, "0"))
        .replace("HH", String(d.getHours()).padStart(2, "0"))
        .replace("mm", String(d.getMinutes()).padStart(2, "0"));
    const out = text.replace(/\{\{([^{}]+)\}\}/g, (full, rawInner: string) => {
      const inner = rawInner.trim();
      const low = inner.toLocaleLowerCase(locale);
      const now = new Date();
      if (low === "bugün" || low === "bugun" || low === "today" || low === "date") {
        count += 1;
        return now.toLocaleDateString(locale);
      }
      if (low === "yarın" || low === "yarin" || low === "tomorrow") {
        count += 1;
        return new Date(now.getTime() + 86_400_000).toLocaleDateString(locale);
      }
      if (low === "dün" || low === "dun" || low === "yesterday") {
        count += 1;
        return new Date(now.getTime() - 86_400_000).toLocaleDateString(locale);
      }
      if (low === "saat" || low === "time") {
        count += 1;
        return formatLocalDate(now, "HH:mm");
      }
      if (low === "gün" || low === "gun" || low === "day" || low === "weekday") {
        count += 1;
        return new Intl.DateTimeFormat(locale, { weekday: "long" }).format(now);
      }
      if (low === "ay" || low === "month") {
        count += 1;
        return String(now.getMonth() + 1).padStart(2, "0");
      }
      if (low === "yıl" || low === "yil" || low === "year") {
        count += 1;
        return String(now.getFullYear());
      }
      if (low.startsWith("tarih:") || low.startsWith("date:")) {
        const spec = inner.slice(inner.indexOf(":") + 1).trim();
        const m = /^(.*?)([+-]\d+)[gGdD]$/.exec(spec);
        const daysOff = m
          ? Math.max(-365_000, Math.min(365_000, Number.parseInt(m[2] ?? "0", 10)))
          : 0;
        const fmt = (m ? (m[1] ?? "") : spec).trim() || "DD.MM.YYYY";
        count += 1;
        return formatLocalDate(new Date(now.getTime() + daysOff * 86_400_000), fmt);
      }
      if (low === "uuid" || low === "uuid7") {
        count += 1;
        return typeof crypto !== "undefined" && typeof crypto.randomUUID === "function"
          ? crypto.randomUUID()
          : "01950000-0000-7000-8000-000000000000";
      }
      if (
        low === "rastgele_sifre" ||
        low.startsWith("rastgele_sifre:") ||
        low === "random_password" ||
        low.startsWith("random_password:")
      ) {
        const lenStr = low.includes(":") ? inner.slice(inner.indexOf(":") + 1).trim() : "16";
        const len = Math.max(8, Math.min(64, Number.parseInt(lenStr, 10) || 16));
        sensitive = true;
        count += 1;
        return `P@nom9#${"xK4!".repeat(16)}`.slice(0, len);
      }
      if (low === "pano" || low === "clipboard") {
        count += 1;
        return previewQuickSession.text || "[Preview Clipboard]";
      }
      if (low.startsWith("totp:")) {
        sensitive = true;
        count += 1;
        return `[2FA:${inner.slice(inner.indexOf(":") + 1).trim()}]`;
      }
      if (low.startsWith("girdi:") || low.startsWith("input:")) {
        const field = inner.slice(inner.indexOf(":") + 1).trim();
        const val = lowerMap.get(normalizePromptKey(field));
        if (val !== undefined && val !== "") {
          count += 1;
          return val;
        }
        return full;
      }
      return full;
    });
    return {
      text: out,
      isSensitive: sensitive,
      secretWipeSecsHint: sensitive ? 30 : null,
      unresolvedPrompts: extractClientTemplatePrompts(out),
      resolvedVarCount: count,
    };
  }
  return invoke<TemplateResolveOutcome>("transforms_preview_template", {
    text,
    inputs: inputs ?? null,
  });
}

export async function transformsCaptureSelectionNow(
  openQuickActions = false,
): Promise<CapturedSelectionResult> {
  if (!isTauriRuntime()) {
    previewQuickSession = {
      active: true,
      text: "merhaba panom ekibi , https://panom.tr?utm_source=test",
      charCount: 54,
      sourceHwnd: 101,
      processName: "notepad.exe",
      windowTitle: "Adsız - Not Defteri",
      isReadonly: false,
      method: "uiaTextPattern",
      undoAvailable: false,
      undoRemainingSecs: null,
    };
    return {
      text: previewQuickSession.text,
      sourceHwnd: 101,
      processName: "notepad.exe",
      windowTitle: "Adsız - Not Defteri",
      isReadonly: false,
      isTerminal: false,
      method: "uiaTextPattern",
      message: "Seçili metin önizleme modunda yakalandı.",
    };
  }
  return invoke<CapturedSelectionResult>("transforms_capture_selection_now", { openQuickActions });
}

export async function transformsGetQuickActionsSession(): Promise<QuickActionsSessionSnapshot> {
  if (!isTauriRuntime()) return previewQuickSession;
  return invoke<QuickActionsSessionSnapshot>("transforms_get_quick_actions_session");
}

export async function transformsCloseQuickActions(): Promise<void> {
  if (!isTauriRuntime()) {
    previewQuickSession = { ...previewQuickSession, active: false };
    return;
  }
  await invoke("transforms_close_quick_actions");
}

export async function transformsCopyClean(text: string, isSensitive = false): Promise<number> {
  if (!isTauriRuntime()) {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text).catch(() => {});
    }
    return [...text].length;
  }
  return invoke<number>("transforms_copy_clean", { text, isSensitive });
}

export async function transformsSaveQuickNote(
  content: string,
  title?: string,
  processName?: string | null,
): Promise<string> {
  if (!isTauriRuntime()) {
    return `note-preview-${content.length}`;
  }
  return invoke<string>("transforms_save_quick_note", {
    title: title ?? null,
    content,
    processName: processName ?? null,
  });
}

export async function transformsPasteTransformed(
  text: string,
  transformId: string,
  isSensitive: boolean,
  suffix?: PasteSuffix,
  useLiveClipboard = false,
): Promise<PasteOutcome> {
  if (!isTauriRuntime()) {
    const res = previewApplyTransform(transformId, text);
    return {
      success: true,
      method: "clipboardCtrlV",
      suffix: suffix ?? "none",
      charCount: [...res.text].length,
      latencyUs: 640,
      restoreScheduled: !isSensitive,
      secretWipeSecs: isSensitive ? 30 : null,
      snapshotTruncated: false,
      uipiManualCopy: false,
      targetProcess: "preview.exe",
      message: `Dönüştürülüp yapıştırıldı (${transformId})`,
    };
  }
  return invoke<PasteOutcome>("transforms_paste_transformed", {
    text,
    transformId,
    isSensitive,
    suffix: suffix ?? null,
    useLiveClipboard,
  });
}

export async function transformsRewriteInPlace(
  newText: string,
  saveUndo = true,
): Promise<PasteOutcome> {
  if (!isTauriRuntime()) {
    const canUndo =
      saveUndo && !previewQuickSession.isReadonly && previewQuickSession.text !== newText;
    previewQuickSession = {
      ...previewQuickSession,
      active: false,
      text: newText,
      charCount: [...newText].length,
      undoAvailable: canUndo,
      undoRemainingSecs: canUndo ? 10 : null,
    };
    return {
      success: true,
      method: previewQuickSession.isReadonly ? "clipboardOnlyUipi" : "clipboardCtrlV",
      suffix: "none",
      charCount: [...newText].length,
      latencyUs: 700,
      restoreScheduled: true,
      secretWipeSecs: null,
      snapshotTruncated: false,
      uipiManualCopy: false,
      targetProcess: previewQuickSession.processName ?? "notepad.exe",
      message: previewQuickSession.isReadonly
        ? "Hedef salt-okunur — dönüştürülen metin panoya kopyalandı."
        : "Seçili metin yerinde güncellendi (10 sn Geri Al etkin).",
    };
  }
  return invoke<PasteOutcome>("transforms_rewrite_in_place", { newText, saveUndo });
}

export async function transformsUndoInPlace(): Promise<PasteOutcome> {
  if (!isTauriRuntime()) {
    previewQuickSession = {
      ...previewQuickSession,
      undoAvailable: false,
      undoRemainingSecs: null,
    };
    return {
      success: true,
      method: "clipboardCtrlV",
      suffix: "none",
      charCount: previewQuickSession.charCount,
      latencyUs: 500,
      restoreScheduled: false,
      secretWipeSecs: null,
      snapshotTruncated: false,
      uipiManualCopy: false,
      targetProcess: previewQuickSession.processName ?? "notepad.exe",
      message: "Orijinal metin geri yüklendi.",
    };
  }
  return invoke<PasteOutcome>("transforms_undo_in_place");
}

// ---------------------------------------------------------------------------
// FAZ-10: TPM Hello, 3+1 Kasa Kilitleri, Ekran Kalkanı, Alt+B Blur & Panik Kilit
// ---------------------------------------------------------------------------

export type ShieldMode = "always" | "whenVaultOrSecret" | "autoMeeting" | "off";
export type HelloReauthPolicy = "always" | "per30Mins" | "session";

export interface SecurityConfig {
  shieldMode: ShieldMode;
  hideLockedCountsWhenLocked: boolean;
  startPopupBlurred: boolean;
  useSystemIdleLock: boolean;
  helloEnabled: boolean;
  helloReauthPolicy: HelloReauthPolicy;
  panicClearWinHistory: boolean;
  autoLockVaultOnMeeting?: boolean;
}

export interface HelloHardwareInfo {
  consentAvailable: boolean;
  consentStatus: string;
  keyCredSupported: boolean;
  tpmAvailable: boolean;
  backingMode: string;
}

export interface VaultProtectionCounts {
  lockedFolders: number;
  lockedNotes: number;
  lockedBlocks: number;
  lockedClips: number;
}

export interface SecurityStateSnapshot {
  config: SecurityConfig;
  privacyBlurActive: boolean;
  shieldEffectiveActive: boolean;
  shieldOsAppliedOk: boolean;
  monitorFallbackUsed: boolean;
  windowsBuild: number;
  activeMeetingApps: string[];
  systemIdleSecs: number;
  helloHardware: HelloHardwareInfo;
  helloConfiguredBacking: string | null;
  helloUiPolicyEnforced: boolean;
  hotkeyPrivacyBlurRegistered: boolean;
  hotkeyPanicLockRegistered: boolean;
  lastHelloVerifiedAgeSecs: number | null;
  protectionCounts: VaultProtectionCounts;
}

let previewSecurityState: SecurityStateSnapshot = {
  config: {
    shieldMode: "always",
    hideLockedCountsWhenLocked: true,
    startPopupBlurred: false,
    useSystemIdleLock: true,
    helloEnabled: false,
    helloReauthPolicy: "session",
    panicClearWinHistory: true,
  },
  privacyBlurActive: false,
  shieldEffectiveActive: true,
  shieldOsAppliedOk: true,
  monitorFallbackUsed: false,
  windowsBuild: 22631,
  activeMeetingApps: [],
  systemIdleSecs: 4,
  helloHardware: {
    consentAvailable: true,
    consentStatus: "Available",
    keyCredSupported: true,
    tpmAvailable: true,
    backingMode: "tpm_oaep",
  },
  helloConfiguredBacking: null,
  helloUiPolicyEnforced: false,
  hotkeyPrivacyBlurRegistered: true,
  hotkeyPanicLockRegistered: true,
  lastHelloVerifiedAgeSecs: null,
  protectionCounts: {
    lockedFolders: 1,
    lockedNotes: 2,
    lockedBlocks: 4,
    lockedClips: 1,
  },
};

let previewHasSensitiveVisible = false;

function computePreviewShieldEffective(mode: ShieldMode, hasSec: boolean): boolean {
  if (mode === "always") return true;
  if (mode === "whenVaultOrSecret") return previewStorageState.vaultUnlocked || hasSec;
  if (mode === "autoMeeting") return previewSecurityState.activeMeetingApps.length > 0;
  return false;
}

export async function securityGetState(
  hasSensitiveVisible?: boolean,
): Promise<SecurityStateSnapshot> {
  if (!isTauriRuntime()) {
    if (typeof hasSensitiveVisible === "boolean") {
      previewHasSensitiveVisible = hasSensitiveVisible;
    }
    const shieldEffectiveActive = computePreviewShieldEffective(
      previewSecurityState.config.shieldMode,
      previewHasSensitiveVisible,
    );
    return {
      ...previewSecurityState,
      shieldEffectiveActive,
      protectionCounts:
        previewSecurityState.config.hideLockedCountsWhenLocked && !previewStorageState.vaultUnlocked
          ? { lockedFolders: 0, lockedNotes: 0, lockedBlocks: 0, lockedClips: 0 }
          : previewSecurityState.protectionCounts,
    };
  }
  return invoke<SecurityStateSnapshot>("security_get_state", {
    hasSensitiveVisible: hasSensitiveVisible ?? null,
  });
}

export async function securityUpdateConfig(config: SecurityConfig): Promise<SecurityStateSnapshot> {
  if (!isTauriRuntime()) {
    previewSecurityState = {
      ...previewSecurityState,
      config: { ...config },
      shieldEffectiveActive: computePreviewShieldEffective(
        config.shieldMode,
        previewHasSensitiveVisible,
      ),
    };
    return { ...previewSecurityState };
  }
  return invoke<SecurityStateSnapshot>("security_update_config", { config });
}

export async function securityTogglePrivacyBlur(active?: boolean): Promise<boolean> {
  if (!isTauriRuntime()) {
    const next = active ?? !previewSecurityState.privacyBlurActive;
    previewSecurityState = { ...previewSecurityState, privacyBlurActive: next };
    return next;
  }
  return invoke<boolean>("security_toggle_privacy_blur", { active: active ?? null });
}

export async function securityEmergencyPanicLock(): Promise<SecurityStateSnapshot> {
  if (!isTauriRuntime()) {
    previewStorageState = {
      ...previewStorageState,
      vaultUnlocked: previewSyncTelemetry.remoteVaultUnlocked,
    };
    previewHasSensitiveVisible = false;
    previewSecurityState = {
      ...previewSecurityState,
      privacyBlurActive: true,
      shieldEffectiveActive: computePreviewShieldEffective(
        previewSecurityState.config.shieldMode,
        false,
      ),
      lastHelloVerifiedAgeSecs: null,
      protectionCounts: previewSecurityState.config.hideLockedCountsWhenLocked
        ? { lockedFolders: 0, lockedNotes: 0, lockedBlocks: 0, lockedClips: 0 }
        : previewSecurityState.protectionCounts,
    };
    return { ...previewSecurityState };
  }
  return invoke<SecurityStateSnapshot>("security_emergency_panic_lock");
}

export async function vaultEnableWindowsHello(preferTpm = true): Promise<SecurityStateSnapshot> {
  if (!isTauriRuntime()) {
    previewSecurityState = {
      ...previewSecurityState,
      config: { ...previewSecurityState.config, helloEnabled: true },
      helloConfiguredBacking: preferTpm ? "tpm_oaep" : "dpapi_consent",
      helloUiPolicyEnforced: preferTpm,
    };
    return { ...previewSecurityState };
  }
  return invoke<SecurityStateSnapshot>("vault_enable_windows_hello", { preferTpm });
}

export async function vaultDisableWindowsHello(): Promise<SecurityStateSnapshot> {
  if (!isTauriRuntime()) {
    previewSecurityState = {
      ...previewSecurityState,
      config: { ...previewSecurityState.config, helloEnabled: false },
      helloConfiguredBacking: null,
      helloUiPolicyEnforced: false,
    };
    return { ...previewSecurityState };
  }
  return invoke<SecurityStateSnapshot>("vault_disable_windows_hello");
}

export async function vaultUnlockWithHello(): Promise<SecurityStateSnapshot> {
  if (!isTauriRuntime()) {
    previewStorageState = {
      ...previewStorageState,
      vaultConfigured: true,
      vaultUnlocked: true,
    };
    previewSecurityState = {
      ...previewSecurityState,
      lastHelloVerifiedAgeSecs: 0,
    };
    return { ...previewSecurityState };
  }
  return invoke<SecurityStateSnapshot>("vault_unlock_with_hello");
}

export async function storageSetFolderLocked(folderId: string, locked: boolean): Promise<number> {
  if (!isTauriRuntime()) return 1;
  return invoke<number>("storage_set_folder_locked", { folderId, locked });
}

export async function storageSetNoteLocked(noteId: string, locked: boolean): Promise<number> {
  if (!isTauriRuntime()) return 1;
  return invoke<number>("storage_set_note_locked", { noteId, locked });
}

export async function notesSetAllBlocksLocked(noteId: string, locked: boolean): Promise<number> {
  if (!isTauriRuntime()) return 1;
  return invoke<number>("notes_set_all_blocks_locked", { noteId, locked });
}

export async function storageSetClipboardItemLocked(
  clipId: string,
  locked: boolean,
): Promise<boolean> {
  if (!isTauriRuntime()) return true;
  return invoke<boolean>("storage_set_clipboard_item_locked", { clipId, locked });
}

// ---------------------------------------------------------------------------
// FAZ-11: PasteQueue, AutomationStep, Tab-Zincir & Live Activity Kuyruk HUD
// ---------------------------------------------------------------------------

export type QueuePasteMode = "auto" | "clipboardCtrlV" | "uiaValue" | "typeUtf16";

export type QueueFlowAction =
  | { kind: "noTab" }
  | { kind: "tab"; count: number }
  | { kind: "shiftTab"; count: number }
  | { kind: "enter" }
  | { kind: "space" };

export type QueueStepStatus = "pending" | "pasted" | "skipped";

export interface QueueStepSummary {
  index: number;
  blockId: string | null;
  label: string;
  maskedPreview: string;
  isSensitive: boolean;
  status: QueueStepStatus;
  flowHint: string;
}

export interface PasteQueueSnapshot {
  active: boolean;
  paused: boolean;
  currentIndex: number;
  total: number;
  completedCount: number;
  canUndoLastStep: boolean;
  anySensitive: boolean;
  sourceNoteId: string | null;
  sourceTitle: string | null;
  domainHint: string | null;
  targetHwnd: number;
  targetProcess: string | null;
  lockTargetWindow?: boolean;
  statusMessage: string;
  steps: QueueStepSummary[];
}

export interface DomainFormFlowHint {
  domain: string;
  noteId: string;
  noteTitle: string;
  stepCount: number;
}

export interface TabChainOutcome {
  completedAll: boolean;
  stepsExecuted: number;
  totalSteps: number;
  abortedReason: string | null;
  pasteOutcome: PasteOutcome;
}

export interface QueueFlowOverride {
  blockId: string;
  flow: QueueFlowAction;
  selectAllFirst?: boolean;
  pasteMode?: QueuePasteMode;
}

function emptyPreviewQueueState(statusMessage = "Etkin kuyruk yok"): PasteQueueSnapshot {
  return {
    active: false,
    paused: false,
    currentIndex: 0,
    total: 0,
    completedCount: 0,
    canUndoLastStep: false,
    anySensitive: false,
    sourceNoteId: null,
    sourceTitle: null,
    domainHint: null,
    targetHwnd: 0,
    targetProcess: null,
    lockTargetWindow: false,
    statusMessage,
    steps: [],
  };
}

let previewQueueState: PasteQueueSnapshot = emptyPreviewQueueState();
let previewQueueUndoHistory: number[] = [];

function recomputePreviewQueueProgress(snap: PasteQueueSnapshot): PasteQueueSnapshot {
  const completedCount = snap.steps.filter((s) => s.status !== "pending").length;
  const remaining = snap.steps.every((s) => s.status !== "pending");
  if (remaining && snap.steps.length > 0) {
    previewQueueUndoHistory = [];
    return emptyPreviewQueueState(`Kuyruk tamamlandı (${completedCount}/${snap.total})`);
  }
  return {
    ...snap,
    completedCount,
    canUndoLastStep: previewQueueUndoHistory.length > 0,
  };
}

function previewFormatFlowHint(
  pasteMode: QueuePasteMode,
  selectAll: boolean,
  flow: QueueFlowAction,
  delayMs: number | null,
): string {
  const parts: string[] = [];
  if (pasteMode === "clipboardCtrlV") parts.push("Ctrl+V");
  else if (pasteMode === "uiaValue") parts.push("UIA");
  else if (pasteMode === "typeUtf16") parts.push("UTF-16");
  if (selectAll) parts.push("Ctrl+A");
  if (flow.kind === "noTab") parts.push("Bekle");
  else if (flow.kind === "tab") parts.push(flow.count === 1 ? "Tab" : `Tab×${flow.count}`);
  else if (flow.kind === "shiftTab") {
    parts.push(flow.count === 1 ? "Shift+Tab" : `Shift+Tab×${flow.count}`);
  } else if (flow.kind === "enter") parts.push("Enter");
  else if (flow.kind === "space") parts.push("Space");
  if (delayMs !== null) parts.push(`${delayMs}ms`);
  return parts.join(" · ");
}

function previewParseDirectives(raw: string, defaultFlow: QueueFlowAction) {
  const re =
    /\{\{\s*(tab(?::\d+)?|shift\+tab(?::\d+)?|enter|space|no_tab|notab|select_all|selectall|type_utf16|utf16|uia_value|uia|delay:\d+)\s*\}\}/gi;
  let pasteMode: QueuePasteMode = "auto";
  let selectAllFirst = false;
  let flow: QueueFlowAction = defaultFlow;
  let flowExplicit = false;
  let delayMs: number | null = null;
  const cleaned = raw
    .replace(re, (_m, tok: string) => {
      const low = tok.toLowerCase();
      if (low === "tab") {
        flow = { kind: "tab", count: 1 };
        flowExplicit = true;
      } else if (low.startsWith("tab:")) {
        flow = { kind: "tab", count: Math.max(1, Math.min(10, Number(low.slice(4)) || 1)) };
        flowExplicit = true;
      } else if (low === "shift+tab") {
        flow = { kind: "shiftTab", count: 1 };
        flowExplicit = true;
      } else if (low.startsWith("shift+tab:")) {
        flow = {
          kind: "shiftTab",
          count: Math.max(1, Math.min(10, Number(low.slice(10)) || 1)),
        };
        flowExplicit = true;
      } else if (low === "enter") {
        flow = { kind: "enter" };
        flowExplicit = true;
      } else if (low === "space") {
        flow = { kind: "space" };
        flowExplicit = true;
      } else if (low === "no_tab" || low === "notab") {
        flow = { kind: "noTab" };
        flowExplicit = true;
      } else if (low === "select_all" || low === "selectall") {
        selectAllFirst = true;
      } else if (low === "type_utf16" || low === "utf16") {
        pasteMode = "typeUtf16";
      } else if (low === "uia_value" || low === "uia") {
        pasteMode = "uiaValue";
      } else if (low.startsWith("delay:")) {
        delayMs = Math.max(20, Math.min(2000, Number(low.slice(6)) || 90));
      }
      return "";
    })
    .trim();
  return { cleaned, pasteMode, selectAllFirst, flow, flowExplicit, delayMs };
}

export async function queueGetState(): Promise<PasteQueueSnapshot> {
  if (!isTauriRuntime()) {
    return { ...previewQueueState, steps: [...previewQueueState.steps] };
  }
  return invoke<PasteQueueSnapshot>("queue_get_state");
}

export async function queueResizeHud(height: number): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("queue_resize_hud", { height });
}

export async function setQueueHudPromptFocus(enabled: boolean): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("set_queue_hud_prompt_focus", { enabled });
}

export async function queueGetDomainHint(): Promise<DomainFormFlowHint | null> {
  if (!isTauriRuntime()) {
    const bank = PREVIEW_NOTES.find((n) => n.id === "preview-note-bank");
    if (!bank) return null;
    return {
      domain: bank.targetDomains[0] ?? "garantibbva.com.tr",
      noteId: bank.id,
      noteTitle: bank.title,
      stepCount: bank.blockCount,
    };
  }
  return invoke<DomainFormFlowHint | null>("queue_get_domain_hint");
}

export async function queueStartFromNote(params: {
  noteId: string;
  templateInputs?: Record<string, string> | null;
  flowOverrides?: QueueFlowOverride[] | null;
}): Promise<PasteQueueSnapshot> {
  if (!isTauriRuntime()) {
    const note = PREVIEW_NOTES.find((n) => n.id === params.noteId);
    const rawBlocks = (PREVIEW_NOTE_BLOCKS[params.noteId] ?? []).filter(
      (b) => !(b.content.trim().length === 0 || (b.blockType === "todo" && b.isChecked === true)),
    );
    if (!note || rawBlocks.length === 0) {
      throw new Error("Kuyruğa alınacak not bloğu bulunamadı.");
    }
    const inputMapLower = new Map<string, string>();
    for (const [k, v] of Object.entries(params.templateInputs ?? {})) {
      inputMapLower.set(normalizePromptKey(k), v);
    }
    const overrideMap = new Map((params.flowOverrides ?? []).map((o) => [o.blockId, o]));
    const missingPrompts = new Set<string>();
    const steps: QueueStepSummary[] = [];
    for (const b of rawBlocks) {
      let resolved = b.content.replace(/\{\{\s*(?:girdi|GİRDİ|input):([^}]+)\}\}/gi, (_m, k) => {
        const key = String(k).trim();
        const found = inputMapLower.get(normalizePromptKey(key))?.trim();
        if (!found) {
          missingPrompts.add(key);
          return "";
        }
        return found;
      });
      const parsed = previewParseDirectives(resolved, { kind: "noTab" });
      resolved = parsed.cleaned;
      if (!resolved) continue;
      const ov = overrideMap.get(b.id);
      const isSens = note.isLocked || b.isLocked || b.blockType === "secret";
      const idx = steps.length;
      steps.push({
        index: idx,
        blockId: b.id,
        label: b.label || `Adım ${idx + 1}`,
        maskedPreview: isSens ? "•••••• (Gizli)" : resolved.slice(0, 48),
        isSensitive: isSens,
        status: "pending",
        flowHint: previewFormatFlowHint(
          ov?.pasteMode ?? parsed.pasteMode,
          ov?.selectAllFirst ?? parsed.selectAllFirst,
          ov?.flow ?? (parsed.flowExplicit ? parsed.flow : { kind: "noTab" }),
          parsed.delayMs,
        ),
      });
    }
    if (missingPrompts.size > 0) {
      throw new Error(`TEMPLATE_PROMPTS_REQUIRED:${Array.from(missingPrompts).join("|")}`);
    }
    if (steps.length === 0) {
      throw new Error("Kuyruk için geçerli yapıştırılabilir adım bulunamadı.");
    }
    previewQueueUndoHistory = [];
    previewQueueState = {
      active: true,
      paused: false,
      currentIndex: 0,
      total: steps.length,
      completedCount: 0,
      canUndoLastStep: false,
      anySensitive: steps.some((s) => s.isSensitive),
      sourceNoteId: note.id,
      sourceTitle: note.title,
      domainHint: note.targetDomains[0] ?? null,
      targetHwnd: 0,
      targetProcess: "msedge.exe",
      statusMessage: `Kuyruk hazır (${steps.length} adım)`,
      steps,
    };
    return { ...previewQueueState, steps: [...previewQueueState.steps] };
  }
  return invoke<PasteQueueSnapshot>("queue_start_from_note", {
    noteId: params.noteId,
    templateInputs: params.templateInputs ?? null,
    flowOverrides: params.flowOverrides ?? null,
  });
}

export async function queueStartFromClips(
  clipIds?: string[] | null,
  lastN?: number | null,
): Promise<PasteQueueSnapshot> {
  if (!isTauriRuntime()) {
    const count =
      clipIds && clipIds.length > 0
        ? Math.min(12, clipIds.length)
        : Math.max(2, Math.min(8, lastN ?? 3));
    const samples = [
      { label: "IBAN (FIFO #1)", text: "TR33 0006 1005 1978 6457 8413 26", sens: false },
      { label: "Alıcı (FIFO #2)", text: "Panom Yazılım A.Ş.", sens: false },
      { label: "Gizli Kod (FIFO #3)", text: "•••••• (Gizli)", sens: true },
    ];
    const steps: QueueStepSummary[] = Array.from({ length: count }, (_, index) => {
      const sample = samples[index % samples.length];
      return {
        index,
        blockId: clipIds?.[index] ?? `preview-fifo-${index + 1}`,
        label: clipIds?.[index] ? `Seçili #${index + 1}` : sample.label,
        maskedPreview: sample.text,
        isSensitive: sample.sens,
        status: "pending",
        flowHint: "Bekle",
      };
    });
    previewQueueUndoHistory = [];
    previewQueueState = {
      active: true,
      paused: false,
      currentIndex: 0,
      total: steps.length,
      completedCount: 0,
      canUndoLastStep: false,
      anySensitive: steps.some((s) => s.isSensitive),
      sourceNoteId: null,
      sourceTitle: `Pano Kuyruğu (${steps.length} öğe)`,
      domainHint: null,
      targetHwnd: 0,
      targetProcess: "msedge.exe",
      statusMessage: `FIFO Pano kuyruğu hazır (${steps.length} öğe)`,
      steps,
    };
    return { ...previewQueueState, steps: [...previewQueueState.steps] };
  }
  return invoke<PasteQueueSnapshot>("queue_start_from_clips", {
    clipIds: clipIds ?? null,
    lastN: lastN ?? null,
  });
}

export async function queuePasteNext(
  suffix?: PasteSuffix | null,
  stepSeparator?: QueueStepSeparator | null,
): Promise<PasteOutcome> {
  if (!isTauriRuntime()) {
    if (!previewQueueState.active || previewQueueState.steps.length === 0) {
      throw new Error("Etkin yapıştırma kuyruğu yok.");
    }
    const cur = previewQueueState.currentIndex;
    const step = previewQueueState.steps[cur];
    if (!step) {
      throw new Error("Kuyruk adımı bulunamadı.");
    }
    const nextSteps = previewQueueState.steps.map((s, i) =>
      i === cur ? { ...s, status: "pasted" as const } : s,
    );
    previewQueueUndoHistory.push(cur);
    const nextPending = nextSteps.findIndex((s, i) => i > cur && s.status === "pending");
    const fallbackPending = nextSteps.findIndex((s) => s.status === "pending");
    const nextIndex = nextPending >= 0 ? nextPending : fallbackPending >= 0 ? fallbackPending : cur;
    previewQueueState = recomputePreviewQueueProgress({
      ...previewQueueState,
      currentIndex: nextIndex,
      steps: nextSteps,
      statusMessage: `${step.label} yapıştırıldı (${cur + 1}/${previewQueueState.total})`,
    });
    return {
      success: true,
      method: "unicodeDirect",
      suffix: suffix ?? (stepSeparator === "enter" ? "enter" : "tab"),
      charCount: Math.max(4, step.maskedPreview.length),
      latencyUs: 85,
      restoreScheduled: true,
      secretWipeSecs: step.isSensitive ? 30 : null,
      snapshotTruncated: false,
      uipiManualCopy: false,
      targetProcess: previewQueueState.targetProcess,
      message: previewQueueState.statusMessage,
    };
  }
  return invoke<PasteOutcome>("queue_paste_next", {
    suffix: suffix ?? null,
    stepSeparator: stepSeparator ?? null,
  });
}

export async function queueStepPrev(undoCtrlZ?: boolean | null): Promise<PasteQueueSnapshot> {
  if (!isTauriRuntime()) {
    if (!previewQueueState.active && previewQueueUndoHistory.length === 0) {
      return { ...previewQueueState, steps: [...previewQueueState.steps] };
    }
    if (undoCtrlZ && previewQueueUndoHistory.length > 0) {
      const last = previewQueueUndoHistory.pop() ?? 0;
      const nextSteps = previewQueueState.steps.map((s, i) =>
        i === last ? { ...s, status: "pending" as const } : s,
      );
      previewQueueState = recomputePreviewQueueProgress({
        ...previewQueueState,
        active: true,
        currentIndex: last,
        steps: nextSteps,
        statusMessage: `Ctrl+Z geri alındı · Adım ${last + 1} yeniden bekliyor`,
      });
    } else {
      const target = Math.max(0, previewQueueState.currentIndex - 1);
      previewQueueState = {
        ...previewQueueState,
        currentIndex: target,
        statusMessage: `Önceki adıma dönüldü (${target + 1}/${previewQueueState.total})`,
      };
    }
    return { ...previewQueueState, steps: [...previewQueueState.steps] };
  }
  return invoke<PasteQueueSnapshot>("queue_step_prev", { undoCtrlZ: undoCtrlZ ?? null });
}

export async function queueStepSkip(): Promise<PasteQueueSnapshot> {
  if (!isTauriRuntime()) {
    if (!previewQueueState.active || previewQueueState.steps.length === 0) {
      return { ...previewQueueState, steps: [...previewQueueState.steps] };
    }
    const cur = previewQueueState.currentIndex;
    const nextSteps = previewQueueState.steps.map((s, i) =>
      i === cur ? { ...s, status: "skipped" as const } : s,
    );
    const nextPending = nextSteps.findIndex((s, i) => i > cur && s.status === "pending");
    const fallbackPending = nextSteps.findIndex((s) => s.status === "pending");
    const nextIndex = nextPending >= 0 ? nextPending : fallbackPending >= 0 ? fallbackPending : cur;
    previewQueueState = recomputePreviewQueueProgress({
      ...previewQueueState,
      currentIndex: nextIndex,
      steps: nextSteps,
      statusMessage: `Adım ${cur + 1} atlandı`,
    });
    return { ...previewQueueState, steps: [...previewQueueState.steps] };
  }
  return invoke<PasteQueueSnapshot>("queue_step_skip");
}

export async function queueJumpTo(index: number): Promise<PasteQueueSnapshot> {
  if (!isTauriRuntime()) {
    if (!previewQueueState.active || previewQueueState.steps.length === 0) {
      return { ...previewQueueState, steps: [...previewQueueState.steps] };
    }
    const clamped = Math.max(0, Math.min(previewQueueState.steps.length - 1, index));
    const nextSteps = previewQueueState.steps.map((s, i) =>
      i === clamped ? { ...s, status: "pending" as const } : s,
    );
    previewQueueState = recomputePreviewQueueProgress({
      ...previewQueueState,
      currentIndex: clamped,
      steps: nextSteps,
      statusMessage: `Adım ${clamped + 1} seçildi`,
    });
    return { ...previewQueueState, steps: [...previewQueueState.steps] };
  }
  return invoke<PasteQueueSnapshot>("queue_jump_to", { index });
}

export async function queueTogglePause(): Promise<PasteQueueSnapshot> {
  if (!isTauriRuntime()) {
    const paused = !previewQueueState.paused;
    previewQueueState = {
      ...previewQueueState,
      paused,
      statusMessage: paused ? "Kuyruk duraklatıldı" : "Kuyruk devam ediyor",
    };
    return { ...previewQueueState, steps: [...previewQueueState.steps] };
  }
  return invoke<PasteQueueSnapshot>("queue_toggle_pause");
}

export async function queueSetTargetLock(locked: boolean): Promise<PasteQueueSnapshot> {
  if (!isTauriRuntime()) {
    previewQueueState = {
      ...previewQueueState,
      lockTargetWindow: locked,
      statusMessage: locked ? "Hedef pencere kilitlendi" : "Hedef pencere kilidi açıldı",
    };
    return { ...previewQueueState, steps: [...previewQueueState.steps] };
  }
  return invoke<PasteQueueSnapshot>("queue_set_target_lock", { locked });
}

export async function queueCancel(): Promise<PasteQueueSnapshot> {
  if (!isTauriRuntime()) {
    previewQueueUndoHistory = [];
    previewQueueState = emptyPreviewQueueState("Kuyruk iptal edildi ve sıfırlandı");
    return { ...previewQueueState, steps: [] };
  }
  return invoke<PasteQueueSnapshot>("queue_cancel");
}

export type QueueStepSeparator = "tab" | "enter" | "none";

export async function queueRunTabChain(params: {
  noteId: string;
  templateInputs?: Record<string, string> | null;
  flowOverrides?: QueueFlowOverride[] | null;
  delayMs?: number | null;
  stepSeparator?: QueueStepSeparator | null;
}): Promise<TabChainOutcome> {
  if (!isTauriRuntime()) {
    const started = await queueStartFromNote({
      noteId: params.noteId,
      templateInputs: params.templateInputs,
      flowOverrides: params.flowOverrides,
    });
    previewQueueUndoHistory = [];
    previewQueueState = emptyPreviewQueueState(`${started.total} adım Tab zinciriyle tamamlandı`);
    return {
      completedAll: true,
      stepsExecuted: started.total,
      totalSteps: started.total,
      abortedReason: null,
      pasteOutcome: {
        success: true,
        method: "unicodeDirect",
        suffix: "tab",
        charCount: 32,
        latencyUs: 90,
        restoreScheduled: true,
        secretWipeSecs: started.anySensitive ? 30 : null,
        snapshotTruncated: false,
        uipiManualCopy: false,
        targetProcess: started.targetProcess,
        message: `Önizleme modunda ${started.total} adım Tab zinciriyle yapıştırıldı.`,
      },
    };
  }
  return invoke<TabChainOutcome>("queue_run_tab_chain", {
    noteId: params.noteId,
    templateInputs: params.templateInputs ?? null,
    flowOverrides: params.flowOverrides ?? null,
    delayMs: params.delayMs ?? null,
    stepSeparator: params.stepSeparator ?? null,
  });
}

export async function queueRunActiveTabChain(params: {
  delayMs?: number | null;
  stepSeparator?: QueueStepSeparator | null;
}): Promise<TabChainOutcome> {
  if (!isTauriRuntime()) {
    const total = previewQueueState.steps.length;
    previewQueueUndoHistory = [];
    previewQueueState = emptyPreviewQueueState(`${total} adım Tab zinciriyle tamamlandı`);
    return {
      completedAll: true,
      stepsExecuted: total,
      totalSteps: total,
      abortedReason: null,
      pasteOutcome: {
        success: true,
        method: "unicodeDirect",
        suffix: "tab",
        charCount: 32,
        latencyUs: 90,
        restoreScheduled: true,
        secretWipeSecs: null,
        snapshotTruncated: false,
        uipiManualCopy: false,
        targetProcess: previewQueueState.targetProcess,
        message: `Önizleme modunda ${total} adım Tab zinciriyle yapıştırıldı.`,
      },
    };
  }
  return invoke<TabChainOutcome>("queue_run_active_tab_chain", {
    delayMs: params.delayMs ?? null,
    stepSeparator: params.stepSeparator ?? null,
  });
}

// ============================================================================
// FAZ-12 Inline Snippet Expander IPC & Preview Mocks
// ============================================================================

export type SnippetTriggerMode = "boundary" | "instant";
export type SnippetPasteMode = "auto" | "clipboard" | "utf16" | "uiaValue";
export type SnippetDeleteMode = "auto" | "backspace" | "shiftLeft";

export interface SnippetRecord {
  id: string;
  trigger: string;
  title: string;
  expansion: string;
  expansionPreview: string;
  category: string;
  triggerMode: SnippetTriggerMode;
  pasteMode: SnippetPasteMode;
  deleteMode: SnippetDeleteMode;
  targetDomains: string[];
  targetApps: string[];
  profileId: string | null;
  isLocked: boolean;
  needsUnlock: boolean;
  isEnabled: boolean;
  useCount: number;
  updatedAt: number;
  hasCursorMarker: boolean;
  hasSecretTemplate: boolean;
}

export interface UpsertSnippetInput {
  id?: string | null;
  trigger: string;
  title: string;
  expansion: string;
  category?: string;
  triggerMode?: SnippetTriggerMode;
  pasteMode?: SnippetPasteMode;
  deleteMode?: SnippetDeleteMode;
  targetDomains?: string[];
  targetApps?: string[];
  profileId?: string | null;
  isLocked?: boolean;
  isEnabled?: boolean;
}

export interface SnippetsConfig {
  enabled: boolean;
  autoUndoOnBackspace: boolean;
  preferShiftLeftInBrowsers: boolean;
}

export interface SnippetEngineTelemetry {
  enabled: boolean;
  hookActive: boolean;
  activeSnippetCount: number;
  expansionCount: number;
  autoUndoCount: number;
  suppressedPasswordCount: number;
  suppressedImeCount: number;
  suppressedBlacklistCount: number;
  lastLatencyUs: number;
  config: SnippetsConfig;
}

export interface SnippetMatchCandidateSummary {
  id: string;
  trigger: string;
  title: string;
  preview: string;
  category: string;
  isLocked: boolean;
  pasteMode: SnippetPasteMode;
  deleteMode: SnippetDeleteMode;
  hasPrompt: boolean;
  hasCursorMarker: boolean;
}

export interface SnippetPickerSession {
  active: boolean;
  trigger: string;
  deleteChars: number;
  trailingSpace: boolean;
  trailingChar?: string | null;
  targetHwnd: number;
  targetProcess: string | null;
  targetDomain: string | null;
  candidates: SnippetMatchCandidateSummary[];
  promptFields: string[];
  promptSnippetId: string | null;
}

export interface SnippetSandboxTestOutcome {
  matched: boolean;
  trigger: string | null;
  ambiguousCount: number;
  outputText: string;
  cursorPos: number | null;
  isSensitive: boolean;
  unresolvedPrompts: string[];
  deleteChars: number;
  elapsedUs: number;
}

let previewSnippetsConfig: SnippetsConfig = {
  enabled: true,
  autoUndoOnBackspace: true,
  preferShiftLeftInBrowsers: true,
};

const previewSnippets: SnippetRecord[] = [
  {
    id: "preview-snip-sig",
    trigger: ";imza",
    title: "Hızlı İmza ({{imleç}})",
    expansion: "Merhaba,\n\n{{imleç}}\n\nİyi çalışmalar dilerim.\n({{bugün}})",
    expansionPreview: "Merhaba, | İyi çalışmalar dilerim. ({{bugün}})",
    category: "general",
    triggerMode: "boundary",
    pasteMode: "auto",
    deleteMode: "auto",
    targetDomains: [],
    targetApps: [],
    profileId: null,
    isLocked: false,
    needsUnlock: false,
    isEnabled: true,
    useCount: 4,
    updatedAt: 1_760_000_000_000,
    hasCursorMarker: true,
    hasSecretTemplate: false,
  },
  {
    id: "preview-snip-iban",
    trigger: ";iban",
    title: "Örnek IBAN",
    expansion: "TR33 0006 1005 1978 6457 8413 26",
    expansionPreview: "TR33 0006 1005 1978 6457 8413 26",
    category: "bank",
    triggerMode: "boundary",
    pasteMode: "utf16",
    deleteMode: "shiftLeft",
    targetDomains: ["garantibbva.com.tr"],
    targetApps: [],
    profileId: null,
    isLocked: false,
    needsUnlock: false,
    isEnabled: true,
    useCount: 7,
    updatedAt: 1_760_000_001_000,
    hasCursorMarker: false,
    hasSecretTemplate: false,
  },
  {
    id: "preview-snip-secret",
    trigger: ";kart",
    title: "Gizli Şablon",
    expansion: "PIN: 4411",
    expansionPreview: "•••••• (Gizli şablon)",
    category: "secret",
    triggerMode: "instant",
    pasteMode: "utf16",
    deleteMode: "backspace",
    targetDomains: [],
    targetApps: [],
    profileId: null,
    isLocked: true,
    needsUnlock: false,
    isEnabled: true,
    useCount: 2,
    updatedAt: 1_760_000_002_000,
    hasCursorMarker: false,
    hasSecretTemplate: true,
  },
];

let previewPickerSession: SnippetPickerSession = {
  active: true,
  trigger: ";iban",
  deleteChars: 6,
  trailingSpace: true,
  trailingChar: " ",
  targetHwnd: 0,
  targetProcess: "msedge.exe",
  targetDomain: "garantibbva.com.tr",
  candidates: previewSnippets.slice(0, 2).map((s) => ({
    id: s.id,
    trigger: s.trigger,
    title: s.title,
    preview: s.expansionPreview,
    category: s.category,
    isLocked: s.isLocked,
    pasteMode: s.pasteMode,
    deleteMode: s.deleteMode,
    hasPrompt: false,
    hasCursorMarker: s.hasCursorMarker,
  })),
  promptFields: [],
  promptSnippetId: null,
};

export async function snippetsList(): Promise<SnippetRecord[]> {
  if (!isTauriRuntime()) {
    return previewSnippets.map((s) => ({ ...s }));
  }
  return invoke<SnippetRecord[]>("snippets_list");
}

function hasSecretSnippetTag(text: string): boolean {
  const low = text.toLowerCase();
  return (
    low.includes("{{totp:") || low.includes("{{rastgele_sifre:") || low.includes("{{random_pass:")
  );
}

function hasCursorSnippetTag(text: string): boolean {
  const low = text.toLowerCase();
  return low.includes("{{imleç}}") || low.includes("{{imlec}}") || low.includes("{{cursor}}");
}

function stripFirstCursorMarker(text: string): { before: string; after: string } | null {
  let pos = 0;
  while (pos < text.length) {
    const open = text.indexOf("{{", pos);
    if (open < 0) break;
    const close = text.indexOf("}}", open + 2);
    if (close < 0) break;
    const tag = text
      .slice(open + 2, close)
      .trim()
      .toLowerCase();
    if (tag === "imleç" || tag === "imlec" || tag === "cursor") {
      return {
        before: text.slice(0, open),
        after: text.slice(close + 2),
      };
    }
    pos = close + 2;
  }
  return null;
}

export async function snippetsUpsert(input: UpsertSnippetInput): Promise<string> {
  if (!isTauriRuntime()) {
    const cleanTrig = input.trigger.trim();
    const trigChars = [...cleanTrig].length;
    if (trigChars < 2 || trigChars > 24 || /\s/.test(cleanTrig)) {
      throw new Error("Kısaltma tetikleyicisi 2–24 karakter olmalı ve boşluk içermemelidir.");
    }
    if (!input.expansion.trim()) {
      throw new Error("Genişletme metni boş olamaz.");
    }
    const id = input.id?.trim() || `preview-snip-${Date.now()}`;
    const hasCursor = hasCursorSnippetTag(input.expansion);
    const hasSecret = Boolean(input.isLocked) || hasSecretSnippetTag(input.expansion);
    const rec: SnippetRecord = {
      id,
      trigger: cleanTrig,
      title: input.title.trim() || cleanTrig,
      expansion: input.expansion,
      expansionPreview: hasSecret
        ? "•••••• (Gizli şablon)"
        : input.expansion
            .replaceAll("{{imleç}}", "|")
            .replaceAll("{{imlec}}", "|")
            .replaceAll("{{cursor}}", "|")
            .slice(0, 64),
      category: input.category ?? "general",
      triggerMode: input.triggerMode ?? "boundary",
      pasteMode: input.pasteMode ?? "auto",
      deleteMode: input.deleteMode ?? "auto",
      targetDomains: (input.targetDomains ?? []).map((d) => d.trim().toLowerCase()).filter(Boolean),
      targetApps: (input.targetApps ?? []).map((a) => a.trim().toLowerCase()).filter(Boolean),
      profileId: input.profileId ?? null,
      isLocked: Boolean(input.isLocked),
      needsUnlock: false,
      isEnabled: input.isEnabled ?? true,
      useCount: 0,
      updatedAt: Date.now(),
      hasCursorMarker: hasCursor,
      hasSecretTemplate: hasSecret,
    };
    const idx = previewSnippets.findIndex((s) => s.id === id);
    if (idx >= 0) previewSnippets[idx] = rec;
    else previewSnippets.unshift(rec);
    return id;
  }
  return invoke<string>("snippets_upsert", { input });
}

export async function snippetsSetEnabled(id: string, enabled: boolean): Promise<void> {
  if (!isTauriRuntime()) {
    const item = previewSnippets.find((s) => s.id === id);
    if (item) item.isEnabled = enabled;
    return;
  }
  await invoke("snippets_set_enabled", { id, enabled });
}

export async function snippetsSetLocked(id: string, locked: boolean): Promise<void> {
  if (!isTauriRuntime()) {
    const item = previewSnippets.find((s) => s.id === id);
    if (item) {
      item.isLocked = locked;
      item.hasSecretTemplate = locked;
    }
    return;
  }
  await invoke("snippets_set_locked", { id, locked });
}

export async function snippetsDelete(id: string): Promise<void> {
  if (!isTauriRuntime()) {
    const idx = previewSnippets.findIndex((s) => s.id === id);
    if (idx >= 0) previewSnippets.splice(idx, 1);
    return;
  }
  await invoke("snippets_delete", { id });
}

export async function snippetsSeedDefaults(): Promise<number> {
  if (!isTauriRuntime()) return 0;
  return invoke<number>("snippets_seed_defaults");
}

export async function snippetsExportJson(includeLocked = false): Promise<string> {
  if (!isTauriRuntime()) {
    const exported: UpsertSnippetInput[] = previewSnippets
      .filter((s) => !s.isLocked || (includeLocked && !s.needsUnlock))
      .map((s) => ({
        id: null,
        trigger: s.trigger,
        title: s.title,
        expansion: s.expansion,
        category: s.category,
        triggerMode: s.triggerMode,
        pasteMode: s.pasteMode,
        deleteMode: s.deleteMode,
        targetDomains: s.targetDomains,
        targetApps: s.targetApps,
        profileId: s.profileId,
        isLocked: s.isLocked,
        isEnabled: s.isEnabled,
      }));
    return JSON.stringify(exported, null, 2);
  }
  return invoke<string>("snippets_export_json", { includeLocked });
}

export async function snippetsImportJson(rawJson: string): Promise<number> {
  if (!isTauriRuntime()) {
    if (rawJson.length > 2 * 1024 * 1024) {
      throw new Error("Kısaltma JSON paketi 2 MB sınırını aşamaz.");
    }
    const parsed: unknown = JSON.parse(rawJson);
    if (!Array.isArray(parsed)) {
      throw new Error("Geçersiz kısaltma JSON dizisi.");
    }
    if (parsed.length > 250) {
      throw new Error("Tek seferde en fazla 250 kısaltma içe aktarılabilir.");
    }
    let cnt = 0;
    for (const raw of parsed) {
      if (!raw || typeof raw !== "object") {
        throw new Error("Geçersiz kısaltma JSON öğesi.");
      }
      const item = raw as UpsertSnippetInput;
      if (typeof item.trigger !== "string" || typeof item.expansion !== "string") {
        throw new Error("Her kısaltmada trigger ve expansion alanları zorunludur.");
      }
      await snippetsUpsert({ ...item, id: null });
      cnt += 1;
    }
    return cnt;
  }
  return invoke<number>("snippets_import_json", { rawJson });
}

export async function snippetsGetState(): Promise<SnippetEngineTelemetry> {
  if (!isTauriRuntime()) {
    return {
      enabled: previewSnippetsConfig.enabled,
      hookActive: false,
      activeSnippetCount: previewSnippets.filter((s) => s.isEnabled).length,
      expansionCount: 11,
      autoUndoCount: 1,
      suppressedPasswordCount: 2,
      suppressedImeCount: 0,
      suppressedBlacklistCount: 0,
      lastLatencyUs: 14,
      config: { ...previewSnippetsConfig },
    };
  }
  return invoke<SnippetEngineTelemetry>("snippets_get_state");
}

export async function snippetsUpdateConfig(
  config: SnippetsConfig,
): Promise<SnippetEngineTelemetry> {
  if (!isTauriRuntime()) {
    previewSnippetsConfig = { ...config };
    return snippetsGetState();
  }
  return invoke<SnippetEngineTelemetry>("snippets_update_config", { config });
}

export async function snippetsSandboxTest(params: {
  typedText: string;
  domain?: string | null;
  processName?: string | null;
  inputs?: Record<string, string> | null;
}): Promise<SnippetSandboxTestOutcome> {
  if (!isTauriRuntime()) {
    const text = params.typedText;
    const normDom = params.domain?.trim().toLowerCase() || null;
    const normProc = params.processName?.trim().toLowerCase() || null;
    const matches = previewSnippets.filter((s) => {
      if (!s.isEnabled) return false;
      if (s.isLocked && !previewStorageState.vaultUnlocked) return false;
      if (s.targetDomains.length > 0) {
        if (!normDom || !s.targetDomains.some((d) => normDom === d || normDom.endsWith(`.${d}`))) {
          return false;
        }
      }
      if (s.targetApps.length > 0) {
        if (!normProc || !s.targetApps.includes(normProc)) {
          return false;
        }
      }
      const trg = s.trigger.toLowerCase();
      return s.triggerMode === "boundary"
        ? text.toLowerCase().endsWith(`${trg} `)
        : text.toLowerCase().endsWith(trg);
    });
    if (matches.length === 0) {
      return {
        matched: false,
        trigger: null,
        ambiguousCount: 0,
        outputText: text,
        cursorPos: null,
        isSensitive: false,
        unresolvedPrompts: [],
        deleteChars: 0,
        elapsedUs: 12,
      };
    }
    const scored = matches
      .map((s) => ({
        s,
        score: (s.targetDomains.length > 0 ? 100 : 0) + (s.targetApps.length > 0 ? 60 : 0),
      }))
      .sort((a, b) => b.score - a.score || b.s.useCount - a.s.useCount);
    const topScore = scored[0].score;
    const topGroup = scored.filter((x) => x.score === topScore).map((x) => x.s);
    const hit = topGroup[0];
    const delLen = [...hit.trigger].length + (hit.triggerMode === "boundary" ? 1 : 0);
    const textChars = [...text];
    const prefix = textChars.slice(0, Math.max(0, textChars.length - delLen)).join("");
    const unresolved = extractClientTemplatePrompts(hit.expansion).filter(
      (f) => !params.inputs?.[f],
    );
    let expanded = hit.expansion.replaceAll("{{bugün}}", "10.12.2026");
    if (params.inputs) {
      for (const [k, v] of Object.entries(params.inputs)) {
        expanded = expanded.replaceAll(`{{girdi:${k}}}`, v);
      }
    }
    const isSensitive = topGroup.some((c) => c.isLocked) || hasSecretSnippetTag(hit.expansion);
    const splitCursor = stripFirstCursorMarker(expanded);
    let cleanExp = splitCursor ? `${splitCursor.before}${splitCursor.after}` : expanded;
    if (hit.triggerMode === "boundary" && !cleanExp.endsWith(" ") && !cleanExp.endsWith("\n")) {
      cleanExp += " ";
    }
    const out = isSensitive ? `${prefix}•••••• (Gizli şablon)` : `${prefix}${cleanExp}`;
    const cursorPos = isSensitive
      ? null
      : splitCursor
        ? [...prefix].length + [...splitCursor.before].length
        : null;
    return {
      matched: true,
      trigger: hit.trigger,
      ambiguousCount: topGroup.length,
      outputText: out,
      cursorPos,
      isSensitive,
      unresolvedPrompts: unresolved,
      deleteChars: delLen,
      elapsedUs: 18,
    };
  }
  return invoke<SnippetSandboxTestOutcome>("snippets_sandbox_test", {
    typedText: params.typedText,
    domain: params.domain ?? null,
    processName: params.processName ?? null,
    inputs: params.inputs ?? null,
  });
}

export async function snippetsPickerResize(logicalHeight: number): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("snippets_picker_resize", { logicalHeight });
}

export async function snippetsPickerSetPromptFocus(enabled: boolean): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("snippets_picker_set_prompt_focus", { enabled });
}

export async function snippetsPickerGetSession(): Promise<SnippetPickerSession> {
  if (!isTauriRuntime()) return { ...previewPickerSession };
  return invoke<SnippetPickerSession>("snippets_picker_get_session");
}

export async function snippetsPickerCommit(
  snippetId: string,
  inputs?: Record<string, string> | null,
): Promise<SnippetPickerSession | null> {
  if (!isTauriRuntime()) {
    previewPickerSession = { ...previewPickerSession, active: false };
    return null;
  }
  return invoke<SnippetPickerSession | null>("snippets_picker_commit", {
    snippetId,
    inputs: inputs ?? null,
  });
}

export async function snippetsPickerCancel(): Promise<void> {
  if (!isTauriRuntime()) {
    previewPickerSession = { ...previewPickerSession, active: false };
    return;
  }
  await invoke("snippets_picker_cancel");
}

// ---------- FAZ-13: Android Panom E2EE Kopru Senkronizasyonu ----------

export type SyncTransportKind = "lanPortal" | "lanMesh" | "cloudflareWs";
export type TransportStatus =
  | "disconnected"
  | "connecting"
  | "connectedLan"
  | "connectedCloud"
  | "reconnecting"
  | "error";

export interface SyncConfig {
  enabled: boolean;
  autoSyncClipboard: boolean;
  autoWriteIncomingClipboard: boolean;
  preferLanOverCloud: boolean;
  autoReconnect: boolean;
  deviceName: string;
}

export interface RemoteClipboardPreview {
  textPreview: string;
  fullTextLen: number;
  isSensitive: boolean;
  isVault: boolean;
  sourceApp: string;
  fromPeer: string;
  timestampMs: number;
  noteId: number | null;
}

export interface SyncTelemetrySnapshot {
  enabled: boolean;
  status: TransportStatus;
  activePeerId: string | null;
  activePeerName: string | null;
  activeTransport: SyncTransportKind | null;
  hostsOnline: number;
  remoteVaultUnlocked: boolean;
  lastError: string | null;
  pendingOplogCount: number;
  receivedClipboardCount: number;
  sentClipboardCount: number;
  lastSyncAtMs: number | null;
  latestHandoff: RemoteClipboardPreview | null;
  config: SyncConfig;
}

export interface SyncPeerRecord {
  id: string;
  name: string;
  transportKind: SyncTransportKind;
  endpointUrl: string;
  fallbackUrl: string | null;
  roomId: string | null;
  keyScope: "local_dek" | "vault_dek" | string;
  autoConnect: boolean;
  hasSecret: boolean;
  needsUnlock: boolean;
  lastSeenAt: number | null;
  updatedAt: number;
}

export interface PairingPreviewDto {
  name: string;
  transportKind: SyncTransportKind;
  endpointUrl: string;
  fallbackUrl: string | null;
  roomId: string | null;
  hasRoomKey: boolean;
  hasPin: boolean;
}

export interface PairAndConnectResult {
  peerId: string;
  telemetry: SyncTelemetrySnapshot;
  connectError: string | null;
}

export interface DiscoveredLanPeer {
  instanceName: string;
  hostName: string;
  ipAddress: string | null;
  port: number;
  endpointUrl: string;
}

export interface RemoteNoteItem {
  id: number;
  title: string;
  body: string;
  categoryId: number;
  categoryName: string;
  workspaceId: string;
  isPinned: boolean;
  isFavorite: boolean;
  isVault: boolean;
  locked: boolean;
  isDeleted: boolean;
  updatedAt: number;
  sourceAppName: string;
}

export interface RemoteCategoryItem {
  id: number;
  name: string;
  isLocked: boolean;
}

export interface RemotePortalState {
  notes: RemoteNoteItem[];
  categories: RemoteCategoryItem[];
  vaultUnlocked: boolean;
  remainingSeconds: number;
  clientIp: string;
  activeSseClients: number;
}

let previewSyncPeers: SyncPeerRecord[] = [
  {
    id: "preview-android-1",
    name: "Pixel Android Panom",
    transportKind: "lanPortal",
    endpointUrl: "http://192.168.1.42:8443",
    fallbackUrl: "https://panom-bridge.example.workers.dev/b/RoomDemo12345678",
    roomId: "RoomDemo12345678",
    keyScope: "local_dek",
    autoConnect: true,
    hasSecret: true,
    needsUnlock: false,
    lastSeenAt: 1765432100000,
    updatedAt: 1765432100000,
  },
];

let previewSyncTelemetry: SyncTelemetrySnapshot = {
  enabled: true,
  status: "connectedLan",
  activePeerId: "preview-android-1",
  activePeerName: "Pixel Android Panom",
  activeTransport: "lanPortal",
  hostsOnline: 1,
  remoteVaultUnlocked: false,
  lastError: null,
  pendingOplogCount: 0,
  receivedClipboardCount: 3,
  sentClipboardCount: 1,
  lastSyncAtMs: 1765432100000,
  latestHandoff: {
    textPreview: "https://panom.app/toplanti-notu-842",
    fullTextLen: 35,
    isSensitive: false,
    isVault: false,
    sourceApp: "WhatsApp",
    fromPeer: "Pixel Android Panom",
    timestampMs: 1765432100000,
    noteId: 12,
  },
  config: {
    enabled: true,
    autoSyncClipboard: false,
    autoWriteIncomingClipboard: false,
    preferLanOverCloud: true,
    autoReconnect: true,
    deviceName: "PANOM-PC",
  },
};

export function previewSetSyncHandoff(next: RemoteClipboardPreview | null): void {
  previewSyncTelemetry = {
    ...previewSyncTelemetry,
    latestHandoff: next,
  };
}

function previewParsePairing(raw: string): PairingPreviewDto {
  const trimmed = raw.trim();
  if (!trimmed) {
    throw new Error("Eşleştirme bağlantısı veya QR verisi boş olamaz.");
  }
  if (trimmed.startsWith("{")) {
    const obj = JSON.parse(trimmed) as {
      url?: string;
      lan?: string;
      cloud?: string;
      name?: string;
      pin?: string;
    };
    const inner = obj.lan || obj.url || obj.cloud || "";
    if (inner) {
      const sub = previewParsePairing(inner);
      return {
        ...sub,
        name: obj.name?.trim() || sub.name,
        hasPin: sub.hasPin || Boolean(obj.pin?.trim()),
        fallbackUrl: obj.cloud || sub.fallbackUrl,
      };
    }
  }
  if (trimmed.toLowerCase().startsWith("panom-sync://")) {
    const qIdx = trimmed.indexOf("?");
    const qs = new URLSearchParams(qIdx >= 0 ? trimmed.slice(qIdx + 1) : "");
    const lan = qs.get("lan") ?? "";
    const cloud = qs.get("cloud") ?? "";
    const pin = qs.get("pin") ?? "";
    const name = qs.get("name") ?? "";
    const primary = lan || cloud;
    if (primary) {
      const sub = previewParsePairing(primary);
      const cloudSub = lan && cloud ? previewParsePairing(cloud) : null;
      return {
        ...sub,
        name: name.trim() || sub.name,
        hasPin: sub.hasPin || Boolean(pin.trim()),
        roomId: sub.roomId || cloudSub?.roomId || null,
        hasRoomKey: sub.hasRoomKey || Boolean(cloudSub?.hasRoomKey),
        fallbackUrl: lan && cloud ? (cloudSub?.endpointUrl ?? cloud) : sub.fallbackUrl,
      };
    }
  }
  const lower = trimmed.toLowerCase();
  const isCloud = lower.includes("/b/") || lower.includes("/ws/") || lower.includes("#k=");
  const hashIdx = trimmed.indexOf("#");
  const cleanUrl = hashIdx >= 0 ? trimmed.slice(0, hashIdx) : trimmed;
  const fragment = hashIdx >= 0 ? trimmed.slice(hashIdx + 1) : "";
  const hasKey = fragment.includes("k=") || lower.includes("&k=");
  const hasPin = lower.includes("pin=");
  const roomMatch = /\/(?:b|ws)\/([A-Za-z0-9_-]{12,64})/.exec(cleanUrl);
  const portMatch = /:(\d{2,5})(?:[/?#]|$)/.exec(cleanUrl);
  const portNum = portMatch ? Number.parseInt(portMatch[1], 10) : 8443;
  const isMesh = !isCloud && portNum >= 8765 && portNum <= 8774;
  return {
    name: isCloud ? "Bulut Android Panom" : "LAN Android Panom",
    transportKind: isCloud ? "cloudflareWs" : isMesh ? "lanMesh" : "lanPortal",
    endpointUrl: cleanUrl,
    fallbackUrl: lower.includes("cloud=") ? "https://panom-bridge.example.workers.dev" : null,
    roomId: roomMatch ? roomMatch[1] : null,
    hasRoomKey: hasKey,
    hasPin,
  };
}

export async function syncGetState(): Promise<SyncTelemetrySnapshot> {
  if (!isTauriRuntime()) {
    return {
      ...previewSyncTelemetry,
      config: { ...previewSyncTelemetry.config },
      latestHandoff: previewSyncTelemetry.latestHandoff
        ? { ...previewSyncTelemetry.latestHandoff }
        : null,
    };
  }
  return invoke<SyncTelemetrySnapshot>("sync_get_state");
}

export async function syncUpdateConfig(config: SyncConfig): Promise<SyncTelemetrySnapshot> {
  if (!isTauriRuntime()) {
    previewSyncTelemetry = {
      ...previewSyncTelemetry,
      enabled: config.enabled,
      status: config.enabled ? previewSyncTelemetry.status : "disconnected",
      config: { ...config },
    };
    return syncGetState();
  }
  return invoke<SyncTelemetrySnapshot>("sync_update_config", { config });
}

export async function syncListPeers(): Promise<SyncPeerRecord[]> {
  if (!isTauriRuntime()) {
    return previewSyncPeers.map((p) => ({ ...p }));
  }
  return invoke<SyncPeerRecord[]>("sync_list_peers");
}

export async function syncParsePairingInput(raw: string): Promise<PairingPreviewDto> {
  if (!isTauriRuntime()) {
    return previewParsePairing(raw);
  }
  return invoke<PairingPreviewDto>("sync_parse_pairing_input", { raw });
}

export async function syncPairAndConnect(params: {
  rawInput: string;
  name?: string | null;
  pin?: string | null;
  fallbackUrl?: string | null;
  protectWithVault?: boolean;
  autoConnect?: boolean;
}): Promise<PairAndConnectResult> {
  if (!isTauriRuntime()) {
    const parsed = previewParsePairing(params.rawInput);
    const id = `preview-peer-${previewSyncPeers.length + 1}`;
    const peer: SyncPeerRecord = {
      id,
      name: params.name?.trim() || parsed.name,
      transportKind: parsed.transportKind,
      endpointUrl: parsed.endpointUrl,
      fallbackUrl: params.fallbackUrl?.trim() || parsed.fallbackUrl,
      roomId: parsed.roomId,
      keyScope: params.protectWithVault ? "vault_dek" : "local_dek",
      autoConnect: params.autoConnect ?? true,
      hasSecret: Boolean(params.pin || parsed.hasPin || parsed.hasRoomKey),
      needsUnlock: false,
      lastSeenAt: Date.now(),
      updatedAt: Date.now(),
    };
    previewSyncPeers = [peer, ...previewSyncPeers];
    previewSyncTelemetry = {
      ...previewSyncTelemetry,
      status: peer.transportKind === "cloudflareWs" ? "connectedCloud" : "connectedLan",
      activePeerId: peer.id,
      activePeerName: peer.name,
      activeTransport: peer.transportKind,
      hostsOnline: 1,
      lastError: null,
    };
    return {
      peerId: id,
      telemetry: await syncGetState(),
      connectError: null,
    };
  }
  return invoke<PairAndConnectResult>("sync_pair_and_connect", {
    rawInput: params.rawInput,
    name: params.name ?? null,
    pin: params.pin ?? null,
    fallbackUrl: params.fallbackUrl ?? null,
    protectWithVault: params.protectWithVault ?? false,
    autoConnect: params.autoConnect ?? true,
  });
}

export async function syncPairFromClipboardQr(params?: {
  protectWithVault?: boolean;
  autoConnect?: boolean;
}): Promise<PairAndConnectResult> {
  if (!isTauriRuntime()) {
    return syncPairAndConnect({
      rawInput: "http://192.168.1.99:8443/?pin=654321",
      name: "Pano QR Android",
      protectWithVault: params?.protectWithVault,
      autoConnect: params?.autoConnect,
    });
  }
  return invoke<PairAndConnectResult>("sync_pair_from_clipboard_qr", {
    protectWithVault: params?.protectWithVault ?? false,
    autoConnect: params?.autoConnect ?? true,
  });
}

export async function syncConnectPeer(peerId: string): Promise<SyncTelemetrySnapshot> {
  if (!isTauriRuntime()) {
    const peer = previewSyncPeers.find((p) => p.id === peerId);
    if (!peer) throw new Error(`Eş bulunamadı: ${peerId}`);
    previewSyncTelemetry = {
      ...previewSyncTelemetry,
      status: peer.transportKind === "cloudflareWs" ? "connectedCloud" : "connectedLan",
      activePeerId: peer.id,
      activePeerName: peer.name,
      activeTransport: peer.transportKind,
      hostsOnline: 1,
      lastError: null,
    };
    return syncGetState();
  }
  return invoke<SyncTelemetrySnapshot>("sync_connect_peer", { peerId });
}

export async function syncDisconnect(): Promise<SyncTelemetrySnapshot> {
  if (!isTauriRuntime()) {
    previewSyncTelemetry = {
      ...previewSyncTelemetry,
      status: "disconnected",
      activePeerId: null,
      activePeerName: null,
      activeTransport: null,
      hostsOnline: 0,
    };
    return syncGetState();
  }
  return invoke<SyncTelemetrySnapshot>("sync_disconnect");
}

export async function syncDeletePeer(peerId: string): Promise<void> {
  if (!isTauriRuntime()) {
    previewSyncPeers = previewSyncPeers.filter((p) => p.id !== peerId);
    if (previewSyncTelemetry.activePeerId === peerId) {
      await syncDisconnect();
    }
    return;
  }
  await invoke("sync_delete_peer", { peerId });
}

export async function syncDiscoverLanPeers(): Promise<DiscoveredLanPeer[]> {
  if (!isTauriRuntime()) {
    return [
      {
        instanceName: "Android Panom Portal",
        hostName: "pixel.local",
        ipAddress: "192.168.1.42",
        port: 8443,
        endpointUrl: "http://192.168.1.42:8443",
      },
    ];
  }
  return invoke<DiscoveredLanPeer[]>("sync_discover_lan_peers");
}

export async function syncGeneratePairingQrSvg(payload: string): Promise<string> {
  if (!isTauriRuntime()) {
    const safeLen = Math.min(29, Math.max(21, payload.length));
    return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${safeLen} ${safeLen}" width="220" height="220" shape-rendering="crispEdges"><rect width="100%" height="100%" fill="#ffffff"/><rect x="2" y="2" width="7" height="7" fill="#0b1220"/><rect x="12" y="12" width="5" height="5" fill="#0b1220"/></svg>`;
  }
  return invoke<string>("sync_generate_pairing_qr_svg", { payload });
}

export async function syncPushToPhone(
  text: string,
  saveAsNote?: boolean,
  title?: string | null,
): Promise<SyncTelemetrySnapshot> {
  if (!isTauriRuntime()) {
    previewSyncTelemetry = {
      ...previewSyncTelemetry,
      sentClipboardCount: previewSyncTelemetry.sentClipboardCount + 1,
      lastSyncAtMs: Date.now(),
    };
    return syncGetState();
  }
  return invoke<SyncTelemetrySnapshot>("sync_push_to_phone", {
    text,
    saveAsNote: saveAsNote ?? false,
    title: title ?? null,
  });
}

export async function syncSendPhoneAction(actionType: string, value: string): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("sync_send_phone_action", { actionType, value });
}

export async function syncFetchRemoteState(): Promise<RemotePortalState> {
  if (!isTauriRuntime()) {
    return {
      notes: [
        {
          id: 12,
          title: "Toplantı Özeti",
          body: "https://panom.app/toplanti-notu-842",
          categoryId: 1,
          categoryName: "Genel",
          workspaceId: "default",
          isPinned: true,
          isFavorite: false,
          isVault: false,
          locked: false,
          isDeleted: false,
          updatedAt: 1765432100000,
          sourceAppName: "WhatsApp",
        },
      ],
      categories: [{ id: 1, name: "Genel", isLocked: false }],
      vaultUnlocked: previewSyncTelemetry.remoteVaultUnlocked,
      remainingSeconds: 600,
      clientIp: "192.168.1.10",
      activeSseClients: 1,
    };
  }
  return invoke<RemotePortalState>("sync_fetch_remote_state");
}

export async function syncHandoffAction(
  action: "paste" | "copy" | "queue" | "dismiss",
  suffix?: PasteSuffix,
  plainTextOnly?: boolean,
): Promise<void> {
  if (!isTauriRuntime()) {
    if (action === "queue" && previewSyncTelemetry.latestHandoff) {
      const txt = previewSyncTelemetry.latestHandoff.textPreview;
      if (txt) {
        const nextStep: QueueStepSummary = {
          index: previewQueueState.steps.length,
          blockId: null,
          label: previewSyncTelemetry.latestHandoff.fromPeer || "Telefon",
          maskedPreview: previewSyncTelemetry.latestHandoff.isSensitive
            ? "•••••• (Gizli)"
            : txt.slice(0, 48),
          isSensitive: previewSyncTelemetry.latestHandoff.isSensitive,
          status: "pending",
          flowHint: "Sonraki",
        };
        const steps = [...previewQueueState.steps, nextStep];
        previewQueueState = recomputePreviewQueueProgress({
          ...previewQueueState,
          active: true,
          paused: false,
          total: steps.length,
          anySensitive: previewQueueState.anySensitive || nextStep.isSensitive,
          statusMessage: "Telefondan kuyruğa eklendi",
          steps,
        });
      }
    }
    if (action === "dismiss" || action === "paste" || action === "queue") {
      previewSyncTelemetry = { ...previewSyncTelemetry, latestHandoff: null };
    }
    return;
  }
  await invoke("sync_handoff_action", {
    action,
    suffix: suffix ?? null,
    plainTextOnly: plainTextOnly ?? null,
  });
}

export async function syncUnlockRemoteVault(pin: string): Promise<boolean> {
  if (!isTauriRuntime()) {
    previewSyncTelemetry = { ...previewSyncTelemetry, remoteVaultUnlocked: true };
    return true;
  }
  return invoke<boolean>("sync_unlock_remote_vault", { pin });
}

export async function syncFetchRemoteQueue(): Promise<string[]> {
  if (!isTauriRuntime()) {
    return ["TR33 0006 1005 1978 6457 8413 26", "Panom Handoff Örnek"];
  }
  return invoke<string[]>("sync_fetch_remote_queue");
}

export async function syncPushQueueToPhone(texts: string[]): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("sync_push_queue_to_phone", { texts });
}

// ============================================================================
// FAZ-14: Sistem Tepsisi, Ayarlar, Çalışma Profilleri & Uygulama Kuralları
// ============================================================================

export type PasteRuleMethod =
  | "auto"
  | "ctrl_v"
  | "ctrl_shift_v"
  | "shift_insert"
  | "type_unicode"
  | "uia_value";

export type ThemeMode = "system" | "dark" | "light";
export type BackdropKind = "mica" | "acrylic" | "flat";
export type TrayDoubleClickAction = "popup" | "manager" | "hud";

export type FontScaleMode = "sm" | "md" | "lg";
export type DensityMode = "comfortable" | "compact";
export type PopupSizePreset = "sm" | "md" | "lg";

export interface SystemAppearanceConfig {
  theme: ThemeMode;
  backdrop: BackdropKind;
  opacity: number;
  autostartMinimized: boolean;
  trayDoubleClick: TrayDoubleClickAction;
  autoProfileSwitch: boolean;
  fontScale?: FontScaleMode;
  density?: DensityMode;
  colorPalette?: ColorPaletteId;
  popupSize?: PopupSizePreset;
  popupCustomWidth?: number | null;
  popupCustomHeight?: number | null;
  popupPinnedPosition?: boolean;
  popupCustomX?: number | null;
  popupCustomY?: number | null;
  popupAlwaysPlainPaste?: boolean;
  popupSerialPaste?: boolean;
  popupQuickSlotNoteIds?: Array<string | null>;
  autoBackupEnabled?: boolean;
  autoBackupDir?: string;
  lastAutoBackupMs?: number;
  autoBackupPasswordSet?: boolean;
}

export interface WorkProfile {
  id: string;
  name: string;
  icon: string;
  isBuiltin: boolean;
  autoApps: string[];
  updatedAt: number;
}

export interface AppRule {
  processName: string;
  blockTrigger: boolean;
  pasteMethod: PasteRuleMethod;
  autoProfileId: string | null;
  forcePlainPaste?: boolean;
  popupSize?: PopupSizePreset | null;
  note: string;
  updatedAt: number;
}

export interface RecentAppEntry {
  processName: string;
  lastSeenMs: number;
}

export interface SystemStateSnapshot {
  activeProfileId: string;
  profiles: WorkProfile[];
  appRules: AppRule[];
  recentApps: RecentAppEntry[];
  appearance: SystemAppearanceConfig;
  autostartOsEnabled: boolean;
  inputPaused: boolean;
}

let previewSystemState: SystemStateSnapshot = {
  activeProfileId: "all",
  profiles: [
    { id: "all", name: "Tümü", icon: "layers", isBuiltin: true, autoApps: [], updatedAt: 0 },
    {
      id: "work",
      name: "İş",
      icon: "briefcase",
      isBuiltin: true,
      autoApps: ["code.exe"],
      updatedAt: 0,
    },
    { id: "personal", name: "Kişisel", icon: "home", isBuiltin: true, autoApps: [], updatedAt: 0 },
  ],
  appRules: [
    {
      processName: "windowsterminal.exe",
      blockTrigger: false,
      pasteMethod: "ctrl_shift_v",
      autoProfileId: "work",
      note: "Terminal Ctrl+Shift+V",
      updatedAt: 0,
    },
    {
      processName: "cs2.exe",
      blockTrigger: true,
      pasteMethod: "auto",
      autoProfileId: null,
      note: "Oyun tam ekran koruması",
      updatedAt: 0,
    },
  ],
  recentApps: [
    { processName: "windowsterminal.exe", lastSeenMs: Date.now() - 12_000 },
    { processName: "code.exe", lastSeenMs: Date.now() - 45_000 },
    { processName: "msedge.exe", lastSeenMs: Date.now() - 90_000 },
  ],
  appearance: {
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
  },
  autostartOsEnabled: true,
  inputPaused: false,
};

export async function systemGetState(): Promise<SystemStateSnapshot> {
  if (!isTauriRuntime()) {
    return {
      ...previewSystemState,
      profiles: previewSystemState.profiles.map((p) => ({ ...p })),
      appRules: previewSystemState.appRules.map((r) => ({ ...r })),
      recentApps: previewSystemState.recentApps.map((a) => ({ ...a })),
      appearance: { ...previewSystemState.appearance },
    };
  }
  return invoke<SystemStateSnapshot>("system_get_state");
}

export async function systemGetOsLocale(): Promise<string> {
  if (!isTauriRuntime()) {
    if (typeof navigator !== "undefined" && navigator.language) {
      return navigator.language;
    }
    return "en-US";
  }
  return invoke<string>("system_get_os_locale");
}

export async function systemSetUiLocale(locale: string): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke<void>("system_set_ui_locale", { locale });
}

export async function systemTakePendingStudioTab(): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  return invoke<string | null>("system_take_pending_studio_tab");
}

export async function systemOpenNoteInStudio(noteId: string): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke<void>("system_open_note_in_studio", { noteId });
}

export async function systemTakePendingStudioNote(): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  return invoke<string | null>("system_take_pending_studio_note");
}

export interface ExternalDataSourceInfo {
  found: boolean;
  sourceMode: string;
  sourceRoot: string;
  dbPath: string;
  dbBytes: number;
  modifiedAtMs: number;
  latestBackupPath: string | null;
}

export async function systemDetectExternalDataSource(): Promise<ExternalDataSourceInfo> {
  if (!isTauriRuntime()) {
    return {
      found: false,
      sourceMode: "",
      sourceRoot: "",
      dbPath: "",
      dbBytes: 0,
      modifiedAtMs: 0,
      latestBackupPath: null,
    };
  }
  return invoke<ExternalDataSourceInfo>("system_detect_external_data_source");
}

export async function systemImportExternalDataSource(
  sourceRoot: string,
  sourceVaultPassword?: string,
): Promise<PanomBackupSummary> {
  if (!isTauriRuntime()) {
    return {
      formatVersion: 1,
      createdAtMs: Date.now(),
      sourceSchemaVersion: 9,
      folderCount: 0,
      noteCount: 0,
      totpCount: 0,
      snippetCount: 0,
      profileCount: 0,
      appRuleCount: 0,
      fileBytes: 0,
    };
  }
  return invoke<PanomBackupSummary>("system_import_external_data_source", {
    sourceRoot,
    sourceVaultPassword: sourceVaultPassword?.trim() || null,
  });
}

export async function systemUpdateAppearance(
  cfg: SystemAppearanceConfig,
): Promise<SystemAppearanceConfig> {
  if (!isTauriRuntime()) {
    const clean: SystemAppearanceConfig = {
      ...cfg,
      opacity: Math.min(1, Math.max(0.65, Number.isFinite(cfg.opacity) ? cfg.opacity : 0.92)),
    };
    previewSystemState = {
      ...previewSystemState,
      appearance: clean,
      autostartOsEnabled: clean.autostartMinimized,
    };
    return clean;
  }
  return invoke<SystemAppearanceConfig>("system_update_appearance", { cfg });
}

export async function systemSetAutoBackupPassword(password: string): Promise<boolean> {
  if (!isTauriRuntime()) {
    const trimmed = password.trim();
    if (!trimmed) {
      previewSystemState.appearance.autoBackupPasswordSet = false;
      return false;
    }
    if (trimmed.length < 8) {
      throw new Error("Otomatik yedekleme parolası en az 8 karakter olmalıdır");
    }
    previewSystemState.appearance.autoBackupPasswordSet = true;
    return true;
  }
  return invoke<boolean>("system_set_auto_backup_password", { password });
}

export async function systemRunAutoBackupNow(): Promise<PanomBackupSummary> {
  if (!isTauriRuntime()) {
    if (!previewSystemState.appearance.autoBackupDir?.trim()) {
      throw new Error("Önce otomatik yedekleme klasörü girin");
    }
    if (!previewSystemState.appearance.autoBackupPasswordSet) {
      throw new Error("Önce otomatik yedekleme parolası belirleyin (en az 8 karakter)");
    }
    const now = Date.now();
    previewSystemState.appearance.lastAutoBackupMs = now;
    return {
      formatVersion: 1,
      createdAtMs: now,
      sourceSchemaVersion: 9,
      folderCount: 4,
      noteCount: 6,
      totpCount: 3,
      snippetCount: 4,
      profileCount: 3,
      appRuleCount: 2,
      fileBytes: 12_480,
    };
  }
  return invoke<PanomBackupSummary>("system_run_auto_backup_now");
}

export interface BackupFolderPreset {
  id: string;
  label: string;
  path: string;
  isCloud: boolean;
}

export async function systemDefaultBackupDir(): Promise<string> {
  if (!isTauriRuntime()) {
    return "C:\\Users\\Demo\\Documents\\Panom Yedekler";
  }
  return invoke<string>("system_default_backup_dir");
}

export async function systemPickBackupFolder(initialDir?: string): Promise<string | null> {
  if (!isTauriRuntime()) {
    return initialDir?.trim() || "C:\\Users\\Demo\\Documents\\Panom Yedekler";
  }
  return invoke<string | null>("system_pick_backup_folder", {
    initialDir: initialDir?.trim() || null,
  });
}

export async function systemPickBackupFile(initialDir?: string): Promise<string | null> {
  if (!isTauriRuntime()) {
    return null;
  }
  return invoke<string | null>("system_pick_backup_file", {
    initialDir: initialDir?.trim() || null,
  });
}

export async function systemCountAutoBackups(dir: string): Promise<number> {
  if (!isTauriRuntime()) {
    return 3;
  }
  return invoke<number>("system_count_auto_backups", { dir });
}

export async function systemDetectBackupPresets(): Promise<BackupFolderPreset[]> {
  if (!isTauriRuntime()) {
    return [
      {
        id: "onedrive",
        label: "OneDrive",
        path: "C:\\Users\\Demo\\OneDrive\\ClipKeep-Backups",
        isCloud: true,
      },
      {
        id: "desktop",
        label: "Desktop",
        path: "C:\\Users\\Demo\\Desktop\\ClipKeep-Backups",
        isCloud: false,
      },
    ];
  }
  return invoke<BackupFolderPreset[]>("system_detect_backup_presets");
}

export interface ReleaseCheckResult {
  currentVersion: string;
  latestVersion: string;
  hasUpdate: boolean;
  releaseUrl: string;
}

export interface PendingUpdateInfo {
  currentVersion: string;
  latestVersion: string;
  releaseUrl: string;
  releaseNotes: string;
  assetName: string;
  assetUrl: string;
  assetSizeBytes: number;
  isPortable: boolean;
}

export interface UpdateProgressEvent {
  stage: "downloading" | "verifying" | "installing" | "relaunching" | "error";
  downloadedBytes: number;
  totalBytes: number;
  percent: number;
  version: string;
  message?: string | null;
}

export async function systemGetPendingUpdate(): Promise<PendingUpdateInfo | null> {
  if (!isTauriRuntime()) return null;
  return invoke<PendingUpdateInfo | null>("system_get_pending_update");
}

export async function systemDismissPendingUpdate(version?: string): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("system_dismiss_pending_update", { version: version ?? null });
}

export async function systemDownloadAndInstallUpdate(
  preferTarget: "popup" | "studio",
): Promise<boolean> {
  if (!isTauriRuntime()) return false;
  return invoke<boolean>("system_download_and_install_update", { preferTarget });
}

export async function storageExportClipToDesktop(id: string): Promise<string> {
  if (!isTauriRuntime()) {
    return `C:\\Users\\Demo\\Desktop\\ClipKeep-${id}.txt`;
  }
  return invoke<string>("storage_export_clip_to_desktop", { id });
}

export async function systemDockPopupEdge(
  edge: "left" | "right" | "none",
): Promise<SystemAppearanceConfig> {
  if (!isTauriRuntime()) {
    return previewSystemState.appearance;
  }
  return invoke<SystemAppearanceConfig>("system_dock_popup_edge", { edge });
}

export const APP_VERSION = "0.1.11";

function compareSemver(a: string, b: string): number {
  const pa = a
    .replace(/^v/i, "")
    .split(".")
    .map((n) => Number.parseInt(n, 10) || 0);
  const pb = b
    .replace(/^v/i, "")
    .split(".")
    .map((n) => Number.parseInt(n, 10) || 0);
  for (let i = 0; i < 3; i++) {
    const diff = (pa[i] ?? 0) - (pb[i] ?? 0);
    if (diff !== 0) return diff;
  }
  return 0;
}

export async function checkLatestGithubRelease(): Promise<ReleaseCheckResult> {
  if (isTauriRuntime()) {
    const res = await invoke<{
      currentVersion: string;
      latestVersion: string;
      hasUpdate: boolean;
      installing: boolean;
      releaseUrl: string;
    }>("system_check_and_install_update", { force: true });
    return {
      currentVersion: res.currentVersion,
      latestVersion: res.latestVersion,
      hasUpdate: res.hasUpdate,
      releaseUrl: res.releaseUrl,
    };
  }
  const res = await fetch("https://api.github.com/repos/yilmazbc19/ClipKeep/releases/latest", {
    headers: { Accept: "application/vnd.github+json" },
    signal: AbortSignal.timeout(5000),
  });
  if (!res.ok) {
    throw new Error(`GitHub HTTP ${res.status}`);
  }
  const data = (await res.json()) as { tag_name?: string; html_url?: string };
  const latest = (data.tag_name ?? APP_VERSION).replace(/^v/i, "");
  return {
    currentVersion: APP_VERSION,
    latestVersion: latest,
    hasUpdate: compareSemver(latest, APP_VERSION) > 0,
    releaseUrl: data.html_url || "https://github.com/yilmazbc19/ClipKeep/releases/latest",
  };
}

export async function systemSetActiveProfile(profileId: string): Promise<string> {
  if (!isTauriRuntime()) {
    const clean = profileId.trim().toLowerCase() || "all";
    previewSystemState = { ...previewSystemState, activeProfileId: clean };
    return clean;
  }
  return invoke<string>("system_set_active_profile", { profileId });
}

export async function systemUpsertProfile(params: {
  id: string;
  name: string;
  icon: string;
  autoApps: string[];
}): Promise<WorkProfile> {
  if (!isTauriRuntime()) {
    const cleanId = params.id.trim().toLowerCase() || `prof-${Date.now()}`;
    const item: WorkProfile = {
      id: cleanId,
      name: params.name.trim() || cleanId,
      icon: params.icon || "layers",
      isBuiltin: ["all", "work", "personal"].includes(cleanId),
      autoApps: params.autoApps,
      updatedAt: Date.now(),
    };
    const rest = previewSystemState.profiles.filter((p) => p.id !== cleanId);
    previewSystemState = { ...previewSystemState, profiles: [...rest, item] };
    return item;
  }
  return invoke<WorkProfile>("system_upsert_profile", params);
}

export async function systemDeleteProfile(id: string): Promise<boolean> {
  if (!isTauriRuntime()) {
    if (["all", "work", "personal"].includes(id)) {
      throw new Error("Yerleşik profiller silinemez");
    }
    const next = previewSystemState.profiles.filter((p) => p.id !== id);
    const removed = next.length !== previewSystemState.profiles.length;
    previewSystemState = {
      ...previewSystemState,
      profiles: next,
      activeProfileId:
        previewSystemState.activeProfileId === id ? "all" : previewSystemState.activeProfileId,
    };
    return removed;
  }
  return invoke<boolean>("system_delete_profile", { id });
}

export async function systemUpsertAppRule(rule: AppRule): Promise<AppRule> {
  if (!isTauriRuntime()) {
    const proc = rule.processName.trim().toLowerCase();
    const saved: AppRule = { ...rule, processName: proc, updatedAt: Date.now() };
    const rest = previewSystemState.appRules.filter((r) => r.processName !== proc);
    previewSystemState = { ...previewSystemState, appRules: [...rest, saved] };
    return saved;
  }
  return invoke<AppRule>("system_upsert_app_rule", { rule });
}

export async function systemDeleteAppRule(processName: string): Promise<boolean> {
  if (!isTauriRuntime()) {
    const proc = processName.trim().toLowerCase();
    const next = previewSystemState.appRules.filter((r) => r.processName !== proc);
    const removed = next.length !== previewSystemState.appRules.length;
    previewSystemState = { ...previewSystemState, appRules: next };
    return removed;
  }
  return invoke<boolean>("system_delete_app_rule", { processName });
}

export async function systemSetInputPause(minutes: number | null): Promise<boolean> {
  if (!isTauriRuntime()) {
    const paused = minutes !== 0;
    previewSystemState = { ...previewSystemState, inputPaused: paused };
    return paused;
  }
  return invoke<boolean>("system_set_input_pause", { minutes });
}

export async function systemSetItemProfile(
  kind: "note" | "folder" | "snippet",
  id: string,
  profileId: string | null,
): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("system_set_item_profile", { kind, id, profileId });
}

export function applyGlassOpacity(opacity: number): void {
  if (typeof document === "undefined") return;
  const clamped = Math.min(1, Math.max(0.65, Number.isFinite(opacity) ? opacity : 0.92));
  document.documentElement.style.setProperty("--glass-opacity", String(clamped));
}

export function applyDocumentAppearance(cfg?: Partial<SystemAppearanceConfig>): void {
  if (typeof document === "undefined") return;
  document.documentElement.dataset.fontScale = cfg?.fontScale ?? "md";
  document.documentElement.dataset.density = cfg?.density ?? "comfortable";
  document.documentElement.dataset.backdrop = cfg?.backdrop ?? "mica";
  let palette = cfg?.colorPalette;
  if (!palette) {
    try {
      palette = (window.localStorage.getItem("panom_windows_palette") ||
        "sapphire") as SystemAppearanceConfig["colorPalette"];
    } catch {
      palette = "sapphire";
    }
  } else {
    try {
      window.localStorage.setItem("panom_windows_palette", palette);
    } catch {
      // Ignore storage access errors
    }
  }
  document.documentElement.dataset.palette = palette ?? "sapphire";
  document.documentElement.dataset.popupSize = cfg?.popupSize ?? "md";
  applyGlassOpacity(cfg?.opacity ?? 0.92);
}

export async function resizePopupWindow(size: PopupSizePreset): Promise<SystemAppearanceConfig> {
  if (!isTauriRuntime()) {
    const next: SystemAppearanceConfig = {
      ...previewSystemState.appearance,
      popupSize: size,
      popupCustomWidth: null,
      popupCustomHeight: null,
    };
    previewSystemState = { ...previewSystemState, appearance: next };
    applyDocumentAppearance(next);
    return next;
  }
  const saved = await invoke<SystemAppearanceConfig>("resize_popup_window", { size });
  applyDocumentAppearance(saved);
  return saved;
}

export async function previewPopupCustomSize(width: number, height: number): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("preview_popup_custom_size", { width, height });
}

export async function previewPopupMove(dx: number, dy: number): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("preview_popup_move", { dx: Math.round(dx), dy: Math.round(dy) });
}

export async function savePopupCustomSize(
  width: number,
  height: number,
): Promise<SystemAppearanceConfig> {
  const clampedW = Math.round(Math.max(300, Math.min(760, width)));
  const clampedH = Math.round(Math.max(320, Math.min(860, height)));
  if (!isTauriRuntime()) {
    const next: SystemAppearanceConfig = {
      ...previewSystemState.appearance,
      popupCustomWidth: clampedW,
      popupCustomHeight: clampedH,
    };
    previewSystemState = { ...previewSystemState, appearance: next };
    applyDocumentAppearance(next);
    return next;
  }
  const saved = await invoke<SystemAppearanceConfig>("save_popup_custom_size", {
    width: clampedW,
    height: clampedH,
  });
  applyDocumentAppearance(saved);
  return saved;
}

export async function savePopupPinnedPosition(
  pinned: boolean,
  x?: number | null,
  y?: number | null,
): Promise<SystemAppearanceConfig> {
  if (!isTauriRuntime()) {
    const next: SystemAppearanceConfig = {
      ...previewSystemState.appearance,
      popupPinnedPosition: pinned,
      popupCustomX: x ?? previewSystemState.appearance.popupCustomX ?? null,
      popupCustomY: y ?? previewSystemState.appearance.popupCustomY ?? null,
    };
    previewSystemState = { ...previewSystemState, appearance: next };
    applyDocumentAppearance(next);
    return next;
  }
  const saved = await invoke<SystemAppearanceConfig>("save_popup_pinned_position", {
    pinned,
    x: x ?? null,
    y: y ?? null,
  });
  applyDocumentAppearance(saved);
  return saved;
}

export async function savePopupPasteModes(
  alwaysPlain?: boolean,
  serialPaste?: boolean,
): Promise<SystemAppearanceConfig> {
  if (!isTauriRuntime()) {
    const next: SystemAppearanceConfig = {
      ...previewSystemState.appearance,
      popupAlwaysPlainPaste:
        alwaysPlain ?? previewSystemState.appearance.popupAlwaysPlainPaste ?? false,
      popupSerialPaste: serialPaste ?? previewSystemState.appearance.popupSerialPaste ?? false,
    };
    previewSystemState = { ...previewSystemState, appearance: next };
    applyDocumentAppearance(next);
    return next;
  }
  const saved = await invoke<SystemAppearanceConfig>("save_popup_paste_modes", {
    alwaysPlain: alwaysPlain ?? null,
    serialPaste: serialPaste ?? null,
  });
  applyDocumentAppearance(saved);
  return saved;
}

export async function savePopupQuickSlotNote(
  slot: number,
  noteId: string | null,
): Promise<SystemAppearanceConfig> {
  if (!isTauriRuntime()) {
    const prev = previewSystemState.appearance.popupQuickSlotNoteIds ?? [null, null, null];
    const nextSlots = [...prev];
    if (noteId) {
      for (let i = 0; i < nextSlots.length; i++) {
        if (nextSlots[i] === noteId) nextSlots[i] = null;
      }
    }
    nextSlots[slot] = noteId;
    const next: SystemAppearanceConfig = {
      ...previewSystemState.appearance,
      popupQuickSlotNoteIds: nextSlots,
    };
    previewSystemState = { ...previewSystemState, appearance: next };
    applyDocumentAppearance(next);
    return next;
  }
  const saved = await invoke<SystemAppearanceConfig>("save_popup_quick_slot_note", {
    slot,
    noteId,
  });
  applyDocumentAppearance(saved);
  return saved;
}

export type ClipboardRuleAction =
  | { kind: "cleanUrlTracking" }
  | { kind: "formatJsonPretty" }
  | { kind: "trimWhitespace" }
  | { kind: "switchProfile"; value: string }
  | { kind: "markLocalOnly" };

export interface ClipboardRule {
  id: string;
  name: string;
  enabled: boolean;
  processContains?: string | null;
  contentKind?: string | null;
  contentRegex?: string | null;
  action: ClipboardRuleAction;
  rewriteLiveClipboard: boolean;
}

let previewClipboardRules: ClipboardRule[] = [];

export async function rulesListClipboardRules(): Promise<ClipboardRule[]> {
  if (!isTauriRuntime()) return previewClipboardRules.map((r) => ({ ...r }));
  return invoke<ClipboardRule[]>("rules_list_clipboard_rules");
}

export async function rulesSaveClipboardRules(rules: ClipboardRule[]): Promise<ClipboardRule[]> {
  if (!isTauriRuntime()) {
    previewClipboardRules = rules.map((r) => ({ ...r }));
    return previewClipboardRules.map((r) => ({ ...r }));
  }
  return invoke<ClipboardRule[]>("rules_save_clipboard_rules", { rules });
}

export interface SmartFormFieldMatch {
  blockId: string;
  blockLabel: string;
  fieldLabel: string;
  score: number;
}

export interface SmartFormFillOutcome {
  matchedCount: number;
  discoveredFieldCount: number;
  matchedFields: SmartFormFieldMatch[];
  outcome: TabChainOutcome;
}

export async function queueRunSmartFormFill(
  noteId: string,
  templateInputs?: Record<string, string>,
  delayMs?: number,
): Promise<SmartFormFillOutcome> {
  if (!isTauriRuntime()) {
    const out: PasteOutcome = {
      success: true,
      method: "clipboardCtrlV",
      suffix: "tab",
      charCount: 32,
      latencyUs: 1200,
      restoreScheduled: true,
      secretWipeSecs: null,
      snapshotTruncated: false,
      uipiManualCopy: false,
      targetProcess: "preview.exe",
      message: "Önizleme akıllı form doldurma simüle edildi",
    };
    return {
      matchedCount: 2,
      discoveredFieldCount: 2,
      matchedFields: [],
      outcome: {
        completedAll: true,
        stepsExecuted: 2,
        totalSteps: 2,
        abortedReason: null,
        pasteOutcome: out,
      },
    };
  }
  return invoke<SmartFormFillOutcome>("queue_run_smart_form_fill", {
    noteId,
    templateInputs: templateInputs ?? null,
    delayMs: delayMs ?? null,
  });
}

export async function qrDecodeFromScreenSnip(): Promise<string | null> {
  if (!isTauriRuntime()) return "https://panom.app/preview-qr";
  return invoke<string | null>("qr_decode_from_screen_snip");
}

export async function qrDecodeFromClipboardImage(clipId?: string | null): Promise<string> {
  if (!isTauriRuntime()) return "WIFI:S:PanomOffice;T:WPA;P:Preview123;;";
  return invoke<string>("qr_decode_from_clipboard_image", { clipId: clipId ?? null });
}

export async function qrGenerateSvg(payload: string): Promise<string> {
  if (!isTauriRuntime()) {
    return generateDeterministicQrSvg(payload);
  }
  return invoke<string>("qr_generate_svg", { payload });
}

export interface ImageCropRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface ImageRedactRect {
  x: number;
  y: number;
  width: number;
  height: number;
  mode?: "solid" | "mosaic";
}

export async function storageGetClipImageDataUrl(id: string): Promise<string | null> {
  if (!isTauriRuntime()) {
    return "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII=";
  }
  return invoke<string | null>("storage_get_clip_image_data_url", { id });
}

export async function storageApplyImageEdit(params: {
  clipId: string;
  crop?: ImageCropRect | null;
  redactions: ImageRedactRect[];
  copyToClipboard?: boolean;
}): Promise<DecryptedClipSummary> {
  if (!isTauriRuntime()) {
    return {
      id: `preview-edit-${Date.now()}`,
      contentType: "image",
      preview: "Düzenlenen Görsel · 200×120 · 4 KB",
      byteSize: 4096,
      sourceApp: "Panom Image Editor",
      sourceTitle: null,
      sourceDomain: null,
      sensitivity: "normal",
      isLocked: false,
      isPinned: false,
      useCount: 0,
      charCount: 0,
      createdAt: Date.now(),
      lastUsedAt: Date.now(),
      imageWidth: 200,
      imageHeight: 120,
      hasThumbnail: true,
      expiresAt: null,
      localOnly: true,
      hasOcrText: false,
      ocrPreview: null,
      ocrIsSecret: false,
      ocrEntities: [],
    };
  }
  return invoke<DecryptedClipSummary>("storage_apply_image_edit", {
    clipId: params.clipId,
    crop: params.crop ?? null,
    redactions: params.redactions,
    copyToClipboard: params.copyToClipboard ?? true,
  });
}

// ============================================================================
// FAZ-15: Performans, Güvenlik Sızıntı Denetimi & Taşınabilir .panombackup
// ============================================================================

export type BackupRestoreMode = "merge" | "replace";

export interface PanomBackupSummary {
  formatVersion: number;
  createdAtMs: number;
  sourceSchemaVersion: number;
  folderCount: number;
  noteCount: number;
  totpCount: number;
  snippetCount: number;
  profileCount: number;
  appRuleCount: number;
  fileBytes: number;
}

export interface SecurityLeakAuditReport {
  passed: boolean;
  scannedFiles: number;
  scannedBytes: number;
  plaintextLeaksFound: number;
  dbWalShmChecked: boolean;
  blobsChecked: boolean;
  logsChecked: boolean;
  vaultConfigured: boolean;
  vaultUnlocked: boolean;
  ramPinnedKeys: boolean;
  workingSetMb: number;
  privateMb: number;
  findings: string[];
}

export async function releaseRunSecurityAudit(): Promise<SecurityLeakAuditReport> {
  if (!isTauriRuntime()) {
    return {
      passed: true,
      scannedFiles: 5,
      scannedBytes: 128_000,
      plaintextLeaksFound: 0,
      dbWalShmChecked: true,
      blobsChecked: true,
      logsChecked: true,
      vaultConfigured: true,
      vaultUnlocked: false,
      ramPinnedKeys: true,
      workingSetMb: 22.1,
      privateMb: 8.8,
      findings: [],
    };
  }
  return invoke<SecurityLeakAuditReport>("release_run_security_audit");
}

export async function releaseExportPanombackup(
  destPath: string,
  password: string,
): Promise<PanomBackupSummary> {
  if (!isTauriRuntime()) {
    return {
      formatVersion: 1,
      createdAtMs: Date.now(),
      sourceSchemaVersion: 8,
      folderCount: 2,
      noteCount: 5,
      totpCount: 2,
      snippetCount: 4,
      profileCount: 3,
      appRuleCount: 2,
      fileBytes: 8420,
    };
  }
  return invoke<PanomBackupSummary>("release_export_panombackup", { destPath, password });
}

export async function releasePreviewPanombackup(
  srcPath: string,
  password: string,
): Promise<PanomBackupSummary> {
  if (!isTauriRuntime()) {
    if (password.length < 8) throw new Error("Parola en az 8 karakter olmalıdır");
    return {
      formatVersion: 1,
      createdAtMs: Date.now() - 3600_000,
      sourceSchemaVersion: 8,
      folderCount: 2,
      noteCount: 5,
      totpCount: 2,
      snippetCount: 4,
      profileCount: 3,
      appRuleCount: 2,
      fileBytes: 8420,
    };
  }
  return invoke<PanomBackupSummary>("release_preview_panombackup", { srcPath, password });
}

export async function releaseRestorePanombackup(
  srcPath: string,
  password: string,
  mode: BackupRestoreMode,
): Promise<PanomBackupSummary> {
  if (!isTauriRuntime()) {
    return releasePreviewPanombackup(srcPath, password);
  }
  return invoke<PanomBackupSummary>("release_restore_panombackup", { srcPath, password, mode });
}
