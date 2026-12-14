import { For, Show } from "solid-js";
import {
  clipNeedsRemoteTextResolution,
  copyResolvedClipFilePaths,
} from "../lib/clipContentResolver";
import { t } from "../lib/i18n";
import {
  copySensitiveTextToClipboard,
  formatIpcError,
  isTauriRuntime,
  type OcrEntityChip,
  type StoredOcrPayload,
} from "../lib/ipc";
import { parseClipFilePaths } from "../lib/panomEngines";
import { ClipOcrSection } from "./ClipOcrSection";
import { ClipThumbnail } from "./ClipThumbnail";

export interface ExpandableClipItem {
  id: string;
  type: string;
  content: string;
  sensitivity: string;
  charCount?: number;
  isContentTruncated?: boolean;
  isLocked?: boolean;
  hasThumbnail?: boolean;
  hasOcrText?: boolean;
  ocrPreview?: string | null;
  ocrIsSecret?: boolean;
  ocrEntities?: OcrEntityChip[];
}

export interface ClipExpandBodyProps {
  clip: ExpandableClipItem;
  resolvedText?: string | null;
  peekedText: string | null;
  blurred: boolean;
  compact?: boolean;
  onToast: (msg: string) => void;
  onRetryResolve?: () => void;
  onOcrExtracted?: (payload: StoredOcrPayload) => void;
  onSaveOcrAsNote?: (payload: StoredOcrPayload | null) => void;
}

export function ClipExpandBody(props: ClipExpandBodyProps) {
  const isImage = () => props.clip.type === "image" || props.clip.type === "image_ocr";
  const isSensitive = () => props.clip.sensitivity !== "normal" || Boolean(props.clip.isLocked);
  const maskText = () => (props.blurred || isSensitive()) && props.peekedText === null;
  const displayText = () => props.peekedText ?? props.resolvedText ?? props.clip.content;
  const charTotal = () => props.clip.charCount ?? 0;
  const isFilesClip = () => props.clip.type === "files" && !maskText();
  const resolveFailed = () =>
    isFilesClip() &&
    clipNeedsRemoteTextResolution(props.clip) &&
    props.resolvedText === null &&
    props.peekedText === null;
  const waitingRemoteFiles = () =>
    isFilesClip() &&
    clipNeedsRemoteTextResolution(props.clip) &&
    props.resolvedText === undefined &&
    props.peekedText === null;
  const parsedFiles = () =>
    isFilesClip() && !waitingRemoteFiles() && !resolveFailed()
      ? parseClipFilePaths(displayText())
      : [];

  const copySinglePathText = async (text: string) => {
    if (!text) return;
    try {
      if (isTauriRuntime()) {
        await copySensitiveTextToClipboard(text, false);
      } else {
        await navigator.clipboard?.writeText(text);
      }
      props.onToast(t("clip.pathsCopiedToast"));
    } catch (e) {
      props.onToast(formatIpcError(e));
    }
  };

  const handleCopyAllPaths = (quoted: boolean) => {
    void copyResolvedClipFilePaths(props.clip, {
      resolvedText: props.resolvedText ?? undefined,
      quoted,
      onError: props.onToast,
      onCopied: () => props.onToast(t("clip.pathsCopiedToast")),
    });
  };

  return (
    <div class="p-expanded-body" data-testid={`clip-expanded-${props.clip.id}`}>
      <ClipThumbnail
        clipId={props.clip.id}
        hasThumbnail={Boolean(props.clip.hasThumbnail) && !props.clip.isLocked}
        blurred={maskText()}
        variant={props.compact ? "expanded" : "studio"}
      />
      <Show when={!isImage() && charTotal() > 120}>
        <div
          style={{
            display: "flex",
            "justify-content": "flex-end",
            "margin-bottom": "4px",
          }}
        >
          <span class="badge mono">{t("popup.charsCount", { n: charTotal() })}</span>
        </div>
      </Show>
      <Show
        when={!waitingRemoteFiles()}
        fallback={
          <div class="muted" style={{ "font-size": "11px" }}>
            {t("common.loading")}
          </div>
        }
      >
        <Show
          when={!resolveFailed()}
          fallback={
            <div
              style={{ display: "flex", "align-items": "center", gap: "8px", "flex-wrap": "wrap" }}
            >
              <span class="muted" style={{ "font-size": "11.5px" }}>
                {props.clip.content}
              </span>
              <Show when={props.onRetryResolve}>
                <button type="button" class="btn xs" onClick={() => props.onRetryResolve?.()}>
                  {t("common.retry")}
                </button>
              </Show>
            </div>
          }
        >
          <Show
            when={isFilesClip() && parsedFiles().length > 0}
            fallback={
              <div
                class={maskText() ? "secret-text" : ""}
                style={{ "white-space": "pre-wrap", "word-break": "break-word" }}
              >
                {displayText()}
              </div>
            }
          >
            <div class="file-paths-box">
              <div class="file-paths-head">
                <span class="badge">{t("clip.filesCountLabel", { n: parsedFiles().length })}</span>
                <div style={{ display: "flex", gap: "4px", "flex-wrap": "wrap" }}>
                  <button type="button" class="btn xs" onClick={() => handleCopyAllPaths(false)}>
                    {t("clip.copyPathsBtn")}
                  </button>
                  <button type="button" class="btn xs" onClick={() => handleCopyAllPaths(true)}>
                    {t("clip.copyQuotedPathsBtn")}
                  </button>
                </div>
              </div>
              <ul class="file-paths-list">
                <For each={parsedFiles()}>
                  {(entry) => (
                    <li>
                      <button
                        type="button"
                        class="file-path-row"
                        title={entry.fullPath}
                        onClick={(ev) =>
                          void copySinglePathText(
                            ev.shiftKey ? `"${entry.fullPath}"` : entry.fullPath,
                          )
                        }
                      >
                        <span class="file-path-name">{entry.name}</span>
                        <Show when={entry.dir}>
                          <span class="file-path-dir mono">{entry.dir}</span>
                        </Show>
                      </button>
                    </li>
                  )}
                </For>
              </ul>
            </div>
          </Show>
        </Show>
      </Show>
      <ClipOcrSection
        clipId={props.clip.id}
        contentType={props.clip.type}
        hasOcrText={props.clip.hasOcrText}
        ocrPreview={props.clip.ocrPreview}
        ocrIsSecret={props.clip.ocrIsSecret}
        ocrEntities={props.clip.ocrEntities}
        isLocked={props.clip.isLocked}
        blurred={props.blurred || isSensitive()}
        compact={props.compact}
        onToast={props.onToast}
        onExtracted={props.onOcrExtracted}
        onSaveAsNote={props.onSaveOcrAsNote}
      />
    </div>
  );
}
