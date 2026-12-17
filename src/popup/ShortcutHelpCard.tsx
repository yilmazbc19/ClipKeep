import { Show } from "solid-js";
import { t } from "../lib/i18n";

interface ShortcutHelpCardProps {
  open: boolean;
  onClose: () => void;
}

export function ShortcutHelpCard(props: ShortcutHelpCardProps) {
  return (
    <Show when={props.open}>
      <div
        class="popup-quick-card"
        data-testid="popup-kbd-help-card"
        style={{ "margin-bottom": "6px", "font-size": "11.5px", gap: "6px" }}
      >
        <div
          style={{
            display: "flex",
            "justify-content": "space-between",
            "align-items": "center",
          }}
        >
          <strong>{t("popup.helpTitle")}</strong>
          <button type="button" class="btn xs" onClick={props.onClose}>
            Esc
          </button>
        </div>
        <div
          style={{
            display: "grid",
            "grid-template-columns": "1fr 1fr",
            gap: "4px 10px",
            color: "var(--text-secondary)",
          }}
        >
          <span>{t("popup.helpNav")}</span>
          <span>{t("popup.helpCat")}</span>
          <span>{t("popup.helpTab")}</span>
          <span>{t("popup.helpJump")}</span>
          <span>{t("popup.helpEnter")}</span>
          <span>{t("popup.helpAltEnter")}</span>
          <span>{t("popup.helpMulti")}</span>
          <span>{t("popup.helpCopy")}</span>
          <span>{t("popup.helpEdit")}</span>
          <span>{t("popup.helpPeek")}</span>
          <span>{t("popup.helpPinDel")}</span>
          <span>{t("popup.helpRepeat")}</span>
          <span>{t("popup.helpResize")}</span>
          <span>{t("popup.helpQuickSlots")}</span>
        </div>
      </div>
    </Show>
  );
}
