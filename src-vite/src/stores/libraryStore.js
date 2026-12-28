/**
 * Library Store - Per-library configuration
 */
import { defineStore } from 'pinia';
import { getCurrentLibraryState, saveLibraryState, getAppConfig } from '@/common/api';
import { CULLING, LIB_ITEM } from '@/common/constants';
import { setThumbLibraryId } from '@/common/utils';
import { resetLibraryAccessibility } from '@/common/availability';

// The app-level deep watcher calls save() for every store mutation. Keep the
// last actual payload per library so runtime-only count refreshes do not turn
// into redundant backend writes, and serialize writes so an older snapshot can
// never overwrite a newer one out of order.
const lastSavedPayloads = new Map();
const pendingSaves = new Map();
let activeSavePromise = null;

function buildPersistableState(store) {
  // These panels obtain their counts from live grouped aggregates.
  // Keep the values in memory for rendering, but never persist them.
  const {
    counts: _libraryCounts,
    activateTick: _libraryActivateTick,
    ...libraryState
  } = store.library;
  const {
    counts: _albumCounts,
    activateTick: _albumActivateTick,
    ...albumState
  } = store.album;
  const {
    counts: _collectionCounts,
    activateTick: _collectionActivateTick,
    ...collectionState
  } = store.collection;
  const {
    counts: _tagCounts,
    activateTick: _tagActivateTick,
    recentIds: _tagRecentIds,
    ...tagState
  } = store.tag;
  return {
    library: libraryState,
    album: albumState,
    smartAlbum: store.smartAlbum,
    smartAlbums: store.smartAlbums,
    dedupPreferredFolderIds: store.dedupPreferredFolderIds,
    collection: collectionState,
    rating: store.rating,
    culling: store.culling,
    tag: tagState,
    calendar: store.calendar,
    camera: store.camera,
    location: store.location,
    search: store.search,
    destFolder: store.destFolder,
    person: store.person,
  };
}

export const createEmptyLibraryCounts = () => ({
  all: 0,
  favorite: 0,
  today: 0,
  recentlyAdded: 0,
  rated: 0,
  unrated: 0,
  ratings: { 1: 0, 2: 0, 3: 0, 4: 0, 5: 0 },
  culling: { [CULLING.PICK]: 0, [CULLING.REJECT]: 0, [CULLING.UNREVIEWED]: 0 },
});

export const useLibraryStore = defineStore('libraryStore', {
  state: () => ({
    // Current library ID (for saving)
    _libraryId: null,
    _initialized: false,


    // Per-library state
    /** @type {'main' | 'collection'} */
    activePane: 'main',

    /** @type {{ item: 'all-files' | 'favorites' | 'ratings' | 'culling' | 'subjects' | 'on-this-day' | 'recently-added', smartId: string | null, ratingsExpanded: boolean, cullingExpanded: boolean, subjectsExpanded: boolean, subjectCounts: Record<string, number>, counts: { all: number, favorite: number, today: number, recentlyAdded: number, rated: number, unrated: number, ratings: Record<number, number>, culling: Record<string, number> } }} */
    library: {
      item: LIB_ITEM.ALL,
      smartId: null,
      ratingsExpanded: true,
      cullingExpanded: true,
      subjectsExpanded: true,
      activateTick: 0,
      subjectCounts: {},
      counts: createEmptyLibraryCounts(),
    },

    /** @type {{ id: number, folderId: number | null, folderPath: string, selected: boolean, activateTick: number, counts: Record<string, number> }} */
    album: {
      id: 0,                  // current album id (0: show all files)
      folderId: null,         // current folder id
      folderPath: '',         // current folder path
      selected: false,        // album is selected
      activateTick: 0,        // increments on each album/folder click (even same target)
      counts: {},
    },

    /** @type {{ type: 'system' | 'custom', id: string | number | null }} */
    smartAlbum: {
      type: 'system',         // selected smart album type
      id: null,               // selected smart album id
    },

    /** @type {Array<{ id: string, name: string, description: string, source: 'rules', query: { version: number, match: 'all' | 'any', rules: Array<{ id: string, field: string, operator: string, value: any }> }, group: { type: number }, sort: { type: number, order: number }, coverFileId: number | null, count: number | null, createdAt: number, updatedAt: number }>} */
    smartAlbums: [],          // custom smart albums
    dedupPreferredFolderIds: [],

    /** @type {{ selectedId: number | null, quickCollectionId: number | null, activateTick: number, counts: Record<string, number> }} */
    collection: {
      selectedId: null,      // selected collection id
      quickCollectionId: null, // designated quick collection id (shortcut Q)
      activateTick: 0,
      counts: {},
    },

    /** @type {{ item: number | null }} */
    rating: {
      item: null,             // 0: unrated, 1-5: rated files
    },

    culling: {
      item: 'pick',
    },

    /** @type {{ id: number | null, multi: boolean, previousId: number | null, selectedIds: number[], excludedIds: number[], matchAny: boolean, collapsedTagIds: number[], recentIds: number[], activateTick: number, counts: Record<string, number> }} */
    tag: {
      id: null,
      multi: false,
      previousId: null,
      selectedIds: [],
      excludedIds: [],
      matchAny: false,
      collapsedTagIds: [],
      recentIds: [],
      activateTick: 0,
      counts: {},
    },

    /** @type {{ year: number | null, month: number | null, date: number | null }} */
    calendar: {
      year: null,             // selected year
      month: null,            // selected month (1-12)
      date: null,             // selected date (1-31), -1 means selecting a month
    },

    /** @type {{ make: string | null, model: string | null, lensMake: string | null, lensModel: string | null }} */
    camera: {
      make: null,             // selected camera make
      model: null,            // selected camera model
      lensMake: null,         // selected lens make
      lensModel: null,        // selected lens model
    },

    /** @type {{ cc: string | null, admin1: string | null, name: string | null }} */
    location: {
      cc: null,               // country code
      admin1: null,           // admin1 (state/province)
      name: null,             // location name
    },

    /** @type {{ id: number | null, name: string | null, groupId: number | null, groupName: string | null }} */
    person: {
      id: null,               // selected person id
      name: null,             // selected person name
      groupId: null,          // selected group photo-stream id
      groupName: null,        // selected group photo-stream name
    },

    /** @type {{ searchText: string, searchHistory: (string | { text: string, count: number | null })[], searchHistoryIndex: number }} */
    search: {
      searchText: '',         // AI search text
      searchHistory: [],      // AI search history
      searchHistoryIndex: -1, // current AI search history index
    },

    /** @type {{ albumId: number | null, folderId: number | null, folderPath: string | null, selected: boolean }} */
    destFolder: {
      albumId: null,          // destination album id
      folderId: null,         // destination folder id
      folderPath: null,       // destination folder path
      selected: false,        // destination album is selected
    },

    index: {
      status: 0,              // 0: idle, 1: indexing, 2: paused
      /** @type {number[]} */
      albumQueue: [],         // indexing album queue
      /** @type {Record<number, string>} */
      skipFiles: {},          // optional file to skip on the next scan, by album ID
      /** @type {number[]} */
      pausedAlbumIds: [],     // paused albums
      albumName: '',          // current album name
      phase: 'discovering',   // current scan phase
      discovered: 0,          // current album's discovered count
      processed: 0,           // current album's processed count
      searchReady: 0,         // current album's embedding-ready count
      indexed: 0,             // current album's indexed count
      total: 0,               // current album's total count
      searchTotal: 0,         // current album's searchable total
      failed: 0,              // current album's failed count
    },
  }),

  actions: {
    async init() {
      try {
        // Index progress is runtime-only now. Never carry a previous library's
        // queue or status across a switch/reload.
        Object.assign(this.index, {
          status: 0,
          albumQueue: [],
          pausedAlbumIds: [],
          albumName: '',
          phase: 'discovering',
          discovered: 0,
          processed: 0,
          searchReady: 0,
          indexed: 0,
          total: 0,
          searchTotal: 0,
          failed: 0,
          skipFiles: {},
        });

        // Get current library ID
        const appConfig = await getAppConfig();
        if (appConfig) {
          this._libraryId = appConfig.current_library_id;
          setThumbLibraryId(appConfig.current_library_id);
        }

        // Load library state from backend
        const backendState = await getCurrentLibraryState();
        if (backendState) {
          Object.keys(backendState).forEach(key => {
            if (key !== 'index' && this[key] !== undefined) {
              // Deep merge for objects (like album, search, etc) to preserve structure
              Object.assign(this[key], backendState[key]);
            }
          });
        }
        this.collection.selectedId = Number(this.collection.selectedId || 0) > 0
          ? Number(this.collection.selectedId)
          : null;
        this.collection.quickCollectionId = Number(this.collection.quickCollectionId || 0) > 0
          ? Number(this.collection.quickCollectionId)
          : null;

        if (this._libraryId) {
          lastSavedPayloads.set(this._libraryId, JSON.stringify(buildPersistableState(this)));
        }
        this._initialized = true;
      } catch (error) {
        console.error('Failed to initialize library state:', error);
        this._initialized = true;
      }
    },

    /**
     * Reset all per-library state to defaults and re-initialize from the
     * backend.  Called after `switchLibrary()` so the UI picks up the new
     * library's persisted state without a full page reload.
     */
    async reload() {
      resetLibraryAccessibility();
      this._initialized = false;
      if (activeSavePromise) await activeSavePromise;
      this.$reset();              // Pinia built-in: restore every field to its initial value
      await this.init();          // re-read current library id + state from backend
    },

    /**
     * Invalidate counts after album exclusions change. Real-time
     * aggregates are runtime-only; delayed counts are also cleared here before
     * their next explicit item activation. Folder file counts are ephemeral
     * and cleared separately via clearFolderFileCounts().
     */
    clearLazySidebarCounts() {
      this.library.counts = createEmptyLibraryCounts();
      this.library.subjectCounts = {};
      this.album.counts = {};
      this.tag.counts = {};
      this.collection.counts = {};
      if (Array.isArray(this.smartAlbums) && this.smartAlbums.some((album) => album?.count != null)) {
        this.smartAlbums = this.smartAlbums.map((album) => ({ ...album, count: null }));
      }
      const history = this.search.searchHistory;
      if (Array.isArray(history) && history.some((item) => typeof item !== 'string' && item?.count != null)) {
        this.search.searchHistory = history.map((item) =>
          typeof item === 'string' ? item : { ...item, count: null },
        );
      }
    },

    async save() {
      const libraryId = this._libraryId;
      if (!libraryId || !this._initialized) {
        if (activeSavePromise) await activeSavePromise;
        return;
      }

      const payload = JSON.stringify(buildPersistableState(this));
      if (!activeSavePromise && lastSavedPayloads.get(libraryId) === payload && !pendingSaves.has(libraryId)) {
        return;
      }

      pendingSaves.set(libraryId, payload);

      if (!activeSavePromise) {
        activeSavePromise = (async () => {
          while (pendingSaves.size > 0) {
            const [targetId, nextPayload] = pendingSaves.entries().next().value;
            pendingSaves.delete(targetId);
            if (lastSavedPayloads.get(targetId) === nextPayload) continue;
            try {
              await saveLibraryState(targetId, JSON.parse(nextPayload));
              lastSavedPayloads.set(targetId, nextPayload);
            } catch (error) {
              console.error('Failed to save library state:', error);
            }
          }
        })().finally(() => {
          activeSavePromise = null;
        });
      }

      await activeSavePromise;
    },
  },
});
