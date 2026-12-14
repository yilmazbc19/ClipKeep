import {
  copySensitiveTextToClipboard,
  formatIpcError,
  isTauriRuntime,
  isVaultLockedError,
  storageGetClipContent,
  storagePeekSecretClip,
} from "./ipc";
import { formatQuotedFilePaths, parseClipFilePaths } from "./panomEngines";

export interface ResolvableClip {
  id: string;
  type?: string;
  content: string;
  sensitivity: string;
  isLocked?: boolean;
  charCount?: number;
  isContentTruncated?: boolean;
}

const MAX_CACHE_ENTRIES = 64;
const MAX_CACHE_TOTAL_CHARS = 2_000_000;

const fullClipCache = new Map<string, string>();
let totalCachedChars = 0;

function isImageClipType(contentType?: string): boolean {
  return contentType === "image" || contentType === "image_ocr";
}

function setCachedClip(id: string, value: string): void {
  const prev = fullClipCache.get(id);
  if (prev !== undefined) {
    totalCachedChars -= prev.length;
    fullClipCache.delete(id);
  }
  fullClipCache.set(id, value);
  totalCachedChars += value.length;

  while (
    fullClipCache.size > MAX_CACHE_ENTRIES ||
    (totalCachedChars > MAX_CACHE_TOTAL_CHARS && fullClipCache.size > 1)
  ) {
    const oldestKey = fullClipCache.keys().next().value;
    if (oldestKey === undefined) break;
    const oldestVal = fullClipCache.get(oldestKey);
    fullClipCache.delete(oldestKey);
    if (oldestVal !== undefined) {
      totalCachedChars = Math.max(0, totalCachedChars - oldestVal.length);
    }
  }
}

export function clearFullClipCache(): void {
  fullClipCache.clear();
  totalCachedChars = 0;
}

export function invalidateClipCache(id: string): void {
  const prev = fullClipCache.get(id);
  if (prev !== undefined) {
    totalCachedChars = Math.max(0, totalCachedChars - prev.length);
    fullClipCache.delete(id);
  }
}

export function invalidateClipIds(ids: string[]): void {
  for (const id of ids) {
    invalidateClipCache(id);
  }
}

export function clipNeedsRemoteTextResolution(clip: ResolvableClip): boolean {
  if (isImageClipType(clip.type)) {
    return false;
  }
  if (clip.type === "files") {
    return !clip.content || !/[/\\]/.test(clip.content);
  }
  if (clip.isContentTruncated) {
    return true;
  }
  if (clip.content.endsWith("…")) {
    return true;
  }
  if (typeof clip.charCount === "number") {
    return clip.charCount > Array.from(clip.content).length;
  }
  return false;
}

export async function resolveFullClipContent(
  clip: ResolvableClip,
  options?: {
    onRequireVaultUnlock?: () => void;
    onError?: (msg: string) => void;
  },
): Promise<string | null> {
  const isSensitive = clip.sensitivity !== "normal" || Boolean(clip.isLocked);
  if (isSensitive) {
    if (!isTauriRuntime()) {
      return clip.content;
    }
    try {
      return await storagePeekSecretClip(clip.id);
    } catch (e) {
      if (isVaultLockedError(e)) {
        options?.onRequireVaultUnlock?.();
      }
      options?.onError?.(formatIpcError(e));
      return null;
    }
  }

  if (isImageClipType(clip.type)) {
    return clip.content;
  }

  const cached = fullClipCache.get(clip.id);
  if (cached !== undefined) {
    // Refresh LRU recency on hit
    fullClipCache.delete(clip.id);
    fullClipCache.set(clip.id, cached);
    return cached;
  }

  if (!clipNeedsRemoteTextResolution(clip) || !isTauriRuntime()) {
    return clip.content;
  }

  try {
    const full = await storageGetClipContent(clip.id);
    setCachedClip(clip.id, full);
    return full;
  } catch (e) {
    if (isVaultLockedError(e)) {
      options?.onRequireVaultUnlock?.();
    }
    options?.onError?.(formatIpcError(e));
    return null;
  }
}

export async function copyResolvedClipFilePaths(
  clip: ResolvableClip,
  options?: {
    resolvedText?: string;
    quoted?: boolean;
    copyFn?: (text: string) => Promise<boolean>;
    onRequireVaultUnlock?: () => void;
    onError?: (msg: string) => void;
    onResolved?: (fullText: string) => void;
    onCopied?: (copiedText: string) => void;
  },
): Promise<boolean> {
  const full =
    options?.resolvedText ??
    (await resolveFullClipContent(clip, {
      onRequireVaultUnlock: options?.onRequireVaultUnlock,
      onError: options?.onError,
    }));
  if (full === null) return false;
  options?.onResolved?.(full);
  const parsed = parseClipFilePaths(full);
  const out = options?.quoted
    ? formatQuotedFilePaths(parsed)
    : parsed.map((p) => p.fullPath).join("\n");
  if (!out) return false;
  try {
    let ok = true;
    if (options?.copyFn) {
      ok = await options.copyFn(out);
    } else if (isTauriRuntime()) {
      await copySensitiveTextToClipboard(out, false);
    } else {
      await navigator.clipboard?.writeText(out);
    }
    if (ok) options?.onCopied?.(out);
    return ok;
  } catch (e) {
    options?.onError?.(formatIpcError(e));
    return false;
  }
}
