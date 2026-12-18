import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { createEffect, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import { SfIcon } from "../components/icons/Icons";
import { QrModal } from "../components/QrModal";
import { t } from "../lib/i18n";
import {
  formatIpcError,
  isTauriRuntime,
  queueRunSmartFormFill,
  type TotpLiveRecord,
  totpListLive,
} from "../lib/ipc";
import { resolveDynamicVars, resolveTemplateVars, stripUtm } from "../lib/panomEngines";
import { autoSaveNotesEnabled } from "../lib/uxPrefs";
import { useStudio } from "./StudioContext";
import { highlightMatchesHtml, PRIORITY_TAGS, type UiBlock } from "./types";

function syncFieldValue(el: HTMLInputElement | HTMLTextAreaElement, nextVal: string) {
  if (el.value !== nextVal) {
    el.value = nextVal;
  }
}

export function NoteWorkspace() {
  const s = useStudio();
  const [moreOpen, setMoreOpen] = createSignal(false);
  const [findIdx, setFindIdx] = createSignal(0);
  const [dragBlockIdx, setDragBlockIdx] = createSignal<number | null>(null);
  const [domainsInput, setDomainsInput] = createSignal("");
  const [snippetInput, setSnippetInput] = createSignal("");
  const [initialSnippetVal, setInitialSnippetVal] = createSignal("");
  const [matchedSnippetId, setMatchedSnippetId] = createSignal<string | null>(null);
  const [promptChipBlockId, setPromptChipBlockId] = createSignal<string | null>(null);
  const [promptChipField, setPromptChipField] = createSignal("");
  const [totpAccounts, setTotpAccounts] = createSignal<TotpLiveRecord[]>([]);
  const [totpChipOpenForBlock, setTotpChipOpenForBlock] = createSignal<string | null>(null);
  const [revealedBlockIds, setRevealedBlockIds] = createSignal<Record<string, boolean>>({});
  const [noteQrPayload, setNoteQrPayload] = createSignal<{ title: string; payload: string } | null>(
    null,
  );
  const [blockStore, setBlockStore] = createStore<{ blocks: UiBlock[] }>({ blocks: [] });
  const [autoSaveState, setAutoSaveState] = createSignal<"idle" | "saving" | "saved">("idle");
  const textareaRefs = new Map<string, HTMLTextAreaElement>();
  let lastDomainSeedKey = "";
  let autoSaveTimer: ReturnType<typeof setTimeout> | undefined;

  createEffect(() => {
    const editing = s.studioMode() === "edit";
    const dirty = s.isDirty();
    const noteId = s.activeNote()?.id;
    const enabled = autoSaveNotesEnabled();
    if (autoSaveTimer) {
      clearTimeout(autoSaveTimer);
      autoSaveTimer = undefined;
    }
    if (!enabled || !editing || !dirty || !noteId) {
      return;
    }
    autoSaveTimer = setTimeout(() => {
      autoSaveTimer = undefined;
      if (s.studioMode() === "edit" && s.isDirty() && s.activeNote()?.id === noteId) {
        setAutoSaveState("saving");
        void s
          .saveEditedNote()
          .then(() => {
            setAutoSaveState("saved");
            setTimeout(() => setAutoSaveState("idle"), 2000);
          })
          .catch(() => setAutoSaveState("idle"));
      }
    }, 1500);
  });

  onCleanup(() => {
    if (autoSaveTimer) clearTimeout(autoSaveTimer);
  });

  createEffect(() => {
    const n = s.activeNote();
    setBlockStore("blocks", reconcile(n ? n.blocks : [], { key: "id" }));
  });

  createEffect(() => {
    void s.selectedNoteId();
    setRevealedBlockIds({});
  });

  createEffect(() => {
    if (!s.vaultUnlocked()) {
      setRevealedBlockIds({});
    }
  });

  createEffect(() => {
    if (s.studioMode() === "edit") {
      setRevealedBlockIds({});
    }
  });

  createEffect(() => {
    const n = s.activeNote();
    const ed = s.studioMode() === "edit";
    const key = n && ed ? `${n.id}:edit` : "";
    if (key !== lastDomainSeedKey) {
      lastDomainSeedKey = key;
      setPromptChipBlockId(null);
      setPromptChipField("");
      setTotpChipOpenForBlock(null);
      if (n && ed) {
        void totpListLive()
          .then((list) => setTotpAccounts(list.filter((x) => !x.isLocked)))
          .catch(() => {});
        setDomainsInput(n.domains.join(", "));
        const joined = n.blocks
          .map((b) => b.value)
          .join("\n")
          .trim();
        const existing = joined
          ? s.snippets().find((sn) => sn.expansion.trim() === joined)
          : undefined;
        setMatchedSnippetId(existing?.id ?? null);
        setSnippetInput(existing?.trigger ?? "");
        setInitialSnippetVal(existing?.trigger ?? "");
      }
    }
  });

  const normalizedSnippetTrigger = () => {
    const raw = snippetInput().trim();
    if (!raw) return "";
    return raw.startsWith(";") ? raw : `;${raw}`;
  };

  const snippetConflict = () => {
    const norm = normalizedSnippetTrigger();
    if (!norm) return null;
    return (
      s
        .snippets()
        .find(
          (x) => x.trigger.toLowerCase() === norm.toLowerCase() && x.id !== matchedSnippetId(),
        ) ?? null
    );
  };

  const snippetSyntaxInvalid = () => {
    const raw = snippetInput().trim();
    if (!raw) return false;
    const norm = normalizedSnippetTrigger();
    return norm.length < 2 || norm.length > 24 || /\s/.test(norm);
  };

  const applySnippetForCurrentNote = async (quietIfUnchanged = false) => {
    const n = s.activeNote();
    if (!n) return;
    const raw = snippetInput().trim();
    if (raw && snippetSyntaxInvalid()) {
      if (!quietIfUnchanged) s.toast(t("ws.snippetInvalidHint"));
      return;
    }
    const expansion = n.blocks.map((b) => b.value).join("\n");
    const cat = s.catById(n.categoryId);
    const hasSecret = Boolean(
      n.isLocked || cat?.locked || n.blocks.some((b) => b.locked || b.type === "secret"),
    );
    const currentMatched = matchedSnippetId()
      ? s.snippets().find((x) => x.id === matchedSnippetId())
      : undefined;
    const bodyChanged =
      currentMatched !== undefined &&
      (currentMatched.expansion !== expansion || currentMatched.isLocked !== hasSecret);
    if (quietIfUnchanged && raw === initialSnippetVal().trim() && !bodyChanged) return;
    try {
      if (!raw) {
        const prevId = matchedSnippetId();
        if (prevId) {
          await s.deleteNoteSnippet(prevId);
          setMatchedSnippetId(null);
          setInitialSnippetVal("");
        }
        return;
      }
      const id = await s.upsertNoteSnippet(raw, expansion, {
        existingId: matchedSnippetId(),
        isSecret: hasSecret,
      });
      if (id) {
        setMatchedSnippetId(id);
        setInitialSnippetVal(raw);
      }
    } catch (e) {
      s.toast(formatIpcError(e));
    }
  };

  const insertTemplateTag = (noteId: string, blockId: string, tag: string) => {
    const el = textareaRefs.get(blockId);
    const n = s.activeNote();
    const blk = n?.blocks.find((b) => b.id === blockId);
    const curVal = el?.value ?? blk?.value ?? "";
    const start = el?.selectionStart ?? curVal.length;
    const end = el?.selectionEnd ?? curVal.length;
    const nextVal = `${curVal.slice(0, start)}${tag}${curVal.slice(end)}`;
    s.updateNote(noteId, (item) => ({
      ...item,
      blocks: item.blocks.map((b) => (b.id === blockId ? { ...b, value: nextVal } : b)),
    }));
    if (el) {
      el.value = nextVal;
      const pos = start + tag.length;
      queueMicrotask(() => {
        el.focus();
        try {
          el.setSelectionRange(pos, pos);
        } catch {
          // ignore range error
        }
      });
    }
  };

  onMount(() => {
    const onPointerDown = (e: PointerEvent) => {
      const t = e.target as HTMLElement | null;
      if (moreOpen() && !t?.closest(".more-wrap")) {
        setMoreOpen(false);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") setMoreOpen(false);
    };
    const onSaveSnippetSync = () => {
      void applySnippetForCurrentNote(true);
    };
    let unlistenVaultLocked: UnlistenFn | undefined;
    if (isTauriRuntime()) {
      void listen("panom://vault-locked", () => setRevealedBlockIds({})).then((fn) => {
        unlistenVaultLocked = fn;
      });
    }
    document.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("panom:save-snippet-sync", onSaveSnippetSync);
    onCleanup(() => {
      document.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("panom:save-snippet-sync", onSaveSnippetSync);
      unlistenVaultLocked?.();
    });
  });

  const stepFindMatch = (delta: number) => {
    const hits = document.querySelectorAll("mark.find-hit");
    if (hits.length === 0) return;
    const next = (findIdx() + delta + hits.length) % hits.length;
    setFindIdx(next);
    for (let i = 0; i < hits.length; i++) {
      hits[i]?.classList.toggle("active", i === next);
    }
    hits[next]?.scrollIntoView({ block: "center", behavior: "smooth" });
  };

  return (
    <main class="workspace-pane" aria-label={t("ws.aria")}>
      <Show
        when={s.activeNote()}
        fallback={
          <div class="empty-state">
            <SfIcon name="note" size={32} />
            <div style={{ "font-size": "15px", "font-weight": "600" }}>{t("ws.noNoteTitle")}</div>
            <div style={{ "font-size": "12.5px", color: "var(--text-muted)" }}>
              {t("ws.noNoteDesc")}
            </div>
            <button type="button" class="btn primary" onClick={() => void s.createNoteRecord()}>
              <SfIcon name="plus" size={14} />
              <span>{t("ws.createNewNote")}</span>
            </button>
          </div>
        }
      >
        {(note) => {
          const locked = () => s.isNoteLocked(note());
          const editing = () => s.studioMode() === "edit";

          return (
            <>
              <header class="workspace-toolbar">
                <div class="toolbar-group">
                  <button
                    type="button"
                    class="btn xs compact-only-btn"
                    onClick={() => s.setCompactPane("list")}
                  >
                    <span>{t("studio.compactListBtn")}</span>
                  </button>
                  <select
                    class="select"
                    aria-label={t("ws.categoryAria")}
                    value={note().categoryId}
                    onChange={(e) => void s.moveNoteToFolder(note().id, e.currentTarget.value)}
                  >
                    <For each={s.categories()}>{(c) => <option value={c.id}>{c.name}</option>}</For>
                  </select>
                  <Show when={note().isPinned}>
                    <span class="badge accent">{t("common.pinned")}</span>
                  </Show>
                  <Show when={editing()}>
                    <span class={`badge ${s.isDirty() ? "warn" : ""}`}>
                      {autoSaveState() === "saving"
                        ? t("ws.autoSavingBadge")
                        : autoSaveState() === "saved"
                          ? t("ws.autoSavedBadge")
                          : s.isDirty()
                            ? t("ws.unsavedBadge")
                            : t("ws.editingBadge")}
                    </span>
                  </Show>
                </div>

                <div class="toolbar-group">
                  <Show
                    when={!editing()}
                    fallback={
                      <>
                        <button type="button" class="btn sm" onClick={() => s.cancelEditedNote()}>
                          {t("common.cancel")}
                        </button>
                        <button
                          type="button"
                          class="btn sm primary"
                          onClick={async () => {
                            await s.saveEditedNote();
                            await applySnippetForCurrentNote(true);
                          }}
                        >
                          <SfIcon name="save" size={13} />
                          <span>{t("common.saveShortcut")}</span>
                        </button>
                      </>
                    }
                  >
                    <button
                      type="button"
                      class="btn sm"
                      onClick={() => void s.runScreenOcrSnip()}
                      title={t("ocr.snipBtn")}
                    >
                      <SfIcon name="ocr" size={13} />
                      <span>{t("ocr.snipBtn")}</span>
                    </button>
                    <button type="button" class="btn sm" onClick={() => s.copyEntireNote(note())}>
                      <SfIcon name="copy" size={13} />
                      <span>{t("common.copy")}</span>
                    </button>
                    <button
                      type="button"
                      class="btn sm primary"
                      onClick={() => s.enterEditMode(note())}
                    >
                      <SfIcon name="edit" size={13} />
                      <span>{t("common.edit")}</span>
                    </button>

                    <div class="more-wrap" style={{ position: "relative" }}>
                      <button
                        type="button"
                        class="btn-icon"
                        aria-label={t("ws.moreActions")}
                        title={t("ws.moreActions")}
                        onClick={() => setMoreOpen((v) => !v)}
                      >
                        <SfIcon name="more" size={15} />
                      </button>

                      <Show when={moreOpen()}>
                        <div
                          class="ctx-menu"
                          style={{
                            position: "absolute",
                            top: "32px",
                            "inset-inline-end": "0",
                            "inset-inline-start": "auto",
                          }}
                        >
                          <button
                            type="button"
                            class="ctx-item"
                            onClick={() => {
                              setMoreOpen(false);
                              s.setFindOpen(true);
                              setTimeout(
                                () => document.getElementById("in-note-find")?.focus(),
                                20,
                              );
                            }}
                          >
                            <SfIcon name="search" size={13} />
                            <span>{t("ws.findInNote")}</span>
                          </button>
                          <button
                            type="button"
                            class="ctx-item"
                            onClick={() => {
                              setMoreOpen(false);
                              void s.openVersionHistory(note());
                            }}
                          >
                            <SfIcon name="history" size={13} />
                            <span>{t("ws.versionHistory")}</span>
                          </button>
                          <button
                            type="button"
                            class="ctx-item"
                            onClick={() => {
                              setMoreOpen(false);
                              void s.startQueueForNote(note());
                            }}
                          >
                            <SfIcon name="bolt" size={13} />
                            <span>{t("ws.addToQueue")}</span>
                          </button>
                          <Show when={!note().isLocked && note().blocks.length >= 2}>
                            <button
                              type="button"
                              class="ctx-item"
                              data-testid="ws-smart-form-btn"
                              onClick={async () => {
                                setMoreOpen(false);
                                try {
                                  const res = await queueRunSmartFormFill(note().id);
                                  if (res.matchedCount > 0) {
                                    s.toast(
                                      t("form.smartMatchedToast", {
                                        matched: res.matchedCount,
                                        total: res.outcome.totalSteps,
                                      }),
                                    );
                                  } else {
                                    s.toast(res.outcome.pasteOutcome.message);
                                  }
                                } catch (e) {
                                  s.toast(formatIpcError(e));
                                }
                              }}
                            >
                              <SfIcon name="sparkles" size={13} />
                              <span>{t("form.smartFillBtn")}</span>
                            </button>
                          </Show>
                          <Show
                            when={
                              !note().isLocked &&
                              !note().blocks.some((b) => b.locked || b.type === "secret")
                            }
                          >
                            <button
                              type="button"
                              class="ctx-item"
                              data-testid="ws-qr-share-btn"
                              onClick={() => {
                                setMoreOpen(false);
                                const raw = note()
                                  .blocks.map((b) => b.value.trim())
                                  .filter(Boolean)
                                  .join("\n");
                                setNoteQrPayload({ title: note().title, payload: raw });
                              }}
                            >
                              <SfIcon name="qr" size={13} />
                              <span>{t("qr.shareBtn")}</span>
                            </button>
                          </Show>
                          <button
                            type="button"
                            class="ctx-item"
                            onClick={() => {
                              setMoreOpen(false);
                              void s.toggleNotePin(note().id);
                            }}
                          >
                            <SfIcon name="pinTop" size={13} />
                            <span>{note().isPinned ? t("common.unpin") : t("common.pin")}</span>
                          </button>
                          <button
                            type="button"
                            class="ctx-item"
                            onClick={() => {
                              setMoreOpen(false);
                              void s.duplicateNote(note());
                            }}
                          >
                            <SfIcon name="copy" size={13} />
                            <span>{t("ws.duplicateNote")}</span>
                          </button>
                          <button
                            type="button"
                            class="ctx-item"
                            onClick={() => {
                              setMoreOpen(false);
                              s.setSaveTplModalOpen(true);
                            }}
                          >
                            <SfIcon name="file" size={13} />
                            <span>{t("ws.saveAsTemplate")}</span>
                          </button>
                          <button
                            type="button"
                            class="ctx-item"
                            onClick={() => {
                              setMoreOpen(false);
                              void s.toggleNoteLock(note().id);
                            }}
                          >
                            <SfIcon name={note().isLocked ? "unlock" : "lock"} size={13} />
                            <span>
                              {note().isLocked ? t("ws.removeLock") : t("ws.encryptNote")}
                            </span>
                          </button>
                          <div class="ctx-sep" />
                          <button
                            type="button"
                            class="ctx-item danger"
                            onClick={() => {
                              setMoreOpen(false);
                              void s.trashSingleNote(note().id);
                            }}
                          >
                            <SfIcon name="trash" size={13} />
                            <span>{t("common.delete")}</span>
                          </button>
                        </div>
                      </Show>
                    </div>
                  </Show>
                </div>
              </header>

              <Show when={s.pendingTransition()}>
                <div class="dirty-strip">
                  <span>{t("ws.unsavedPrompt")}</span>
                  <div style={{ display: "flex", gap: "6px" }}>
                    <button
                      type="button"
                      class="btn xs primary"
                      onClick={() => void s.saveEditedNote()}
                    >
                      {t("ws.saveAndSwitch")}
                    </button>
                    <button
                      type="button"
                      class="btn xs warn"
                      onClick={() => s.discardAndSwitchPending()}
                    >
                      {t("ws.discardAndSwitch")}
                    </button>
                    <button
                      type="button"
                      class="btn xs"
                      onClick={() => s.setPendingTransition(null)}
                    >
                      {t("common.cancel")}
                    </button>
                  </div>
                </div>
              </Show>

              <Show when={s.findOpen() && !editing()}>
                <div class="find-strip">
                  <input
                    id="in-note-find"
                    ref={(el) => s.registerFindRef(el)}
                    class="input"
                    style={{ "max-width": "260px", height: "26px" }}
                    placeholder={t("ws.findPlaceholder")}
                    value={s.findQuery()}
                    onInput={(e) => {
                      s.setFindQuery(e.currentTarget.value);
                      setFindIdx(0);
                    }}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        e.preventDefault();
                        stepFindMatch(e.shiftKey ? -1 : 1);
                      } else if (e.key === "Escape") {
                        s.setFindOpen(false);
                      }
                    }}
                  />
                  <div style={{ display: "flex", gap: "4px", "align-items": "center" }}>
                    <button type="button" class="btn xs" onClick={() => stepFindMatch(-1)}>
                      <SfIcon name="arrowUp" size={12} />
                    </button>
                    <button type="button" class="btn xs" onClick={() => stepFindMatch(1)}>
                      <SfIcon name="arrowDown" size={12} />
                    </button>
                    <button
                      type="button"
                      class="btn xs ghost"
                      aria-label={t("ws.closeFind")}
                      onClick={() => s.setFindOpen(false)}
                    >
                      <SfIcon name="closeX" size={12} />
                    </button>
                  </div>
                </div>
              </Show>

              <div class="pane-scroll">
                <Show
                  when={!locked()}
                  fallback={
                    <div class="empty-state">
                      <SfIcon name="lock" size={32} />
                      <div style={{ "font-size": "15px", "font-weight": "600" }}>
                        {t("ws.vaultLockedNote")}
                      </div>
                      <button
                        type="button"
                        class="btn primary"
                        onClick={() => s.setVaultModalOpen(true)}
                      >
                        {t("ws.unlockVaultBtn")}
                      </button>
                    </div>
                  }
                >
                  <div class="doc-body">
                    <Show
                      when={!editing()}
                      fallback={
                        <>
                          <div style={{ display: "flex", "flex-direction": "column", gap: "10px" }}>
                            <input
                              ref={(el) => {
                                s.registerTitleRef(el);
                                createEffect(() => syncFieldValue(el, note().title));
                              }}
                              class="input"
                              aria-label={t("ws.titleAria")}
                              placeholder={t("ws.titlePlaceholder")}
                              style={{
                                "font-size": "18px",
                                "font-weight": "700",
                                padding: "8px 12px",
                              }}
                              onInput={(e) => {
                                const val = e.currentTarget.value;
                                s.updateNote(note().id, (n) => ({ ...n, title: val }));
                              }}
                            />

                            <div
                              style={{
                                display: "flex",
                                "align-items": "center",
                                gap: "6px",
                                "flex-wrap": "wrap",
                              }}
                            >
                              <span style={{ "font-size": "11.5px", color: "var(--text-muted)" }}>
                                {t("ws.tagLabel")}
                              </span>
                              <For each={PRIORITY_TAGS}>
                                {(tag) => {
                                  const active = () =>
                                    note().tags.some((tg) => tg.toLowerCase() === tag.id);
                                  return (
                                    <button
                                      type="button"
                                      class={`tag-pill ${tag.cls} ${active() ? "active" : ""}`}
                                      onClick={() => {
                                        s.updateNote(note().id, (n) => ({
                                          ...n,
                                          tags: active()
                                            ? n.tags.filter((tg) => tg.toLowerCase() !== tag.id)
                                            : [...n.tags, tag.id],
                                        }));
                                      }}
                                    >
                                      {t(tag.labelKey)}
                                    </button>
                                  );
                                }}
                              </For>

                              <input
                                ref={(el) => {
                                  createEffect(() => syncFieldValue(el, domainsInput()));
                                }}
                                class="input"
                                aria-label={t("ws.domainsAria")}
                                placeholder={t("ws.domainsPlaceholder")}
                                style={{ flex: "1", "min-width": "180px", height: "26px" }}
                                onInput={(e) => {
                                  const raw = e.currentTarget.value;
                                  setDomainsInput(raw);
                                  const list = raw
                                    .split(",")
                                    .map((x) => x.trim())
                                    .filter(Boolean);
                                  s.updateNote(note().id, (n) => ({ ...n, domains: list }));
                                }}
                              />
                            </div>

                            <div
                              style={{
                                display: "flex",
                                "align-items": "center",
                                gap: "6px",
                                "flex-wrap": "wrap",
                              }}
                            >
                              <span style={{ "font-size": "11.5px", color: "var(--text-muted)" }}>
                                {t("ws.snippetTriggerLabel")}
                              </span>
                              <input
                                class="input mono"
                                aria-label={t("ws.snippetTriggerAria")}
                                placeholder=";tag"
                                style={{
                                  flex: "1",
                                  "min-width": "120px",
                                  "max-width": "220px",
                                  height: "26px",
                                }}
                                value={snippetInput()}
                                onInput={(e) => setSnippetInput(e.currentTarget.value)}
                              />
                              <button
                                type="button"
                                class="btn xs"
                                disabled={Boolean(snippetConflict()) || snippetSyntaxInvalid()}
                                onClick={() => void applySnippetForCurrentNote(false)}
                              >
                                {t("ws.snippetApplyBtn")}
                              </button>
                              <Show when={snippetConflict()}>
                                <span class="badge warn">{t("ws.snippetConflictBadge")}</span>
                              </Show>
                              <Show when={snippetSyntaxInvalid()}>
                                <span class="badge warn">{t("ws.snippetInvalidHint")}</span>
                              </Show>
                            </div>
                          </div>

                          <ul class="block-editor-list">
                            <For each={blockStore.blocks}>
                              {(blk, idx) => (
                                <li
                                  class="block-row"
                                  onDragOver={(ev) => ev.preventDefault()}
                                  onDrop={(ev) => {
                                    ev.preventDefault();
                                    const from = dragBlockIdx();
                                    setDragBlockIdx(null);
                                    if (from !== null) s.reorderDraftBlocks(note().id, from, idx());
                                  }}
                                >
                                  <div class="block-row-head">
                                    <button
                                      type="button"
                                      class="line-handle"
                                      style={{
                                        border: "none",
                                        background: "transparent",
                                        padding: "0",
                                      }}
                                      title={t("ws.dragReorder")}
                                      aria-label={t("ws.dragReorder")}
                                      draggable={true}
                                      onDragStart={(ev) => {
                                        setDragBlockIdx(idx());
                                        ev.dataTransfer?.setData(
                                          "application/x-panom-block",
                                          String(idx()),
                                        );
                                        if (!blk.locked && blk.type !== "secret") {
                                          ev.dataTransfer?.setData("text/plain", blk.value);
                                        }
                                      }}
                                      onDragEnd={() => setDragBlockIdx(null)}
                                    >
                                      <SfIcon name="grip" size={14} />
                                    </button>
                                    <input
                                      ref={(el) => {
                                        createEffect(() => syncFieldValue(el, blk.label));
                                      }}
                                      class="input"
                                      placeholder={t("ws.purposePlaceholder")}
                                      aria-label={t("ws.blockLabelAria")}
                                      style={{ flex: "1", "min-width": "120px", height: "26px" }}
                                      onInput={(e) => {
                                        const val = e.currentTarget.value;
                                        const blockId = blk.id;
                                        s.updateNote(note().id, (n) => ({
                                          ...n,
                                          blocks: n.blocks.map((b) =>
                                            b.id === blockId ? { ...b, label: val } : b,
                                          ),
                                        }));
                                      }}
                                    />
                                    <select
                                      class="select"
                                      aria-label={t("ws.blockTypeAria")}
                                      value={blk.type}
                                      onChange={(e) => {
                                        const tp = e.currentTarget.value as UiBlock["type"];
                                        const blockId = blk.id;
                                        s.updateNote(note().id, (n) => ({
                                          ...n,
                                          blocks: n.blocks.map((b) =>
                                            b.id === blockId ? { ...b, type: tp } : b,
                                          ),
                                        }));
                                      }}
                                    >
                                      <option value="text">{t("ws.typeText")}</option>
                                      <option value="iban">{t("ws.typeIban")}</option>
                                      <option value="secret">{t("ws.typeSecret")}</option>
                                      <option value="todo">{t("ws.typeTodo")}</option>
                                      <option value="url">{t("ws.typeUrl")}</option>
                                    </select>
                                    <button
                                      type="button"
                                      class={`btn xs ${blk.locked ? "warn" : ""}`}
                                      onClick={() => {
                                        const blockId = blk.id;
                                        s.updateNote(note().id, (n) => ({
                                          ...n,
                                          blocks: n.blocks.map((b) =>
                                            b.id === blockId ? { ...b, locked: !b.locked } : b,
                                          ),
                                        }));
                                      }}
                                    >
                                      <SfIcon name={blk.locked ? "lock" : "unlock"} size={12} />
                                      <span>
                                        {blk.locked ? t("ws.blockSecret") : t("ws.blockOpen")}
                                      </span>
                                    </button>
                                    <Show when={note().blocks.length > 1}>
                                      <button
                                        type="button"
                                        class="btn-icon"
                                        title={t("ws.deleteBlock")}
                                        aria-label={t("ws.deleteBlock")}
                                        onClick={() => void s.removeDraftBlock(note().id, blk.id)}
                                      >
                                        <SfIcon name="closeX" size={13} />
                                      </button>
                                    </Show>
                                  </div>

                                  <div class="tpl-chip-bar">
                                    {(
                                      [
                                        [t("ws.tplChipDate"), "{{bugün}}"],
                                        [t("ws.tplChipTime"), "{{saat}}"],
                                        [t("ws.tplChipClip"), "{{pano}}"],
                                        [t("ws.tplChipUuid"), "{{uuid}}"],
                                        [t("ws.tplChipPassword"), "{{rastgele_sifre}}"],
                                      ] as const
                                    ).map(([label, tag]) => (
                                      <button
                                        type="button"
                                        class="btn xs tpl-chip-btn"
                                        onMouseDown={(e) => e.preventDefault()}
                                        onClick={() => insertTemplateTag(note().id, blk.id, tag)}
                                      >
                                        {label}
                                      </button>
                                    ))}
                                    <button
                                      type="button"
                                      class="btn xs tpl-chip-btn"
                                      onMouseDown={(e) => e.preventDefault()}
                                      onClick={() => {
                                        const live = totpAccounts().filter(
                                          (acc) => !acc.isLocked && (acc.issuer || acc.accountName),
                                        );
                                        if (live.length === 1) {
                                          const target =
                                            live[0].issuer.trim() || live[0].accountName.trim();
                                          insertTemplateTag(
                                            note().id,
                                            blk.id,
                                            `{{totp:${target}}}`,
                                          );
                                          return;
                                        }
                                        if (live.length > 1) {
                                          setPromptChipBlockId(null);
                                          setTotpChipOpenForBlock((cur) =>
                                            cur === blk.id ? null : blk.id,
                                          );
                                          return;
                                        }
                                        insertTemplateTag(note().id, blk.id, "{{totp:GitHub}}");
                                      }}
                                    >
                                      {t("ws.tplChipTotp")}
                                    </button>
                                    <button
                                      type="button"
                                      class="btn xs tpl-chip-btn"
                                      onMouseDown={(e) => e.preventDefault()}
                                      onClick={() => {
                                        setTotpChipOpenForBlock(null);
                                        setPromptChipBlockId((cur) =>
                                          cur === blk.id ? null : blk.id,
                                        );
                                        setPromptChipField("");
                                      }}
                                    >
                                      {t("ws.tplChipPrompt")}
                                    </button>
                                  </div>

                                  <Show when={totpChipOpenForBlock() === blk.id}>
                                    <div class="tpl-prompt-inline" role="listbox">
                                      <For each={totpAccounts()}>
                                        {(acc) => {
                                          const target = () =>
                                            acc.issuer.trim() || acc.accountName.trim();
                                          return (
                                            <button
                                              type="button"
                                              class="btn xs tpl-chip-btn"
                                              onMouseDown={(e) => e.preventDefault()}
                                              onClick={() => {
                                                if (!target()) return;
                                                insertTemplateTag(
                                                  note().id,
                                                  blk.id,
                                                  `{{totp:${target()}}}`,
                                                );
                                                setTotpChipOpenForBlock(null);
                                              }}
                                            >
                                              {acc.issuer || acc.accountName}
                                              <Show when={acc.issuer && acc.accountName}>
                                                <span class="muted"> · {acc.accountName}</span>
                                              </Show>
                                            </button>
                                          );
                                        }}
                                      </For>
                                    </div>
                                  </Show>

                                  <Show when={promptChipBlockId() === blk.id}>
                                    <div class="tpl-prompt-inline">
                                      <input
                                        class="input"
                                        style={{ height: "26px", flex: "1", "min-width": "120px" }}
                                        aria-label={t("ws.tplPromptFieldAria")}
                                        placeholder={t("ws.tplPromptFieldPlaceholder")}
                                        value={promptChipField()}
                                        onInput={(e) => setPromptChipField(e.currentTarget.value)}
                                        onKeyDown={(e) => {
                                          if (e.key === "Enter") {
                                            e.preventDefault();
                                            const name = promptChipField().trim();
                                            if (!name) return;
                                            insertTemplateTag(
                                              note().id,
                                              blk.id,
                                              `{{girdi:${name}}}`,
                                            );
                                            setPromptChipBlockId(null);
                                            setPromptChipField("");
                                          }
                                        }}
                                      />
                                      <button
                                        type="button"
                                        class="btn xs primary"
                                        onClick={() => {
                                          const name = promptChipField().trim();
                                          if (!name) return;
                                          insertTemplateTag(note().id, blk.id, `{{girdi:${name}}}`);
                                          setPromptChipBlockId(null);
                                          setPromptChipField("");
                                        }}
                                      >
                                        {t("ws.tplInsertBtn")}
                                      </button>
                                    </div>
                                  </Show>

                                  <textarea
                                    ref={(el) => {
                                      textareaRefs.set(blk.id, el);
                                      createEffect(() => syncFieldValue(el, blk.value));
                                    }}
                                    class="textarea auto-grow block-editor"
                                    aria-label={t("ws.blockContentAria", { label: blk.label })}
                                    onInput={(e) => {
                                      const val = e.currentTarget.value;
                                      const blockId = blk.id;
                                      s.updateNote(note().id, (n) => ({
                                        ...n,
                                        blocks: n.blocks.map((b) =>
                                          b.id === blockId ? { ...b, value: val } : b,
                                        ),
                                      }));
                                    }}
                                  />
                                  <Show when={blk.value.includes("{{")}>
                                    <div class="tpl-live-preview">
                                      <span class="muted">{t("ws.tplLivePreview")}:</span>{" "}
                                      <span class="mono">
                                        {resolveTemplateVars(resolveDynamicVars(blk.value, ""), "")}
                                      </span>
                                    </div>
                                  </Show>
                                </li>
                              )}
                            </For>
                          </ul>

                          <div>
                            <button
                              type="button"
                              class="btn sm"
                              onClick={() => void s.addDraftBlock(note().id)}
                            >
                              <SfIcon name="plus" size={13} />
                              <span>{t("ws.addBlock")}</span>
                            </button>
                          </div>
                        </>
                      }
                    >
                      <div class="doc-header">
                        <h1 class="doc-title">{note().title || t("common.untitledNote")}</h1>
                        <div class="doc-sub">
                          <span>{s.catById(note().categoryId).name}</span>
                          <span>·</span>
                          <span>{t("list.fieldsCount", { n: note().blocks.length })}</span>
                          <span>·</span>
                          <span>{note().updatedAt}</span>
                          <For each={note().tags}>
                            {(tg) => {
                              const def = PRIORITY_TAGS.find((p) => p.id === tg.toLowerCase());
                              return (
                                <span class={`tag-pill badge-only ${def?.cls ?? ""}`}>
                                  {def ? t(def.labelKey) : tg}
                                </span>
                              );
                            }}
                          </For>
                        </div>
                      </div>

                      <For each={note().blocks}>
                        {(blk) => {
                          const valTrim = () => blk.value.trim();
                          const isIban = () =>
                            blk.type === "iban" || /^TR\d{2}[0-9\s]{16,}$/i.test(valTrim());
                          const isUrl = () =>
                            blk.type === "url" || /^https?:\/\/\S+$/i.test(valTrim());
                          const isSecret = () => blk.type === "secret" || blk.locked;
                          const isRevealed = () => Boolean(revealedBlockIds()[blk.id]);

                          return (
                            <article class="block-card" onDblClick={() => s.enterEditMode(note())}>
                              <div class="block-card-head">
                                <div
                                  style={{
                                    display: "flex",
                                    "align-items": "center",
                                    gap: "6px",
                                    "min-width": "0",
                                    flex: "1",
                                  }}
                                >
                                  <Show when={!isSecret()}>
                                    <button
                                      type="button"
                                      class="line-handle block-drag-grip"
                                      title={t("ws.dragToPaste")}
                                      aria-label={t("ws.dragToPaste")}
                                      draggable={true}
                                      onDragStart={(ev) => {
                                        ev.stopPropagation();
                                        ev.dataTransfer?.setData("text/plain", blk.value);
                                      }}
                                    >
                                      <SfIcon name="grip" size={13} />
                                    </button>
                                  </Show>
                                  <span class="block-card-label">
                                    {blk.label || t("sidebar.contentBlockLabel")}
                                  </span>
                                </div>
                                <div
                                  style={{ display: "flex", gap: "4px", "align-items": "center" }}
                                >
                                  <Show when={isSecret()}>
                                    <button
                                      type="button"
                                      class="btn xs ghost"
                                      aria-label={
                                        isRevealed()
                                          ? t("ws.hideSecretAria")
                                          : t("ws.showSecretAria")
                                      }
                                      aria-pressed={isRevealed()}
                                      title={
                                        isRevealed()
                                          ? t("ws.hideSecretAria")
                                          : t("ws.showSecretAria")
                                      }
                                      onClick={() =>
                                        setRevealedBlockIds((prev) => ({
                                          ...prev,
                                          [blk.id]: !prev[blk.id],
                                        }))
                                      }
                                    >
                                      <SfIcon name={isRevealed() ? "eyeOff" : "eye"} size={12} />
                                    </button>
                                  </Show>
                                  <Show when={isUrl()}>
                                    <button
                                      type="button"
                                      class="btn xs"
                                      onClick={async () => {
                                        const clean = stripUtm(valTrim());
                                        const sensitive = isSecret();
                                        const ok = await s.copyText(clean, sensitive);
                                        if (!ok) return;
                                        if (sensitive) {
                                          const secs = s.pasteConfig().secretClearSecs;
                                          s.toast(
                                            secs > 0
                                              ? t("ctx.secretCopiedWipe", { secs })
                                              : t("ctx.secretCopied"),
                                          );
                                        } else {
                                          s.toast(t("ws.cleanUrlCopied"));
                                        }
                                      }}
                                    >
                                      {t("ws.cleanUrl")}
                                    </button>
                                  </Show>
                                  <button
                                    type="button"
                                    class="btn xs"
                                    onClick={async () => {
                                      const out = isIban()
                                        ? valTrim().replace(/\s+/g, "")
                                        : blk.value;
                                      const sensitive = Boolean(
                                        blk.locked || blk.type === "secret",
                                      );
                                      const ok = await s.copyText(out, sensitive);
                                      if (!ok) return;
                                      if (sensitive) {
                                        const secs = s.pasteConfig().secretClearSecs;
                                        s.toast(
                                          secs > 0
                                            ? t("ctx.secretCopiedWipe", { secs })
                                            : t("ctx.secretCopied"),
                                        );
                                      } else {
                                        s.toast(
                                          isIban() ? t("ws.ibanCopied") : t("ws.fieldCopied"),
                                        );
                                      }
                                    }}
                                  >
                                    <SfIcon name="copy" size={11} />
                                    <span>{t("common.copy")}</span>
                                  </button>
                                </div>
                              </div>

                              <Show
                                when={blk.type !== "todo"}
                                fallback={
                                  <label class="block-todo-row">
                                    <input
                                      type="checkbox"
                                      checked={Boolean(blk.checked)}
                                      onChange={() => void s.toggleBlockTodo(note().id, blk.id)}
                                    />
                                    <span
                                      classList={{
                                        "secret-text": isSecret(),
                                        revealed: isSecret() && isRevealed(),
                                      }}
                                      style={{
                                        "text-decoration": blk.checked ? "line-through" : "none",
                                        color: blk.checked
                                          ? "var(--text-muted)"
                                          : "var(--text-primary)",
                                      }}
                                      innerHTML={highlightMatchesHtml(
                                        blk.value,
                                        s.findOpen() ? s.findQuery() : "",
                                      )}
                                    />
                                  </label>
                                }
                              >
                                <Show
                                  when={!isIban()}
                                  fallback={
                                    <div class="block-iban-row">
                                      <span
                                        class="mono"
                                        classList={{
                                          "secret-text": isSecret(),
                                          revealed: isSecret() && isRevealed(),
                                        }}
                                        style={{ "font-size": "15px", "font-weight": "600" }}
                                      >
                                        {valTrim()}
                                      </span>
                                    </div>
                                  }
                                >
                                  <div
                                    class="block-card-content"
                                    classList={{
                                      mono: isSecret(),
                                      "secret-text": isSecret(),
                                      revealed: isSecret() && isRevealed(),
                                    }}
                                    innerHTML={highlightMatchesHtml(
                                      blk.value || "—",
                                      s.findOpen() ? s.findQuery() : "",
                                    )}
                                  />
                                </Show>
                              </Show>
                            </article>
                          );
                        }}
                      </For>
                    </Show>
                  </div>
                </Show>
              </div>
            </>
          );
        }}
      </Show>

      <QrModal
        open={Boolean(noteQrPayload())}
        title={noteQrPayload()?.title}
        payload={noteQrPayload()?.payload ?? ""}
        onClose={() => setNoteQrPayload(null)}
        onToast={s.toast}
      />
    </main>
  );
}
