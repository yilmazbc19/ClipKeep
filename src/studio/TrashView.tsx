import { createSignal, For, Show } from "solid-js";
import { SfIcon } from "../components/icons/Icons";
import { t } from "../lib/i18n";
import { useStudio } from "./StudioContext";

export function TrashView() {
  const s = useStudio();
  const [confirmEmpty, setConfirmEmpty] = createSignal(false);
  const [pendingPurgeId, setPendingPurgeId] = createSignal<string | null>(null);
  let trashTitleRef: HTMLElement | undefined;

  return (
    <main
      class="workspace-pane"
      aria-label={t("trash.aria")}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          setPendingPurgeId(null);
          setConfirmEmpty(false);
        }
      }}
    >
      <header class="workspace-toolbar">
        <div class="toolbar-group">
          <button
            type="button"
            class="btn xs compact-only-btn"
            onClick={() => s.setCompactNavOpen(true)}
          >
            <SfIcon name="folder" size={12} />
            <span>{t("studio.compactFoldersBtn")}</span>
          </button>
          <strong ref={trashTitleRef} tabIndex={-1} style={{ "font-size": "14px" }}>
            {t("trash.title")}
          </strong>
          <span class="badge">{s.trash().length}</span>
        </div>

        <div class="toolbar-group">
          <Show
            when={!confirmEmpty()}
            fallback={
              <>
                <span style={{ "font-size": "12px", color: "var(--danger)" }}>
                  {t("trash.confirmAll")}
                </span>
                <button
                  type="button"
                  class="btn xs danger"
                  onClick={async () => {
                    await s.emptyAllTrash();
                    setConfirmEmpty(false);
                  }}
                >
                  {t("trash.confirmYes")}
                </button>
                <button type="button" class="btn xs" onClick={() => setConfirmEmpty(false)}>
                  {t("trash.giveUp")}
                </button>
              </>
            }
          >
            <button
              type="button"
              class="btn sm danger"
              disabled={s.trash().length === 0}
              onClick={() => {
                setPendingPurgeId(null);
                setConfirmEmpty(true);
              }}
            >
              {t("trash.emptyBtn")}
            </button>
          </Show>
        </div>
      </header>

      <div class="pane-scroll">
        <div class="view-container">
          <Show
            when={s.trash().length > 0}
            fallback={
              <div class="empty-state">
                <SfIcon name="trash" size={28} />
                <div style={{ "font-size": "14px", "font-weight": "600" }}>
                  {t("trash.emptyTitle")}
                </div>
                <div style={{ "font-size": "12px", color: "var(--text-muted)" }}>
                  {t("trash.emptyDesc")}
                </div>
              </div>
            }
          >
            <For each={s.trash()}>
              {(item) => (
                <div class="clip-list-row">
                  <div class="clip-row-main">
                    <div class="clip-row-title">{item.title || t("common.untitledNote")}</div>
                    <div class="clip-row-sub">
                      {item.categoryName} ·{" "}
                      <span class={item.daysLeft <= 3 ? "badge warn" : ""}>
                        {t("trash.daysLeft", { n: item.daysLeft })}
                      </span>{" "}
                      — {item.preview}
                    </div>
                  </div>
                  <div
                    style={{
                      display: "flex",
                      gap: "6px",
                      "flex-shrink": "0",
                      "align-items": "center",
                    }}
                  >
                    <button
                      type="button"
                      class="btn xs success"
                      onClick={() => {
                        setPendingPurgeId(null);
                        void s.restoreTrashedNote(item.id);
                      }}
                    >
                      {t("common.restore")}
                    </button>
                    <Show
                      when={pendingPurgeId() === item.id}
                      fallback={
                        <button
                          type="button"
                          class="btn xs danger"
                          onClick={() => setPendingPurgeId(item.id)}
                        >
                          {t("trash.purge")}
                        </button>
                      }
                    >
                      <span style={{ "font-size": "11px", color: "var(--danger)" }}>
                        {t("trash.purgeConfirmAsk")}
                      </span>
                      <button
                        type="button"
                        class="btn xs danger"
                        onClick={async () => {
                          await s.purgeTrashedNote(item.id);
                          setPendingPurgeId(null);
                          queueMicrotask(() => {
                            const nextRowBtn =
                              document.querySelector<HTMLButtonElement>(".clip-list-row button");
                            (nextRowBtn ?? trashTitleRef)?.focus();
                          });
                        }}
                      >
                        {t("trash.confirmYes")}
                      </button>
                      <button type="button" class="btn xs" onClick={() => setPendingPurgeId(null)}>
                        {t("trash.giveUp")}
                      </button>
                    </Show>
                  </div>
                </div>
              )}
            </For>
          </Show>
        </div>
      </div>
    </main>
  );
}
