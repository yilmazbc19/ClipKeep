export interface CategoryFrecencyEntry {
  score: number;
  updatedAt: number;
}

export interface CategoryMemoryState {
  lastCategoryId: string | null;
  lastUsedAt: number;
  scores: Record<string, CategoryFrecencyEntry>;
  lastNoteByCategory?: Record<string, string>;
  contextNoteCounts?: Record<string, number>;
  dismissedContextSuggestions?: Record<string, boolean>;
}

const STORAGE_KEY_PREFIX = "panom_popup_cat_frecency_v1";
const HALF_LIFE_MS = 7 * 24 * 60 * 60 * 1000;
const LAST_USED_FRESH_MS = 4 * 60 * 60 * 1000;

let activeProfileId = "default";

export function setActiveCategoryMemoryProfile(profileId: string | null | undefined): void {
  const next = profileId?.trim();
  activeProfileId = next && next.length > 0 ? next : "default";
}

function getStorageKey(): string {
  return activeProfileId === "default"
    ? STORAGE_KEY_PREFIX
    : `${STORAGE_KEY_PREFIX}:${activeProfileId}`;
}

function emptyState(): CategoryMemoryState {
  return {
    lastCategoryId: null,
    lastUsedAt: 0,
    scores: {},
    lastNoteByCategory: {},
    contextNoteCounts: {},
    dismissedContextSuggestions: {},
  };
}

export function loadCategoryMemory(): CategoryMemoryState {
  try {
    const raw = globalThis.localStorage?.getItem(getStorageKey());
    if (!raw) return emptyState();
    const parsed = JSON.parse(raw) as Partial<CategoryMemoryState>;
    if (!parsed || typeof parsed !== "object") return emptyState();
    return {
      lastCategoryId: typeof parsed.lastCategoryId === "string" ? parsed.lastCategoryId : null,
      lastUsedAt: typeof parsed.lastUsedAt === "number" ? parsed.lastUsedAt : 0,
      scores:
        parsed.scores && typeof parsed.scores === "object"
          ? (parsed.scores as Record<string, CategoryFrecencyEntry>)
          : {},
      lastNoteByCategory:
        parsed.lastNoteByCategory && typeof parsed.lastNoteByCategory === "object"
          ? (parsed.lastNoteByCategory as Record<string, string>)
          : {},
      contextNoteCounts:
        parsed.contextNoteCounts && typeof parsed.contextNoteCounts === "object"
          ? (parsed.contextNoteCounts as Record<string, number>)
          : {},
      dismissedContextSuggestions:
        parsed.dismissedContextSuggestions && typeof parsed.dismissedContextSuggestions === "object"
          ? (parsed.dismissedContextSuggestions as Record<string, boolean>)
          : {},
    };
  } catch {
    return emptyState();
  }
}

export function saveCategoryMemory(state: CategoryMemoryState): void {
  try {
    globalThis.localStorage?.setItem(getStorageKey(), JSON.stringify(state));
  } catch {
    // ignore storage quota/sandbox errors
  }
}

export function decayScore(entry: CategoryFrecencyEntry | undefined, nowMs: number): number {
  if (!entry || entry.score <= 0) return 0;
  const dt = Math.max(0, nowMs - entry.updatedAt);
  return entry.score * Math.exp((-Math.LN2 * dt) / HALF_LIFE_MS);
}

/**
 * Records category interaction: switching tabs uses a light weight (0.25),
 * while pasting or opening a note in that category uses a full weight (1.0).
 */
export function recordCategoryUse(catId: string, weight = 1.0, nowMs = Date.now()): void {
  if (!catId || catId === "pano") return;
  const state = loadCategoryMemory();
  const decayed = decayScore(state.scores[catId], nowMs);
  state.lastCategoryId = catId;
  state.lastUsedAt = nowMs;
  state.scores[catId] = {
    score: decayed + Math.max(0.05, weight),
    updatedAt: nowMs,
  };
  saveCategoryMemory(state);
}

/**
 * Records that a specific note was pasted/used in a category,
 * updating both category frecency and the last-used note for that category.
 */
export function recordNoteUse(
  catId: string,
  noteId: string,
  weight = 1.0,
  nowMs = Date.now(),
): void {
  if (!catId || catId === "pano" || !noteId) return;
  const state = loadCategoryMemory();
  const decayed = decayScore(state.scores[catId], nowMs);
  state.lastCategoryId = catId;
  state.lastUsedAt = nowMs;
  state.scores[catId] = {
    score: decayed + Math.max(0.05, weight),
    updatedAt: nowMs,
  };
  state.lastNoteByCategory = {
    ...(state.lastNoteByCategory ?? {}),
    [catId]: noteId,
  };
  saveCategoryMemory(state);
}

export function getLastUsedNoteId(catId: string): string | null {
  if (!catId || catId === "pano") return null;
  return loadCategoryMemory().lastNoteByCategory?.[catId] ?? null;
}

function makeCtxPairKey(ctxKey: string, noteId: string): string {
  return `${ctxKey.trim().toLowerCase()}|${noteId}`;
}

export function recordContextNoteUse(ctxKey: string, noteId: string): number {
  const cleanCtx = ctxKey.trim().toLowerCase();
  if (!cleanCtx || !noteId) return 0;
  const state = loadCategoryMemory();
  const key = makeCtxPairKey(cleanCtx, noteId);
  const nextCount = (state.contextNoteCounts?.[key] ?? 0) + 1;
  state.contextNoteCounts = {
    ...(state.contextNoteCounts ?? {}),
    [key]: nextCount,
  };
  saveCategoryMemory(state);
  return nextCount;
}

export function isContextNoteSuggestionDismissed(ctxKey: string, noteId: string): boolean {
  const cleanCtx = ctxKey.trim().toLowerCase();
  if (!cleanCtx || !noteId) return true;
  const key = makeCtxPairKey(cleanCtx, noteId);
  return Boolean(loadCategoryMemory().dismissedContextSuggestions?.[key]);
}

export function dismissContextNoteSuggestion(ctxKey: string, noteId: string): void {
  const cleanCtx = ctxKey.trim().toLowerCase();
  if (!cleanCtx || !noteId) return;
  const state = loadCategoryMemory();
  const key = makeCtxPairKey(cleanCtx, noteId);
  state.dismissedContextSuggestions = {
    ...(state.dismissedContextSuggestions ?? {}),
    [key]: true,
  };
  saveCategoryMemory(state);
}

/**
 * Returns the index of the last pasted/used note in the given category,
 * or 0 if no valid match is found.
 */
export function pickInitialNoteIndex(catId: string, notes: readonly { id: string }[]): number {
  const lastNoteId = getLastUsedNoteId(catId);
  if (!lastNoteId || notes.length === 0) return 0;
  const idx = notes.findIndex((n) => n.id === lastNoteId);
  return Math.max(idx, 0);
}

/**
 * Picks the initial category on popup open:
 * - If the last-used category is still valid and fresh (< 4h), returns it.
 * - Otherwise, picks the valid category with the highest time-decayed frecency score.
 * - Falls back to the first note category (or "pano" if no categories exist).
 */
export function pickInitialCategoryId(
  categories: readonly { id: string }[],
  nowMs = Date.now(),
): string {
  const validIds = new Set(categories.map((c) => c.id));

  const state = loadCategoryMemory();
  const lastId = state.lastCategoryId;
  if (lastId && validIds.has(lastId) && nowMs - state.lastUsedAt <= LAST_USED_FRESH_MS) {
    return lastId;
  }

  let bestId: string | null = null;
  let bestScore = 0;
  for (const cat of categories) {
    const s = decayScore(state.scores[cat.id], nowMs);
    if (s > bestScore) {
      bestScore = s;
      bestId = cat.id;
    }
  }
  if (bestId) return bestId;
  if (lastId && validIds.has(lastId)) return lastId;
  return categories[0]?.id ?? "pano";
}

/**
 * Stable-sorts notes so context-matched and pinned notes surface first
 * without disturbing relative order within the same tier.
 */
export function sortNotesByContextAndPin<T extends { isPinned: boolean }>(
  notes: readonly T[],
  matchesContext: (note: T) => boolean,
): T[] {
  if (notes.length <= 1) return [...notes];
  return [...notes].sort((a, b) => {
    const scoreA = (matchesContext(a) ? 2 : 0) + (a.isPinned ? 1 : 0);
    const scoreB = (matchesContext(b) ? 2 : 0) + (b.isPinned ? 1 : 0);
    return scoreB - scoreA;
  });
}
