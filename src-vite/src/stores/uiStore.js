
import { defineStore } from 'pinia';

// Entries beyond this count are recycled, oldest first.
const FILE_VERSION_CAP = 20000;
const FILE_VERSION_CHECK_INTERVAL = 4096;

export const useUIStore = defineStore('ui', {
  state: () => ({
    activePane: 'content',
    startupReady: false,
    inputStack: [],
    fileVersions: {},
    fileVersionClock: 0,
    // A count is written only in response to an explicit sidebar item activation.
    // Content consumes this after its matching query has completed.
    countUpdateRequest: null,
    countUpdateTick: 0,
    mapActive: false,
    activeAdjustments: {
      filePath: null,
      brightness: 0,
      contrast: 0,
      saturation: 100,
      hue: 0,
      blur: 0,
      filter: null,
      resize: null
    }
  }),
  getters: {
    isInputActive: (state) => (name) => {
      return state.inputStack.length > 0 && state.inputStack[state.inputStack.length - 1] === name;
    },
    getFileVersion: (state) => (filePath) => {
      return state.fileVersions[filePath] || 0;
    },
    hasActiveChanges: (state) => (fileInfo) => {
      if (!state.activeAdjustments.filePath || !fileInfo) return false;
      if (state.activeAdjustments.filePath !== fileInfo.file_path) return false;

      const adj = state.activeAdjustments;
      const hasAdjustments = adj.brightness !== 0 || 
                             adj.contrast !== 0 || 
                             adj.saturation !== 100 || 
                             adj.hue !== 0 || 
                             adj.blur !== 0 || 
                             !!adj.filter;

      let hasResize = false;
      if (adj.resize) {
        hasResize = Math.round(adj.resize.width) !== Math.round(fileInfo.width) || 
                    Math.round(adj.resize.height) !== Math.round(fileInfo.height);
      }

      return hasAdjustments || hasResize;
    }
  },
  actions: {
    requestCountUpdate(request) {
      this.countUpdateRequest = request;
      this.countUpdateTick++;
    },
    clearCountUpdateRequest() {
      this.countUpdateRequest = null;
    },
    setActivePane(pane) {
      this.activePane = pane;
    },
    pushInputHandler(name) {
      this.inputStack.push(name);
    },
    popInputHandler() {
      this.inputStack.pop();
    },
    removeInputHandler(name) {
      const index = this.inputStack.indexOf(name);
      if (index !== -1) {
        this.inputStack.splice(index, 1);
      }
    },
    updateFileVersion(filePath) {
      // A version only has to answer "did this path change since I last read
      // it", so it is taken from a store-wide clock instead of counted per
      // path: a value issued after an entry was recycled is still larger than
      // any value read before, so a holder of an older version never misses a
      // change.
      this.fileVersionClock += 1;
      // Re-inserting moves the path to the end, so key order is recency order.
      delete this.fileVersions[filePath];
      this.fileVersions[filePath] = this.fileVersionClock;
      if (this.fileVersionClock % FILE_VERSION_CHECK_INTERVAL === 0) this.recycleFileVersions();
    },
    recycleFileVersions() {
      // A scan bumps every thumbnail it writes; without a cap a long session
      // keeps one entry per path it has ever shown.
      const paths = Object.keys(this.fileVersions);
      if (paths.length <= FILE_VERSION_CAP) return 0;
      const keepFrom = paths.length - FILE_VERSION_CAP;
      for (let index = 0; index < keepFrom; index += 1) {
        delete this.fileVersions[paths[index]];
      }
      return keepFrom;
    },
    setMapActive(active) {
      this.mapActive = !!active;
    },
    setActiveAdjustments(filePath, adjustments) {
      this.activeAdjustments = {
        ...this.activeAdjustments,
        filePath,
        ...adjustments
      };
    },
    clearActiveAdjustments() {
      this.activeAdjustments = {
        filePath: null,
        brightness: 0,
        contrast: 0,
        saturation: 100,
        hue: 0,
        blur: 0,
        filter: null,
        resize: null
      };
    }
  },
});
