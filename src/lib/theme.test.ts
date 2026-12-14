import { describe, expect, it, vi } from "vitest";
import { applyTheme, resolveInitialTheme } from "./theme";

describe("theme management", () => {
  it("defaults to dark and applies data-theme attribute cleanly", () => {
    window.localStorage.clear();
    expect(resolveInitialTheme()).toBe("dark");

    applyTheme("light", true);
    expect(document.documentElement.getAttribute("data-theme")).toBe("light");
    expect(resolveInitialTheme()).toBe("light");

    applyTheme("dark", true);
    expect(document.documentElement.getAttribute("data-theme")).toBe("dark");
  });

  it("skips set_window_theme_chrome when syncChrome is false to avoid echo loops", async () => {
    const invokeSpy = vi.fn().mockResolvedValue(undefined);
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {
      invoke: invokeSpy,
    };
    try {
      applyTheme("light", false, false);
      expect(document.documentElement.getAttribute("data-theme")).toBe("light");
      expect(invokeSpy).not.toHaveBeenCalled();

      applyTheme("dark", true, true);
      await Promise.resolve();
      expect(invokeSpy).toHaveBeenCalledTimes(1);
      expect(invokeSpy.mock.calls[0]?.slice(0, 2)).toEqual([
        "set_window_theme_chrome",
        { dark: true },
      ]);
    } finally {
      delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    }
  });
});
