import { createEffect, createSignal, For, Show } from "solid-js";
import { SfIcon, type ToneKind } from "../components/icons/Icons";
import { activeLanguageInfo, t } from "../lib/i18n";
import {
  formatIpcError,
  isTauriRuntime,
  setupVault,
  unlockVault,
  unlockVaultRecovery,
  vaultUnlockWithHello,
} from "../lib/ipc";
import { isSensitivePromptField } from "../lib/templatePrompts";
import { useStudio } from "./StudioContext";
import { CATEGORY_TONES } from "./types";

type VaultModalMode = "unlock" | "setup" | "recovery";

export function NoteModals() {
  const s = useStudio();

  const [catName, setCatName] = createSignal("");
  const [catTone, setCatTone] = createSignal<ToneKind>("blue");
  const [catLocked, setCatLocked] = createSignal(false);

  const [vaultMode, setVaultMode] = createSignal<VaultModalMode>("unlock");
  const [vaultPwd, setVaultPwd] = createSignal("");
  const [vaultPwdConfirm, setVaultPwdConfirm] = createSignal("");
  const [recoveryKeyInput, setRecoveryKeyInput] = createSignal("");
  const [recoveryNewPwd, setRecoveryNewPwd] = createSignal("");
  const [generatedRecoveryKey, setGeneratedRecoveryKey] = createSignal<string | null>(null);
  const [recoveryAck, setRecoveryAck] = createSignal(false);
  const [vaultBusy, setVaultBusy] = createSignal(false);

  const [tplPromptVals, setTplPromptVals] = createSignal<Record<string, string>>({});
  const [tplPromptBusy, setTplPromptBusy] = createSignal(false);
  const [tplName, setTplName] = createSignal("");
  const [selectedVerIds, setSelectedVerIds] = createSignal<string[]>([]);
  let saveTplInputEl: HTMLInputElement | undefined;

  createEffect(() => {
    if (!s.versionsModalNote()) {
      setSelectedVerIds([]);
    }
  });

  const formatVersionLinesForDiff = (
    blocks: Array<{
      blockType: string;
      isLocked?: boolean;
      content: string;
      label?: string | null;
    }>,
    noteLocked: boolean,
  ) =>
    blocks
      .map((b) => {
        const text = noteLocked || b.isLocked || b.blockType === "secret" ? "••••••" : b.content;
        return b.label ? `${b.label}: ${text}` : text;
      })
      .join("\n");

  const resetVaultSensitiveState = () => {
    setVaultPwd("");
    setVaultPwdConfirm("");
    setRecoveryKeyInput("");
    setRecoveryNewPwd("");
    setGeneratedRecoveryKey(null);
    setRecoveryAck(false);
    setVaultBusy(false);
  };

  createEffect(() => {
    const cm = s.categoryModal();
    if (cm) {
      setCatName(cm.name);
      setCatTone(cm.tone);
      setCatLocked(cm.locked);
    }
  });

  let wasVaultModalOpen = false;
  createEffect(() => {
    const open = s.vaultModalOpen();
    if (open && !wasVaultModalOpen) {
      resetVaultSensitiveState();
      setVaultMode(s.vaultConfigured() ? "unlock" : "setup");
    } else if (!open && wasVaultModalOpen) {
      resetVaultSensitiveState();
    }
    wasVaultModalOpen = open;
  });

  createEffect(() => {
    const req = s.pendingTemplatePrompt();
    if (req) {
      setTplPromptVals({ ...req.initialValues });
      setTplPromptBusy(false);
    }
  });

  createEffect(() => {
    if (s.saveTplModalOpen()) {
      setTplName(s.activeNote()?.title ?? "");
      queueMicrotask(() => {
        saveTplInputEl?.focus();
        saveTplInputEl?.select();
      });
    }
  });

  const closeVaultModalSafely = () => {
    if (vaultBusy()) return;
    if (generatedRecoveryKey() && !recoveryAck()) {
      s.toast(t("modal.vaultRecoveryAck"));
      return;
    }
    resetVaultSensitiveState();
    s.setVaultModalOpen(false);
  };

  const getVaultStrength = (pwd: string): "weak" | "medium" | "strong" => {
    const classes = [
      /[a-z]/.test(pwd),
      /[A-Z]/.test(pwd),
      /\d/.test(pwd),
      /[^A-Za-z0-9]/.test(pwd),
    ].filter(Boolean).length;
    if (pwd.length >= 12 && classes >= 3) return "strong";
    if (pwd.length >= 9 || classes >= 2) return "medium";
    return "weak";
  };

  const downloadRecoveryKeyTxt = (key: string) => {
    try {
      const blob = new Blob([`PANOM RECOVERY KEY\n\n${key}\n`], {
        type: "text/plain;charset=utf-8",
      });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = "panom-recovery-key.txt";
      document.body.appendChild(a);
      a.click();
      a.remove();
      setTimeout(() => URL.revokeObjectURL(url), 1000);
    } catch {
      // Fallback: user already has copy button
    }
  };

  const handleVaultUnlockSubmit = async () => {
    if (vaultBusy()) return;
    setVaultBusy(true);
    try {
      if (isTauriRuntime()) await unlockVault(vaultPwd());
      resetVaultSensitiveState();
      s.setVaultModalOpen(false);
      await s.hydrateFromBackend();
      s.toast(t("modal.vaultUnlockedToast"));
    } catch (err) {
      s.toast(formatIpcError(err));
    } finally {
      setVaultBusy(false);
    }
  };

  const handleVaultSetupSubmit = async () => {
    if (vaultBusy()) return;
    const p1 = vaultPwd();
    const p2 = vaultPwdConfirm();
    if (p1.length < 6) {
      s.toast(t("modal.vaultSetupTooShort"));
      return;
    }
    if (p1 !== p2) {
      s.toast(t("modal.vaultSetupMismatch"));
      return;
    }
    setVaultBusy(true);
    try {
      const recKey = await setupVault(p1);
      setVaultPwd("");
      setVaultPwdConfirm("");
      setGeneratedRecoveryKey(recKey);
      setRecoveryAck(false);
      await s.hydrateFromBackend();
    } catch (err) {
      s.toast(formatIpcError(err));
    } finally {
      setVaultBusy(false);
    }
  };

  const handleVaultRecoverySubmit = async () => {
    if (vaultBusy()) return;
    const rk = recoveryKeyInput().trim();
    if (!rk) return;
    const npw = recoveryNewPwd().trim();
    if (npw && npw.length < 6) {
      s.toast(t("modal.vaultSetupTooShort"));
      return;
    }
    setVaultBusy(true);
    try {
      await unlockVaultRecovery(rk, npw || undefined);
      resetVaultSensitiveState();
      s.setVaultModalOpen(false);
      await s.hydrateFromBackend();
      s.toast(t("modal.vaultUnlockedToast"));
    } catch (err) {
      s.toast(formatIpcError(err));
    } finally {
      setVaultBusy(false);
    }
  };

  return (
    <>
      {/* 1. Kategori Ekle / Düzenle */}
      <Show when={s.categoryModal()}>
        {(cm) => (
          <dialog
            open
            class="modal-backdrop"
            aria-label={t("modal.catAria")}
            onClick={(e) => {
              if (e.target === e.currentTarget) s.setCategoryModal(null);
            }}
            onKeyDown={(e) => {
              if (e.key === "Escape") s.setCategoryModal(null);
            }}
          >
            <div class="modal-dialog">
              <div class="modal-header">
                <h3>{cm().id ? t("modal.catEdit") : t("modal.catNew")}</h3>
                <button
                  type="button"
                  class="btn-icon"
                  aria-label={t("common.close")}
                  onClick={() => s.setCategoryModal(null)}
                >
                  <SfIcon name="closeX" size={14} />
                </button>
              </div>
              <div class="modal-body">
                <label style={{ display: "flex", "flex-direction": "column", gap: "5px" }}>
                  <span style={{ "font-size": "12px", color: "var(--text-secondary)" }}>
                    {t("modal.catName")}
                  </span>
                  <input
                    class="input"
                    placeholder={t("modal.catPlaceholder")}
                    value={catName()}
                    onInput={(e) => setCatName(e.currentTarget.value)}
                  />
                </label>

                <div style={{ display: "flex", "flex-direction": "column", gap: "6px" }}>
                  <span style={{ "font-size": "12px", color: "var(--text-secondary)" }}>
                    {t("modal.catColor")}
                  </span>
                  <div style={{ display: "flex", gap: "6px", "flex-wrap": "wrap" }}>
                    <For each={CATEGORY_TONES}>
                      {(tone) => (
                        <button
                          type="button"
                          class={`btn xs ${catTone() === tone.id ? "primary" : ""}`}
                          onClick={() => setCatTone(tone.id)}
                        >
                          <span class={`tone-dot ${tone.id}`} />
                          <span>{t(tone.labelKey)}</span>
                        </button>
                      )}
                    </For>
                  </div>
                </div>

                <label style={{ display: "flex", "align-items": "center", gap: "8px" }}>
                  <input
                    type="checkbox"
                    checked={catLocked()}
                    onChange={(e) => setCatLocked(e.currentTarget.checked)}
                  />
                  <span style={{ "font-size": "12.5px" }}>{t("modal.catProtect")}</span>
                </label>
              </div>
              <div class="modal-footer">
                <button type="button" class="btn sm" onClick={() => s.setCategoryModal(null)}>
                  {t("common.cancel")}
                </button>
                <button
                  type="button"
                  class="btn sm primary"
                  onClick={() =>
                    void s.saveCategory({
                      id: cm().id,
                      name: catName(),
                      tone: catTone(),
                      locked: catLocked(),
                      parentId: cm().parentId ?? null,
                    })
                  }
                >
                  {t("common.save")}
                </button>
              </div>
            </div>
          </dialog>
        )}
      </Show>

      {/* 2. Kasa Kilidi Açma / İlk Kurulum / Kurtarma */}
      <Show when={s.vaultModalOpen()}>
        <dialog
          open
          class="modal-backdrop"
          aria-label={t("modal.vaultAria")}
          onClick={(e) => {
            if (e.target === e.currentTarget) closeVaultModalSafely();
          }}
          onKeyDown={(e) => {
            if (e.key === "Escape") closeVaultModalSafely();
          }}
        >
          <div class="modal-dialog">
            <div class="modal-header">
              <h3>
                {vaultMode() === "setup" ? t("modal.vaultSetupTitle") : t("modal.vaultTitle")}
              </h3>
              <button
                type="button"
                class="btn-icon"
                aria-label={t("common.close")}
                onClick={closeVaultModalSafely}
              >
                <SfIcon name="closeX" size={14} />
              </button>
            </div>

            <Show when={vaultMode() === "setup"}>
              <Show
                when={generatedRecoveryKey()}
                fallback={
                  <form
                    onSubmit={(e) => {
                      e.preventDefault();
                      void handleVaultSetupSubmit();
                    }}
                  >
                    <div class="modal-body">
                      <p
                        style={{ margin: 0, "font-size": "12.5px", color: "var(--text-secondary)" }}
                      >
                        {t("modal.vaultSetupDesc")}
                      </p>
                      <input
                        type="password"
                        class="input"
                        aria-label={t("modal.vaultPlaceholder")}
                        placeholder={t("modal.vaultPlaceholder")}
                        value={vaultPwd()}
                        onInput={(e) => setVaultPwd(e.currentTarget.value)}
                      />
                      <input
                        type="password"
                        class="input"
                        aria-label={t("modal.vaultSetupConfirmPlaceholder")}
                        placeholder={t("modal.vaultSetupConfirmPlaceholder")}
                        value={vaultPwdConfirm()}
                        onInput={(e) => setVaultPwdConfirm(e.currentTarget.value)}
                      />
                      <Show when={vaultPwd().length > 0 && vaultPwd().length < 6}>
                        <span style={{ "font-size": "11.5px", color: "var(--warning, #d97706)" }}>
                          {t("modal.vaultSetupTooShort")}
                        </span>
                      </Show>
                      <Show when={vaultPwd().length >= 6}>
                        <span
                          style={{
                            "font-size": "11.5px",
                            color:
                              getVaultStrength(vaultPwd()) === "strong"
                                ? "var(--success, #16a34a)"
                                : getVaultStrength(vaultPwd()) === "medium"
                                  ? "var(--accent, #2563eb)"
                                  : "var(--warning, #d97706)",
                          }}
                        >
                          {getVaultStrength(vaultPwd()) === "strong"
                            ? t("modal.vaultStrengthStrong")
                            : getVaultStrength(vaultPwd()) === "medium"
                              ? t("modal.vaultStrengthMedium")
                              : t("modal.vaultStrengthWeak")}{" "}
                          ({vaultPwd().length})
                        </span>
                      </Show>
                      <Show when={vaultPwdConfirm().length > 0 && vaultPwd() !== vaultPwdConfirm()}>
                        <span style={{ "font-size": "11.5px", color: "var(--danger, #dc2626)" }}>
                          {t("modal.vaultSetupMismatch")}
                        </span>
                      </Show>
                    </div>
                    <div class="modal-footer">
                      <button
                        type="button"
                        class="btn sm"
                        disabled={vaultBusy()}
                        onClick={closeVaultModalSafely}
                      >
                        {t("common.cancel")}
                      </button>
                      <button
                        type="submit"
                        class="btn sm primary"
                        disabled={vaultBusy() || vaultPwd().length < 6}
                      >
                        {t("modal.vaultSetupBtn")}
                      </button>
                    </div>
                  </form>
                }
              >
                {(recKey) => (
                  <>
                    <div class="modal-body">
                      <div class="vault-recovery-box">
                        <span style={{ "font-size": "12px", "font-weight": "600" }}>
                          {t("modal.vaultRecoveryKeyReady")}
                        </span>
                        <div class="vault-recovery-key" data-testid="vault-setup-recovery-key">
                          {recKey()}
                        </div>
                        <div style={{ display: "flex", gap: "6px", "flex-wrap": "wrap" }}>
                          <button
                            type="button"
                            class="btn xs"
                            onClick={async () => {
                              const ok = await s.copyText(recKey(), true);
                              if (ok) s.toast(t("ctx.secretCopied"));
                            }}
                          >
                            <SfIcon name="copy" size={12} />
                            <span>{t("common.copy")}</span>
                          </button>
                          <button
                            type="button"
                            class="btn xs"
                            onClick={() => downloadRecoveryKeyTxt(recKey())}
                          >
                            <SfIcon name="download" size={12} />
                            <span>{t("modal.vaultRecoverySaveTxt")}</span>
                          </button>
                        </div>
                      </div>
                      <label style={{ display: "flex", "align-items": "center", gap: "8px" }}>
                        <input
                          type="checkbox"
                          checked={recoveryAck()}
                          onChange={(e) => setRecoveryAck(e.currentTarget.checked)}
                        />
                        <span style={{ "font-size": "12.5px" }}>{t("modal.vaultRecoveryAck")}</span>
                      </label>
                    </div>
                    <div class="modal-footer">
                      <button
                        type="button"
                        class="btn sm primary"
                        disabled={!recoveryAck()}
                        onClick={closeVaultModalSafely}
                      >
                        {t("modal.vaultDoneBtn")}
                      </button>
                    </div>
                  </>
                )}
              </Show>
            </Show>

            <Show when={vaultMode() === "unlock"}>
              <div class="modal-body">
                <input
                  type="password"
                  class="input"
                  aria-label={t("modal.vaultPlaceholder")}
                  placeholder={t("modal.vaultPlaceholder")}
                  value={vaultPwd()}
                  onInput={(e) => setVaultPwd(e.currentTarget.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      void handleVaultUnlockSubmit();
                    }
                  }}
                />
                <button
                  type="button"
                  class="btn xs"
                  style={{ "align-self": "flex-start" }}
                  onClick={() => {
                    setVaultPwd("");
                    setVaultMode("recovery");
                  }}
                >
                  {t("modal.vaultForgotToggle")}
                </button>
              </div>
              <div class="modal-footer">
                <Show when={s.helloEnabled()}>
                  <button
                    type="button"
                    class="btn sm"
                    disabled={vaultBusy()}
                    onClick={async () => {
                      if (vaultBusy()) return;
                      setVaultBusy(true);
                      try {
                        if (isTauriRuntime()) await vaultUnlockWithHello();
                        resetVaultSensitiveState();
                        s.setVaultModalOpen(false);
                        await s.hydrateFromBackend();
                        s.toast(t("modal.helloUnlockedToast"));
                      } catch (err) {
                        s.toast(formatIpcError(err));
                      } finally {
                        setVaultBusy(false);
                      }
                    }}
                  >
                    Windows Hello
                  </button>
                </Show>
                <button
                  type="button"
                  class="btn sm primary"
                  disabled={vaultBusy()}
                  onClick={() => void handleVaultUnlockSubmit()}
                >
                  {t("modal.unlockBtn")}
                </button>
              </div>
            </Show>

            <Show when={vaultMode() === "recovery"}>
              <form
                onSubmit={(e) => {
                  e.preventDefault();
                  void handleVaultRecoverySubmit();
                }}
              >
                <div class="modal-body">
                  <input
                    class="input mono"
                    aria-label={t("modal.vaultRecoveryPlaceholder")}
                    placeholder={t("modal.vaultRecoveryPlaceholder")}
                    value={recoveryKeyInput()}
                    onInput={(e) => setRecoveryKeyInput(e.currentTarget.value)}
                  />
                  <input
                    type="password"
                    class="input"
                    aria-label={t("modal.vaultNewPwdOptionalPlaceholder")}
                    placeholder={t("modal.vaultNewPwdOptionalPlaceholder")}
                    value={recoveryNewPwd()}
                    onInput={(e) => setRecoveryNewPwd(e.currentTarget.value)}
                  />
                  <button
                    type="button"
                    class="btn xs"
                    style={{ "align-self": "flex-start" }}
                    onClick={() => {
                      setRecoveryKeyInput("");
                      setRecoveryNewPwd("");
                      setVaultMode("unlock");
                    }}
                  >
                    {t("modal.vaultBackToUnlock")}
                  </button>
                </div>
                <div class="modal-footer">
                  <button type="button" class="btn sm" onClick={closeVaultModalSafely}>
                    {t("common.cancel")}
                  </button>
                  <button
                    type="submit"
                    class="btn sm primary"
                    disabled={vaultBusy() || !recoveryKeyInput().trim()}
                  >
                    {t("modal.vaultRecoveryBtn")}
                  </button>
                </div>
              </form>
            </Show>
          </div>
        </dialog>
      </Show>

      {/* 2b. Şablon Dinamik Alan ({{girdi:...}}) Sorucu */}
      <Show when={s.pendingTemplatePrompt()}>
        {(req) => (
          <dialog
            open
            class="modal-backdrop"
            aria-label={t("modal.tplPromptAria")}
            onClick={(e) => {
              if (e.target === e.currentTarget) {
                req().onCancel?.();
                s.setPendingTemplatePrompt(null);
              }
            }}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                req().onCancel?.();
                s.setPendingTemplatePrompt(null);
              }
            }}
          >
            <div class="modal-dialog">
              <div class="modal-header">
                <h3>
                  {req().title
                    ? `${t("modal.tplPromptTitle")} · ${req().title}`
                    : t("modal.tplPromptTitle")}
                </h3>
                <button
                  type="button"
                  class="btn-icon"
                  aria-label={t("common.close")}
                  onClick={() => {
                    req().onCancel?.();
                    s.setPendingTemplatePrompt(null);
                  }}
                >
                  <SfIcon name="closeX" size={14} />
                </button>
              </div>
              <form
                onSubmit={async (e) => {
                  e.preventDefault();
                  if (tplPromptBusy()) return;
                  setTplPromptBusy(true);
                  try {
                    await req().onSubmit(tplPromptVals());
                  } finally {
                    setTplPromptBusy(false);
                  }
                }}
              >
                <div class="modal-body">
                  <p style={{ margin: 0, "font-size": "12px", color: "var(--text-secondary)" }}>
                    {t("modal.tplPromptDesc")}
                  </p>
                  <For each={req().fields}>
                    {(field, idx) => (
                      <label style={{ display: "flex", "flex-direction": "column", gap: "4px" }}>
                        <span style={{ "font-size": "12px", "font-weight": "600" }}>{field}</span>
                        <input
                          class="input"
                          type={isSensitivePromptField(field) ? "password" : "text"}
                          autofocus={idx() === 0}
                          aria-label={field}
                          placeholder={t("modal.tplPromptPlaceholder")}
                          value={tplPromptVals()[field] ?? ""}
                          onInput={(e) => {
                            const val = e.currentTarget.value;
                            setTplPromptVals((prev) => ({ ...prev, [field]: val }));
                          }}
                        />
                      </label>
                    )}
                  </For>
                </div>
                <div class="modal-footer">
                  <button
                    type="button"
                    class="btn sm"
                    onClick={() => {
                      req().onCancel?.();
                      s.setPendingTemplatePrompt(null);
                    }}
                  >
                    {t("common.cancel")}
                  </button>
                  <button type="submit" class="btn sm primary" disabled={tplPromptBusy()}>
                    {t("modal.tplPromptSubmit")}
                  </button>
                </div>
              </form>
            </div>
          </dialog>
        )}
      </Show>

      {/* 3. Not Sürüm Geçmişi */}
      <Show when={s.versionsModalNote()}>
        {(vm) => (
          <dialog
            open
            class="modal-backdrop"
            aria-label={t("modal.versionsAria")}
            onClick={(e) => {
              if (e.target === e.currentTarget) s.setVersionsModalNote(null);
            }}
            onKeyDown={(e) => {
              if (e.key === "Escape") s.setVersionsModalNote(null);
            }}
          >
            <div class="modal-dialog">
              <div class="modal-header">
                <h3>{t("modal.versionsTitle", { title: vm().title })}</h3>
                <button
                  type="button"
                  class="btn-icon"
                  aria-label={t("common.close")}
                  onClick={() => s.setVersionsModalNote(null)}
                >
                  <SfIcon name="closeX" size={14} />
                </button>
              </div>
              <div class="modal-body">
                <Show
                  when={vm().versions.length > 0}
                  fallback={
                    <div style={{ "font-size": "12.5px", color: "var(--text-secondary)" }}>
                      {t("modal.versionsEmpty")}
                    </div>
                  }
                >
                  <Show when={vm().versions.length >= 2}>
                    <div
                      style={{
                        display: "flex",
                        "justify-content": "space-between",
                        "align-items": "center",
                        gap: "8px",
                        "margin-bottom": "8px",
                        "flex-wrap": "wrap",
                      }}
                    >
                      <span class="setting-desc">
                        {t("diff.versionPairHint", { n: selectedVerIds().length })}
                      </span>
                      <button
                        type="button"
                        class="btn xs primary"
                        data-testid="versions-compare-pair-btn"
                        disabled={selectedVerIds().length !== 2}
                        onClick={() => {
                          const [idA, idB] = selectedVerIds();
                          const verA = vm().versions.find((v) => v.id === idA);
                          const verB = vm().versions.find((v) => v.id === idB);
                          if (!verA || !verB) return;
                          const cur = s.notes().find((n) => n.id === vm().noteId);
                          const noteLocked = Boolean(cur?.isLocked);
                          const [older, newer] =
                            verA.createdAt <= verB.createdAt ? [verA, verB] : [verB, verA];
                          s.setDiffModalPair({
                            leftLabel: `${vm().title} (${new Date(older.createdAt).toLocaleString(activeLanguageInfo().bcp47)})`,
                            rightLabel: `${vm().title} (${new Date(newer.createdAt).toLocaleString(activeLanguageInfo().bcp47)})`,
                            leftText: formatVersionLinesForDiff(older.blocks, noteLocked),
                            rightText: formatVersionLinesForDiff(newer.blocks, noteLocked),
                          });
                        }}
                      >
                        {t("diff.compareSelectedVersions")}
                      </button>
                    </div>
                  </Show>
                  <For each={vm().versions}>
                    {(ver) => {
                      const isVerSelected = () => selectedVerIds().includes(ver.id);
                      const targetNoteLocked = () =>
                        Boolean(s.notes().find((n) => n.id === vm().noteId)?.isLocked);
                      const hasSecretBlock = () =>
                        targetNoteLocked() ||
                        ver.blocks.some((b) => b.isLocked || b.blockType === "secret");
                      return (
                        <div class="clip-list-row">
                          <Show when={vm().versions.length >= 2}>
                            <input
                              type="checkbox"
                              aria-label={t("diff.selectCompareVersion")}
                              data-testid={`version-select-${ver.id}`}
                              checked={isVerSelected()}
                              onChange={() => {
                                setSelectedVerIds((prev) =>
                                  prev.includes(ver.id)
                                    ? prev.filter((x) => x !== ver.id)
                                    : prev.length >= 2
                                      ? [prev[1], ver.id]
                                      : [...prev, ver.id],
                                );
                              }}
                            />
                          </Show>
                          <div class="clip-row-main">
                            <div class="clip-row-title">
                              {new Date(ver.createdAt).toLocaleString(activeLanguageInfo().bcp47)} ·{" "}
                              {t("list.fieldsCount", { n: ver.blocks.length })}
                              <Show when={hasSecretBlock()}>
                                {" "}
                                <span class="badge warn">{t("ws.versionSecretBadge")}</span>
                              </Show>
                            </div>
                            <div class="clip-row-sub">
                              {ver.blocks
                                .map((b) =>
                                  targetNoteLocked() || b.isLocked || b.blockType === "secret"
                                    ? "••••••"
                                    : b.content,
                                )
                                .join(" · ")}
                            </div>
                          </div>
                          <div style={{ display: "flex", gap: "4px", "flex-shrink": "0" }}>
                            <button
                              type="button"
                              class="btn xs"
                              data-testid={`version-diff-${ver.id}`}
                              onClick={() => {
                                const cur = s.notes().find((n) => n.id === vm().noteId);
                                const verTime = new Date(ver.createdAt).toLocaleString(
                                  activeLanguageInfo().bcp47,
                                );
                                const noteLocked = Boolean(cur?.isLocked);
                                const leftText = formatVersionLinesForDiff(ver.blocks, noteLocked);
                                const rightText = formatVersionLinesForDiff(
                                  (cur?.blocks ?? []).map((b) => ({
                                    blockType: b.type,
                                    isLocked: b.locked,
                                    content: b.value,
                                    label: b.label,
                                  })),
                                  noteLocked,
                                );
                                s.setDiffModalPair({
                                  leftLabel: `${vm().title} (${verTime})`,
                                  rightLabel: `${vm().title} (${t("diff.currentNoteVersion")})`,
                                  leftText,
                                  rightText,
                                });
                              }}
                            >
                              {t("diff.versionBtn")}
                            </button>
                            <button
                              type="button"
                              class="btn xs primary"
                              onClick={() => void s.restoreNoteVersion(vm().noteId, ver.id)}
                            >
                              {t("common.restore")}
                            </button>
                          </div>
                        </div>
                      );
                    }}
                  </For>
                </Show>
              </div>
            </div>
          </dialog>
        )}
      </Show>

      {/* 4. Özel Şablon Olarak Kaydet */}
      <Show when={s.saveTplModalOpen()}>
        <dialog
          open
          class="modal-backdrop"
          aria-label={t("modal.saveTplAria")}
          onClick={(e) => {
            if (e.target === e.currentTarget) s.setSaveTplModalOpen(false);
          }}
          onKeyDown={(e) => {
            if (e.key === "Escape") s.setSaveTplModalOpen(false);
          }}
        >
          <div class="modal-dialog">
            <div class="modal-header">
              <h3>{t("modal.saveTplTitle")}</h3>
              <button
                type="button"
                class="btn-icon"
                aria-label={t("common.close")}
                onClick={() => s.setSaveTplModalOpen(false)}
              >
                <SfIcon name="closeX" size={14} />
              </button>
            </div>
            <form
              onSubmit={(e) => {
                e.preventDefault();
                if (!tplName().trim()) return;
                void s.saveCurrentAsTemplate(tplName().trim());
              }}
            >
              <div class="modal-body">
                <input
                  ref={saveTplInputEl}
                  class="input"
                  placeholder={t("modal.saveTplPlaceholder")}
                  value={tplName()}
                  onInput={(e) => setTplName(e.currentTarget.value)}
                />
              </div>
              <div class="modal-footer">
                <button type="button" class="btn sm" onClick={() => s.setSaveTplModalOpen(false)}>
                  {t("common.cancel")}
                </button>
                <button type="submit" class="btn sm primary" disabled={!tplName().trim()}>
                  {t("common.save")}
                </button>
              </div>
            </form>
          </div>
        </dialog>
      </Show>
    </>
  );
}
