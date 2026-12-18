import { createEffect, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { SfIcon } from "../components/icons/Icons";
import { t } from "../lib/i18n";
import { storageUnifiedSearch, type UnifiedSearchResponse } from "../lib/ipc";
import { useStudio } from "./StudioContext";
import type { NoteFilterKind, UiNote } from "./types";

export function NoteListPane() {
  const s = useStudio();
  const [tplMenuOpen, setTplMenuOpen] = createSignal(false);
  const [noteMenu, setNoteMenu] = createSignal<{ x: number; y: number; note: UiNote } | null>(null);
  const [unifiedRes, setUnifiedRes] = createSignal<UnifiedSearchResponse | null>(null);

  const unifiedHits = () => {
    const res = unifiedRes();
    if (!res) return null;
    return res.notes.length + res.clips.length + res.totp.length;
  };
  const hasUnifiedExtras = () => {
    const res = unifiedRes();
    return Boolean(res && (res.clips.length > 0 || res.totp.length > 0));
  };

  let unifiedTimer: ReturnType<typeof setTimeout> | undefined;
  let unifiedSeq = 0;

  onCleanup(() => {
    if (unifiedTimer) clearTimeout(unifiedTimer);
  });

  createEffect(() => {
    const q = s.search().trim();
    if (unifiedTimer) {
      clearTimeout(unifiedTimer);
      unifiedTimer = undefined;
    }
    if (q.length < 2) {
      ++unifiedSeq;
      setUnifiedRes(null);
      return;
    }
    const seq = ++unifiedSeq;
    unifiedTimer = setTimeout(() => {
      void storageUnifiedSearch(q, 40)
        .then((res) => {
          if (seq === unifiedSeq) {
            setUnifiedRes(res);
          }
        })
        .catch(() => {
          if (seq === unifiedSeq) setUnifiedRes(null);
        });
    }, 250);
  });

  const activeCategoryLabel = () =>
    s.activeCatId() === "all" ? t("sidebar.allNotes") : s.catById(s.activeCatId()).name;

  onMount(() => {
    const onPointerDown = (e: PointerEvent) => {
      const t = e.target as HTMLElement | null;
      if (tplMenuOpen() && !t?.closest(".split-wrap")) {
        setTplMenuOpen(false);
      }
      if (noteMenu() && !t?.closest(".ctx-menu")) {
        setNoteMenu(null);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setTplMenuOpen(false);
        setNoteMenu(null);
      }
    };
    document.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKeyDown);
    onCleanup(() => {
      document.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown);
    });
  });

  return (
    <section class="list-pane" aria-label={t("list.aria")}>
      <div class="list-header">
        <div class="search-box">
          <span class="search-box-icon">
            <SfIcon name="search" size={13} />
          </span>
          <input
            ref={(el) => s.registerSearchRef(el)}
            class="input"
            aria-label={t("list.searchAria")}
            placeholder={t("list.searchPlaceholder")}
            value={s.search()}
            onInput={(e) => s.setSearch(e.currentTarget.value)}
          />
        </div>

        <Show when={s.mathResult() !== null}>
          <button
            type="button"
            class="btn sm"
            style={{ "justify-content": "space-between", width: "100%" }}
            onClick={() => {
              const res = s.mathResult();
              if (res !== null) {
                s.copyText(res);
                s.toast(t("list.calcCopied", { res }));
              }
            }}
          >
            <span>{t("list.mathResult")}</span>
            <strong class="mono">= {s.mathResult()}</strong>
          </button>
        </Show>

        <div class="list-controls">
          <div style={{ display: "flex", "align-items": "center", gap: "6px", "min-width": "0" }}>
            <button
              type="button"
              class="btn xs compact-only-btn"
              onClick={() => s.setCompactNavOpen(true)}
            >
              <SfIcon name="folder" size={12} />
              <span>{t("studio.compactFoldersBtn")}</span>
            </button>
            <strong
              style={{
                "font-size": "12.5px",
                overflow: "hidden",
                "text-overflow": "ellipsis",
                "white-space": "nowrap",
              }}
            >
              {activeCategoryLabel()}
            </strong>
            <span class="badge">{s.filteredNotes().length}</span>
            <Show when={unifiedHits() !== null && (unifiedHits() ?? 0) > 0}>
              <span class="badge" data-testid="unified-search-badge">
                {t("notes.unifiedSearchHits", { count: unifiedHits() ?? 0 })}
              </span>
            </Show>
          </div>

          <div class="split-wrap" style={{ display: "flex", "align-items": "center", gap: "4px" }}>
            <select
              class="select"
              aria-label={t("list.filterAria")}
              value={s.noteFilter()}
              onChange={(e) => s.setNoteFilter(e.currentTarget.value as NoteFilterKind)}
            >
              <option value="all">{t("list.filterAll")}</option>
              <option value="pinned">{t("list.filterPinned")}</option>
              <option value="todo">{t("list.filterTodo")}</option>
              <option value="secrets">{t("list.filterSecrets")}</option>
              <option value="acil">{t("ws.tagUrgent")}</option>
              <option value="musteri">{t("ws.tagClient")}</option>
              <option value="kisisel">{t("ws.tagPersonal")}</option>
            </select>

            <div class="split-btn">
              <button
                type="button"
                class="btn sm primary split-btn-main"
                onClick={() => void s.createNoteRecord()}
              >
                <SfIcon name="plus" size={12} />
                <span>{t("list.newBtn")}</span>
              </button>
              <button
                type="button"
                class="btn sm primary split-btn-caret"
                aria-label={t("list.newFromTemplateAria")}
                onClick={() => setTplMenuOpen((v) => !v)}
              >
                <SfIcon name="chevronDown" size={12} />
              </button>

              <Show when={tplMenuOpen()}>
                <div
                  class="ctx-menu"
                  style={{
                    position: "absolute",
                    top: "32px",
                    "inset-inline-end": "0",
                    "inset-inline-start": "auto",
                  }}
                >
                  <div class="ctx-label">{t("list.templatesLabel")}</div>
                  <button
                    type="button"
                    class="ctx-item"
                    onClick={() => {
                      setTplMenuOpen(false);
                      void s.createFromTemplate("blank");
                    }}
                  >
                    <SfIcon name="note" size={13} />
                    <span>{t("list.tplBlank")}</span>
                  </button>
                  <button
                    type="button"
                    class="ctx-item"
                    onClick={() => {
                      setTplMenuOpen(false);
                      void s.createFromTemplate("bank");
                    }}
                  >
                    <SfIcon name="bank" size={13} />
                    <span>{t("list.tplBank")}</span>
                  </button>
                  <button
                    type="button"
                    class="ctx-item"
                    onClick={() => {
                      setTplMenuOpen(false);
                      void s.createFromTemplate("login");
                    }}
                  >
                    <SfIcon name="lock" size={13} />
                    <span>{t("list.tplLogin")}</span>
                  </button>
                  <button
                    type="button"
                    class="ctx-item"
                    onClick={() => {
                      setTplMenuOpen(false);
                      void s.createFromTemplate("todo");
                    }}
                  >
                    <SfIcon name="check" size={13} />
                    <span>{t("list.tplTodo")}</span>
                  </button>

                  <Show when={s.customTemplates().length > 0}>
                    <div class="ctx-sep" />
                    <div class="ctx-label">{t("list.customTemplates")}</div>
                    <For each={s.customTemplates()}>
                      {(tpl) => (
                        <div style={{ display: "flex", "align-items": "center", gap: "2px" }}>
                          <button
                            type="button"
                            class="ctx-item"
                            style={{ flex: "1" }}
                            onClick={() => {
                              setTplMenuOpen(false);
                              void s.createFromTemplate(tpl.id);
                            }}
                          >
                            <SfIcon name="file" size={13} />
                            <span>{tpl.name}</span>
                          </button>
                          <button
                            type="button"
                            class="btn-icon"
                            title={t("list.deleteTpl")}
                            aria-label={t("list.deleteTplAria", { name: tpl.name })}
                            onClick={() => void s.removeCustomTemplate(tpl.id)}
                          >
                            <SfIcon name="closeX" size={12} />
                          </button>
                        </div>
                      )}
                    </For>
                  </Show>
                </div>
              </Show>
            </div>
          </div>
        </div>
      </div>

      <div class="pane-scroll">
        <Show
          when={s.filteredNotes().length > 0}
          fallback={
            <Show when={!hasUnifiedExtras()}>
              <div class="empty-state">
                <SfIcon name="note" size={26} />
                <div style={{ "font-size": "13px", "font-weight": "600" }}>
                  {t("list.emptyTitle")}
                </div>
                <div style={{ "font-size": "12px", color: "var(--text-muted)" }}>
                  {t("list.emptyDesc")}
                </div>
              </div>
            </Show>
          }
        >
          <div class="note-list">
            <For each={s.filteredNotes()}>
              {(n) => {
                const locked = () => s.isNoteLocked(n);
                const cat = () => s.categories().find((c) => c.id === n.categoryId);
                const selected = () => s.activeNote()?.id === n.id;
                const previewLine = () => {
                  if (locked()) return t("common.lockedContent");
                  return (
                    n.blocks
                      .map((b) => b.value.trim())
                      .find((v) => v.length > 0)
                      ?.replace(/\s+/g, " ") ?? t("common.emptyNote")
                  );
                };
                return (
                  <button
                    type="button"
                    class={`note-row note-card ${selected() ? "active" : ""}`}
                    data-folder-tone={cat()?.tone ?? "blue"}
                    draggable={true}
                    onDragStart={(ev) => {
                      ev.dataTransfer?.setData("text/panom-note", n.id);
                    }}
                    onClick={() => s.selectNote(n.id)}
                    onContextMenu={(ev) => {
                      ev.preventDefault();
                      if (
                        !(s.studioMode() === "edit" && s.isDirty() && s.activeNote()?.id !== n.id)
                      ) {
                        s.selectNote(n.id);
                      }
                      setNoteMenu({
                        x: Math.max(8, Math.min(window.innerWidth - 224, ev.clientX)),
                        y: Math.max(8, Math.min(window.innerHeight - 280, ev.clientY)),
                        note: n,
                      });
                    }}
                  >
                    <div class="note-row-top">
                      <span class="note-row-title">{n.title || t("common.untitledNote")}</span>
                      <span class="note-row-meta">
                        <Show when={s.activeCatId() === "all" && cat()}>
                          {(fc) => (
                            <span class="folder-color-pill" data-folder-tone={fc().tone}>
                              <span class="folder-color-dot" />
                              <span>{fc().name}</span>
                            </span>
                          )}
                        </Show>
                        <Show when={n.isPinned}>
                          <SfIcon name="pinTop" size={11} />
                        </Show>
                        <Show when={n.isLocked || locked()}>
                          <SfIcon name="lock" size={11} />
                        </Show>
                        <span>{n.updatedAt}</span>
                      </span>
                    </div>
                    <div class="note-row-preview">{previewLine()}</div>
                  </button>
                );
              }}
            </For>
          </div>
        </Show>
        <Show when={hasUnifiedExtras()}>
          <div class="unified-archive-results" data-testid="unified-archive-results">
            <div class="sidebar-section-head">
              <span>{t("notes.unifiedSearchHits", { count: unifiedHits() ?? 0 })}</span>
            </div>
            <For each={(unifiedRes()?.clips ?? []).slice(0, 4)}>
              {(clipHit) => (
                <button
                  type="button"
                  class="note-row note-card"
                  onClick={() => s.setSection("clipboard")}
                >
                  <div class="note-row-top">
                    <span class="note-row-title">{t("popup.clipBadge")}</span>
                    <span class="note-row-meta">{clipHit.sourceApp || "Windows"}</span>
                  </div>
                  <div class="note-row-preview">{clipHit.preview}</div>
                </button>
              )}
            </For>
            <For each={(unifiedRes()?.totp ?? []).slice(0, 3)}>
              {(totpHit) => (
                <button
                  type="button"
                  class="note-row note-card"
                  onClick={() => s.setSection("totp")}
                >
                  <div class="note-row-top">
                    <span class="note-row-title">{totpHit.issuer}</span>
                    <span class="note-row-meta">{t("popup.totpBadge")}</span>
                  </div>
                  <div class="note-row-preview">{totpHit.accountName}</div>
                </button>
              )}
            </For>
          </div>
        </Show>
      </div>

      <Show when={noteMenu()}>
        {(nm) => {
          const note = nm().note;
          return (
            <div class="ctx-menu" style={{ left: `${nm().x}px`, top: `${nm().y}px` }}>
              <button
                type="button"
                class="ctx-item"
                onClick={() => {
                  setNoteMenu(null);
                  s.enterEditMode(note);
                }}
              >
                <SfIcon name="edit" size={13} />
                <span>{t("common.edit")}</span>
              </button>
              <button
                type="button"
                class="ctx-item"
                onClick={() => {
                  setNoteMenu(null);
                  s.copyEntireNote(note);
                }}
              >
                <SfIcon name="copy" size={13} />
                <span>{t("list.copyAll")}</span>
              </button>
              <button
                type="button"
                class="ctx-item"
                onClick={() => {
                  setNoteMenu(null);
                  void s.duplicateNote(note);
                }}
              >
                <SfIcon name="plus" size={13} />
                <span>{t("list.duplicateNote")}</span>
              </button>
              <button
                type="button"
                class="ctx-item"
                onClick={() => {
                  setNoteMenu(null);
                  void s.toggleNotePin(note.id);
                }}
              >
                <SfIcon name="pinTop" size={13} />
                <span>{note.isPinned ? t("common.unpin") : t("common.pin")}</span>
              </button>
              <button
                type="button"
                class="ctx-item"
                onClick={() => {
                  setNoteMenu(null);
                  void s.toggleNoteLock(note.id);
                }}
              >
                <SfIcon name={note.isLocked ? "unlock" : "lock"} size={13} />
                <span>{note.isLocked ? t("ws.removeLock") : t("ws.encryptNote")}</span>
              </button>
              <Show when={s.categories().length > 1}>
                <div class="ctx-sep" />
                <div class="ctx-label">{t("list.changeFolder")}</div>
                <For each={s.categories().filter((c) => c.id !== note.categoryId)}>
                  {(cat) => (
                    <button
                      type="button"
                      class="ctx-item"
                      onClick={() => {
                        setNoteMenu(null);
                        void s.moveNoteToFolder(note.id, cat.id);
                      }}
                    >
                      <span class={`tone-dot ${cat.tone}`} />
                      <span>{cat.name}</span>
                    </button>
                  )}
                </For>
              </Show>
              <div class="ctx-sep" />
              <button
                type="button"
                class="ctx-item danger"
                onClick={() => {
                  setNoteMenu(null);
                  void s.trashSingleNote(note.id);
                }}
              >
                <SfIcon name="trash" size={13} />
                <span>{t("common.delete")}</span>
              </button>
            </div>
          );
        }}
      </Show>
    </section>
  );
}
