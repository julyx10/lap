import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import ts from 'typescript';
import { computed, markRaw, reactive, ref } from 'vue';

function moduleBody(path) {
  const source = fs.readFileSync(new URL(path, import.meta.url), 'utf8');
  return ts.transpile(source.replace(/^import[\s\S]*?from ['"][^'"]+['"];?\n/gm, '').replace(/export /g, ''), { target: ts.ScriptTarget.ES2022 });
}
const libConfig = { _libraryId: 'offline-test', album: { id: 1 }, activePane: 'album' };
const clipboardUtils = fs.readFileSync(new URL('../src/common/utils.ts', import.meta.url), 'utf8');
const getClipboardItemPaths = new Function(
  ts.transpile(clipboardUtils.slice(
    clipboardUtils.indexOf('export function getClipboardItemPaths'),
    clipboardUtils.indexOf('// With no grouping argument, File Info copies exactly the file it shows.'),
  ).replace('export function', 'function'), { target: ts.ScriptTarget.ES2022 })
    + '; return getClipboardItemPaths;'
)();
const availability = new Function('reactive', 'libConfig', moduleBody('../src/common/availability.ts') + '; return { isOriginalStorageUnavailable, isOriginalUnavailable, setAlbumAccessibility, setFileAccessibility, setFolderAccessibility, resetFileAccessibility, resetLibraryAccessibility, requiresOriginalAction, requiresLocalContent };')(reactive, libConfig);
const { isOriginalStorageUnavailable, isOriginalUnavailable, setAlbumAccessibility, setFileAccessibility, setFolderAccessibility, resetFileAccessibility, resetLibraryAccessibility, requiresOriginalAction, requiresLocalContent } = availability;

test('offline state does not remove catalog data and follows reconnection, individual files and library scope', () => {
  const file = { id: 42, album_id: 1, album_accessible: true, file_path: '/photos/sub/image.jpg', rating: 5, thumbnail: 'cached' };
  setAlbumAccessibility(1, false);
  assert.equal(isOriginalUnavailable(file), true);
  assert.equal(file.thumbnail, 'cached');
  setAlbumAccessibility(1, true);
  setFolderAccessibility('/photos/sub', false);
  assert.equal(isOriginalUnavailable(file), true);
  assert.equal(isOriginalUnavailable({ ...file, file_path: '/photos/sub-other/image.jpg' }), false);
  setFolderAccessibility('/photos/sub', true);
  assert.equal(isOriginalUnavailable(file), false);
  setFileAccessibility(file.file_path, false);
  assert.equal(isOriginalUnavailable(file), true);
  libConfig._libraryId = 'other-library';
  assert.equal(isOriginalUnavailable(file), false);
  libConfig._libraryId = 'offline-test';
  resetFileAccessibility();
  assert.equal(isOriginalUnavailable(file), false);
});

const source = fs.readFileSync(new URL('../src/common/fileMenu.ts', import.meta.url), 'utf8');
const iconNames = source.match(/import \{([^}]+)\} from '@\/common\/icons'/)[1].split(',').map(s => s.trim()).filter(Boolean);
const config = { main: { sidebarIndex: 1 }, settings: { face: { enabled: true } }, externalAppsFor: () => [{ id: 'editor', name: 'Editor' }], defaultExternalApp: () => null };
const useFileMenuItems = new Function('computed', 'markRaw', 'config', 'libConfig', 'SIDEBAR', 'DEFAULT_PLATFORM', 'getShortcutLabel', 'isOriginalStorageUnavailable', 'isOriginalUnavailable', 'requiresOriginalAction', 'requiresLocalContent', 'isPreviewOnlyDocument', 'isWin', ...iconNames, moduleBody('../src/common/fileMenu.ts') + '; return useFileMenuItems;')(
  computed, markRaw, config, libConfig, { ALBUM: 1 }, '', () => '', isOriginalStorageUnavailable, isOriginalUnavailable, requiresOriginalAction, requiresLocalContent, () => false, true, ...iconNames.map(() => ({})),
);
const words = () => new Proxy({}, { get: (_, key) => String(key) });
const locale = ref({ menu: { file: words(), meta: words() }, rating: words(), culling: words() });
const allItems = items => items.flatMap(item => [item, ...allItems(item.children || [])]);
const action = (items, name) => allItems(items).find(item => item.action?.actionName === name);

test('single-file collection removal follows the active scope and works offline', () => {
  const file = ref({ id: 42, file_type: 1, album_accessible: false, file_path: '/offline.jpg' });
  const inCollection = ref(false);
  const called = [];
  const menu = useFileMenuItems(file, locale, true, key => key, name => called.push(name), { inCollection });
  assert.equal(action(menu.value, 'remove-from-collection').hidden, true);
  inCollection.value = true;
  const item = action(menu.value, 'remove-from-collection');
  assert.equal(item.hidden, false);
  assert.equal(item.disabled, false);
  item.action();
  assert.deepEqual(called, ['remove-from-collection']);
  const viewerMenu = useFileMenuItems(file, locale, true, key => key, () => {});
  assert.equal(action(viewerMenu.value, 'remove-from-collection').hidden, true);
});

test('single and selection menus omit duplicate organization controls and keep collection removal above trash', () => {
  for (const selectMode of [false, true]) {
    const menu = useFileMenuItems(ref({ id: 42, file_type: 1 }), locale, true, key => key, () => {}, {
      selectMode: ref(selectMode), selectionCount: ref(2), selectionMediaKind: ref('image'),
      inCollection: ref(true), selectionInCollection: ref(true),
    }).value;
    for (const name of ['favorite', 'favorite-all', 'unfavorite-all', 'rating-5', 'culling-pick', 'tag', 'add-to-collection']) {
      assert.equal(action(menu, name), undefined, name);
    }
    const trashIndex = menu.findIndex(item => item.action?.actionName === 'trash');
    assert.equal(menu[trashIndex - 1].action.actionName, selectMode ? 'remove-selected-from-collection' : 'remove-from-collection');
    assert.ok(menu.every((item, index) => item.label !== '-' || menu[index + 1]?.label !== '-'));
  }
});

test('folder exploration follows similar and person search and works without the original', () => {
  const file = ref({ id: 42, album_id: 1, album_accessible: false, file_type: 1, file_path: '/photos/image.jpg' });
  const called = [];
  const menu = useFileMenuItems(file, locale, true, key => key, name => called.push(name));
  const actions = menu.value.map(item => item.action?.actionName);
  const index = actions.indexOf('search-similar');
  assert.deepEqual(actions.slice(index, index + 3), ['search-similar', 'find-person', 'explore-same-folder']);
  const item = action(menu.value, 'explore-same-folder');
  assert.equal(item.disabled, false);
  item.action();
  assert.deepEqual(called, ['explore-same-folder']);
});

test('single-file menu retains preview and catalog actions and blocks original-file operations while offline', () => {
  const file = ref({ id: 42, album_id: 1, album_accessible: false, file_type: 1, has_embedding: true, file_path: '/photos/offline.jpg' });
  setAlbumAccessibility(1, false);
  const called = [];
  const menu = useFileMenuItems(file, locale, true, key => key, name => called.push(name));
  for (const name of ['edit', 'print', 'rename', 'copy', 'move-within-library', 'move-to-folder', 'copy-to-folder', 'trash', 'reveal', 'refresh-file-info', 'set-desktop-wallpaper', 'open-external-app:editor']) {
    assert.equal(action(menu.value, name).disabled, true, name);
    action(menu.value, name).action();
  }
  assert.deepEqual(called, []);
  for (const name of ['open', 'set-album-cover']) {
    assert.equal(action(menu.value, name).disabled, false, name);
    action(menu.value, name).action();
  }
  assert.ok(called.includes('set-album-cover'));

  setAlbumAccessibility(1, true);
  assert.equal(action(menu.value, 'copy').disabled, false);
  assert.equal(action(menu.value, 'rename').disabled, false);
  action(menu.value, 'rename').action();
  assert.equal(called.at(-1), 'rename');
});

test('clipboard menu blocks offline storage and leaves individual RAW pair checks to copy', () => {
  const file = ref({
    album_id: 1, file_type: 3, media_subtype: 'raw_jpeg_pair',
    file_path: '/photos/pair.nef', live_photo_video_path: '/photos/pair.jpg',
  });
  const called = [];
  const menu = useFileMenuItems(file, locale, true, key => key, name => called.push(name));
  try {
    setFileAccessibility(file.value.file_path, false);
    assert.equal(action(menu.value, 'rename').disabled, true);
    assert.equal(action(menu.value, 'copy').disabled, false);
    action(menu.value, 'copy').action();
    assert.deepEqual(called, ['copy']);

    setFolderAccessibility('/photos', false);
    assert.equal(action(menu.value, 'copy').disabled, true);
    action(menu.value, 'copy').action();
    assert.deepEqual(called, ['copy']);

    setFolderAccessibility('/photos', true);
    setAlbumAccessibility(1, false);
    assert.equal(action(menu.value, 'copy').disabled, true);
  } finally {
    setAlbumAccessibility(1, true);
    resetFileAccessibility();
  }
});

test('mixed availability blocks the entire selection rather than silently skipping offline files', () => {
  const unavailable = ref(true);
  const storageUnavailable = ref(true);
  const menu = useFileMenuItems(ref(null), locale, true, key => key, () => {}, {
    selectMode: ref(true), selectionMediaKind: ref('image'), selectionCount: ref(3), selectionHasUnavailable: unavailable, selectionStorageUnavailable: storageUnavailable,
  });
  assert.equal(action(menu.value, 'refresh-file-info').disabled, true);
  assert.equal(action(menu.value, 'create-montage').disabled, true);
  assert.equal(action(menu.value, 'copy').disabled, true);
  assert.equal(menu.value[2].disabled, true);
  assert.equal(action(menu.value, 'compare-selected-images').disabled, false);
  storageUnavailable.value = false;
  assert.equal(action(menu.value, 'copy').disabled, false);
  assert.equal(action(menu.value, 'refresh-file-info').disabled, true);
  unavailable.value = false;
  assert.equal(action(menu.value, 'refresh-file-info').disabled, false);
  assert.equal(action(menu.value, 'copy').disabled, false);
});

const imageSource = fs.readFileSync(new URL('../src/components/Image.vue', import.meta.url), 'utf8');
const fallbackBody = ts.transpile(imageSource.slice(imageSource.indexOf('async function showOfflinePreview'), imageSource.indexOf('// Watch file changes and the selected RAW preview source.')), { target: ts.ScriptTarget.ES2022 });
function previewFixture({ backend = false, thumbnail = true } = {}) {
  const deps = {
    currentLoadingId: ref(1), loadingTimeout: null, isLoading: ref(true), rawRequestPending: ref(true),
    imageFilePath: ref(['/old.jpg', '']), imageSrc: ref(['old-image', '']), activeImage: ref(0),
    imageNaturalSize: ref([{ width: 512, height: 256 }, { width: 0, height: 0 }]),
    imageSize: ref([{ width: 512, height: 256 }, { width: 0, height: 0 }]), scale: ref([1, 1]),
    maxScale: ref(10), offlinePreview: ref(false), preloadCache: new Map(), props: { fileId: 42, fileVersion: 1 },
    getPreviewUrl: () => 'preview://localhost/test/42?v=1',
    getEffectiveThumbnailSrc: async () => thumbnail ? 'thumbnail' : '',
    loadPlaceholderResource: async src => {
      if (!src || (src.startsWith('preview:') && !backend)) throw Error('No cache');
      return { src, naturalWidth: 512, naturalHeight: 256 };
    },
    position: ref([{ x: 0, y: 0 }, { x: 0, y: 0 }]), isZoomFit: ref(false), loadError: ref(false),
    setImageSlot: (slot, path, src) => { deps.imageFilePath.value[slot] = path; deps.imageSrc.value[slot] = src; },
    onImageReady: slot => { deps.activeImage.value = slot; },
  };
  const showOfflinePreview = new Function('deps', 'const {' + Object.keys(deps).join(',') + '} = deps; ' + fallbackBody + '; return showOfflinePreview;')(deps);
  return { deps, showOfflinePreview };
}

test('offline preview prefers existing preview cache, then falls back to a thumbnail', async () => {
  const preview = previewFixture({ backend: true });
  await preview.showOfflinePreview('/offline.jpg', 1);
  assert.equal(preview.deps.offlinePreview.value, true);
  assert.ok(preview.deps.imageSrc.value[1].includes('cachedOnly=true'));
  assert.equal(preview.deps.isLoading.value, false);
  const thumbnail = previewFixture();
  await thumbnail.showOfflinePreview('/offline.jpg', 1);
  assert.equal(thumbnail.deps.offlinePreview.value, true);
  assert.equal(thumbnail.deps.imageSrc.value[1], 'thumbnail');
});

test('offline preview keeps already displayed pixels and clears previous-file pixels when no cache exists', async () => {
  const current = previewFixture();
  await current.showOfflinePreview('/old.jpg', 1);
  assert.equal(current.deps.imageSrc.value[0], 'old-image');
  assert.equal(current.deps.offlinePreview.value, true);
  const missing = previewFixture({ thumbnail: false });
  await missing.showOfflinePreview('/offline.jpg', 1);
  assert.equal(missing.deps.offlinePreview.value, true);
  assert.deepEqual(missing.deps.imageSrc.value, ['', '']);
  assert.equal(missing.deps.loadError.value, true);
});

test('a delayed offline preview cannot replace a more recently selected file', async () => {
  const fixture = previewFixture();
  let resolve;
  fixture.deps.preloadCache.set('/offline.jpg', new Promise(done => { resolve = done; }));
  const loading = fixture.showOfflinePreview('/offline.jpg', 1);
  fixture.deps.currentLoadingId.value = 2;
  resolve({ src: 'cached' });
  await loading;
  assert.deepEqual(fixture.deps.imageSrc.value, ['old-image', '']);
  assert.equal(fixture.deps.offlinePreview.value, false);
});

const contentSource = fs.readFileSync(new URL('../src/components/Content.vue', import.meta.url), 'utf8');
const dragBody = ts.transpile(contentSource.slice(contentSource.indexOf('function markContentInternalDrag('), contentSource.indexOf('const isProcessing = ref(false);')), { target: ts.ScriptTarget.ES2022 });
function dragFixture(collection = false) {
  const files = [
    { id: 1, album_id: 10, file_path: '/online.jpg', isSelected: true },
    { id: 2, album_id: 20, file_path: '/offline.jpg', isSelected: true },
  ];
  setAlbumAccessibility(10, true);
  setAlbumAccessibility(20, false);
  const calls = { started: 0, previews: 0, hydrated: 0, preflight: [], added: [], transfers: 0 };
  const deps = {
    fileList: ref([files[0]]), selectedCount: ref(2),
    isFileActionBusy: ref(false),
    withFileTransferAction: async action => action(),
    withFileTransferProgress: async (copy, target, total, action) => action(() => {}),
    withFileTransferBatch: async action => action(null),
    document: { getElementById: () => ({ querySelector: () => null }), addEventListener: () => {}, documentElement: { addEventListener: () => {}, removeEventListener: () => {} } },
    MAX_NATIVE_DRAG_FILES: 1000, createDragPreview: () => { calls.previews++; return []; }, onContentWindowLeave: () => {},
    isRealFileItem: () => true, isContentInternalDrag: ref(false),
    getActionableSelectedItems: () => deps.fileList.value,
    getActionableSelectedItemsForAction: async () => { calls.hydrated++; return files; },
    isOriginalUnavailable,
    draggedFileIds: ref(new Set()), createDragGhost: () => { calls.started++; },
    tauriEmit: async () => {}, updateContentDragPosition: () => {},
    updateDragGhostModifier: () => {}, isCopyDragModifier: () => false,
    removeDragGhost: () => {},
    requireOriginalFiles: async selected => { calls.preflight.push(selected.map(file => file.id)); return !selected.some(isOriginalUnavailable); },
    confirmLargeBatch: async () => { calls.transfers++; return true; },
    addFilesToCollection: async (id, selected) => { calls.added.push([id, selected]); return { added: selected.length, skipped: 0 }; },
    t: key => key, toast: { success: () => {}, info: () => {} },
    libConfig: { activePane: 'album', _libraryId: 'library' },
    currentContentRequestId: 1,
    ref,
    nextTick: fn => Promise.resolve().then(fn),
  };
  const result = new Function('deps', 'const {' + Object.keys(deps).join(',') + '} = deps; let pointerDragUsesSelection = false; let pointerDragFiles = null; let nativeDragFiles = null; let nativeDragPreview = []; const pointerDropTarget = ' + JSON.stringify({ dataset: collection ? { collectionDropId: '7' } : { fileDropPath: '/destination', fileDropAlbumId: '10' } }) + '; ' + dragBody + '; return { markContentInternalDrag, clearContentInternalDrag };')(deps);
  return { ...result, deps, calls, files };
}

test('folder drops preflight the complete selection before transferring any files', async () => {
  const fixture = dragFixture();
  fixture.markContentInternalDrag({ event: {}, index: 0, hotspotXRatio: 0, hotspotYRatio: 0 });
  await fixture.clearContentInternalDrag({ type: 'pointerup' });
  assert.deepEqual(fixture.calls.preflight, [[1, 2]]);
  assert.equal(fixture.calls.transfers, 0);
});

test('offline files can still be dragged into a collection without original-file checks', async () => {
  const fixture = dragFixture(true);
  fixture.deps.fileList.value = [fixture.files[1]];
  fixture.markContentInternalDrag({ event: {}, index: 0, hotspotXRatio: 0, hotspotYRatio: 0 });
  assert.equal(fixture.calls.started, 1);
  await fixture.clearContentInternalDrag({ type: 'pointerup' });
  assert.deepEqual(fixture.calls.added, [[7, [1, 2]]]);
  assert.deepEqual(fixture.calls.preflight, []);
});

const dedupSource = fs.readFileSync(new URL('../src/components/DedupPane.vue', import.meta.url), 'utf8');
function extractFunction(source, name, next) {
  return ts.transpile(source.slice(source.indexOf(name), source.indexOf(next, source.indexOf(name))), { target: ts.ScriptTarget.ES2022 });
}

test('RAW grouping reconciles catalog pairs before refreshing the current view', async () => {
  const calls = [];
  let toggle;
  const pending = ref(false);
  const deps = {
    watch: (_source, callback) => { toggle = callback; },
    config: { settings: { groupRawJpegPairs: false } },
    libConfig,
    isUpdatingRawGrouping: pending,
    reconcileRawJpegPairs: async (libraryId, enabled) => { calls.push(['pairs', libraryId, enabled]); },
    updateContent: async (...args) => { calls.push(['refresh', ...args]); },
    refreshLibraryTotalCount: async () => { calls.push(['count']); },
  };
  const wait = new Function(...Object.keys(deps),
    extractFunction(contentSource, 'let rawGroupingUpdate =', '/// watch appearance')
    + '; return () => rawGroupingUpdate;'
  )(...Object.values(deps));
  for (const enabled of [true, false]) {
    toggle([enabled, libConfig._libraryId]);
    assert.equal(pending.value, true);
    await wait();
    assert.deepEqual(calls.splice(0), [
      ['pairs', libConfig._libraryId, enabled], ['refresh', true, false], ['count'],
    ]);
    assert.equal(pending.value, false);
  }
});

test('complete RAW pairs use the file clipboard format without a single-image preview', () => {
  const config = { settings: { groupRawJpegPairs: true } };
  const fileActions = fs.readFileSync(new URL('../src/common/fileActions.ts', import.meta.url), 'utf8');
  const body = fileActions.slice(fileActions.indexOf('export function getClipboardFilePaths('), fileActions.indexOf('export interface CopyFilesResult'));
  const getPaths = new Function('getClipboardItemPaths', ts.transpile(body.replace('export function', 'function')) + '; return getClipboardFilePaths;')(getClipboardItemPaths);
  const resolve = (files, limit) => getPaths(files, config.settings.groupRawJpegPairs, limit);
  const pair = { file_path: '/photos/a.nef', media_subtype: 'raw_jpeg_pair', live_photo_video_path: '/photos/a.jpg' };
  assert.deepEqual(resolve([pair]), { paths: ['/photos/a.nef', '/photos/a.jpg'], filesOnly: true });
  assert.deepEqual(resolve([pair], 1), { paths: [], filesOnly: false });
  config.settings.groupRawJpegPairs = false;
  assert.deepEqual(resolve([pair]), { paths: ['/photos/a.nef'], filesOnly: false });
  const live = { file_path: '/photos/live.heic', media_subtype: 'live_photo', live_photo_video_path: '/photos/live.mov' };
  assert.deepEqual(resolve([live]), { paths: ['/photos/live.heic', '/photos/live.mov'], filesOnly: true });
});

test('clipboard selection checks and hydrates only the items it can copy', async () => {
  const files = Array.from({ length: 11 }, (_, index) => ({ id: index + 1, offline: index === 10 }));
  const selectedFiles = ref(files);
  const fetched = [];
  const deps = {
    computed, selectedFiles, selectedFileIds: new Set(files.map(file => file.id)),
    selectionAccessFiles: ref(files), libConfig,
    isOriginalStorageUnavailable: file => file.offline,
    getFilesByIds: async ids => { fetched.push(ids); return files.filter(file => ids.includes(file.id)); },
  };
  const selection = new Function(...Object.keys(deps),
    extractFunction(contentSource, 'const CLIPBOARD_SELECTION_LIMIT =', 'let selectionAccessRequest =')
    + extractFunction(contentSource, 'async function getSelectedItemsForClipboard(', '// Track last visible range')
    + '; return { selectionStorageUnavailable, getSelectedItemsForClipboard };'
  )(...Object.values(deps));
  assert.equal(selection.selectionStorageUnavailable.value, false);
  assert.equal((await selection.getSelectedItemsForClipboard()).length, 10);
  assert.deepEqual(fetched, []);

  selectedFiles.value = files.slice(0, 9);
  assert.equal(selection.selectionStorageUnavailable.value, false);
  assert.deepEqual((await selection.getSelectedItemsForClipboard()).map(file => file.id), files.slice(0, 10).map(file => file.id));
  assert.deepEqual(fetched, [[10]]);

  selectedFiles.value = [...files.slice(0, 9), files[10]];
  assert.equal(selection.selectionStorageUnavailable.value, true);
});

test('selection context menu resolves unloaded clipboard candidates before displaying copy', async () => {
  const copy = { action: { actionName: 'copy' }, disabled: false };
  const items = ref([]);
  const files = [{ id: 1 }];
  const deps = {
    selectMode: ref(true), uiStore: { inputStack: [] }, fileList: ref(files),
    isRealFileItem: file => !!file, selectedFileIds: new Set([1, 2]), selectedItemIndex: ref(0),
    selectedFilesVersion: ref(1), libConfig, moreActionMenuItems: items,
    selectionMenuItems: ref([copy]), nextTick: () => {},
    getSelectedItemsForClipboard: async showError => {
      assert.equal(showError, false);
      return [...files, { id: 2, offline: true }];
    },
    isOriginalStorageUnavailable: file => !!file.offline,
  };
  const open = new Function(...Object.keys(deps),
    extractFunction(contentSource, 'function handleSelectionContextMenu(', '// Opens a More-actions submenu')
      + '; return handleSelectionContextMenu;'
  )(...Object.values(deps));
  open(0, { clientX: 0, clientY: 0 });
  assert.equal((await items.value())[0].disabled, true);
});

test('image viewer copy action follows RAW grouping for the active file', async () => {
  const viewer = fs.readFileSync(new URL('../src/views/ImageViewer.vue', import.meta.url), 'utf8');
  const calls = [];
  const file = { file_path: '/photos/active.nef', live_photo_video_path: '/photos/active.jpg', media_subtype: 'raw_jpeg_pair' };
  const deps = {
    getActiveFilePane: () => 'right',
    getFileInfoByPane: pane => { assert.equal(pane, 'right'); return file; },
    copyFilesToClipboard: async (files, options) => {
      calls.push(['copy', getClipboardItemPaths(files[0], options.groupRawJpegPairs)]);
      return { copiedCount: 1 };
    },
    config: { settings: { groupRawJpegPairs: false } },
    checkFileAccessibility: async path => { calls.push(['check', path]); return true; },
    copyImages: async paths => { calls.push(['copy', paths]); return paths.length; },
    toast: { success: () => {}, warning: () => {}, error: () => {} },
    t: key => key,
  };
  const handle = new Function(...Object.keys(deps),
    extractFunction(viewer, 'async function copyActiveFiles(', 'const viewerContextMenuItems =')
    + extractFunction(viewer, 'const handleItemAction =', '</script>')
    + '; return handleItemAction;'
  )(...Object.values(deps));
  await handle({ action: 'copy' });
  assert.deepEqual(calls, [['copy', ['/photos/active.nef']]]);
});

test('clipboard paste distinguishes an unavailable destination from an empty clipboard', async () => {
  const warnings = [];
  let reads = 0;
  const destination = { albumId: 1, folderId: 2, folderPath: '/usb/photos' };
  const deps = {
    isPastingClipboard: ref(false), acceptDrops: ref(true),
    resolveCurrentAlbumImportDestination: async () => destination,
    isDirectoryAccessible: async () => false,
    importClipboard: async () => { reads++; return []; },
    toast: { warning: key => warnings.push(key), error: key => warnings.push(key) },
    t: key => key,
    console: { error: () => {} },
  };
  const createPaste = new Function(...Object.keys(deps),
    extractFunction(contentSource, 'async function pasteClipboardImage(', 'function removeDragGhost(')
      + '; return pasteClipboardImage;'
  );
  const paste = () => createPaste(...Object.values(deps))();

  await paste();
  assert.equal(reads, 0);
  deps.isDirectoryAccessible = async () => true;
  await paste();

  let checks = 0;
  deps.isDirectoryAccessible = async () => ++checks === 1;
  deps.importClipboard = async () => { throw new Error('Drive disconnected'); };
  await paste();
  assert.deepEqual(warnings, [
    'import_files.destination_unavailable',
    'msgbox.drop_import.no_clipboard_image',
    'import_files.destination_unavailable',
  ]);
  assert.equal(deps.isPastingClipboard.value, false);
});

test('dedup detects missing files, skips offline albums and ignores responses from an old library', async () => {
  const files = [
    { file_path: '/dedup-missing.jpg', album_accessible: true },
    { file_path: '/dedup-offline.jpg', album_accessible: false },
  ];
  const checked = [];
  const states = [];
  const refresh = new Function('libConfig', 'checkFilesAccessibility', 'setFileAccessibility',
    extractFunction(dedupSource, 'async function refreshFileAccess(', 'async function hydrateSimilarThumbnails') + '; return refreshFileAccess;'
  )(libConfig, async paths => { checked.push(paths); return paths.map(() => false); }, (...args) => states.push(args));
  await refresh(files);
  assert.deepEqual(checked, [['/dedup-missing.jpg']]);
  assert.deepEqual(states, [['/dedup-missing.jpg', false]]);

  checked.length = 0;
  states.length = 0;
  await refresh(Array.from({ length: 300 }, (_, index) => ({ file_path: `/dedup-${index}.jpg` })));
  assert.deepEqual(checked.map(batch => batch.length), [256, 44]);
  assert.equal(states.length, 300);

  const library = { _libraryId: 'first' };
  const staleStates = [];
  const staleRefresh = new Function('libConfig', 'checkFilesAccessibility', 'setFileAccessibility',
    extractFunction(dedupSource, 'async function refreshFileAccess(', 'async function hydrateSimilarThumbnails') + '; return refreshFileAccess;'
  )(library, async paths => { library._libraryId = 'second'; return paths.map(() => false); }, (...args) => staleStates.push(args));
  await staleRefresh(files);
  assert.deepEqual(staleStates, []);
});

test('selected-file hydration fetches missing IDs once and restores requested order', async () => {
  const contentSource = fs.readFileSync(new URL('../src/components/Content.vue', import.meta.url), 'utf8');
  const loaded = { id: 2, file_path: '/loaded.jpg', isSelected: true };
  const selectedIds = new Set([3, 2, 1]);
  const calls = [];
  const library = { _libraryId: 'first' };
  const hydrate = new Function('selectedFileIds', 'getActionableSelectedItems', 'getFilesByIds', 'libConfig',
    'isProcessing', 'currentContentRequestId', 'totalFileCount', 'selectionChunkSize', 'getCurrentQueryFiles',
    extractFunction(contentSource, 'async function hydrateSelectedFilesByIds()', 'async function getActionableSelectedItemsForAction')
      + '; return hydrateSelectedFilesByIds;'
  )(selectedIds, () => [loaded], async ids => {
    calls.push(ids);
    return [{ id: 1, file_path: '/one.jpg' }, { id: 3, file_path: '/three.jpg' }];
  }, library, { value: false }, 1, { value: 100_000 }, { value: 200 }, async () => {
    throw new Error('must not traverse the virtualized query');
  });

  const items = await hydrate();
  assert.deepEqual(calls, [[3, 1]]);
  assert.deepEqual(items.map(file => file.id), [2, 3, 1]);
  assert.equal(items[1].isSelected, true);
  assert.equal(items[2].isSelected, true);

  const failedProcessing = { value: false };
  const missing = new Function('selectedFileIds', 'getActionableSelectedItems', 'getFilesByIds', 'libConfig',
    'isProcessing', 'currentContentRequestId', 'totalFileCount', 'selectionChunkSize', 'getCurrentQueryFiles',
    extractFunction(contentSource, 'async function hydrateSelectedFilesByIds()', 'async function getActionableSelectedItemsForAction')
      + '; return hydrateSelectedFilesByIds;'
  )(selectedIds, () => [loaded], async () => [{ id: 3 }], library, failedProcessing, 1,
    { value: 100_000 }, { value: 200 }, async () => { throw new Error('query traversal should not run'); });
  assert.equal(await missing(), null, 'a deleted/missing selected row must fail the operation');
  assert.equal(failedProcessing.value, false, 'processing state must clear on every path');

  const switchedLibrary = { _libraryId: 'first' };
  const stale = new Function('selectedFileIds', 'getActionableSelectedItems', 'getFilesByIds', 'libConfig',
    'isProcessing', 'currentContentRequestId', 'totalFileCount', 'selectionChunkSize', 'getCurrentQueryFiles',
    extractFunction(contentSource, 'async function hydrateSelectedFilesByIds()', 'async function getActionableSelectedItemsForAction')
      + '; return hydrateSelectedFilesByIds;'
  )(selectedIds, () => [loaded], async () => {
    switchedLibrary._libraryId = 'second';
    return [{ id: 1 }, { id: 3 }];
  }, switchedLibrary, { value: false }, 1, { value: 100_000 }, { value: 200 }, async () => {
    throw new Error('query traversal should not run');
  });
  assert.equal(await stale(), null, 'results from a previous library must not be used');
});

test('bulk original-file preflight checks all paths through one batch and keeps library scoping', async () => {
  const contentSource = fs.readFileSync(new URL('../src/components/Content.vue', import.meta.url), 'utf8');
  const calls = [];
  const states = [];
  const library = { _libraryId: 'first' };
  const toastCalls = [];
  const run = new Function('libConfig', 'checkFilesAccessibility', 'setFileAccessibility', 'toast', 't', 'isOriginalUnavailable',
    extractFunction(contentSource, 'async function requireOriginalFiles(files: any[])', 'async function requireCurrentOriginals')
      + '; return requireOriginalFiles;'
  )(library, async paths => { calls.push(paths); return paths.map(() => true); },
    (...args) => states.push(args), { warning: key => toastCalls.push(key) }, key => key, () => false);
  const files = Array.from({ length: 11 }, (_, index) => ({ file_path: `/image-${index}.jpg` }));
  const available = await run(files);
  assert.equal(available, true);
  assert.deepEqual(calls, [files.map(file => file.file_path)]);
  assert.deepEqual(states, files.map(file => [file.file_path, true]));
  assert.deepEqual(toastCalls, []);

  calls.length = 0;
  states.length = 0;
  const batched = await run(Array.from({ length: 513 }, (_, index) => ({ file_path: `/large-${index}.jpg` })));
  assert.equal(batched, true);
  assert.deepEqual(calls.map(batch => batch.length), [256, 256, 1]);
  assert.equal(states.length, 513);

  calls.length = 0;
  states.length = 0;
  toastCalls.length = 0;
  const failedPreflight = new Function('libConfig', 'checkFilesAccessibility', 'setFileAccessibility', 'toast', 't', 'isOriginalUnavailable',
    extractFunction(contentSource, 'async function requireOriginalFiles(files: any[])', 'async function requireCurrentOriginals')
      + '; return requireOriginalFiles;'
  )(library, async paths => { calls.push(paths); return null; },
    (...args) => states.push(args), { warning: key => toastCalls.push(key) }, key => key, () => false);
  assert.equal(await failedPreflight(files.slice(0, 2)), false);
  assert.deepEqual(states, [], 'an IPC failure must not poison cached accessibility state');
  assert.deepEqual(toastCalls, ['offline.requires_original']);

  states.length = 0;
  toastCalls.length = 0;
  const unavailablePreflight = new Function('libConfig', 'checkFilesAccessibility', 'setFileAccessibility', 'toast', 't', 'isOriginalUnavailable',
    extractFunction(contentSource, 'async function requireOriginalFiles(files: any[])', 'async function requireCurrentOriginals')
      + '; return requireOriginalFiles;'
  )(library, async paths => paths.map((_, index) => index !== 0),
    (...args) => states.push(args), { warning: key => toastCalls.push(key) }, key => key, () => false);
  assert.equal(await unavailablePreflight(files.slice(0, 2)), false);
  assert.deepEqual(states, [['/image-0.jpg', false]], 'a confirmed missing original should update its cached state');
  assert.deepEqual(toastCalls, ['offline.requires_original']);

  const staleStates = [];
  const stale = new Function('libConfig', 'checkFilesAccessibility', 'setFileAccessibility', 'toast', 't', 'isOriginalUnavailable',
    extractFunction(contentSource, 'async function requireOriginalFiles(files: any[])', 'async function requireCurrentOriginals')
      + '; return requireOriginalFiles;'
  )(library, async paths => { library._libraryId = 'second'; return paths.map(() => true); },
    (...args) => staleStates.push(args), { warning() {} }, key => key, () => false);
  assert.equal(await stale(files.slice(0, 1)), false);
  assert.deepEqual(staleStates, [], 'stale library results must not update accessibility state');
});

test('ordinary deletion stays behind the originals-available guard', async () => {
  const deps = {
    showTrashMsgbox: ref(false), isTrashDeleting: ref(false),
    currentOriginalsUnavailable: () => true,
  };
  const openFileDeletion = new Function(...Object.keys(deps),
    extractFunction(contentSource, 'const openFileDeletion =', 'function showFileDeleteConfirmation(')
      + '; return openFileDeletion;'
  )(...Object.values(deps));
  await openFileDeletion();
  assert.equal(deps.showTrashMsgbox.value, false);
});

test('trash confirmation dispatches file-plan and dedup handlers', async () => {
  const calls = [];
  const deps = {
    isTrashDeleting: ref(false),
    dedupDeletePreviewContext: null,
    fileDeletePlan: ref({ files: [] }),
    executeFileDeletion: async () => { calls.push('file'); },
    isDedupBulkTrash: ref(false),
    onTrashAllDuplicates: async () => { calls.push('bulk'); },
    onTrashDedupFiles: async () => { calls.push('dedup'); },
  };
  const confirm = new Function(...Object.keys(deps),
    extractFunction(contentSource, 'const handleTrashMsgboxOk =', 'const onTrashDedupFiles =')
      + '; return handleTrashMsgboxOk;'
  )(...Object.values(deps));
  await confirm();
  assert.deepEqual(calls, ['file']);
  deps.fileDeletePlan.value = null;
  await confirm();
  assert.deepEqual(calls, ['file', 'dedup']);
  deps.isDedupBulkTrash.value = true;
  await confirm();
  assert.deepEqual(calls, ['file', 'dedup', 'bulk']);
});

test('independent preview updates all visible panes on album recovery and ignores another library', async () => {
  const viewer = fs.readFileSync(new URL('../src/views/ImageViewer.vue', import.meta.url), 'utf8');
  const start = viewer.indexOf("async (event: any) => {", viewer.indexOf("listen('album-accessibility-changed'"));
  const handler = viewer.slice(start, viewer.indexOf('\n  });', start));
  const left = ref({ id: 1, album_id: 1, album_accessible: false });
  const right = ref({ id: 2, album_id: 1, album_accessible: false });
  const extras = { bottomLeft: { fileInfo: { id: 3, album_id: 1 } }, bottomRight: { fileInfo: { id: 4, album_id: 1 } } };
  const calls = [];
  const deps = {
    libConfig: { _libraryId: 'preview-library' },
    setAlbumAccessibility: (...args) => calls.push(args), resetFileAccessibility: () => {},
    getAvailablePanes: () => ['left', 'right', 'bottomLeft', 'bottomRight'],
    getFileInfoByPane: pane => pane === 'left' ? left.value : pane === 'right' ? right.value : extras[pane].fileInfo,
    getFileInfo: async id => ({ id, album_accessible: true }),
    fileInfo: left, rightFileInfo: right, extraPaneState: extras,
  };
  const sync = new Function(...Object.keys(deps), ts.transpile('const sync = ' + handler, { target: ts.ScriptTarget.ES2022 }) + '; return sync;')(...Object.values(deps));
  await sync({ payload: { albumId: 1, available: true, libraryId: 'other-library' } });
  assert.deepEqual(calls, []);
  assert.equal(left.value.album_accessible, false);
  await sync({ payload: { albumId: 1, available: true, libraryId: 'preview-library' } });
  assert.deepEqual(calls, [[1, true]]);
  for (const file of [left.value, right.value, extras.bottomLeft.fileInfo, extras.bottomRight.fileInfo]) {
    assert.equal(file.album_accessible, true);
  }
});

test('library reload clears stale album, folder and file availability when returning to a library', () => {
  const file = { album_id: 123, album_accessible: true, file_path: '/returning/sub/file.jpg' };
  setAlbumAccessibility(123, false);
  setFileAccessibility(file.file_path, false);
  setFolderAccessibility('/returning/sub', false);
  assert.equal(isOriginalUnavailable(file), true);
  const store = fs.readFileSync(new URL('../src/stores/libraryStore.js', import.meta.url), 'utf8');
  const start = store.indexOf('async reload() {');
  const reload = new Function('resetLibraryAccessibility', 'return ({' +
    store.slice(start, store.indexOf('\n    },', start) + 6) + '}).reload;')(resetLibraryAccessibility);
  return reload.call({ $reset() {}, async init() {} }).then(() => {
    assert.equal(isOriginalUnavailable(file), false);
  });
});

test('opening dedup checks only the active group rather than all duplicate files', async () => {
  const checked = [];
  const groups = Array.from({ length: 100 }, (_, index) => ({
    id: index + 1, items: [1, 2].map(id => ({ file: { id: index * 2 + id, file_path: '/file.jpg', thumbnail: 'cached' } })),
  }));
  const deps = {
    refreshFileAccess: async files => checked.push(files.map(file => file.id)),
    loadedDuplicateGroupCount: ref(20), thumbnailPlaceholder: '', getFileThumb: () => { throw new Error('Cached thumbnail should be reused'); },
  };
  const hydrate = new Function(...Object.keys(deps),
    extractFunction(dedupSource, 'async function hydrateGroupThumbnails(', 'async function refreshOverview(') + '; return hydrateGroupThumbnails;'
  )(...Object.values(deps));
  await hydrate(groups, 50);
  assert.deepEqual(checked, [[99, 100]]);
});

test('album recovery preserves similar pagination and selection while refreshing the active list', async () => {
  const start = dedupSource.indexOf('async (event: any) => {', dedupSource.indexOf("listen('album-accessibility-changed'"));
  const handler = dedupSource.slice(start, dedupSource.indexOf('\n  });', start));
  const groups = ref([{ id: 50, items: [{ file: { id: 99, album_id: 1, album_accessible: false } }] }]);
  const selected = ref(50);
  const calls = [];
  const deps = {
    libConfig, rawGroups: ref([]), similarGroups: groups, activeTab: ref('similar'),
    selectedSimilarGroupId: selected, selectedGroupId: ref(1),
    markSimilarCandidatesChanged: () => calls.push('invalidated'),
    hydrateSimilarThumbnails: async (list, id) => calls.push([list, id]),
    hydrateGroupThumbnails: () => { throw new Error('Inactive panel must not be reloaded'); },
  };
  const sync = new Function(...Object.keys(deps), ts.transpile('const sync = ' + handler, { target: ts.ScriptTarget.ES2022 }) + '; return sync;')(...Object.values(deps));
  const original = groups.value;
  await sync({ payload: { libraryId: libConfig._libraryId, albumId: 1, available: true } });
  assert.equal(groups.value, original);
  assert.equal(selected.value, 50);
  assert.equal(groups.value[0].items[0].file.album_accessible, true);
  assert.equal(calls[0], 'invalidated');
  assert.equal(calls[1][1], 50);
});

test('rechecking one album preserves unavailable state in unrelated albums', () => {
  const a = { album_id: 777, album_accessible: true, file_path: '/scope/a/image.jpg' };
  const b = { album_id: 778, album_accessible: true, file_path: '/scope/ab/image.jpg' };
  setFileAccessibility(a.file_path, false);
  setFolderAccessibility('/scope/ab', false);
  assert.equal(resetFileAccessibility('/scope/a/'), true);
  assert.equal(isOriginalUnavailable(a), false);
  assert.equal(isOriginalUnavailable(b), true);
  resetFileAccessibility();
});

test('offline preview keeps a finite zoom limit before image layout finishes', async () => {
  const fixture = previewFixture();
  fixture.deps.imageNaturalSize.value[0].width = 0;
  fixture.deps.imageSize.value[0].width = 0;
  await fixture.showOfflinePreview('/old.jpg', 1);
  assert.equal(Number.isFinite(fixture.deps.maxScale.value), true);
  assert.equal(fixture.deps.maxScale.value, 1);
});

test('album selection refresh is not duplicated by the accessibility event', () => {
  const start = contentSource.indexOf('(event: any) => {', contentSource.indexOf("listen('album-accessibility-changed'"));
  const handler = contentSource.slice(start, contentSource.indexOf('\n  });', start));
  let refreshes = 0;
  const deps = { libConfig, config, SIDEBAR: { ALBUM: 1 }, selectedItemIndex: ref(7),
    gridViewRef: ref({ getScrollTop: () => 320 }), pendingRestoreScrollTop: ref(null),
    updateContent: () => refreshes++ };
  const onAccess = new Function(...Object.keys(deps),
    'let pendingInitialSelectedIndex = -1; let hasRestoredInitialSelection = true; ' +
    ts.transpile('const handler = ' + handler, { target: ts.ScriptTarget.ES2022 }) + '; return handler;')(...Object.values(deps));
  onAccess({ payload: { libraryId: libConfig._libraryId, selectionChanged: true } });
  assert.equal(refreshes, 0);
  onAccess({ payload: { libraryId: libConfig._libraryId, selectionChanged: false } });
  assert.equal(refreshes, 1);
  onAccess({ payload: { libraryId: 'other-library', selectionChanged: false } });
  assert.equal(refreshes, 1);
  assert.equal(deps.pendingRestoreScrollTop.value, 320);
  onAccess({ payload: { libraryId: libConfig._libraryId, albumId: 2, selectionChanged: false } });
  assert.equal(refreshes, 1, 'recovering another album must not refresh the selected album');
});

test('oversized drag selection skips native preview and hydration while keeping internal dragging', () => {
  const fixture = dragFixture();
  fixture.deps.selectedCount.value = 1001;
  fixture.markContentInternalDrag({ event: {}, index: 0, hotspotXRatio: 0, hotspotYRatio: 0 });
  assert.equal(fixture.calls.previews, 0);
  assert.equal(fixture.calls.hydrated, 0);
  assert.equal(fixture.calls.started, 1);
  assert.equal(fixture.deps.isContentInternalDrag.value, true);
});


test('cloud-only selections cannot start actions that require local image data', () => {
  const menu = useFileMenuItems(ref(null), ref({ menu: { file: {}, meta: {} }, rating: words(), culling: words() }), true, key => key, () => {}, {
    selectMode: ref(true), selectionCount: ref(2), selectionMediaKind: ref('image'), selectionHasCloudOnly: ref(true),
  });
  assert.equal(action(menu.value, 'compare-selected-images').disabled, true);
  assert.equal(action(menu.value, 'create-montage').disabled, true);
});

const warmupBody = ts.transpile(imageSource.slice(imageSource.indexOf('let warmImageRequest ='), imageSource.indexOf('function clearStalePreloadEntries')), { target: ts.ScriptTarget.ES2022 });
function warmupFixture(checkCloud) {
  const props = { filePath: '/current.jpg', nextFilePath: '/next.jpg', fileType: 1 };
  const scheduled = new Map();
  const reads = [];
  const fixture = new Function('props', 'isCloudOnlyFile', 'loadImageResource', 'shouldUseBackendPreview', 'setTimeout', 'clearTimeout', 'queueMicrotask', `
    let warmImageTimeout = null;
    let warmImageIdleId = null;
    ${warmupBody}
    return { warmImage, cancelWarmImageScheduling };
  `)(props, checkCloud, async path => reads.push(path), () => false,
    callback => { scheduled.set(1, callback); return 1; }, id => scheduled.delete(id), callback => callback());
  return { ...fixture, props, reads, flush: async () => {
    const callbacks = [...scheduled.values()]; scheduled.clear();
    for (const callback of callbacks) callback();
    await new Promise(resolve => setImmediate(resolve));
  } };
}

test('neighbor warmup reads local files but never reads cloud-only originals', async () => {
  for (const cloud of [true, false]) {
    const fixture = warmupFixture(async () => cloud);
    fixture.warmImage('/next.jpg');
    await fixture.flush();
    assert.deepEqual(fixture.reads, cloud ? [] : ['/next.jpg']);
  }
});

test('neighbor warmup skips the original when its cloud status cannot be checked', async () => {
  const fixture = warmupFixture(async () => { throw new Error('attribute lookup failed'); });
  fixture.warmImage('/next.jpg');
  await fixture.flush();
  assert.deepEqual(fixture.reads, []);
});

test('cancelled or superseded warmup cannot read an original after the attribute check resolves', async () => {
  for (const cancel of [true, false]) {
    let resolveCheck;
    const fixture = warmupFixture(() => new Promise(resolve => { resolveCheck = resolve; }));
    fixture.warmImage('/next.jpg');
    await fixture.flush();
    if (cancel) fixture.cancelWarmImageScheduling();
    else fixture.props.nextFilePath = '/another.jpg';
    resolveCheck(false);
    await fixture.flush();
    assert.deepEqual(fixture.reads, []);
  }
});

test('a stale file deletion plan warns and does not call the backend', async () => {
  let calls = 0;
  let warnings = 0;
  let closes = 0;
  const deps = {
    libConfig: { _libraryId: 'test-library' },
    currentContentRequestId: 2,
    pendingScopeSelectionChange: false,
    contentQueryRefreshPending: false,
    toast: { warning: () => { warnings++; } },
    t: key => key,
    closeTrashMsgbox: () => { closes++; },
    deletePermanently: ref(false),
    rawPairDeleteScope: ref('both'),
    batchDeleteFiles: async () => { calls++; return { deletedFileIds: [], failedCount: 0 }; },
  };
  const executeFileDeletion = new Function(...Object.keys(deps),
    extractFunction(contentSource, 'async function executeFileDeletion(', 'const handleTrashMsgboxOk =')
      + '; return executeFileDeletion;'
  )(...Object.values(deps));
  await executeFileDeletion({ libraryId: 'test-library', requestId: 1, files: [] });
  assert.equal(warnings, 1);
  assert.equal(calls, 0);
  assert.equal(closes, 1);
});
