export interface ViewFocusStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

export interface ViewFocusEntry {
  fileId: number;
  selectedFileId?: number;
  scrollTop?: number;
  layoutKey?: string;
}

export interface ViewFocusHistoryOptions {
  storage?: ViewFocusStorage | null;
  storageKey?: string;
  maxEntries?: number;
}

const DEFAULT_STORAGE_KEY = 'lap.viewFocusHistory.v1';
const DEFAULT_MAX_ENTRIES = 20;

function getDefaultStorage(): ViewFocusStorage | null {
  try {
    if (typeof window !== 'undefined' && window.localStorage) {
      return window.localStorage;
    }
  } catch {
    // Ignore storage access errors in restricted environments.
  }
  return null;
}

function normalizeEntry(raw: unknown): ViewFocusEntry | null {
  if (typeof raw === 'number') {
    return Number.isFinite(raw) && raw > 0 ? { fileId: Math.trunc(raw) } : null;
  }
  if (!raw || typeof raw !== 'object') return null;
  const obj = raw as Record<string, unknown>;
  const fileId = Number(obj.fileId);
  if (!Number.isFinite(fileId) || fileId <= 0) return null;
  const entry: ViewFocusEntry = { fileId: Math.trunc(fileId) };
  const selectedFileId = Number(obj.selectedFileId);
  if (Number.isSafeInteger(selectedFileId) && selectedFileId > 0) {
    entry.selectedFileId = selectedFileId;
  }
  const scrollTop = Number(obj.scrollTop);
  const layoutKey = typeof obj.layoutKey === 'string' && obj.layoutKey ? obj.layoutKey : '';
  if (Number.isFinite(scrollTop) && scrollTop >= 0 && layoutKey) {
    entry.scrollTop = Math.round(scrollTop);
    entry.layoutKey = layoutKey;
  }
  return entry;
}

function entriesEqual(a: ViewFocusEntry | undefined, b: ViewFocusEntry): boolean {
  return Boolean(
    a
    && a.fileId === b.fileId
    && a.selectedFileId === b.selectedFileId
    && a.scrollTop === b.scrollTop
    && a.layoutKey === b.layoutKey
  );
}

export function createViewFocusHistory(options: ViewFocusHistoryOptions = {}) {
  const storage = options.storage === undefined ? getDefaultStorage() : options.storage;
  const storageKey = options.storageKey || DEFAULT_STORAGE_KEY;
  const maxEntries = Math.max(1, options.maxEntries ?? DEFAULT_MAX_ENTRIES);
  const map = new Map<string, ViewFocusEntry>();

  function load() {
    if (!storage) return;
    try {
      const raw = storage.getItem(storageKey);
      if (!raw) return;
      const parsed = JSON.parse(raw);
      if (!Array.isArray(parsed)) return;
      for (const item of parsed) {
        if (!Array.isArray(item) || item.length < 2) continue;
        const key = item[0];
        const entry = normalizeEntry(item[1]);
        if (typeof key !== 'string' || !key || !entry) continue;
        map.delete(key);
        map.set(key, entry);
      }
      while (map.size > maxEntries) {
        const oldest = map.keys().next().value;
        if (oldest === undefined) break;
        map.delete(oldest);
      }
    } catch {
      // Ignore malformed persisted data.
    }
  }

  function persist() {
    if (!storage) return;
    try {
      storage.setItem(storageKey, JSON.stringify(Array.from(map.entries())));
    } catch {
      // Ignore quota or privacy-mode storage errors.
    }
  }

  function remember(
    key: string | null | undefined,
    fileId: number,
    scrollTop?: number | null,
    layoutKey?: string | null,
    selectedFileId?: number,
  ): boolean {
    if (!key) return false;
    const entry = normalizeEntry({ fileId, scrollTop, layoutKey, selectedFileId });
    if (!entry) return false;
    const previous = map.get(key);
    map.delete(key);
    map.set(key, entry);
    while (map.size > maxEntries) {
      const oldest = map.keys().next().value;
      if (oldest === undefined) break;
      map.delete(oldest);
    }
    if (!entriesEqual(previous, entry)) {
      persist();
      return true;
    }
    return false;
  }

  function get(key: string | null | undefined): ViewFocusEntry | null {
    if (!key) return null;
    const entry = map.get(key);
    if (!entry) return null;
    // Touch on access so the oldest unvisited view is evicted first; persist
    // the new order so a restart keeps the same eviction order.
    let wasMostRecent = false;
    for (const mapKey of map.keys()) wasMostRecent = mapKey === key;
    map.delete(key);
    map.set(key, entry);
    if (!wasMostRecent) persist();
    return { ...entry };
  }

  function peek(key: string | null | undefined): ViewFocusEntry | null {
    if (!key) return null;
    const entry = map.get(key);
    return entry ? { ...entry } : null;
  }

  function flush() {
    persist();
  }

  function size() {
    return map.size;
  }

  load();

  return {
    remember,
    get,
    peek,
    flush,
    size,
  };
}

export function buildViewFocusKey(libraryId: string | null | undefined, parts: Array<string | number>): string | null {
  if (!libraryId || parts.length === 0) return null;
  return JSON.stringify([libraryId, ...parts]);
}
