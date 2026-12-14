import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { createEffect, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { SfIcon } from "../components/icons/Icons";
import { t } from "../lib/i18n";
import {
  formatIpcError,
  isTauriRuntime,
  type TotpLiveRecord,
  totpCopyCode,
  totpDelete,
  totpImportFromClipboardQr,
  totpImportFromImageBytes,
  totpImportFromScreenSnip,
  totpImportText,
  totpListLive,
} from "../lib/ipc";
import { useStudio } from "./StudioContext";

export function TotpView() {
  const s = useStudio();
  const inTauri = isTauriRuntime();

  const [records, setRecords] = createSignal<TotpLiveRecord[]>([]);
  const [busy, setBusy] = createSignal(false);
  const [rawInput, setRawInput] = createSignal("");
  const [issuerInput, setIssuerInput] = createSignal("");
  const [accountInput, setAccountInput] = createSignal("");
  const [pendingDeleteId, setPendingDeleteId] = createSignal<string | null>(null);

  let fileInputEl: HTMLInputElement | undefined;

  const refreshTotps = async () => {
    try {
      const rows = await totpListLive();
      setRecords(Array.isArray(rows) ? rows : []);
    } catch {
      // keep current state on transient error
    }
  };

  onMount(() => {
    const unlisteners: UnlistenFn[] = [];
    if (inTauri) {
      void listen("panom://totp-updated", () => {
        void refreshTotps();
      }).then((fn) => unlisteners.push(fn));
    }
    onCleanup(() => {
      for (const fn of unlisteners) fn();
    });
  });

  createEffect(() => {
    const unlocked = s.vaultUnlocked() || !s.vaultConfigured();
    if (!unlocked) {
      setRecords([]);
      return;
    }
    void refreshTotps();

    const timer = setInterval(() => {
      let needsSync = false;
      setRecords((prev) =>
        prev.map((item) => {
          const nextRem = item.remainingSecs - 1;
          if (nextRem <= 0) {
            needsSync = true;
            return { ...item, remainingSecs: 0 };
          }
          return { ...item, remainingSecs: nextRem };
        }),
      );
      if (needsSync) {
        void refreshTotps();
      }
    }, 1000);
    onCleanup(() => clearInterval(timer));
  });

  const handleImportResult = async (loader: () => Promise<string[]>) => {
    if (busy()) return;
    setBusy(true);
    try {
      const ids = await loader();
      if (ids.length > 0) {
        await refreshTotps();
        s.toast(t("totp.importedToast", { n: ids.length }));
      }
    } catch (e) {
      s.toast(formatIpcError(e));
    } finally {
      setBusy(false);
    }
  };

  const handleManualAdd = async (ev: Event) => {
    ev.preventDefault();
    const raw = rawInput().trim();
    if (!raw) return;
    await handleImportResult(() =>
      totpImportText(raw, issuerInput().trim() || undefined, accountInput().trim() || undefined),
    );
    setRawInput("");
    setIssuerInput("");
    setAccountInput("");
  };

  const handleFileChange = async (ev: Event) => {
    const input = ev.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    input.value = "";
    if (!file) return;
    const buf = await file.arrayBuffer();
    await handleImportResult(() => totpImportFromImageBytes(new Uint8Array(buf)));
  };

  const handleCopy = async (rec: TotpLiveRecord) => {
    try {
      const secs = await totpCopyCode(rec.id);
      s.toast(t("totp.copiedToast", { secs }));
    } catch (e) {
      s.toast(formatIpcError(e));
    }
  };

  const handleDelete = async (id: string) => {
    try {
      await totpDelete(id);
      setPendingDeleteId(null);
      setRecords((prev) => prev.filter((r) => r.id !== id));
      s.toast(t("totp.deletedToast"));
    } catch (e) {
      s.toast(formatIpcError(e));
    }
  };

  const lockedGate = () => s.vaultConfigured() && !s.vaultUnlocked();

  return (
    <main class="workspace-pane" aria-label={t("totp.aria")}>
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
          <strong style={{ "font-size": "14px" }}>{t("totp.title")}</strong>
          <span class="badge">{records().length}</span>
        </div>

        <Show when={!lockedGate()}>
          <div class="toolbar-group">
            <button
              type="button"
              class="btn xs"
              disabled={busy()}
              onClick={() => void handleImportResult(() => totpImportFromClipboardQr())}
            >
              <SfIcon name="clipboard" size={12} />
              <span>{t("totp.importClipboardBtn")}</span>
            </button>
            <button
              type="button"
              class="btn xs primary"
              disabled={busy()}
              onClick={() => void handleImportResult(() => totpImportFromScreenSnip())}
            >
              <SfIcon name="qr" size={12} />
              <span>{t("totp.importScreenBtn")}</span>
            </button>
            <button
              type="button"
              class="btn xs"
              disabled={busy()}
              onClick={() => fileInputEl?.click()}
            >
              <span>{t("totp.importFileBtn")}</span>
            </button>
            <input
              ref={fileInputEl}
              type="file"
              accept="image/*"
              style={{ display: "none" }}
              onChange={(e) => void handleFileChange(e)}
            />
          </div>
        </Show>
      </header>

      <div class="pane-scroll">
        <div class="view-container">
          <Show
            when={!lockedGate()}
            fallback={
              <div class="empty-state">
                <SfIcon name="lock" size={28} />
                <div style={{ "font-weight": "600" }}>{t("totp.lockedTitle")}</div>
                <div style={{ "font-size": "var(--fs-sm)" }}>{t("totp.lockedDesc")}</div>
                <button
                  type="button"
                  class="btn sm primary"
                  onClick={() => s.setVaultModalOpen(true)}
                >
                  {t("modal.unlockBtn")}
                </button>
              </div>
            }
          >
            <form class="totp-add-form" onSubmit={(e) => void handleManualAdd(e)}>
              <input
                class="input mono"
                placeholder={t("totp.manualUriPlaceholder")}
                value={rawInput()}
                onInput={(e) => setRawInput(e.currentTarget.value)}
              />
              <div class="totp-add-row">
                <input
                  class="input"
                  placeholder={t("totp.manualIssuerPlaceholder")}
                  value={issuerInput()}
                  onInput={(e) => setIssuerInput(e.currentTarget.value)}
                />
                <input
                  class="input"
                  placeholder={t("totp.manualAccountPlaceholder")}
                  value={accountInput()}
                  onInput={(e) => setAccountInput(e.currentTarget.value)}
                />
                <button
                  type="submit"
                  class="btn sm primary"
                  disabled={busy() || !rawInput().trim()}
                >
                  {t("totp.manualAddBtn")}
                </button>
              </div>
            </form>

            <Show
              when={records().length > 0}
              fallback={
                <div class="empty-state">
                  <SfIcon name="key" size={26} />
                  <div style={{ "font-weight": "600" }}>{t("totp.emptyTitle")}</div>
                  <div style={{ "font-size": "var(--fs-sm)" }}>{t("totp.emptyDesc")}</div>
                </div>
              }
            >
              <div class="totp-grid">
                <For each={records()}>
                  {(rec) => {
                    const expiring = () => rec.remainingSecs <= 5;
                    const pct = () =>
                      Math.max(
                        0,
                        Math.min(100, (rec.remainingSecs / Math.max(1, rec.period)) * 100),
                      );
                    return (
                      <article class={`totp-card ${expiring() ? "expiring" : ""}`}>
                        <div class="row-between">
                          <div style={{ "min-width": "0" }}>
                            <div class="totp-issuer">{rec.issuer || "TOTP"}</div>
                            <div class="totp-account">{rec.accountName}</div>
                          </div>
                          <span class={`badge mono ${expiring() ? "warn" : ""}`}>
                            {expiring() ? `${t("totp.expiringBadge")} · ` : ""}
                            {rec.remainingSecs}s
                          </span>
                        </div>

                        <div class="row-between" style={{ "margin-top": "8px" }}>
                          <span
                            class={`totp-code mono ${s.privacyBlur() || rec.isLocked ? "secret-text" : ""}`}
                          >
                            {rec.isLocked ? "••••••" : rec.code}
                          </span>
                          <div style={{ display: "flex", gap: "4px" }}>
                            <button
                              type="button"
                              class="btn xs primary"
                              disabled={rec.isLocked}
                              onClick={() => void handleCopy(rec)}
                            >
                              {t("common.copy")}
                            </button>
                            <Show
                              when={pendingDeleteId() === rec.id}
                              fallback={
                                <button
                                  type="button"
                                  class="btn xs danger"
                                  aria-label={t("common.delete")}
                                  onClick={() => setPendingDeleteId(rec.id)}
                                >
                                  <SfIcon name="trash" size={12} />
                                </button>
                              }
                            >
                              <button
                                type="button"
                                class="btn xs danger"
                                onClick={() => void handleDelete(rec.id)}
                              >
                                {t("common.delete")}
                              </button>
                              <button
                                type="button"
                                class="btn xs"
                                onClick={() => setPendingDeleteId(null)}
                              >
                                {t("common.cancel")}
                              </button>
                            </Show>
                          </div>
                        </div>

                        <div class="totp-progress-track">
                          <div
                            class={`totp-progress-fill ${expiring() ? "expiring" : ""}`}
                            style={{ width: `${pct()}%` }}
                          />
                        </div>
                      </article>
                    );
                  }}
                </For>
              </div>
            </Show>
          </Show>
        </div>
      </div>
    </main>
  );
}
