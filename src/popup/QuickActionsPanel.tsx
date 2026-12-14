import { createEffect, createSignal, For, onCleanup, Show } from "solid-js";
import { t } from "../lib/i18n";
import {
  formatIpcError,
  type QuickActionsSessionSnapshot,
  type TransformDescriptor,
  transformsApply,
  transformsCloseQuickActions,
  transformsCopyClean,
  transformsPolishText,
  transformsRewriteInPlace,
  transformsSaveQuickNote,
  transformsSuggest,
  transformsUndoInPlace,
} from "../lib/ipc";

export interface QuickActionsPanelProps {
  session: QuickActionsSessionSnapshot;
  blurOn: boolean;
  onToast: (msg: string) => void;
  onSessionChange: (next: QuickActionsSessionSnapshot | null) => void;
  onDidCompleteAction?: () => void;
}

const STATIC_QUICK_TRANSFORMS: Array<{ id: string; labelKey: "qa.polishBtn" | "qa.jsonBtn" }> = [
  { id: "polish", labelKey: "qa.polishBtn" },
  { id: "json_pretty", labelKey: "qa.jsonBtn" },
];

export function QuickActionsPanel(props: QuickActionsPanelProps) {
  const [draftText, setDraftText] = createSignal(props.session.text);
  const [suggestions, setSuggestions] = createSignal<TransformDescriptor[]>([]);
  const [busy, setBusy] = createSignal(false);
  const [undoSecs, setUndoSecs] = createSignal(props.session.undoRemainingSecs ?? 0);

  createEffect(() => {
    const initial = props.session.undoAvailable ? (props.session.undoRemainingSecs ?? 10) : 0;
    setUndoSecs(initial);
    if (!props.session.undoAvailable || initial <= 0) return;
    const timer = setInterval(() => {
      setUndoSecs((prev) => (prev > 0 ? prev - 1 : 0));
    }, 1000);
    onCleanup(() => clearInterval(timer));
  });

  createEffect(() => {
    const srcText = props.session.text;
    setDraftText(srcText);
    let active = true;
    onCleanup(() => {
      active = false;
    });
    void transformsSuggest(srcText)
      .then((list) => {
        if (active) setSuggestions(list);
      })
      .catch(() => {
        if (active) setSuggestions([]);
      });
  });

  const applyTransform = async (transformId: string) => {
    if (busy()) return;
    setBusy(true);
    try {
      if (transformId === "polish") {
        const res = await transformsPolishText(draftText());
        setDraftText(res.text);
      } else {
        const res = await transformsApply(transformId, draftText());
        setDraftText(res.text);
      }
    } catch (e) {
      props.onToast(formatIpcError(e));
    } finally {
      setBusy(false);
    }
  };

  const handleRewriteInPlace = async () => {
    if (busy() || props.session.isReadonly) return;
    setBusy(true);
    try {
      const outcome = await transformsRewriteInPlace(draftText(), true);
      props.onToast(outcome.message || t("ctx.clipCopied"));
      await transformsCloseQuickActions().catch(() => {});
      props.onSessionChange(null);
      props.onDidCompleteAction?.();
    } catch (e) {
      props.onToast(formatIpcError(e));
    } finally {
      setBusy(false);
    }
  };

  const handleUndo = async () => {
    if (busy()) return;
    setBusy(true);
    try {
      const outcome = await transformsUndoInPlace();
      props.onToast(outcome.message || t("ctx.clipCopied"));
      props.onDidCompleteAction?.();
    } catch (e) {
      props.onToast(formatIpcError(e));
    } finally {
      setBusy(false);
    }
  };

  const handleCleanCopy = async () => {
    if (busy()) return;
    setBusy(true);
    try {
      await transformsCopyClean(draftText(), props.blurOn);
      props.onToast(t("ctx.clipCopied"));
      await transformsCloseQuickActions().catch(() => {});
      props.onSessionChange(null);
      props.onDidCompleteAction?.();
    } catch (e) {
      props.onToast(formatIpcError(e));
    } finally {
      setBusy(false);
    }
  };

  const handleSaveNote = async () => {
    if (busy()) return;
    setBusy(true);
    try {
      await transformsSaveQuickNote(draftText(), undefined, props.session.processName);
      props.onToast(t("qa.savedNoteToast"));
      await transformsCloseQuickActions().catch(() => {});
      props.onSessionChange(null);
      props.onDidCompleteAction?.();
    } catch (e) {
      props.onToast(formatIpcError(e));
    } finally {
      setBusy(false);
    }
  };

  const handleClose = async () => {
    await transformsCloseQuickActions().catch(() => {});
    props.onSessionChange(null);
  };

  return (
    <section class="quick-actions-card" aria-label={t("qa.title")}>
      <div class="row-between">
        <div style={{ display: "flex", "align-items": "center", gap: "6px", "min-width": "0" }}>
          <strong style={{ "font-size": "12px" }}>{t("qa.title")}</strong>
          <Show when={props.session.processName}>
            <span class="badge">{props.session.processName}</span>
          </Show>
          <Show when={props.session.isReadonly}>
            <span class="badge warn">{t("qa.readonlyWarn")}</span>
          </Show>
        </div>
        <button type="button" class="btn xs" onClick={() => void handleClose()}>
          {t("common.close")}
        </button>
      </div>

      <div class={`quick-actions-preview ${props.blurOn ? "secret-text" : ""}`}>{draftText()}</div>

      <div class="quick-actions-pills">
        <For each={suggestions()}>
          {(sug) => (
            <button
              type="button"
              class="btn xs primary"
              disabled={busy()}
              onClick={() => void applyTransform(sug.id)}
              title={sug.description}
            >
              <span>{t("qa.suggestedBadge")}:</span>
              <span>{sug.shortLabel}</span>
            </button>
          )}
        </For>
        <For each={STATIC_QUICK_TRANSFORMS}>
          {(item) => (
            <button
              type="button"
              class="btn xs"
              disabled={busy()}
              onClick={() => void applyTransform(item.id)}
            >
              {t(item.labelKey)}
            </button>
          )}
        </For>
        <button
          type="button"
          class="btn xs"
          disabled={busy()}
          onClick={() => void applyTransform("upper_tr")}
        >
          {t("popup.txUpper")}
        </button>
        <button
          type="button"
          class="btn xs"
          disabled={busy()}
          onClick={() => void applyTransform("lower_tr")}
        >
          {t("popup.txLower")}
        </button>
        <button
          type="button"
          class="btn xs"
          disabled={busy()}
          onClick={() => void applyTransform("url_clean_tracking")}
        >
          {t("popup.txUtm")}
        </button>
      </div>

      <div class="quick-actions-footer">
        <button
          type="button"
          class="btn xs primary"
          disabled={busy() || props.session.isReadonly}
          onClick={() => void handleRewriteInPlace()}
        >
          {t("qa.rewriteBtn")}
        </button>
        <Show when={props.session.undoAvailable && undoSecs() > 0}>
          <button
            type="button"
            class="btn xs warn"
            disabled={busy()}
            onClick={() => void handleUndo()}
          >
            {t("qa.undoBtn", { secs: undoSecs() })}
          </button>
        </Show>
        <button
          type="button"
          class="btn xs"
          disabled={busy()}
          onClick={() => void handleCleanCopy()}
        >
          {t("qa.cleanCopyBtn")}
        </button>
        <button
          type="button"
          class="btn xs"
          disabled={busy()}
          onClick={() => void handleSaveNote()}
        >
          {t("qa.saveNoteBtn")}
        </button>
      </div>
    </section>
  );
}
