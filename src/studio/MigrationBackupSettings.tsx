import { createSignal, onMount, Show } from "solid-js";
import { activeLanguageInfo, t } from "../lib/i18n";
import {
  type ExternalDataSourceInfo,
  formatIpcError,
  systemDetectExternalDataSource,
  systemImportExternalDataSource,
} from "../lib/ipc";
import { useStudio } from "./StudioContext";

export function MigrationBackupSettings() {
  const s = useStudio();
  const [source, setSource] = createSignal<ExternalDataSourceInfo | null>(null);
  const [vaultPwd, setVaultPwd] = createSignal("");
  const [busy, setBusy] = createSignal(false);

  const scanSource = async () => {
    try {
      const info = await systemDetectExternalDataSource();
      setSource(info);
    } catch (e) {
      s.toast(formatIpcError(e));
    }
  };

  onMount(() => {
    void scanSource();
  });

  const handleImport = async () => {
    const cur = source();
    if (!cur?.found || busy()) return;
    setBusy(true);
    try {
      const sum = await systemImportExternalDataSource(cur.sourceRoot, vaultPwd());
      setVaultPwd("");
      await s.hydrateFromBackend();
      s.toast(
        t("settings.migrationSuccessToast", {
          notes: sum.noteCount,
          totp: sum.totpCount,
        }),
      );
    } catch (e) {
      s.toast(formatIpcError(e));
    } finally {
      setBusy(false);
    }
  };

  const modeLabel = (rawMode: string) =>
    rawMode === "portable"
      ? t("settings.migrationModePortable")
      : t("settings.migrationModeInstalled");

  return (
    <div>
      <h3 class="settings-group-title">{t("settings.groupMigration")}</h3>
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
            <span class="setting-desc">
              {source()?.found
                ? t("settings.migrationDetected", {
                    mode: modeLabel(source()?.sourceMode ?? ""),
                    size: Math.max(1, Math.round((source()?.dbBytes ?? 0) / 1024)),
                  })
                : t("settings.migrationNone")}
            </span>
            <button type="button" class="btn xs" onClick={() => void scanSource()}>
              {t("settings.migrationScanBtn")}
            </button>
          </div>

          <Show when={source()?.found}>
            <div class="mono" style={{ "font-size": "11px", color: "var(--text-muted)" }}>
              {source()?.sourceRoot}
              <Show when={(source()?.modifiedAtMs ?? 0) > 0}>
                {" · "}
                {new Date(source()?.modifiedAtMs ?? 0).toLocaleString(activeLanguageInfo().bcp47)}
              </Show>
            </div>
            <div style={{ display: "flex", gap: "6px", "align-items": "center" }}>
              <input
                type="password"
                class="input"
                placeholder={t("settings.migrationVaultPwdPlaceholder")}
                value={vaultPwd()}
                onInput={(e) => setVaultPwd(e.currentTarget.value)}
              />
              <button
                type="button"
                class="btn sm primary"
                disabled={busy()}
                onClick={() => void handleImport()}
              >
                {t("settings.migrationImportBtn")}
              </button>
            </div>
          </Show>
        </div>
      </div>
    </div>
  );
}
