import { createEffect, For, Match, Show, Switch } from "solid-js";
import { SfIcon } from "../components/icons/Icons";
import { UpdateModal } from "../components/UpdateModal";
import { t } from "../lib/i18n";
import { ClipboardView } from "./ClipboardView";
import { CommandPalette } from "./CommandPalette";
import { DiffModal } from "./DiffModal";
import { NoteListPane } from "./NoteListPane";
import { NoteModals } from "./NoteModals";
import { NoteWorkspace } from "./NoteWorkspace";
import { SettingsDialog } from "./SettingsDialog";
import { Sidebar } from "./Sidebar";
import { StudioProvider, useStudio } from "./StudioContext";
import { TotpView } from "./TotpView";
import { TrashView } from "./TrashView";

function StudioShellLayout() {
  const s = useStudio();
  const isTwoCol = () => s.section() !== "notes";

  createEffect(() => {
    document.title = t("win.studioTitle");
  });

  return (
    <div
      class={`studio-layout ${isTwoCol() ? "two-col" : ""} compact-${s.compactPane()} ${s.compactNavOpen() ? "drawer-open" : ""}`}
    >
      <Show when={s.compactNavOpen()}>
        <button
          type="button"
          class="drawer-backdrop"
          aria-label={t("common.close")}
          onClick={() => s.setCompactNavOpen(false)}
        />
      </Show>
      <Sidebar />

      <Switch
        fallback={
          <>
            <NoteListPane />
            <NoteWorkspace />
          </>
        }
      >
        <Match when={s.section() === "clipboard"}>
          <ClipboardView />
        </Match>
        <Match when={s.section() === "totp"}>
          <TotpView />
        </Match>
        <Match when={s.section() === "trash"}>
          <TrashView />
        </Match>
      </Switch>

      <SettingsDialog />
      <NoteModals />
      <DiffModal />
      <CommandPalette />
      <UpdateModal preferTarget="studio" />

      <div class="toast-host" aria-live="polite">
        <For each={s.toasts()}>
          {(item) => (
            <div class="toast-item">
              <SfIcon name="check" size={13} />
              <span>{item.msg}</span>
              <Show when={item.actionLabel && item.onAction}>
                <button
                  type="button"
                  class="btn xs primary"
                  style={{ "margin-inline-start": "6px" }}
                  onClick={() => {
                    const cb = item.onAction;
                    s.dismissToast(item.id);
                    cb?.();
                  }}
                >
                  {item.actionLabel}
                </button>
              </Show>
            </div>
          )}
        </For>
      </div>
    </div>
  );
}

export function StudioApp() {
  return (
    <StudioProvider>
      <StudioShellLayout />
    </StudioProvider>
  );
}
