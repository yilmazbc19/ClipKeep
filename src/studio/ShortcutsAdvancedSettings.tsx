import { createSignal, For, onMount, Show } from "solid-js";
import { t } from "../lib/i18n";
import {
  type AppRule,
  type ClipboardRule,
  type ClipboardRuleAction,
  formatIpcError,
  getOcrTelemetry,
  type OcrTelemetrySnapshot,
  openWindowsLanguageSettings,
  type PasteRuleMethod,
  type PopupSizePreset,
  type RecentAppEntry,
  rulesListClipboardRules,
  rulesSaveClipboardRules,
  systemDeleteAppRule,
  systemGetState,
  systemUpsertAppRule,
  type TransformsStateSnapshot,
  transformsGetState,
  transformsUpdateConfig,
  updateOcrConfig,
  type WorkProfile,
} from "../lib/ipc";
import { useStudio } from "./StudioContext";

const PASTE_METHOD_KEYS: Record<
  PasteRuleMethod,
  | "settings.pasteMethodAuto"
  | "settings.pasteMethodCtrlV"
  | "settings.pasteMethodCtrlShiftV"
  | "settings.pasteMethodShiftInsert"
  | "settings.pasteMethodUnicode"
> = {
  auto: "settings.pasteMethodAuto",
  ctrl_v: "settings.pasteMethodCtrlV",
  ctrl_shift_v: "settings.pasteMethodCtrlShiftV",
  shift_insert: "settings.pasteMethodShiftInsert",
  type_unicode: "settings.pasteMethodUnicode",
  uia_value: "settings.pasteMethodUnicode",
};

const PASTE_METHODS: PasteRuleMethod[] = [
  "auto",
  "ctrl_v",
  "ctrl_shift_v",
  "shift_insert",
  "type_unicode",
];

export function ShortcutsAdvancedSettings() {
  const s = useStudio();

  const [ocrTel, setOcrTel] = createSignal<OcrTelemetrySnapshot | null>(null);
  const [txState, setTxState] = createSignal<TransformsStateSnapshot | null>(null);
  const [rules, setRules] = createSignal<AppRule[]>([]);
  const [profiles, setProfiles] = createSignal<WorkProfile[]>([]);
  const [recentApps, setRecentApps] = createSignal<RecentAppEntry[]>([]);

  const [ruleProc, setRuleProc] = createSignal("");
  const [ruleBlock, setRuleBlock] = createSignal(false);
  const [ruleMethod, setRuleMethod] = createSignal<PasteRuleMethod>("auto");
  const [ruleProfileId, setRuleProfileId] = createSignal("");
  const [ruleForcePlain, setRuleForcePlain] = createSignal(false);
  const [rulePopupSize, setRulePopupSize] = createSignal<"" | PopupSizePreset>("");
  const [ruleNote, setRuleNote] = createSignal("");

  const [cbRules, setCbRules] = createSignal<ClipboardRule[]>([]);
  const [cbName, setCbName] = createSignal("");
  const [cbProc, setCbProc] = createSignal("");
  const [cbKind, setCbKind] = createSignal("");
  const [cbRegex, setCbRegex] = createSignal("");
  const [cbActionKind, setCbActionKind] =
    createSignal<ClipboardRuleAction["kind"]>("cleanUrlTracking");
  const [cbProfileId, setCbProfileId] = createSignal("work");
  const [cbRewrite, setCbRewrite] = createSignal(false);
  const [editingCbRuleId, setEditingCbRuleId] = createSignal<string | null>(null);

  const resetCbRuleForm = () => {
    setEditingCbRuleId(null);
    setCbName("");
    setCbProc("");
    setCbKind("");
    setCbRegex("");
    setCbActionKind("cleanUrlTracking");
    setCbProfileId("work");
    setCbRewrite(false);
  };

  const loadAll = async () => {
    const [ocr, tx, sys, autoRules] = await Promise.all([
      getOcrTelemetry().catch(() => null),
      transformsGetState().catch(() => null),
      systemGetState().catch(() => null),
      rulesListClipboardRules().catch(() => [] as ClipboardRule[]),
    ]);
    if (ocr) setOcrTel(ocr);
    if (tx) setTxState(tx);
    if (sys) {
      setRules(sys.appRules);
      setProfiles(sys.profiles);
      setRecentApps(sys.recentApps);
    }
    setCbRules(autoRules);
  };

  const persistCbRules = async (next: ClipboardRule[]) => {
    try {
      const saved = await rulesSaveClipboardRules(next);
      setCbRules(saved);
      s.toast(t("settings.savedToast"));
    } catch (e) {
      s.toast(formatIpcError(e));
    }
  };

  onMount(() => {
    void loadAll();
  });

  const saveOcrPatch = async (patch: Partial<OcrTelemetrySnapshot["config"]>) => {
    const cur = ocrTel();
    if (!cur) return;
    const nextCfg = { ...cur.config, ...patch };
    setOcrTel({ ...cur, config: nextCfg });
    try {
      const updated = await updateOcrConfig(nextCfg);
      setOcrTel(updated);
      s.toast(t("settings.savedToast"));
    } catch (e) {
      setOcrTel(cur);
      s.toast(formatIpcError(e));
    }
  };

  const saveTxPatch = async (patch: Partial<TransformsStateSnapshot["config"]>) => {
    const cur = txState();
    if (!cur) return;
    const nextCfg = { ...cur.config, ...patch };
    setTxState({ ...cur, config: nextCfg });
    try {
      const saved = await transformsUpdateConfig(nextCfg);
      setTxState({ ...cur, config: saved });
      await s.refreshInputTelemetry();
      s.toast(t("settings.savedToast"));
    } catch (e) {
      setTxState(cur);
      s.toast(formatIpcError(e));
    }
  };

  const saveRule = async (override?: Partial<AppRule>) => {
    const proc = (override?.processName ?? ruleProc()).trim().toLowerCase();
    if (!proc) return;
    const payload: AppRule = {
      processName: proc,
      blockTrigger: override?.blockTrigger ?? ruleBlock(),
      pasteMethod: override?.pasteMethod ?? ruleMethod(),
      autoProfileId:
        override?.autoProfileId !== undefined ? override.autoProfileId : ruleProfileId() || null,
      forcePlainPaste: override?.forcePlainPaste ?? ruleForcePlain(),
      popupSize: override?.popupSize !== undefined ? override.popupSize : rulePopupSize() || null,
      note: override?.note ?? ruleNote().trim(),
      updatedAt: Date.now(),
    };
    try {
      const saved = await systemUpsertAppRule(payload);
      setRules((prev) => [saved, ...prev.filter((r) => r.processName !== saved.processName)]);
      setRuleProc("");
      setRuleNote("");
      s.toast(t("settings.ruleSavedToast", { proc: saved.processName }));
    } catch (e) {
      s.toast(formatIpcError(e));
    }
  };

  const removeRule = async (proc: string) => {
    try {
      await systemDeleteAppRule(proc);
      setRules((prev) => prev.filter((r) => r.processName !== proc));
      s.toast(t("settings.ruleDeletedToast", { proc }));
    } catch (e) {
      s.toast(formatIpcError(e));
    }
  };

  return (
    <>
      <Show when={ocrTel()}>
        {(ot) => (
          <div>
            <h3 class="settings-group-title">{t("settings.groupOcr")}</h3>
            <div class="settings-group">
              <div class="setting-row">
                <div class="setting-info">
                  <span class="setting-label">{t("settings.ocrEnabledLabel")}</span>
                  <span class="setting-desc">{t("settings.ocrEnabledDesc")}</span>
                </div>
                <button
                  type="button"
                  class={`btn sm ${ot().config.enabled ? "success" : ""}`}
                  aria-pressed={ot().config.enabled}
                  onClick={() => void saveOcrPatch({ enabled: !ot().config.enabled })}
                >
                  {ot().config.enabled ? t("common.on") : t("common.off")}
                </button>
              </div>

              <div class="setting-row">
                <span class="setting-label">{t("settings.ocrLangLabel")}</span>
                <div style={{ display: "flex", gap: "6px", "align-items": "center" }}>
                  <select
                    class="select"
                    aria-label={t("settings.ocrLangLabel")}
                    value={ot().config.preferredLanguage}
                    onChange={(e) =>
                      void saveOcrPatch({ preferredLanguage: e.currentTarget.value })
                    }
                  >
                    <For each={ot().availableLanguages}>
                      {(lang) => <option value={lang.tag}>{lang.displayName}</option>}
                    </For>
                  </select>
                  <button
                    type="button"
                    class="btn xs"
                    onClick={() => void openWindowsLanguageSettings()}
                  >
                    {t("settings.ocrWinLangBtn")}
                  </button>
                </div>
              </div>

              <div class="setting-row">
                <span class="setting-label">{t("settings.ocrAutoInvertLabel")}</span>
                <button
                  type="button"
                  class={`btn sm ${ot().config.autoInvertDark ? "success" : ""}`}
                  aria-pressed={ot().config.autoInvertDark}
                  onClick={() => void saveOcrPatch({ autoInvertDark: !ot().config.autoInvertDark })}
                >
                  {ot().config.autoInvertDark ? t("common.on") : t("common.off")}
                </button>
              </div>

              <div class="setting-row">
                <span class="setting-label">{t("settings.ocrSnipAutoPasteLabel")}</span>
                <button
                  type="button"
                  class={`btn sm ${ot().config.snipAutoPaste ? "success" : ""}`}
                  aria-pressed={ot().config.snipAutoPaste}
                  onClick={() => void saveOcrPatch({ snipAutoPaste: !ot().config.snipAutoPaste })}
                >
                  {ot().config.snipAutoPaste ? t("common.on") : t("common.off")}
                </button>
              </div>

              <div class="setting-row">
                <span class="setting-label">{t("settings.ocrAutoBgLabel")}</span>
                <button
                  type="button"
                  class={`btn sm ${ot().config.autoOcrBackground !== false ? "success" : ""}`}
                  aria-pressed={ot().config.autoOcrBackground !== false}
                  onClick={() =>
                    void saveOcrPatch({
                      autoOcrBackground: !(ot().config.autoOcrBackground !== false),
                    })
                  }
                >
                  {ot().config.autoOcrBackground !== false ? t("common.on") : t("common.off")}
                </button>
              </div>
            </div>
          </div>
        )}
      </Show>

      <Show when={txState()}>
        {(tx) => (
          <div>
            <h3 class="settings-group-title">{t("settings.groupQuickActions")}</h3>
            <div class="settings-group">
              <div class="setting-row">
                <span class="setting-label">{t("settings.qaEnabledLabel")}</span>
                <button
                  type="button"
                  class={`btn sm ${tx().config.quickActionsEnabled ? "success" : ""}`}
                  aria-pressed={tx().config.quickActionsEnabled}
                  onClick={() =>
                    void saveTxPatch({ quickActionsEnabled: !tx().config.quickActionsEnabled })
                  }
                >
                  {tx().config.quickActionsEnabled ? t("common.on") : t("common.off")}
                </button>
              </div>

              <div class="setting-row">
                <span class="setting-label">{t("settings.qaSmartSuggestLabel")}</span>
                <button
                  type="button"
                  class={`btn sm ${tx().config.enableSmartSuggestions ? "success" : ""}`}
                  aria-pressed={tx().config.enableSmartSuggestions}
                  onClick={() =>
                    void saveTxPatch({
                      enableSmartSuggestions: !tx().config.enableSmartSuggestions,
                    })
                  }
                >
                  {tx().config.enableSmartSuggestions ? t("common.on") : t("common.off")}
                </button>
              </div>

              <div class="setting-row">
                <span class="setting-label">{t("settings.qaSpellLabel")}</span>
                <button
                  type="button"
                  class={`btn sm ${tx().config.enableWindowsSpellCheck ? "success" : ""}`}
                  aria-pressed={tx().config.enableWindowsSpellCheck}
                  onClick={() =>
                    void saveTxPatch({
                      enableWindowsSpellCheck: !tx().config.enableWindowsSpellCheck,
                    })
                  }
                >
                  {tx().config.enableWindowsSpellCheck ? t("common.on") : t("common.off")}
                </button>
              </div>
            </div>
          </div>
        )}
      </Show>

      <div>
        <h3 class="settings-group-title">{t("settings.groupAppRules")}</h3>
        <div class="settings-group">
          <div class="setting-stack">
            <div class="setting-desc">{t("settings.appRulesDesc")}</div>

            <Show when={recentApps().length > 0}>
              <div class="rules-recent-chips">
                <span class="setting-desc" style={{ "margin-inline-end": "4px" }}>
                  {t("settings.recentAppsLabel")}:
                </span>
                <For each={recentApps().slice(0, 6)}>
                  {(app) => (
                    <button
                      type="button"
                      class="btn xs"
                      onClick={() => setRuleProc(app.processName)}
                    >
                      {app.processName}
                    </button>
                  )}
                </For>
              </div>
            </Show>

            <div class="rules-recent-chips">
              <button
                type="button"
                class="btn xs"
                onClick={() => {
                  if (!ruleProc().trim()) setRuleProc("windowsterminal.exe");
                  setRuleMethod("ctrl_shift_v");
                  setRuleBlock(false);
                }}
              >
                {t("settings.rulePresetTerminal")}
              </button>
              <button
                type="button"
                class="btn xs"
                onClick={() => {
                  setRuleMethod("auto");
                  setRuleBlock(true);
                }}
              >
                {t("settings.rulePresetGame")}
              </button>
              <button
                type="button"
                class="btn xs"
                onClick={() => {
                  setRuleMethod("type_unicode");
                  setRuleBlock(false);
                }}
              >
                {t("settings.rulePresetUnicode")}
              </button>
            </div>

            <div style={{ display: "grid", "grid-template-columns": "1fr 1fr", gap: "6px" }}>
              <input
                class="input mono"
                aria-label={t("settings.ruleProcPlaceholder")}
                placeholder={t("settings.ruleProcPlaceholder")}
                value={ruleProc()}
                onInput={(e) => setRuleProc(e.currentTarget.value)}
              />
              <select
                class="select"
                aria-label={t("settings.ruleMethodLabel")}
                value={ruleMethod()}
                onChange={(e) => setRuleMethod(e.currentTarget.value as PasteRuleMethod)}
              >
                <For each={PASTE_METHODS}>
                  {(m) => <option value={m}>{t(PASTE_METHOD_KEYS[m])}</option>}
                </For>
              </select>
            </div>

            <div style={{ display: "grid", "grid-template-columns": "1fr 1fr auto", gap: "6px" }}>
              <select
                class="select"
                aria-label={t("settings.ruleProfileLabel")}
                value={ruleProfileId()}
                onChange={(e) => setRuleProfileId(e.currentTarget.value)}
              >
                <option value="">-</option>
                <For each={profiles()}>{(p) => <option value={p.id}>{p.name}</option>}</For>
              </select>
              <input
                class="input"
                placeholder={t("settings.ruleNotePlaceholder")}
                value={ruleNote()}
                onInput={(e) => setRuleNote(e.currentTarget.value)}
              />
              <button
                type="button"
                class="btn sm"
                aria-pressed={ruleBlock()}
                onClick={() => setRuleBlock((v) => !v)}
              >
                {t("settings.ruleBlockLabel")}: {ruleBlock() ? t("common.on") : t("common.off")}
              </button>
            </div>

            <div style={{ display: "grid", "grid-template-columns": "1fr 1fr", gap: "6px" }}>
              <button
                type="button"
                class="btn sm"
                data-testid="settings-rule-force-plain"
                aria-pressed={ruleForcePlain()}
                onClick={() => setRuleForcePlain((v) => !v)}
              >
                {t("settings.ruleForcePlain")}:{" "}
                {ruleForcePlain() ? t("common.on") : t("common.off")}
              </button>
              <select
                class="select"
                data-testid="settings-rule-popup-size"
                aria-label={t("settings.rulePopupSize")}
                value={rulePopupSize()}
                onChange={(e) => setRulePopupSize(e.currentTarget.value as "" | PopupSizePreset)}
              >
                <option value="">{t("settings.rulePopupSize")}: -</option>
                <option value="sm">S</option>
                <option value="md">M</option>
                <option value="lg">L</option>
              </select>
            </div>

            <div>
              <button
                type="button"
                class="btn sm primary"
                disabled={!ruleProc().trim()}
                onClick={() => void saveRule()}
              >
                {t("settings.ruleSaveBtn")}
              </button>
            </div>
          </div>

          <For each={rules()}>
            {(r) => (
              <div class="rule-row-card">
                <div style={{ "min-width": "0" }}>
                  <div class="setting-label mono">{r.processName}</div>
                  <div class="setting-desc">
                    {r.pasteMethod}
                    {r.blockTrigger ? ` · ${t("settings.ruleBlockLabel")}` : ""}
                    {r.autoProfileId ? ` · ${r.autoProfileId}` : ""}
                    {r.forcePlainPaste ? ` · ${t("settings.ruleForcePlain")}` : ""}
                    {r.popupSize ? ` · ${r.popupSize.toUpperCase()}` : ""}
                    {r.note ? ` · ${r.note}` : ""}
                  </div>
                </div>
                <div style={{ display: "flex", gap: "4px" }}>
                  <button
                    type="button"
                    class="btn xs"
                    onClick={() => {
                      setRuleProc(r.processName);
                      setRuleMethod(r.pasteMethod);
                      setRuleBlock(r.blockTrigger);
                      setRuleProfileId(r.autoProfileId ?? "");
                      setRuleForcePlain(Boolean(r.forcePlainPaste));
                      setRulePopupSize((r.popupSize as "" | PopupSizePreset | null) ?? "");
                      setRuleNote(r.note);
                    }}
                  >
                    {t("common.edit")}
                  </button>
                  <button
                    type="button"
                    class="btn xs danger"
                    onClick={() => void removeRule(r.processName)}
                  >
                    {t("common.delete")}
                  </button>
                </div>
              </div>
            )}
          </For>
        </div>
      </div>

      <div>
        <h3 class="settings-group-title">{t("rules.sectionTitle")}</h3>
        <div class="settings-group" style={{ gap: "10px", padding: "12px 14px" }}>
          <div class="setting-desc">{t("rules.sectionDesc")}</div>
          <div style={{ display: "flex", "flex-wrap": "wrap", gap: "6px" }}>
            <button
              type="button"
              class="btn xs"
              data-testid="rules-preset-utm"
              onClick={() =>
                void persistCbRules([
                  ...cbRules(),
                  {
                    id: `rule-${Date.now()}`,
                    name: t("rules.presetUtmName"),
                    enabled: true,
                    contentKind: "url",
                    action: { kind: "cleanUrlTracking" },
                    rewriteLiveClipboard: true,
                  },
                ])
              }
            >
              + {t("rules.presetUtmName")}
            </button>
            <button
              type="button"
              class="btn xs"
              data-testid="rules-preset-json"
              onClick={() =>
                void persistCbRules([
                  ...cbRules(),
                  {
                    id: `rule-${Date.now()}`,
                    name: t("rules.presetJsonName"),
                    enabled: true,
                    contentRegex: "^\\s*[{\\[]",
                    action: { kind: "formatJsonPretty" },
                    rewriteLiveClipboard: false,
                  },
                ])
              }
            >
              + {t("rules.presetJsonName")}
            </button>
          </div>

          <div
            style={{
              display: "grid",
              "grid-template-columns": "1fr 1fr",
              gap: "6px",
            }}
          >
            <input
              class="input"
              placeholder={t("rules.namePlaceholder")}
              value={cbName()}
              onInput={(e) => setCbName(e.currentTarget.value)}
            />
            <input
              class="input mono"
              placeholder={t("rules.procPlaceholder")}
              value={cbProc()}
              onInput={(e) => setCbProc(e.currentTarget.value)}
            />
            <select
              class="select"
              value={cbKind()}
              onChange={(e) => setCbKind(e.currentTarget.value)}
            >
              <option value="">{t("rules.anyKind")}</option>
              <option value="url">URL</option>
              <option value="text">Text</option>
              <option value="code">Code</option>
            </select>
            <input
              class="input mono"
              placeholder={t("rules.regexPlaceholder")}
              value={cbRegex()}
              onInput={(e) => setCbRegex(e.currentTarget.value)}
            />
            <select
              class="select"
              value={cbActionKind()}
              onChange={(e) =>
                setCbActionKind(e.currentTarget.value as ClipboardRuleAction["kind"])
              }
            >
              <option value="cleanUrlTracking">{t("rules.actCleanUtm")}</option>
              <option value="formatJsonPretty">{t("rules.actFormatJson")}</option>
              <option value="trimWhitespace">{t("rules.actTrim")}</option>
              <option value="markLocalOnly">{t("rules.actLocalOnly")}</option>
              <option value="switchProfile">{t("rules.actSwitchProfile")}</option>
            </select>
            <Show
              when={cbActionKind() === "switchProfile"}
              fallback={
                <label
                  style={{
                    display: "inline-flex",
                    "align-items": "center",
                    gap: "6px",
                    "font-size": "12px",
                  }}
                >
                  <input
                    type="checkbox"
                    checked={cbRewrite()}
                    onChange={(e) => setCbRewrite(e.currentTarget.checked)}
                  />
                  <span>{t("rules.rewriteLiveLabel")}</span>
                </label>
              }
            >
              <select
                class="select"
                value={cbProfileId()}
                onChange={(e) => setCbProfileId(e.currentTarget.value)}
              >
                <For each={profiles()}>{(p) => <option value={p.id}>{p.name}</option>}</For>
              </select>
            </Show>
          </div>

          <Show when={editingCbRuleId()}>
            <div class="setting-desc" style={{ color: "var(--accent)", "font-weight": "600" }}>
              {t("rules.editingHint")}
            </div>
          </Show>
          <div style={{ display: "flex", gap: "6px" }}>
            <button
              type="button"
              class="btn sm primary"
              data-testid="rules-save-btn"
              onClick={() => {
                const action: ClipboardRuleAction =
                  cbActionKind() === "switchProfile"
                    ? { kind: "switchProfile", value: cbProfileId() || "work" }
                    : {
                        kind: cbActionKind() as
                          | "cleanUrlTracking"
                          | "formatJsonPretty"
                          | "trimWhitespace"
                          | "markLocalOnly",
                      };
                const editId = editingCbRuleId();
                const existing = editId ? cbRules().find((x) => x.id === editId) : undefined;
                const nextRule: ClipboardRule = {
                  id: editId ?? `rule-${Date.now()}`,
                  name: cbName().trim() || t(`rules.act_${cbActionKind()}` as never),
                  enabled: existing ? existing.enabled : true,
                  processContains: cbProc().trim() || null,
                  contentKind: cbKind().trim() || null,
                  contentRegex: cbRegex().trim() || null,
                  action,
                  rewriteLiveClipboard: cbRewrite(),
                };
                const nextList = editId
                  ? cbRules().map((x) => (x.id === editId ? nextRule : x))
                  : [...cbRules(), nextRule];
                void persistCbRules(nextList).then(() => {
                  resetCbRuleForm();
                });
              }}
            >
              {editingCbRuleId() ? t("rules.updateBtn") : t("rules.addBtn")}
            </button>
            <Show when={editingCbRuleId()}>
              <button type="button" class="btn sm" onClick={resetCbRuleForm}>
                {t("common.cancel")}
              </button>
            </Show>
          </div>

          <For each={cbRules()}>
            {(r) => (
              <div class="rule-row-card">
                <div style={{ "min-width": "0" }}>
                  <div class="setting-label">{r.name}</div>
                  <div class="setting-desc mono">
                    {r.action.kind}
                    {r.processContains ? ` · ${r.processContains}` : ""}
                    {r.contentKind ? ` · ${r.contentKind}` : ""}
                    {r.rewriteLiveClipboard ? " · rewrite" : ""}
                  </div>
                </div>
                <div style={{ display: "flex", gap: "4px" }}>
                  <button
                    type="button"
                    class="btn xs"
                    data-testid={`rules-edit-${r.id}`}
                    onClick={() => {
                      setEditingCbRuleId(r.id);
                      setCbName(r.name);
                      setCbProc(r.processContains ?? "");
                      setCbKind(r.contentKind ?? "");
                      setCbRegex(r.contentRegex ?? "");
                      setCbActionKind(r.action.kind);
                      if (r.action.kind === "switchProfile") {
                        setCbProfileId(r.action.value);
                      }
                      setCbRewrite(Boolean(r.rewriteLiveClipboard));
                    }}
                  >
                    {t("common.edit")}
                  </button>
                  <button
                    type="button"
                    class={`btn xs ${r.enabled ? "success" : ""}`}
                    onClick={() =>
                      void persistCbRules(
                        cbRules().map((x) => (x.id === r.id ? { ...x, enabled: !x.enabled } : x)),
                      )
                    }
                  >
                    {r.enabled ? t("common.on") : t("common.off")}
                  </button>
                  <button
                    type="button"
                    class="btn xs danger"
                    onClick={() => {
                      if (editingCbRuleId() === r.id) resetCbRuleForm();
                      void persistCbRules(cbRules().filter((x) => x.id !== r.id));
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
    </>
  );
}
