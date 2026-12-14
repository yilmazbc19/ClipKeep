export interface PeekHoldController {
  onPointerDown: (e: PointerEvent, id: string) => void;
  onPointerUp: (e?: PointerEvent) => void;
  onPointerLeave: (e?: PointerEvent) => void;
  onPointerCancel: (e?: PointerEvent) => void;
  onKeyDown?: (e: KeyboardEvent, id: string) => void;
  onKeyUp?: (e: KeyboardEvent) => void;
  onBlur: () => void;
  shouldSuppressClick: (id: string) => boolean;
  reset: () => void;
}

const PEEK_HOLD_SUPPRESS_CLICK_MS = 220;
const CLICK_SUPPRESS_WINDOW_MS = 350;

/**
 * Coordinates Peek-on-Hold pointer & Shift-hold keyboard interactions so holding to preview
 * blurred content (>= 220 ms) clears blur on pointerdown and suppresses the accidental trailing
 * click-to-paste ONLY for that same card on pointerup, while quick taps (< 220 ms) continue
 * to paste normally. Only primary button (button === 0) activates or ends pointer peek, and
 * active focus loss / global keyup safety listeners guarantee Shift-peek never sticks unblurred.
 */
export function createPeekHold(
  isBlurActive: () => boolean,
  onStart?: (id: string) => void,
  onEnd?: () => void,
): PeekHoldController {
  let downAt = 0;
  let activeId: string | null = null;
  let activePointerId: number | null = null;
  let suppressUntil = 0;
  let suppressedId: string | null = null;
  let keyPeeking = false;
  let listenersAttached = false;

  const clearSuppress = () => {
    suppressUntil = 0;
    suppressedId = null;
  };

  const endActiveInteractions = (armClickSuppress: boolean) => {
    let ended = false;
    if (downAt > 0 && activeId !== null) {
      if (armClickSuppress) {
        const heldMs = performance.now() - downAt;
        if (heldMs >= PEEK_HOLD_SUPPRESS_CLICK_MS) {
          suppressUntil = performance.now() + CLICK_SUPPRESS_WINDOW_MS;
          suppressedId = activeId;
        }
      }
      downAt = 0;
      activeId = null;
      activePointerId = null;
      ended = true;
    }
    if (keyPeeking) {
      keyPeeking = false;
      ended = true;
    }
    if (!downAt && !keyPeeking) {
      detachWindowSafety();
    }
    if (ended) {
      onEnd?.();
    }
  };

  const onWindowKeyUp = (e: KeyboardEvent) => {
    if (e.key === "Shift" && keyPeeking) {
      keyPeeking = false;
      if (!downAt) detachWindowSafety();
      onEnd?.();
    }
  };

  const onWindowBlur = () => {
    endActiveInteractions(false);
  };

  const onWindowPointerEnd = (e: PointerEvent) => {
    if (
      activePointerId !== null &&
      typeof e.pointerId === "number" &&
      e.pointerId !== activePointerId
    ) {
      return;
    }
    if (downAt > 0) {
      endActiveInteractions(true);
    }
  };

  function attachWindowSafety() {
    if (listenersAttached || typeof window === "undefined") return;
    listenersAttached = true;
    window.addEventListener("keyup", onWindowKeyUp);
    window.addEventListener("blur", onWindowBlur);
    window.addEventListener("pointerup", onWindowPointerEnd);
    window.addEventListener("pointercancel", onWindowPointerEnd);
  }

  function detachWindowSafety() {
    if (!listenersAttached || typeof window === "undefined") return;
    listenersAttached = false;
    window.removeEventListener("keyup", onWindowKeyUp);
    window.removeEventListener("blur", onWindowBlur);
    window.removeEventListener("pointerup", onWindowPointerEnd);
    window.removeEventListener("pointercancel", onWindowPointerEnd);
  }

  return {
    onPointerDown(e: PointerEvent, id: string) {
      if (e.button !== 0 || !isBlurActive()) {
        // Ignore secondary/context clicks without cancelling an active primary hold.
        return;
      }
      if (activeId !== null) {
        // Ignore secondary touch points while primary finger holds.
        return;
      }
      downAt = performance.now();
      activeId = id;
      activePointerId = typeof e.pointerId === "number" ? e.pointerId : null;
      clearSuppress();
      attachWindowSafety();
      onStart?.(id);
    },
    onPointerUp(e?: PointerEvent) {
      if (e && e.button !== 0) {
        return;
      }
      if (
        e &&
        activePointerId !== null &&
        typeof e.pointerId === "number" &&
        e.pointerId !== activePointerId
      ) {
        return;
      }
      if (downAt > 0 && activeId !== null) {
        endActiveInteractions(true);
      }
    },
    onPointerLeave(e?: PointerEvent) {
      if (
        e &&
        activePointerId !== null &&
        typeof e.pointerId === "number" &&
        e.pointerId !== activePointerId
      ) {
        return;
      }
      if (downAt > 0) {
        downAt = 0;
        activeId = null;
        activePointerId = null;
        if (!keyPeeking) detachWindowSafety();
        onEnd?.();
      }
    },
    onPointerCancel(e?: PointerEvent) {
      if (
        e &&
        activePointerId !== null &&
        typeof e.pointerId === "number" &&
        e.pointerId !== activePointerId
      ) {
        return;
      }
      if (downAt > 0) {
        downAt = 0;
        activeId = null;
        activePointerId = null;
        if (!keyPeeking) detachWindowSafety();
        onEnd?.();
      }
    },
    onKeyDown(e: KeyboardEvent, id: string) {
      if (e.key === "Shift" && !e.altKey && !e.ctrlKey && !e.metaKey && isBlurActive()) {
        if (!keyPeeking) {
          keyPeeking = true;
          attachWindowSafety();
          onStart?.(id);
        }
      }
    },
    onKeyUp(e: KeyboardEvent) {
      if (e.key === "Shift" && keyPeeking) {
        keyPeeking = false;
        if (!downAt) detachWindowSafety();
        onEnd?.();
      }
    },
    onBlur() {
      endActiveInteractions(false);
    },
    shouldSuppressClick(id: string) {
      const now = performance.now();
      if (now > suppressUntil) {
        clearSuppress();
        return false;
      }
      if (suppressedId === id) {
        clearSuppress();
        return true;
      }
      return false;
    },
    reset() {
      downAt = 0;
      activeId = null;
      activePointerId = null;
      keyPeeking = false;
      clearSuppress();
      detachWindowSafety();
      onEnd?.();
    },
  };
}
