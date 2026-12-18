import { createEffect, createMemo, createSignal, For, onCleanup, Show } from "solid-js";
import { ClipExpandBody } from "../components/ClipExpandBody";
import { ClipOcrSection } from "../components/ClipOcrSection";
import { ClipThumbnail } from "../components/ClipThumbnail";
import { ImageRedactModal } from "../components/ImageRedactModal";
import { SfIcon } from "../components/icons/Icons";
import { QrModal } from "../components/QrModal";
import {
  clipNeedsRemoteTextResolution,
  copyResolvedClipFilePaths,
  resolveFullClipContent,
} from "../lib/clipContentResolver";
import { t } from "../lib/i18n";
import {
  formatIpcError,
  qrDecodeFromClipboardImage,
  qrDecodeFromScreenSnip,
  readLiveClipboardDiffText,
  storageExportClipToDesktop,
  storageSearchClips,
} from "../lib/ipc";
import {
  decodeJwtLocal,
  describeCronLocal,
  extractDigitsOnlyPhone,
  extractHexColor,
  hexToRgbString,
  isFinanceOrIdentityClip,
  parseDecodedQrKind,
  stripIbanSpaces,
  stripUtm,
  tableToJsonAndSql,
  testRegexLocal,
} from "../lib/panomEngines";
import { fuzzyMatchScore, parseSearchOperators } from "../lib/smartTextHelpers";
import { createSecretPeekController } from "../lib/useSecretPeek";
import {
  clearRecentSearches,
  isSimpleUiMode,
  type LocalAiAction,
  localAiConfig,
  recentSearches,
  recordRecentSearch,
  runLocalAiTransform,
} from "../lib/uxPrefs";
import { createVirtualWindow } from "../lib/virtualList";
import { useStudio } from "./StudioContext";
import { getClipSemanticBadge, mapClipSummaryToUiClip, type UiClip } from "./types";

function formatCountdown(secs: number | null): string | null {
  if (secs === null || secs < 0) return null;
  const mins = Math.floor(secs / 60);
  const rem = secs % 60;
  return `${String(mins).padStart(2, "0")}:${String(rem).padStart(2, "0")}`;
}

export function ClipboardView() {
  const s = useStudio();
  const [filterQ, setFilterQ] = createSignal("");
  const [kindFilter, setKindFilter] = createSignal<
    "all" | "pinned" | "finance" | "files" | "url" | "image"
  >("all");
  const [sourceAppFilter, setSourceAppFilter] = createSignal("");
  const [bulkMode, setBulkMode] = createSignal(false);
  const [bulkIds, setBulkIds] = createSignal<string[]>([]);
  const [clearOpen, setClearOpen] = createSignal(false);
  const [archiveResults, setArchiveResults] = createSignal<UiClip[] | null>(null);
  const [displayLimit, setDisplayLimit] = createSignal(50);
  const [expandedClipIds, setExpandedClipIds] = createSignal<Record<string, boolean>>({});
  const [resolvedClipTexts, setResolvedClipTexts] = createSignal<Record<string, string | null>>({});
  const [joinSep, setJoinSep] = createSignal<"newline" | "comma" | "bullet">("newline");
  const [qrModalPayload, setQrModalPayload] = createSignal<{
    title: string;
    payload: string;
  } | null>(null);
  const [redactClipId, setRedactClipId] = createSignal<string | null>(null);
  const [editingClipId, setEditingClipId] = createSignal<string | null>(null);
  const [editingClipText, setEditingClipText] = createSignal("");
  const [regexOpen, setRegexOpen] = createSignal(false);
  const [regexPattern, setRegexPattern] = createSignal("");
  const [regexFlags, setRegexFlags] = createSignal("g");
  const [regexSample, setRegexSample] = createSignal("");
  const [aiBusyClipId, setAiBusyClipId] = createSignal<string | null>(null);
  const regexPreview = createMemo(() =>
    regexPattern().trim() ? testRegexLocal(regexPattern(), regexFlags(), regexSample()) : null,
  );

  const handleLocalAiClip = async (c: UiClip, action: LocalAiAction) => {
    if (aiBusyClipId()) return;
    const text = resolvedClipTexts()[c.id] ?? c.content;
    if (!text.trim()) return;
    setAiBusyClipId(c.id);
    try {
      const result = await runLocalAiTransform(action, text);
      if (await s.copyText(result, false)) {
        s.toast(t("ai.copiedResultToast"));
      }
    } catch (err) {
      s.toast(formatIpcError(err));
    } finally {
      setAiBusyClipId(null);
    }
  };

  const handleQrSnipScan = async () => {
    try {
      const raw = await qrDecodeFromScreenSnip();
      if (!raw) return;
      const parsed = parseDecodedQrKind(raw);
      const val = parsed.kind === "wifi" && parsed.wifiPassword ? parsed.wifiPassword : parsed.raw;
      await s.copyText(val, parsed.kind === "wifi" || parsed.kind === "otpauth");
      s.toast(t("qr.decodedToast", { summary: parsed.summary }));
    } catch (err) {
      s.toast(formatIpcError(err));
    }
  };

  createEffect(() => {
    void filterQ();
    void kindFilter();
    setDisplayLimit(50);
  });

  const resolveClipNow = (c: UiClip, forceRetry = false) => {
    if (
      c.sensitivity !== "normal" ||
      c.isLocked ||
      !clipNeedsRemoteTextResolution(c) ||
      (!forceRetry && c.id in resolvedClipTexts())
    ) {
      return;
    }
    if (forceRetry) {
      setResolvedClipTexts((prev) => {
        const next = { ...prev };
        delete next[c.id];
        return next;
      });
    }
    void resolveFullClipContent(c, {
      onRequireVaultUnlock: () => s.setVaultModalOpen(true),
      onError: (msg) => s.toast(msg),
    }).then((full) => {
      setResolvedClipTexts((prev) => ({ ...prev, [c.id]: full }));
    });
  };

  const toggleExpandedClip = (c: UiClip) => {
    const nextOpen = !expandedClipIds()[c.id];
    setExpandedClipIds((prev) => ({ ...prev, [c.id]: nextOpen }));
    if (nextOpen) {
      resolveClipNow(c, resolvedClipTexts()[c.id] === null);
    }
  };

  const peekCtrl = createSecretPeekController({
    onRequireVaultUnlock: () => s.setVaultModalOpen(true),
    onError: (msg) => s.toast(msg),
  });

  createEffect(() => {
    if (!s.vaultUnlocked()) {
      peekCtrl.clearAll();
      setResolvedClipTexts({});
    }
  });

  let searchDebounceTimer: ReturnType<typeof setTimeout> | undefined;
  let searchSeq = 0;

  onCleanup(() => {
    if (searchDebounceTimer) clearTimeout(searchDebounceTimer);
  });

  createEffect(() => {
    const q = filterQ().trim();
    const kf = kindFilter();
    if (searchDebounceTimer) {
      clearTimeout(searchDebounceTimer);
      searchDebounceTimer = undefined;
    }
    if (!q) {
      ++searchSeq;
      setArchiveResults(null);
      return;
    }
    const seq = ++searchSeq;
    searchDebounceTimer = setTimeout(() => {
      const contentType =
        kf === "url"
          ? "url"
          : kf === "image"
            ? "image"
            : kf === "files"
              ? "files"
              : kf === "finance"
                ? "finance"
                : undefined;
      const pinnedOnly = kf === "pinned" ? true : undefined;
      void storageSearchClips(q, 100, { contentType, pinnedOnly })
        .then((rows) => {
          if (seq !== searchSeq) return;
          if (rows.length > 0) {
            setArchiveResults(rows.map(mapClipSummaryToUiClip));
          } else {
            setArchiveResults(null);
          }
        })
        .catch(() => {
          if (seq === searchSeq) setArchiveResults(null);
        });
    }, 250);
  });

  const uniqueSourceApps = createMemo(() => {
    const set = new Set<string>();
    for (const c of s.clips()) {
      const app = (c.sourceApp || "").trim();
      if (app) set.add(app);
    }
    return Array.from(set).sort((a, b) => a.localeCompare(b));
  });

  const visibleClips = createMemo(() => {
    const remote = archiveResults();
    const parsed = parseSearchOperators(filterQ());
    const q = parsed.text;
    const kf = kindFilter();
    const appFilt = sourceAppFilter().trim().toLowerCase();
    const base =
      remote && filterQ().trim().length > 0 && !parsed.app && !parsed.type && !parsed.pinnedOnly
        ? remote
        : s.clips();
    return base.filter((c) => {
      if (kf === "pinned" && !c.pinned) return false;
      if (kf === "finance" && !isFinanceOrIdentityClip(c)) return false;
      if (kf === "files" && c.type !== "files") return false;
      if (kf === "url" && c.type !== "url" && !/^https?:\/\//i.test(c.content)) return false;
      if (kf === "image" && c.type !== "image" && c.type !== "image_ocr") return false;
      if (appFilt && c.sourceApp.toLowerCase() !== appFilt) return false;
      if (parsed.app && !c.sourceApp.toLowerCase().includes(parsed.app)) return false;
      if (
        parsed.type &&
        c.type.toLowerCase() !== parsed.type &&
        !(parsed.type === "iban" && isFinanceOrIdentityClip(c))
      )
        return false;
      if (parsed.pinnedOnly && !c.pinned) return false;
      if (remote && q.length > 0 && !parsed.app && !parsed.type && !parsed.pinnedOnly) return true;
      if (!q) return true;
      return fuzzyMatchScore(q, `${c.title} ${c.content} ${c.sourceApp}`) > 0;
    });
  });

  const renderedClips = createMemo(() => visibleClips().slice(0, displayLimit()));
  const clipVirt = createVirtualWindow(renderedClips, {
    itemHeight: 112,
    overscan: 6,
    minItemsToVirtualize: 45,
  });

  const toggleBulkId = (id: string) => {
    setBulkIds((prev) => (prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id]));
  };

  return (
    <main class="workspace-pane" aria-label={t("clip.aria")}>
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
          <strong style={{ "font-size": "14px" }}>{t("clip.title")}</strong>
          <span class="badge">
            {archiveResults() !== null
              ? t("clip.archiveSearchHint", { count: visibleClips().length })
              : `${
                  !filterQ().trim() && kindFilter() === "all" && s.storageDiag()
                    ? Math.max(visibleClips().length, s.storageDiag()?.clipboardCount ?? 0)
                    : visibleClips().length
                } / ${s.storageMaxItems()}`}
          </span>
          <span class={`badge ${s.monitorPaused() ? "warn" : "success"}`}>
            {s.monitorPaused()
              ? formatCountdown(s.pauseRemainingSecs())
                ? t("clip.monitorPaused", {
                    time: formatCountdown(s.pauseRemainingSecs()) ?? "",
                  })
                : t("clip.monitorPausedIndef")
              : t("clip.monitorActive")}
          </span>
          <button
            type="button"
            class={`btn xs ${s.monitorPaused() ? "primary" : "warn"}`}
            onClick={() => void s.toggleClipboardMonitorPause(5)}
          >
            {s.monitorPaused() ? t("clip.resumeMonitor") : t("clip.pauseMonitor5m")}
          </button>
        </div>

        <div class="toolbar-group">
          <div class="studio-filter-strip">
            <Show when={uniqueSourceApps().length > 1}>
              <select
                class="select"
                style={{ "font-size": "11px", padding: "2px 6px", "max-width": "130px" }}
                aria-label={t("clip.sourceAppFilterAria")}
                value={sourceAppFilter()}
                onChange={(e) => setSourceAppFilter(e.currentTarget.value)}
              >
                <option value="">{t("clip.allAppsOption")}</option>
                <For each={uniqueSourceApps()}>{(app) => <option value={app}>{app}</option>}</For>
              </select>
            </Show>
            {(
              [
                ["all", t("clip.filterAll")],
                ["pinned", t("clip.filterPinned")],
                ["finance", t("clip.filterFinance")],
                ["files", t("clip.filterFiles")],
                ["url", t("clip.filterUrl")],
                ["image", t("clip.filterImage")],
              ] as const
            ).map(([fk, fl]) => (
              <button
                type="button"
                class={`btn xs ${kindFilter() === fk ? "primary" : ""}`}
                onClick={() => setKindFilter(fk)}
              >
                {fl}
              </button>
            ))}
          </div>
          <button type="button" class="btn xs" onClick={() => void s.runScreenOcrSnip()}>
            <SfIcon name="ocr" size={12} />
            <span>{t("ocr.snipBtn")}</span>
          </button>
          <button
            type="button"
            class="btn xs"
            data-testid="clip-qr-snip-btn"
            onClick={() => void handleQrSnipScan()}
          >
            <SfIcon name="qr" size={12} />
            <span>{t("qr.snipBtn")}</span>
          </button>
          <button
            type="button"
            class={`btn xs ${regexOpen() ? "primary" : ""}`}
            data-testid="clip-regex-toggle-btn"
            onClick={() => setRegexOpen((v) => !v)}
          >
            <SfIcon name="code" size={12} />
            <span>{t("dev.regexTesterBtn")}</span>
          </button>
          <button
            type="button"
            class={`btn xs ${bulkMode() ? "warn" : ""}`}
            onClick={() => {
              setBulkMode((v) => {
                if (v) setBulkIds([]);
                setClearOpen(false);
                return !v;
              });
            }}
          >
            {bulkMode()
              ? t("clip.bulkSelectedCount", { n: bulkIds().length })
              : t("clip.bulkSelect")}
          </button>
          <Show when={s.clips().length > 0}>
            <button type="button" class="btn xs danger" onClick={() => setClearOpen((v) => !v)}>
              {t("clip.clear")}
            </button>
          </Show>
        </div>
      </header>

      <div
        class="pane-scroll"
        ref={(el) => clipVirt.attachContainer(el)}
        onScroll={(e) => clipVirt.onScroll(e.currentTarget)}
      >
        <div class="view-container">
          <div class="search-box">
            <span class="search-box-icon">
              <SfIcon name="search" size={13} />
            </span>
            <input
              class="input"
              aria-label={t("clip.searchAria")}
              placeholder={t("clip.searchPlaceholder")}
              value={filterQ()}
              onInput={(e) => setFilterQ(e.currentTarget.value)}
              onBlur={(e) => {
                if (e.currentTarget.value.trim().length >= 2) {
                  recordRecentSearch(e.currentTarget.value);
                }
              }}
              onKeyDown={(e) => {
                if (e.key === "Enter" && e.currentTarget.value.trim().length >= 2) {
                  recordRecentSearch(e.currentTarget.value);
                }
              }}
            />
          </div>

          <Show when={!filterQ().trim() && recentSearches().length > 0}>
            <div
              data-testid="clip-recent-searches"
              style={{
                display: "flex",
                "flex-wrap": "wrap",
                gap: "5px",
                "align-items": "center",
                "margin-bottom": "8px",
              }}
            >
              <span style={{ "font-size": "11px", color: "var(--text-muted)" }}>
                {t("clip.recentSearchesLabel")}
              </span>
              <For each={recentSearches()}>
                {(item) => (
                  <button type="button" class="btn xs" onClick={() => setFilterQ(item)}>
                    {item}
                  </button>
                )}
              </For>
              <button
                type="button"
                class="btn xs"
                title={t("clip.clearRecentSearches")}
                onClick={() => clearRecentSearches()}
              >
                ×
              </button>
            </div>
          </Show>

          <Show when={clearOpen()}>
            <div class="pano-confirm-bar">
              <span>{t("clip.clearPrompt")}</span>
              <div style={{ display: "flex", gap: "6px" }}>
                <button
                  type="button"
                  class="btn xs warn"
                  onClick={async () => {
                    await s.clearAllClips(false);
                    setClearOpen(false);
                    setBulkIds([]);
                  }}
                >
                  {t("clip.clearUnpinned")}
                </button>
                <button
                  type="button"
                  class="btn xs danger"
                  onClick={async () => {
                    await s.clearAllClips(true);
                    setClearOpen(false);
                    setBulkIds([]);
                  }}
                >
                  {t("clip.clearAll")}
                </button>
                <button type="button" class="btn xs" onClick={() => setClearOpen(false)}>
                  {t("common.cancel")}
                </button>
              </div>
            </div>
          </Show>

          <Show when={regexOpen()}>
            <div class="dev-inspector-card" data-testid="clip-regex-tester">
              <div style={{ display: "flex", gap: "6px", "align-items": "center" }}>
                <input
                  class="input mono"
                  style={{ flex: "1" }}
                  placeholder={t("dev.regexPatternPlaceholder")}
                  value={regexPattern()}
                  onInput={(e) => setRegexPattern(e.currentTarget.value)}
                />
                <input
                  class="input mono"
                  style={{ width: "68px" }}
                  placeholder="gi"
                  value={regexFlags()}
                  onInput={(e) => setRegexFlags(e.currentTarget.value)}
                />
              </div>
              <textarea
                class="textarea mono"
                rows={2}
                placeholder={t("dev.regexSamplePlaceholder")}
                value={regexSample()}
                onInput={(e) => setRegexSample(e.currentTarget.value)}
              />
              <Show when={regexPreview()}>
                {(res) => (
                  <div class="setting-desc mono">
                    {res().valid
                      ? t("dev.regexMatchCount", { n: res().matches.length })
                      : res().error}
                  </div>
                )}
              </Show>
            </div>
          </Show>

          <Show when={bulkMode()}>
            <div class="pano-bulk-bar">
              <button
                type="button"
                class="btn xs"
                onClick={() => {
                  const ids = visibleClips().map((x) => x.id);
                  if (bulkIds().length === ids.length && ids.length > 0) setBulkIds([]);
                  else setBulkIds(ids);
                }}
              >
                {bulkIds().length === visibleClips().length && visibleClips().length > 0
                  ? t("clip.deselectAll")
                  : t("clip.selectAll")}
              </button>
              <div style={{ display: "flex", gap: "6px", "flex-wrap": "wrap" }}>
                <button
                  type="button"
                  class="btn xs primary"
                  data-testid="clips-create-note-btn"
                  disabled={bulkIds().length === 0}
                  onClick={async () => {
                    const created = await s.createNoteFromClips(bulkIds(), true);
                    if (created) {
                      setBulkMode(false);
                      setBulkIds([]);
                    }
                  }}
                >
                  {t("clip.createNoteFromSelected", { n: bulkIds().length })}
                </button>
                <button
                  type="button"
                  class="btn xs"
                  data-testid="clips-diff-btn"
                  disabled={(() => {
                    if (bulkIds().length !== 2) return true;
                    const pair = bulkIds()
                      .map((id) => s.clips().find((c) => c.id === id))
                      .filter((c): c is NonNullable<typeof c> => Boolean(c));
                    if (pair.length !== 2) return true;
                    return pair.some(
                      (c) =>
                        c.sensitivity !== "normal" ||
                        Boolean(c.isLocked) ||
                        c.type === "image" ||
                        c.type === "image_ocr",
                    );
                  })()}
                  onClick={async () => {
                    if (bulkIds().length !== 2) return;
                    const [cA, cB] = bulkIds().map((id) => s.clips().find((c) => c.id === id));
                    if (!cA || !cB) return;
                    const [txtA, txtB] = await Promise.all([
                      resolveFullClipContent(cA, {
                        onRequireVaultUnlock: () => s.setVaultModalOpen(true),
                        onError: (msg) => s.toast(msg),
                      }),
                      resolveFullClipContent(cB, {
                        onRequireVaultUnlock: () => s.setVaultModalOpen(true),
                        onError: (msg) => s.toast(msg),
                      }),
                    ]);
                    if (txtA === null || txtB === null) return;
                    s.setDiffModalPair({
                      leftLabel: cA.title,
                      rightLabel: cB.title,
                      leftText: txtA,
                      rightText: txtB,
                    });
                  }}
                >
                  {t("diff.compareBtn")}
                </button>
                <Show when={bulkIds().length >= 2}>
                  <select
                    class="select"
                    style={{ "min-height": "26px", padding: "2px 6px", "font-size": "11px" }}
                    aria-label={t("clip.joinSeparatorAria")}
                    value={joinSep()}
                    onChange={(e) =>
                      setJoinSep(e.currentTarget.value as "newline" | "comma" | "bullet")
                    }
                  >
                    <option value="newline">{t("clip.joinNewline")}</option>
                    <option value="comma">{t("clip.joinComma")}</option>
                    <option value="bullet">{t("clip.joinBullet")}</option>
                  </select>
                  <button
                    type="button"
                    class="btn xs"
                    data-testid="clips-join-copy-btn"
                    onClick={async () => {
                      const items = bulkIds()
                        .map((id) => s.clips().find((c) => c.id === id))
                        .filter((c): c is NonNullable<typeof c> => Boolean(c));
                      if (items.some((c) => c.sensitivity !== "normal" || Boolean(c.isLocked))) {
                        s.toast(t("clip.joinSecretBlocked"));
                        return;
                      }
                      const resolvedList: string[] = [];
                      for (const item of items) {
                        if (item.type === "image") continue;
                        const txt = await resolveFullClipContent(item, {
                          onRequireVaultUnlock: () => s.setVaultModalOpen(true),
                          onError: (msg) => s.toast(msg),
                        });
                        if (txt !== null && txt.length > 0) resolvedList.push(txt);
                      }
                      if (resolvedList.length === 0) return;
                      const sep = joinSep();
                      const joined =
                        sep === "comma"
                          ? resolvedList.join(", ")
                          : sep === "bullet"
                            ? resolvedList.map((line) => `- ${line}`).join("\n")
                            : resolvedList.join("\n");
                      const ok = await s.copyText(joined, false);
                      if (ok) {
                        s.toast(t("clip.joinCopiedToast", { n: resolvedList.length }));
                        setBulkMode(false);
                        setBulkIds([]);
                      }
                    }}
                  >
                    {t("clip.joinCopyBtn", { n: bulkIds().length })}
                  </button>
                </Show>
                <Show when={bulkIds().length === 1}>
                  <button
                    type="button"
                    class="btn xs"
                    data-testid="clip-diff-live-btn"
                    disabled={(() => {
                      const c = s.clips().find((x) => x.id === bulkIds()[0]);
                      if (!c) return true;
                      return (
                        c.sensitivity !== "normal" ||
                        Boolean(c.isLocked) ||
                        c.type === "image" ||
                        c.type === "image_ocr"
                      );
                    })()}
                    onClick={async () => {
                      const c = s.clips().find((x) => x.id === bulkIds()[0]);
                      if (!c) return;
                      try {
                        const [txtClip, liveTxt] = await Promise.all([
                          resolveFullClipContent(c, {
                            onRequireVaultUnlock: () => s.setVaultModalOpen(true),
                            onError: (msg) => s.toast(msg),
                          }),
                          readLiveClipboardDiffText(),
                        ]);
                        if (txtClip === null) return;
                        s.setDiffModalPair({
                          leftLabel: c.title,
                          rightLabel: t("diff.liveClipboardLabel"),
                          leftText: txtClip,
                          rightText: liveTxt ?? "",
                        });
                      } catch (err) {
                        s.toast(formatIpcError(err));
                      }
                    }}
                  >
                    {t("diff.compareWithLiveClip")}
                  </button>
                </Show>
                <button
                  type="button"
                  class="btn xs danger"
                  disabled={bulkIds().length === 0}
                  onClick={async () => {
                    await s.deleteClipsBatch(bulkIds());
                    setBulkMode(false);
                    setBulkIds([]);
                  }}
                >
                  {t("clip.deleteSelected", { n: bulkIds().length })}
                </button>
                <button
                  type="button"
                  class="btn xs"
                  onClick={() => {
                    setBulkMode(false);
                    setBulkIds([]);
                  }}
                >
                  {t("common.cancel")}
                </button>
              </div>
            </div>
          </Show>

          <Show
            when={visibleClips().length > 0}
            fallback={
              <div class="empty-state">
                <SfIcon name="clipboard" size={28} />
                <div style={{ "font-size": "14px", "font-weight": "600" }}>
                  {t("clip.emptyTitle")}
                </div>
                <div style={{ "font-size": "12px", color: "var(--text-muted)" }}>
                  {t("clip.emptyDesc")}
                </div>
              </div>
            }
          >
            <Show when={clipVirt.range().padTop > 0}>
              <div style={{ height: `${clipVirt.range().padTop}px` }} aria-hidden="true" />
            </Show>
            <For each={clipVirt.visibleItems()}>
              {(c) => {
                const checked = () => bulkIds().includes(c.id);
                const isSecretClip = () => c.sensitivity !== "normal" || Boolean(c.isLocked);
                const peeked = () => peekCtrl.peekedText(c.id);
                const isBlurred = () => (s.privacyBlur() || isSecretClip()) && peeked() === null;
                const isExp = () => Boolean(expandedClipIds()[c.id]);
                const isImage = () => c.type === "image" || c.type === "image_ocr";
                const rawSmartText = () => peeked() ?? c.content;
                const hexColor = () =>
                  !isBlurred() && !isImage() ? extractHexColor(rawSmartText()) : null;
                const compactIban = () =>
                  !isBlurred() && !isImage() ? stripIbanSpaces(rawSmartText()) : null;
                const phoneDigits = () =>
                  !isBlurred() && !isImage() && !compactIban()
                    ? extractDigitsOnlyPhone(rawSmartText())
                    : null;
                const canExpand = () =>
                  isImage() ||
                  c.type === "files" ||
                  clipNeedsRemoteTextResolution(c) ||
                  isSecretClip();
                const semBadge = () => getClipSemanticBadge(c);
                return (
                  <div class={`clip-list-row ${checked() ? "selected" : ""}`}>
                    <ClipThumbnail
                      clipId={c.id}
                      hasThumbnail={Boolean(c.hasThumbnail) && !c.isLocked}
                      blurred={isBlurred()}
                      variant="studio"
                    />
                    <div class="clip-row-main">
                      <div class="clip-row-title">
                        <Show when={bulkMode()}>
                          <span style={{ "margin-inline-end": "6px" }}>
                            {checked() ? "☑" : "☐"}
                          </span>
                        </Show>
                        <Show when={c.pinned}>
                          <span style={{ "margin-inline-end": "6px" }}>📌</span>
                        </Show>
                        <Show when={hexColor()}>
                          {(hex) => (
                            <span
                              class="color-swatch"
                              style={{ background: hex() }}
                              title={hex()}
                              aria-hidden="true"
                            />
                          )}
                        </Show>
                        <Show when={peeked() !== null} fallback={c.title}>
                          <span class="mono" data-testid={`peek-clip-text-${c.id}`}>
                            {peeked()}
                          </span>
                        </Show>
                        <Show when={semBadge()}>
                          {(sb) => (
                            <span class={sb().cls} style={{ "margin-inline-start": "6px" }}>
                              {t(sb().labelKey)}
                            </span>
                          )}
                        </Show>
                        <Show when={!isImage() && (c.charCount ?? 0) > 120}>
                          <span class="badge mono" style={{ "margin-inline-start": "6px" }}>
                            {t("popup.charsCount", { n: c.charCount ?? 0 })}
                          </span>
                        </Show>
                        <Show when={peeked() !== null}>
                          <span class="badge success" style={{ "margin-inline-start": "6px" }}>
                            {t("clip.peekActiveBadge", { secs: peekCtrl.remainingSecs(c.id) })}
                          </span>
                        </Show>
                      </div>
                      <div class={`clip-row-sub ${isBlurred() ? "secret-text" : ""}`}>
                        {c.preview}
                      </div>
                      {(() => {
                        if (isBlurred() || isImage() || isSecretClip()) return null;
                        const sample = resolvedClipTexts()[c.id] ?? c.content;
                        const jwt = decodeJwtLocal(sample);
                        if (jwt) {
                          return (
                            <div class="dev-inspector-card" data-testid={`clip-jwt-${c.id}`}>
                              <div>
                                <strong>JWT</strong> · {jwt.algorithm} ·{" "}
                                <span
                                  style={{
                                    color:
                                      jwt.status === "expired" ? "var(--danger)" : "var(--success)",
                                  }}
                                >
                                  {jwt.statusDetail}
                                </span>
                                {jwt.subject ? ` · sub: ${jwt.subject}` : ""}
                              </div>
                              <pre class="dev-inspector-pre">{jwt.payloadPretty}</pre>
                            </div>
                          );
                        }
                        const cron = describeCronLocal(sample);
                        if (cron) {
                          return (
                            <div class="dev-inspector-card" data-testid={`clip-cron-${c.id}`}>
                              <div>
                                <strong>CRON</strong> · {cron.summary}
                              </div>
                              <Show when={cron.nextRuns.length > 0}>
                                <div class="mono">{cron.nextRuns.join(" | ")}</div>
                              </Show>
                            </div>
                          );
                        }
                        return null;
                      })()}
                      <Show when={editingClipId() === c.id}>
                        <div class="dev-inspector-card" data-testid={`clip-edit-form-${c.id}`}>
                          <textarea
                            class="textarea"
                            rows={3}
                            style={{ "font-size": "12px" }}
                            value={editingClipText()}
                            onInput={(e) => setEditingClipText(e.currentTarget.value)}
                          />
                          <div
                            style={{ display: "flex", gap: "6px", "justify-content": "flex-end" }}
                          >
                            <button
                              type="button"
                              class="btn xs"
                              onClick={() => {
                                setEditingClipId(null);
                                setEditingClipText("");
                              }}
                            >
                              {t("common.cancel")}
                            </button>
                            <button
                              type="button"
                              class="btn xs primary"
                              data-testid={`clip-edit-save-${c.id}`}
                              disabled={!editingClipText().trim()}
                              onClick={async () => {
                                const next = editingClipText();
                                const ok = await s.updateClipText(c, next);
                                if (ok) {
                                  setResolvedClipTexts((prev) => ({ ...prev, [c.id]: next }));
                                  setEditingClipId(null);
                                  setEditingClipText("");
                                }
                              }}
                            >
                              {t("common.save")}
                            </button>
                          </div>
                        </div>
                      </Show>
                      <Show
                        when={isExp()}
                        fallback={
                          <ClipOcrSection
                            clipId={c.id}
                            contentType={c.type}
                            hasOcrText={c.hasOcrText}
                            ocrPreview={c.ocrPreview}
                            ocrIsSecret={c.ocrIsSecret}
                            ocrEntities={c.ocrEntities}
                            isLocked={c.isLocked}
                            blurred={isBlurred()}
                            onToast={s.toast}
                            onExtracted={(payload) => s.applyClipOcrState(c.id, payload)}
                            onSaveAsNote={(payload) => void s.saveClipOcrAsNote(c, payload)}
                          />
                        }
                      >
                        <ClipExpandBody
                          clip={c}
                          resolvedText={resolvedClipTexts()[c.id]}
                          peekedText={peeked()}
                          blurred={s.privacyBlur()}
                          onToast={s.toast}
                          onRetryResolve={() => resolveClipNow(c, true)}
                          onOcrExtracted={(payload) => s.applyClipOcrState(c.id, payload)}
                          onSaveOcrAsNote={(payload) => void s.saveClipOcrAsNote(c, payload)}
                        />
                      </Show>
                    </div>

                    <div
                      style={{
                        display: "flex",
                        gap: "5px",
                        "flex-shrink": "0",
                        "flex-wrap": "wrap",
                      }}
                    >
                      <Show when={canExpand()}>
                        <button
                          type="button"
                          class={`btn xs ${isExp() ? "primary" : ""}`}
                          title={isExp() ? t("popup.collapseBtn") : t("popup.expandBtn")}
                          aria-label={isExp() ? t("popup.collapseBtn") : t("popup.expandBtn")}
                          aria-expanded={isExp()}
                          onClick={() => toggleExpandedClip(c)}
                        >
                          <SfIcon name={isExp() ? "arrowUp" : "chevronDown"} size={12} />
                        </button>
                      </Show>
                      <Show
                        when={!bulkMode()}
                        fallback={
                          <button
                            type="button"
                            class={`btn xs ${checked() ? "primary" : ""}`}
                            onClick={() => toggleBulkId(c.id)}
                          >
                            {checked() ? t("clip.selectedBadge") : t("clip.selectItem")}
                          </button>
                        }
                      >
                        <Show when={isSecretClip()}>
                          <button
                            type="button"
                            class={`btn xs ${peeked() !== null ? "warn" : ""}`}
                            title={peeked() !== null ? t("clip.peekHideBtn") : t("clip.peekBtn")}
                            aria-label={
                              peeked() !== null ? t("clip.peekHideBtn") : t("clip.peekBtn")
                            }
                            onClick={() => {
                              if (s.vaultConfigured() && !s.vaultUnlocked()) {
                                s.setVaultModalOpen(true);
                                s.toast(t("clip.peekVaultLocked"));
                                return;
                              }
                              void peekCtrl.togglePeek(c.id, c.content);
                            }}
                          >
                            <SfIcon name={peeked() !== null ? "eyeOff" : "eye"} size={12} />
                            <span>
                              {peeked() !== null ? t("clip.peekHideBtn") : t("clip.peekBtn")}
                            </span>
                          </button>
                        </Show>
                        <Show when={hexColor()}>
                          {(hex) => {
                            const rgb = () => hexToRgbString(hex());
                            return (
                              <Show when={rgb()}>
                                {(rgbStr) => (
                                  <button
                                    type="button"
                                    class="btn xs"
                                    onClick={async () => {
                                      const ok = await s.copyText(rgbStr(), false);
                                      if (ok) s.toast(t("smart.rgbCopied"));
                                    }}
                                  >
                                    {t("smart.copyRgb")}
                                  </button>
                                )}
                              </Show>
                            );
                          }}
                        </Show>
                        <Show when={compactIban() && compactIban() !== rawSmartText().trim()}>
                          <button
                            type="button"
                            class="btn xs"
                            onClick={async () => {
                              const resolved =
                                peeked() ??
                                (await resolveFullClipContent(c, {
                                  onRequireVaultUnlock: () => s.setVaultModalOpen(true),
                                  onError: (msg) => s.toast(msg),
                                }));
                              if (resolved === null) return;
                              const iban = stripIbanSpaces(resolved) ?? compactIban();
                              if (!iban) return;
                              const ok = await s.copyText(iban, isSecretClip());
                              if (ok) s.toast(t("ws.ibanCopied"));
                            }}
                          >
                            {t("smart.copyPlainIban")}
                          </button>
                        </Show>
                        <Show when={phoneDigits()}>
                          {(digits) => (
                            <button
                              type="button"
                              class="btn xs"
                              onClick={async () => {
                                const resolved =
                                  peeked() ??
                                  (await resolveFullClipContent(c, {
                                    onRequireVaultUnlock: () => s.setVaultModalOpen(true),
                                    onError: (msg) => s.toast(msg),
                                  }));
                                if (resolved === null) return;
                                const nextPhone = extractDigitsOnlyPhone(resolved) ?? digits();
                                const ok = await s.copyText(nextPhone, isSecretClip());
                                if (ok) s.toast(t("smart.phoneCopied"));
                              }}
                            >
                              {t("smart.copyPhoneDigits")}
                            </button>
                          )}
                        </Show>
                        <Show when={c.tableTsv && !isBlurred()}>
                          <button
                            type="button"
                            class="btn xs"
                            onClick={async () => {
                              if (await s.copyText(c.tableTsv ?? "", false)) {
                                s.toast(t("ctx.clipCopied"));
                              }
                            }}
                          >
                            {t("popup.pasteTsvBtn")}
                          </button>
                        </Show>
                        <Show when={c.tableMarkdown && !isBlurred()}>
                          <button
                            type="button"
                            class="btn xs"
                            onClick={async () => {
                              if (await s.copyText(c.tableMarkdown ?? "", false)) {
                                s.toast(t("ctx.clipCopied"));
                              }
                            }}
                          >
                            {t("popup.pasteMdTableBtn")}
                          </button>
                        </Show>
                        <Show
                          when={
                            (c.tableTsv || c.tableMarkdown) && !isBlurred() && !isSimpleUiMode()
                          }
                        >
                          {(() => {
                            const conv = () =>
                              tableToJsonAndSql(c.tableTsv ?? c.tableMarkdown ?? "");
                            return (
                              <Show when={conv()}>
                                {(res) => (
                                  <>
                                    <button
                                      type="button"
                                      class="btn xs"
                                      data-testid={`clip-table-json-${c.id}`}
                                      onClick={async () => {
                                        if (await s.copyText(res().json, false)) {
                                          s.toast(t("ctx.clipCopied"));
                                        }
                                      }}
                                    >
                                      JSON
                                    </button>
                                    <button
                                      type="button"
                                      class="btn xs"
                                      data-testid={`clip-table-sql-${c.id}`}
                                      onClick={async () => {
                                        if (await s.copyText(res().sql, false)) {
                                          s.toast(t("ctx.clipCopied"));
                                        }
                                      }}
                                    >
                                      SQL
                                    </button>
                                  </>
                                )}
                              </Show>
                            );
                          })()}
                        </Show>
                        <Show
                          when={
                            localAiConfig().enabled &&
                            !isImage() &&
                            !isBlurred() &&
                            c.sensitivity === "normal"
                          }
                        >
                          <button
                            type="button"
                            class="btn xs"
                            data-testid={`clip-ai-sum-${c.id}`}
                            disabled={aiBusyClipId() === c.id}
                            onClick={() => void handleLocalAiClip(c, "summarize")}
                          >
                            {t("ai.summarizeBtn")}
                          </button>
                          <button
                            type="button"
                            class="btn xs"
                            disabled={aiBusyClipId() === c.id}
                            onClick={() => void handleLocalAiClip(c, "formal")}
                          >
                            {t("ai.formalBtn")}
                          </button>
                          <button
                            type="button"
                            class="btn xs"
                            disabled={aiBusyClipId() === c.id}
                            onClick={() => void handleLocalAiClip(c, "translate_en")}
                          >
                            {t("ai.translateEnBtn")}
                          </button>
                        </Show>
                        <Show when={!isBlurred() && c.sensitivity === "normal"}>
                          <button
                            type="button"
                            class="btn xs"
                            data-testid={`clip-export-desktop-${c.id}`}
                            onClick={async () => {
                              try {
                                const path = await storageExportClipToDesktop(c.id);
                                s.toast(t("clip.exportedDesktopToast", { path }));
                              } catch (err) {
                                s.toast(formatIpcError(err));
                              }
                            }}
                          >
                            {t("clip.exportDesktopBtn")}
                          </button>
                        </Show>
                        <Show when={isImage() && !isBlurred()}>
                          <button
                            type="button"
                            class="btn xs"
                            data-testid={`clip-redact-${c.id}`}
                            onClick={() => setRedactClipId(c.id)}
                          >
                            {t("redact.openBtn")}
                          </button>
                          <button
                            type="button"
                            class="btn xs"
                            data-testid={`clip-img-qr-${c.id}`}
                            onClick={async () => {
                              try {
                                const raw = await qrDecodeFromClipboardImage(c.id);
                                const parsed = parseDecodedQrKind(raw);
                                await s.copyText(parsed.raw, false);
                                s.toast(t("qr.decodedToast", { summary: parsed.summary }));
                              } catch (err) {
                                s.toast(formatIpcError(err));
                              }
                            }}
                          >
                            <SfIcon name="qr" size={11} />
                            <span>{t("qr.decodeBtn")}</span>
                          </button>
                        </Show>
                        <Show when={!isImage() && !isSecretClip() && !isBlurred()}>
                          <button
                            type="button"
                            class="btn xs"
                            data-testid={`clip-qr-share-${c.id}`}
                            onClick={async () => {
                              const resolved =
                                resolvedClipTexts()[c.id] ??
                                (await resolveFullClipContent(c, {
                                  onRequireVaultUnlock: () => s.setVaultModalOpen(true),
                                  onError: (msg) => s.toast(msg),
                                }));
                              if (!resolved) return;
                              setQrModalPayload({ title: c.title, payload: resolved });
                            }}
                          >
                            <SfIcon name="qr" size={11} />
                            <span>QR</span>
                          </button>
                        </Show>
                        <Show when={c.type === "files"}>
                          <button
                            type="button"
                            class="btn xs"
                            onClick={() =>
                              void copyResolvedClipFilePaths(c, {
                                resolvedText: resolvedClipTexts()[c.id] ?? undefined,
                                copyFn: (text) => s.copyText(text, false),
                                onRequireVaultUnlock: () => s.setVaultModalOpen(true),
                                onError: (msg) => s.toast(msg),
                                onResolved: (full) =>
                                  setResolvedClipTexts((prev) => ({ ...prev, [c.id]: full })),
                                onCopied: () => s.toast(t("clip.pathsCopiedToast")),
                              })
                            }
                          >
                            {t("clip.copyPathsBtn")}
                          </button>
                        </Show>
                        <Show when={/^https?:\/\//i.test(peeked() ?? c.content)}>
                          <button
                            type="button"
                            class="btn xs"
                            onClick={async () => {
                              const sensitive = isSecretClip();
                              const resolved =
                                peeked() ??
                                (await resolveFullClipContent(c, {
                                  onRequireVaultUnlock: () => s.setVaultModalOpen(true),
                                  onError: (msg) => s.toast(msg),
                                }));
                              if (resolved === null) return;
                              const ok = await s.copyText(stripUtm(resolved), sensitive);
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
                        <Show when={!isImage() && c.type !== "files" && !isBlurred()}>
                          <button
                            type="button"
                            class={`btn xs ${editingClipId() === c.id ? "primary" : ""}`}
                            data-testid={`clip-edit-${c.id}`}
                            onClick={async () => {
                              if (editingClipId() === c.id) {
                                setEditingClipId(null);
                                return;
                              }
                              const resolved =
                                peeked() ??
                                resolvedClipTexts()[c.id] ??
                                (await resolveFullClipContent(c, {
                                  onRequireVaultUnlock: () => s.setVaultModalOpen(true),
                                  onError: (msg) => s.toast(msg),
                                }));
                              if (resolved === null) return;
                              setEditingClipId(c.id);
                              setEditingClipText(resolved);
                            }}
                          >
                            {t("clip.editTextBtn")}
                          </button>
                        </Show>
                        <button
                          type="button"
                          class="btn xs primary"
                          onClick={() => void s.copyClip(c)}
                        >
                          {t("common.copy")}
                        </button>
                        <button
                          type="button"
                          class="btn xs warn"
                          data-testid={`clip-burn-${c.id}`}
                          onClick={() => void s.burnPasteClip(c)}
                        >
                          {t("clip.burnPasteBtn")}
                        </button>
                        <button
                          type="button"
                          class={`btn xs ${c.pinned ? "success" : ""}`}
                          onClick={() => void s.toggleClipPin(c)}
                        >
                          {c.pinned ? t("common.pinned") : t("common.pin")}
                        </button>
                        <button
                          type="button"
                          class="btn xs"
                          onClick={() => void s.saveClipAsNote(c)}
                        >
                          {t("clip.addToNote")}
                        </button>
                        <button
                          type="button"
                          class="btn xs danger"
                          onClick={() => void s.deleteSingleClip(c)}
                        >
                          {t("common.delete")}
                        </button>
                      </Show>
                    </div>
                  </div>
                );
              }}
            </For>
            <Show when={clipVirt.range().padBottom > 0}>
              <div style={{ height: `${clipVirt.range().padBottom}px` }} aria-hidden="true" />
            </Show>
            <Show when={visibleClips().length > displayLimit() || s.canLoadMoreClips()}>
              <button
                type="button"
                class="btn sm"
                style={{ width: "100%" }}
                onClick={async () => {
                  const nextLim = displayLimit() + 50;
                  setDisplayLimit(nextLim);
                  if (nextLim > visibleClips().length && s.canLoadMoreClips()) {
                    await s.loadMoreClips();
                  }
                }}
              >
                {t("clip.loadMore", {
                  n: Math.max(
                    visibleClips().length - displayLimit(),
                    !filterQ().trim() && kindFilter() === "all" && s.storageDiag()
                      ? Math.min(s.storageMaxItems(), s.storageDiag()?.clipboardCount ?? 0) -
                          displayLimit()
                      : 0,
                  ),
                })}
              </button>
            </Show>
          </Show>
        </div>
      </div>

      <QrModal
        open={Boolean(qrModalPayload())}
        title={qrModalPayload()?.title}
        payload={qrModalPayload()?.payload ?? ""}
        onClose={() => setQrModalPayload(null)}
        onToast={s.toast}
      />

      <ImageRedactModal
        open={Boolean(redactClipId())}
        clipId={redactClipId()}
        onClose={() => setRedactClipId(null)}
        onSaved={() => void s.hydrateFromBackend()}
        onToast={s.toast}
      />
    </main>
  );
}
