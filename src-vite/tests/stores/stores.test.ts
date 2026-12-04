import { beforeEach, describe, expect, it } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { useConfigStore } from '@/stores/configStore';
import { useLibraryStore } from '@/stores/libraryStore';
import { useUIStore } from '@/stores/uiStore';
import { SIDEBAR } from '@/shared/lib/constants';
import { defaultFileInfoFields } from '@/shared/lib/fileInfoFields';

describe('config store', () => {
  beforeEach(() => setActivePinia(createPinia()));

  it('starts with stable defaults', () => {
    const config = useConfigStore();
    expect(config.main.sidebarIndex).toBe(SIDEBAR.ALBUM);
    expect(config.settings.appearance).toBe(1);
    expect(config.settings.customThemes).toEqual([]);
    expect(config.infoPanel.fields).toEqual(defaultFileInfoFields);
    expect(config.externalAppsFor('image')).toEqual([]);
  });

  it('updates view background and wraps around', () => {
    const config = useConfigStore();
    config.setViewBackground(2);
    expect(config.settings.viewBackground).toBe(2);
    config.setViewBackground(5);
    config.cycleViewBackground();
    expect(config.settings.viewBackground).toBe(0);
  });

  it('updates settings and thresholds', () => {
    const config = useConfigStore();
    config.setFolderSort(3);
    config.setShowSubfolderFiles(true);
    config.setImageSearchModel(1);
    config.setVideoVolume(0.4);
    config.setVideoMuted(true);
    expect(config.settings.folderSort).toBe(3);
    expect(config.settings.showSubfolderFiles).toBe(true);
    expect(config.settings.imageSearch.model).toBe(1);
    expect(config.video.volume).toBe(0.4);
    expect(config.video.muted).toBe(true);
    expect(config.imageSearchThresholds).toHaveLength(4);
    expect(config.similarPhotoGroupingThresholds).toHaveLength(4);
  });

  it('normalizes custom themes and external apps', () => {
    const config = useConfigStore();
    config.setCustomThemes([{ id: 'x', name: 'X', appearance: 'dark', colors: {} }]);
    expect(config.settings.customThemes).toHaveLength(1);
    config.setExternalApps({
      image: { defaultId: 'a', apps: [{ id: 'a', name: 'A', path: '/a' }] },
      video: { defaultId: null, apps: [] },
    });
    expect(config.externalAppsFor('image')).toHaveLength(1);
    expect(config.defaultExternalApp('image')?.id).toBe('image:/a');
  });
});

describe('library store', () => {
  beforeEach(() => setActivePinia(createPinia()));

  it('starts with library defaults', () => {
    const library = useLibraryStore();
    expect(library.library.item).toBe('all-files');
    expect(library.library.activateTick).toBe(0);
    expect(library.album.id).toBe(0);
    expect(library.activePane).toBe('main');
  });
});

describe('ui store', () => {
  beforeEach(() => setActivePinia(createPinia()));

  it('tracks input handlers as a stack', () => {
    const ui = useUIStore();
    ui.pushInputHandler('a');
    ui.pushInputHandler('b');
    expect(ui.isInputActive('b')).toBe(true);
    expect(ui.isInputActive('a')).toBe(false);
    ui.popInputHandler();
    expect(ui.isInputActive('a')).toBe(true);
    ui.removeInputHandler('a');
    expect(ui.inputStack).toEqual([]);
  });

  it('tracks count requests and file versions', () => {
    const ui = useUIStore();
    ui.requestCountUpdate({ source: 'library', item: 'all-files' });
    expect(ui.countUpdateRequest).toEqual({ source: 'library', item: 'all-files' });
    expect(ui.countUpdateTick).toBe(1);
    ui.clearCountUpdateRequest();
    expect(ui.countUpdateRequest).toBeNull();
    expect(ui.getFileVersion('/a.jpg')).toBe(0);
    ui.updateFileVersion('/a.jpg');
    expect(ui.getFileVersion('/a.jpg')).toBe(1);
  });
});
