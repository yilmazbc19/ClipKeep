import { createMemo, createSignal } from "solid-js";

export interface VirtualWindowOptions {
  itemHeight: number;
  overscan?: number;
  minItemsToVirtualize?: number;
}

/**
 * Lightweight virtual-window calculator for large clip/note lists.
 * Falls back to full-slice rendering when viewportHeight === 0 (e.g. jsdom tests)
 * or when item count is below `minItemsToVirtualize`.
 */
export function createVirtualWindow<T>(items: () => T[], opts: VirtualWindowOptions) {
  const overscan = opts.overscan ?? 6;
  const minItems = opts.minItemsToVirtualize ?? 45;
  const [scrollTop, setScrollTop] = createSignal(0);
  const [viewportHeight, setViewportHeight] = createSignal(0);

  const range = createMemo(() => {
    const list = items();
    const total = list.length;
    const vh = viewportHeight();
    if (vh <= 0 || total <= minItems) {
      return {
        start: 0,
        end: total,
        padTop: 0,
        padBottom: 0,
        virtualized: false,
      };
    }
    const st = Math.max(0, scrollTop());
    const start = Math.max(0, Math.floor(st / opts.itemHeight) - overscan);
    const visibleCount = Math.ceil(vh / opts.itemHeight) + overscan * 2;
    const end = Math.min(total, start + visibleCount);
    return {
      start,
      end,
      padTop: start * opts.itemHeight,
      padBottom: Math.max(0, (total - end) * opts.itemHeight),
      virtualized: true,
    };
  });

  const visibleItems = createMemo(() => {
    const r = range();
    return items().slice(r.start, r.end);
  });

  const onScroll = (el: HTMLElement) => {
    setScrollTop(el.scrollTop);
    if (el.clientHeight > 0 && el.clientHeight !== viewportHeight()) {
      setViewportHeight(el.clientHeight);
    }
  };

  const attachContainer = (el: HTMLElement) => {
    if (el.clientHeight > 0) {
      setViewportHeight(el.clientHeight);
    }
  };

  return {
    range,
    visibleItems,
    onScroll,
    attachContainer,
    setScrollTop,
    setViewportHeight,
  };
}
