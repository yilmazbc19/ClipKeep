import { createSignal, onCleanup } from "solid-js";
import { formatIpcError, isVaultLockedError, storagePeekSecretClip } from "./ipc";

export const SECRET_PEEK_DURATION_SECS = 8;

export interface SecretPeekController {
  peekedText: (id: string) => string | null;
  remainingSecs: (id: string) => number;
  isPeeking: (id: string) => boolean;
  togglePeek: (id: string, fallbackPreview?: string) => Promise<void>;
  clearPeek: (id: string) => void;
  clearAll: () => void;
}

export function createSecretPeekController(options: {
  onRequireVaultUnlock?: () => void;
  onError: (msg: string) => void;
  durationSecs?: number;
}): SecretPeekController {
  const durationSecs = options.durationSecs ?? SECRET_PEEK_DURATION_SECS;
  const [revealed, setRevealed] = createSignal<Record<string, string>>({});
  const [countdowns, setCountdowns] = createSignal<Record<string, number>>({});
  const timers = new Map<string, ReturnType<typeof setInterval>>();

  const clearPeek = (id: string) => {
    const t = timers.get(id);
    if (t) {
      clearInterval(t);
      timers.delete(id);
    }
    setRevealed((prev) => {
      if (!(id in prev)) return prev;
      const next = { ...prev };
      delete next[id];
      return next;
    });
    setCountdowns((prev) => {
      if (!(id in prev)) return prev;
      const next = { ...prev };
      delete next[id];
      return next;
    });
  };

  const clearAll = () => {
    for (const t of timers.values()) {
      clearInterval(t);
    }
    timers.clear();
    setRevealed({});
    setCountdowns({});
  };

  onCleanup(clearAll);

  const togglePeek = async (id: string, fallbackPreview?: string) => {
    if (id in revealed()) {
      clearPeek(id);
      return;
    }
    try {
      const secretText = await storagePeekSecretClip(id);
      const value = secretText || fallbackPreview || "";
      if (!value) return;

      clearPeek(id);
      setRevealed((prev) => ({ ...prev, [id]: value }));
      setCountdowns((prev) => ({ ...prev, [id]: durationSecs }));

      const interval = setInterval(() => {
        let expired = false;
        setCountdowns((prev) => {
          const cur = prev[id];
          if (cur === undefined || cur <= 1) {
            expired = true;
            return prev;
          }
          return { ...prev, [id]: cur - 1 };
        });
        if (expired) {
          clearPeek(id);
        }
      }, 1000);
      timers.set(id, interval);
    } catch (e) {
      if (isVaultLockedError(e)) {
        options.onRequireVaultUnlock?.();
      }
      options.onError(formatIpcError(e));
    }
  };

  return {
    peekedText: (id: string) => revealed()[id] ?? null,
    remainingSecs: (id: string) => countdowns()[id] ?? 0,
    isPeeking: (id: string) => id in revealed(),
    togglePeek,
    clearPeek,
    clearAll,
  };
}
