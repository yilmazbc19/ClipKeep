import { describe, expect, it, vi } from "vitest";
import {
  changeVaultPassword,
  clearClipboardNow,
  copyClipOcrText,
  copySensitiveTextToClipboard,
  extractClientTemplatePrompts,
  forgetContextRecommendation,
  formatIpcError,
  getAppDiagnostics,
  getClipboardMonitorTelemetry,
  getContextRecommendations,
  getContextTelemetry,
  getDetectionTelemetry,
  getInputTelemetry,
  getOcrTelemetry,
  getPasteTelemetry,
  getPopupContext,
  getStorageDiagnostics,
  isTauriRuntime,
  isVaultLockedError,
  isVaultNotConfiguredError,
  lockVault,
  notesCreateFromTemplate,
  notesListAll,
  notesSetAllBlocksLocked,
  notesToggleBlockChecked,
  openWindowsLanguageSettings,
  PREVIEW_FOLDERS,
  parseTemplatePromptsRequiredError,
  pasteClipOcrText,
  pasteItem,
  pauseClipboardMonitor,
  probePointNow,
  probeWebviewElement,
  queueCancel,
  queueGetDomainHint,
  queueGetState,
  queueJumpTo,
  queuePasteNext,
  queueResizeHud,
  queueRunTabChain,
  queueStartFromClips,
  queueStartFromNote,
  queueStepPrev,
  queueStepSkip,
  queueTogglePause,
  resetContextLearning,
  resetDetectionTelemetry,
  resetInputTelemetry,
  resetPasteTelemetry,
  resumeClipboardMonitor,
  rotateRecoveryKey,
  runInputBenchmark,
  runOcrForClip,
  sanitizePreview,
  securityEmergencyPanicLock,
  securityGetState,
  securityTogglePrivacyBlur,
  securityUpdateConfig,
  setStudioCaptureShield,
  setupVault,
  setWindowThemeChrome,
  simulateContextRanking,
  snippetsDelete,
  snippetsExportJson,
  snippetsGetState,
  snippetsImportJson,
  snippetsList,
  snippetsPickerCancel,
  snippetsPickerCommit,
  snippetsPickerGetSession,
  snippetsPickerResize,
  snippetsPickerSetPromptFocus,
  snippetsSandboxTest,
  snippetsSeedDefaults,
  snippetsSetEnabled,
  snippetsSetLocked,
  snippetsUpdateConfig,
  snippetsUpsert,
  stickySessionGet,
  stickySessionSetOpenEverywhere,
  stickySessionStart,
  storageCopyClipToClipboard,
  storageCreateBackup,
  storageCreateFolder,
  storageCreateNoteBlock,
  storageDeleteClip,
  storageDeleteFolder,
  storageGetClipContent,
  storageGetClipThumbnail,
  storageListBackups,
  storageListClipsFiltered,
  storageListFolders,
  storagePeekSecretClip,
  storageReadNoteBlocks,
  storageReadNoteTitle,
  storageRestoreBackup,
  storageRunQuotaSweep,
  storageSaveClip,
  storageSearchClips,
  storageSetClipboardItemLocked,
  storageSetFolderLocked,
  storageSetNoteLocked,
  storageTogglePin,
  storageUnifiedSearch,
  storageVerifyBackup,
  suggestClientTransforms,
  syncConnectPeer,
  syncDeletePeer,
  syncDisconnect,
  syncDiscoverLanPeers,
  syncFetchRemoteQueue,
  syncFetchRemoteState,
  syncGeneratePairingQrSvg,
  syncGetState,
  syncHandoffAction,
  syncListPeers,
  syncPairAndConnect,
  syncPairFromClipboardQr,
  syncParsePairingInput,
  syncPushQueueToPhone,
  syncPushToPhone,
  syncSendPhoneAction,
  syncUnlockRemoteVault,
  syncUpdateConfig,
  totpCopyCode,
  totpGetConfig,
  totpImportFromImageBytes,
  totpImportText,
  totpListLive,
  totpPasteCode,
  transformsApply,
  transformsApplyPipeline,
  transformsApplyWrap,
  transformsCaptureSelectionNow,
  transformsCheckSpelling,
  transformsCloseQuickActions,
  transformsCopyClean,
  transformsExtractTemplatePrompts,
  transformsGetQuickActionsSession,
  transformsGetState,
  transformsPasteTransformed,
  transformsPolishText,
  transformsPreviewTemplate,
  transformsRewriteInPlace,
  transformsSaveQuickNote,
  transformsSuggest,
  transformsUndoInPlace,
  transformsUpdateConfig,
  triggerOcrSnip,
  unlockVault,
  updateClipboardMonitorConfig,
  updateContextConfig,
  updateDetectionConfig,
  updateInputConfig,
  updateOcrConfig,
  updatePasteConfig,
  updateStorageConfig,
  vaultDisableWindowsHello,
  vaultEnableWindowsHello,
  vaultUnlockWithHello,
} from "./ipc";
import { createPeekHold } from "./usePeekHold";
import { resolveView } from "./view";

describe("resolveView", () => {
  it("resolves known view query parameters and falls back cleanly", () => {
    expect(resolveView("?view=popup")).toBe("popup");
    expect(resolveView("?view=queue_hud")).toBe("queue_hud");
    expect(resolveView("?view=snippet_picker")).toBe("snippet_picker");
    expect(resolveView("?view=manager")).toBe("manager");
    expect(resolveView("?view=invalid")).toBe("manager");
    expect(resolveView("")).toBe("manager");
  });
});

describe("IPC wrapper & error formatting", () => {
  it("detects browser preview runtime cleanly", async () => {
    expect(isTauriRuntime()).toBe(false);
    const snap = await getAppDiagnostics();
    expect(snap.popupIdleDestroySecs).toBe(300);
    expect(snap.dwmBackdropActive).toBe(false);
    expect(snap.uptimeSecs).toBe(0);
  });

  it("formats structured PanomError objects cleanly", () => {
    expect(formatIpcError({ code: "E_WINDOW", message: "Pencere açılamadı" })).toBe(
      "[E_WINDOW] Pencere açılamadı",
    );
    expect(formatIpcError(new Error("Ağ yok"))).toBe("Ağ yok");
  });

  it("throws honest runtime error for sanitizePreview outside Tauri", async () => {
    await expect(sanitizePreview("test")).rejects.toThrow("Tauri");
  });

  it("exposes FAZ-01 preview telemetry, config updates, and benchmark safely outside Tauri", async () => {
    const tel = await getInputTelemetry();
    expect(tel.captureMode).toBe("hybridRawFirst");
    expect(tel.hotkeyQueueNextRegistered).toBe(false);
    expect(tel.config.holdMs).toBe(0);
    expect(tel.config.hotkeyOnlyPopup).toBe(true);
    expect(tel.config.prefetchMs).toBe(140);
    expect(tel.config.middleClickHoldMs).toBe(0);

    const updated = await updateInputConfig({ ...tel.config, captureMode: "rawInputOnly" });
    expect(updated.captureMode).toBe("rawInputOnly");

    const bench = await runInputBenchmark();
    expect(bench.iterations).toBe(100_000);
    expect(bench.idleIterations).toBe(50_000);
    expect(bench.activeIterations).toBe(50_000);

    const reset = await resetInputTelemetry();
    expect(reset.latency.eventsAccepted).toBe(0);
  });

  it("exposes FAZ-02 preview detection telemetry, allowlist config, and probe safely outside Tauri", async () => {
    const det = await getDetectionTelemetry();
    expect(det.uiaInitialized).toBe(false);
    expect(det.config.timeoutMs).toBe(150);

    const updated = await updateDetectionConfig({
      ...det.config,
      timeoutMs: 250,
      allowlist: ["mintty.exe"],
    });
    expect(updated.config.timeoutMs).toBe(250);
    expect(updated.config.allowlist).toEqual(["mintty.exe"]);

    const probe = await probePointNow(100, 200);
    expect(probe.accepted).toBe(false);
    expect(probe.layer).toBe("timeoutFallback");
    expect(probe.targetHwnd).toBe(0);

    const wvProbe = await probeWebviewElement(50, 60);
    expect(wvProbe.accepted).toBe(false);
    expect(wvProbe.x).toBe(50);
    expect(wvProbe.controlTypeId).toBe(0);

    const reset = await resetDetectionTelemetry();
    expect(reset.totalProbes).toBe(0);
  });

  it("exposes FAZ-03 popup context, pasteItem, clearClipboardNow, and paste config safely outside Tauri", async () => {
    const ctx = await getPopupContext();
    expect(ctx.clipboardPreview).toContain("TR33");
    expect(ctx.clipboardIsSensitive).toBe(false);
    expect(ctx.pasteConfig.secretClearSecs).toBe(30);
    expect(ctx.dwmBackdropActive).toBe(false);
    expect(ctx.sessionItems).toEqual([]);

    const out = await pasteItem({ text: "849201", isSensitive: true, suffix: "enter" });
    expect(out.success).toBe(true);
    expect(out.secretWipeSecs).toBe(30);
    expect(out.suffix).toBe("enter");

    const liveOut = await pasteItem({ useLiveClipboard: true });
    expect(liveOut.success).toBe(true);
    expect(liveOut.charCount).toBe(32);

    expect(await clearClipboardNow()).toBe(true);

    const pt = await getPasteTelemetry();
    const upd = await updatePasteConfig({ ...pt.config, restoreDelayMs: 220 });
    expect(upd.config.restoreDelayMs).toBe(220);

    const rst = await resetPasteTelemetry();
    expect(rst.totalPastes).toBe(0);
  });

  it("exposes FAZ-04 encrypted storage diagnostics, vault lifecycle, backup, and sweep outside Tauri", async () => {
    const sd = await getStorageDiagnostics();
    expect(sd.strictDefensiveWal).toBe(true);
    expect(sd.schemaVersion).toBe(1);
    expect(sd.failedUnlockAttempts).toBe(0);
    expect(sd.localDekProvider).toBe("dpapi");
    expect(sd.cipherSuite).toContain("AES-256-GCM-SIV");

    const upd = await updateStorageConfig({ ...sd.config, maxHistoryItems: 1500, maxDiskMb: 1024 });
    expect(upd.config.maxHistoryItems).toBe(1500);
    expect(upd.config.maxDiskMb).toBe(1024);

    const rec = await setupVault("TestPass!2026");
    expect(rec.length).toBeGreaterThan(32);
    await unlockVault("TestPass!2026");
    await changeVaultPassword("TestPass!2026", "NewTestPass!2026");
    const rec2 = await rotateRecoveryKey();
    expect(rec2.length).toBeGreaterThan(32);
    await lockVault();

    const bak = await storageCreateBackup();
    expect(bak).toContain("backups");
    expect(await storageVerifyBackup(bak)).toBe(true);
    expect(await storageListBackups()).toEqual([]);
    expect((await storageRestoreBackup(bak)).schemaVersion).toBe(1);

    const sweep = await storageRunQuotaSweep();
    expect(sweep.removedRows).toBe(0);

    const clip = await storageSaveClip({ content: "İstanbul Test" });
    expect(clip.preview).toContain("İstanbul");
    expect(await storageSearchClips("istanbul")).toEqual([]);
    expect(await storageGetClipContent(clip.id)).toBe("");
    expect(await storageTogglePin(clip.id, true)).toBe(true);
    expect(await storageDeleteClip(clip.id)).toBe(true);
    expect(await storageCreateFolder("Kasa", true)).toContain("folder");
    expect(await storageListFolders()).toEqual(PREVIEW_FOLDERS);
    expect(await storageDeleteFolder("preview-folder-id")).toBe(true);
    expect(
      await storageCreateNoteBlock({
        noteId: "n1",
        title: "Not",
        blockType: "secret",
        content: "abc",
        isLocked: true,
      }),
    ).toContain("block");
    expect(await storageReadNoteBlocks("n1")).toEqual([]);
    expect(await storageReadNoteTitle("n1")).toBe("");
  });

  it("exposes FAZ-05 clipboard monitor telemetry, pause/resume, filter, thumbnail, and peek outside Tauri", async () => {
    const mon = await getClipboardMonitorTelemetry();
    expect(mon.config.enabled).toBe(true);
    expect(mon.config.secretGuardPolicy).toBe("maskedAutoWipe");
    expect(mon.config.secretWipeSecs).toBe(30);

    const upd = await updateClipboardMonitorConfig({
      ...mon.config,
      secretGuardPolicy: "zeroTraceWipeOnly",
      secretWipeSecs: 15,
    });
    expect(upd.config.secretGuardPolicy).toBe("zeroTraceWipeOnly");
    expect(upd.config.secretWipeSecs).toBe(15);

    const paused = await pauseClipboardMonitor(5);
    expect(paused.paused).toBe(true);
    expect(paused.pauseRemainingSecs).toBe(300);

    const resumed = await resumeClipboardMonitor();
    expect(resumed.paused).toBe(false);

    expect(await storageListClipsFiltered({ contentType: "iban", limit: 10 })).toEqual([]);
    expect(await storageGetClipThumbnail("clip-1")).toBeNull();
    expect(await storagePeekSecretClip("clip-1")).toBe("");
    expect(mon.config.ignoreIncognitoBrowsers).toBe(true);
  });

  it("forwards storageItemId, search filters, and wipeMatchingClipboard flag when Tauri internals exist", async () => {
    const calls: { cmd: string; args: unknown }[] = [];
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {
      invoke: async (cmd: string, args: unknown) => {
        calls.push({ cmd, args });
        if (cmd === "paste_item") {
          return {
            success: true,
            method: "clipboardCtrlV",
            suffix: "none",
            charCount: 10,
            latencyUs: 500,
            restoreScheduled: false,
            secretWipeSecs: null,
            snapshotTruncated: false,
            uipiManualCopy: false,
            targetProcess: "notepad.exe",
            message: "ok",
          };
        }
        return true;
      },
    };
    try {
      await pasteItem({ storageItemId: "db-clip-42", isSensitive: true });
      await storageSearchClips("fatura", 18, { contentType: "iban", pinnedOnly: true });
      await storageDeleteClip("db-clip-42", true);
      await storageCopyClipToClipboard("db-img-99");
      await copySensitiveTextToClipboard("AAAA1111-BBBB2222");
      await getOcrTelemetry();
      await updateOcrConfig({
        enabled: true,
        preferredLanguage: "tr-TR",
        autoInvertDark: true,
        upscaleSmallRegions: true,
        defaultMode: "tableTsv",
        snipAutoPaste: false,
      });
      await runOcrForClip("db-img-99");
      await pasteClipOcrText("db-img-99", "table", "TR330006");
      await copyClipOcrText("db-img-99", "paragraph");
      await triggerOcrSnip();
      await openWindowsLanguageSettings();
      await getContextRecommendations();
      await getContextTelemetry();
      await updateContextConfig({
        enabled: true,
        enableBrowserOmniboxUia: true,
        enableSelfLearning: true,
        enableOcrSynergy: true,
        enableChatSecretGuard: true,
        halfLifeDays: 14,
        maxRecommendations: 5,
      });
      await forgetContextRecommendation("clipboard", "db-clip-42");
      await resetContextLearning();
      await simulateContextRanking({
        processName: "chrome.exe",
        explicitDomain: "garantibbva.com.tr",
      });
      await pasteItem({ noteId: "note-77", text: "Test Not", isSensitive: false });

      expect(calls[0]).toEqual({
        cmd: "paste_item",
        args: {
          input: {
            text: "",
            useLiveClipboard: false,
            sessionItemId: null,
            storageItemId: "db-clip-42",
            noteId: null,
            isSensitive: true,
            suffix: "none",
            plainTextOnly: null,
          },
        },
      });
      expect(calls[1]).toEqual({
        cmd: "storage_search_clips",
        args: {
          query: "fatura",
          contentType: "iban",
          pinnedOnly: true,
          limit: 18,
        },
      });
      expect(calls[2]).toEqual({
        cmd: "storage_delete_clip",
        args: {
          id: "db-clip-42",
          wipeMatchingClipboard: true,
        },
      });
      expect(calls[3]).toEqual({
        cmd: "storage_copy_clip_to_clipboard",
        args: { id: "db-img-99" },
      });
      expect(calls[4]).toEqual({
        cmd: "copy_sensitive_text_to_clipboard",
        args: { text: "AAAA1111-BBBB2222" },
      });
      expect(calls[5]).toEqual({ cmd: "get_ocr_telemetry", args: {} });
      expect(calls[6]).toEqual({
        cmd: "update_ocr_config",
        args: {
          config: {
            enabled: true,
            preferredLanguage: "tr-TR",
            autoInvertDark: true,
            upscaleSmallRegions: true,
            defaultMode: "tableTsv",
            snipAutoPaste: false,
          },
        },
      });
      expect(calls[7]).toEqual({ cmd: "run_ocr_for_clip", args: { id: "db-img-99" } });
      expect(calls[8]).toEqual({
        cmd: "paste_clip_ocr_text",
        args: { id: "db-img-99", mode: "table", entityValue: "TR330006" },
      });
      expect(calls[9]).toEqual({
        cmd: "copy_clip_ocr_text",
        args: { id: "db-img-99", mode: "paragraph", entityValue: null },
      });
      expect(calls[10]).toEqual({ cmd: "trigger_ocr_snip", args: {} });
      expect(calls[11]).toEqual({ cmd: "open_windows_language_settings", args: {} });
      expect(calls[12]).toEqual({ cmd: "get_context_recommendations", args: {} });
      expect(calls[13]).toEqual({ cmd: "get_context_telemetry", args: {} });
      expect(calls[14]).toEqual({
        cmd: "update_context_config",
        args: {
          config: {
            enabled: true,
            enableBrowserOmniboxUia: true,
            enableSelfLearning: true,
            enableOcrSynergy: true,
            enableChatSecretGuard: true,
            halfLifeDays: 14,
            maxRecommendations: 5,
          },
        },
      });
      expect(calls[15]).toEqual({
        cmd: "forget_context_recommendation",
        args: { itemType: "clipboard", itemId: "db-clip-42" },
      });
      expect(calls[16]).toEqual({ cmd: "reset_context_learning", args: {} });
      expect(calls[17]).toEqual({
        cmd: "simulate_context_ranking",
        args: {
          input: { processName: "chrome.exe", explicitDomain: "garantibbva.com.tr" },
        },
      });
      expect(calls[18]).toEqual({
        cmd: "paste_item",
        args: {
          input: {
            text: "Test Not",
            useLiveClipboard: false,
            sessionItemId: null,
            storageItemId: null,
            noteId: "note-77",
            isSensitive: false,
            suffix: "none",
            plainTextOnly: null,
          },
        },
      });
    } finally {
      delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    }
  });

  it("FAZ-06 OCR IPC wrappers work safely in browser preview mode", async () => {
    const tel = await getOcrTelemetry();
    expect(tel.config.preferredLanguage).toBe("tr-TR");
    const updated = await updateOcrConfig({ ...tel.config, autoInvertDark: false });
    expect(updated.config.autoInvertDark).toBe(false);
    const payload = await runOcrForClip("img-1");
    expect(payload.encryptedEmpty).toBe(true);
    const pasted = await pasteClipOcrText("img-1", "default");
    expect(pasted.success).toBe(true);
    expect(await copyClipOcrText("img-1", "default")).toBe(true);
    const snip = await triggerOcrSnip();
    expect(snip.cancelled).toBe(true);
    await expect(openWindowsLanguageSettings()).resolves.toBeUndefined();
  });

  it("FAZ-07 context ranking, telemetry, config, forget, reset, and simulator wrappers work cleanly", async () => {
    const recs = await getContextRecommendations();
    expect(recs.snapshot.intent).toBe("iban");
    expect(recs.snapshot.domain).toBe("garantibbva.com.tr");
    expect(recs.recommended.length).toBeGreaterThanOrEqual(2);

    const tel = await getContextTelemetry();
    expect(tel.providerIds).toContain("tr_finance_form");
    const updated = await updateContextConfig({ ...tel.config, halfLifeDays: 14 });
    expect(updated.config.halfLifeDays).toBe(14);

    const simChat = await simulateContextRanking({
      processName: "whatsapp.exe",
      fieldKind: "chatInput",
    });
    expect(simChat.snapshot.intent).toBe("chat");
    expect(simChat.blockedSecretCount).toBe(1);

    const simCode = await simulateContextRanking({
      processName: "code.exe",
      fieldKind: "codeEditor",
    });
    expect(simCode.snapshot.intent).toBe("code");

    const simOtp = await simulateContextRanking({
      processName: "firefox.exe",
      fieldKind: "otp2fa",
    });
    expect(simOtp.snapshot.intent).toBe("otp2fa");
    expect(simOtp.lockedMatchHint).toContain("Kasa Kilitli");

    expect(await forgetContextRecommendation("clipboard", "preview-iban-1")).toBe(1);
    expect(await resetContextLearning()).toBe(6);
  });

  it("FAZ-08 Notes, TOTP, StickySession, Unified Search, and Theme Chrome IPC wrappers work cleanly", async () => {
    const notes = await notesListAll();
    expect(notes.length).toBeGreaterThanOrEqual(2);
    expect(await notesCreateFromTemplate("bank_iban")).toContain("bank_iban");
    expect((await queueRunTabChain({ noteId: "preview-note-bank" })).completedAll).toBe(true);
    expect(await notesToggleBlockChecked("preview-blk-t2", true)).toBe(true);

    const uni = await storageUnifiedSearch("GitHub");
    expect(uni.totp.length).toBeGreaterThanOrEqual(1);

    const live = await totpListLive();
    expect(live.length).toBeGreaterThanOrEqual(2);
    expect((await totpGetConfig()).preferNextCodeUnder3s).toBe(true);
    expect((await totpPasteCode("preview-totp-github")).success).toBe(true);

    const sess = await stickySessionStart("preview-note-bank", "preview-blk-iban");
    expect(sess.active).toBe(true);
    expect((await stickySessionSetOpenEverywhere(true)).openEverywhere).toBe(true);

    const calls: { cmd: string; args: unknown }[] = [];
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {
      invoke: async (cmd: string, args: unknown) => {
        calls.push({ cmd, args });
        return [];
      },
    };
    try {
      await totpImportText("otpauth://totp/Test:a@b.c?secret=JBSWY3DPEHPK3PXP");
      await stickySessionGet();
      await setWindowThemeChrome(true);
      await totpCopyCode("totp-1");
      await setStudioCaptureShield(true);
      const rawQr = new Uint8Array([137, 80, 78, 71]);
      await totpImportFromImageBytes(rawQr);
      expect(calls[0]).toEqual({
        cmd: "totp_import_text",
        args: {
          raw: "otpauth://totp/Test:a@b.c?secret=JBSWY3DPEHPK3PXP",
          fallbackIssuer: null,
          fallbackAccount: null,
        },
      });
      expect(calls[1]).toEqual({ cmd: "sticky_session_get", args: {} });
      expect(calls[2]).toEqual({ cmd: "set_window_theme_chrome", args: { dark: true } });
      expect(calls[3]).toEqual({ cmd: "totp_copy_code", args: { id: "totp-1" } });
      expect(calls[4]).toEqual({ cmd: "set_studio_capture_shield", args: { enabled: true } });
      expect(calls[5]).toEqual({ cmd: "totp_import_from_image_bytes", args: rawQr });
    } finally {
      delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    }
    expect(await totpCopyCode("preview-totp-github")).toBe(30);
    expect(await setStudioCaptureShield(true)).toBe(true);
  });

  it("FAZ-09 Transforms, Polish, TextSurgeon, TemplateVars, QuickActions IPC wrappers and client helpers work", async () => {
    const state = await transformsGetState();
    expect(state.transforms.length).toBe(29);
    expect(state.pipelines.length).toBe(3);

    // Exercise ALL 29 preview transforms
    for (const tr of state.transforms) {
      const out = await transformsApply(tr.id, "merhaba panom https://a.com?utm_source=x");
      expect(out.transformId).toBe(tr.id);
    }
    const upper = await transformsApply("upper_tr", "istanbul");
    expect(upper.text).toBe("İSTANBUL");
    expect(upper.changed).toBe(true);

    const piped = await transformsApplyPipeline(
      ["url_clean_tracking", "upper_tr"],
      "https://panom.tr/sayfa?utm_source=ig",
    );
    expect(piped.text).toBe("HTTPS://PANOM.TR/SAYFA");

    expect(suggestClientTransforms("https://panom.tr?utm_source=x").map((d) => d.id)).toContain(
      "url_clean_tracking",
    );
    expect(
      extractClientTemplatePrompts("Sayın {{girdi:Müşteri}} / {{GİRDİ:MÜŞTERİ}} / {{girdi:Tutar}}"),
    ).toEqual(["Müşteri", "Tutar"]);

    const wrapped = await transformsApplyWrap("merhaba panom dünyası", 8, 13, "singleQuote", true);
    expect(wrapped.text).toBe("merhaba 'panom' dünyası");

    const tpl = await transformsPreviewTemplate(
      "Sayın {{girdi:Müşteri}} {{bugün}} {{yarın}} {{tarih:YYYY-MM-DD+7g}} {{uuid7}} {{rastgele_sifre:12}} {{totp:GitHub}}",
      { Müşteri: "Ali" },
    );
    expect(tpl.text).toContain("Sayın Ali");
    expect(tpl.isSensitive).toBe(true);
    expect(tpl.resolvedVarCount).toBe(7);

    const cap = await transformsCaptureSelectionNow(true);
    expect(cap.method).toBe("uiaTextPattern");
    const qaSess = await transformsGetQuickActionsSession();
    expect(qaSess.active).toBe(true);

    const rw = await transformsRewriteInPlace("yeni metin", true);
    expect(rw.success).toBe(true);
    const undo = await transformsUndoInPlace();
    expect(undo.success).toBe(true);

    expect((await transformsPolishText("a   b")).text).toBe("A b");
    expect((await transformsCheckSpelling("test")).available).toBe(false);
    expect((await transformsSuggest("https://a.com?utm_source=1")).length).toBeGreaterThanOrEqual(
      1,
    );
    expect(await transformsExtractTemplatePrompts("{{girdi:Ad}}")).toEqual(["Ad"]);
    expect((await transformsPasteTransformed("abc", "upper_tr", false, "tab")).suffix).toBe("tab");
    expect(await transformsCopyClean("saf", false)).toBe(3);
    expect(await transformsSaveQuickNote("not", "başlık", "notepad.exe")).toContain(
      "note-preview-",
    );
    expect((await transformsUpdateConfig(state.config)).spellLanguage).toBe("tr-TR");
    await transformsCloseQuickActions();

    // Verify ALL 18 Tauri transforms_* IPC command names & payloads
    const calls: { cmd: string; args: unknown }[] = [];
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {
      invoke: async (cmd: string, args: unknown) => {
        calls.push({ cmd, args });
        return { success: true };
      },
    };
    try {
      await pasteItem({
        text: "Sayın {{girdi:Ad}}",
        templateInputs: { Ad: "Ayşe" },
      });
      await transformsGetState();
      await transformsUpdateConfig({ ...state.config, enableSmartSuggestions: false });
      await transformsApply("polish", "test");
      await transformsApplyPipeline(["pdf_join", "polish"], "a\nb");
      await transformsSuggest("test");
      await transformsPolishText("test");
      await transformsCheckSpelling("test", "tr-TR");
      await transformsApplyWrap("test", 0, 4, "singleQuote", true);
      await transformsExtractTemplatePrompts("{{girdi:Ad}}");
      await transformsPreviewTemplate("{{bugün}}", { Ad: "X" });
      await transformsCaptureSelectionNow(true);
      await transformsGetQuickActionsSession();
      await transformsCloseQuickActions();
      await transformsCopyClean("temiz", false);
      await transformsSaveQuickNote("icerik", "baslik", "notepad.exe");
      await transformsPasteTransformed("abc", "upper_tr", true, "enter", true);
      await transformsRewriteInPlace("yeni", true);
      await transformsUndoInPlace();

      expect(calls[0]).toEqual({
        cmd: "paste_item",
        args: {
          input: {
            text: "Sayın {{girdi:Ad}}",
            useLiveClipboard: false,
            sessionItemId: null,
            storageItemId: null,
            noteId: null,
            isSensitive: false,
            suffix: "none",
            plainTextOnly: null,
            templateInputs: { Ad: "Ayşe" },
          },
        },
      });
      expect(calls.slice(1).map((c) => c.cmd)).toEqual([
        "transforms_get_state",
        "transforms_update_config",
        "transforms_apply",
        "transforms_apply_pipeline",
        "transforms_suggest",
        "transforms_polish_text",
        "transforms_check_spelling",
        "transforms_apply_wrap",
        "transforms_extract_template_prompts",
        "transforms_preview_template",
        "transforms_capture_selection_now",
        "transforms_get_quick_actions_session",
        "transforms_close_quick_actions",
        "transforms_copy_clean",
        "transforms_save_quick_note",
        "transforms_paste_transformed",
        "transforms_rewrite_in_place",
        "transforms_undo_in_place",
      ]);
      expect(calls[8]).toEqual({
        cmd: "transforms_apply_wrap",
        args: {
          text: "test",
          selStartChar: 0,
          selEndChar: 4,
          wrapType: "singleQuote",
          utf16Offsets: true,
        },
      });
      expect(calls[16]).toEqual({
        cmd: "transforms_paste_transformed",
        args: {
          text: "abc",
          transformId: "upper_tr",
          isSensitive: true,
          suffix: "enter",
          useLiveClipboard: true,
        },
      });
    } finally {
      delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    }
  });

  it("handles FAZ-10 security state, TPM/Hello lifecycle, and 3+1 lock commands cleanly (preview + Tauri)", async () => {
    const init = await securityGetState();
    expect(init.config.shieldMode).toBe("always");
    expect(init.helloHardware.backingMode).toBe("tpm_oaep");

    const updated = await securityUpdateConfig({
      ...init.config,
      shieldMode: "autoMeeting",
      startPopupBlurred: true,
    });
    expect(updated.config.shieldMode).toBe("autoMeeting");
    // No active meeting app in preview baseline => shield stays inactive in autoMeeting mode
    expect(updated.shieldEffectiveActive).toBe(false);
    const alwaysOn = await securityUpdateConfig({
      ...updated.config,
      shieldMode: "always",
    });
    expect(alwaysOn.shieldEffectiveActive).toBe(true);

    expect(await securityTogglePrivacyBlur(true)).toBe(true);
    const enabled = await vaultEnableWindowsHello(true);
    expect(enabled.config.helloEnabled).toBe(true);
    expect(enabled.helloConfiguredBacking).toBe("tpm_oaep");
    await vaultUnlockWithHello();
    const disabled = await vaultDisableWindowsHello();
    expect(disabled.config.helloEnabled).toBe(false);

    const panicked = await securityEmergencyPanicLock();
    expect(panicked.protectionCounts.lockedNotes).toBe(0);

    expect(await storageSetFolderLocked("f1", true)).toBe(1);
    expect(await storageSetNoteLocked("n1", true)).toBe(1);
    expect(await notesSetAllBlocksLocked("n1", true)).toBe(1);
    expect(await storageSetClipboardItemLocked("c1", true)).toBe(true);

    const calls: { cmd: string; args: unknown }[] = [];
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {
      invoke: async (cmd: string, args: unknown) => {
        calls.push({ cmd, args });
        return cmd === "security_toggle_privacy_blur" ? true : init;
      },
    };
    try {
      await securityGetState(true);
      await securityUpdateConfig(init.config);
      await securityTogglePrivacyBlur(false);
      await securityEmergencyPanicLock();
      await vaultEnableWindowsHello(true);
      await vaultDisableWindowsHello();
      await vaultUnlockWithHello();
      await storageSetFolderLocked("folder-9", true);
      await storageSetNoteLocked("note-9", false);
      await notesSetAllBlocksLocked("note-9", true);
      await storageSetClipboardItemLocked("clip-9", true);

      expect(calls.map((c) => c.cmd)).toEqual([
        "security_get_state",
        "security_update_config",
        "security_toggle_privacy_blur",
        "security_emergency_panic_lock",
        "vault_enable_windows_hello",
        "vault_disable_windows_hello",
        "vault_unlock_with_hello",
        "storage_set_folder_locked",
        "storage_set_note_locked",
        "notes_set_all_blocks_locked",
        "storage_set_clipboard_item_locked",
      ]);
      expect(calls[0]?.args).toEqual({ hasSensitiveVisible: true });
      expect(calls[7]?.args).toEqual({ folderId: "folder-9", locked: true });
      expect(calls[10]?.args).toEqual({ clipId: "clip-9", locked: true });
      expect(init.shieldOsAppliedOk).toBe(true);
      expect(init.hotkeyPrivacyBlurRegistered).toBe(true);
      expect(init.hotkeyPanicLockRegistered).toBe(true);
    } finally {
      delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    }
  });

  it("createPeekHold activates on primary button only, ignores right click, scopes suppression per card, and resets cleanly", () => {
    let now = 1000;
    const nowSpy = vi.spyOn(performance, "now").mockImplementation(() => now);
    const starts: string[] = [];
    let ends = 0;
    const peek = createPeekHold(
      () => true,
      (id) => starts.push(id),
      () => {
        ends += 1;
      },
    );

    // Non-primary mouse button does not trigger peek
    peek.onPointerDown({ button: 2 } as PointerEvent, "card-1");
    expect(starts).toEqual([]);
    expect(peek.shouldSuppressClick("card-1")).toBe(false);

    // Quick tap (<220ms) triggers peek but allows click-to-paste
    peek.onPointerDown({ button: 0 } as PointerEvent, "card-1");
    // Secondary button down/up mid-hold must not cancel active primary hold
    peek.onPointerDown({ button: 2 } as PointerEvent, "card-1");
    peek.onPointerUp({ button: 2 } as PointerEvent);
    now = 1080;
    peek.onPointerUp({ button: 0 } as PointerEvent);
    expect(starts).toEqual(["card-1"]);
    expect(ends).toBe(1);
    expect(peek.shouldSuppressClick("card-1")).toBe(false);

    // Long hold (>=220ms) suppresses trailing click ONLY for held card (C-10)
    now = 2000;
    peek.onPointerDown({ button: 0 } as PointerEvent, "card-1");
    now = 2260;
    peek.onPointerUp({ button: 0 } as PointerEvent);
    expect(peek.shouldSuppressClick("card-2")).toBe(false);
    // Once consumed/cleared, reset ensures clean baseline
    peek.onPointerDown({ button: 0 } as PointerEvent, "card-1");
    now = 2500;
    peek.onPointerUp({ button: 0 } as PointerEvent);
    expect(peek.shouldSuppressClick("card-1")).toBe(true);
    expect(peek.shouldSuppressClick("card-1")).toBe(false);

    peek.onPointerDown({ button: 0 } as PointerEvent, "card-1");
    now = 3260;
    peek.onPointerUp({ button: 0 } as PointerEvent);
    peek.reset();
    expect(peek.shouldSuppressClick("card-1")).toBe(false);

    nowSpy.mockRestore();
  });

  it("v1.15.4 IPC/PeekHold regressions: standardized errors, null arg for securityGetState, WhenVaultOrSecret preview, onBlur & cross-card suppression", async () => {
    // 1. Standardized error codes (C-04, H-02)
    expect(isVaultLockedError({ code: "E_VAULT_LOCKED" })).toBe(true);
    expect(isVaultLockedError({ code: "VaultLocked" })).toBe(true);
    expect(isVaultLockedError("E_VAULT_NOT_CONFIGURED")).toBe(false);
    expect(isVaultNotConfiguredError({ code: "E_VAULT_NOT_CONFIGURED" })).toBe(true);

    // 2. securityGetState() sends null when arg omitted & preview WhenVaultOrSecret computes properly (C-01, D-05)
    const calls: { cmd: string; args: Record<string, unknown> }[] = [];
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {
      invoke: async (cmd: string, args: Record<string, unknown>) => {
        calls.push({ cmd, args });
        return {
          config: {
            shieldMode: "whenVaultOrSecret",
            hideLockedCountsWhenLocked: true,
            startPopupBlurred: false,
            useSystemIdleLock: true,
            helloEnabled: false,
            helloReauthPolicy: "session",
            panicClearWinHistory: true,
          },
          privacyBlurActive: false,
          shieldEffectiveActive: false,
          shieldOsAppliedOk: true,
          monitorFallbackUsed: false,
          windowsBuild: 22631,
          activeMeetingApps: [],
          systemIdleSecs: 1,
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
          protectionCounts: { lockedFolders: 0, lockedNotes: 0, lockedBlocks: 0, lockedClips: 0 },
        };
      },
    };
    try {
      await securityGetState();
      expect(calls[0]?.args).toEqual({ hasSensitiveVisible: null });
    } finally {
      delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    }

    const baseSnap = await securityGetState(false);
    await securityUpdateConfig({ ...baseSnap.config, shieldMode: "whenVaultOrSecret" });
    const hiddenSnap = await securityGetState(false);
    expect(hiddenSnap.shieldEffectiveActive).toBe(false);
    const sensSnap = await securityGetState(true);
    expect(sensSnap.shieldEffectiveActive).toBe(true);

    // 3. PeekHold onBlur() & sibling suppression isolation (C-05, C-10)
    let now = 5000;
    const nowSpy = vi.spyOn(performance, "now").mockImplementation(() => now);
    const starts: string[] = [];
    let ends = 0;
    const peek = createPeekHold(
      () => true,
      (id) => starts.push(id),
      () => {
        ends += 1;
      },
    );
    peek.onPointerDown({ button: 0 } as PointerEvent, "card-A");
    now = 5300;
    peek.onPointerUp({ button: 0 } as PointerEvent);
    // Querying another card must NOT consume card-A's trailing click suppression!
    expect(peek.shouldSuppressClick("card-B")).toBe(false);
    expect(peek.shouldSuppressClick("card-A")).toBe(true);
    expect(peek.shouldSuppressClick("card-A")).toBe(false);

    // onBlur cleanly stops active peek without falsely suppressing future clicks
    peek.onPointerDown({ button: 0 } as PointerEvent, "card-C");
    now = 5700;
    peek.onBlur();
    expect(ends).toBe(2);
    expect(peek.shouldSuppressClick("card-C")).toBe(false);
    peek.onPointerUp({ button: 0 } as PointerEvent);
    expect(ends).toBe(2);
    expect(peek.shouldSuppressClick("card-C")).toBe(false);
    nowSpy.mockRestore();
  });

  it("handles FAZ-11 PasteQueue lifecycle, FIFO clips, domain hint, preflight error parser, and Tauri IPC bindings", async () => {
    expect(parseTemplatePromptsRequiredError("TEMPLATE_PROMPTS_REQUIRED:Hesap No|OTP")).toEqual([
      "Hesap No",
      "OTP",
    ]);
    expect(parseTemplatePromptsRequiredError(new Error("İlgisiz hata"))).toBeNull();

    const hint = await queueGetDomainHint();
    expect(hint?.domain).toBe("garantibbva.com.tr");
    expect(hint?.noteId).toBe("preview-note-bank");

    const started = await queueStartFromClips(undefined, 3);
    expect(started.active).toBe(true);
    expect(started.total).toBe(3);
    expect(started.steps[2]?.isSensitive).toBe(true);
    expect(started.steps[2]?.maskedPreview).toBe("•••••• (Gizli)");

    const pasted = await queuePasteNext("tab");
    expect(pasted.success).toBe(true);
    const afterPaste = await queueGetState();
    expect(afterPaste.completedCount).toBe(1);
    expect(afterPaste.canUndoLastStep).toBe(true);

    const afterUndo = await queueStepPrev(true);
    expect(afterUndo.completedCount).toBe(0);
    expect(afterUndo.currentIndex).toBe(0);

    const skipped = await queueStepSkip();
    expect(skipped.steps[0]?.status).toBe("skipped");
    const jumped = await queueJumpTo(2);
    expect(jumped.currentIndex).toBe(2);
    const paused = await queueTogglePause();
    expect(paused.paused).toBe(true);
    const cancelled = await queueCancel();
    expect(cancelled.active).toBe(false);

    const noteQueued = await queueStartFromNote({
      noteId: "preview-note-bank",
      flowOverrides: [
        {
          blockId: "preview-blk-iban",
          flow: { kind: "enter" },
          selectAllFirst: true,
          pasteMode: "typeUtf16",
        },
      ],
    });
    expect(noteQueued.total).toBe(2);
    expect(noteQueued.steps[0]?.flowHint).toContain("UTF-16");
    expect(noteQueued.steps[0]?.flowHint).toContain("Ctrl+A");
    expect(noteQueued.steps[0]?.flowHint).toContain("Enter");
    expect(noteQueued.steps[0]?.maskedPreview).not.toContain("{{");

    const clampedLow = await queueStartFromClips(undefined, 1);
    expect(clampedLow.total).toBe(2);
    const step1 = await queuePasteNext();
    expect(step1.success).toBe(true);
    const step2 = await queuePasteNext();
    expect(step2.success).toBe(true);
    const doneState = await queueGetState();
    expect(doneState.active).toBe(false);
    expect(doneState.total).toBe(0);

    const chainRes = await queueRunTabChain({ noteId: "preview-note-bank" });
    expect(chainRes.completedAll).toBe(true);
    expect(chainRes.stepsExecuted).toBe(2);

    await queueResizeHud(268);

    const calls: { cmd: string; args: unknown }[] = [];
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {
      invoke: async (cmd: string, args: unknown) => {
        calls.push({ cmd, args });
        if (cmd === "queue_paste_next") {
          return pasted;
        }
        if (cmd === "queue_run_tab_chain") {
          return chainRes;
        }
        if (cmd === "queue_get_domain_hint") {
          return hint;
        }
        return started;
      },
    };
    try {
      await queueGetState();
      await queueGetDomainHint();
      await queueStartFromNote({ noteId: "n-1", templateInputs: { Kod: "1234" } });
      await queueStartFromClips(["c1", "c2"], 2);
      await queuePasteNext("enter");
      await queueStepPrev(true);
      await queueStepSkip();
      await queueJumpTo(1);
      await queueTogglePause();
      await queueCancel();
      await queueRunTabChain({ noteId: "n-1", delayMs: 45 });
      await queueResizeHud(312.6);

      expect(calls.map((c) => c.cmd)).toEqual([
        "queue_get_state",
        "queue_get_domain_hint",
        "queue_start_from_note",
        "queue_start_from_clips",
        "queue_paste_next",
        "queue_step_prev",
        "queue_step_skip",
        "queue_jump_to",
        "queue_toggle_pause",
        "queue_cancel",
        "queue_run_tab_chain",
        "queue_resize_hud",
      ]);
      expect(calls[11]?.args).toEqual({ height: 312.6 });
      expect(calls[2]?.args).toEqual({
        noteId: "n-1",
        templateInputs: { Kod: "1234" },
        flowOverrides: null,
      });
      expect(calls[5]?.args).toEqual({ undoCtrlZ: true });
      expect(calls[7]?.args).toEqual({ index: 1 });
      expect(calls[10]?.args).toEqual({
        noteId: "n-1",
        templateInputs: null,
        flowOverrides: null,
        delayMs: 45,
        stepSeparator: null,
      });
    } finally {
      delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    }
  });

  it("handles FAZ-12 Inline Snippets CRUD, Sandbox, Config, JSON Import/Export, Picker Session, and Tauri IPC bindings", async () => {
    const initial = await snippetsList();
    expect(initial.length).toBeGreaterThanOrEqual(3);

    await expect(
      snippetsUpsert({ trigger: "x", title: "Bad", expansion: "abc" }),
    ).rejects.toThrow();

    const addedId = await snippetsUpsert({
      trigger: ";test",
      title: "Test",
      expansion: "Merhaba {{imleç}}!",
      pasteMode: "uiaValue",
    });
    expect(addedId).toBeTruthy();
    await snippetsSetEnabled(addedId, false);
    await snippetsSetLocked(addedId, true);
    const exported = await snippetsExportJson(false);
    expect(exported).not.toContain("PIN: 4411");
    const parsedExport = JSON.parse(exported) as Array<Record<string, unknown>>;
    expect(parsedExport[0]?.id).toBeNull();
    await snippetsDelete(addedId);

    await expect(snippetsImportJson('{"not":"array"}')).rejects.toThrow();

    const domainMiss = await snippetsSandboxTest({ typedText: ";iban " });
    expect(domainMiss.matched).toBe(false);
    const domainHit = await snippetsSandboxTest({
      typedText: ";iban ",
      domain: "sub.garantibbva.com.tr",
    });
    expect(domainHit.matched).toBe(true);
    expect(domainHit.outputText).toContain("TR33 0006");

    const sandbox = await snippetsSandboxTest({ typedText: ";imza " });
    expect(sandbox.matched).toBe(true);
    expect(sandbox.trigger).toBe(";imza");
    expect(sandbox.cursorPos).not.toBeNull();

    const state = await snippetsGetState();
    expect(state.enabled).toBe(true);
    const updatedCfg = await snippetsUpdateConfig({
      enabled: true,
      autoUndoOnBackspace: false,
      preferShiftLeftInBrowsers: true,
    });
    expect(updatedCfg.config.autoUndoOnBackspace).toBe(false);

    const picker = await snippetsPickerGetSession();
    expect(picker.active).toBe(true);
    expect(picker.trailingChar).toBe(" ");
    expect(await snippetsPickerCommit("preview-snip-iban")).toBeNull();
    await snippetsPickerCancel();
    await snippetsPickerResize(240);
    await snippetsPickerSetPromptFocus(true);

    const calls: { cmd: string; args: unknown }[] = [];
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {
      invoke: async (cmd: string, args: unknown) => {
        calls.push({ cmd, args });
        if (cmd === "snippets_list") return initial;
        if (cmd === "snippets_upsert") return "s-1";
        if (cmd === "snippets_seed_defaults") return 3;
        if (cmd === "snippets_export_json") return "[]";
        if (cmd === "snippets_import_json") return 2;
        if (cmd === "snippets_get_state" || cmd === "snippets_update_config") return state;
        if (cmd === "snippets_sandbox_test") return sandbox;
        if (cmd === "snippets_picker_get_session") return picker;
        return null;
      },
    };
    try {
      await snippetsList();
      await snippetsUpsert({ trigger: ";ep", title: "Posta", expansion: "a@b.c" });
      await snippetsSetEnabled("s-1", false);
      await snippetsSetLocked("s-1", true);
      await snippetsDelete("s-1");
      await snippetsSeedDefaults();
      await snippetsExportJson(true);
      await snippetsImportJson("[]");
      await snippetsGetState();
      await snippetsUpdateConfig(updatedCfg.config);
      await snippetsSandboxTest({ typedText: ";ep ", domain: "b.c" });
      await snippetsPickerGetSession();
      await snippetsPickerCommit("s-1", { Ad: "Ali" });
      await snippetsPickerCancel();
      await snippetsPickerResize(260);
      await snippetsPickerSetPromptFocus(false);

      expect(calls.map((c) => c.cmd)).toEqual([
        "snippets_list",
        "snippets_upsert",
        "snippets_set_enabled",
        "snippets_set_locked",
        "snippets_delete",
        "snippets_seed_defaults",
        "snippets_export_json",
        "snippets_import_json",
        "snippets_get_state",
        "snippets_update_config",
        "snippets_sandbox_test",
        "snippets_picker_get_session",
        "snippets_picker_commit",
        "snippets_picker_cancel",
        "snippets_picker_resize",
        "snippets_picker_set_prompt_focus",
      ]);
      expect(calls[1]?.args).toEqual({
        input: { trigger: ";ep", title: "Posta", expansion: "a@b.c" },
      });
      expect(calls[10]?.args).toEqual({
        typedText: ";ep ",
        domain: "b.c",
        processName: null,
        inputs: null,
      });
      expect(calls[12]?.args).toEqual({ snippetId: "s-1", inputs: { Ad: "Ali" } });
      expect(calls[14]?.args).toEqual({ logicalHeight: 260 });
      expect(calls[15]?.args).toEqual({ enabled: false });
    } finally {
      delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    }
  });

  it("handles FAZ-13 Android Panom sync lifecycle in preview mode and invokes all 18 Tauri sync_* commands", async () => {
    const initTel = await syncGetState();
    expect(initTel.status).toBe("connectedLan");
    expect(initTel.latestHandoff?.fromPeer).toBe("Pixel Android Panom");

    const parsedLan = await syncParsePairingInput("http://192.168.1.77:8443/?pin=998877");
    expect(parsedLan.transportKind).toBe("lanPortal");
    expect(parsedLan.hasPin).toBe(true);

    const parsedCloud = await syncParsePairingInput(
      "https://bridge.example.workers.dev/b/RoomAbcd123456#k=AAAA",
    );
    expect(parsedCloud.transportKind).toBe("cloudflareWs");
    expect(parsedCloud.roomId).toBe("RoomAbcd123456");
    expect(parsedCloud.hasRoomKey).toBe(true);

    const parsedScheme = await syncParsePairingInput(
      "panom-sync://pair?lan=http%3A%2F%2F192.168.1.99%3A8443&cloud=https%3A%2F%2Fbridge.example.workers.dev%2Fb%2FRoomAbcd123456%23k%3DAAAA&name=S24",
    );
    expect(parsedScheme.name).toBe("S24");
    expect(parsedScheme.endpointUrl).toBe("http://192.168.1.99:8443");
    expect(parsedScheme.roomId).toBe("RoomAbcd123456");

    const paired = await syncPairAndConnect({
      rawInput: "http://192.168.1.77:8443/?pin=998877",
      name: "Test Pixel",
      protectWithVault: true,
    });
    expect(paired.peerId).toContain("preview-peer-");
    expect(paired.telemetry.status).toBe("connectedLan");

    const peers = await syncListPeers();
    expect(peers.some((p) => p.id === paired.peerId && p.keyScope === "vault_dek")).toBe(true);

    const qrPaired = await syncPairFromClipboardQr();
    expect(qrPaired.telemetry.activePeerName).toBe("Pano QR Android");

    const mdns = await syncDiscoverLanPeers();
    expect(mdns.length).toBeGreaterThanOrEqual(1);

    const svg = await syncGeneratePairingQrSvg("http://192.168.1.77:8443");
    expect(svg).toContain("<svg");

    const pushed = await syncPushToPhone("Merhaba Telefon", true, "Not Başlığı");
    expect(pushed.sentClipboardCount).toBeGreaterThanOrEqual(2);

    await syncSendPhoneAction("ring", "PANOM-PC");
    const remote = await syncFetchRemoteState();
    expect(remote.notes.length).toBeGreaterThanOrEqual(1);

    await syncHandoffAction("dismiss");
    expect((await syncGetState()).latestHandoff).toBeNull();

    await syncConnectPeer("preview-android-1");
    expect((await syncDisconnect()).status).toBe("disconnected");
    await syncDeletePeer(paired.peerId);
    await syncDeletePeer(qrPaired.peerId);
    await syncConnectPeer("preview-android-1");
    await syncUpdateConfig({ ...initTel.config, autoWriteIncomingClipboard: true });
    expect((await syncGetState()).config.autoWriteIncomingClipboard).toBe(true);
    await syncUpdateConfig(initTel.config);

    // Verify all 15 Tauri invoke names & arguments
    const calls: { cmd: string; args: unknown }[] = [];
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {
      invoke: async (cmd: string, args: unknown) => {
        calls.push({ cmd, args });
        if (cmd === "sync_list_peers" || cmd === "sync_discover_lan_peers") return [];
        if (cmd === "sync_generate_pairing_qr_svg") return "<svg/>";
        if (cmd === "sync_parse_pairing_input") return parsedLan;
        if (cmd === "sync_pair_and_connect" || cmd === "sync_pair_from_clipboard_qr") return paired;
        if (cmd === "sync_fetch_remote_state") return remote;
        return initTel;
      },
    };
    try {
      await syncGetState();
      await syncUpdateConfig(initTel.config);
      await syncListPeers();
      await syncParsePairingInput("http://192.168.1.42:8443");
      await syncPairAndConnect({
        rawInput: "http://192.168.1.42:8443",
        name: "P1",
        pin: "123456",
        protectWithVault: true,
        autoConnect: true,
      });
      await syncPairFromClipboardQr({ protectWithVault: false, autoConnect: true });
      await syncConnectPeer("p1");
      await syncDisconnect();
      await syncDeletePeer("p1");
      await syncDiscoverLanPeers();
      await syncGeneratePairingQrSvg("http://192.168.1.42:8443");
      await syncPushToPhone("Merhaba", true, "Başlık");
      await syncSendPhoneAction("ring", "PC");
      await syncFetchRemoteState();
      await syncHandoffAction("paste", "tab", true);
      await syncUnlockRemoteVault("123456");
      await syncFetchRemoteQueue();
      await syncPushQueueToPhone(["Q1", "Q2"]);

      expect(calls.map((c) => c.cmd)).toEqual([
        "sync_get_state",
        "sync_update_config",
        "sync_list_peers",
        "sync_parse_pairing_input",
        "sync_pair_and_connect",
        "sync_pair_from_clipboard_qr",
        "sync_connect_peer",
        "sync_disconnect",
        "sync_delete_peer",
        "sync_discover_lan_peers",
        "sync_generate_pairing_qr_svg",
        "sync_push_to_phone",
        "sync_send_phone_action",
        "sync_fetch_remote_state",
        "sync_handoff_action",
        "sync_unlock_remote_vault",
        "sync_fetch_remote_queue",
        "sync_push_queue_to_phone",
      ]);
      expect(calls[11]?.args).toEqual({ text: "Merhaba", saveAsNote: true, title: "Başlık" });
      expect(calls[12]?.args).toEqual({ actionType: "ring", value: "PC" });
      expect(calls[14]?.args).toEqual({ action: "paste", suffix: "tab", plainTextOnly: true });
      expect(calls[15]?.args).toEqual({ pin: "123456" });
      expect(calls[17]?.args).toEqual({ texts: ["Q1", "Q2"] });
    } finally {
      delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    }
  });

  it("supports FAZ-14 system settings, profiles, app_rules, and Tauri IPC calls", async () => {
    const ipc = await import("./ipc");
    const st = await ipc.systemGetState();
    expect(st.activeProfileId).toBe("all");
    expect(st.profiles.some((p) => p.id === "work")).toBe(true);
    expect(st.appRules.some((r) => r.processName === "windowsterminal.exe")).toBe(true);

    const savedApp = await ipc.systemUpdateAppearance({
      ...st.appearance,
      theme: "dark",
      backdrop: "acrylic",
      opacity: 0.4,
      autostartMinimized: true,
    });
    expect(savedApp.opacity).toBe(0.65);
    expect(savedApp.autostartMinimized).toBe(true);

    await ipc.systemSetActiveProfile("work");
    const customProf = await ipc.systemUpsertProfile({
      id: "dev",
      name: "Dev",
      icon: "code",
      autoApps: ["code.exe"],
    });
    expect(customProf.id).toBe("dev");
    expect(await ipc.systemDeleteProfile("dev")).toBe(true);

    await ipc.systemUpsertAppRule({
      processName: "notepad.exe",
      blockTrigger: true,
      pasteMethod: "auto",
      autoProfileId: null,
      note: "Test",
      updatedAt: 0,
    });
    expect(await ipc.systemDeleteAppRule("notepad.exe")).toBe(true);
    expect(await ipc.systemSetInputPause(15)).toBe(true);
    expect(await ipc.systemSetInputPause(0)).toBe(false);

    const calls: { cmd: string; args?: unknown }[] = [];
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {
      invoke: async (cmd: string, args?: unknown) => {
        calls.push({ cmd, args });
        return cmd === "system_delete_profile" || cmd === "system_delete_app_rule" ? true : {};
      },
    };
    try {
      await ipc.systemGetState();
      await ipc.systemUpdateAppearance(savedApp);
      await ipc.systemSetActiveProfile("work");
      await ipc.systemUpsertProfile({ id: "qa", name: "QA", icon: "layers", autoApps: [] });
      await ipc.systemDeleteProfile("qa");
      await ipc.systemUpsertAppRule({
        processName: "wt.exe",
        blockTrigger: false,
        pasteMethod: "ctrl_shift_v",
        autoProfileId: "work",
        note: "",
        updatedAt: 0,
      });
      await ipc.systemDeleteAppRule("wt.exe");
      await ipc.systemSetInputPause(60);
      await ipc.systemSetItemProfile("note", "note-1", "work");
      await ipc.systemSetUiLocale("de");
      await ipc.systemTakePendingStudioTab();
      ipc.applyGlassOpacity(0.5);
      expect(document.documentElement.style.getPropertyValue("--glass-opacity")).toBe("0.65");

      expect(calls.map((c) => c.cmd)).toEqual([
        "system_get_state",
        "system_update_appearance",
        "system_set_active_profile",
        "system_upsert_profile",
        "system_delete_profile",
        "system_upsert_app_rule",
        "system_delete_app_rule",
        "system_set_input_pause",
        "system_set_item_profile",
        "system_set_ui_locale",
        "system_take_pending_studio_tab",
      ]);

      calls.length = 0;
      await ipc.releaseRunSecurityAudit();
      await ipc.releaseExportPanombackup("C:\\test.panombackup", "SecretPass!123");
      await ipc.releasePreviewPanombackup("C:\\test.panombackup", "SecretPass!123");
      await ipc.releaseRestorePanombackup("C:\\test.panombackup", "SecretPass!123", "merge");
      expect(calls.map((c) => c.cmd)).toEqual([
        "release_run_security_audit",
        "release_export_panombackup",
        "release_preview_panombackup",
        "release_restore_panombackup",
      ]);
    } finally {
      delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    }
  });
});
