import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { SourceTextModule, SyntheticModule, createContext } from 'node:vm';
import { createState, addDuplicateFixtures } from '../demo-native/fixtures.mjs';

// Execute the actual browser adapter, replacing only Vue refs and browser APIs.
async function adapter(storage = new Map()) {
  const seed = addDuplicateFixtures(createState());
  const context = createContext({
    URL, console, queueMicrotask, setTimeout: () => 0, clearTimeout: () => {},
    innerWidth: 1200, innerHeight: 800,
    window: {}, location: { href: 'https://example.com/lap/demos/lap/index.html' },
    localStorage: {
      getItem: key => storage.get(key) ?? null,
      setItem: (key, value) => storage.set(key, value),
      removeItem: key => storage.delete(key),
    },
  });
  const module = new SourceTextModule(readFileSync(new URL('../demo-native/tauri.mjs', import.meta.url), 'utf8'), { context });
  await module.link(specifier => {
    if (specifier === 'vue') return new SyntheticModule(['ref'], function () { this.setExport('ref', value => ({ value })); }, { context });
    if (specifier === './fixtures.generated.json') return new SyntheticModule(['default'], function () { this.setExport('default', seed); }, { context });
    throw new Error(`Unexpected import: ${specifier}`);
  });
  await module.evaluate();
  return module.namespace;
}
const ids = rows => Array.from(rows, p => p.id).sort((a, b) => a - b);

test('browser filters restrict results without changing the unfiltered scope', async () => {
  const a = await adapter();
  const all = await a.invoke('get_query_file_ids', { params: { browserFilters: {} } });
  const rated = await a.invoke('get_query_files', { params: { browserFilters: { rating: 4, ratingOp: 'gte' } } });
  assert.equal(all.length, 20);
  assert(rated.length > 0 && rated.length < all.length);
  assert(rated.every(file => file.rating >= 4));
  const favorites = await a.invoke('get_query_files', { params: { browserFilters: { favorite: 1 } } });
  assert(favorites.length > 0 && favorites.every(file => file.is_favorite));
  const untagged = await a.invoke('get_query_files', { params: { browserFilters: { tags: 0 } } });
  assert(untagged.every(file => !file.has_tags));
});

test('sample semantic search respects explicit and empty scopes', async () => {
  const a = await adapter();
  const params = { searchText: 'landscape' };
  const all = await a.invoke('search_similar_images', { params });
  assert(all.length > 1);
  const scopeFileIds = [all[0].id];
  assert.deepEqual(ids(await a.invoke('search_similar_images', { params: { ...params, scopeFileIds } })), scopeFileIds);
  assert.deepEqual(ids(await a.invoke('search_similar_images', { params: { ...params, scopeFileIds: [] } })), []);
});

test('actual adapter exposes twenty records and two duplicate groups', async () => {
  const a = await adapter();
  assert.equal(a.demoBackend.query().length, 20);
  assert.deepEqual(Array.from(a.demoBackend.groups(), g => Array.from(g.items, i => i.file_id)), [[8, 20], [11, 19]]);
});
test('recently added uses the last 30 days of insertion time and combines with other filters', async () => {
  const a = await adapter();
  const addedSince = Math.floor(Date.now() / 1000) - 30 * 86400;
  const recent = a.demoBackend.query({ addedSince });
  assert.deepEqual(ids(recent), [1, 2, 3, 4, 5, 6, 7, 8]);
  const counts = await a.invoke('get_library_visible_counts');
  assert.equal(counts.recentlyAdded, recent.length);
  assert.deepEqual(
    ids(a.demoBackend.query({ addedSince, isFavorite: true })),
    ids(recent.filter((file) => file.is_favorite)),
  );
});
test('library statistics separate original item sizes from thumbnail cache size', async () => {
  const a = await adapter();
  const info = await a.invoke('get_library_info', { id: 1 });
  assert.equal(info.fileCount, 20);
  assert.equal(
    info.totalSize,
    a.demoBackend.query().reduce((total, file) => total + file.size, 0),
  );
  assert.equal(info.thumbCacheSize, undefined);
  assert.equal(await a.invoke('get_thumbnail_cache_size'), 20 * 128 * 1024);
});
test('actual batch metadata changes are visible to queries and survive reload', async () => {
  const storage = new Map(), a = await adapter(storage);
  await a.invoke('batch_update_file_metadata', { params: { fileIds: [2, 3], rating: 4, isFavorite: true, cullingFlag: 2 } });
  assert.deepEqual(ids(a.demoBackend.query({ rating: 4, isFavorite: true, cullingFlag: 2 })), [2, 3]);
  const reloaded = await adapter(storage);
  assert.deepEqual(ids(reloaded.demoBackend.query({ rating: 4 })), [2, 3]);
});
test('editable metadata persists in the browser catalog', async () => {
  const storage = new Map();
  const a = await adapter(storage);
  await a.invoke('edit_file_metadata', { fileIds: [1], changes: { e_title: 'New title', comments: '' } });
  const reloaded = await adapter(storage);
  const file = await reloaded.invoke('get_file_info', { fileId: 1 });
  assert.equal(file.e_title, 'New title');
  assert.equal(file.comments, '');
});
test('tag tree supports subtree queries and keeps assignments when a tag moves', async () => {
  const a = await adapter();
  const tags = await a.invoke('get_all_tags');
  const parent = tags.find(tag => tag.name === 'Outdoors');
  const child = tags.find(tag => tag.name === 'Nature');
  assert.equal(child.parent_id, parent.id);
  assert.equal(child.path, 'Outdoors|Nature');
  assert.equal(a.demoBackend.query({ tagId: parent.id }).length, parent.count);
  const files = ids(a.demoBackend.query({ tagId: child.id }));
  assert(files.length > 0);
  await a.invoke('move_tag', { tagId: child.id, parentId: null });
  assert.deepEqual(ids(a.demoBackend.query({ tagId: child.id })), files);
});
test('actual collection operations are idempotent and leave original folders intact', async () => {
  const a = await adapter(), before = a.demoBackend.state.photos[0].folder;
  await a.invoke('add_files_to_collection', { fileIds: [1, 2], collectionId: 2 });
  await a.invoke('add_files_to_collection', { fileIds: [1], collectionId: 2 });
  assert.deepEqual(ids(a.demoBackend.query({}, 2)), [1, 2]);
  assert.equal(a.demoBackend.state.photos[0].folder, before);
  await a.invoke('remove_files_from_collection', { fileIds: [1], collectionId: 2 });
  assert(!ids(a.demoBackend.query({}, 2)).includes(1));
});
test('actual move and search/type constraints combine', async () => {
  const a = await adapter();
  await a.invoke('move_file', { fileId: 1, newFolderId: 2 });
  assert.equal(a.demoBackend.state.photos[0].folder, 2);
  assert.deepEqual(ids(a.demoBackend.query({ searchFileName: 'Melk', searchFileType: 4, searchFolder: '/Pictures/Sample-Wikimedia/Travel 2024' })), [9]);
  assert.equal(a.demoBackend.query({ searchFileName: 'Melk', searchFileType: 4, searchFolder: '/Pictures/Sample-Wikimedia/Nature 2025' }).length, 0);
});
test('actual dedup keep choice controls deletion and remaining groups', async () => {
  const a = await adapter();
  await a.invoke('dedup_set_keep', { groupId: 8, fileId: 20 });
  assert.equal(a.demoBackend.groups()[0].items.find(i => i.file_id === 20).is_keep, 1);
  const { preview } = await a.invoke('dedup_delete', { request: { preview: true } });
  assert.equal(preview.fileCount, 2);
  assert.equal(a.demoBackend.query().length, 20);
  await a.invoke('dedup_delete', { request: { planToken: preview.token } });
  assert.equal(a.demoBackend.query().length, 18);
  assert.equal(a.demoBackend.groups().length, 0);
  assert(a.demoBackend.state.photos.find(p => p.id === 8).deleted);
});
test('thumbnail and preview mapping share one asset, including duplicate pairs', async () => {
  const a = await adapter();
  assert.equal(a.demoMediaUrl(20), a.demoMediaUrl(8));
  assert.equal(a.demoMediaUrl(19), a.demoMediaUrl(11));
  assert.equal(a.demoMediaUrl(1), 'https://example.com/lap/demos/lap/thumbnails/01.jpg');
  assert.equal(a.demoMediaUrl(999), '');
});


// Run the real demo entry with UI rendering stubbed, including saved-state restore.
async function startDemo(hash = "", saved = null) {
  const config = {
    main: { sidebarIndex: 1 }, leftPanel: { show: false }, rightPanel: {}, collectionTray: {}, dedup: {},
    settings: { language: "en", tabIndex: 0, face: { enabled: false }, grid: {} },
    $patch(value) { for (const key of Object.keys(value)) Object.assign(this[key], value[key]); },
    $subscribe() {},
  };
  const overlay = { value: null }, overlayBounds = { value: {} }, ui = {};
  const events = [], window = {};
  const browser = {
    URLSearchParams, location: { hash }, window,
    localStorage: { getItem: () => saved && JSON.stringify(saved), setItem() {} },
    document: { documentElement: { style: {} }, addEventListener() {} },
  };
  const constants = readFileSync(new URL('../../src-vite/src/common/constants.ts', import.meta.url), 'utf8').replace(/\/\/[^\n]*/g, '');
  const constantSource = ['SIDEBAR', 'SETTINGS_TAB', 'SETTINGS_BASE_WIDTH', 'SETTINGS_BASE_HEIGHT']
    .map(name => constants.match(new RegExp(`export const ${name} = [\\s\\S]*?;`))[0].replace(' as const', '')).join('\n');
  const stubs = {
    vue: { createApp: () => ({ use() {}, config: { globalProperties: {} }, mount() { events.push('mount'); } }),
      h() {}, nextTick: async () => {}, watch() {} },
    pinia: { createPinia() {} },
    'vue-router': { createRouter() {}, createMemoryHistory() {} },
    '@/common/i18n': { i18n: {}, loadLanguage: async language => {
      if (!['en', 'nl', 'zh-TW'].includes(language)) throw new Error('Unsupported language');
    }, initializeLanguage: async language => events.push(`language:${language}`) },
    '@/stores/configStore': { useConfigStore: () => config },
    '@/stores/libraryStore': { useLibraryStore: () => ({ init: async () => events.push('library'), smartAlbums: [1] }) },
    '@/stores/uiStore': { useUIStore: () => ui },
    '@/composables/useAppearance': { useAppTheme() {} },
    './tauri.mjs': { overlay, overlayBounds, notice: { value: null }, resetDemo() {}, invoke() {},
      closeDemoWindow() {}, WebviewWindow: class {
        constructor(label, bounds) { overlay.value = label; overlayBounds.value = bounds; }
      } },
  };
  const constantNames = ['SIDEBAR', 'SETTINGS_TAB', 'SETTINGS_BASE_WIDTH', 'SETTINGS_BASE_HEIGHT'];
  const actualConstants = new Function(`${constantSource.replaceAll('export const', 'const')} return { ${constantNames.join(',')} };`)();
  const dependencies = { ...browser, ...actualConstants };
  for (const values of Object.values(stubs)) Object.assign(dependencies, values);
  for (const name of ['Home', 'Settings', 'ImageViewer', 'ImageEditor', 'Montage', 'ToastContainer']) dependencies[name] = {};
  const entry = readFileSync(new URL('../demo-native/main.mjs', import.meta.url), 'utf8').replace(/^import .*;\n/gm, '');
  const AsyncFunction = (async () => {}).constructor;
  await new AsyncFunction(...Object.keys(dependencies), entry)(...Object.values(dependencies));
  return { config, overlay, overlayBounds, events, ui };
}

test('demo deep links override saved panels, reveal the sidebar and enable people', async () => {
  for (const [panel, index] of [['library', 0], ['albums', 1], ['smart-albums', 2], ['tags', 4], ['calendar', 5], ['people', 6], ['location', 7], ['camera', 8]]) {
    const demo = await startDemo(`#panel=${panel}`, { main: { sidebarIndex: 8 }, leftPanel: { show: false } });
    assert.equal(demo.config.main.sidebarIndex, index);
    assert.equal(demo.config.leftPanel.show, true);
    if (panel === 'people') assert.equal(demo.config.settings.face.enabled, true);
    assert.equal(demo.overlay.value, null);
  }
});

test('demo settings and language links are applied before showing the requested window', async () => {
  const demo = await startDemo('#panel=smart-albums&settings=search&lang=nl', { settings: { language: 'en', tabIndex: 8 } });
  assert.equal(demo.config.main.sidebarIndex, 2);
  assert.equal(demo.config.settings.tabIndex, 5);
  assert.equal(demo.config.settings.language, 'nl');
  assert.equal(demo.overlay.value, 'settings');
  assert(demo.overlayBounds.value.width > 0);
  assert.deepEqual(demo.events, ['language:nl', 'library', 'mount']);
  assert.equal(demo.ui.startupReady, true);
});

test('empty and unknown demo links preserve saved state and do not open settings', async () => {
  for (const hash of ['', '#panel=unknown&settings=unknown&lang=invalid', '#panel=constructor&settings=toString']) {
    const demo = await startDemo(hash, { main: { sidebarIndex: 4 }, settings: { language: 'nl', tabIndex: 9 } });
    assert.equal(demo.config.main.sidebarIndex, 4);
    assert.equal(demo.config.settings.language, 'nl');
    assert.equal(demo.config.settings.tabIndex, 9);
    assert.equal(demo.overlay.value, null);
  }
});


test('demo view links select map, filmstrip or the duplicates pane over saved state', async () => {
  for (const view of ['map', 'filmstrip', 'duplicates']) {
    const demo = await startDemo(`#view=${view}`, {
      settings: { grid: { viewMode: 'grid' } },
      rightPanel: { show: false, mode: 'info' }, dedup: { activeTab: 'similar' },
    });
    if (view === 'duplicates') {
      assert.equal(demo.config.rightPanel.show, true);
      assert.equal(demo.config.rightPanel.mode, 'dedup');
      assert.equal(demo.config.dedup.activeTab, 'duplicates');
    } else {
      assert.equal(demo.config.settings.grid.viewMode, view);
    }
  }
  const demo = await startDemo('#view=unknown', {
    settings: { grid: { viewMode: 'filmstrip' } },
    rightPanel: { show: false, mode: 'info' }, dedup: { activeTab: 'similar' },
  });
  assert.equal(demo.config.settings.grid.viewMode, 'filmstrip');
  assert.equal(demo.config.rightPanel.show, false);
  assert.equal(demo.config.rightPanel.mode, 'info');
  assert.equal(demo.config.dedup.activeTab, 'similar');
});


test('album subfolders expose tree entries rather than path strings', async () => {
  const a = await adapter();
  const albums = await a.invoke('get_all_albums');
  const children = await a.invoke('list_album_subfolders', { path: albums[0].path });
  assert(children.length > 0);
  assert(children.every(child => typeof child.name === 'string' && typeof child.has_subfolders === 'boolean'));
  assert(children.every(child => !child.name.includes('/')));
});

test('capture demo searches sample locations and restores original date and GPS', async () => {
  const a = await adapter();
  const original = await a.invoke('preview_native_capture', { fileId: 1 });
  assert(Number.isFinite(original.taken_date));
  const found = await a.invoke('search_geo_locations', { query: original.geo_name, limit: 1 });
  assert.equal(found.length, 1);
  assert.equal(found[0].geo_name, original.geo_name);
  await a.invoke('edit_capture_metadata', { fileIds: [1], changes: { dateMode: 'clear', gpsMode: 'clear' } });
  const [restored] = await a.invoke('edit_capture_metadata', {
    fileIds: [1], changes: { dateMode: 'reset', gpsMode: 'reset' },
  });
  assert.equal(restored.taken_date, original.taken_date);
  assert.equal(restored.gps_latitude, original.gps_latitude);
});

test('simulated viewer windows retain startup parameters and their own identity', async () => {
  const a = await adapter();
  const viewer = new a.WebviewWindow('imageviewer', { url: '/image-viewer?fileId=8&compareMode=1&forceSplitCount=2' });
  assert.equal(viewer.label, 'imageviewer');
  assert.equal(a.getCurrentWebviewWindow('imageviewer').label, 'imageviewer');
  assert.equal(new URLSearchParams(a.demoWindowSearch.value).get('fileId'), '8');
  assert.equal(new URLSearchParams(a.demoWindowSearch.value).get('compareMode'), '1');
  const editor = new a.WebviewWindow('imageeditor', { url: '/image-editor?fileId=9' });
  assert.equal(new URLSearchParams(a.demoWindowSearch.value).get('fileId'), '9');
  await editor.close();
  assert.equal(a.overlay.value, 'imageviewer');
  assert.equal(new URLSearchParams(a.demoWindowSearch.value).get('fileId'), '8');
  await a.closeDemoWindow();
  assert.equal(a.overlay.value, null);
  assert.equal(await a.WebviewWindow.getByLabel('imageviewer'), null);
  const size = (await a.getCurrentWebviewWindow().innerSize()).toLogical(1);
  const position = (await a.getCurrentWebviewWindow().outerPosition()).toLogical(1);
  assert.equal(size.width, 1200);
  assert.equal(position.x, 0);
});
