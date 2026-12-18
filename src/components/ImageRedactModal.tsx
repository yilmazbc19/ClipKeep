import { createEffect, createSignal, For, Show } from "solid-js";
import { t } from "../lib/i18n";
import {
  type DecryptedClipSummary,
  formatIpcError,
  type ImageCropRect,
  type ImageRedactRect,
  storageApplyImageEdit,
  storageGetClipImageDataUrl,
} from "../lib/ipc";
import { SfIcon } from "./icons/Icons";

interface ImageRedactModalProps {
  open: boolean;
  clipId: string | null;
  fallbackUrl?: string | null;
  onClose: () => void;
  onSaved?: (saved: DecryptedClipSummary) => void;
  onToast?: (msg: string) => void;
}

type ToolMode = "solid" | "mosaic" | "crop" | "arrow" | "box" | "step";

interface AnnotationShape {
  kind: "arrow" | "box" | "step";
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  stepNum?: number;
}

export function ImageRedactModal(props: ImageRedactModalProps) {
  let dialogEl: HTMLDialogElement | undefined;
  let stageEl: HTMLDivElement | undefined;
  let imgEl: HTMLImageElement | undefined;

  const [imgSrc, setImgSrc] = createSignal<string | null>(null);
  const [tool, setTool] = createSignal<ToolMode>("solid");
  const [redactions, setRedactions] = createSignal<ImageRedactRect[]>([]);
  const [annotations, setAnnotations] = createSignal<AnnotationShape[]>([]);
  const [cropRect, setCropRect] = createSignal<ImageCropRect | null>(null);
  const [copyOnSave, setCopyOnSave] = createSignal(true);
  const [saving, setSaving] = createSignal(false);

  const [dragOrigin, setDragOrigin] = createSignal<{ x: number; y: number } | null>(null);
  const [dragCurrent, setDragCurrent] = createSignal<{ x: number; y: number } | null>(null);
  const [natSize, setNatSize] = createSignal<{ w: number; h: number }>({ w: 0, h: 0 });
  const [dispSize, setDispSize] = createSignal<{ w: number; h: number }>({ w: 0, h: 0 });

  createEffect(() => {
    if (!dialogEl) return;
    if (props.open && !dialogEl.open) {
      try {
        dialogEl.showModal();
      } catch {
        // Ignore in jsdom environments
      }
    } else if (!props.open && dialogEl.open) {
      dialogEl.close();
    }
  });

  createEffect(() => {
    if (!props.open || !props.clipId) {
      setRedactions([]);
      setAnnotations([]);
      setCropRect(null);
      setDragOrigin(null);
      setDragCurrent(null);
      return;
    }
    setRedactions([]);
    setAnnotations([]);
    setCropRect(null);
    setImgSrc(props.fallbackUrl ?? null);
    const id = props.clipId;
    void storageGetClipImageDataUrl(id)
      .then((url) => {
        if (props.open && props.clipId === id && url) {
          setImgSrc(url);
        }
      })
      .catch((e) => props.onToast?.(formatIpcError(e)));
  });

  const syncDimensions = () => {
    if (!imgEl) return;
    const rect = imgEl.getBoundingClientRect();
    if (imgEl.naturalWidth > 0 && imgEl.naturalHeight > 0) {
      setNatSize({ w: imgEl.naturalWidth, h: imgEl.naturalHeight });
    }
    if (rect.width > 0 && rect.height > 0) {
      setDispSize({ w: rect.width, h: rect.height });
    }
  };

  const toNaturalRect = (
    a: { x: number; y: number },
    b: { x: number; y: number },
  ): ImageCropRect | null => {
    const nat = natSize();
    const disp = dispSize();
    const dw = disp.w || stageEl?.clientWidth || 1;
    const dh = disp.h || stageEl?.clientHeight || 1;
    const nw = nat.w || dw;
    const nh = nat.h || dh;
    const scaleX = nw / dw;
    const scaleY = nh / dh;
    const x0 = Math.max(0, Math.round(Math.min(a.x, b.x) * scaleX));
    const y0 = Math.max(0, Math.round(Math.min(a.y, b.y) * scaleY));
    const w = Math.round(Math.abs(b.x - a.x) * scaleX);
    const h = Math.round(Math.abs(b.y - a.y) * scaleY);
    if (w < 6 || h < 6) return null;
    return { x: x0, y: y0, width: w, height: h };
  };

  const toDispStyle = (r: { x: number; y: number; width: number; height: number }) => {
    const nat = natSize();
    const disp = dispSize();
    const scaleX = nat.w > 0 && disp.w > 0 ? disp.w / nat.w : 1;
    const scaleY = nat.h > 0 && disp.h > 0 ? disp.h / nat.h : 1;
    return {
      left: `${r.x * scaleX}px`,
      top: `${r.y * scaleY}px`,
      width: `${r.width * scaleX}px`,
      height: `${r.height * scaleY}px`,
    };
  };

  const relativeCoords = (ev: PointerEvent): { x: number; y: number } => {
    const rect = stageEl?.getBoundingClientRect();
    if (!rect) return { x: 0, y: 0 };
    return {
      x: Math.max(0, Math.min(rect.width, ev.clientX - rect.left)),
      y: Math.max(0, Math.min(rect.height, ev.clientY - rect.top)),
    };
  };

  const handleSave = async () => {
    if (!props.clipId || saving()) return;
    if (!cropRect() && redactions().length === 0) {
      props.onToast?.(t("redact.emptyActionErr"));
      return;
    }
    setSaving(true);
    try {
      const saved = await storageApplyImageEdit({
        clipId: props.clipId,
        crop: cropRect(),
        redactions: redactions(),
        copyToClipboard: copyOnSave(),
      });
      props.onToast?.(t("redact.savedToast"));
      props.onSaved?.(saved);
      props.onClose();
    } catch (e) {
      props.onToast?.(formatIpcError(e));
    } finally {
      setSaving(false);
    }
  };

  const activeDraftBox = () => {
    const a = dragOrigin();
    const b = dragCurrent();
    if (!a || !b) return null;
    return {
      left: `${Math.min(a.x, b.x)}px`,
      top: `${Math.min(a.y, b.y)}px`,
      width: `${Math.abs(b.x - a.x)}px`,
      height: `${Math.abs(b.y - a.y)}px`,
    };
  };

  const commitPointerDrag = (ev: PointerEvent) => {
    const a = dragOrigin();
    if (!a) return;
    const b = relativeCoords(ev);
    setDragOrigin(null);
    setDragCurrent(null);
    try {
      if (stageEl?.hasPointerCapture?.(ev.pointerId)) {
        stageEl.releasePointerCapture(ev.pointerId);
      }
    } catch {
      // Ignore release failures when pointer is already gone
    }
    if (tool() === "step") {
      const nextNum = annotations().filter((ann) => ann.kind === "step").length + 1;
      setAnnotations((prev) => [
        ...prev,
        { kind: "step", x1: b.x, y1: b.y, x2: b.x, y2: b.y, stepNum: nextNum },
      ]);
      return;
    }
    if (tool() === "arrow") {
      if (Math.hypot(b.x - a.x, b.y - a.y) < 8) return;
      setAnnotations((prev) => [...prev, { kind: "arrow", x1: a.x, y1: a.y, x2: b.x, y2: b.y }]);
      return;
    }
    if (tool() === "box") {
      if (Math.abs(b.x - a.x) < 6 || Math.abs(b.y - a.y) < 6) return;
      setAnnotations((prev) => [
        ...prev,
        {
          kind: "box",
          x1: Math.min(a.x, b.x),
          y1: Math.min(a.y, b.y),
          x2: Math.max(a.x, b.x),
          y2: Math.max(a.y, b.y),
        },
      ]);
      return;
    }
    const natRect = toNaturalRect(a, b);
    if (!natRect) return;
    if (tool() === "crop") {
      setCropRect(natRect);
    } else {
      setRedactions((prev) => [...prev, { ...natRect, mode: tool() as "solid" | "mosaic" }]);
    }
  };

  return (
    <Show when={props.open}>
      <dialog
        ref={dialogEl}
        class="modal-backdrop"
        aria-label={t("redact.modalTitle")}
        onCancel={(e) => {
          e.preventDefault();
          props.onClose();
        }}
        onKeyDown={(e) => {
          if (e.key === "Escape") props.onClose();
        }}
        onClick={(e) => {
          if (e.target === dialogEl) props.onClose();
        }}
      >
        <div class="modal-dialog" style={{ "max-width": "680px", width: "92vw" }}>
          <div class="modal-header">
            <span class="modal-title">{t("redact.modalTitle")}</span>
            <button
              type="button"
              class="btn-icon"
              aria-label={t("common.close")}
              onClick={props.onClose}
            >
              <SfIcon name="closeX" size={14} />
            </button>
          </div>

          <div
            class="modal-body"
            style={{ display: "flex", "flex-direction": "column", gap: "10px" }}
          >
            <div
              style={{ display: "flex", "flex-wrap": "wrap", gap: "6px", "align-items": "center" }}
            >
              <button
                type="button"
                class={`btn xs ${tool() === "solid" ? "primary" : ""}`}
                onClick={() => setTool("solid")}
              >
                {t("redact.toolSolid")}
              </button>
              <button
                type="button"
                class={`btn xs ${tool() === "mosaic" ? "primary" : ""}`}
                onClick={() => setTool("mosaic")}
              >
                {t("redact.toolMosaic")}
              </button>
              <button
                type="button"
                class={`btn xs ${tool() === "crop" ? "primary" : ""}`}
                onClick={() => setTool("crop")}
              >
                {t("redact.toolCrop")}
              </button>
              <button
                type="button"
                class={`btn xs ${tool() === "arrow" ? "primary" : ""}`}
                data-testid="redact-tool-arrow"
                onClick={() => setTool("arrow")}
              >
                {t("redact.toolArrow")}
              </button>
              <button
                type="button"
                class={`btn xs ${tool() === "box" ? "primary" : ""}`}
                data-testid="redact-tool-box"
                onClick={() => setTool("box")}
              >
                {t("redact.toolBox")}
              </button>
              <button
                type="button"
                class={`btn xs ${tool() === "step" ? "primary" : ""}`}
                data-testid="redact-tool-step"
                onClick={() => setTool("step")}
              >
                {t("redact.toolStep")}
              </button>
              <button
                type="button"
                class="btn xs"
                disabled={redactions().length === 0 && annotations().length === 0 && !cropRect()}
                onClick={() => {
                  if (tool() === "crop" && cropRect()) setCropRect(null);
                  else if (
                    annotations().length > 0 &&
                    (tool() === "arrow" ||
                      tool() === "box" ||
                      tool() === "step" ||
                      redactions().length === 0)
                  ) {
                    setAnnotations((prev) => prev.slice(0, -1));
                  } else {
                    setRedactions((prev) => prev.slice(0, -1));
                  }
                }}
              >
                {t("redact.undoBtn")}
              </button>
              <button
                type="button"
                class="btn xs"
                disabled={redactions().length === 0 && annotations().length === 0 && !cropRect()}
                onClick={() => {
                  setRedactions([]);
                  setAnnotations([]);
                  setCropRect(null);
                }}
              >
                {t("redact.resetBtn")}
              </button>
              <span class="setting-desc" style={{ "margin-inline-start": "auto" }}>
                {t("redact.hint")}
              </span>
            </div>

            <div style={{ display: "flex", "justify-content": "center" }}>
              <Show
                when={imgSrc()}
                fallback={<div class="setting-desc">{t("common.loading")}</div>}
              >
                {(src) => (
                  <div
                    ref={stageEl}
                    class="redact-stage"
                    data-testid="image-redact-stage"
                    onPointerDown={(ev) => {
                      syncDimensions();
                      try {
                        ev.currentTarget.setPointerCapture?.(ev.pointerId);
                      } catch {
                        // Ignore in synthetic jsdom environments
                      }
                      const pt = relativeCoords(ev);
                      setDragOrigin(pt);
                      setDragCurrent(pt);
                    }}
                    onPointerMove={(ev) => {
                      if (!dragOrigin()) return;
                      setDragCurrent(relativeCoords(ev));
                    }}
                    onPointerUp={commitPointerDrag}
                    onPointerCancel={commitPointerDrag}
                    onLostPointerCapture={commitPointerDrag}
                  >
                    <img
                      ref={imgEl}
                      src={src()}
                      alt={t("redact.modalTitle")}
                      onLoad={syncDimensions}
                    />
                    <For each={redactions()}>
                      {(r) => (
                        <div
                          class={`redact-rect-box ${r.mode === "mosaic" ? "mosaic" : ""}`}
                          style={toDispStyle(r)}
                        />
                      )}
                    </For>
                    <Show when={cropRect()}>
                      {(c) => <div class="crop-rect-box" style={toDispStyle(c())} />}
                    </Show>
                    <Show when={annotations().length > 0}>
                      <svg
                        aria-hidden="true"
                        style={{
                          position: "absolute",
                          inset: "0",
                          width: "100%",
                          height: "100%",
                          "pointer-events": "none",
                        }}
                      >
                        <defs>
                          <marker
                            id="redact-arrowhead"
                            markerWidth="8"
                            markerHeight="6"
                            refX="7"
                            refY="3"
                            orient="auto"
                          >
                            <polygon points="0 0, 8 3, 0 6" fill="#ef4444" />
                          </marker>
                        </defs>
                        <For each={annotations()}>
                          {(ann) => (
                            <Show
                              when={ann.kind === "arrow"}
                              fallback={
                                <Show
                                  when={ann.kind === "box"}
                                  fallback={
                                    <g>
                                      <circle cx={ann.x1} cy={ann.y1} r="11" fill="#ef4444" />
                                      <text
                                        x={ann.x1}
                                        y={ann.y1 + 4}
                                        fill="#ffffff"
                                        font-size="12"
                                        font-weight="700"
                                        text-anchor="middle"
                                      >
                                        {ann.stepNum ?? 1}
                                      </text>
                                    </g>
                                  }
                                >
                                  <rect
                                    x={ann.x1}
                                    y={ann.y1}
                                    width={Math.max(1, ann.x2 - ann.x1)}
                                    height={Math.max(1, ann.y2 - ann.y1)}
                                    fill="none"
                                    stroke="#ef4444"
                                    stroke-width="2.5"
                                    rx="4"
                                  />
                                </Show>
                              }
                            >
                              <line
                                x1={ann.x1}
                                y1={ann.y1}
                                x2={ann.x2}
                                y2={ann.y2}
                                stroke="#ef4444"
                                stroke-width="2.5"
                                marker-end="url(#redact-arrowhead)"
                              />
                            </Show>
                          )}
                        </For>
                      </svg>
                    </Show>
                    <Show when={activeDraftBox()}>
                      {(box) => (
                        <div
                          class={
                            tool() === "crop"
                              ? "crop-rect-box"
                              : `redact-rect-box ${tool() === "mosaic" ? "mosaic" : ""}`
                          }
                          style={box()}
                        />
                      )}
                    </Show>
                  </div>
                )}
              </Show>
            </div>
          </div>

          <div class="modal-footer" style={{ "justify-content": "space-between" }}>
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
                checked={copyOnSave()}
                onChange={(e) => setCopyOnSave(e.currentTarget.checked)}
              />
              <span>{t("redact.copyAfterSave")}</span>
            </label>
            <div style={{ display: "flex", gap: "8px" }}>
              <Show when={imgSrc()}>
                <button
                  type="button"
                  class="btn sm"
                  onClick={() => {
                    const src = imgSrc();
                    if (!src) return;
                    const anns = annotations();
                    if (anns.length > 0 && imgEl && natSize().w > 0) {
                      try {
                        const nw = natSize().w;
                        const nh = natSize().h;
                        const dw = dispSize().w || nw;
                        const dh = dispSize().h || nh;
                        const sx = nw / dw;
                        const sy = nh / dh;
                        const canvas = document.createElement("canvas");
                        canvas.width = nw;
                        canvas.height = nh;
                        const ctx = canvas.getContext("2d");
                        if (ctx) {
                          ctx.drawImage(imgEl, 0, 0, nw, nh);
                          ctx.strokeStyle = "#ef4444";
                          ctx.fillStyle = "#ef4444";
                          ctx.lineWidth = Math.max(2, Math.round(3 * sx));
                          for (const ann of anns) {
                            if (ann.kind === "box") {
                              ctx.strokeRect(
                                ann.x1 * sx,
                                ann.y1 * sy,
                                (ann.x2 - ann.x1) * sx,
                                (ann.y2 - ann.y1) * sy,
                              );
                            } else if (ann.kind === "arrow") {
                              const x1 = ann.x1 * sx;
                              const y1 = ann.y1 * sy;
                              const x2 = ann.x2 * sx;
                              const y2 = ann.y2 * sy;
                              ctx.beginPath();
                              ctx.moveTo(x1, y1);
                              ctx.lineTo(x2, y2);
                              ctx.stroke();
                              const ang = Math.atan2(y2 - y1, x2 - x1);
                              const head = 14 * sx;
                              ctx.beginPath();
                              ctx.moveTo(x2, y2);
                              ctx.lineTo(
                                x2 - head * Math.cos(ang - Math.PI / 6),
                                y2 - head * Math.sin(ang - Math.PI / 6),
                              );
                              ctx.lineTo(
                                x2 - head * Math.cos(ang + Math.PI / 6),
                                y2 - head * Math.sin(ang + Math.PI / 6),
                              );
                              ctx.closePath();
                              ctx.fill();
                            } else {
                              const cx = ann.x1 * sx;
                              const cy = ann.y1 * sy;
                              const r = 12 * sx;
                              ctx.beginPath();
                              ctx.arc(cx, cy, r, 0, Math.PI * 2);
                              ctx.fill();
                              ctx.fillStyle = "#fff";
                              ctx.font = `bold ${Math.round(13 * sx)}px sans-serif`;
                              ctx.textAlign = "center";
                              ctx.textBaseline = "middle";
                              ctx.fillText(String(ann.stepNum ?? 1), cx, cy);
                              ctx.fillStyle = "#ef4444";
                            }
                          }
                          const dataUrl = canvas.toDataURL("image/png");
                          const a = document.createElement("a");
                          a.href = dataUrl;
                          a.download = `clipkeep-${props.clipId ?? "image"}.png`;
                          document.body.appendChild(a);
                          a.click();
                          a.remove();
                          props.onToast?.(t("redact.savedPngToast"));
                          return;
                        }
                      } catch {
                        // Fall back to direct download
                      }
                    }
                    const a = document.createElement("a");
                    a.href = src;
                    a.download = `clipkeep-${props.clipId ?? "image"}.png`;
                    document.body.appendChild(a);
                    a.click();
                    a.remove();
                    props.onToast?.(t("redact.savedPngToast"));
                  }}
                >
                  {t("redact.savePngBtn")}
                </button>
              </Show>
              <button type="button" class="btn sm" onClick={props.onClose}>
                {t("common.cancel")}
              </button>
              <button
                type="button"
                class="btn sm primary"
                data-testid="redact-apply-btn"
                disabled={saving() || (!cropRect() && redactions().length === 0)}
                onClick={() => void handleSave()}
              >
                {saving() ? t("common.saving") : t("redact.applyBtn")}
              </button>
            </div>
          </div>
        </div>
      </dialog>
    </Show>
  );
}
