import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import ts from 'typescript';
import { ref } from 'vue';

// The album branch of Content.vue's updateContent(): a persisted album id whose row is
// gone must still terminate the loading state, exactly like the collection and smart
// album branches already do. Otherwise contentReady never flips and finish_startup never
// runs, leaving the first screen spinning forever.
const source = fs.readFileSync(new URL('../src/components/Content.vue', import.meta.url), 'utf8');
const start = source.indexOf('else if(newIndex === SIDEBAR.ALBUM) {');
const end = source.indexOf('else if(newIndex === SIDEBAR.SMART_ALBUM)');
const branch = source.slice(start, end).replace(/^\s*else\s+if\s*\(newIndex === SIDEBAR\.ALBUM\)\s*/, '');
const body = ts.transpile(`async function runAlbumBranch() ${branch}`, {
  target: ts.ScriptTarget.ES2022,
  module: ts.ModuleKind.ESNext,
});

function fixture(album, albumId) {
  const calls = { empty: [], fileList: [], accessChecks: [] };
  const requestId = 7;
  const deps = {
    libConfig: {
      album: { id: albumId, selected: true, folderId: null, folderPath: '' },
      activePane: 'main',
    },
    requestId,
    currentContentRequestId: requestId,
    getAlbum: async () => album,
    checkAlbumAccessibility: async () => {
      calls.accessChecks.push(true);
      return true;
    },
    isDirectoryAccessible: async () => true,
    // Upstream's folder-focus restore only records display state; out of scope for these assertions.
    restoreFolderFocus() {},
    getFileList: async (params, id) => {
      calls.fileList.push([params, id]);
    },
    showEmptyContent: id => {
      calls.empty.push(id);
    },
    contentTitle: ref(''),
    config: { settings: { showSubfolderFiles: false, folderSort: 0 } },
    localeMsg: { value: { library: { all_files: 'all' } } },
    isCurrentFolderMissing: ref(false),
    isCurrentFolderExcluded: ref(false),
    selectedFolderHasChildren: ref(false),
    setFolderAccessibility: () => {},
    formatFolderBreadcrumb: path => path,
    getFolderSearchExcluded: async () => false,
    fetchFolder: async () => null,
    syncAlbumFolderMtimes: async () => ({}),
    pendingFolderSyncs: new Map(),
    lastSyncedAlbumFolder: '',
    refreshFolderSidebarCounts: async () => {},
    pendingInitialSelectedIndex: -1,
    hasRestoredInitialSelection: false,
    selectedItemIndex: ref(0),
    openImageViewer: () => {},
    fetchDataRange: () => {},
    lastVisibleRange: { start: -1, end: -1 },
    console: { error() {}, log() {} },
  };
  const names = Object.keys(deps);
  const run = async () => {
    await new Function(...names, `${body}; return runAlbumBranch();`)(...names.map(n => deps[n]));
    // The branch fires getAlbum().then(...) without awaiting it; flush the chain.
    for (let i = 0; i < 8; i++) await new Promise(resolve => setImmediate(resolve));
  };
  return { calls, deps, run, requestId };
}

test('a dangling album id empties the content instead of spinning forever', async () => {
  const f = fixture(null, 999);
  await f.run();
  assert.deepEqual(f.calls.empty, [f.requestId]);
  assert.equal(f.calls.fileList.length, 0);
  assert.equal(f.deps.libConfig.album.id, 0);
  assert.equal(f.deps.libConfig.album.selected, false);
  assert.equal(f.deps.libConfig.album.folderPath, '');
});

test('an existing selected album still loads its file list', async () => {
  const f = fixture({ id: 3, name: 'Photos', path: '/photos' }, 3);
  await f.run();
  assert.equal(f.calls.fileList.length, 1);
  assert.deepEqual(f.calls.fileList[0][0], { searchAllSubfolders: '/photos' });
  assert.equal(f.calls.fileList[0][1], f.requestId);
  assert.deepEqual(f.calls.empty, []);
});
