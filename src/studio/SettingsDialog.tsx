import { createEffect, createSignal, For, onCleanup, Show } from "solid-js";
import { SfIcon } from "../components/icons/Icons";
import {
  activeLanguageInfo,
  detectedOsLang,
  getLanguageInfo,
  type LanguagePreference,
  languagePref,
  SUPPORTED_LANGUAGES,
  setLanguagePreference,
  type TranslationKey,
  t,
} from "../lib/i18n";
import {
  APP_VERSION,
  applyDocumentAppearance,
  applyGlassOpacity,
  type BackdropKind,
  type BackupFolderPreset,
  changeVaultPassword,
  checkLatestGithubRelease,
  type DensityMode,
  type FontScaleMode,
  formatIpcError,
  getStorageDiagnostics,
  type HotkeyBinding,
  type InputConfig,
  isTauriRuntime,
  type LongPressButtonMode,
  releaseExportPanombackup,
  releaseRestorePanombackup,
  releaseRunSecurityAudit,
  resizePopupWindow,
  type SecretGuardPolicy,
  type SecurityLeakAuditReport,
  type SystemAppearanceConfig,
  securityGetState,
  securityUpdateConfig,
  setStudioCaptureShield,
  snippetsDelete,
  snippetsSandboxTest,
  snippetsSeedDefaults,
  snippetsSetEnabled,
  snippetsUpsert,
  storageCreateBackup,
  storagePreviewRetentionPurge,
  storageRestoreBackup,
  storageRunQuotaSweep,
  systemCountAutoBackups,
  systemDefaultBackupDir,
  systemDetectBackupPresets,
  systemDockPopupEdge,
  systemPickBackupFile,
  systemPickBackupFolder,
  systemRunAutoBackupNow,
  systemSetAutoBackupPassword,
  systemUpdateAppearance,
  type TrayDoubleClickAction,
  vaultDisableWindowsHello,
  vaultEnableWindowsHello,
} from "../lib/ipc";
import { COLOR_PALETTES, type ColorPaletteId, type ThemeMode } from "../lib/theme";
import {
  autoSaveNotesEnabled,
  localAiConfig,
  saveLocalAiConfig,
  setAutoSaveNotesEnabled,
  setUiComplexityMode,
  type UiComplexityMode,
  uiComplexityMode,
} from "../lib/uxPrefs";
import { MigrationBackupSettings } from "./MigrationBackupSettings";
import { ShortcutsAdvancedSettings } from "./ShortcutsAdvancedSettings";
import { type SettingsTab, useStudio } from "./StudioContext";
import { SyncSettingsTab } from "./SyncSettingsTab";

const FORBIDDEN_CTRL_KEYS = new Set(["C", "V", "X", "A", "Z", "S"]);

const HOTKEY_KEYS = [
  "V",
  "SPACE",
  "A",
  "B",
  "C",
  "D",
  "E",
  "F",
  "G",
  "H",
  "I",
  "J",
  "K",
  "L",
  "M",
  "N",
  "O",
  "P",
  "Q",
  "R",
  "S",
  "T",
  "U",
  "W",
  "X",
  "Y",
  "Z",
  "0",
  "1",
  "2",
  "3",
  "4",
  "5",
  "6",
  "7",
  "8",
  "9",
];

const TABS: Array<{ id: SettingsTab; labelKey: TranslationKey; icon: string }> = [
  { id: "general", labelKey: "settings.tabGeneral", icon: "settings" },
  { id: "shortcuts", labelKey: "settings.tabShortcuts", icon: "keyboard" },
  { id: "snippets", labelKey: "settings.tabSnippets", icon: "bolt" },
  { id: "security", labelKey: "settings.tabSecurity", icon: "lock" },
  { id: "backup", labelKey: "settings.tabBackup", icon: "download" },
  { id: "sync", labelKey: "settings.tabSync", icon: "phone" },
];

export function SettingsDialog() {
  const s = useStudio();
  const [settingsSearch, setSettingsSearch] = createSignal("");
  let settingsContentEl: HTMLDivElement | undefined;

  const [hkMod, setHkMod] = createSignal<"alt" | "ctrl" | "alt+shift" | "ctrl+shift">("alt");
  const [hkKey, setHkKey] = createSignal("V");
  const [hkError, setHkError] = createSignal("");
  const [newBlacklistApp, setNewBlacklistApp] = createSignal("");

  const [newSnipTrigger, setNewSnipTrigger] = createSignal("");
  const [newSnipExpansion, setNewSnipExpansion] = createSignal("");
  const [sandboxInput, setSandboxInput] = createSignal("");
  const [sandboxResult, setSandboxResult] = createSignal<string | null>(null);
  const [quotaResult, setQuotaResult] = createSignal<{
    purged: number;
    evicted: number;
    kb: number;
  } | null>(null);
  const [auditReport, setAuditReport] = createSignal<SecurityLeakAuditReport | null>(null);
  const [auditRunning, setAuditRunning] = createSignal(false);

  const [curVaultPwd, setCurVaultPwd] = createSignal("");
  const [newVaultPwd, setNewVaultPwd] = createSignal("");

  const [manualBackupDir, setManualBackupDir] = createSignal("");
  const [backupPwd, setBackupPwd] = createSignal("");
  const [autoDirInput, setAutoDirInput] = createSignal(s.appearance().autoBackupDir || "");
  const [autoPwdInput, setAutoPwdInput] = createSignal("");
  const [autoBackupCount, setAutoBackupCount] = createSignal(0);
  const [opacityDraft, setOpacityDraft] = createSignal<number | null>(null);
  const [newIgnoredProc, setNewIgnoredProc] = createSignal("");
  const [retentionPreviewCount, setRetentionPreviewCount] = createSignal<number | null>(null);
  const [pendingRetentionDays, setPendingRetentionDays] = createSignal<number | null>(null);
  const [pendingRetentionCount, setPendingRetentionCount] = createSignal(0);
  const [secAutoLockMeeting, setSecAutoLockMeeting] = createSignal(false);
  const [backupPresets, setBackupPresets] = createSignal<BackupFolderPreset[]>([]);
  const [updateStatusMsg, setUpdateStatusMsg] = createSignal<string | null>(null);
  const [updateChecking, setUpdateChecking] = createSignal(false);

  const PALETTE_SWATCH_COLORS: Record<ColorPaletteId, string> = {
    sapphire: "#6366f1",
    emerald: "#10b981",
    amethyst: "#a855f7",
    amber: "#f59e0b",
    rose: "#f43f5e",
    cyan: "#06b6d4",
    slate: "#64748b",
    nord: "#88c0d0",
    obsidian: "#1d4ed8",
    aurora: "#14b8a6",
    sunset: "#f97316",
    lavender: "#8b5cf6",
    crimson: "#e11d48",
    forest: "#16a34a",
    gold: "#eab308",
    glacier: "#0284c7",
  };

  createEffect(() => {
    const tab = s.settingsTab();
    const open = s.settingsOpen();
    const days = s.storageConfig().unpinnedRetentionDays ?? null;
    if (!open || tab !== "backup") {
      setPendingRetentionDays(null);
      setRetentionPreviewCount(null);
      return;
    }
    void systemDetectBackupPresets()
      .then((list) => setBackupPresets(list))
      .catch(() => {});
    if (!manualBackupDir().trim()) {
      void systemDefaultBackupDir()
        .then((dir) => {
          if (dir && !manualBackupDir().trim()) setManualBackupDir(dir);
        })
        .catch(() => {});
    }
    const curAutoDir = (autoDirInput() || s.appearance().autoBackupDir || "").trim();
    if (curAutoDir) {
      void systemCountAutoBackups(curAutoDir)
        .then((cnt) => setAutoBackupCount(cnt))
        .catch(() => {});
    } else {
      setAutoBackupCount(0);
    }
    if (!days || days <= 0) {
      setRetentionPreviewCount(null);
      return;
    }
    let cancelled = false;
    void storagePreviewRetentionPurge(days)
      .then((cnt) => {
        if (!cancelled) setRetentionPreviewCount(cnt);
      })
      .catch(() => {
        if (!cancelled) setRetentionPreviewCount(null);
      });
    return () => {
      cancelled = true;
    };
  });

  let lastSyncedAutoDir = s.appearance().autoBackupDir || "";
  let holdMsTimer: ReturnType<typeof setTimeout> | undefined;
  let movePxTimer: ReturnType<typeof setTimeout> | undefined;

  onCleanup(() => {
    if (holdMsTimer) clearTimeout(holdMsTimer);
    if (movePxTimer) clearTimeout(movePxTimer);
  });

  const scheduleHoldMsSave = (val: number, immediate = false) => {
    if (holdMsTimer) {
      clearTimeout(holdMsTimer);
      holdMsTimer = undefined;
    }
    if (immediate) {
      void s.saveInputConfigPatch({ holdMs: val }, t("settings.inputSavedToast"));
      return;
    }
    holdMsTimer = setTimeout(() => {
      holdMsTimer = undefined;
      void s.saveInputConfigPatch({ holdMs: val }, t("settings.inputSavedToast"));
    }, 180);
  };

  const scheduleMovePxSave = (val: number, immediate = false) => {
    if (movePxTimer) {
      clearTimeout(movePxTimer);
      movePxTimer = undefined;
    }
    if (immediate) {
      void s.saveInputConfigPatch({ toleranceDip: val }, t("settings.inputSavedToast"));
      return;
    }
    movePxTimer = setTimeout(() => {
      movePxTimer = undefined;
      void s.saveInputConfigPatch({ toleranceDip: val }, t("settings.inputSavedToast"));
    }, 180);
  };

  createEffect(() => {
    const q = settingsSearch().trim().toLowerCase();
    void s.settingsTab();
    void s.settingsOpen();
    queueMicrotask(() => {
      const root = settingsContentEl;
      if (!root) return;
      const rows = root.querySelectorAll<HTMLElement>(".setting-row, .setting-stack");
      for (const row of rows) {
        if (!q) {
          row.style.display = "";
        } else {
          const text = (row.textContent || "").toLowerCase();
          row.style.display = text.includes(q) ? "" : "none";
        }
      }
      const groups = root.querySelectorAll<HTMLElement>(".settings-group");
      for (const group of groups) {
        const items = group.querySelectorAll<HTMLElement>(".setting-row, .setting-stack");
        if (!q || items.length === 0) {
          group.style.display = "";
          if (group.previousElementSibling?.classList.contains("settings-group-title")) {
            (group.previousElementSibling as HTMLElement).style.display = "";
          }
        } else {
          const anyVisible = Array.from(items).some((el) => el.style.display !== "none");
          group.style.display = anyVisible ? "" : "none";
          if (group.previousElementSibling?.classList.contains("settings-group-title")) {
            (group.previousElementSibling as HTMLElement).style.display = anyVisible ? "" : "none";
          }
        }
      }
    });
  });

  createEffect(() => {
    const hk = s.popupHotkey();
    setHkMod(
      hk.ctrl && hk.shift
        ? "ctrl+shift"
        : hk.alt && hk.shift
          ? "alt+shift"
          : hk.ctrl
            ? "ctrl"
            : "alt",
    );
    setHkKey(hk.key.toUpperCase() || "V");
  });

  createEffect(() => {
    if (s.settingsOpen()) {
      void securityGetState()
        .then((st) => setSecAutoLockMeeting(Boolean(st.config.autoLockVaultOnMeeting)))
        .catch(() => {});
    }
    if (s.settingsOpen() && isTauriRuntime()) {
      void getStorageDiagnostics()
        .then(() => s.refreshInputTelemetry())
        .catch(() => {});
    }
  });

  createEffect(() => {
    const nextDir = s.appearance().autoBackupDir || "";
    if (nextDir !== lastSyncedAutoDir) {
      lastSyncedAutoDir = nextDir;
      setAutoDirInput(nextDir);
    }
  });

  const isForbiddenCombo = (mod: string, key: string) =>
    mod === "ctrl" && FORBIDDEN_CTRL_KEYS.has(key.toUpperCase());

  const saveAppearancePatch = async (patch: Partial<SystemAppearanceConfig>) => {
    const prev = s.appearance();
    const next: SystemAppearanceConfig = { ...prev, ...patch };
    s.setAppearance(next);
    applyDocumentAppearance(next);
    try {
      const saved = await systemUpdateAppearance(next);
      s.setAppearance(saved);
      applyDocumentAppearance(saved);
      if (typeof patch.autostartMinimized === "boolean") {
        s.setAutostartOs(saved.autostartMinimized);
      }
      s.toast(t("settings.savedToast"));
    } catch (e) {
      s.setAppearance(prev);
      setOpacityDraft(null);
      applyDocumentAppearance(prev);
      s.toast(formatIpcError(e));
    }
  };

  const handleSaveHotkey = async () => {
    const mod = hkMod();
    const key = hkKey().toUpperCase();
    if (isForbiddenCombo(mod, key)) {
      setHkError(t("settings.hotkeyForbidden", { key }));
      return;
    }
    setHkError("");
    const binding: HotkeyBinding = {
      ctrl: mod === "ctrl" || mod === "ctrl+shift",
      alt: mod === "alt" || mod === "alt+shift",
      shift: mod === "alt+shift" || mod === "ctrl+shift",
      key,
    };
    const ok = await s.saveInputConfigPatch({ popupHotkey: binding });
    if (!ok) return;
    if (!s.hotkeyRegistered() && isTauriRuntime()) {
      setHkError(t("settings.hotkeyConflictErr"));
    } else {
      s.toast(t("settings.hotkeySaved", { combo: `${mod.toUpperCase()}+${key}` }));
    }
  };

  const handleSaveSecretClearSecs = async (secs: number) => {
    await s.savePasteConfigPatch(
      { secretClearSecs: secs },
      secs > 0 ? t("settings.secretClearToast", { secs }) : t("settings.secretClearOffToast"),
    );
  };

  return (
    <Show when={s.settingsOpen()}>
      <dialog
        open
        class="modal-backdrop"
        aria-label={t("settings.title")}
        onClick={(e) => {
          if (e.target === e.currentTarget) s.setSettingsOpen(false);
        }}
        onKeyDown={(e) => {
          if (e.key === "Escape") s.setSettingsOpen(false);
        }}
      >
        <div class="modal-dialog settings-modal">
          <div class="modal-header">
            <h2>{t("settings.title")}</h2>
            <button
              type="button"
              class="btn-icon"
              aria-label={t("settings.closeAria")}
              onClick={() => s.setSettingsOpen(false)}
            >
              <SfIcon name="closeX" size={15} />
            </button>
          </div>

          <div class="settings-shell">
            <nav class="settings-nav" aria-label={t("settings.navAria")}>
              <div style={{ padding: "0 4px 8px" }}>
                <input
                  type="search"
                  class="input"
                  style={{ width: "100%", "font-size": "12px", padding: "5px 8px" }}
                  placeholder={t("settings.searchPlaceholder")}
                  aria-label={t("settings.searchPlaceholder")}
                  value={settingsSearch()}
                  onInput={(e) => setSettingsSearch(e.currentTarget.value)}
                />
              </div>
              <For each={TABS}>
                {(tab) => (
                  <button
                    type="button"
                    class={`settings-tab-btn ${s.settingsTab() === tab.id ? "active" : ""}`}
                    onClick={() => s.setSettingsTab(tab.id)}
                  >
                    <SfIcon name={tab.icon} size={14} />
                    <span>{t(tab.labelKey)}</span>
                  </button>
                )}
              </For>
            </nav>

            <div class="settings-content" ref={settingsContentEl}>
              {/* 1. GENEL & GÖRÜNÜM */}
              <Show when={s.settingsTab() === "general"}>
                <div>
                  <h3 class="settings-group-title">{t("settings.groupAppearance")}</h3>
                  <div class="settings-group">
                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.langLabel")}</span>
                        <span class="setting-desc">{t("settings.langDesc")}</span>
                      </div>
                      <select
                        class="select"
                        aria-label={t("settings.langAria")}
                        value={languagePref()}
                        onChange={(e) => {
                          setLanguagePreference(e.currentTarget.value as LanguagePreference);
                          s.toast(t("settings.savedToast"));
                        }}
                      >
                        <option value="auto">
                          {t("settings.langAutoOption", {
                            lang: getLanguageInfo(detectedOsLang()).name,
                          })}
                        </option>
                        <For each={SUPPORTED_LANGUAGES}>
                          {(lang) => (
                            <option value={lang.code}>
                              {lang.flag} {lang.name}
                            </option>
                          )}
                        </For>
                      </select>
                    </div>

                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.uiModeLabel")}</span>
                        <span class="setting-desc">{t("settings.uiModeDesc")}</span>
                      </div>
                      <select
                        class="select"
                        aria-label={t("settings.uiModeLabel")}
                        data-testid="settings-ui-mode-select"
                        value={uiComplexityMode()}
                        onChange={(e) => {
                          setUiComplexityMode(e.currentTarget.value as UiComplexityMode);
                          s.toast(t("settings.savedToast"));
                        }}
                      >
                        <option value="simple">{t("settings.uiModeSimple")}</option>
                        <option value="expert">{t("settings.uiModeExpert")}</option>
                      </select>
                    </div>

                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.autoSaveLabel")}</span>
                        <span class="setting-desc">{t("settings.autoSaveDesc")}</span>
                      </div>
                      <input
                        type="checkbox"
                        checked={autoSaveNotesEnabled()}
                        onChange={(e) => {
                          setAutoSaveNotesEnabled(e.currentTarget.checked);
                          s.toast(t("settings.savedToast"));
                        }}
                      />
                    </div>

                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.themeLabel")}</span>
                        <span class="setting-desc">{t("settings.themeDesc")}</span>
                      </div>
                      <select
                        class="select"
                        aria-label={t("settings.themeAria")}
                        value={s.theme()}
                        onChange={(e) => s.setThemeMode(e.currentTarget.value as ThemeMode)}
                      >
                        <option value="dark">{t("settings.themeDark")}</option>
                        <option value="light">{t("settings.themeLight")}</option>
                      </select>
                    </div>

                    <div class="setting-stack">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.paletteLabel")}</span>
                        <span class="setting-desc">{t("settings.paletteDesc")}</span>
                      </div>
                      <div class="palette-grid">
                        <For each={COLOR_PALETTES}>
                          {(pal) => (
                            <button
                              type="button"
                              class={`palette-swatch-btn ${(s.appearance().colorPalette ?? "sapphire") === pal ? "active" : ""}`}
                              data-testid={`palette-swatch-${pal}`}
                              aria-pressed={(s.appearance().colorPalette ?? "sapphire") === pal}
                              onClick={() => void saveAppearancePatch({ colorPalette: pal })}
                            >
                              <span
                                class="palette-swatch-dot"
                                style={{ background: PALETTE_SWATCH_COLORS[pal] }}
                              />
                              <span>{t(`settings.palette_${pal}` as TranslationKey)}</span>
                            </button>
                          )}
                        </For>
                      </div>
                      <div
                        data-testid="settings-live-theme-preview"
                        style={{
                          "margin-top": "8px",
                          padding: "10px 12px",
                          "border-radius": "12px",
                          background: "rgb(var(--bg-surface-rgb) / var(--glass-opacity, 0.92))",
                          "background-image": "var(--workspace-ambient)",
                          border: "1px solid var(--border-strong)",
                          "box-shadow": "var(--shadow-card-3d)",
                          display: "flex",
                          "flex-direction": "column",
                          gap: "6px",
                        }}
                      >
                        <div
                          style={{
                            display: "flex",
                            "justify-content": "space-between",
                            "align-items": "center",
                            "font-size": "11px",
                            color: "var(--text-secondary)",
                          }}
                        >
                          <span>{t("settings.livePreviewLabel")}</span>
                          <span
                            class="cat-chip active"
                            style={{ padding: "2px 8px", "font-size": "10.5px" }}
                          >
                            {t(
                              `settings.palette_${s.appearance().colorPalette ?? "sapphire"}` as TranslationKey,
                            )}
                          </span>
                        </div>
                        <div
                          class="p-item kbd-selected"
                          style={{ padding: "6px 10px", margin: 0, "border-radius": "8px" }}
                        >
                          <div style={{ "font-size": "12px", "font-weight": "600" }}>
                            {t("settings.livePreviewSample")}
                          </div>
                        </div>
                      </div>
                    </div>

                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.popupSizeLabel")}</span>
                        <span class="setting-desc">{t("settings.popupSizeDesc")}</span>
                      </div>
                      <select
                        class="select"
                        aria-label={t("settings.popupSizeLabel")}
                        value={s.appearance().popupSize ?? "md"}
                        onChange={async (e) => {
                          const sz = e.currentTarget.value as "sm" | "md" | "lg";
                          try {
                            const saved = await resizePopupWindow(sz);
                            s.setAppearance(saved);
                            s.toast(t("settings.savedToast"));
                          } catch (err) {
                            s.toast(formatIpcError(err));
                          }
                        }}
                      >
                        <option value="sm">{t("settings.popupSizeSm")}</option>
                        <option value="md">{t("settings.popupSizeMd")}</option>
                        <option value="lg">{t("settings.popupSizeLg")}</option>
                      </select>
                    </div>

                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.edgeDockLabel")}</span>
                        <span class="setting-desc">{t("settings.edgeDockDesc")}</span>
                      </div>
                      <div style={{ display: "flex", gap: "6px" }}>
                        <button
                          type="button"
                          class="btn xs"
                          data-testid="settings-dock-left"
                          onClick={async () => {
                            try {
                              const saved = await systemDockPopupEdge("left");
                              s.setAppearance(saved);
                              s.toast(t("settings.savedToast"));
                            } catch (err) {
                              s.toast(formatIpcError(err));
                            }
                          }}
                        >
                          {t("settings.edgeDockLeft")}
                        </button>
                        <button
                          type="button"
                          class="btn xs"
                          data-testid="settings-dock-right"
                          onClick={async () => {
                            try {
                              const saved = await systemDockPopupEdge("right");
                              s.setAppearance(saved);
                              s.toast(t("settings.savedToast"));
                            } catch (err) {
                              s.toast(formatIpcError(err));
                            }
                          }}
                        >
                          {t("settings.edgeDockRight")}
                        </button>
                        <button
                          type="button"
                          class="btn xs"
                          onClick={async () => {
                            try {
                              const saved = await systemDockPopupEdge("none");
                              s.setAppearance(saved);
                              s.toast(t("settings.savedToast"));
                            } catch (err) {
                              s.toast(formatIpcError(err));
                            }
                          }}
                        >
                          {t("settings.edgeDockNone")}
                        </button>
                      </div>
                    </div>

                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.fontLabel")}</span>
                        <span class="setting-desc">{t("settings.fontDesc")}</span>
                      </div>
                      <select
                        class="select"
                        aria-label={t("settings.fontAria")}
                        value={s.appearance().fontScale ?? "md"}
                        onChange={(e) =>
                          void saveAppearancePatch({
                            fontScale: e.currentTarget.value as FontScaleMode,
                          })
                        }
                      >
                        <option value="sm">{t("settings.fontSm")}</option>
                        <option value="md">{t("settings.fontMd")}</option>
                        <option value="lg">{t("settings.fontLg")}</option>
                      </select>
                    </div>

                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.densityLabel")}</span>
                        <span class="setting-desc">{t("settings.densityDesc")}</span>
                      </div>
                      <select
                        class="select"
                        aria-label={t("settings.densityAria")}
                        value={s.appearance().density ?? "comfortable"}
                        onChange={(e) =>
                          void saveAppearancePatch({
                            density: e.currentTarget.value as DensityMode,
                          })
                        }
                      >
                        <option value="comfortable">{t("settings.densityComfort")}</option>
                        <option value="compact">{t("settings.densityCompact")}</option>
                      </select>
                    </div>

                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.backdropLabel")}</span>
                        <span class="setting-desc">{t("settings.backdropDesc")}</span>
                      </div>
                      <select
                        class="select"
                        aria-label={t("settings.backdropAria")}
                        value={s.appearance().backdrop ?? "mica"}
                        onChange={(e) =>
                          void saveAppearancePatch({
                            backdrop: e.currentTarget.value as BackdropKind,
                          })
                        }
                      >
                        <option value="mica">{t("settings.backdropMica")}</option>
                        <option value="acrylic">{t("settings.backdropAcrylic")}</option>
                        <option value="flat">{t("settings.backdropFlat")}</option>
                      </select>
                    </div>

                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.opacityLabel")}</span>
                        <span class="setting-desc">{t("settings.opacityDesc")}</span>
                      </div>
                      <div style={{ display: "flex", "align-items": "center", gap: "8px" }}>
                        <input
                          type="range"
                          min="0.65"
                          max="1"
                          step="0.01"
                          aria-label={t("settings.opacityAria")}
                          value={String(opacityDraft() ?? s.appearance().opacity ?? 0.92)}
                          onInput={(e) => {
                            const val = Number(e.currentTarget.value);
                            if (Number.isFinite(val)) {
                              setOpacityDraft(val);
                              applyGlassOpacity(val);
                            }
                          }}
                          onChange={(e) => {
                            const val = Number(e.currentTarget.value);
                            setOpacityDraft(null);
                            if (Number.isFinite(val)) {
                              void saveAppearancePatch({ opacity: val });
                            }
                          }}
                        />
                        <span
                          class="badge mono"
                          style={{ "min-width": "44px", "text-align": "center" }}
                        >
                          {Math.round((opacityDraft() ?? s.appearance().opacity ?? 0.92) * 100)}%
                        </span>
                      </div>
                    </div>

                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">
                          {t("settings.updateLabel")} (v{APP_VERSION})
                        </span>
                        <span class="setting-desc">
                          {updateStatusMsg() ?? "github.com/yilmazbc19/ClipKeep"}
                        </span>
                      </div>
                      <button
                        type="button"
                        class="btn sm"
                        data-testid="settings-check-updates-btn"
                        disabled={updateChecking()}
                        onClick={async () => {
                          setUpdateChecking(true);
                          try {
                            const res = await checkLatestGithubRelease();
                            const msg = res.hasUpdate
                              ? t("settings.updateAvailable", { ver: res.latestVersion })
                              : t("settings.updateUpToDate", { ver: res.currentVersion });
                            setUpdateStatusMsg(msg);
                            s.toast(msg);
                          } catch (e) {
                            const msg = formatIpcError(e);
                            setUpdateStatusMsg(msg);
                            s.toast(msg);
                          } finally {
                            setUpdateChecking(false);
                          }
                        }}
                      >
                        {t("settings.updateBtn")}
                      </button>
                    </div>
                  </div>
                </div>

                <div>
                  <h3 class="settings-group-title">{t("settings.groupSystem")}</h3>
                  <div class="settings-group">
                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.trayDoubleClickLabel")}</span>
                        <span class="setting-desc">{t("settings.trayDoubleClickDesc")}</span>
                      </div>
                      <select
                        class="select"
                        aria-label={t("settings.trayDoubleClickAria")}
                        value={s.appearance().trayDoubleClick ?? "popup"}
                        onChange={(e) =>
                          void saveAppearancePatch({
                            trayDoubleClick: e.currentTarget.value as TrayDoubleClickAction,
                          })
                        }
                      >
                        <option value="popup">{t("settings.trayActionPopup")}</option>
                        <option value="manager">{t("settings.trayActionManager")}</option>
                        <option value="hud">{t("settings.trayActionHud")}</option>
                      </select>
                    </div>
                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.autostartLabel")}</span>
                        <span class="setting-desc">{t("settings.autostartDesc")}</span>
                      </div>
                      <button
                        type="button"
                        class={`btn sm ${s.autostartOs() ? "success" : ""}`}
                        aria-pressed={s.autostartOs()}
                        onClick={() =>
                          void saveAppearancePatch({ autostartMinimized: !s.autostartOs() })
                        }
                      >
                        {s.autostartOs() ? t("common.on") : t("common.off")}
                      </button>
                    </div>

                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.closeBehaviorLabel")}</span>
                        <span class="setting-desc">{t("settings.closeBehaviorDesc")}</span>
                      </div>
                      <span class="badge success">{t("settings.trayBadge")}</span>
                    </div>
                  </div>
                </div>

                <div>
                  <h3 class="settings-group-title">{t("settings.groupClipboardCapture")}</h3>
                  <div class="settings-group">
                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.restoreClipboardLabel")}</span>
                        <span class="setting-desc">{t("settings.restoreClipboardDesc")}</span>
                      </div>
                      <button
                        type="button"
                        class={`btn sm ${s.pasteConfig().restorePreviousClipboard ? "success" : ""}`}
                        aria-label={t("settings.restoreClipboardLabel")}
                        aria-pressed={s.pasteConfig().restorePreviousClipboard}
                        onClick={() =>
                          void s.savePasteConfigPatch(
                            {
                              restorePreviousClipboard: !s.pasteConfig().restorePreviousClipboard,
                            },
                            t("settings.savedToast"),
                          )
                        }
                      >
                        {s.pasteConfig().restorePreviousClipboard
                          ? t("common.on")
                          : t("common.off")}
                      </button>
                    </div>

                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.preferPlainTextLabel")}</span>
                        <span class="setting-desc">{t("settings.preferPlainTextDesc")}</span>
                      </div>
                      <button
                        type="button"
                        class={`btn sm ${s.pasteConfig().preferPlainText ? "success" : ""}`}
                        aria-label={t("settings.preferPlainTextLabel")}
                        aria-pressed={s.pasteConfig().preferPlainText}
                        onClick={() =>
                          void s.savePasteConfigPatch(
                            { preferPlainText: !s.pasteConfig().preferPlainText },
                            t("settings.savedToast"),
                          )
                        }
                      >
                        {s.pasteConfig().preferPlainText ? t("common.on") : t("common.off")}
                      </button>
                    </div>

                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.captureImagesLabel")}</span>
                        <span class="setting-desc">{t("settings.captureImagesDesc")}</span>
                      </div>
                      <button
                        type="button"
                        class={`btn sm ${s.monConfig().captureImages ? "success" : ""}`}
                        aria-label={t("settings.captureImagesLabel")}
                        aria-pressed={s.monConfig().captureImages}
                        onClick={() =>
                          void s.saveMonitorConfigPatch(
                            { captureImages: !s.monConfig().captureImages },
                            t("settings.savedToast"),
                          )
                        }
                      >
                        {s.monConfig().captureImages ? t("common.on") : t("common.off")}
                      </button>
                    </div>

                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.captureFilesLabel")}</span>
                        <span class="setting-desc">{t("settings.captureFilesDesc")}</span>
                      </div>
                      <button
                        type="button"
                        class={`btn sm ${s.monConfig().captureFiles ? "success" : ""}`}
                        aria-label={t("settings.captureFilesLabel")}
                        aria-pressed={s.monConfig().captureFiles}
                        onClick={() =>
                          void s.saveMonitorConfigPatch(
                            { captureFiles: !s.monConfig().captureFiles },
                            t("settings.savedToast"),
                          )
                        }
                      >
                        {s.monConfig().captureFiles ? t("common.on") : t("common.off")}
                      </button>
                    </div>

                    <details class="setting-stack" style={{ "padding-top": "4px" }}>
                      <summary
                        class="setting-label"
                        style={{ cursor: "pointer", "user-select": "none" }}
                      >
                        {t("settings.advancedCaptureSummary")}
                      </summary>
                      <div
                        style={{
                          display: "flex",
                          "flex-direction": "column",
                          gap: "8px",
                          "margin-top": "8px",
                        }}
                      >
                        <div class="setting-row">
                          <span class="setting-label">{t("settings.debounceMsLabel")}</span>
                          <select
                            class="select"
                            aria-label={t("settings.debounceMsLabel")}
                            value={String(s.monConfig().debounceMs)}
                            onChange={(e) =>
                              void s.saveMonitorConfigPatch(
                                { debounceMs: Number(e.currentTarget.value) },
                                t("settings.savedToast"),
                              )
                            }
                          >
                            <option value="20">20 ms</option>
                            <option value="50">50 ms</option>
                            <option value="120">120 ms</option>
                            <option value="250">250 ms</option>
                          </select>
                        </div>

                        <div class="setting-row">
                          <span class="setting-label">{t("settings.maxTextKbLabel")}</span>
                          <select
                            class="select"
                            aria-label={t("settings.maxTextKbLabel")}
                            value={String(s.monConfig().maxTextKb)}
                            onChange={(e) =>
                              void s.saveMonitorConfigPatch(
                                { maxTextKb: Number(e.currentTarget.value) },
                                t("settings.savedToast"),
                              )
                            }
                          >
                            <option value="512">512 KB</option>
                            <option value="2048">2048 KB</option>
                            <option value="4096">4096 KB</option>
                            <option value="10240">10240 KB</option>
                          </select>
                        </div>

                        <div class="setting-row">
                          <span class="setting-label">{t("settings.restoreDelayMsLabel")}</span>
                          <select
                            class="select"
                            aria-label={t("settings.restoreDelayMsLabel")}
                            value={String(s.pasteConfig().restoreDelayMs)}
                            onChange={(e) =>
                              void s.savePasteConfigPatch(
                                { restoreDelayMs: Number(e.currentTarget.value) },
                                t("settings.savedToast"),
                              )
                            }
                          >
                            <option value="60">60 ms</option>
                            <option value="90">90 ms</option>
                            <option value="150">150 ms</option>
                            <option value="250">250 ms</option>
                          </select>
                        </div>
                      </div>
                    </details>
                  </div>
                </div>

                <div>
                  <h3 class="settings-group-title">{t("ai.groupTitle")}</h3>
                  <div class="settings-group">
                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("ai.enableLabel")}</span>
                        <span class="setting-desc">{t("ai.enableDesc")}</span>
                      </div>
                      <input
                        type="checkbox"
                        data-testid="settings-local-ai-toggle"
                        checked={localAiConfig().enabled}
                        onChange={(e) => {
                          saveLocalAiConfig({ enabled: e.currentTarget.checked });
                          s.toast(t("settings.savedToast"));
                        }}
                      />
                    </div>
                    <Show when={localAiConfig().enabled}>
                      <div class="setting-row">
                        <div class="setting-info">
                          <span class="setting-label">{t("ai.providerLabel")}</span>
                          <span class="setting-desc">{t("ai.providerDesc")}</span>
                        </div>
                        <select
                          class="select"
                          value={localAiConfig().provider}
                          onChange={(e) =>
                            saveLocalAiConfig({
                              provider: e.currentTarget.value === "openai" ? "openai" : "ollama",
                            })
                          }
                        >
                          <option value="ollama">Ollama (Local)</option>
                          <option value="openai">OpenAI Compatible</option>
                        </select>
                      </div>
                      <div class="setting-row">
                        <div class="setting-info">
                          <span class="setting-label">{t("ai.endpointLabel")}</span>
                        </div>
                        <input
                          type="text"
                          class="input"
                          style={{ width: "220px" }}
                          value={localAiConfig().endpointUrl}
                          onChange={(e) =>
                            saveLocalAiConfig({ endpointUrl: e.currentTarget.value.trim() })
                          }
                        />
                      </div>
                      <div class="setting-row">
                        <div class="setting-info">
                          <span class="setting-label">{t("ai.modelLabel")}</span>
                        </div>
                        <input
                          type="text"
                          class="input"
                          style={{ width: "160px" }}
                          value={localAiConfig().model}
                          onChange={(e) =>
                            saveLocalAiConfig({ model: e.currentTarget.value.trim() })
                          }
                        />
                      </div>
                      <Show when={localAiConfig().provider === "openai"}>
                        <div class="setting-row">
                          <div class="setting-info">
                            <span class="setting-label">{t("ai.apiKeyLabel")}</span>
                          </div>
                          <input
                            type="password"
                            class="input"
                            style={{ width: "200px" }}
                            value={localAiConfig().apiKey}
                            onChange={(e) => saveLocalAiConfig({ apiKey: e.currentTarget.value })}
                          />
                        </div>
                      </Show>
                    </Show>
                  </div>
                </div>
              </Show>

              {/* 2. KISAYOLLAR & MİNİ PANO */}
              <Show when={s.settingsTab() === "shortcuts"}>
                <div>
                  <h3 class="settings-group-title">{t("settings.groupHotkey")}</h3>
                  <div class="settings-group">
                    <div class="setting-stack">
                      <div
                        style={{
                          display: "flex",
                          "justify-content": "space-between",
                          "align-items": "center",
                        }}
                      >
                        <div>
                          <div class="setting-label">{t("settings.popupHotkeyLabel")}</div>
                          <div class="setting-desc">{t("settings.popupHotkeyDesc")}</div>
                        </div>
                        <span class={`badge ${s.hotkeyRegistered() ? "success" : "danger"}`}>
                          {s.hotkeyRegistered() ? t("settings.registered") : t("settings.conflict")}
                        </span>
                      </div>

                      <div style={{ display: "flex", gap: "6px", "align-items": "center" }}>
                        <select
                          class="select"
                          aria-label={t("settings.modAria")}
                          value={hkMod()}
                          onChange={(e) => {
                            const m = e.currentTarget.value as
                              | "alt"
                              | "ctrl"
                              | "alt+shift"
                              | "ctrl+shift";
                            setHkMod(m);
                            if (isForbiddenCombo(m, hkKey())) {
                              setHkError(t("settings.hotkeyForbidden", { key: hkKey() }));
                            } else {
                              setHkError("");
                            }
                          }}
                        >
                          <option value="alt">Alt +</option>
                          <option value="ctrl">Ctrl +</option>
                          <option value="alt+shift">Alt + Shift +</option>
                          <option value="ctrl+shift">Ctrl + Shift +</option>
                        </select>

                        <select
                          class="select"
                          aria-label={t("settings.keyAria")}
                          value={hkKey()}
                          onChange={(e) => {
                            const k = e.currentTarget.value;
                            setHkKey(k);
                            if (isForbiddenCombo(hkMod(), k)) {
                              setHkError(t("settings.hotkeyForbidden", { key: k }));
                            } else {
                              setHkError("");
                            }
                          }}
                        >
                          <For each={HOTKEY_KEYS}>{(k) => <option value={k}>{k}</option>}</For>
                        </select>

                        <button
                          type="button"
                          class="btn sm primary"
                          disabled={isForbiddenCombo(hkMod(), hkKey())}
                          onClick={() => void handleSaveHotkey()}
                        >
                          {t("settings.saveApply")}
                        </button>
                        <span
                          class="badge"
                          style={{
                            "font-size": "11px",
                            padding: "3px 8px",
                            background: s.hotkeyRegistered()
                              ? "rgba(34, 197, 94, 0.16)"
                              : "rgba(239, 68, 68, 0.16)",
                            color: s.hotkeyRegistered()
                              ? "var(--accent-green, #22c55e)"
                              : "var(--danger, #ef4444)",
                          }}
                        >
                          {s.hotkeyRegistered()
                            ? t("settings.hotkeyStatusOk")
                            : t("settings.hotkeyStatusConflict")}
                        </span>
                      </div>

                      <Show when={hkError()}>
                        <div style={{ "font-size": "12px", color: "var(--danger)" }}>
                          {hkError()}
                        </div>
                      </Show>
                    </div>

                    <div class="setting-row" data-testid="hotkey-only-popup-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.hotkeyOnlyPopupLabel")}</span>
                        <span class="setting-desc">{t("settings.hotkeyOnlyPopupDesc")}</span>
                      </div>
                      <div class="setting-control">
                        <button
                          type="button"
                          class={`btn sm ${s.hotkeyOnlyPopup() ? "success" : ""}`}
                          aria-pressed={s.hotkeyOnlyPopup()}
                          data-testid="hotkey-only-popup-toggle"
                          onClick={() => {
                            const nextOnly = !s.hotkeyOnlyPopup();
                            const patch: Partial<InputConfig> = { hotkeyOnlyPopup: nextOnly };
                            if (!nextOnly) {
                              if (s.holdMs() === 0) patch.holdMs = 360;
                              if (s.longPressButton() === "disabled") {
                                patch.longPressButton = "both";
                              }
                            }
                            void s.saveInputConfigPatch(patch, t("settings.savedToast"));
                          }}
                        >
                          {s.hotkeyOnlyPopup() ? t("common.active") : t("common.passive")}
                        </button>
                      </div>
                    </div>
                  </div>
                </div>

                <div>
                  <h3 class="settings-group-title">{t("settings.groupSystemHotkeys")}</h3>
                  <div class="settings-group">
                    <div class="setting-row">
                      <span class="setting-desc">{t("settings.systemHotkeysDesc")}</span>
                    </div>
                    <For
                      each={
                        [
                          {
                            id: "ocr",
                            combo: "Alt + Shift + O",
                            labelKey: "settings.hkOcrLabel",
                            configKey: "ocrHotkeyEnabled",
                            reg: () => s.secondaryHotkeysReg().ocr,
                            enabled: () => s.inputConfig()?.ocrHotkeyEnabled ?? true,
                          },
                          {
                            id: "quickActions",
                            combo: "Alt + Shift + T",
                            labelKey: "settings.hkQuickActionsLabel",
                            configKey: "quickActionsHotkeyEnabled",
                            reg: () => s.secondaryHotkeysReg().quickActions,
                            enabled: () => s.inputConfig()?.quickActionsHotkeyEnabled ?? true,
                          },
                          {
                            id: "privacyBlur",
                            combo: "Alt + Shift + B",
                            labelKey: "settings.hkPrivacyBlurLabel",
                            configKey: "privacyBlurHotkeyEnabled",
                            reg: () => s.secondaryHotkeysReg().privacyBlur,
                            enabled: () => s.inputConfig()?.privacyBlurHotkeyEnabled ?? true,
                          },
                          {
                            id: "panicLock",
                            combo: "Alt + Shift + L",
                            labelKey: "settings.hkPanicLockLabel",
                            configKey: "panicLockHotkeyEnabled",
                            reg: () => s.secondaryHotkeysReg().panicLock,
                            enabled: () => s.inputConfig()?.panicLockHotkeyEnabled ?? true,
                          },
                          {
                            id: "queueNext",
                            combo: "Ctrl + Alt + V",
                            labelKey: "settings.hkQueueNextLabel",
                            configKey: "queueNextHotkeyEnabled",
                            reg: () => s.secondaryHotkeysReg().queueNext,
                            enabled: () => s.inputConfig()?.queueNextHotkeyEnabled ?? true,
                          },
                          {
                            id: "quickCapture",
                            combo: "Ctrl + Alt + N",
                            labelKey: "settings.hkQuickCaptureLabel",
                            configKey: "quickCaptureHotkeyEnabled",
                            reg: () => s.secondaryHotkeysReg().quickCapture,
                            enabled: () => s.inputConfig()?.quickCaptureHotkeyEnabled ?? true,
                          },
                          {
                            id: "repeatLast",
                            combo: "Ctrl + Alt + R",
                            labelKey: "settings.hkRepeatLastLabel",
                            configKey: "repeatLastHotkeyEnabled",
                            reg: () => s.secondaryHotkeysReg().repeatLast,
                            enabled: () => s.inputConfig()?.repeatLastHotkeyEnabled ?? true,
                          },
                        ] as const
                      }
                    >
                      {(item) => (
                        <div class="setting-row" data-testid={`sys-hotkey-${item.id}`}>
                          <div class="setting-info">
                            <span class="setting-label">{t(item.labelKey)}</span>
                            <span class="setting-desc mono">{item.combo}</span>
                          </div>
                          <div class="setting-control">
                            <span
                              class={`badge ${
                                !item.enabled()
                                  ? ""
                                  : item.id === "quickActions" && !s.quickActionsFeatureEnabled()
                                    ? "warn"
                                    : item.reg()
                                      ? "success"
                                      : "danger"
                              }`}
                            >
                              {!item.enabled()
                                ? t("common.passive")
                                : item.id === "quickActions" && !s.quickActionsFeatureEnabled()
                                  ? t("settings.hkFeatureDisabled")
                                  : item.reg()
                                    ? t("settings.registered")
                                    : t("settings.conflict")}
                            </span>
                            <button
                              type="button"
                              class={`btn xs ${item.enabled() ? "success" : ""}`}
                              onClick={() =>
                                void s.saveInputConfigPatch(
                                  { [item.configKey]: !item.enabled() },
                                  t("settings.savedToast"),
                                )
                              }
                            >
                              {item.enabled() ? t("common.active") : t("common.passive")}
                            </button>
                            <Show when={item.id === "repeatLast"}>
                              <button
                                type="button"
                                class="btn xs primary"
                                data-testid="repeat-last-now-btn"
                                onClick={() => void s.repeatLastNow()}
                              >
                                {t("settings.repeatLastTestBtn")}
                              </button>
                            </Show>
                          </div>
                        </div>
                      )}
                    </For>
                    <div class="setting-row">
                      <span class="setting-desc mono" data-testid="hook-watchdog-stats">
                        {t("settings.hookWatchdogStats", {
                          reinstalls: s.hookWatchdogTelemetry().reinstalls,
                          avgUs: s.hookWatchdogTelemetry().avgUs,
                        })}
                      </span>
                    </div>
                  </div>
                </div>

                <div>
                  <h3 class="settings-group-title">{t("settings.groupLongPress")}</h3>
                  <div class="settings-group">
                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.holdButtonLabel")}</span>
                        <span class="setting-desc">{t("settings.holdButtonDesc")}</span>
                      </div>
                      <select
                        class="select"
                        aria-label={t("settings.holdButtonLabel")}
                        disabled={s.hotkeyOnlyPopup()}
                        value={s.longPressButton()}
                        onChange={async (e) => {
                          const mode = e.currentTarget.value as LongPressButtonMode;
                          await s.saveInputConfigPatch(
                            { longPressButton: mode },
                            t("settings.holdUpdated"),
                          );
                        }}
                      >
                        <option value="both">{t("settings.holdBoth")}</option>
                        <option value="rightOnly">{t("settings.holdRight")}</option>
                        <option value="leftOnly">{t("settings.holdLeft")}</option>
                        <option value="disabled">{t("settings.holdDisabled")}</option>
                      </select>
                    </div>

                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">
                          {t("settings.holdMsLabel", { ms: s.holdMs() })}
                        </span>
                        <span class="setting-desc">{t("settings.holdMsDesc")}</span>
                      </div>
                      <input
                        type="range"
                        min={200}
                        max={1200}
                        step={50}
                        disabled={s.hotkeyOnlyPopup()}
                        aria-label={t("settings.holdMsLabel", { ms: s.holdMs() })}
                        value={s.holdMs()}
                        onInput={(e) => {
                          const val = Number(e.currentTarget.value);
                          s.setHoldMs(val);
                          scheduleHoldMsSave(val, false);
                        }}
                        onChange={(e) => {
                          const val = Number(e.currentTarget.value);
                          s.setHoldMs(val);
                          scheduleHoldMsSave(val, true);
                        }}
                      />
                    </div>

                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">
                          {t("settings.movePxLabel", { px: s.movePx() })}
                        </span>
                        <span class="setting-desc">{t("settings.movePxDesc")}</span>
                      </div>
                      <input
                        type="range"
                        min={2}
                        max={24}
                        step={1}
                        disabled={s.hotkeyOnlyPopup()}
                        aria-label={t("settings.movePxLabel", { px: s.movePx() })}
                        value={s.movePx()}
                        onInput={(e) => {
                          const val = Number(e.currentTarget.value);
                          s.setMovePx(val);
                          scheduleMovePxSave(val, false);
                        }}
                        onChange={(e) => {
                          const val = Number(e.currentTarget.value);
                          s.setMovePx(val);
                          scheduleMovePxSave(val, true);
                        }}
                      />
                    </div>

                    <div class="setting-stack">
                      <div class="setting-label">{t("settings.blacklistLabel")}</div>
                      <div class="setting-desc">{t("settings.blacklistDesc")}</div>
                      <div style={{ display: "flex", gap: "6px" }}>
                        <input
                          class="input"
                          placeholder={t("settings.blacklistPlaceholder")}
                          value={newBlacklistApp()}
                          onInput={(e) => setNewBlacklistApp(e.currentTarget.value)}
                        />
                        <button
                          type="button"
                          class="btn sm"
                          onClick={async () => {
                            const appName = newBlacklistApp().trim().toLowerCase();
                            if (!appName) return;
                            const next = Array.from(new Set([...s.blacklist(), appName]));
                            setNewBlacklistApp("");
                            await s.saveInputConfigPatch(
                              { blacklist: next },
                              t("settings.blacklistAdded", { app: appName }),
                            );
                          }}
                        >
                          {t("common.add")}
                        </button>
                      </div>
                      <div style={{ display: "flex", gap: "6px", "flex-wrap": "wrap" }}>
                        <For each={s.blacklist()}>
                          {(app) => (
                            <button
                              type="button"
                              class="btn xs"
                              onClick={async () => {
                                const next = s.blacklist().filter((x) => x !== app);
                                await s.saveInputConfigPatch(
                                  { blacklist: next },
                                  t("settings.inputSavedToast"),
                                );
                              }}
                            >
                              {app} ✕
                            </button>
                          )}
                        </For>
                      </div>
                    </div>
                  </div>
                </div>

                <ShortcutsAdvancedSettings />
              </Show>

              {/* 3. KISALTMALAR (;) */}
              <Show when={s.settingsTab() === "snippets"}>
                <div>
                  <h3 class="settings-group-title">{t("settings.groupSnippets")}</h3>
                  <div class="settings-group">
                    <div class="setting-stack">
                      <div class="setting-desc">{t("settings.snippetsDesc")}</div>
                      <div style={{ display: "flex", gap: "6px" }}>
                        <input
                          class="input"
                          style={{ "max-width": "130px" }}
                          placeholder={t("settings.snipTriggerPlaceholder")}
                          value={newSnipTrigger()}
                          onInput={(e) => setNewSnipTrigger(e.currentTarget.value)}
                        />
                        <input
                          class="input"
                          placeholder={t("settings.snipExpansionPlaceholder")}
                          value={newSnipExpansion()}
                          onInput={(e) => setNewSnipExpansion(e.currentTarget.value)}
                        />
                        <button
                          type="button"
                          class="btn sm primary"
                          onClick={async () => {
                            const trig = newSnipTrigger().trim();
                            const exp = newSnipExpansion().trim();
                            if (!trig || !exp) return;
                            try {
                              await snippetsUpsert({
                                trigger: trig.startsWith(";") ? trig : `;${trig}`,
                                title: trig,
                                expansion: exp,
                                triggerMode: "boundary",
                                pasteMode: "auto",
                                isLocked: false,
                              });
                              setNewSnipTrigger("");
                              setNewSnipExpansion("");
                              await s.hydrateFromBackend();
                              s.toast(t("settings.snipAdded"));
                            } catch (e) {
                              s.toast(formatIpcError(e));
                            }
                          }}
                        >
                          {t("common.add")}
                        </button>
                      </div>

                      <div>
                        <button
                          type="button"
                          class="btn xs"
                          onClick={async () => {
                            try {
                              const cnt = await snippetsSeedDefaults();
                              await s.hydrateFromBackend();
                              s.toast(t("settings.snipSeeded", { cnt }));
                            } catch (e) {
                              s.toast(formatIpcError(e));
                            }
                          }}
                        >
                          {t("settings.snipSeedBtn")}
                        </button>
                      </div>

                      <div class="setting-stack" style={{ "margin-top": "8px" }}>
                        <span class="setting-label">{t("settings.snipSandboxLabel")}</span>
                        <div style={{ display: "flex", gap: "6px" }}>
                          <input
                            class="input mono"
                            placeholder={t("settings.snipSandboxPlaceholder")}
                            value={sandboxInput()}
                            onInput={(e) => setSandboxInput(e.currentTarget.value)}
                          />
                          <button
                            type="button"
                            class="btn sm"
                            onClick={async () => {
                              const q = sandboxInput().trim();
                              if (!q) return;
                              try {
                                const res = await snippetsSandboxTest({ typedText: q });
                                if (res.matched) {
                                  setSandboxResult(
                                    t("settings.snipSandboxMatched", {
                                      mode: `${res.elapsedUs} µs`,
                                      trigger: res.trigger ?? q,
                                      output: res.outputText,
                                    }),
                                  );
                                } else {
                                  setSandboxResult(t("settings.snipSandboxNoMatch"));
                                }
                              } catch (e) {
                                s.toast(formatIpcError(e));
                              }
                            }}
                          >
                            {t("settings.snipSandboxBtn")}
                          </button>
                        </div>
                        <Show when={sandboxResult() !== null}>
                          <div class="setting-desc mono" data-testid="snippet-sandbox-result">
                            {sandboxResult()}
                          </div>
                        </Show>
                      </div>
                    </div>

                    <For each={s.snippets()}>
                      {(sn) => (
                        <div class="setting-row">
                          <div class="setting-info">
                            <span class="setting-label mono">{sn.trigger}</span>
                            <span class="setting-desc">{sn.expansion}</span>
                          </div>
                          <div class="setting-control">
                            <button
                              type="button"
                              class={`btn xs ${sn.isEnabled ? "success" : ""}`}
                              onClick={async () => {
                                try {
                                  await snippetsSetEnabled(sn.id, !sn.isEnabled);
                                  await s.hydrateFromBackend();
                                } catch (e) {
                                  s.toast(formatIpcError(e));
                                }
                              }}
                            >
                              {sn.isEnabled ? t("common.active") : t("common.passive")}
                            </button>
                            <button
                              type="button"
                              class="btn xs danger"
                              onClick={async () => {
                                try {
                                  await snippetsDelete(sn.id);
                                  await s.hydrateFromBackend();
                                } catch (e) {
                                  s.toast(formatIpcError(e));
                                }
                              }}
                            >
                              {t("common.delete")}
                            </button>
                          </div>
                        </div>
                      )}
                    </For>
                  </div>
                </div>
              </Show>

              {/* 4. GÜVENLİK & KASA */}
              <Show when={s.settingsTab() === "security"}>
                <div>
                  <h3 class="settings-group-title">{t("settings.groupVault")}</h3>
                  <div class="settings-group">
                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">
                          {t("settings.vaultStatusLabel", {
                            state: s.vaultConfigured()
                              ? s.vaultUnlocked()
                                ? t("settings.vaultOpen")
                                : t("settings.vaultClosed")
                              : t("settings.vaultUnset"),
                          })}
                        </span>
                        <span class="setting-desc">{t("settings.vaultStatusDesc")}</span>
                      </div>
                      <button
                        type="button"
                        class="btn sm"
                        onClick={() => void s.toggleVaultState()}
                      >
                        {s.vaultUnlocked() ? t("settings.lockVault") : t("settings.openVault")}
                      </button>
                    </div>

                    <Show
                      when={s.vaultConfigured()}
                      fallback={
                        <div class="setting-stack">
                          <div style={{ display: "flex", gap: "6px" }}>
                            <button
                              type="button"
                              class="btn sm primary"
                              onClick={() => s.setVaultModalOpen(true)}
                            >
                              {t("modal.vaultSetupBtn")}
                            </button>
                          </div>
                        </div>
                      }
                    >
                      <div class="setting-stack">
                        <div style={{ display: "flex", gap: "6px", "flex-wrap": "wrap" }}>
                          <input
                            type="password"
                            class="input"
                            style={{ flex: "1", "min-width": "140px" }}
                            placeholder={t("settings.curVaultPwd")}
                            value={curVaultPwd()}
                            onInput={(e) => setCurVaultPwd(e.currentTarget.value)}
                          />
                          <input
                            type="password"
                            class="input"
                            style={{ flex: "1", "min-width": "140px" }}
                            placeholder={t("settings.newPwd")}
                            value={newVaultPwd()}
                            onInput={(e) => setNewVaultPwd(e.currentTarget.value)}
                          />
                          <button
                            type="button"
                            class="btn sm"
                            onClick={async () => {
                              try {
                                await changeVaultPassword(curVaultPwd(), newVaultPwd());
                                setCurVaultPwd("");
                                setNewVaultPwd("");
                                s.toast(t("settings.pwdChanged"));
                              } catch (e) {
                                s.toast(formatIpcError(e));
                              }
                            }}
                          >
                            {t("settings.changePwdBtn")}
                          </button>
                        </div>
                      </div>
                    </Show>

                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.helloLabel")}</span>
                        <span class="setting-desc">{t("settings.helloDesc")}</span>
                      </div>
                      <button
                        type="button"
                        class={`btn sm ${s.helloEnabled() ? "success" : ""}`}
                        onClick={async () => {
                          try {
                            if (s.helloEnabled()) await vaultDisableWindowsHello();
                            else await vaultEnableWindowsHello(true);
                            await s.hydrateFromBackend();
                            s.toast(t("settings.helloUpdated"));
                          } catch (e) {
                            s.toast(formatIpcError(e));
                          }
                        }}
                      >
                        {s.helloEnabled() ? t("common.enabled") : t("common.enable")}
                      </button>
                    </div>
                  </div>
                </div>

                <div>
                  <h3 class="settings-group-title">{t("settings.groupPrivacy")}</h3>
                  <div class="settings-group">
                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.secretClearLabel")}</span>
                        <span class="setting-desc">{t("settings.secretClearDesc")}</span>
                      </div>
                      <select
                        class="select"
                        aria-label={t("settings.secretClearAria")}
                        value={String(s.pasteConfig().secretClearSecs)}
                        onChange={(e) =>
                          void handleSaveSecretClearSecs(Number(e.currentTarget.value))
                        }
                      >
                        <option value="0">{t("common.off")}</option>
                        <option value="15">{t("settings.secs15")}</option>
                        <option value="30">{t("settings.secs30")}</option>
                        <option value="60">{t("settings.secs60")}</option>
                      </select>
                    </div>

                    <div class="setting-row">
                      <span class="setting-label">{t("settings.vaultAutoLockLabel")}</span>
                      <select
                        class="select"
                        aria-label={t("settings.vaultAutoLockLabel")}
                        value={String(s.storageConfig().vaultAutoLockMins)}
                        onChange={(e) =>
                          void s.saveStorageConfigPatch(
                            { vaultAutoLockMins: Number(e.currentTarget.value) },
                            t("settings.savedToast"),
                          )
                        }
                      >
                        <option value="1">{t("settings.minutesShort", { n: 1 })}</option>
                        <option value="5">{t("settings.minutesShort", { n: 5 })}</option>
                        <option value="15">{t("settings.minutesShort", { n: 15 })}</option>
                        <option value="30">{t("settings.minutesShort", { n: 30 })}</option>
                        <option value="60">{t("settings.minutesShort", { n: 60 })}</option>
                        <option value="120">{t("settings.minutesShort", { n: 120 })}</option>
                      </select>
                    </div>

                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.ignoreIncognitoLabel")}</span>
                        <span class="setting-desc">{t("settings.ignoreIncognitoDesc")}</span>
                      </div>
                      <button
                        type="button"
                        class={`btn sm ${s.monConfig().ignoreIncognitoBrowsers ? "success" : ""}`}
                        aria-label={t("settings.ignoreIncognitoLabel")}
                        aria-pressed={s.monConfig().ignoreIncognitoBrowsers}
                        onClick={() =>
                          void s.saveMonitorConfigPatch(
                            { ignoreIncognitoBrowsers: !s.monConfig().ignoreIncognitoBrowsers },
                            t("settings.savedToast"),
                          )
                        }
                      >
                        {s.monConfig().ignoreIncognitoBrowsers ? t("common.on") : t("common.off")}
                      </button>
                    </div>

                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.secretPolicyLabel")}</span>
                        <span class="setting-desc">{t("settings.secretPolicyDesc")}</span>
                      </div>
                      <select
                        class="select"
                        aria-label={t("settings.secretPolicyLabel")}
                        value={s.monConfig().secretGuardPolicy}
                        onChange={(e) =>
                          void s.saveMonitorConfigPatch(
                            {
                              secretGuardPolicy: e.currentTarget.value as SecretGuardPolicy,
                            },
                            t("settings.savedToast"),
                          )
                        }
                      >
                        <option value="maskedAutoWipe">{t("settings.secretPolicyMasked")}</option>
                        <option value="zeroTraceWipeOnly">
                          {t("settings.secretPolicyZeroTrace")}
                        </option>
                        <option value="recordNormally">{t("settings.secretPolicyNormal")}</option>
                      </select>
                    </div>

                    <Show when={s.monConfig().secretGuardPolicy === "maskedAutoWipe"}>
                      <div class="setting-row">
                        <div class="setting-info">
                          <span class="setting-label">
                            {t("settings.sensitiveAutoExpireLabel")}
                          </span>
                        </div>
                        <select
                          class="select"
                          aria-label={t("settings.sensitiveAutoExpireLabel")}
                          value={String(s.monConfig().sensitiveAutoExpireMins ?? 0)}
                          onChange={(e) => {
                            const mins = Number(e.currentTarget.value);
                            void s.saveMonitorConfigPatch(
                              { sensitiveAutoExpireMins: mins > 0 ? mins : null },
                              t("settings.savedToast"),
                            );
                          }}
                        >
                          <option value="0">{t("settings.sensitiveExpireOff")}</option>
                          <option value="5">{t("settings.sensitiveExpireMins", { m: 5 })}</option>
                          <option value="15">{t("settings.sensitiveExpireMins", { m: 15 })}</option>
                          <option value="60">{t("settings.sensitiveExpireMins", { m: 60 })}</option>
                        </select>
                      </div>
                    </Show>

                    <div class="setting-stack">
                      <span class="setting-label">{t("settings.ignoredProcessesLabel")}</span>
                      <div style={{ display: "flex", gap: "6px", "flex-wrap": "wrap" }}>
                        <For each={s.monConfig().ignoredProcesses}>
                          {(proc) => (
                            <span class="badge mono" style={{ display: "inline-flex", gap: "6px" }}>
                              <span>{proc}</span>
                              <button
                                type="button"
                                class="btn xs danger"
                                style={{ padding: "0 5px", "min-height": "18px" }}
                                aria-label={`${t("common.delete")} ${proc}`}
                                onClick={() =>
                                  void s.saveMonitorConfigPatch(
                                    {
                                      ignoredProcesses: s
                                        .monConfig()
                                        .ignoredProcesses.filter((p) => p !== proc),
                                    },
                                    t("settings.savedToast"),
                                  )
                                }
                              >
                                ×
                              </button>
                            </span>
                          )}
                        </For>
                      </div>
                      <form
                        style={{ display: "flex", gap: "6px" }}
                        onSubmit={(e) => {
                          e.preventDefault();
                          const clean = newIgnoredProc().trim().toLowerCase();
                          if (!clean) return;
                          const cur = s.monConfig().ignoredProcesses;
                          if (cur.includes(clean)) {
                            s.toast(t("settings.ignoredProcessDuplicate"));
                            return;
                          }
                          void s.saveMonitorConfigPatch(
                            { ignoredProcesses: [...cur, clean] },
                            t("settings.savedToast"),
                          );
                          setNewIgnoredProc("");
                        }}
                      >
                        <input
                          class="input"
                          placeholder={t("settings.ignoredProcessPlaceholder")}
                          value={newIgnoredProc()}
                          onInput={(e) => setNewIgnoredProc(e.currentTarget.value)}
                        />
                        <button type="submit" class="btn sm">
                          {t("common.add")}
                        </button>
                      </form>
                    </div>

                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.autoLockMeetingLabel")}</span>
                        <span class="setting-desc">{t("settings.autoLockMeetingDesc")}</span>
                      </div>
                      <button
                        type="button"
                        class={`btn sm ${secAutoLockMeeting() ? "success" : ""}`}
                        data-testid="toggle-autolock-meeting"
                        aria-pressed={secAutoLockMeeting()}
                        onClick={async () => {
                          try {
                            const cur = await securityGetState();
                            const nextVal = !secAutoLockMeeting();
                            const updated = await securityUpdateConfig({
                              ...cur.config,
                              autoLockVaultOnMeeting: nextVal,
                            });
                            setSecAutoLockMeeting(Boolean(updated.config.autoLockVaultOnMeeting));
                            s.toast(t("settings.savedToast"));
                          } catch (err) {
                            s.toast(formatIpcError(err));
                          }
                        }}
                      >
                        {secAutoLockMeeting() ? t("common.on") : t("common.off")}
                      </button>
                    </div>

                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.shieldLabel")}</span>
                        <span class="setting-desc">{t("settings.shieldDesc")}</span>
                      </div>
                      <button
                        type="button"
                        class={`btn sm ${s.captureShieldOn() ? "success" : ""}`}
                        onClick={async () => {
                          const prev = s.captureShieldOn();
                          const next = !prev;
                          s.setCaptureShieldOn(next);
                          try {
                            if (isTauriRuntime()) {
                              await setStudioCaptureShield(next);
                            }
                            s.toast(
                              next ? t("settings.shieldOnToast") : t("settings.shieldOffToast"),
                            );
                          } catch (e) {
                            s.setCaptureShieldOn(prev);
                            s.toast(formatIpcError(e));
                          }
                        }}
                      >
                        {s.captureShieldOn() ? t("settings.shieldProtected") : t("common.off")}
                      </button>
                    </div>

                    <div class="setting-stack">
                      <div class="setting-row" style={{ padding: "0", border: "none" }}>
                        <div class="setting-info">
                          <span class="setting-label">{t("settings.securityAuditLabel")}</span>
                          <span class="setting-desc">{t("settings.securityAuditDesc")}</span>
                        </div>
                        <button
                          type="button"
                          class="btn sm primary"
                          disabled={auditRunning()}
                          onClick={async () => {
                            setAuditRunning(true);
                            try {
                              const rep = await releaseRunSecurityAudit();
                              setAuditReport(rep);
                            } catch (e) {
                              s.toast(formatIpcError(e));
                            } finally {
                              setAuditRunning(false);
                            }
                          }}
                        >
                          {t("settings.securityAuditBtn")}
                        </button>
                      </div>
                      <Show when={auditReport()}>
                        {(rep) => (
                          <div class="audit-summary-card" data-testid="security-audit-card">
                            <div class="audit-summary-head">
                              <span class={`badge ${rep().passed ? "success" : "danger"}`}>
                                {rep().passed
                                  ? t("settings.securityAuditPassed")
                                  : t("settings.securityAuditFailed")}
                              </span>
                              <span class="mono" style={{ "font-size": "11px" }}>
                                {rep().dbWalShmChecked ? "✓ " : "✕ "}
                                {t("settings.securityAuditStorage")} ·{" "}
                                {rep().ramPinnedKeys ? "✓ " : "✕ "}
                                {t("settings.securityAuditWin32")} ·{" "}
                                {rep().plaintextLeaksFound === 0 ? "✓ " : "✕ "}
                                {t("settings.securityAuditNetwork")} (
                                {t("settings.securityAuditCounts", {
                                  files: rep().scannedFiles,
                                  leaks: rep().plaintextLeaksFound,
                                })}
                                )
                              </span>
                            </div>
                            <Show when={rep().findings.length > 0}>
                              <ul class="audit-summary-list danger">
                                <For each={rep().findings}>{(chk) => <li>{chk}</li>}</For>
                              </ul>
                            </Show>
                          </div>
                        )}
                      </Show>
                    </div>
                  </div>
                </div>
              </Show>

              {/* 5. YEDEKLEME */}
              <Show when={s.settingsTab() === "backup"}>
                <div>
                  <h3 class="settings-group-title">{t("settings.groupPortableBackup")}</h3>
                  <div class="settings-group">
                    <div class="setting-stack">
                      <span class="setting-desc">
                        Parolanızı girip tek tıkla şifreli yedek alın veya seçtiğiniz yedekten geri
                        yükleyin.
                      </span>
                      <div
                        style={{
                          display: "flex",
                          gap: "8px",
                          "align-items": "center",
                          "flex-wrap": "wrap",
                        }}
                      >
                        <input
                          type="password"
                          class="input"
                          style={{ flex: "1", "min-width": "180px" }}
                          aria-label={t("settings.backupPathAria")}
                          placeholder={t("settings.backupPwdPlaceholder")}
                          value={backupPwd()}
                          onInput={(e) => setBackupPwd(e.currentTarget.value)}
                        />
                        <button
                          type="button"
                          class="btn sm primary"
                          onClick={async () => {
                            try {
                              const dir =
                                manualBackupDir().trim() || (await systemDefaultBackupDir());
                              if (dir && !manualBackupDir().trim()) setManualBackupDir(dir);
                              const now = new Date();
                              const pad = (n: number) => String(n).padStart(2, "0");
                              const stamp = `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}_${pad(now.getHours())}-${pad(now.getMinutes())}-${pad(now.getSeconds())}`;
                              const sep = dir.includes("/") && !dir.includes("\\") ? "/" : "\\";
                              const cleanDir = dir.replace(/[\\/]+$/, "");
                              const destPath = `${cleanDir}${sep}panom_yedek_${stamp}.panombackup`;
                              const sum = await releaseExportPanombackup(destPath, backupPwd());
                              s.toast(
                                t("settings.exportedToast", {
                                  notes: sum.noteCount,
                                  cats: sum.folderCount,
                                }),
                              );
                            } catch (e) {
                              s.toast(formatIpcError(e));
                            }
                          }}
                        >
                          {t("settings.exportBtn")}
                        </button>
                        <button
                          type="button"
                          class="btn sm success"
                          onClick={async () => {
                            try {
                              const dir =
                                manualBackupDir().trim() || (await systemDefaultBackupDir());
                              let chosen = await systemPickBackupFile(dir);
                              if (!chosen) {
                                if (isTauriRuntime()) return;
                                chosen = `${dir.replace(/[\\/]+$/, "")}\\panom_yedek.panombackup`;
                              }
                              const sum = await releaseRestorePanombackup(
                                chosen,
                                backupPwd(),
                                "merge",
                              );
                              await s.hydrateFromBackend();
                              s.toast(t("settings.restoredToast", { notes: sum.noteCount }));
                            } catch (e) {
                              s.toast(formatIpcError(e));
                            }
                          }}
                        >
                          {t("settings.restoreBtn")}
                        </button>
                      </div>
                      <div
                        style={{
                          display: "flex",
                          "justify-content": "space-between",
                          "align-items": "center",
                          gap: "8px",
                          "padding-top": "4px",
                          "border-top": "1px solid var(--border-subtle, rgba(255,255,255,0.08))",
                        }}
                      >
                        <span class="setting-desc mono" style={{ "word-break": "break-all" }}>
                          Kayıt yeri: {manualBackupDir() || "Belgelerim\\Panom Yedekler"}
                        </span>
                        <button
                          type="button"
                          class="btn xs"
                          onClick={async () => {
                            try {
                              const picked = await systemPickBackupFolder(manualBackupDir());
                              if (picked) setManualBackupDir(picked);
                            } catch (e) {
                              s.toast(formatIpcError(e));
                            }
                          }}
                        >
                          Değiştir
                        </button>
                      </div>
                    </div>
                  </div>
                </div>

                <div>
                  <h3 class="settings-group-title">{t("settings.groupAutoBackup")}</h3>
                  <div class="settings-group">
                    <div class="setting-stack">
                      <div
                        style={{
                          display: "flex",
                          "justify-content": "space-between",
                          "align-items": "center",
                          gap: "12px",
                        }}
                      >
                        <span class="setting-desc">
                          Her not ekleme, düzenleme veya silmede otomatik yedek alır. Klasörde
                          sadece son 20 yedeği tutar, eskileri siler.
                        </span>
                        <button
                          type="button"
                          class={`btn sm ${s.appearance().autoBackupEnabled ? "success" : "primary"}`}
                          onClick={async () => {
                            const dir = autoDirInput().trim();
                            const enabling = !s.appearance().autoBackupEnabled;
                            const newPwd = autoPwdInput().trim();
                            try {
                              if (newPwd) {
                                const ok = await systemSetAutoBackupPassword(newPwd);
                                setAutoPwdInput("");
                                s.setAppearance({ ...s.appearance(), autoBackupPasswordSet: ok });
                              }
                              if (enabling && !dir) {
                                s.toast(t("settings.enterDirErr"));
                                return;
                              }
                              if (enabling && !newPwd && !s.appearance().autoBackupPasswordSet) {
                                s.toast(t("settings.enterPwdErr"));
                                return;
                              }
                              await saveAppearancePatch({
                                autoBackupEnabled: enabling,
                                autoBackupDir: dir,
                              });
                              if (dir) {
                                const cnt = await systemCountAutoBackups(dir).catch(() => 0);
                                setAutoBackupCount(cnt);
                              }
                            } catch (e) {
                              s.toast(formatIpcError(e));
                            }
                          }}
                        >
                          {s.appearance().autoBackupEnabled
                            ? t("settings.autoBackupOnBtn")
                            : t("settings.autoBackupOffBtn")}
                        </button>
                      </div>

                      <div
                        style={{
                          display: "flex",
                          "flex-wrap": "wrap",
                          gap: "4px",
                          "align-items": "center",
                        }}
                        data-testid="settings-backup-presets"
                      >
                        <For each={backupPresets()}>
                          {(preset) => (
                            <button
                              type="button"
                              class={`btn xs ${autoDirInput().trim() === preset.path ? "primary" : ""}`}
                              data-testid={`settings-backup-preset-${preset.id}`}
                              title={preset.path}
                              onClick={() => {
                                setAutoDirInput(preset.path);
                                void systemCountAutoBackups(preset.path)
                                  .then((cnt) => setAutoBackupCount(cnt))
                                  .catch(() => {});
                              }}
                            >
                              {preset.isCloud ? "☁ " : "📁 "}
                              {preset.label}
                            </button>
                          )}
                        </For>
                        <button
                          type="button"
                          class="btn xs"
                          onClick={async () => {
                            try {
                              const picked = await systemPickBackupFolder(autoDirInput());
                              if (picked) {
                                setAutoDirInput(picked);
                                const cnt = await systemCountAutoBackups(picked).catch(() => 0);
                                setAutoBackupCount(cnt);
                              }
                            } catch (e) {
                              s.toast(formatIpcError(e));
                            }
                          }}
                        >
                          📂 Klasör Seç
                        </button>
                      </div>

                      <div style={{ display: "flex", gap: "8px", "flex-wrap": "wrap" }}>
                        <input
                          class="input mono"
                          style={{ flex: "1", "min-width": "200px" }}
                          placeholder={t("settings.autoDirPlaceholder")}
                          value={autoDirInput()}
                          onInput={(e) => setAutoDirInput(e.currentTarget.value)}
                        />
                        <input
                          type="password"
                          class="input"
                          style={{ flex: "1", "min-width": "180px" }}
                          aria-label={t("settings.autoPwdAria")}
                          placeholder={
                            s.appearance().autoBackupPasswordSet
                              ? `${t("settings.pwdSavedBadge")} (değiştirmek için yazın)`
                              : t("settings.autoPwdPlaceholder")
                          }
                          value={autoPwdInput()}
                          onInput={(e) => setAutoPwdInput(e.currentTarget.value)}
                        />
                      </div>

                      <div
                        style={{
                          display: "flex",
                          "justify-content": "space-between",
                          "align-items": "center",
                          gap: "8px",
                          "flex-wrap": "wrap",
                          "padding-top": "4px",
                          "border-top": "1px solid var(--border-subtle, rgba(255,255,255,0.08))",
                        }}
                      >
                        <div
                          style={{
                            display: "flex",
                            gap: "6px",
                            "align-items": "center",
                            "flex-wrap": "wrap",
                          }}
                        >
                          <span class="badge">
                            {(s.appearance().lastAutoBackupMs ?? 0) > 0
                              ? `${t("settings.lastAutoBackupPrefix")} ${new Intl.DateTimeFormat(
                                  activeLanguageInfo().bcp47,
                                  { dateStyle: "short", timeStyle: "short" },
                                ).format(new Date(s.appearance().lastAutoBackupMs ?? 0))}`
                              : t("settings.lastAutoBackupNever")}
                          </span>
                          <span class="badge">Klasörde {autoBackupCount()} / 20 yedek</span>
                        </div>
                        <button
                          type="button"
                          class="btn xs"
                          onClick={async () => {
                            const dir = autoDirInput().trim();
                            const newPwd = autoPwdInput().trim();
                            try {
                              if (newPwd) {
                                const ok = await systemSetAutoBackupPassword(newPwd);
                                setAutoPwdInput("");
                                s.setAppearance({ ...s.appearance(), autoBackupPasswordSet: ok });
                              }
                              if (dir && dir !== s.appearance().autoBackupDir) {
                                await systemUpdateAppearance({
                                  ...s.appearance(),
                                  autoBackupDir: dir,
                                });
                              }
                              const sum = await systemRunAutoBackupNow();
                              await s.hydrateFromBackend();
                              if (dir) {
                                const cnt = await systemCountAutoBackups(dir).catch(() => 0);
                                setAutoBackupCount(cnt);
                              }
                              s.toast(t("settings.autoBackupDone", { notes: sum.noteCount }));
                            } catch (e) {
                              s.toast(formatIpcError(e));
                            }
                          }}
                        >
                          {t("settings.backupNowBtn")}
                        </button>
                      </div>
                    </div>
                  </div>
                </div>

                <div>
                  <h3 class="settings-group-title">{t("settings.localDbBackups")}</h3>
                  <div class="settings-group">
                    <div class="setting-row">
                      <span class="setting-label">{t("settings.localDbBackups")}</span>
                      <button
                        type="button"
                        class="btn xs"
                        onClick={async () => {
                          try {
                            if (isTauriRuntime()) {
                              await storageCreateBackup();
                              await s.hydrateFromBackend();
                            }
                            s.toast(t("settings.instantBackupDone"));
                          } catch (e) {
                            s.toast(formatIpcError(e));
                          }
                        }}
                      >
                        {t("settings.instantBackupBtn")}
                      </button>
                    </div>

                    <div class="setting-row">
                      <div class="setting-info">
                        <span class="setting-label">{t("settings.quotaSweepLabel")}</span>
                        <span class="setting-desc">{t("settings.quotaSweepDesc")}</span>
                        <Show when={quotaResult()}>
                          {(q) => (
                            <span class="setting-desc mono" data-testid="quota-sweep-result">
                              {t("settings.quotaSweepDone", {
                                purged: q().purged,
                                evicted: q().evicted,
                                kb: q().kb,
                              })}
                            </span>
                          )}
                        </Show>
                      </div>
                      <button
                        type="button"
                        class="btn xs"
                        onClick={async () => {
                          try {
                            const res = await storageRunQuotaSweep();
                            const diag = await getStorageDiagnostics().catch(() => null);
                            const kb = diag
                              ? Math.round((diag.dbBytes + diag.blobsBytes) / 1024)
                              : 0;
                            const summary = {
                              purged: res.removedRows,
                              evicted: res.orphanRemoved,
                              kb,
                            };
                            setQuotaResult(summary);
                            await s.hydrateFromBackend();
                            s.toast(t("settings.quotaSweepDone", summary));
                          } catch (e) {
                            s.toast(formatIpcError(e));
                          }
                        }}
                      >
                        {t("settings.quotaSweepBtn")}
                      </button>
                    </div>

                    <For each={s.backups().slice(0, 4)}>
                      {(bk) => (
                        <div class="setting-row">
                          <span class="mono" style={{ "font-size": "11.5px" }}>
                            {bk.fileName}
                          </span>
                          <button
                            type="button"
                            class="btn xs success"
                            onClick={async () => {
                              try {
                                await storageRestoreBackup(bk.path);
                                await s.hydrateFromBackend();
                                s.toast(t("settings.localRestored"));
                              } catch (e) {
                                s.toast(formatIpcError(e));
                              }
                            }}
                          >
                            {t("common.restore")}
                          </button>
                        </div>
                      )}
                    </For>
                  </div>
                </div>

                <div>
                  <h3 class="settings-group-title">{t("settings.groupStorage")}</h3>
                  <div class="settings-group">
                    <div class="setting-stack storage-meter-wrap">
                      <div
                        style={{
                          display: "flex",
                          "justify-content": "space-between",
                          "align-items": "center",
                          gap: "8px",
                        }}
                      >
                        <span class="setting-label">{t("settings.storageUsageLabel")}</span>
                        <span class="badge mono" data-testid="storage-usage-text">
                          {(() => {
                            const diag = s.storageDiag();
                            const usedMb = diag
                              ? Math.round(
                                  ((diag.dbBytes + diag.blobsBytes) / (1024 * 1024)) * 10,
                                ) / 10
                              : 0;
                            return `${usedMb} MB / ${s.storageConfig().maxDiskMb} MB`;
                          })()}
                        </span>
                      </div>
                      {(() => {
                        const diag = s.storageDiag();
                        const usedBytes = diag ? diag.dbBytes + diag.blobsBytes : 0;
                        const maxBytes = Math.max(1, s.storageConfig().maxDiskMb) * 1024 * 1024;
                        const pct = Math.min(100, Math.round((usedBytes / maxBytes) * 100));
                        const tone = pct >= 90 ? "danger" : pct >= 70 ? "warn" : "";
                        return (
                          <div class="storage-meter-track">
                            <div
                              class={`storage-meter-fill ${tone}`}
                              style={{ width: `${Math.max(2, pct)}%` }}
                            />
                          </div>
                        );
                      })()}
                    </div>

                    <div class="setting-row">
                      <span class="setting-label">{t("settings.maxHistoryItemsLabel")}</span>
                      <select
                        class="select"
                        aria-label={t("settings.maxHistoryItemsLabel")}
                        value={String(s.storageConfig().maxHistoryItems)}
                        onChange={(e) =>
                          void s.saveStorageConfigPatch(
                            { maxHistoryItems: Number(e.currentTarget.value) },
                            t("settings.savedToast"),
                          )
                        }
                      >
                        <option value="50">50</option>
                        <option value="100">100</option>
                        <option value="250">250</option>
                        <option value="500">500</option>
                        <option value="1000">1000</option>
                        <option value="2000">2000</option>
                      </select>
                    </div>

                    <div class="setting-row">
                      <span class="setting-label">{t("settings.maxDiskMbLabel")}</span>
                      <select
                        class="select"
                        aria-label={t("settings.maxDiskMbLabel")}
                        value={String(s.storageConfig().maxDiskMb)}
                        onChange={(e) =>
                          void s.saveStorageConfigPatch(
                            { maxDiskMb: Number(e.currentTarget.value) },
                            t("settings.savedToast"),
                          )
                        }
                      >
                        <option value="128">128 MB</option>
                        <option value="256">256 MB</option>
                        <option value="512">512 MB</option>
                        <option value="1024">1024 MB</option>
                      </select>
                    </div>

                    <div class="setting-stack">
                      <div class="setting-row">
                        <div class="setting-info">
                          <span class="setting-label">{t("settings.unpinnedRetentionLabel")}</span>
                          <Show
                            when={
                              retentionPreviewCount() !== null && pendingRetentionDays() === null
                            }
                          >
                            <span class="setting-desc" data-testid="retention-preview-count">
                              {t("settings.retentionPreviewCount", {
                                n: retentionPreviewCount() ?? 0,
                              })}
                            </span>
                          </Show>
                        </div>
                        <select
                          class="select"
                          aria-label={t("settings.unpinnedRetentionLabel")}
                          value={String(
                            pendingRetentionDays() ?? s.storageConfig().unpinnedRetentionDays ?? 0,
                          )}
                          onChange={async (e) => {
                            const raw = Number(e.currentTarget.value);
                            const prev = s.storageConfig().unpinnedRetentionDays ?? 0;
                            const tightening = raw > 0 && (prev === 0 || raw < prev);
                            if (tightening) {
                              const count = await storagePreviewRetentionPurge(raw).catch(() => 0);
                              if (count > 0) {
                                setPendingRetentionDays(raw);
                                setPendingRetentionCount(count);
                                return;
                              }
                            }
                            setPendingRetentionDays(null);
                            void s.saveStorageConfigPatch(
                              { unpinnedRetentionDays: raw > 0 ? raw : null },
                              t("settings.savedToast"),
                            );
                          }}
                        >
                          <option value="0">{t("settings.retentionNever")}</option>
                          <option value="1">{t("settings.retention24h")}</option>
                          <option value="7">{t("settings.retentionDays", { n: 7 })}</option>
                          <option value="30">{t("settings.retentionDays", { n: 30 })}</option>
                        </select>
                      </div>
                      <Show when={pendingRetentionDays() !== null}>
                        <div class="inline-confirm" data-testid="retention-confirm-bar">
                          <span class="setting-desc" data-testid="retention-preview-count">
                            {t("settings.retentionConfirmMsg", { n: pendingRetentionCount() })}
                          </span>
                          <div style={{ display: "flex", gap: "6px" }}>
                            <button
                              type="button"
                              class="btn xs danger"
                              data-testid="retention-confirm-apply"
                              onClick={() => {
                                const days = pendingRetentionDays();
                                setPendingRetentionDays(null);
                                if (days && days > 0) {
                                  void s.saveStorageConfigPatch(
                                    { unpinnedRetentionDays: days },
                                    t("settings.savedToast"),
                                  );
                                }
                              }}
                            >
                              {t("settings.retentionApplyBtn")}
                            </button>
                            <button
                              type="button"
                              class="btn xs"
                              data-testid="retention-confirm-cancel"
                              onClick={() => setPendingRetentionDays(null)}
                            >
                              {t("common.cancel")}
                            </button>
                          </div>
                        </div>
                      </Show>
                    </div>
                  </div>
                </div>

                <MigrationBackupSettings />
              </Show>

              <Show when={s.settingsTab() === "sync"}>
                <SyncSettingsTab />
              </Show>
            </div>
          </div>
        </div>
      </dialog>
    </Show>
  );
}
