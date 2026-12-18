import { For, Show } from "solid-js";
import { SfIcon } from "../components/icons/Icons";
import { t } from "../lib/i18n";

export interface QuickFavoriteItem {
  id: string;
  title: string;
  useCount: number;
}

export interface PopupQuickFavoritesProps {
  items: QuickFavoriteItem[];
  onPaste: (id: string) => void;
}

export function PopupQuickFavorites(props: PopupQuickFavoritesProps) {
  return (
    <Show when={props.items.length > 0}>
      <div
        data-testid="popup-quick-favorites"
        style={{
          display: "flex",
          "align-items": "center",
          gap: "4px",
          "flex-wrap": "wrap",
          padding: "4px 6px",
          "margin-bottom": "4px",
          "border-radius": "8px",
          background: "rgba(255, 255, 255, 0.04)",
          border: "1px solid var(--border-subtle, rgba(255, 255, 255, 0.08))",
        }}
      >
        <span
          style={{
            "font-size": "10.5px",
            color: "var(--text-muted)",
            display: "inline-flex",
            "align-items": "center",
            gap: "3px",
            "margin-inline-end": "2px",
          }}
        >
          <SfIcon name="star" size={11} />
          <span>{t("popup.favoritesShelfLabel")}</span>
        </span>
        <For each={props.items}>
          {(item) => (
            <button
              type="button"
              class="btn xs"
              style={{
                "max-width": "120px",
                overflow: "hidden",
                "text-overflow": "ellipsis",
                "white-space": "nowrap",
                padding: "2px 7px",
                "font-size": "11px",
              }}
              title={`${item.title} (${item.useCount}×)`}
              onClick={() => props.onPaste(item.id)}
            >
              {item.title}
            </button>
          )}
        </For>
      </div>
    </Show>
  );
}
