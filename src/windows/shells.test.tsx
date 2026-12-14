import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import App from "../App";
import { SUPPORTED_LANGUAGES, setLanguagePreference } from "../lib/i18n";
import * as ipc from "../lib/ipc";
import {
  applyQuickTextTransform,
  resolveDynamicVars,
  resolveTemplateVars,
} from "../lib/panomEngines";
import { ManagerShell } from "./ManagerShell";
import { PopupShell } from "./PopupShell";
import { QueueHudShell } from "./QueueHudShell";

describe("Panom Windows Minimalist UI Architecture", () => {
  beforeEach(() => {
    setLanguagePreference("tr", false);
  });

  afterEach(() => {
    document.body.innerHTML = "";
    window.history.replaceState({}, "", "/");
    vi.restoreAllMocks();
  });

  it("App routes ?view=popup, ?view=queue_hud, ?view=snippet_picker, and ?view=manager", async () => {
    const host = document.createElement("div");
    document.body.appendChild(host);

    window.history.replaceState({}, "", "/?view=popup");
    const d1 = render(() => <App />, host);
    await vi.waitFor(() => {
      expect(host.querySelector(".mini-popup")).not.toBeNull();
      expect(host.querySelector(".cat-strip")).not.toBeNull();
    });
    d1();

    window.history.replaceState({}, "", "/?view=queue_hud");
    const d2 = render(() => <App />, host);
    await vi.waitFor(() => {
      expect(host.textContent).toContain("Kuyruk HUD");
    });
    d2();

    window.history.replaceState({}, "", "/?view=snippet_picker");
    const d3 = render(() => <App />, host);
    await vi.waitFor(() => {
      expect(host.textContent).toContain("Alt+B");
    });
    d3();

    window.history.replaceState({}, "", "/?view=manager");
    const d4 = render(() => <App />, host);
    await vi.waitFor(() => {
      expect(host.textContent).toContain("Panom Windows");
      expect(host.querySelector(".studio-layout")).not.toBeNull();
    });
    d4();
  });

  it("ManagerShell renders 3-pane clean layout, strips clutter, enforces View->Edit->Save/Cancel draft isolation, and provides clean 5-tab Settings", async () => {
    const host = document.createElement("div");
    document.body.appendChild(host);
    const dispose = render(() => <ManagerShell />, host);

    // 3-sütunlu düzenli iskele ve sadeleştirilmiş içerik (gereksiz modüller yok)
    expect(host.querySelector(".studio-layout")).not.toBeNull();
    expect(host.querySelector(".sidebar-pane")).not.toBeNull();
    expect(host.querySelector(".list-pane")).not.toBeNull();
    expect(host.querySelector(".workspace-pane")).not.toBeNull();
    expect(host.textContent).not.toContain("Telefona At");
    expect(host.textContent).not.toContain("Kanban");
    expect(host.textContent).not.toContain("Android E2EE");
    expect(host.textContent).not.toContain("Tek Tık İşlemler");

    // Kategori sağ tıklayınca Düzenle / Şifrele / Sil menüsü açılır
    const bankBtn = Array.from(host.querySelectorAll(".sidebar-pane .nav-row-btn")).find((b) =>
      b.textContent?.includes("Bankalar"),
    ) as HTMLButtonElement | undefined;
    bankBtn?.dispatchEvent(
      new MouseEvent("contextmenu", { bubbles: true, clientX: 80, clientY: 160 }),
    );
    await vi.waitFor(() => {
      expect(host.textContent).toContain("Düzenle (Ad / Renk)");
      expect(host.textContent).toContain("Şifrele (Kilitle)");
      expect(host.textContent).toContain("Kategoriyi Sil");
    });

    // Kategoriye tıklayınca not Görüntüleme Modu'nda açılır ve başlık tek görünür
    bankBtn?.click();
    await vi.waitFor(() => {
      expect(host.textContent).toContain("Garanti BBVA Hesap");
      expect(host.querySelector(".block-editor")).toBeNull();
      expect(host.querySelector(".doc-title")?.textContent).toBe("Garanti BBVA Hesap");
    });

    // Düzenle butonuna basınca Kaydet + Vazgeç ve düzenli blok editör açılır
    const editBtn = Array.from(host.querySelectorAll(".workspace-toolbar button")).find((b) =>
      b.textContent?.includes("Düzenle"),
    ) as HTMLButtonElement | undefined;
    editBtn?.click();
    await vi.waitFor(() => {
      expect(host.textContent).toContain("Kaydet (Ctrl+S)");
      expect(host.textContent).toContain("Vazgeç");
      expect(host.textContent).toContain("Alan Ekle");
    });

    // Sürükleme yalnızca .line-handle üzerinde, textarea blokta değildir
    const blockRow = host.querySelector(".block-row") as HTMLElement | null;
    const lineHandle = host.querySelector(".line-handle") as HTMLElement | null;
    expect(blockRow?.getAttribute("draggable")).not.toBe("true");
    expect(lineHandle?.getAttribute("draggable")).toBe("true");

    // Edit modunda + Alan Ekle sonrası Vazgeç taslağı geri alır
    const initialBlocks = host.querySelectorAll(".block-row").length;
    const addFieldBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes("Alan Ekle"),
    ) as HTMLButtonElement | undefined;
    addFieldBtn?.click();
    await vi.waitFor(() => {
      expect(host.querySelectorAll(".block-row").length).toBe(initialBlocks + 1);
    });

    const cancelBtn = Array.from(host.querySelectorAll(".workspace-toolbar button")).find((b) =>
      b.textContent?.includes("Vazgeç"),
    ) as HTMLButtonElement | undefined;
    cancelBtn?.click();
    await vi.waitFor(() => {
      expect(host.querySelector(".block-editor")).toBeNull();
    });

    // Tekrar Düzenle -> blok sayısı eski haline dönmüştür
    const editBtn2 = Array.from(host.querySelectorAll(".workspace-toolbar button")).find((b) =>
      b.textContent?.includes("Düzenle"),
    ) as HTMLButtonElement | undefined;
    editBtn2?.click();
    await vi.waitFor(() => {
      expect(host.querySelectorAll(".block-row").length).toBe(initialBlocks);
    });
    const cancelBtn2 = Array.from(host.querySelectorAll(".workspace-toolbar button")).find((b) =>
      b.textContent?.includes("Vazgeç"),
    ) as HTMLButtonElement | undefined;
    cancelBtn2?.click();

    // Ayarlar diyalogu 5 sade sekmeyle açılır
    const gearBtn = host.querySelector('button[aria-label="Ayarlar"]') as HTMLButtonElement | null;
    expect(gearBtn).not.toBeNull();
    gearBtn?.click();
    await vi.waitFor(() => {
      expect(host.querySelector(".settings-modal")).not.toBeNull();
      expect(host.textContent).toContain("Genel & Görünüm");
      expect(host.textContent).toContain("Kısayollar & Mini Pano");
      expect(host.textContent).toContain("Kısaltmalar (;)");
      expect(host.textContent).toContain("Güvenlik & Kasa");
      expect(host.textContent).toContain("Yedekleme");
    });

    // Kısayollar sekmesinde tüm A-Z / 0-9 / SPACE + Ctrl+C koruması
    const shortcutsTab = Array.from(host.querySelectorAll(".settings-nav button")).find((b) =>
      b.textContent?.includes("Kısayollar & Mini Pano"),
    ) as HTMLButtonElement | undefined;
    shortcutsTab?.click();
    await vi.waitFor(() => {
      expect(host.textContent).toContain("Mini Pano Açılış Kısayolu");
      expect(host.textContent).toContain("Ctrl + Alt + N");
    });

    const modSelect = host.querySelector(
      'select[aria-label="Kısayol değiştirici tuş"]',
    ) as HTMLSelectElement | null;
    const keySelect = host.querySelector(
      'select[aria-label="Kısayol harfi"]',
    ) as HTMLSelectElement | null;
    const opts = new Set(Array.from(keySelect?.options ?? []).map((o) => o.value));
    for (const ch of "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789") {
      expect(opts.has(ch)).toBe(true);
    }
    expect(opts.has("SPACE")).toBe(true);
    if (modSelect && keySelect) {
      modSelect.value = "ctrl";
      modSelect.dispatchEvent(new Event("change", { bubbles: true }));
      keySelect.value = "C";
      keySelect.dispatchEvent(new Event("change", { bubbles: true }));
    }
    await vi.waitFor(() => {
      expect(host.textContent).toContain("Ctrl+C temel Windows");
    });

    // Yedekleme sekmesinde kullanıcı otomatik yedekleme parolası + Şimdi Yedekle
    const backupTab = Array.from(host.querySelectorAll(".settings-nav button")).find((b) =>
      b.textContent?.includes("Yedekleme"),
    ) as HTMLButtonElement | undefined;
    backupTab?.click();
    await vi.waitFor(() => {
      expect(host.querySelector('input[aria-label="Otomatik yedekleme parolası"]')).not.toBeNull();
      expect(host.textContent).toContain("Şimdi Yedekle");
    });

    // Ayarları kapatıp Son Kopyalar ve Çöp Kutusu görünümlerini kontrol et
    const closeSettingsBtn = host.querySelector(
      'button[aria-label="Ayarları kapat"]',
    ) as HTMLButtonElement | null;
    closeSettingsBtn?.click();

    const clipsNav = Array.from(host.querySelectorAll(".sidebar-footer .nav-row-btn")).find((b) =>
      b.textContent?.includes("Son Kopyalar"),
    ) as HTMLButtonElement | undefined;
    clipsNav?.click();
    await vi.waitFor(() => {
      expect(host.textContent).toContain("/ 100");
    });

    const trashNav = Array.from(host.querySelectorAll(".sidebar-footer .nav-row-btn")).find((b) =>
      b.textContent?.includes("Çöp Kutusu"),
    ) as HTMLButtonElement | undefined;
    trashNav?.click();
    await vi.waitFor(() => {
      expect(host.textContent).toContain("Çöp Kutusunu Boşalt");
    });

    dispose();
  });

  it("QueueHudShell applies transparent popup-window class and closes cleanly", async () => {
    const closeSpy = vi.spyOn(ipc, "closeQueueHud").mockResolvedValue();
    const host = document.createElement("div");
    document.body.appendChild(host);
    const dispose = render(() => <QueueHudShell />, host);

    expect(document.documentElement.classList.contains("popup-window")).toBe(true);
    expect(host.querySelector(".hud-shell")).not.toBeNull();
    const closeBtn = host.querySelector('button[aria-label="Kapat"]') as HTMLButtonElement | null;
    expect(closeBtn).not.toBeNull();
    closeBtn?.click();
    await vi.waitFor(() => {
      expect(closeSpy).toHaveBeenCalledTimes(1);
    });

    dispose();
    expect(document.documentElement.classList.contains("popup-window")).toBe(false);
  });

  it("PopupShell supports clean 100-clip history, pinned-only fav strip, single/bulk/clear delete, keyboard nav, Shift/Ctrl click, transforms, and dynamic vars", async () => {
    expect(applyQuickTextTransform("merhaba dünya", "upper")).toBe("MERHABA DÜNYA");
    expect(applyQuickTextTransform("MERHABA İSTANBUL", "lower")).toBe("merhaba istanbul");
    expect(applyQuickTextTransform("ahmet yılmaz", "title")).toBe("Ahmet Yılmaz");
    expect(applyQuickTextTransform("bir   iki\n\n   üç", "cleanSpaces")).toBe("bir iki\nüç");
    expect(applyQuickTextTransform("https://panom.app/?utm_source=x&ok=1", "stripUtm")).toBe(
      "https://panom.app/?ok=1",
    );

    const dyn = resolveDynamicVars("{{bugün}} | {{saat}} | {{pano}}", "PANO_OK");
    expect(dyn).toContain("PANO_OK");
    expect(dyn).not.toContain("{{bugün}}");

    const resolved = resolveTemplateVars(
      "Tarih {{bugün}} saat {{saat}} pano {{pano}}",
      "TR33-TEST",
    );
    expect(resolved).toContain("TR33-TEST");

    const pasteSpy = vi.spyOn(ipc, "pasteItem").mockResolvedValue({
      success: true,
      method: "clipboardCtrlV",
      suffix: "none",
      charCount: 12,
      latencyUs: 800,
      restoreScheduled: true,
      secretWipeSecs: null,
      snapshotTruncated: false,
      uipiManualCopy: false,
      targetProcess: "notepad.exe",
      message: "Yapıştırıldı",
    });

    const host = document.createElement("div");
    document.body.appendChild(host);
    const dispose = render(() => <PopupShell />, host);

    expect(host.querySelector(".mini-popup")).not.toBeNull();
    expect(host.querySelector(".cat-strip")).not.toBeNull();
    const panoTopBtn = host.querySelector('[data-testid="popup-pano-btn"]') as HTMLButtonElement;
    expect(panoTopBtn).not.toBeNull();
    expect(panoTopBtn.getAttribute("aria-pressed")).toBe("false");
    // Pinned-only favori şeridi (2 pinned clip + 1 pinned note -> 3)
    expect(host.querySelectorAll(".fav-strip button.fav-chip").length).toBe(3);

    panoTopBtn.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(panoTopBtn.getAttribute("aria-pressed")).toBe("true");

    // ArrowDown klavye navigasyonu
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown" }));
    await vi.waitFor(() => {
      const items = host.querySelectorAll(".p-item");
      expect(items[1]?.classList.contains("kbd-selected")).toBe(true);
    });

    // Shift+Click düz metin + Ctrl+Click +Enter
    const firstClipMain = host.querySelector(".p-item-main") as HTMLButtonElement | null;
    firstClipMain?.dispatchEvent(new MouseEvent("click", { bubbles: true, shiftKey: true }));
    await vi.waitFor(() => {
      expect(pasteSpy).toHaveBeenCalledWith(
        expect.objectContaining({ plainTextOnly: true, suffix: "none" }),
      );
    });

    pasteSpy.mockClear();
    firstClipMain?.dispatchEvent(new MouseEvent("click", { bubbles: true, ctrlKey: true }));
    await vi.waitFor(() => {
      expect(pasteSpy).toHaveBeenCalledWith(
        expect.objectContaining({ plainTextOnly: false, suffix: "enter" }),
      );
    });

    const topActionTexts = Array.from(host.querySelectorAll(".popup-top-actions button")).map(
      (b) => b.textContent?.trim() || b.getAttribute("aria-label") || "",
    );
    expect(topActionTexts).toEqual(["+ Not", "Pano", "Ana Pano", "Kapat"]);
    expect(host.querySelector(".context-suggest-band")).toBeNull();

    // Tekil silme
    const initialCount = host.querySelectorAll(".p-item").length;
    const singleDelBtn = host.querySelector(
      '.p-clip-actions button[aria-label="Sil"]',
    ) as HTMLButtonElement | null;
    singleDelBtn?.click();
    await vi.waitFor(() => {
      expect(host.querySelectorAll(".p-item").length).toBe(initialCount - 1);
    });

    // Seç & Sil toplu silme
    const bulkToggle = Array.from(host.querySelectorAll("button")).find(
      (b) => b.textContent?.trim() === "Seç & Sil",
    ) as HTMLButtonElement | undefined;
    bulkToggle?.click();
    await vi.waitFor(() => {
      expect(host.querySelector(".pano-bulk-bar")).not.toBeNull();
    });
    (host.querySelector(".p-item-main") as HTMLButtonElement | null)?.click();
    const bulkDeleteBtn = Array.from(host.querySelectorAll(".pano-bulk-bar button")).find((b) =>
      b.textContent?.includes("Seçilenleri Sil (1)"),
    ) as HTMLButtonElement | undefined;
    bulkDeleteBtn?.click();
    await vi.waitFor(() => {
      expect(host.querySelectorAll(".p-item").length).toBe(initialCount - 2);
    });

    // Satır içi Temizle -> Hepsini Sil
    const clearBtn = Array.from(host.querySelectorAll(".pano-toolbar button")).find(
      (b) => b.textContent?.trim() === "Temizle",
    ) as HTMLButtonElement | undefined;
    clearBtn?.click();
    await vi.waitFor(() => {
      expect(host.querySelector(".pano-confirm-bar")).not.toBeNull();
    });
    const clearAllBtn = Array.from(host.querySelectorAll(".pano-confirm-bar button")).find((b) =>
      b.textContent?.includes("Hepsini Sil"),
    ) as HTMLButtonElement | undefined;
    clearAllBtn?.click();
    await vi.waitFor(() => {
      expect(host.querySelectorAll(".p-item").length).toBe(0);
    });

    // Matematik hesaplayıcı
    const searchInp = host.querySelector(".popup-header input") as HTMLInputElement | null;
    if (searchInp) {
      searchInp.value = "1250*2";
      searchInp.dispatchEvent(new Event("input", { bubbles: true }));
    }
    await vi.waitFor(() => {
      expect(host.textContent).toContain("= 2500");
    });

    dispose();
  });

  it("switches UI between all 13 languages in Settings including RTL Arabic and updates PopupShell", async () => {
    const host = document.createElement("div");
    document.body.appendChild(host);
    const dispose = render(() => <ManagerShell />, host);

    const gearBtn = host.querySelector('button[aria-label="Ayarlar"]') as HTMLButtonElement | null;
    expect(gearBtn).not.toBeNull();
    gearBtn?.click();

    await vi.waitFor(() => {
      expect(host.querySelector(".settings-modal")).not.toBeNull();
    });

    const langSelect = host.querySelector(
      'select[aria-label="Dil seçimi"]',
    ) as HTMLSelectElement | null;
    expect(langSelect).not.toBeNull();

    // Verify all 13 languages + auto option exist
    const langValues = Array.from(langSelect?.options ?? []).map((o) => o.value);
    expect(langValues).toContain("auto");
    for (const lang of SUPPORTED_LANGUAGES) {
      expect(langValues).toContain(lang.code);
    }

    // Switch to English
    if (langSelect) {
      langSelect.value = "en";
      langSelect.dispatchEvent(new Event("change", { bubbles: true }));
    }
    await vi.waitFor(() => {
      expect(document.documentElement.lang).toBe("en-US");
      expect(document.documentElement.dir).toBe("ltr");
      expect(host.textContent).toContain("All Notes");
      expect(host.textContent).toContain("General & Appearance");
    });

    // Switch to Arabic (RTL)
    if (langSelect) {
      langSelect.value = "ar";
      langSelect.dispatchEvent(new Event("change", { bubbles: true }));
    }
    await vi.waitFor(() => {
      expect(document.documentElement.lang).toBe("ar-SA");
      expect(document.documentElement.dir).toBe("rtl");
      expect(host.textContent).toContain("كل الملاحظات");
    });

    dispose();

    // Verify PopupShell also renders active language (Arabic -> Mini Pano + Pano button)
    const popHost = document.createElement("div");
    document.body.appendChild(popHost);
    const popDispose = render(() => <PopupShell />, popHost);
    expect(popHost.textContent).toContain("اللوحة المصغرة");
    expect(popHost.textContent).toContain("الحافظة");
    popDispose();

    setLanguagePreference("tr", false);
  });

  it("keeps focus and DOM node stable while typing or deleting characters in block label & content (FAZ-33)", () => {
    const host = document.createElement("div");
    document.body.appendChild(host);
    const dispose = render(() => <ManagerShell />, host);

    const editBtn = Array.from(host.querySelectorAll("button")).find((b) =>
      b.textContent?.includes("Düzenle"),
    );
    expect(editBtn).toBeTruthy();
    editBtn?.click();

    const labelInput = host.querySelector(
      'input[aria-label="Alan başlığı"]',
    ) as HTMLInputElement | null;
    expect(labelInput).toBeTruthy();
    labelInput?.focus();
    expect(document.activeElement).toBe(labelInput);

    for (const next of ["B", "Ba", "Ban", "Bank", "Banka", "Bank"]) {
      if (!labelInput) break;
      labelInput.value = next;
      labelInput.dispatchEvent(new Event("input", { bubbles: true }));
      expect(host.querySelector('input[aria-label="Alan başlığı"]')).toBe(labelInput);
      expect(document.activeElement).toBe(labelInput);
      expect(labelInput.value).toBe(next);
    }

    const bodyArea = host.querySelector("textarea.block-editor") as HTMLTextAreaElement | null;
    expect(bodyArea).toBeTruthy();
    bodyArea?.focus();
    expect(document.activeElement).toBe(bodyArea);

    for (const next of ["T", "TR", "TR12", "TR1"]) {
      if (!bodyArea) break;
      bodyArea.value = next;
      bodyArea.dispatchEvent(new Event("input", { bubbles: true }));
      expect(host.querySelector("textarea.block-editor")).toBe(bodyArea);
      expect(document.activeElement).toBe(bodyArea);
      expect(bodyArea.value).toBe(next);
    }

    dispose();
  });
});
