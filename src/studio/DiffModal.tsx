import { createEffect, createMemo, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { SfIcon } from "../components/icons/Icons";
import { t } from "../lib/i18n";
import { computeTextDiff, type DiffRow, type InlineSpan } from "../lib/textDiff";
import { useStudio } from "./StudioContext";

const CONTEXT_RADIUS = 2;
const RENDER_BATCH_STEP = 250;

type RenderDiffRow =
  | { kind: "hunk-gap"; key: string }
  | { kind: "line"; row: DiffRow; key: string };

function renderSpans(spans: InlineSpan[] | undefined, fallback: string) {
  if (!spans || spans.length === 0) return fallback || "\u00A0";
  return (
    <For each={spans}>
      {(sp) => (
        <span
          class={
            sp.kind === "add"
              ? "diff-inline-add"
              : sp.kind === "del"
                ? "diff-inline-del"
                : undefined
          }
        >
          {sp.text}
        </span>
      )}
    </For>
  );
}

export function DiffModal() {
  const s = useStudio();
  const [narrowScreen, setNarrowScreen] = createSignal(
    typeof window !== "undefined" ? window.innerWidth < 640 : false,
  );
  const [userViewMode, setUserViewMode] = createSignal<"auto" | "side" | "unified">("auto");
  const [onlyChanges, setOnlyChanges] = createSignal(false);
  const [renderLimit, setRenderLimit] = createSignal(RENDER_BATCH_STEP);
  let dialogRef: HTMLDialogElement | undefined;
  let lastFocusedEl: HTMLElement | null = null;

  onMount(() => {
    const onResize = () => setNarrowScreen(window.innerWidth < 640);
    window.addEventListener("resize", onResize);
    onCleanup(() => window.removeEventListener("resize", onResize));
  });

  const closeModal = () => {
    const el = dialogRef;
    if (el?.open && typeof el.close === "function") {
      try {
        el.close();
      } catch {
        // ignore jsdom dialog close quirks
      }
    }
    s.setDiffModalPair(null);
    if (lastFocusedEl && typeof lastFocusedEl.focus === "function") {
      const target = lastFocusedEl;
      lastFocusedEl = null;
      queueMicrotask(() => target.focus());
    }
  };

  createEffect(() => {
    const pair = s.diffModalPair();
    if (pair) {
      setUserViewMode("auto");
      setRenderLimit(RENDER_BATCH_STEP);
      if (typeof document !== "undefined" && !lastFocusedEl) {
        lastFocusedEl =
          document.activeElement instanceof HTMLElement ? document.activeElement : null;
      }
      queueMicrotask(() => {
        const el = dialogRef;
        if (el && typeof el.showModal === "function" && !el.open) {
          try {
            el.showModal();
          } catch {
            // fallback open attribute already present
          }
        }
      });
    } else if (lastFocusedEl) {
      const target = lastFocusedEl;
      lastFocusedEl = null;
      queueMicrotask(() => target.focus());
    }
  });

  const effectiveMode = createMemo<"side" | "unified">(() => {
    const explicit = userViewMode();
    if (explicit !== "auto") return explicit;
    return narrowScreen() ? "unified" : "side";
  });

  const diffResult = createMemo(() => {
    const pair = s.diffModalPair();
    if (!pair) return null;
    return computeTextDiff(pair.leftText, pair.rightText);
  });

  const filteredRows = createMemo<RenderDiffRow[]>(() => {
    const res = diffResult();
    if (!res) return [];
    const rows = res.rows;
    if (!onlyChanges()) {
      return rows.map((row, idx) => ({ kind: "line", row, key: `r-${idx}` }));
    }

    // Keep +/- CONTEXT_RADIUS context lines around modified/added/deleted lines.
    const keep = new Uint8Array(rows.length);
    for (let i = 0; i < rows.length; i += 1) {
      if (rows[i].kind !== "context") {
        const lo = Math.max(0, i - CONTEXT_RADIUS);
        const hi = Math.min(rows.length - 1, i + CONTEXT_RADIUS);
        for (let j = lo; j <= hi; j += 1) {
          keep[j] = 1;
        }
      }
    }

    const out: RenderDiffRow[] = [];
    let skippedSinceLast = false;
    for (let i = 0; i < rows.length; i += 1) {
      if (keep[i] === 1) {
        if (skippedSinceLast && out.length > 0) {
          out.push({ kind: "hunk-gap", key: `gap-${i}` });
        }
        skippedSinceLast = false;
        out.push({ kind: "line", row: rows[i], key: `r-${i}` });
      } else {
        skippedSinceLast = true;
      }
    }
    return out;
  });

  const visibleRows = createMemo(() => filteredRows().slice(0, renderLimit()));
  const remainingCount = createMemo(() => Math.max(0, filteredRows().length - renderLimit()));

  const renderRowText = (row: DiffRow, side: "left" | "right"): string => {
    if (row.kind === "truncated") {
      return t("diff.sizeGuardRow", { n: row.truncatedCount ?? 0 });
    }
    return side === "left" ? row.leftText || "\u00A0" : row.rightText || "\u00A0";
  };

  return (
    <Show when={s.diffModalPair()}>
      {(pair) => (
        <dialog
          ref={(el) => {
            dialogRef = el;
          }}
          open
          class="modal-backdrop"
          aria-label={t("diff.title")}
          onCancel={(e) => {
            e.preventDefault();
            closeModal();
          }}
          onClick={(e) => {
            if (e.target === e.currentTarget) closeModal();
          }}
          onKeyDown={(e) => {
            if (e.key === "Escape") closeModal();
          }}
        >
          <div class="modal-dialog modal-dialog-wide diff-modal-dialog">
            <div class="modal-header">
              <div
                style={{ display: "flex", "align-items": "center", gap: "8px", "min-width": "0" }}
              >
                <h3>{t("diff.title")}</h3>
                <Show when={diffResult()}>
                  {(res) => (
                    <span class="badge mono" data-testid="diff-stats-badge">
                      {t("diff.statsLabel", {
                        added: res().addedLines,
                        removed: res().removedLines,
                      })}
                    </span>
                  )}
                </Show>
              </div>
              <button
                type="button"
                class="btn-icon"
                aria-label={t("common.close")}
                onClick={closeModal}
              >
                <SfIcon name="closeX" size={14} />
              </button>
            </div>

            <div class="diff-toolbar">
              <div style={{ display: "flex", gap: "4px", "flex-wrap": "wrap" }}>
                <button
                  type="button"
                  class={`btn xs ${effectiveMode() === "side" ? "primary" : ""}`}
                  onClick={() => setUserViewMode("side")}
                >
                  {t("diff.viewSideBySide")}
                </button>
                <button
                  type="button"
                  class={`btn xs ${effectiveMode() === "unified" ? "primary" : ""}`}
                  onClick={() => setUserViewMode("unified")}
                >
                  {t("diff.viewUnified")}
                </button>
                <button
                  type="button"
                  class={`btn xs ${onlyChanges() ? "warn" : ""}`}
                  aria-pressed={onlyChanges()}
                  onClick={() => {
                    setRenderLimit(RENDER_BATCH_STEP);
                    setOnlyChanges((v) => !v);
                  }}
                >
                  {t("diff.onlyChanges")}
                </button>
              </div>
              <div style={{ display: "flex", gap: "4px", "flex-wrap": "wrap" }}>
                <button
                  type="button"
                  class="btn xs"
                  onClick={() => void s.copyText(pair().leftText, false)}
                >
                  {t("diff.copyLeft")}
                </button>
                <button
                  type="button"
                  class="btn xs"
                  onClick={() => void s.copyText(pair().rightText, false)}
                >
                  {t("diff.copyRight")}
                </button>
              </div>
            </div>

            <div class="modal-body diff-modal-body">
              <Show when={diffResult()?.truncated}>
                <div class="badge warn" style={{ "align-self": "flex-start" }}>
                  {t("diff.truncatedWarn")}
                </div>
              </Show>

              <Show
                when={!diffResult()?.identical}
                fallback={
                  <div class="empty-state" style={{ padding: "24px 12px" }}>
                    <span class="badge success">{t("diff.identical")}</span>
                  </div>
                }
              >
                <div class="diff-labels-row">
                  <span class="diff-col-label" title={pair().leftLabel}>
                    A: {pair().leftLabel}
                  </span>
                  <span class="diff-col-label" title={pair().rightLabel}>
                    B: {pair().rightLabel}
                  </span>
                </div>

                <Show
                  when={effectiveMode() === "side"}
                  fallback={
                    <div class="diff-list diff-unified" data-testid="diff-view-unified">
                      <For each={visibleRows()}>
                        {(item) =>
                          item.kind === "hunk-gap" ? (
                            <div class="diff-u-row diff-kind-truncated">
                              <span class="diff-ln mono">…</span>
                              <code class="diff-code mono">⋯</code>
                            </div>
                          ) : (
                            <Show
                              when={item.row.kind === "modify"}
                              fallback={
                                <div class={`diff-u-row diff-kind-${item.row.kind}`}>
                                  <span class="diff-ln mono">
                                    {item.row.kind === "add"
                                      ? `+${item.row.rightLineNo ?? ""}`
                                      : item.row.kind === "del"
                                        ? `-${item.row.leftLineNo ?? ""}`
                                        : item.row.kind === "truncated"
                                          ? "…"
                                          : `${item.row.leftLineNo ?? ""}`}
                                  </span>
                                  <code class="diff-code mono">
                                    {renderRowText(
                                      item.row,
                                      item.row.kind === "add" ? "right" : "left",
                                    )}
                                  </code>
                                </div>
                              }
                            >
                              <div class="diff-u-row diff-kind-del">
                                <span class="diff-ln mono">-{item.row.leftLineNo ?? ""}</span>
                                <code class="diff-code mono">
                                  {renderSpans(item.row.leftSpans, item.row.leftText)}
                                </code>
                              </div>
                              <div class="diff-u-row diff-kind-add">
                                <span class="diff-ln mono">+{item.row.rightLineNo ?? ""}</span>
                                <code class="diff-code mono">
                                  {renderSpans(item.row.rightSpans, item.row.rightText)}
                                </code>
                              </div>
                            </Show>
                          )
                        }
                      </For>
                    </div>
                  }
                >
                  <div class="diff-list diff-side-by-side" data-testid="diff-view-side">
                    <For each={visibleRows()}>
                      {(item) =>
                        item.kind === "hunk-gap" ? (
                          <div class="diff-s-row diff-kind-truncated">
                            <div class="diff-s-cell">
                              <span class="diff-ln mono">…</span>
                              <code class="diff-code mono">⋯</code>
                            </div>
                            <div class="diff-s-cell">
                              <span class="diff-ln mono">…</span>
                              <code class="diff-code mono">⋯</code>
                            </div>
                          </div>
                        ) : (
                          <div class={`diff-s-row diff-kind-${item.row.kind}`}>
                            <div
                              class={`diff-s-cell ${
                                item.row.kind === "del" || item.row.kind === "modify"
                                  ? "is-del"
                                  : ""
                              }`}
                            >
                              <span class="diff-ln mono">
                                {item.row.kind === "truncated" ? "…" : (item.row.leftLineNo ?? "")}
                              </span>
                              <code class="diff-code mono">
                                {item.row.kind === "modify"
                                  ? renderSpans(item.row.leftSpans, item.row.leftText)
                                  : renderRowText(item.row, "left")}
                              </code>
                            </div>
                            <div
                              class={`diff-s-cell ${
                                item.row.kind === "add" || item.row.kind === "modify"
                                  ? "is-add"
                                  : ""
                              }`}
                            >
                              <span class="diff-ln mono">
                                {item.row.kind === "truncated" ? "…" : (item.row.rightLineNo ?? "")}
                              </span>
                              <code class="diff-code mono">
                                {item.row.kind === "modify"
                                  ? renderSpans(item.row.rightSpans, item.row.rightText)
                                  : renderRowText(item.row, "right")}
                              </code>
                            </div>
                          </div>
                        )
                      }
                    </For>
                  </div>
                </Show>

                <Show when={remainingCount() > 0}>
                  <button
                    type="button"
                    class="btn sm"
                    data-testid="diff-load-more-btn"
                    onClick={() => setRenderLimit((n) => n + RENDER_BATCH_STEP)}
                  >
                    {t("diff.loadMoreRows", { n: remainingCount() })}
                  </button>
                </Show>
              </Show>
            </div>
          </div>
        </dialog>
      )}
    </Show>
  );
}
