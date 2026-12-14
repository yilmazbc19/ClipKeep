import { createEffect, createSignal, Show } from "solid-js";
import { t } from "../lib/i18n";
import { copySensitiveTextToClipboard, formatIpcError, qrGenerateSvg } from "../lib/ipc";
import { SfIcon } from "./icons/Icons";

interface QrModalProps {
  open: boolean;
  payload: string;
  title?: string;
  onClose: () => void;
  onToast?: (msg: string) => void;
}

export function QrModal(props: QrModalProps) {
  let dialogEl: HTMLDialogElement | undefined;
  const [svg, setSvg] = createSignal("");
  const [errMsg, setErrMsg] = createSignal("");
  const [loading, setLoading] = createSignal(false);

  createEffect(() => {
    if (!dialogEl) return;
    if (props.open && !dialogEl.open) {
      try {
        dialogEl.showModal();
      } catch {
        // Ignore in jsdom environments lacking full showModal support
      }
    } else if (!props.open && dialogEl.open) {
      dialogEl.close();
    }
  });

  createEffect(() => {
    if (!props.open) return;
    const raw = props.payload.trim();
    if (!raw) {
      setSvg("");
      setErrMsg(t("qr.emptyErr"));
      return;
    }
    const byteLen = new TextEncoder().encode(raw).length;
    if (byteLen > 520) {
      setSvg("");
      setErrMsg(t("qr.tooLongErr", { bytes: byteLen }));
      return;
    }
    setLoading(true);
    setErrMsg("");
    void qrGenerateSvg(raw)
      .then((res) => {
        setSvg(res);
        setErrMsg("");
      })
      .catch((e) => {
        setSvg("");
        setErrMsg(formatIpcError(e));
      })
      .finally(() => setLoading(false));
  });

  return (
    <Show when={props.open}>
      <dialog
        ref={dialogEl}
        class="modal-backdrop"
        aria-label={t("qr.modalTitle")}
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
        <div class="modal-dialog" style={{ "max-width": "380px" }}>
          <div class="modal-header">
            <div style={{ display: "flex", "align-items": "center", gap: "8px" }}>
              <SfIcon name="qr" size={16} />
              <span class="modal-title">{props.title || t("qr.modalTitle")}</span>
            </div>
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
            style={{ display: "flex", "flex-direction": "column", gap: "12px" }}
          >
            <Show when={loading()}>
              <div class="setting-desc" style={{ "text-align": "center" }}>
                {t("qr.generating")}
              </div>
            </Show>
            <Show when={errMsg()}>
              <div class="setting-desc" style={{ color: "var(--danger)", "text-align": "center" }}>
                {errMsg()}
              </div>
            </Show>
            <Show when={svg() && !errMsg()}>
              <div class="qr-svg-frame" data-testid="qr-svg-container" innerHTML={svg()} />
            </Show>
            <div
              class="mono"
              style={{
                "font-size": "11px",
                color: "var(--text-secondary)",
                "max-height": "72px",
                overflow: "auto",
                background: "var(--bg-input)",
                padding: "6px 8px",
                "border-radius": "6px",
                "word-break": "break-all",
              }}
            >
              {props.payload}
            </div>
          </div>

          <div class="modal-footer">
            <Show when={svg()}>
              <button
                type="button"
                class="btn sm"
                onClick={async () => {
                  await copySensitiveTextToClipboard(svg(), false).catch(() => {});
                  props.onToast?.(t("qr.svgCopied"));
                }}
              >
                {t("qr.copySvgBtn")}
              </button>
            </Show>
            <button type="button" class="btn sm primary" onClick={props.onClose}>
              {t("common.close")}
            </button>
          </div>
        </div>
      </dialog>
    </Show>
  );
}
