import { listen } from "@tauri-apps/api/event";
import { createEffect, createMemo, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { initI18n, t } from "../lib/i18n";
import {
  applyDocumentAppearance,
  closeQueueHud,
  formatIpcError,
  getInputTelemetry,
  isTauriRuntime,
  type PasteQueueSnapshot,
  parseTemplatePromptsRequiredError,
  type QueueStepSeparator,
  queueCancel,
  queueGetState,
  queueJumpTo,
  queuePasteNext,
  queueResizeHud,
  queueRunActiveTabChain,
  queueRunTabChain,
  queueSetTargetLock,
  queueStartFromClips,
  queueStepPrev,
  queueStepSkip,
  queueTogglePause,
  type SystemAppearanceConfig,
  securityGetState,
  securityTogglePrivacyBlur,
  setQueueHudPromptFocus,
  systemGetState,
} from "../lib/ipc";
import {
  clearRememberedTemplatePrompts,
  formatTabChainOutcomeMessage,
  isSensitivePromptField,
  prefillTemplatePromptValues,
  rememberTemplatePromptValues,
} from "../lib/templatePrompts";
import {
  applyTheme,
  resolveAppearanceTheme,
  resolveInitialTheme,
  subscribeSystemTheme,
  THEME_STORAGE_KEY,
} from "../lib/theme";

const EMPTY_HUD_QUEUE: PasteQueueSnapshot = {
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
  statusMessage: "",
  steps: [],
};

export function QueueHud() {
  const [snap, setSnap] = createSignal<PasteQueueSnapshot>(EMPTY_HUD_QUEUE);
  const [drawerOpen, setDrawerOpen] = createSignal(false);
  const [busy, setBusy] = createSignal(false);
  const [errorMsg, setErrorMsg] = createSignal("");
  const [privacyBlur, setPrivacyBlur] = createSignal(false);
  const [queueHotkeyConflict, setQueueHotkeyConflict] = createSignal(false);
  const [tabDelayMs, setTabDelayMs] = createSignal(90);
  const [countdownArmed, setCountdownArmed] = createSignal(false);
  const [countdownLeft, setCountdownLeft] = createSignal<number | null>(null);
  const [inlineEditOpen, setInlineEditOpen] = createSignal(false);
  const [inlineEditText, setInlineEditText] = createSignal("");
  const [stepSeparator, setStepSeparator] = createSignal<QueueStepSeparator>(
    typeof window !== "undefined" &&
      window.localStorage.getItem("panom_hud_step_separator") === "enter"
      ? "enter"
      : "tab",
  );
  const toggleStepSeparator = () => {
    const next: QueueStepSeparator = stepSeparator() === "tab" ? "enter" : "tab";
    setStepSeparator(next);
    try {
      window.localStorage.setItem("panom_hud_step_separator", next);
    } catch {
      // ignore storage quota errors
    }
  };
  const [hudPrompt, setHudPrompt] = createSignal<{
    noteId: string;
    fields: string[];
    values: Record<string, string>;
  } | null>(null);
  let mainRef: HTMLElement | undefined;

  const currentStep = createMemo(() => {
    const s = snap();
    return s.steps[s.currentIndex] ?? null;
  });

  const progressPct = createMemo(() => {
    const s = snap();
    if (s.total <= 0) return 0;
    return Math.min(100, Math.max(0, Math.round((s.completedCount / s.total) * 100)));
  });

  function scheduleHudResize() {
    if (!isTauriRuntime() || !mainRef) return;
    void queueResizeHud(Math.ceil(mainRef.scrollHeight + 12)).catch(() => {});
  }

  createEffect(() => {
    void snap();
    void drawerOpen();
    void hudPrompt();
    void errorMsg();
    window.requestAnimationFrame(() => scheduleHudResize());
  });

  let countdownSeq = 0;

  function abortActiveCountdown() {
    countdownSeq += 1;
    setCountdownLeft(null);
  }

  async function handleClose() {
    abortActiveCountdown();
    setErrorMsg("");
    try {
      if (snap().active) {
        const next = await queueCancel().catch(() => null);
        if (next) setSnap(next);
      }
    } catch {
      // cancel failure must not prevent HUD close
    }
    try {
      await closeQueueHud();
    } catch (err) {
      setErrorMsg(formatIpcError(err));
      try {
        const mod = await import("@tauri-apps/api/window");
        await mod.getCurrentWindow().close();
      } catch {
        // ignore fallback close error
      }
    }
  }

  async function runQueueAction(fn: () => Promise<PasteQueueSnapshot>) {
    abortActiveCountdown();
    if (busy()) return;
    setBusy(true);
    setErrorMsg("");
    try {
      setSnap(await fn());
    } catch (err) {
      setErrorMsg(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function handlePasteNext() {
    abortActiveCountdown();
    if (busy()) return;
    setBusy(true);
    setErrorMsg("");
    try {
      const out = await queuePasteNext(null, stepSeparator());
      if (!out.success) setErrorMsg(out.message);
      const latest = await queueGetState().catch(() => null);
      if (latest) {
        setSnap({ ...latest, statusMessage: out.message || latest.statusMessage });
      }
    } catch (err) {
      setErrorMsg(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleRunTabChain(noteId: string | null, templateInputs?: Record<string, string>) {
    if (busy() || countdownLeft() !== null) return;
    if (countdownArmed() && !templateInputs) {
      const seq = ++countdownSeq;
      for (let sec = 3; sec >= 1; sec--) {
        if (seq !== countdownSeq) {
          setCountdownLeft(null);
          return;
        }
        setCountdownLeft(sec);
        await new Promise((r) => setTimeout(r, 1000));
      }
      if (seq !== countdownSeq) {
        setCountdownLeft(null);
        return;
      }
      setCountdownLeft(null);
    }
    setBusy(true);
    setErrorMsg("");
    if (hudPrompt()) {
      setHudPrompt(null);
      await setQueueHudPromptFocus(false).catch(() => {});
    }
    try {
      const outcome = noteId
        ? await queueRunTabChain({
            noteId,
            templateInputs: templateInputs ?? null,
            delayMs: tabDelayMs(),
            stepSeparator: stepSeparator(),
          })
        : await queueRunActiveTabChain({
            delayMs: tabDelayMs(),
            stepSeparator: stepSeparator(),
          });
      const statusText = formatTabChainOutcomeMessage(outcome, t);
      const latest = await queueGetState().catch(() => null);
      if (latest) {
        setSnap({ ...latest, statusMessage: statusText });
      } else {
        setSnap((prev) => ({ ...prev, statusMessage: statusText }));
      }
      if (!outcome.completedAll && outcome.abortedReason) {
        setErrorMsg(outcome.abortedReason);
      }
    } catch (err) {
      if (noteId) {
        const fields = parseTemplatePromptsRequiredError(err);
        if (fields) {
          void setQueueHudPromptFocus(true);
          setHudPrompt({
            noteId,
            fields,
            values: prefillTemplatePromptValues(fields),
          });
          return;
        }
      }
      setErrorMsg(formatIpcError(err));
    } finally {
      setCountdownLeft(null);
      setBusy(false);
    }
  }

  async function handleToggleBlur() {
    setErrorMsg("");
    try {
      setPrivacyBlur(Boolean(await securityTogglePrivacyBlur()));
    } catch (err) {
      setErrorMsg(formatIpcError(err));
    }
  }

  const applyHudAppearance = (cfg: SystemAppearanceConfig) => {
    applyDocumentAppearance(cfg);
    if (cfg.theme === "light" || cfg.theme === "dark") {
      applyTheme(cfg.theme, true, false);
    }
  };

  onMount(() => {
    initI18n();
    createEffect(() => {
      document.title = t("win.hudTitle");
    });
    document.documentElement.classList.add("popup-window");
    document.body.classList.add("popup-window");
    applyTheme(resolveInitialTheme(), false, false);
    applyDocumentAppearance();
    const unsubTheme = subscribeSystemTheme((next) => applyTheme(next, false, false));
    let disposed = false;

    if (isTauriRuntime()) {
      void systemGetState()
        .then((sys) => {
          if (!disposed) applyHudAppearance(sys.appearance);
        })
        .catch(() => {});
    }

    void queueGetState()
      .then((q) => {
        if (!disposed) {
          setSnap(q);
          void securityGetState(q.anySensitive)
            .then((sec) => {
              if (!disposed) setPrivacyBlur(sec.privacyBlurActive);
            })
            .catch(() => {});
        }
      })
      .catch(() => {});

    const unlisteners: Array<() => void> = [];
    if (isTauriRuntime()) {
      void getInputTelemetry()
        .then((tel) => {
          if (!disposed && tel.hotkeyQueueNextRegistered === false) {
            setQueueHotkeyConflict(true);
          }
        })
        .catch(() => {});

      void Promise.all([
        listen<boolean>("panom://theme-changed", (ev) =>
          applyTheme(resolveAppearanceTheme(ev.payload ? "dark" : "light"), false, false),
        ),
        listen<SystemAppearanceConfig | null>("panom://appearance-updated", (ev) => {
          if (!disposed && ev.payload && typeof ev.payload === "object" && "theme" in ev.payload) {
            applyHudAppearance(ev.payload);
          }
        }),
        listen<boolean>("panom://privacy-blur-changed", (ev) =>
          setPrivacyBlur(Boolean(ev.payload)),
        ),
        listen<PasteQueueSnapshot>("panom://queue-updated", (ev) => {
          if (!disposed && ev.payload) {
            setSnap(ev.payload);
            if (!ev.payload.active) setDrawerOpen(false);
          }
        }),
        listen("panom://vault-locked", () => {
          clearRememberedTemplatePrompts();
          if (!disposed) {
            setDrawerOpen(false);
            setHudPrompt(null);
            void setQueueHudPromptFocus(false);
            setSnap(EMPTY_HUD_QUEUE);
          }
        }),
      ]).then((fns) => unlisteners.push(...fns));
    }

    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (hudPrompt()) {
          e.preventDefault();
          setHudPrompt(null);
          void setQueueHudPromptFocus(false);
        } else if (drawerOpen()) {
          e.preventDefault();
          setDrawerOpen(false);
        } else {
          void handleClose();
        }
      } else if (e.altKey && e.key.toLowerCase() === "b") {
        e.preventDefault();
        void handleToggleBlur();
      }
    };
    const onStorage = (ev: StorageEvent) => {
      if (ev.key === THEME_STORAGE_KEY && (ev.newValue === "light" || ev.newValue === "dark")) {
        applyTheme(ev.newValue, false, false);
      }
    };
    window.addEventListener("storage", onStorage);
    window.addEventListener("keydown", onKey);

    onCleanup(() => {
      disposed = true;
      abortActiveCountdown();
      unsubTheme();
      for (const fn of unlisteners) fn();
      void setQueueHudPromptFocus(false);
      window.removeEventListener("storage", onStorage);
      window.removeEventListener("keydown", onKey);
      document.documentElement.classList.remove("popup-window");
      document.body.classList.remove("popup-window");
    });
  });

  return (
    <div class="hud-root">
      <main
        ref={mainRef}
        class="glass-elevated hud-shell"
        aria-label={t("hud.aria")}
        data-tauri-drag-region
      >
        <div class="row-between" data-tauri-drag-region>
          <div
            style={{ display: "flex", "align-items": "center", gap: "6px" }}
            data-tauri-drag-region
          >
            <span class="badge success">{t("hud.title")}</span>
            <Show when={snap().total > 0}>
              <span class="badge accent mono">
                {Math.min(snap().currentIndex + 1, snap().total)}/{snap().total}
              </span>
            </Show>
            <Show when={snap().paused}>
              <span class="badge warn">{t("hud.paused")}</span>
            </Show>
            <Show when={queueHotkeyConflict()}>
              <span class="badge warn">{t("hud.hotkeyConflict")}</span>
            </Show>
          </div>

          <div style={{ display: "flex", gap: "4px", "align-items": "center" }}>
            <button
              type="button"
              class={`btn xs ${privacyBlur() ? "warn" : ""}`}
              onClick={() => void handleToggleBlur()}
            >
              {privacyBlur() ? t("popup.blurActive") : t("popup.blurShort")}
            </button>
            <button
              type="button"
              class="btn xs danger"
              aria-label={t("common.close")}
              onClick={() => void handleClose()}
            >
              ✕ {t("common.close")}
            </button>
          </div>
        </div>

        <Show
          when={snap().active && snap().total > 0}
          fallback={
            <div class="row-between">
              <span style={{ "font-size": "12px", color: "var(--text-secondary)" }}>
                {snap().statusMessage &&
                snap().statusMessage !== "Etkin kuyruk yok" &&
                snap().statusMessage !== t("hud.noActiveQueue")
                  ? snap().statusMessage.startsWith("Hedef pencere değişti")
                    ? t("hud.targetChangedPaused")
                    : snap().statusMessage
                  : t("hud.noActiveQueue")}
              </span>
              <button
                type="button"
                class="btn xs primary"
                disabled={busy()}
                onClick={() => void runQueueAction(() => queueStartFromClips(undefined, 3))}
              >
                {t("hud.startLast3")}
              </button>
            </div>
          }
        >
          <div class="queue-progress-track">
            <div class="queue-progress-fill" style={{ width: `${progressPct()}%` }} />
          </div>

          <Show when={currentStep()}>
            {(step) => (
              <div class="row-between">
                <div style={{ "min-width": "0", flex: "1" }}>
                  <div class="p-title">{step().label}</div>
                  <div
                    class={`p-sub mono ${privacyBlur() || step().isSensitive ? "secret-text" : ""}`}
                  >
                    {step().maskedPreview}
                  </div>
                </div>
                <span class="badge mono">{step().flowHint}</span>
              </div>
            )}
          </Show>

          <Show when={snap().steps.length > 1}>
            <section class="hud-pipeline-strip" aria-label={t("hud.pipelineAria")}>
              <For each={snap().steps.slice(0, 5)}>
                {(st, i) => (
                  <span
                    class={`hud-pipeline-step mono ${st.index === snap().currentIndex ? "active" : ""}`}
                  >
                    {st.index + 1}.{st.label.slice(0, 8)} [{st.flowHint}]
                    {i() < Math.min(snap().steps.length, 5) - 1 ? " →" : ""}
                  </span>
                )}
              </For>
            </section>
          </Show>

          <div style={{ display: "flex", gap: "4px", "flex-wrap": "wrap" }}>
            <button
              type="button"
              class="btn xs"
              disabled={busy()}
              onClick={() => void runQueueAction(() => queueStepPrev())}
            >
              {t("hud.prevStep")}
            </button>
            <button
              type="button"
              class="btn xs primary"
              disabled={busy()}
              onClick={() => void handlePasteNext()}
            >
              {t("hud.pasteNext")}
            </button>
            <button
              type="button"
              class="btn xs"
              disabled={busy() || !currentStep() || Boolean(currentStep()?.isSensitive)}
              onClick={async () => {
                const st = currentStep();
                if (!st?.maskedPreview || st.isSensitive) return;
                try {
                  await navigator.clipboard?.writeText(st.maskedPreview);
                  setErrorMsg("");
                } catch {
                  // Ignore clipboard fallback error
                }
              }}
            >
              {t("hud.copyStepBtn")}
            </button>
            <button
              type="button"
              class="btn xs"
              disabled={busy() || !currentStep() || Boolean(currentStep()?.isSensitive)}
              data-testid="hud-inline-edit-btn"
              onClick={() => {
                const st = currentStep();
                if (!st || st.isSensitive) return;
                setInlineEditText(st.maskedPreview || "");
                setInlineEditOpen((v) => !v);
              }}
            >
              {t("hud.editStepBtn")}
            </button>
            <button
              type="button"
              class="btn xs"
              disabled={busy()}
              onClick={() => void runQueueAction(() => queueStepSkip())}
            >
              {t("hud.skipStep")}
            </button>
            <button
              type="button"
              class="btn xs"
              disabled={busy()}
              onClick={() => void runQueueAction(() => queueTogglePause())}
            >
              {snap().paused ? t("hud.resume") : t("hud.pause")}
            </button>
            <button type="button" class="btn xs" onClick={() => setDrawerOpen((v) => !v)}>
              {t("hud.stepsCount", { n: snap().total })}
            </button>
            <button
              type="button"
              class={`btn xs ${snap().lockTargetWindow ? "warn" : ""}`}
              data-testid="hud-lock-window-toggle"
              aria-pressed={Boolean(snap().lockTargetWindow)}
              onClick={() =>
                void runQueueAction(() => queueSetTargetLock(!snap().lockTargetWindow))
              }
            >
              {snap().lockTargetWindow ? t("hud.lockWindowActive") : t("hud.lockWindowBtn")}
            </button>
            <button
              type="button"
              class={`btn xs ${stepSeparator() === "enter" ? "primary" : ""}`}
              data-testid="hud-separator-toggle"
              aria-pressed={stepSeparator() === "enter"}
              title={t("hud.separatorBtnTitle", {
                mode: stepSeparator() === "enter" ? "Enter" : "Tab",
              })}
              onClick={toggleStepSeparator}
            >
              {stepSeparator() === "enter" ? t("hud.separatorEnter") : t("hud.separatorTab")}
            </button>
            <Show when={snap().sourceNoteId || snap().steps.length > 1}>
              <select
                class="input mono"
                style={{
                  width: "auto",
                  height: "22px",
                  "font-size": "10.5px",
                  padding: "0 4px",
                }}
                aria-label={t("hud.tabDelayAria")}
                title={t("hud.tabDelayAria")}
                value={String(tabDelayMs())}
                onChange={(e) => setTabDelayMs(Number(e.currentTarget.value) || 90)}
              >
                <option value="90">90ms</option>
                <option value="180">180ms</option>
                <option value="300">300ms</option>
              </select>
              <button
                type="button"
                class={`btn xs ${countdownArmed() ? "primary" : ""}`}
                aria-pressed={countdownArmed()}
                onClick={() => {
                  if (countdownLeft() !== null) {
                    abortActiveCountdown();
                    return;
                  }
                  setCountdownArmed((v) => !v);
                }}
              >
                {countdownLeft() !== null ? `${countdownLeft()}…` : "3s"}
              </button>
              <button
                type="button"
                data-testid="hud-tab-chain-btn"
                class="btn xs accent"
                disabled={busy() || countdownLeft() !== null}
                onClick={() => void handleRunTabChain(snap().sourceNoteId ?? null)}
              >
                {t("hud.tabChainBtn")}
              </button>
            </Show>
          </div>
        </Show>

        <Show when={hudPrompt()}>
          {(hp) => (
            <form
              class="tpl-prompt-card"
              onSubmit={async (e) => {
                e.preventDefault();
                rememberTemplatePromptValues(hp().fields, hp().values);
                await handleRunTabChain(hp().noteId, hp().values);
              }}
            >
              <strong style={{ "font-size": "11.5px" }}>{t("modal.tplPromptTitle")}</strong>
              <For each={hp().fields}>
                {(field, idx) => (
                  <input
                    class="input"
                    type={isSensitivePromptField(field) ? "password" : "text"}
                    autofocus={idx() === 0}
                    aria-label={field}
                    placeholder={field}
                    value={hp().values[field] ?? ""}
                    onInput={(e) => {
                      const val = e.currentTarget.value;
                      setHudPrompt((prev) =>
                        prev ? { ...prev, values: { ...prev.values, [field]: val } } : null,
                      );
                    }}
                  />
                )}
              </For>
              <div style={{ display: "flex", gap: "4px", "justify-content": "flex-end" }}>
                <button
                  type="button"
                  class="btn xs"
                  onClick={() => {
                    setHudPrompt(null);
                    void setQueueHudPromptFocus(false);
                  }}
                >
                  {t("common.cancel")}
                </button>
                <button type="submit" class="btn xs primary" disabled={busy()}>
                  {t("modal.tplPromptSubmit")}
                </button>
              </div>
            </form>
          )}
        </Show>

        <Show when={inlineEditOpen() && currentStep() && !currentStep()?.isSensitive}>
          <div style={{ display: "flex", gap: "4px", "align-items": "center" }}>
            <input
              type="text"
              class="input"
              style={{ flex: 1, "font-size": "11px", padding: "3px 6px" }}
              data-testid="hud-inline-edit-input"
              value={inlineEditText()}
              onInput={(e) => setInlineEditText(e.currentTarget.value)}
            />
            <button
              type="button"
              class="btn xs primary"
              onClick={async () => {
                try {
                  await navigator.clipboard?.writeText(inlineEditText());
                  setInlineEditOpen(false);
                } catch {
                  // Ignore clipboard error
                }
              }}
            >
              {t("common.copy")}
            </button>
          </div>
        </Show>

        <Show when={drawerOpen() && snap().steps.length > 0}>
          <div style={{ display: "flex", "flex-direction": "column", gap: "3px" }}>
            <For each={snap().steps}>
              {(st, i) => (
                <button
                  type="button"
                  class={`btn xs ${st.index === snap().currentIndex ? "primary" : ""}`}
                  style={{ "justify-content": "space-between", width: "100%" }}
                  onClick={() => void runQueueAction(() => queueJumpTo(st.index))}
                >
                  <span>
                    {i() + 1}. {st.label}
                  </span>
                  <span class="mono">
                    {st.status === "pasted" ? "✓" : st.status === "skipped" ? "–" : ""}
                  </span>
                </button>
              )}
            </For>
          </div>
        </Show>

        <Show when={errorMsg()}>
          <div class="error-banner" role="alert">
            {errorMsg()}
          </div>
        </Show>
      </main>
    </div>
  );
}
