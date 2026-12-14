import { createSignal, For, Show } from "solid-js";
import { t } from "../lib/i18n";
import {
  copyClipOcrText,
  formatIpcError,
  type OcrEntityChip,
  pasteClipOcrText,
  runOcrForClip,
  type StoredOcrPayload,
} from "../lib/ipc";

export interface ClipOcrSectionProps {
  clipId: string;
  contentType: string;
  hasOcrText?: boolean;
  ocrPreview?: string | null;
  ocrIsSecret?: boolean;
  ocrEntities?: OcrEntityChip[];
  isLocked?: boolean;
  blurred?: boolean;
  compact?: boolean;
  onExtracted?: (payload: StoredOcrPayload) => void;
  onSaveAsNote?: (payload: StoredOcrPayload | null) => void;
  onToast: (msg: string) => void;
}

export function ClipOcrSection(props: ClipOcrSectionProps) {
  const [busy, setBusy] = createSignal(false);
  const [solved, setSolved] = createSignal<StoredOcrPayload | null>(null);

  const isImageClip = () => props.contentType === "image" || props.contentType === "image_ocr";
  const effectivePreview = () => solved()?.preview ?? props.ocrPreview ?? null;
  const effectiveHasOcr = () => Boolean(solved() ? !solved()?.encryptedEmpty : props.hasOcrText);
  const effectiveEntities = () => solved()?.entities ?? props.ocrEntities ?? [];
  const isSecretText = () =>
    Boolean(props.blurred || props.isLocked || solved()?.isSecret || props.ocrIsSecret);

  const handleSolve = async (ev: MouseEvent) => {
    ev.stopPropagation();
    if (busy() || props.isLocked) return;
    setBusy(true);
    try {
      const payload = await runOcrForClip(props.clipId);
      setSolved(payload);
      props.onExtracted?.(payload);
      if (payload.encryptedEmpty || !payload.preview) {
        props.onToast(t("ocr.noTextFound"));
      }
    } catch (e) {
      props.onToast(formatIpcError(e));
    } finally {
      setBusy(false);
    }
  };

  const handleCopyText = async (ev: MouseEvent) => {
    ev.stopPropagation();
    try {
      await copyClipOcrText(props.clipId, "default");
      props.onToast(t("ctx.clipCopied"));
    } catch (e) {
      props.onToast(formatIpcError(e));
    }
  };

  const handlePasteText = async (ev: MouseEvent) => {
    ev.stopPropagation();
    try {
      const out = await pasteClipOcrText(props.clipId, "default");
      props.onToast(out.message || t("ctx.clipCopied"));
    } catch (e) {
      props.onToast(formatIpcError(e));
    }
  };

  const handleEntityClick = async (ev: MouseEvent, chip: OcrEntityChip) => {
    ev.stopPropagation();
    try {
      if (ev.shiftKey) {
        const out = await pasteClipOcrText(props.clipId, "default", chip.value);
        props.onToast(out.message || t("ocr.entityCopyToast", { label: chip.label }));
      } else {
        await copyClipOcrText(props.clipId, "default", chip.value);
        props.onToast(t("ocr.entityCopyToast", { label: chip.label }));
      }
    } catch (e) {
      props.onToast(formatIpcError(e));
    }
  };

  return (
    <Show when={isImageClip()}>
      <div class={`ocr-clip-box ${props.compact ? "compact" : ""}`}>
        <Show
          when={effectiveHasOcr() && effectivePreview()}
          fallback={
            <div class="ocr-actions-row">
              <button
                type="button"
                class="btn xs"
                disabled={busy() || Boolean(props.isLocked)}
                onClick={(ev) => void handleSolve(ev)}
              >
                {busy() ? t("ocr.solving") : t("ocr.solveBtn")}
              </button>
            </div>
          }
        >
          <div class="ocr-preview-line">
            <span class="ocr-preview-label">{t("ocr.textLabel")}:</span>{" "}
            <span class={isSecretText() ? "secret-text" : ""}>{effectivePreview()}</span>
          </div>
          <Show when={effectiveEntities().length > 0}>
            <div class="ocr-entities-row">
              <For each={effectiveEntities().slice(0, 5)}>
                {(chip) => (
                  <button
                    type="button"
                    class={`btn xs ocr-entity-chip ${isSecretText() ? "secret-text" : ""}`}
                    onClick={(ev) => void handleEntityClick(ev, chip)}
                  >
                    <span>{chip.label}:</span>
                    <span class="mono">{chip.value}</span>
                  </button>
                )}
              </For>
            </div>
          </Show>
          <div class="ocr-actions-row">
            <button type="button" class="btn xs" onClick={(ev) => void handleCopyText(ev)}>
              {t("ocr.copyTextBtn")}
            </button>
            <button type="button" class="btn xs primary" onClick={(ev) => void handlePasteText(ev)}>
              {t("ocr.pasteTextBtn")}
            </button>
            <Show when={props.onSaveAsNote && !props.isLocked}>
              <button
                type="button"
                class="btn xs"
                onClick={(ev) => {
                  ev.stopPropagation();
                  props.onSaveAsNote?.(solved());
                }}
              >
                {t("ocr.saveAsNoteBtn")}
              </button>
            </Show>
          </div>
        </Show>
      </div>
    </Show>
  );
}
