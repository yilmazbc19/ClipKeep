import { createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { SfIcon } from "../components/icons/Icons";
import { type TranslationKey, t } from "../lib/i18n";
import { openWindow } from "../lib/ipc";
import { flattenFolderTree, getFolderDescendantIds } from "../lib/smartTextHelpers";
import { COLOR_PALETTES, type ColorPaletteId } from "../lib/theme";
import { useStudio } from "./StudioContext";
import type { UiCategory } from "./types";

const MAX_IMPORT_FILE_BYTES = 512 * 1024;
const MAX_IMPORT_FILES_PER_DROP = 5;
const TEXT_IMPORT_EXT_RE =
  /\.(txt|md|json|log|csv|ya?ml|xml|sql|ini|env|tsx?|jsx?|rs|py|html|css)$/i;
const TEXT_IMPORT_ACCEPT =
  ".txt,.md,.json,.log,.csv,.yaml,.yml,.xml,.sql,.ini,.env,.ts,.tsx,.js,.jsx,.rs,.py,.html,.css";

export function Sidebar() {
  const s = useStudio();
  const [dropCatId, setDropCatId] = createSignal<string | null>(null);
  const [dropCatPos, setDropCatPos] = createSignal<"before" | "after" | null>(null);
  const [draggingFolderId, setDraggingFolderId] = createSignal<string | null>(null);
  const [dropAllNotes, setDropAllNotes] = createSignal(false);
  let fileInputEl: HTMLInputElement | undefined;
  const [catMenu, setCatMenu] = createSignal<{
    x: number;
    y: number;
    cat: UiCategory;
  } | null>(null);

  const [pendingDeleteCat, setPendingDeleteCat] = createSignal<{
    cat: UiCategory;
    count: number;
  } | null>(null);
  const [targetMoveCatId, setTargetMoveCatId] = createSignal<string>("");
  let deleteDialogEl: HTMLDialogElement | undefined;

  const countForCat = (catId: string) => {
    if (catId === "all") return s.notes().length;
    const scope = getFolderDescendantIds(s.categories(), catId);
    return s.notes().filter((n) => scope.has(n.categoryId)).length;
  };

  const openDeleteCategoryDialog = (cat: UiCategory) => {
    const count = countForCat(cat.id);
    const others = s.categories().filter((c) => c.id !== cat.id);
    const preferred =
      others.find((c) => c.id.toLowerCase().includes("genel"))?.id ?? others[0]?.id ?? "";
    setTargetMoveCatId(preferred);
    setPendingDeleteCat({ cat, count });
    if (deleteDialogEl) {
      if (typeof deleteDialogEl.showModal === "function") {
        deleteDialogEl.showModal();
      } else {
        deleteDialogEl.setAttribute("open", "");
      }
    }
  };

  const closeDeleteDialog = () => {
    if (deleteDialogEl) {
      if (typeof deleteDialogEl.close === "function") {
        deleteDialogEl.close();
      } else {
        deleteDialogEl.removeAttribute("open");
      }
    }
    setPendingDeleteCat(null);
  };

  onMount(() => {
    const onPointerDown = (e: PointerEvent) => {
      const target = e.target as HTMLElement | null;
      if (catMenu() && !target?.closest(".ctx-menu")) {
        setCatMenu(null);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") setCatMenu(null);
    };
    document.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKeyDown);
    onCleanup(() => {
      document.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown);
    });
  });

  const resolveDefaultDropCat = (): UiCategory | undefined => {
    const active = s.activeCatId();
    if (active !== "all") {
      const hit = s.categories().find((c) => c.id === active);
      if (hit) return hit;
    }
    return s.categories().find((c) => !c.locked) ?? s.categories()[0];
  };

  const importFilesToCategory = async (
    targetCat: UiCategory | undefined,
    files: FileList | File[],
  ) => {
    const allFiles = Array.from(files);
    const warnings: string[] = [];
    if (allFiles.length > MAX_IMPORT_FILES_PER_DROP) {
      warnings.push(t("sidebar.dropTooManyFiles", { max: MAX_IMPORT_FILES_PER_DROP }));
    }
    const batch = allFiles.slice(0, MAX_IMPORT_FILES_PER_DROP);
    let lastCreatedId: string | null = null;
    for (const file of batch) {
      const hasExt = /\.[a-z0-9]+$/i.test(file.name);
      const supported =
        TEXT_IMPORT_EXT_RE.test(file.name) || (!hasExt && file.type.startsWith("text/"));
      if (!supported) {
        warnings.push(t("sidebar.unsupportedDropFile", { file: file.name }));
        continue;
      }
      if (file.size > MAX_IMPORT_FILE_BYTES) {
        warnings.push(t("sidebar.dropFileTooLarge", { file: file.name }));
        continue;
      }
      if (typeof file.slice === "function") {
        const headBuf = await file
          .slice(0, 4096)
          .arrayBuffer()
          .catch(() => new ArrayBuffer(0));
        if (new Uint8Array(headBuf).includes(0)) {
          warnings.push(t("sidebar.unsupportedDropFile", { file: file.name }));
          continue;
        }
      }
      const txt = await file.text().catch(() => "");
      if (!txt.trim()) {
        warnings.push(t("sidebar.dropEmptyFile", { file: file.name }));
        continue;
      }
      const created = await s.createNoteRecord(
        {
          categoryId: targetCat?.id,
          title: file.name.replace(/\.[^.]+$/, ""),
          blocks: [
            {
              id: `drop-${Date.now()}-${Math.floor(Math.random() * 1000)}`,
              label: file.name,
              value: txt,
              type: "text",
              locked: false,
            },
          ],
        },
        { skipEditFocus: true },
      );
      if (created) {
        lastCreatedId = created.id;
      }
      s.toast(
        t("sidebar.fileAddedToast", {
          file: file.name,
          cat: targetCat?.name ?? t("sidebar.allNotes"),
        }),
      );
    }
    for (const w of warnings) {
      s.toast(w);
    }
    if (lastCreatedId && !(s.studioMode() === "edit" && s.isDirty())) {
      s.setSection("notes");
      s.selectNote(lastCreatedId);
    }
  };

  const handleDropOnCategory = async (
    cat: UiCategory | undefined,
    ev: DragEvent,
    isAllNotesRow = false,
    pos?: "before" | "after" | null,
  ) => {
    ev.preventDefault();
    setDropCatId(null);
    setDropCatPos(null);
    setDropAllNotes(false);
    const draggedFolderId =
      draggingFolderId() || ev.dataTransfer?.getData("text/panom-folder") || "";
    setDraggingFolderId(null);
    if (draggedFolderId) {
      if (cat && !isAllNotesRow && draggedFolderId !== cat.id) {
        const ids = s.categories().map((x) => x.id);
        const fromIdx = ids.indexOf(draggedFolderId);
        if (fromIdx >= 0) {
          ids.splice(fromIdx, 1);
          const nextTo = ids.indexOf(cat.id);
          if (nextTo >= 0) {
            const insertAt = pos === "after" ? nextTo + 1 : nextTo;
            ids.splice(insertAt, 0, draggedFolderId);
            void s.reorderCategories(ids);
          }
        }
      }
      return;
    }
    const draggedNoteId = ev.dataTransfer?.getData("text/panom-note");
    if (draggedNoteId) {
      if (cat && !isAllNotesRow) {
        await s.moveNoteToFolder(draggedNoteId, cat.id);
      }
      return;
    }
    const files = ev.dataTransfer?.files;
    if (files && files.length > 0) {
      await importFilesToCategory(cat, files);
      return;
    }
    const plain = ev.dataTransfer?.getData("text/plain")?.trim();
    if (plain) {
      const resolved = cat ?? resolveDefaultDropCat();
      const firstLine = plain.split(/\r?\n/)[0]?.slice(0, 48) || t("sidebar.droppedTextTitle");
      await s.createNoteRecord({
        categoryId: resolved?.id,
        title: firstLine,
        blocks: [
          {
            id: `drop-${Date.now()}`,
            label: t("sidebar.contentBlockLabel"),
            value: plain,
            type: "text",
            locked: false,
          },
        ],
      });
      s.toast(t("sidebar.textAddedToast", { cat: resolved?.name ?? t("sidebar.allNotes") }));
    }
  };

  const openCatCtx = (ev: MouseEvent, cat: UiCategory) => {
    ev.preventDefault();
    ev.stopPropagation();
    setCatMenu({
      x: Math.max(8, Math.min(window.innerWidth - 224, ev.clientX)),
      y: Math.max(8, Math.min(window.innerHeight - 170, ev.clientY)),
      cat,
    });
  };

  return (
    <aside class="sidebar-pane" aria-label={t("sidebar.aria")}>
      <div class="sidebar-brand">
        <div class="brand-mark">
          <span class="brand-dot">P</span>
          <span>{t("app.name")}</span>
        </div>
        <button
          type="button"
          class="btn ghost brand-mini-btn"
          title={t("sidebar.openMiniPano")}
          onClick={() => s.openMiniPopup()}
        >
          {t("sidebar.miniPano")}
        </button>
      </div>

      <div class="pane-scroll">
        <div class="sidebar-section-head">
          <span>{t("sidebar.categories")}</span>
          <div style={{ display: "flex", gap: "2px", "align-items": "center" }}>
            <input
              ref={fileInputEl}
              type="file"
              multiple
              accept={TEXT_IMPORT_ACCEPT}
              style={{ display: "none" }}
              onChange={(e) => {
                const picked = e.currentTarget.files;
                if (picked && picked.length > 0) {
                  void importFilesToCategory(resolveDefaultDropCat(), picked);
                }
                e.currentTarget.value = "";
              }}
            />
            <button
              type="button"
              class="btn-icon"
              title={t("sidebar.importFileBtn")}
              aria-label={t("sidebar.importFileBtn")}
              onClick={() => fileInputEl?.click()}
            >
              <SfIcon name="file" size={13} />
            </button>
            <button
              type="button"
              class="btn-icon"
              title={t("sidebar.addCategory")}
              aria-label={t("sidebar.addCategory")}
              onClick={() =>
                s.setCategoryModal({ id: null, name: "", tone: "blue", locked: false })
              }
            >
              <SfIcon name="plus" size={14} />
            </button>
          </div>
        </div>

        <nav aria-label={t("sidebar.categories")}>
          <ul class="sidebar-nav">
            <li
              class={`nav-row ${s.section() === "notes" && s.activeCatId() === "all" ? "active" : ""} ${dropAllNotes() ? "drop-target" : ""}`}
            >
              <button
                type="button"
                class="nav-row-btn"
                onClick={() => s.setActiveCatId("all")}
                onDragOver={(ev) => {
                  ev.preventDefault();
                  setDropAllNotes(true);
                }}
                onDragLeave={() => setDropAllNotes(false)}
                onDrop={(ev) => void handleDropOnCategory(resolveDefaultDropCat(), ev, true)}
              >
                <SfIcon name="folder" size={14} />
                <span class="nav-row-label">{t("sidebar.allNotes")}</span>
                <span class="nav-row-count">{countForCat("all")}</span>
              </button>
            </li>

            <For each={flattenFolderTree(s.categories())}>
              {({ folder: c, depth }) => (
                <li
                  draggable={true}
                  onDragStart={(ev) => {
                    setDraggingFolderId(c.id);
                    ev.dataTransfer?.setData("text/panom-folder", c.id);
                    if (ev.dataTransfer) ev.dataTransfer.effectAllowed = "move";
                  }}
                  onDragEnd={() => {
                    setDraggingFolderId(null);
                    setDropCatId(null);
                    setDropCatPos(null);
                  }}
                  onDragOver={(ev) => {
                    ev.preventDefault();
                    setDropCatId(c.id);
                    const isFolderDrag =
                      Boolean(draggingFolderId()) ||
                      Boolean(ev.dataTransfer?.types?.includes("text/panom-folder"));
                    if (isFolderDrag) {
                      const rect = ev.currentTarget.getBoundingClientRect();
                      setDropCatPos(ev.clientY < rect.top + rect.height / 2 ? "before" : "after");
                    } else {
                      setDropCatPos(null);
                    }
                  }}
                  onDragLeave={(ev) => {
                    const related = ev.relatedTarget as Node | null;
                    if (!related || !ev.currentTarget.contains(related)) {
                      if (dropCatId() === c.id) {
                        setDropCatId(null);
                        setDropCatPos(null);
                      }
                    }
                  }}
                  onDrop={(ev) => void handleDropOnCategory(c, ev, false, dropCatPos())}
                  class={`nav-row ${s.section() === "notes" && s.activeCatId() === c.id ? "active" : ""} ${dropCatId() === c.id && !dropCatPos() ? "drop-target" : ""} ${dropCatId() === c.id && dropCatPos() === "before" ? "drop-before" : ""} ${dropCatId() === c.id && dropCatPos() === "after" ? "drop-after" : ""}`}
                  style={depth > 0 ? { "padding-left": `${depth * 14}px` } : undefined}
                >
                  <button
                    type="button"
                    class="nav-row-btn"
                    onClick={() => s.setActiveCatId(c.id)}
                    onContextMenu={(ev) => openCatCtx(ev, c)}
                  >
                    <Show when={depth > 0}>
                      <span style={{ opacity: "0.55", "font-size": "11px" }}>↳</span>
                    </Show>
                    <span class={`tone-dot ${c.tone}`} />
                    <span class="nav-row-label">{c.name}</span>
                    <Show when={c.locked}>
                      <SfIcon name="lock" size={12} />
                    </Show>
                    <span class="nav-row-count">{countForCat(c.id)}</span>
                  </button>
                  <button
                    type="button"
                    class="btn-icon nav-row-more"
                    title={t("sidebar.categoryActions")}
                    aria-label={t("sidebar.categoryMenuAria", { name: c.name })}
                    onClick={(ev) => openCatCtx(ev, c)}
                  >
                    <SfIcon name="more" size={13} />
                  </button>
                </li>
              )}
            </For>
          </ul>
        </nav>
      </div>

      <div class="sidebar-footer">
        <div
          data-testid="sidebar-stats-summary"
          style={{
            padding: "5px 8px",
            "margin-bottom": "4px",
            "border-radius": "8px",
            background: "var(--bg-subtle)",
            "font-size": "10.5px",
            "font-weight": "600",
            color: "var(--text-secondary)",
            "text-align": "center",
          }}
        >
          {(() => {
            const clipPastes = s.clips().reduce((acc, c) => acc + (c.useCount ?? 0), 0);
            const total = clipPastes + s.notes().length;
            const mins = Math.max(1, Math.round((total * 6) / 60));
            return t("sidebar.statsSummary", { count: String(total), mins: String(mins) });
          })()}
        </div>

        <div class={`nav-row ${s.section() === "clipboard" ? "active" : ""}`}>
          <button type="button" class="nav-row-btn" onClick={() => s.setSection("clipboard")}>
            <SfIcon name="clipboard" size={14} />
            <span class="nav-row-label">{t("sidebar.recentClips")}</span>
            <span class="nav-row-count">{s.clips().length}</span>
          </button>
        </div>

        <div class={`nav-row ${s.section() === "totp" ? "active" : ""}`}>
          <button type="button" class="nav-row-btn" onClick={() => s.setSection("totp")}>
            <SfIcon name="key" size={14} />
            <span class="nav-row-label">{t("sidebar.totp")}</span>
            <Show when={s.vaultConfigured() && !s.vaultUnlocked()}>
              <SfIcon name="lock" size={11} />
            </Show>
          </button>
        </div>

        <div class={`nav-row ${s.section() === "trash" ? "active" : ""}`}>
          <button type="button" class="nav-row-btn" onClick={() => s.setSection("trash")}>
            <SfIcon name="trash" size={14} />
            <span class="nav-row-label">{t("sidebar.trash")}</span>
            <Show when={s.trash().length > 0}>
              <span class="nav-row-count">{s.trash().length}</span>
            </Show>
          </button>
        </div>

        <Show when={s.queueActive()}>
          <button
            type="button"
            class="btn sm primary sidebar-queue-btn"
            onClick={() => void openWindow("queue_hud")}
          >
            <SfIcon name="bolt" size={13} />
            <span>{t("sidebar.queueHudQuick")}</span>
          </button>
        </Show>

        <Show when={s.profiles().length > 0}>
          <div class="sidebar-profile-row">
            <label class="sidebar-profile-label" for="sidebar-profile-select">
              {t("sidebar.profileLabel")}
            </label>
            <select
              id="sidebar-profile-select"
              class="sidebar-profile-select"
              aria-label={t("sidebar.profileLabel")}
              value={s.activeProfileId()}
              onChange={(e) => void s.switchActiveProfile(e.currentTarget.value)}
            >
              <option value="all">{t("sidebar.profileAll")}</option>
              <For each={s.profiles()}>{(p) => <option value={p.id}>{p.name}</option>}</For>
            </select>
          </div>
        </Show>

        <div class="sidebar-profile-row">
          <label class="sidebar-profile-label" for="sidebar-palette-select">
            {t("settings.themeLabel")}
          </label>
          <select
            id="sidebar-palette-select"
            class="sidebar-profile-select"
            aria-label={t("sidebar.paletteAria")}
            title={t("sidebar.paletteAria")}
            data-testid="sidebar-palette-select"
            value={s.appearance().colorPalette ?? "sapphire"}
            onChange={(e) => s.setColorPalette(e.currentTarget.value as ColorPaletteId)}
          >
            <For each={COLOR_PALETTES}>
              {(pal) => (
                <option value={pal}>{t(`settings.palette_${pal}` as TranslationKey)}</option>
              )}
            </For>
          </select>
        </div>

        <div class="sidebar-util-bar">
          <button
            type="button"
            class="btn sm ghost"
            onClick={() => s.toggleTheme()}
            title={t("sidebar.themeToggle")}
          >
            <SfIcon name="sunMoon" size={13} />
            <span>{s.theme() === "dark" ? t("sidebar.themeLight") : t("sidebar.themeDark")}</span>
          </button>
          <button
            type="button"
            class="btn sm"
            aria-label={t("sidebar.settings")}
            onClick={() => s.setSettingsOpen(true)}
          >
            <SfIcon name="settings" size={13} />
            <span>{t("sidebar.settings")}</span>
          </button>
        </div>
      </div>

      <Show when={catMenu()}>
        {(cm) => {
          const cat = cm().cat;
          return (
            <div class="ctx-menu" style={{ left: `${cm().x}px`, top: `${cm().y}px` }}>
              <button
                type="button"
                class="ctx-item"
                data-testid="sidebar-ctx-add-subcat"
                onClick={() => {
                  setCatMenu(null);
                  s.setCategoryModal({
                    id: null,
                    name: "",
                    tone: cat.tone,
                    locked: cat.locked,
                    parentId: cat.id,
                  });
                }}
              >
                <SfIcon name="plus" size={13} />
                <span>{t("sidebar.addSubcategory")}</span>
              </button>
              <button
                type="button"
                class="ctx-item"
                onClick={() => {
                  setCatMenu(null);
                  s.setCategoryModal({
                    id: cat.id,
                    name: cat.name,
                    tone: cat.tone,
                    locked: cat.locked,
                  });
                }}
              >
                <SfIcon name="edit" size={13} />
                <span>{t("sidebar.editCat")}</span>
              </button>
              <button
                type="button"
                class="ctx-item"
                onClick={() => {
                  setCatMenu(null);
                  void s.toggleCategoryLock(cat);
                }}
              >
                <SfIcon name={cat.locked ? "unlock" : "lock"} size={13} />
                <span>{cat.locked ? t("sidebar.unlockCat") : t("sidebar.lockCat")}</span>
              </button>
              <div class="ctx-sep" />
              <button
                type="button"
                class="ctx-item danger"
                onClick={() => {
                  setCatMenu(null);
                  openDeleteCategoryDialog(cat);
                }}
              >
                <SfIcon name="trash" size={13} />
                <span>{t("sidebar.deleteCat")}</span>
              </button>
            </div>
          );
        }}
      </Show>

      <dialog
        ref={deleteDialogEl}
        class="confirm-dialog"
        aria-labelledby="delete-folder-dialog-title"
        onClose={() => setPendingDeleteCat(null)}
      >
        <Show when={pendingDeleteCat()}>
          {(info) => {
            const targetOptions = () => s.categories().filter((c) => c.id !== info().cat.id);
            return (
              <div class="confirm-dialog-body">
                <h3 id="delete-folder-dialog-title" class="confirm-dialog-title">
                  {t("ctx.deleteFolderTitle", { name: info().cat.name })}
                </h3>
                <p class="confirm-dialog-desc">
                  {info().count > 0
                    ? t("ctx.deleteFolderNonEmptyDesc", { count: info().count })
                    : t("ctx.deleteFolderEmptyDesc")}
                </p>
                <Show when={info().count > 0 && targetOptions().length > 0}>
                  <div class="confirm-dialog-field">
                    <label for="delete-folder-target-select">
                      {t("ctx.deleteFolderTargetLabel")}
                    </label>
                    <select
                      id="delete-folder-target-select"
                      class="input sm"
                      value={targetMoveCatId()}
                      onChange={(e) => setTargetMoveCatId(e.currentTarget.value)}
                    >
                      <For each={targetOptions()}>
                        {(opt) => <option value={opt.id}>{opt.name}</option>}
                      </For>
                    </select>
                  </div>
                </Show>
                <div class="confirm-dialog-actions">
                  <button type="button" class="btn sm ghost" onClick={closeDeleteDialog}>
                    {t("common.cancel")}
                  </button>
                  <Show
                    when={info().count > 0}
                    fallback={
                      <button
                        type="button"
                        class="btn sm danger"
                        onClick={async () => {
                          const target = info().cat;
                          closeDeleteDialog();
                          await s.deleteCategory(target);
                        }}
                      >
                        {t("sidebar.deleteCat")}
                      </button>
                    }
                  >
                    <button
                      type="button"
                      class="btn sm danger"
                      onClick={async () => {
                        const target = info().cat;
                        closeDeleteDialog();
                        await s.deleteCategory(target, { sendToTrash: true });
                      }}
                    >
                      {t("ctx.deleteFolderTrashBtn")}
                    </button>
                    <Show when={targetOptions().length > 0}>
                      <button
                        type="button"
                        class="btn sm primary"
                        onClick={async () => {
                          const target = info().cat;
                          const moveId = targetMoveCatId();
                          closeDeleteDialog();
                          await s.deleteCategory(target, {
                            reassignToFolderId: moveId || null,
                            sendToTrash: false,
                          });
                        }}
                      >
                        {t("ctx.deleteFolderMoveBtn")}
                      </button>
                    </Show>
                  </Show>
                </div>
              </div>
            );
          }}
        </Show>
      </dialog>
    </aside>
  );
}
