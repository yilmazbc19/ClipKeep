import { For } from "solid-js";
import { t } from "../lib/i18n";
import { applyQuickTextTransform, type QuickTransformKind } from "../lib/panomEngines";
import { extractTextEntities } from "../lib/smartTextHelpers";

interface ClipSmartStripProps {
  rawText: string;
  isSensitive: boolean;
  clipId?: string;
  onPasteText: (text: string, clipId?: string) => void;
}

function entityChipLabel(kind: "iban" | "url" | "email" | "phone"): string {
  if (kind === "iban") return t("popup.entityIban");
  if (kind === "url") return t("popup.entityUrl");
  if (kind === "email") return t("popup.entityEmail");
  return t("popup.entityPhone");
}

export function ClipSmartStrip(props: ClipSmartStripProps) {
  if (!props.rawText || props.isSensitive) return null;
  const entities = extractTextEntities(props.rawText);
  const transforms: Array<[QuickTransformKind, string]> = [
    ["upper", t("popup.txUpper")],
    ["lower", t("popup.txLower")],
    ["title", t("popup.txTitle")],
    ["cleanSpaces", t("popup.txTrim")],
  ];
  return (
    <div
      class="p-smart-strip"
      style={{
        display: "flex",
        "flex-wrap": "wrap",
        gap: "4px",
        padding: "4px 6px 2px",
      }}
    >
      <For each={entities}>
        {(ent) => (
          <button
            type="button"
            class="btn xs primary"
            data-testid={`popup-entity-chip-${ent.kind}`}
            title={ent.value}
            onClick={(ev) => {
              ev.stopPropagation();
              props.onPasteText(ent.value, props.clipId);
            }}
          >
            {entityChipLabel(ent.kind)}
          </button>
        )}
      </For>
      <For each={transforms}>
        {([kind, label]) => (
          <button
            type="button"
            class="btn xs"
            data-testid={`popup-tx-chip-${kind}`}
            onClick={(ev) => {
              ev.stopPropagation();
              props.onPasteText(applyQuickTextTransform(props.rawText, kind), props.clipId);
            }}
          >
            {label}
          </button>
        )}
      </For>
    </div>
  );
}
