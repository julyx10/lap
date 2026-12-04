/// get the config stores - using lazy getters to avoid Pinia initialization issues
/**
 * @typedef {ReturnType<typeof useConfigStore> & {
 *   externalAppsFor: (kind: string) => any[],
 *   defaultExternalApp: (kind: string) => any,
 *   imageSearchThresholds: number[],
 *   similarImageSearchThreshold: number,
 *   smartTagSearchThreshold: number,
 *   similarPhotoGroupingThresholds: number[],
 *   faceClusterThresholds: number[],
 *   setViewBackground: (value: number) => void,
 *   cycleViewBackground: () => void,
 *   setLanguage: (language: string, options?: { fromUser?: boolean }) => Promise<void>,
 *   setVideoVolume: (value: number) => void,
 *   setVideoMuted: (value: boolean) => void,
 *   setShowSubfolderFiles: (value: boolean) => void,
 *   setFolderSort: (value: number) => void,
 * }} ConfigStore
 */

import { useConfigStore } from '@/stores/configStore';
import { useLibraryStore } from '@/stores/libraryStore';

// Lazy-initialized store instances
let _config = null;
let _libConfig = null;

// Getter that lazily initializes the config store
/** @type {ConfigStore} */
export const config = new Proxy(/** @type {any} */ ({}), {
  get(_, prop) {
    if (!_config) {
      _config = useConfigStore();
    }
    return _config[prop];
  },
  set(_, prop, value) {
    if (!_config) {
      _config = useConfigStore();
    }
    _config[prop] = value;
    return true;
  }
});

// Getter that lazily initializes the library store
/** @type {ReturnType<typeof useLibraryStore>} */
export const libConfig = new Proxy(/** @type {any} */ ({}), {
  get(_, prop) {
    if (!_libConfig) {
      _libConfig = useLibraryStore();
    }
    return _libConfig[prop];
  },
  set(_, prop, value) {
    if (!_libConfig) {
      _libConfig = useLibraryStore();
    }
    _libConfig[prop] = value;
    return true;
  }
});