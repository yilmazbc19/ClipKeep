import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { createSignal, onCleanup, onMount, Show } from "solid-js";
import { t } from "../lib/i18n";
import {
  formatIpcError,
  isTauriRuntime,
  type PendingUpdateInfo,
  systemDismissPendingUpdate,
  systemDownloadAndInstallUpdate,
  systemGetPendingUpdate,
  type UpdateProgressEvent,
} from "../lib/ipc";
import { SfIcon } from "./icons/Icons";

export interface UpdateModalProps {
  preferTarget: "popup" | "studio";
}

function formatMb(bytes: number): string {
  if (!bytes || bytes <= 0) return "0.0 MB";
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function UpdateModal(props: UpdateModalProps) {
  const [info, setInfo] = createSignal<PendingUpdateInfo | null>(null);
  const [progress, setProgress] = createSignal<UpdateProgressEvent | null>(null);
  const [busy, setBusy] = createSignal(false);
  const [errMsg, setErrMsg] = createSignal("");

  onMount(() => {
    if (!isTauriRuntime()) return;
    let active = true;
    const unlisteners: UnlistenFn[] = [];

    void systemGetPendingUpdate()
      .then((pending) => {
        if (active && pending) setInfo(pending);
      })
      .catch(() => {});

    void listen<PendingUpdateInfo>("panom://update-available", (ev) => {
      if (active && ev.payload) {
        setErrMsg("");
        setProgress(null);
        setBusy(false);
        setInfo(ev.payload);
      }
    }).then((fn) => unlisteners.push(fn));

    void listen<UpdateProgressEvent>("panom://update-progress", (ev) => {
      if (!active || !ev.payload) return;
      setProgress(ev.payload);
      if (ev.payload.stage === "error") {
        setBusy(false);
        setErrMsg(ev.payload.message || t("update.errorGeneric"));
      }
    }).then((fn) => unlisteners.push(fn));

    onCleanup(() => {
      active = false;
      for (const fn of unlisteners) fn();
    });
  });

  const handleInstall = async () => {
    if (busy()) return;
    setBusy(true);
    setErrMsg("");
    setProgress({
      stage: "downloading",
      downloadedBytes: 0,
      totalBytes: info()?.assetSizeBytes ?? 0,
      percent: 0,
      version: info()?.latestVersion ?? "",
      message: null,
    });
    try {
      await systemDownloadAndInstallUpdate(props.preferTarget);
    } catch (e) {
      setBusy(false);
      setErrMsg(formatIpcError(e));
    }
  };

  const handleDismiss = async () => {
    if (busy()) return;
    const ver = info()?.latestVersion;
    setInfo(null);
    await systemDismissPendingUpdate(ver).catch(() => {});
  };

  const stageLabel = () => {
    const st = progress()?.stage;
    if (st === "verifying") return t("update.stageVerifying");
    if (st === "installing") return t("update.stageInstalling");
    if (st === "relaunching") return t("update.stageRelaunching");
    return t("update.stageDownloading");
  };

  return (
    <Show when={info()}>
      {(upd) => (
        <dialog
          open
          class="modal-backdrop"
          data-testid="update-modal"
          aria-label={t("update.modalTitle")}
          style={{
            "z-index": "9999",
            background: "rgba(6, 10, 20, 0.68)",
            "backdrop-filter": "blur(8px)",
          }}
        >
          <div
            class="modal-dialog"
            style={{
              "max-width": props.preferTarget === "popup" ? "360px" : "440px",
              width: "92vw",
              padding: "18px",
              "border-radius": "16px",
              background:
                "linear-gradient(145deg, var(--bg-panel, #111827) 0%, var(--bg-elevated, #0b1220) 100%)",
              border: "1px solid rgba(99, 102, 241, 0.35)",
              "box-shadow": "0 24px 60px rgba(0, 0, 0, 0.55), 0 0 32px rgba(59, 130, 246, 0.16)",
              display: "flex",
              "flex-direction": "column",
              gap: "12px",
            }}
          >
            <div style={{ display: "flex", "align-items": "center", gap: "12px" }}>
              <div
                style={{
                  width: "40px",
                  height: "40px",
                  "border-radius": "12px",
                  background: "linear-gradient(135deg, #3b82f6 0%, #8b5cf6 100%)",
                  display: "flex",
                  "align-items": "center",
                  "justify-content": "center",
                  color: "#fff",
                  "flex-shrink": "0",
                  "box-shadow": "0 8px 20px rgba(59, 130, 246, 0.35)",
                }}
              >
                <SfIcon name="sparkles" size={20} />
              </div>
              <div style={{ flex: 1, "min-width": 0 }}>
                <div
                  style={{
                    "font-size": "15px",
                    "font-weight": "700",
                    color: "var(--text-primary)",
                  }}
                >
                  {t("update.modalTitle")}
                </div>
                <div
                  style={{ "font-size": "12px", color: "var(--text-muted)", "margin-top": "2px" }}
                >
                  {t("update.versionTransition", {
                    current: `v${upd().currentVersion}`,
                    latest: `v${upd().latestVersion}`,
                  })}
                  {upd().assetSizeBytes > 0 ? ` · ${formatMb(upd().assetSizeBytes)}` : ""}
                </div>
              </div>
              <Show when={!busy()}>
                <button
                  type="button"
                  class="btn-icon"
                  aria-label={t("common.close")}
                  onClick={() => void handleDismiss()}
                >
                  <SfIcon name="closeX" size={14} />
                </button>
              </Show>
            </div>

            <Show when={upd().releaseNotes.trim().length > 0 && !progress()}>
              <div
                style={{
                  "max-height": "120px",
                  "overflow-y": "auto",
                  padding: "10px 12px",
                  "border-radius": "10px",
                  background: "rgba(255, 255, 255, 0.04)",
                  border: "1px solid rgba(255, 255, 255, 0.08)",
                  "font-size": "12px",
                  "line-height": "1.5",
                  color: "var(--text-secondary, var(--text-muted))",
                  "white-space": "pre-wrap",
                }}
              >
                {upd().releaseNotes.trim().slice(0, 600)}
              </div>
            </Show>

            <Show when={progress()}>
              {(pr) => (
                <div
                  style={{
                    padding: "12px",
                    "border-radius": "12px",
                    background: "rgba(59, 130, 246, 0.08)",
                    border: "1px solid rgba(59, 130, 246, 0.25)",
                    display: "flex",
                    "flex-direction": "column",
                    gap: "8px",
                  }}
                >
                  <div
                    style={{
                      display: "flex",
                      "justify-content": "space-between",
                      "align-items": "center",
                      "font-size": "12px",
                      "font-weight": "600",
                    }}
                  >
                    <span>{stageLabel()}</span>
                    <span class="mono">{pr().percent}%</span>
                  </div>
                  <div
                    style={{
                      width: "100%",
                      height: "8px",
                      "border-radius": "999px",
                      background: "rgba(255, 255, 255, 0.1)",
                      overflow: "hidden",
                    }}
                  >
                    <div
                      style={{
                        width: `${Math.max(4, pr().percent)}%`,
                        height: "100%",
                        "border-radius": "999px",
                        background: "linear-gradient(90deg, #3b82f6 0%, #8b5cf6 50%, #22c55e 100%)",
                        transition: "width 140ms ease-out",
                      }}
                    />
                  </div>
                  <Show when={pr().stage === "downloading" && pr().totalBytes > 0}>
                    <div
                      class="mono"
                      style={{
                        "font-size": "11px",
                        color: "var(--text-muted)",
                        "text-align": "right",
                      }}
                    >
                      {formatMb(pr().downloadedBytes)} / {formatMb(pr().totalBytes)}
                    </div>
                  </Show>
                </div>
              )}
            </Show>

            <Show when={errMsg()}>
              <div
                style={{
                  padding: "8px 10px",
                  "border-radius": "8px",
                  background: "rgba(239, 68, 68, 0.14)",
                  color: "var(--danger, #ef4444)",
                  "font-size": "12px",
                }}
              >
                {errMsg()}
              </div>
            </Show>

            <div
              style={{
                display: "flex",
                "justify-content": "flex-end",
                gap: "8px",
                "margin-top": "2px",
              }}
            >
              <Show when={!busy()}>
                <button type="button" class="btn sm" onClick={() => void handleDismiss()}>
                  {t("update.laterBtn")}
                </button>
              </Show>
              <button
                type="button"
                class="btn sm primary"
                data-testid="update-install-now-btn"
                disabled={busy()}
                style={{
                  background: "linear-gradient(135deg, #3b82f6 0%, #6366f1 100%)",
                  border: "none",
                  padding: "6px 16px",
                  "font-weight": "600",
                }}
                onClick={() => void handleInstall()}
              >
                {busy() ? stageLabel() : t("update.updateNowBtn")}
              </button>
            </div>
          </div>
        </dialog>
      )}
    </Show>
  );
}
