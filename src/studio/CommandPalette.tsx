import { createEffect, createMemo, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { SfIcon } from "../components/icons/Icons";
import { t } from "../lib/i18n";
import {
  formatIpcError,
  lockVault,
  openWindow,
  securityTogglePrivacyBlur,
  systemRunAutoBackupNow,
  triggerOcrSnip,
} from "../lib/ipc";
import { fuzzyMatchScore } from "../lib/smartTextHelpers";
import { useStudio } from "./StudioContext";

interface CommandItem {
  id: string;
  label: string;
  group: string;
  icon: string;
  hint?: string;
  run: () => void | Promise<void>;
}

export function CommandPalette() {
  const s = useStudio();
  const [open, setOpen] = createSignal(false);
  const [query, setQuery] = createSignal("");
  const [activeIdx, setActiveIdx] = createSignal(0);
  let inputEl: HTMLInputElement | undefined;

  onMount(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setOpen((prev) => {
          const next = !prev;
          if (next) {
            setQuery("");
            setActiveIdx(0);
            queueMicrotask(() => inputEl?.focus());
          }
          return next;
        });
      } else if (open() && e.key === "Escape") {
        e.preventDefault();
        setOpen(false);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    onCleanup(() => window.removeEventListener("keydown", onKeyDown));
  });

  const commands = createMemo<CommandItem[]>(() => {
    const list: CommandItem[] = [
      {
        id: "nav-notes",
        label: t("sidebar.allNotes"),
        group: t("cmd.groupNav"),
        icon: "note",
        run: () => {
          s.setSection("notes");
          s.setActiveCatId("all");
        },
      },
      {
        id: "nav-clipboard",
        label: t("sidebar.recentClips"),
        group: t("cmd.groupNav"),
        icon: "clipboard",
        run: () => s.setSection("clipboard"),
      },
      {
        id: "nav-totp",
        label: t("sidebar.totp"),
        group: t("cmd.groupNav"),
        icon: "shield",
        run: () => s.setSection("totp"),
      },
      {
        id: "nav-trash",
        label: t("sidebar.trash"),
        group: t("cmd.groupNav"),
        icon: "trash",
        run: () => s.setSection("trash"),
      },
      {
        id: "act-new-note",
        label: t("list.newBtn"),
        group: t("cmd.groupActions"),
        icon: "plus",
        run: async () => {
          await s.createNoteRecord();
        },
      },
      {
        id: "act-tpl-bank",
        label: `${t("list.newBtn")}: ${t("list.tplBank")}`,
        group: t("cmd.groupActions"),
        icon: "bank",
        run: () => s.createFromTemplate("bank"),
      },
      {
        id: "act-tpl-login",
        label: `${t("list.newBtn")}: ${t("list.tplLogin")}`,
        group: t("cmd.groupActions"),
        icon: "lock",
        run: () => s.createFromTemplate("login"),
      },
      {
        id: "act-tpl-todo",
        label: `${t("list.newBtn")}: ${t("list.tplTodo")}`,
        group: t("cmd.groupActions"),
        icon: "check",
        run: () => s.createFromTemplate("todo"),
      },
      {
        id: "act-open-popup",
        label: t("sidebar.miniPano"),
        group: t("cmd.groupActions"),
        icon: "bolt",
        hint: "Alt+C",
        run: () => openWindow("popup"),
      },
      {
        id: "act-open-hud",
        label: t("sidebar.queueHudQuick"),
        group: t("cmd.groupActions"),
        icon: "kanban",
        run: () => openWindow("queue_hud"),
      },
      {
        id: "act-ocr-snip",
        label: t("settings.ocrSnipAutoPasteLabel"),
        group: t("cmd.groupActions"),
        icon: "ocr",
        hint: "Alt+Shift+O",
        run: async () => {
          await triggerOcrSnip();
        },
      },
      {
        id: "act-privacy-blur",
        label: t("settings.hkPrivacyBlurLabel"),
        group: t("cmd.groupActions"),
        icon: "eyeOff",
        hint: "Alt+B",
        run: async () => {
          await securityTogglePrivacyBlur();
        },
      },
      {
        id: "act-vault-toggle",
        label: s.vaultUnlocked() ? t("settings.lockVault") : t("ws.unlockVaultBtn"),
        group: t("cmd.groupActions"),
        icon: s.vaultUnlocked() ? "lock" : "unlock",
        run: () => {
          if (s.vaultUnlocked()) {
            void lockVault().then(() => s.hydrateFromBackend());
          } else {
            s.setVaultModalOpen(true);
          }
        },
      },
      {
        id: "act-backup-now",
        label: t("settings.groupAutoBackup"),
        group: t("cmd.groupActions"),
        icon: "save",
        run: async () => {
          try {
            await systemRunAutoBackupNow();
            s.toast(t("settings.autoBackupDone"));
          } catch (e) {
            s.toast(formatIpcError(e));
          }
        },
      },
      {
        id: "set-general",
        label: `${t("settings.title")} — ${t("settings.tabGeneral")}`,
        group: t("cmd.groupSettings"),
        icon: "settings",
        run: () => {
          s.setSettingsTab("general");
          s.setSettingsOpen(true);
        },
      },
      {
        id: "set-shortcuts",
        label: `${t("settings.title")} — ${t("settings.tabShortcuts")}`,
        group: t("cmd.groupSettings"),
        icon: "keyboard",
        run: () => {
          s.setSettingsTab("shortcuts");
          s.setSettingsOpen(true);
        },
      },
      {
        id: "set-sync",
        label: `${t("settings.title")} — ${t("settings.tabSync")}`,
        group: t("cmd.groupSettings"),
        icon: "phone",
        run: () => {
          s.setSettingsTab("sync");
          s.setSettingsOpen(true);
        },
      },
      {
        id: "set-security",
        label: `${t("settings.title")} — ${t("settings.tabSecurity")}`,
        group: t("cmd.groupSettings"),
        icon: "lock",
        run: () => {
          s.setSettingsTab("security");
          s.setSettingsOpen(true);
        },
      },
    ];

    for (const cat of s.categories()) {
      list.push({
        id: `cat-${cat.id}`,
        label: cat.name,
        group: t("cmd.groupFolders"),
        icon: "folder",
        run: () => {
          s.setSection("notes");
          s.setActiveCatId(cat.id);
        },
      });
    }

    for (const note of s.notes().slice(0, 60)) {
      list.push({
        id: `note-${note.id}`,
        label: note.title || t("common.untitledNote"),
        group: t("cmd.groupNotes"),
        icon: note.isLocked ? "lock" : "note",
        run: () => {
          s.setSection("notes");
          s.selectNote(note.id);
        },
      });
    }

    return list;
  });

  const filtered = createMemo(() => {
    const q = query().trim();
    if (!q) return commands().slice(0, 14);
    return commands()
      .map((item) => ({
        item,
        score: Math.max(fuzzyMatchScore(q, item.label), fuzzyMatchScore(q, item.group) * 0.6),
      }))
      .filter((x) => x.score > 0)
      .sort((a, b) => b.score - a.score)
      .slice(0, 16)
      .map((x) => x.item);
  });

  createEffect(() => {
    void filtered();
    setActiveIdx(0);
  });

  const executeItem = (item: CommandItem) => {
    setOpen(false);
    void item.run();
  };

  return (
    <Show when={open()}>
      <dialog
        open
        class="modal-backdrop"
        aria-label={t("cmd.title")}
        onClick={(e) => {
          if (e.target === e.currentTarget) setOpen(false);
        }}
        onKeyDown={(e) => {
          if (e.key === "Escape") setOpen(false);
        }}
      >
        <div
          class="modal-dialog"
          style={{
            "max-width": "520px",
            width: "92vw",
            padding: "12px",
            display: "flex",
            "flex-direction": "column",
            gap: "8px",
          }}
        >
          <div style={{ display: "flex", "align-items": "center", gap: "8px" }}>
            <SfIcon name="search" size={14} />
            <input
              ref={inputEl}
              type="text"
              class="input"
              style={{ flex: 1, "font-size": "13px" }}
              placeholder={t("cmd.placeholder")}
              value={query()}
              onInput={(e) => setQuery(e.currentTarget.value)}
              onKeyDown={(e) => {
                const items = filtered();
                if (e.key === "ArrowDown") {
                  e.preventDefault();
                  if (items.length > 0) setActiveIdx((i) => (i + 1) % items.length);
                } else if (e.key === "ArrowUp") {
                  e.preventDefault();
                  if (items.length > 0) setActiveIdx((i) => (i - 1 + items.length) % items.length);
                } else if (e.key === "Enter") {
                  e.preventDefault();
                  const hit = items[activeIdx()];
                  if (hit) executeItem(hit);
                } else if (e.key === "Escape") {
                  e.preventDefault();
                  setOpen(false);
                }
              }}
            />
            <span class="badge" style={{ "font-size": "10px", opacity: 0.7 }}>
              Ctrl+K
            </span>
          </div>

          <div
            style={{
              "max-height": "320px",
              "overflow-y": "auto",
              display: "flex",
              "flex-direction": "column",
              gap: "2px",
            }}
          >
            <Show
              when={filtered().length > 0}
              fallback={
                <div
                  style={{
                    padding: "16px",
                    "text-align": "center",
                    color: "var(--text-muted)",
                    "font-size": "12px",
                  }}
                >
                  {t("cmd.empty")}
                </div>
              }
            >
              <For each={filtered()}>
                {(item, idx) => (
                  <button
                    type="button"
                    class={`ctx-item ${idx() === activeIdx() ? "active" : ""}`}
                    style={{
                      display: "flex",
                      "justify-content": "space-between",
                      "align-items": "center",
                      width: "100%",
                      padding: "7px 10px",
                      "border-radius": "6px",
                      background:
                        idx() === activeIdx()
                          ? "var(--bg-selected, rgba(59,130,246,0.18))"
                          : "transparent",
                    }}
                    onMouseEnter={() => setActiveIdx(idx())}
                    onClick={() => executeItem(item)}
                  >
                    <span
                      style={{
                        display: "flex",
                        "align-items": "center",
                        gap: "8px",
                        overflow: "hidden",
                      }}
                    >
                      <SfIcon name={item.icon} size={13} />
                      <span
                        style={{
                          "white-space": "nowrap",
                          overflow: "hidden",
                          "text-overflow": "ellipsis",
                        }}
                      >
                        {item.label}
                      </span>
                    </span>
                    <span
                      style={{
                        display: "flex",
                        "align-items": "center",
                        gap: "6px",
                        "font-size": "11px",
                        color: "var(--text-muted)",
                      }}
                    >
                      <span>{item.group}</span>
                      <Show when={item.hint}>
                        <span class="badge" style={{ "font-size": "10px" }}>
                          {item.hint}
                        </span>
                      </Show>
                    </span>
                  </button>
                )}
              </For>
            </Show>
          </div>
        </div>
      </dialog>
    </Show>
  );
}
