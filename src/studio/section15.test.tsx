import { render } from "solid-js/web";
import { afterEach, describe, expect, it, vi } from "vitest";
import { storageExportClipToDesktop, systemDockPopupEdge } from "../lib/ipc";
import { createVirtualWindow } from "../lib/virtualList";
import { PopupQuickFavorites } from "../popup/PopupQuickFavorites";

describe("Section 15 Virtual List, Desktop Export, Edge Dock & Favorites", () => {
  afterEach(() => {
    document.body.innerHTML = "";
    vi.restoreAllMocks();
  });

  it("windows large lists when viewportHeight > 0 and falls back in jsdom", () => {
    const items = Array.from({ length: 200 }, (_, i) => `item-${i}`);
    const virt = createVirtualWindow(() => items, {
      itemHeight: 100,
      overscan: 2,
      minItemsToVirtualize: 45,
    });

    // Fallback when viewportHeight === 0 (jsdom)
    expect(virt.range().virtualized).toBe(false);
    expect(virt.visibleItems()).toHaveLength(200);

    // Real windowing when viewportHeight > 0
    virt.setViewportHeight(400);
    virt.setScrollTop(1000);
    expect(virt.range().virtualized).toBe(true);
    expect(virt.visibleItems().length).toBeLessThan(15);
    expect(virt.range().padTop).toBeGreaterThan(0);
    expect(virt.range().padBottom).toBeGreaterThan(0);
  });

  it("supports preview-mode Desktop export and Edge Dock IPC helpers", async () => {
    const path = await storageExportClipToDesktop("clip-42");
    expect(path).toContain("ClipKeep-clip-42");

    const docked = await systemDockPopupEdge("right");
    expect(docked).toBeDefined();
  });

  it("renders PopupQuickFavorites shelf and invokes onPaste", () => {
    const onPaste = vi.fn();
    const host = document.createElement("div");
    document.body.appendChild(host);
    const dispose = render(
      () => (
        <PopupQuickFavorites
          items={[
            { id: "n1", title: "IBAN", useCount: 12 },
            { id: "n2", title: "Signature", useCount: 5 },
          ]}
          onPaste={onPaste}
        />
      ),
      host,
    );

    const shelf = host.querySelector('[data-testid="popup-quick-favorites"]');
    expect(shelf).not.toBeNull();
    const buttons = shelf?.querySelectorAll("button") ?? [];
    expect(buttons).toHaveLength(2);
    buttons[0]?.click();
    expect(onPaste).toHaveBeenCalledWith("n1");
    dispose();
  });
});
