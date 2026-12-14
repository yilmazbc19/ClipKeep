import { isTauriRuntime, storageGetClipThumbnail } from "./ipc";

const MAX_THUMBNAIL_CACHE_ENTRIES = 60;
const DATA_URL_IMAGE_PREFIX = "data:image/";

const thumbnailLru = new Map<string, string>();
const inFlightRequests = new Map<string, Promise<string | null>>();

export function normalizeThumbnailDataUrl(raw: string | null | undefined): string | null {
  if (!raw) return null;
  const trimmed = raw.trim();
  if (!trimmed) return null;
  if (trimmed.startsWith(DATA_URL_IMAGE_PREFIX)) {
    return trimmed;
  }
  return `data:image/png;base64,${trimmed}`;
}

function setCacheEntry(id: string, dataUrl: string): void {
  if (thumbnailLru.has(id)) {
    thumbnailLru.delete(id);
  }
  thumbnailLru.set(id, dataUrl);
  while (thumbnailLru.size > MAX_THUMBNAIL_CACHE_ENTRIES) {
    const oldestKey = thumbnailLru.keys().next().value;
    if (oldestKey === undefined) break;
    thumbnailLru.delete(oldestKey);
  }
}

export function getCachedClipThumbnail(id: string): string | null {
  const existing = thumbnailLru.get(id);
  if (existing === undefined) return null;
  // Refresh LRU recency on hit
  thumbnailLru.delete(id);
  thumbnailLru.set(id, existing);
  return existing;
}

export async function loadClipThumbnail(id: string): Promise<string | null> {
  if (!id || !isTauriRuntime()) return null;

  const cached = getCachedClipThumbnail(id);
  if (cached) return cached;

  const existingFlight = inFlightRequests.get(id);
  if (existingFlight) return existingFlight;

  const req = storageGetClipThumbnail(id)
    .then((raw) => {
      const normalized = normalizeThumbnailDataUrl(raw);
      if (normalized) {
        setCacheEntry(id, normalized);
      }
      return normalized;
    })
    .catch(() => null)
    .finally(() => {
      inFlightRequests.delete(id);
    });

  inFlightRequests.set(id, req);
  return req;
}

export function clearThumbnailCache(): void {
  thumbnailLru.clear();
  inFlightRequests.clear();
}

export function getThumbnailCacheSize(): number {
  return thumbnailLru.size;
}
