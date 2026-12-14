import { listen } from "@tauri-apps/api/event";
import { createEffect, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { initI18n, t } from "../lib/i18n";
import {
  applyDocumentAppearance,
  formatIpcError,
  isTauriRuntime,
  type SnippetPickerSession,
  type SystemAppearanceConfig,
  securityGetState,
  securityTogglePrivacyBlur,
  snippetsPickerCancel,
  snippetsPickerCommit,
  snippetsPickerGetSession,
  snippetsPickerResize,
  snippetsPickerSetPromptFocus,
  systemGetState,
} from "../lib/ipc";
import {
  applyTheme,
  resolveAppearanceTheme,
  resolveInitialTheme,
  subscribeSystemTheme,
  THEME_STORAGE_KEY,
} from "../lib/theme";

interface PickerKeyEvent {
  action: "arrowUp" | "arrowDown" | "confirm" | "slot";
  slotIndex?: number | null;
}

const EMPTY_SESSION: SnippetPickerSession = {
  active: false,
  trigger: "",
  deleteChars: 0,
  trailingSpace: false,
  trailingChar: null,
  targetHwnd: 0,
  targetProcess: null,
  targetDomain: null,
  candidates: [],
  promptFields: [],
  promptSnippetId: null,
};

export function SnippetPickerShell() {
  const [session, setSession] = createSignal<SnippetPickerSession>(EMPTY_SESSION);
  const [selectedIdx, setSelectedIdx] = createSignal(0);
  const [promptValues, setPromptValues] = createSignal<Record<string, string>>({});
  const [privacyBlur, setPrivacyBlur] = createSignal(false);
  const [busy, setBusy] = createSignal(false);
  const [errorMsg, setErrorMsg] = createSignal("");
  let mainRef: HTMLElement | undefined;
  let firstPromptInputRef: HTMLInputElement | undefined;

  function applyIncomingSession(next: SnippetPickerSession) {
    setSession(next);
    setSelectedIdx(0);
    setErrorMsg("");
    const initVals: Record<string, string> = {};
    for (const f of next.promptFields) {
      initVals[f] = "";
    }
    setPromptValues(initVals);
    if (isTauriRuntime()) {
      void snippetsPickerSetPromptFocus(next.promptFields.length > 0).catch(() => {});
      void securityGetState(next.candidates.some((c) => c.isLocked))
        .then((sec) => setPrivacyBlur(sec.privacyBlurActive))
        .catch(() => {});
    }
    if (next.promptFields.length > 0 && !privacyBlur()) {
      queueMicrotask(() => {
        firstPromptInputRef?.focus();
      });
    }
  }

  async function handleCommit(snippetId: string, inputs?: Record<string, string>) {
    if (busy()) return;
    setErrorMsg("");
    setBusy(true);
    try {
      const next = await snippetsPickerCommit(snippetId, inputs ?? null);
      if (next) {
        applyIncomingSession(next);
      } else {
        setSession(EMPTY_SESSION);
        setSelectedIdx(0);
        setPromptValues({});
      }
    } catch (err) {
      setErrorMsg(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleCancel() {
    setBusy(false);
    setErrorMsg("");
    setSelectedIdx(0);
    setPromptValues({});
    try {
      await snippetsPickerCancel();
    } catch {
      // ignore close errors in browser preview
    }
    setSession(EMPTY_SESSION);
  }

  async function handleToggleBlur() {
    setErrorMsg("");
    try {
      const next = await securityTogglePrivacyBlur();
      setPrivacyBlur(Boolean(next));
    } catch (err) {
      setErrorMsg(formatIpcError(err));
    }
  }

  onMount(() => {
    initI18n();
    createEffect(() => {
      document.title = t("win.pickerTitle");
    });
    applyTheme(resolveInitialTheme(), false);
    applyDocumentAppearance();
    const unsubTheme = subscribeSystemTheme((next) => applyTheme(next, false));
    let disposed = false;

    void snippetsPickerGetSession()
      .then((s) => {
        if (!disposed) {
          applyIncomingSession(s);
        }
      })
      .catch(() => {});

    let resizeObs: ResizeObserver | undefined;
    if (isTauriRuntime() && typeof ResizeObserver !== "undefined" && mainRef) {
      let lastSentH = 0;
      resizeObs = new ResizeObserver((entries) => {
        const rect = entries[0]?.contentRect;
        if (!rect) return;
        const targetH = Math.ceil(rect.height) + 10;
        if (Math.abs(targetH - lastSentH) >= 4) {
          lastSentH = targetH;
          void snippetsPickerResize(targetH).catch(() => {});
        }
      });
      resizeObs.observe(mainRef);
    }

    let unlistenTheme: (() => void) | undefined;
    let unlistenAppearance: (() => void) | undefined;
    let unlistenBlur: (() => void) | undefined;
    let unlistenSec: (() => void) | undefined;
    let unlistenPicker: (() => void) | undefined;
    let unlistenPickerKey: (() => void) | undefined;
    let unlistenVaultLocked: (() => void) | undefined;

    const applyPickerAppearance = (cfg: SystemAppearanceConfig) => {
      applyDocumentAppearance(cfg);
      if (cfg.theme === "light" || cfg.theme === "dark") {
        applyTheme(cfg.theme, true, false);
      }
    };

    if (isTauriRuntime()) {
      void systemGetState()
        .then((sys) => {
          if (!disposed) applyPickerAppearance(sys.appearance);
        })
        .catch(() => {});
      void listen<boolean>("panom://theme-changed", (ev) => {
        applyTheme(resolveAppearanceTheme(ev.payload ? "dark" : "light"), false, false);
      }).then((fn) => {
        if (disposed) fn();
        else unlistenTheme = fn;
      });
      void listen<SystemAppearanceConfig | null>("panom://appearance-updated", (ev) => {
        if (!disposed && ev.payload && typeof ev.payload === "object" && "theme" in ev.payload) {
          applyPickerAppearance(ev.payload);
        }
      }).then((fn) => {
        if (disposed) fn();
        else unlistenAppearance = fn;
      });
      void listen<boolean>("panom://privacy-blur-changed", (ev) => {
        setPrivacyBlur(Boolean(ev.payload));
      }).then((fn) => {
        if (disposed) fn();
        else unlistenBlur = fn;
      });
      void listen("panom://security-updated", () => {
        void securityGetState(session().candidates.some((c) => c.isLocked))
          .then((sec) => {
            if (!disposed) setPrivacyBlur(sec.privacyBlurActive);
          })
          .catch(() => {});
      }).then((fn) => {
        if (disposed) fn();
        else unlistenSec = fn;
      });
      void listen<SnippetPickerSession>("panom://snippet-picker-updated", (ev) => {
        if (!disposed && ev.payload) {
          applyIncomingSession(ev.payload);
        }
      }).then((fn) => {
        if (disposed) fn();
        else unlistenPicker = fn;
      });
      void listen<PickerKeyEvent>("panom://snippet-picker-key", (ev) => {
        if (disposed) return;
        const s = session();
        if (s.promptFields.length > 0 || s.candidates.length === 0) return;
        if (ev.payload.action === "arrowDown") {
          setSelectedIdx((i) => (i + 1) % s.candidates.length);
        } else if (ev.payload.action === "arrowUp") {
          setSelectedIdx((i) => (i - 1 + s.candidates.length) % s.candidates.length);
        } else if (ev.payload.action === "confirm") {
          const chosen = s.candidates[selectedIdx()];
          if (chosen) void handleCommit(chosen.id);
        } else if (ev.payload.action === "slot" && typeof ev.payload.slotIndex === "number") {
          const chosen = s.candidates[ev.payload.slotIndex];
          if (chosen) void handleCommit(chosen.id);
        }
      }).then((fn) => {
        if (disposed) fn();
        else unlistenPickerKey = fn;
      });
      void listen("panom://vault-locked", () => {
        if (!disposed) {
          initI18n();
          setSession(EMPTY_SESSION);
          setSelectedIdx(0);
          setPromptValues({});
          setErrorMsg("");
        }
      }).then((fn) => {
        if (disposed) fn();
        else unlistenVaultLocked = fn;
      });
    }

    const onKeyDown = (e: KeyboardEvent) => {
      if (
        e.altKey &&
        !e.ctrlKey &&
        !e.shiftKey &&
        !e.metaKey &&
        !e.repeat &&
        (e.key === "b" || e.key === "B")
      ) {
        e.preventDefault();
        void handleToggleBlur();
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        void handleCancel();
        return;
      }
      const s = session();
      if (s.promptFields.length > 0 || s.candidates.length === 0) return;

      if (e.key === "ArrowDown") {
        e.preventDefault();
        setSelectedIdx((i) => (i + 1) % s.candidates.length);
        return;
      }
      if (e.key === "ArrowUp") {
        e.preventDefault();
        setSelectedIdx((i) => (i - 1 + s.candidates.length) % s.candidates.length);
        return;
      }
      if (e.key === "Enter") {
        e.preventDefault();
        const chosen = s.candidates[selectedIdx()];
        if (chosen) void handleCommit(chosen.id);
        return;
      }
      if (!e.ctrlKey && !e.altKey && !e.metaKey && e.key >= "1" && e.key <= "9") {
        const idx = Number.parseInt(e.key, 10) - 1;
        const chosen = s.candidates[idx];
        if (chosen) {
          e.preventDefault();
          void handleCommit(chosen.id);
        }
      }
    };
    const onStorage = (ev: StorageEvent) => {
      if (ev.key === THEME_STORAGE_KEY && (ev.newValue === "light" || ev.newValue === "dark")) {
        applyTheme(ev.newValue, false, false);
      }
    };
    window.addEventListener("storage", onStorage);
    window.addEventListener("keydown", onKeyDown);

    onCleanup(() => {
      disposed = true;
      resizeObs?.disconnect();
      unsubTheme();
      unlistenTheme?.();
      unlistenAppearance?.();
      unlistenBlur?.();
      unlistenSec?.();
      unlistenPicker?.();
      unlistenPickerKey?.();
      unlistenVaultLocked?.();
      window.removeEventListener("storage", onStorage);
      window.removeEventListener("keydown", onKeyDown);
    });
  });

  function submitPrompts(e: SubmitEvent) {
    e.preventDefault();
    if (privacyBlur()) return;
    const s = session();
    const sid = s.promptSnippetId ?? s.candidates[0]?.id;
    if (!sid) return;
    for (const f of s.promptFields) {
      if (!(promptValues()[f] ?? "").trim()) {
        setErrorMsg(t("snip.fieldRequired", { field: f }));
        return;
      }
    }
    void handleCommit(sid, promptValues());
  }

  return (
    <main
      ref={(el) => {
        mainRef = el;
      }}
      class="glass-surface"
      aria-label={t("snip.triggerFallback")}
      data-tauri-drag-region
      style={{
        margin: "4px",
        padding: "8px 10px",
        "max-height": "calc(100dvh - 8px)",
        "overflow-y": "auto",
        "max-width": "calc(100% - 8px)",
        "border-radius": "20px",
        "min-width": "0",
        display: "flex",
        "flex-direction": "column",
        gap: "6px",
      }}
    >
      <div class="row-between" style={{ gap: "6px", "min-width": "0" }} data-tauri-drag-region>
        <div
          style={{
            display: "flex",
            "align-items": "center",
            gap: "6px",
            "flex-wrap": "wrap",
            "min-width": "0",
          }}
          data-tauri-drag-region
        >
          <span class="badge blue mono" data-tauri-drag-region>
            {session().trigger || t("snip.triggerFallback")}
          </span>
          <Show when={session().targetDomain}>
            {(dom) => (
              <>
                <span
                  class={`badge ${privacyBlur() ? "privacy-blur-text" : ""}`}
                  aria-hidden={privacyBlur() ? "true" : undefined}
                >
                  {dom()}
                </span>
                <Show when={privacyBlur()}>
                  <span class="sr-only">{t("snip.hiddenDomainSr")}</span>
                </Show>
              </>
            )}
          </Show>
        </div>

        <div style={{ display: "flex", gap: "4px", "flex-shrink": "0" }}>
          <button
            type="button"
            class={`pill-btn ${privacyBlur() ? "primary" : ""}`}
            style={{ "min-height": "40px", padding: "4px 10px", "font-size": "11px" }}
            aria-pressed={privacyBlur()}
            aria-label={t("snip.blurAria")}
            onClick={() => void handleToggleBlur()}
          >
            {privacyBlur() ? t("popup.blurActive") : t("popup.blurShort")}
          </button>
          <button
            type="button"
            class="pill-btn"
            style={{ "min-height": "40px", padding: "4px 10px", "font-size": "11px" }}
            aria-label={t("snip.closeAria")}
            disabled={busy()}
            onClick={() => void handleCancel()}
          >
            {t("common.close")}
          </button>
        </div>
      </div>

      <Show
        when={session().promptFields.length === 0}
        fallback={
          <form
            onSubmit={submitPrompts}
            style={{ display: "flex", "flex-direction": "column", gap: "6px" }}
          >
            <strong style={{ "font-size": "12px" }}>{t("snip.dynamicInputs")}</strong>
            <For each={session().promptFields}>
              {(field, idx) => (
                <label style={{ display: "flex", "flex-direction": "column", gap: "3px" }}>
                  <span style={{ "font-size": "11px", color: "var(--text-secondary)" }}>
                    {field}
                  </span>
                  <input
                    ref={(el) => {
                      if (idx() === 0) firstPromptInputRef = el;
                    }}
                    type="text"
                    class={`ios-input ${privacyBlur() ? "privacy-blur-text" : ""}`}
                    aria-label={t("snip.fieldAria", { field })}
                    aria-hidden={privacyBlur() ? "true" : undefined}
                    readOnly={privacyBlur()}
                    tabIndex={privacyBlur() ? -1 : undefined}
                    style={{ "pointer-events": privacyBlur() ? "none" : undefined }}
                    value={promptValues()[field] ?? ""}
                    onInput={(ev) => {
                      const val = ev.currentTarget.value;
                      setErrorMsg("");
                      setPromptValues((prev) => ({ ...prev, [field]: val }));
                    }}
                  />
                </label>
              )}
            </For>
            <button
              type="submit"
              class="pill-btn primary"
              style={{ "min-height": "40px" }}
              disabled={busy() || privacyBlur()}
            >
              {t("snip.expandPaste")}
            </button>
          </form>
        }
      >
        <Show
          when={session().candidates.length > 0}
          fallback={
            <div
              style={{ "font-size": "12px", color: "var(--text-secondary)", padding: "6px 2px" }}
            >
              {t("snip.noMultiMatch")}
            </div>
          }
        >
          <div
            style={{ display: "flex", "flex-direction": "column", gap: "4px", "min-width": "0" }}
          >
            <For each={session().candidates}>
              {(cand, idx) => {
                const isSelected = () => idx() === selectedIdx();
                const hide = () => privacyBlur() || cand.isLocked;
                return (
                  <button
                    type="button"
                    class={`pill-btn ${isSelected() ? "primary" : ""}`}
                    style={{
                      "min-height": "42px",
                      width: "100%",
                      "justify-content": "space-between",
                      "text-align": "start",
                      padding: "6px 10px",
                      gap: "6px",
                    }}
                    disabled={busy()}
                    onClick={() => void handleCommit(cand.id)}
                  >
                    <span
                      class={hide() ? "privacy-blur-text" : undefined}
                      aria-hidden={hide() ? "true" : undefined}
                      style={{
                        overflow: "hidden",
                        "text-overflow": "ellipsis",
                        "white-space": "nowrap",
                        "font-size": "12px",
                      }}
                    >
                      {idx() + 1}. {cand.title} · {cand.preview}
                    </span>
                    <Show when={hide()}>
                      <span class="sr-only">{t("snip.hiddenCandidate", { n: idx() + 1 })}</span>
                    </Show>
                    <span class="badge mono" style={{ "flex-shrink": "0" }}>
                      {cand.isLocked ? (
                        <span aria-hidden="true">🔒</span>
                      ) : cand.hasCursorMarker ? (
                        t("snip.cursorMarker")
                      ) : (
                        `${idx() + 1}`
                      )}
                    </span>
                  </button>
                );
              }}
            </For>
          </div>
        </Show>
      </Show>

      <Show when={errorMsg()}>
        <div class="error-banner" role="alert" style={{ padding: "6px 8px", "font-size": "11px" }}>
          <span>{errorMsg()}</span>
        </div>
      </Show>
    </main>
  );
}
