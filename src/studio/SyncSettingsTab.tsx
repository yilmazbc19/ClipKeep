import { createSignal, For, onMount, Show } from "solid-js";
import { SfIcon } from "../components/icons/Icons";
import { t } from "../lib/i18n";
import {
  type DiscoveredLanPeer,
  formatIpcError,
  type SyncConfig,
  type SyncPeerRecord,
  type SyncTelemetrySnapshot,
  syncConnectPeer,
  syncDeletePeer,
  syncDisconnect,
  syncDiscoverLanPeers,
  syncGetState,
  syncListPeers,
  syncPairAndConnect,
  syncPairFromClipboardQr,
  syncUpdateConfig,
} from "../lib/ipc";
import { useStudio } from "./StudioContext";

export function SyncSettingsTab() {
  const s = useStudio();
  const [telemetry, setTelemetry] = createSignal<SyncTelemetrySnapshot | null>(null);
  const [peers, setPeers] = createSignal<SyncPeerRecord[]>([]);
  const [lanPeers, setLanPeers] = createSignal<DiscoveredLanPeer[]>([]);
  const [scanning, setScanning] = createSignal(false);
  const [pairingRaw, setPairingRaw] = createSignal("");
  const [pairingPin, setPairingPin] = createSignal("");
  const [pairingName, setPairingName] = createSignal("");
  const [protectWithVault, setProtectWithVault] = createSignal(false);
  const [busy, setBusy] = createSignal(false);
  const [deviceNameDraft, setDeviceNameDraft] = createSignal("");

  const refreshSync = async () => {
    try {
      const [st, peerList] = await Promise.all([syncGetState(), syncListPeers()]);
      setTelemetry(st);
      setPeers(peerList);
      setDeviceNameDraft(st.config.deviceName);
    } catch (e) {
      s.toast(formatIpcError(e));
    }
  };

  onMount(() => {
    void refreshSync();
  });

  const patchConfig = async (patch: Partial<SyncConfig>) => {
    const cur = telemetry()?.config;
    if (!cur) return;
    const next: SyncConfig = { ...cur, ...patch };
    try {
      const updated = await syncUpdateConfig(next);
      setTelemetry(updated);
      setDeviceNameDraft(updated.config.deviceName);
      s.toast(t("settings.savedToast"));
    } catch (e) {
      s.toast(formatIpcError(e));
    }
  };

  const handleScanLan = async () => {
    if (scanning()) return;
    setScanning(true);
    try {
      const found = await syncDiscoverLanPeers();
      setLanPeers(found);
      if (found.length === 0) {
        s.toast(t("sync.noLanPeers"));
      }
    } catch (e) {
      s.toast(formatIpcError(e));
    } finally {
      setScanning(false);
    }
  };

  const handlePairManual = async () => {
    const raw = pairingRaw().trim();
    if (!raw || busy()) return;
    setBusy(true);
    try {
      const res = await syncPairAndConnect({
        rawInput: raw,
        name: pairingName().trim() || null,
        pin: pairingPin().trim() || null,
        protectWithVault: protectWithVault(),
        autoConnect: true,
      });
      setTelemetry(res.telemetry);
      setPairingRaw("");
      setPairingPin("");
      setPairingName("");
      await refreshSync();
      s.toast(
        res.connectError
          ? t("sync.pairedWithWarn", { err: res.connectError })
          : t("sync.pairedSuccess"),
      );
    } catch (e) {
      s.toast(formatIpcError(e));
    } finally {
      setBusy(false);
    }
  };

  const handlePairClipboard = async () => {
    if (busy()) return;
    setBusy(true);
    try {
      const res = await syncPairFromClipboardQr({
        protectWithVault: protectWithVault(),
        autoConnect: true,
      });
      setTelemetry(res.telemetry);
      await refreshSync();
      s.toast(t("sync.pairedSuccess"));
    } catch (e) {
      s.toast(formatIpcError(e));
    } finally {
      setBusy(false);
    }
  };

  const handleConnectPeer = async (peerId: string) => {
    setBusy(true);
    try {
      const st = await syncConnectPeer(peerId);
      setTelemetry(st);
      await refreshSync();
      s.toast(t("sync.connectedToast"));
    } catch (e) {
      s.toast(formatIpcError(e));
    } finally {
      setBusy(false);
    }
  };

  const handleDisconnect = async () => {
    setBusy(true);
    try {
      const st = await syncDisconnect();
      setTelemetry(st);
      s.toast(t("sync.disconnectedToast"));
    } catch (e) {
      s.toast(formatIpcError(e));
    } finally {
      setBusy(false);
    }
  };

  const handleDeletePeer = async (peerId: string) => {
    setBusy(true);
    try {
      await syncDeletePeer(peerId);
      await refreshSync();
      s.toast(t("sync.peerDeletedToast"));
    } catch (e) {
      s.toast(formatIpcError(e));
    } finally {
      setBusy(false);
    }
  };

  const statusColor = () => {
    const st = telemetry()?.status;
    if (st === "connectedLan" || st === "connectedCloud") return "var(--accent-green, #22c55e)";
    if (st === "connecting" || st === "reconnecting") return "var(--accent-amber, #f59e0b)";
    return "var(--text-muted)";
  };

  return (
    <div>
      <h3 class="settings-group-title">{t("sync.groupStatus")}</h3>
      <div class="settings-group">
        <div class="setting-row">
          <div class="setting-info">
            <span
              class="setting-label"
              style={{ display: "flex", "align-items": "center", gap: "8px" }}
            >
              <span
                style={{
                  width: "8px",
                  height: "8px",
                  "border-radius": "999px",
                  background: statusColor(),
                  display: "inline-block",
                }}
              />
              {telemetry()?.activePeerName
                ? t("sync.connectedTo", { name: telemetry()?.activePeerName ?? "" })
                : t("sync.statusDisconnected")}
            </span>
            <span class="setting-desc">
              {t("sync.statsSummary", {
                sent: telemetry()?.sentClipboardCount ?? 0,
                received: telemetry()?.receivedClipboardCount ?? 0,
              })}
            </span>
            <Show when={telemetry()?.lastError}>
              <span class="setting-desc" style={{ color: "var(--accent-red, #ef4444)" }}>
                {telemetry()?.lastError}
              </span>
            </Show>
          </div>
          <div style={{ display: "flex", gap: "6px" }}>
            <Show when={telemetry()?.activePeerId}>
              <button
                type="button"
                class="btn xs"
                disabled={busy()}
                onClick={() => void handleDisconnect()}
              >
                {t("sync.disconnectBtn")}
              </button>
            </Show>
            <button type="button" class="btn xs" onClick={() => void refreshSync()}>
              {t("sync.refreshBtn")}
            </button>
          </div>
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <span class="setting-label">{t("sync.enabledLabel")}</span>
            <span class="setting-desc">{t("sync.enabledDesc")}</span>
          </div>
          <input
            type="checkbox"
            checked={telemetry()?.config.enabled ?? false}
            onChange={(e) => void patchConfig({ enabled: e.currentTarget.checked })}
          />
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <span class="setting-label">{t("sync.autoSyncLabel")}</span>
            <span class="setting-desc">{t("sync.autoSyncDesc")}</span>
          </div>
          <input
            type="checkbox"
            checked={telemetry()?.config.autoSyncClipboard ?? false}
            onChange={(e) => void patchConfig({ autoSyncClipboard: e.currentTarget.checked })}
          />
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <span class="setting-label">{t("sync.autoWriteLabel")}</span>
            <span class="setting-desc">{t("sync.autoWriteDesc")}</span>
          </div>
          <input
            type="checkbox"
            checked={telemetry()?.config.autoWriteIncomingClipboard ?? false}
            onChange={(e) =>
              void patchConfig({ autoWriteIncomingClipboard: e.currentTarget.checked })
            }
          />
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <span class="setting-label">{t("sync.preferLanLabel")}</span>
            <span class="setting-desc">{t("sync.preferLanDesc")}</span>
          </div>
          <input
            type="checkbox"
            checked={telemetry()?.config.preferLanOverCloud ?? true}
            onChange={(e) => void patchConfig({ preferLanOverCloud: e.currentTarget.checked })}
          />
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <span class="setting-label">{t("sync.deviceNameLabel")}</span>
            <span class="setting-desc">{t("sync.deviceNameDesc")}</span>
          </div>
          <div style={{ display: "flex", gap: "6px" }}>
            <input
              type="text"
              class="input"
              style={{ width: "160px" }}
              value={deviceNameDraft()}
              onInput={(e) => setDeviceNameDraft(e.currentTarget.value)}
            />
            <button
              type="button"
              class="btn xs primary"
              onClick={() =>
                void patchConfig({ deviceName: deviceNameDraft().trim() || "ClipKeep" })
              }
            >
              {t("common.save")}
            </button>
          </div>
        </div>
      </div>

      <h3 class="settings-group-title">{t("sync.groupPair")}</h3>
      <div class="settings-group">
        <div class="setting-stack">
          <div
            style={{
              display: "flex",
              "justify-content": "space-between",
              "align-items": "center",
              gap: "8px",
            }}
          >
            <span class="setting-desc">{t("sync.pairDesc")}</span>
            <div style={{ display: "flex", gap: "6px" }}>
              <button
                type="button"
                class="btn xs"
                disabled={scanning()}
                onClick={() => void handleScanLan()}
              >
                <SfIcon name="search" size={12} />
                <span>{scanning() ? t("sync.scanningBtn") : t("sync.scanLanBtn")}</span>
              </button>
              <button
                type="button"
                class="btn xs"
                disabled={busy()}
                onClick={() => void handlePairClipboard()}
              >
                <SfIcon name="qr" size={12} />
                <span>{t("sync.pairClipboardBtn")}</span>
              </button>
            </div>
          </div>

          <Show when={lanPeers().length > 0}>
            <div
              style={{
                display: "flex",
                "flex-direction": "column",
                gap: "6px",
                "margin-top": "6px",
              }}
            >
              <For each={lanPeers()}>
                {(lp) => (
                  <div
                    class="setting-row"
                    style={{
                      padding: "8px 10px",
                      "border-radius": "8px",
                      background: "var(--bg-subtle, rgba(255,255,255,0.04))",
                    }}
                  >
                    <div class="setting-info">
                      <span class="setting-label">{lp.instanceName || lp.hostName}</span>
                      <span class="setting-desc mono">{lp.endpointUrl}</span>
                    </div>
                    <button
                      type="button"
                      class="btn xs primary"
                      onClick={() => {
                        setPairingRaw(lp.endpointUrl);
                        setPairingName(lp.instanceName || lp.hostName);
                      }}
                    >
                      {t("sync.useDiscoveredBtn")}
                    </button>
                  </div>
                )}
              </For>
            </div>
          </Show>

          <div style={{ display: "flex", gap: "6px", "flex-wrap": "wrap", "margin-top": "6px" }}>
            <input
              type="text"
              class="input"
              style={{ flex: "1 1 220px" }}
              placeholder={t("sync.pairInputPlaceholder")}
              value={pairingRaw()}
              onInput={(e) => setPairingRaw(e.currentTarget.value)}
            />
            <input
              type="text"
              class="input"
              style={{ width: "120px" }}
              placeholder={t("sync.pairNamePlaceholder")}
              value={pairingName()}
              onInput={(e) => setPairingName(e.currentTarget.value)}
            />
            <input
              type="password"
              class="input"
              style={{ width: "90px" }}
              placeholder={t("sync.pairPinPlaceholder")}
              value={pairingPin()}
              onInput={(e) => setPairingPin(e.currentTarget.value)}
            />
            <button
              type="button"
              class="btn xs primary"
              disabled={busy() || !pairingRaw().trim()}
              onClick={() => void handlePairManual()}
            >
              {t("sync.pairConnectBtn")}
            </button>
          </div>
          <label
            style={{
              display: "flex",
              "align-items": "center",
              gap: "6px",
              "font-size": "12px",
              color: "var(--text-muted)",
            }}
          >
            <input
              type="checkbox"
              checked={protectWithVault()}
              onChange={(e) => setProtectWithVault(e.currentTarget.checked)}
            />
            <span>{t("sync.protectVaultLabel")}</span>
          </label>
        </div>
      </div>

      <h3 class="settings-group-title">{t("sync.groupPeers")}</h3>
      <div class="settings-group">
        <Show
          when={peers().length > 0}
          fallback={
            <div class="setting-row">
              <span class="setting-desc">{t("sync.noPeers")}</span>
            </div>
          }
        >
          <For each={peers()}>
            {(peer) => (
              <div class="setting-row">
                <div class="setting-info">
                  <span class="setting-label">
                    {peer.name}
                    {telemetry()?.activePeerId === peer.id ? " ★" : ""}
                  </span>
                  <span class="setting-desc mono">
                    {peer.transportKind} · {peer.endpointUrl}
                  </span>
                </div>
                <div style={{ display: "flex", gap: "6px" }}>
                  <Show when={telemetry()?.activePeerId !== peer.id}>
                    <button
                      type="button"
                      class="btn xs primary"
                      disabled={busy()}
                      onClick={() => void handleConnectPeer(peer.id)}
                    >
                      {t("sync.connectBtn")}
                    </button>
                  </Show>
                  <button
                    type="button"
                    class="btn xs danger"
                    disabled={busy()}
                    onClick={() => void handleDeletePeer(peer.id)}
                  >
                    <SfIcon name="trash" size={12} />
                  </button>
                </div>
              </div>
            )}
          </For>
        </Show>
      </div>
    </div>
  );
}
