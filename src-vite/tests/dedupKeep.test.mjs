import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import ts from 'typescript';
import { ref } from 'vue';

const source = fs.readFileSync(new URL('../src/components/DedupPane.vue', import.meta.url), 'utf8');
const start = source.indexOf('async function setKeep(');
const end = source.indexOf('async function setSimilarKeep(', start);
assert.ok(start >= 0 && end > start);
const navigation = source.slice(source.indexOf('function handleDuplicateSelection('), source.indexOf('function handleSimilarSelection('));
const code = ts.transpile(navigation + source.slice(start, end), { target: ts.ScriptTarget.ES2022 });

function keepFixture(detail) {
  const calls = [];
  const selected = new Set();
  const rawGroups = ref([{
    id: 7,
    items: [
      { file_id: 1, is_keep: 1, can_delete: false, file: { id: 1, name: 'keep.raw' } },
      { file_id: 2, is_keep: 0, can_delete: true, file: { id: 2, name: 'next.raw' } },
    ],
  }]);
  const setKeep = new Function(
    'dedupSetKeep', 'dedupGetGroupItems', 'rawGroups', 'getDupSelectedSet',
    'emitDedupStatuses', 'refreshOverview', 'emit', 'canSelectForDeletion',
    `${code}; return setKeep;`,
  )(
    async (groupId, fileId) => calls.push(['setKeep', groupId, fileId]),
    async () => detail,
    rawGroups,
    () => selected,
    () => calls.push(['statuses']),
    () => calls.push(['overview']),
    (...args) => calls.push(['emit', ...args]),
    item => item?.can_delete === true,
  );
  return { calls, selected, rawGroups, setKeep };
}

test('setKeep refreshes can_delete from the backend group state', async () => {
  const detail = [
    { file_id: 1, is_keep: 0, can_delete: true, file: { id: 1, name: 'keep.raw' } },
    { file_id: 2, is_keep: 1, can_delete: false, file: { id: 2, name: 'next.raw' } },
  ];
  const f = keepFixture(detail);
  await f.setKeep(7, 2);

  assert.deepEqual(f.calls[0], ['setKeep', 7, 2]);
  assert.deepEqual(f.calls[1], ['statuses']);
  assert.deepEqual(f.calls[2], ['overview']);
  assert.deepEqual(f.calls[3], ['emit', 'select-file', 2, undefined]);
  assert.equal(f.selected.has(1), true);
  assert.equal(f.selected.has(2), false);
  const items = f.rawGroups.value[0].items;
  assert.equal(items.find(item => item.file_id === 1).can_delete, true);
  assert.equal(items.find(item => item.file_id === 2).can_delete, false);
  assert.equal(items.find(item => item.file_id === 1).file.name, 'keep.raw');
});

test('switching Keep does not select a protected former keep for deletion', async () => {
  const f = keepFixture([
    { file_id: 1, is_keep: 0, can_delete: false },
    { file_id: 2, is_keep: 1, can_delete: false, raw_pair_primary_id: 10 },
  ]);
  await f.setKeep(7, 2);
  assert.equal(f.selected.size, 0);
  assert.deepEqual(f.calls.at(-1), ['emit', 'select-file', 2, 10]);
});

test('Dedup navigation selects a standalone JPEG or falls back to its visible RAW', async () => {
  const content = fs.readFileSync(new URL('../src/components/Content.vue', import.meta.url), 'utf8');
  const start = content.indexOf('async function resolveFileIndexForDedup(');
  const end = content.indexOf('const handleDedupSelectFile', start);
  assert.ok(start >= 0 && end > start);
  const resolver = new Function('fileList', 'groupedModeActive', 'getCurrentQueryFilePosition',
    'totalFileCount', 'config', ts.transpile(content.slice(start, end)) + '; return resolveFileIndexForDedup;');
  const files = ref([{ id: 10 }]);
  const findIndex = resolver(files, ref(false), async () => -1, ref(1), { settings: { groupRawJpegPairs: true } });
  assert.equal(await findIndex(11, 10), 0);
  const findAfterMissingPosition = resolver(files, ref(false), async () => undefined, ref(1), { settings: { groupRawJpegPairs: true } });
  assert.equal(await findAfterMissingPosition(11, 10), 0);
  files.value = [{ id: 11 }];
  assert.equal(await findIndex(11), 0);
});

// Every extra range request is a separate deep-offset scan of the whole result
// set, so the jump must stay narrow and let the visible-range loader fill the grid.
test('dedup navigation jumps with one narrow range request', async () => {
  const content = fs.readFileSync(new URL('../src/components/Content.vue', import.meta.url), 'utf8');
  const start = content.indexOf('async function resolveFileIndexForDedup(');
  const end = content.indexOf('const handleDedupSelectFile', start);
  assert.ok(start >= 0 && end > start);

  const total = 109262;
  const position = 50000;
  const chunkSize = 32;
  const files = ref(Array.from({ length: total }, () => ({ isPlaceholder: true })));
  const ranges = [];
  const resolver = new Function(
    'fileList', 'groupedModeActive', 'getCurrentQueryFilePosition', 'totalFileCount', 'config',
    'fetchDataRange', 'isRealFileItem',
    ts.transpile(content.slice(start, end)) + '; return resolveFileIndexForDedup;',
  );
  const find = resolver(
    files,
    ref(false),
    async () => position,
    ref(total),
    { settings: { groupRawJpegPairs: false } },
    async (from, to) => {
      ranges.push([from, to]);
      for (let i = Math.floor(Math.max(0, from) / chunkSize) * chunkSize; i < to; i++) {
        if (i < total) files.value[i] = { id: 1000 + i };
      }
    },
    item => !!item && !item.isPlaceholder && typeof item.id === 'number',
  );

  assert.equal(await find(700000), position);
  assert.equal(ranges.length, 1, `expected one range request, got ${JSON.stringify(ranges)}`);
  assert.ok(ranges[0][1] - ranges[0][0] <= 2, `range window too wide: ${JSON.stringify(ranges[0])}`);
});

// The grouped branch chunks by selectionChunkSize (200), so a +-200 window is
// still two or three deep-offset grouped queries. Layout geometry already spans
// placeholder rows, so only the target row has to be loaded up front.
test('dedup navigation narrows the grouped branch too', async () => {
  const content = fs.readFileSync(new URL('../src/components/Content.vue', import.meta.url), 'utf8');
  const start = content.indexOf('async function resolveFileIndexForDedup(');
  const end = content.indexOf('const handleDedupSelectFile', start);
  assert.ok(start >= 0 && end > start);

  const position = 50000;
  const rowIndex = 50002;
  const files = ref(Array.from({ length: 109262 }, () => ({ isPlaceholder: true })));
  const ranges = [];
  const resolver = new Function(
    'fileList', 'getCurrentQueryFilePosition', 'totalFileCount', 'config',
    'resolveGroupedFileIndex', 'getGroupedRowIndexForFileIndex', 'fetchGroupedRowsRange',
    'ensureGroupedFileAtIndex', 'groupedModeActive', 'isRealFileItem',
    ts.transpile(content.slice(start, end)) + '; return resolveFileIndexForDedup;',
  );
  const find = resolver(
    files,
    async () => position,
    ref(109262),
    { settings: { groupRawJpegPairs: false } },
    async () => position,
    () => rowIndex,
    async (from, to) => {
      ranges.push([from, to]);
      for (let i = Math.max(0, from); i < to; i++) files.value[i] = { id: 900000 + i };
    },
    target => {
      // Stands in for upgrading the grouped row into a real file slot.
      files.value[position] = { id: 900000 + position };
      return target >= 0;
    },
    ref(true),
    item => !!item && !item.isPlaceholder && typeof item.id === 'number',
  );

  assert.equal(await find(700000), position);
  assert.equal(ranges.length, 1, `expected one range request, got ${JSON.stringify(ranges)}`);
  assert.ok(ranges[0][1] - ranges[0][0] <= 2, `grouped range window too wide: ${JSON.stringify(ranges[0])}`);
});

// A grouped delete rebuilt the whole view from row 0 with no retained files, so
// the grid jumped to the top, dropped loaded thumbnails, and cleared the
// selection. The drag-move path already passes both; the delete path must too.
test('grouped delete rebuilds with retained files and preserved scroll', async () => {
  const content = fs.readFileSync(new URL('../src/components/Content.vue', import.meta.url), 'utf8');
  const start = content.indexOf('async function refreshGroupedRowsAfterDelete(');
  const end = content.indexOf('const changeVideoThumbnailFromPanel', start);
  assert.ok(start >= 0 && end > start);

  const calls = { initialize: [], captured: 0 };
  const scrollTopRef = { value: null };
  const files = ref([
    { id: 1, isPlaceholder: true },
    { id: 2 },
    { id: 3, isPlaceholder: true },
    { id: 4 },
  ]);
  const run = new Function(
    'fileList', 'groupedModeActive', 'currentQuerySource', 'libConfig', 'isRealFileItem',
    'gridViewRef', 'pendingRestoreScrollTop', 'captureSelectionForFileListRefresh',
    'initializeGroupedFileList', 'updateContent', 'currentContentRequestId',
    ts.transpile(content.slice(start, end)) + '; return refreshGroupedRowsAfterDelete;',
  );
  await run(
    files,
    ref(true),
    ref('query'),
    { search: { searchText: '' } },
    item => !!item && !item.isPlaceholder && typeof item.id === 'number',
    { value: { getScrollTop: () => 4321 } },
    scrollTopRef,
    () => { calls.captured += 1; },
    async (requestId, retainedFiles) => { calls.initialize.push({ requestId, retainedFiles }); },
    async () => undefined,
    7,
  )([2, 3]);

  assert.equal(calls.initialize.length, 1, 'expected one grouped rebuild');
  const { retainedFiles } = calls.initialize[0];
  assert.ok(retainedFiles instanceof Map, `expected a retained file map, got ${retainedFiles}`);
  assert.deepEqual([...retainedFiles.keys()], [4], 'deleted and unloaded slots must not be retained');
  assert.equal(calls.captured, 1, 'selection must be captured before the rebuild');
  assert.equal(scrollTopRef.value, 4321, 'scroll position must be restored, not reset to the top');
});

// The similar tab shows everything it needs below the group grid, so selecting a
// group must not ask the file list to locate the photo (each locate is a full
// result-set scan).
function similarPaneFixture(group, detail) {
  const content = fs.readFileSync(new URL('../src/components/DedupPane.vue', import.meta.url), 'utf8');
  const slices = [
    ['function keepActionClass(', 'function toggleDupSelected('],
    ['function handleSimilarSelection(', 'let unlistenAlbumAccessChanged'],
    ['function similarGroupActiveFileId(', 'function selectDuplicateGroup('],
    ['async function setSimilarKeep(', 'function selectGroupDuplicates('],
  ].map(([from, to]) => {
    const start = content.indexOf(from);
    const end = content.indexOf(to, start);
    assert.ok(start >= 0 && end > start, `anchor not found: ${from}`);
    return content.slice(start, end);
  });

  const calls = [];
  const activeSimilarFileId = ref(null);
  const dedupActiveFileId = ref(null);
  const selected = new Set();
  const build = new Function(
    'props', 'config', 'emit', 'similarGetGroup', 'similarSetKeep', 'similarGroups',
    'selectedSimilarGroupId', 'similarError', 'selectSimilarDuplicatesByDefault',
    'hydrateSimilarThumbnails', 'getSimilarSelectedSet', 'activeSimilarFileId', 'dedupActiveFileId',
    `${ts.transpile(slices.join('\n'), { target: ts.ScriptTarget.ES2022 })}; return { selectSimilarGroup, handleSimilarSelection, setSimilarKeep, getDedupItemClass, keepActionClass };`,
  );
  const similarGroups = ref([group]);
  const api = build(
    { similarScanKey: 'scope' },
    { settings: { groupRawJpegPairs: false } },
    (...args) => calls.push(args),
    async () => detail,
    async () => undefined,
    similarGroups,
    ref(null),
    ref(false),
    () => undefined,
    async () => undefined,
    () => selected,
    activeSimilarFileId,
    dedupActiveFileId,
  );
  return { api, calls, activeSimilarFileId, dedupActiveFileId, similarGroups };
}

test('similar navigation highlights its own row instead of locating the file in the list', async () => {
  const detail = {
    id: 7,
    representative: { id: 1 },
    items: [
      { file_id: 1, is_keep: 1, can_delete: false, file: { id: 1 } },
      { file_id: 3, is_keep: 0, can_delete: true, file: { id: 3 } },
    ],
  };
  const f = similarPaneFixture({ id: 7, representative: { id: 1 } }, detail);

  await f.api.selectSimilarGroup(f.similarGroups.value[0]);
  assert.equal(f.activeSimilarFileId.value, 1);
  assert.deepEqual(f.calls, [], 'selecting a group must not notify the file list');

  f.dedupActiveFileId.value = f.activeSimilarFileId.value;
  assert.ok(f.api.getDedupItemClass(1).includes('selected-item'));
  assert.equal(f.api.keepActionClass(1), 'opacity-100');
  assert.ok(!f.api.getDedupItemClass(3).includes('selected-item'));

  f.api.handleSimilarSelection(3);
  assert.equal(f.activeSimilarFileId.value, 3);
  assert.deepEqual(f.calls, [], 'clicking a row must not notify the file list');

  f.api.handleSimilarSelection(3, true);
  assert.deepEqual(f.calls, [['preview-file', 3]], 'double click still opens the viewer');

  f.calls.length = 0;
  await f.api.setSimilarKeep(7, 3);
  assert.equal(f.activeSimilarFileId.value, 3);
  assert.deepEqual(f.calls, [], 'switching Keep must not notify the file list');
});

// The group id watcher hydrated before the group detail had arrived, so every
// selection decoded the representative twice. Each setter already hydrates once
// the items are in place.
function trackedRef(initial) {
  let value = initial;
  const subs = [];
  return {
    get value() { return value; },
    set value(next) {
      const prev = value;
      value = next;
      if (next !== prev) for (const notify of [...subs]) notify(next, prev);
    },
    subscribe: notify => subs.push(notify),
  };
}

test('selecting a similar group hydrates its thumbnails exactly once', async () => {
  const content = fs.readFileSync(new URL('../src/components/DedupPane.vue', import.meta.url), 'utf8');
  const start = content.indexOf('function similarGroupActiveFileId(');
  const end = content.indexOf('function selectDuplicateGroup(', start);
  assert.ok(start >= 0 && end > start);
  const watcherStart = content.indexOf('watch(selectedSimilarGroupId,');
  const watcher = watcherStart < 0 ? '' : content.slice(watcherStart, content.indexOf('\n});', watcherStart) + 4);
  const hydrateCalls = [];
  let subscriptions = 0;
  const api = new Function(
    'props', 'config', 'emit', 'similarGetGroup', 'selectedSimilarGroupId', 'similarGroups',
    'similarError', 'activeSimilarFileId', 'selectSimilarDuplicatesByDefault',
    'hydrateSimilarThumbnails', 'watch',
    `${ts.transpile(content.slice(start, end) + watcher, { target: ts.ScriptTarget.ES2022 })}; return { selectSimilarGroup };`,
  )(
    { similarScanKey: 'scope' },
    { settings: { groupRawJpegPairs: false } },
    () => undefined,
    async () => ({ id: 7, representative: { id: 1, file_path: '/a.jpg' }, items: [{ file_id: 1, is_keep: 1, can_delete: false, file: { id: 1, file_path: '/a.jpg' } }] }),
    trackedRef(null),
    { value: [{ id: 7, representative: { id: 1, file_path: '/a.jpg' } }] },
    trackedRef(false),
    trackedRef(null),
    () => undefined,
    async (groups, groupId) => hydrateCalls.push(groupId),
    (source, notify) => { subscriptions += 1; source.subscribe(notify); return { stop: () => undefined }; },
  );

  // Guards against a silently unregistered watcher turning this into a false green.
  const watchersInSource = watcher ? 1 : 0;
  assert.equal(subscriptions, watchersInSource, `found ${watchersInSource} watcher(s), registered ${subscriptions}`);

  await api.selectSimilarGroup({ id: 7, representative: { id: 1, file_path: '/a.jpg' } });
  assert.deepEqual(hydrateCalls, [7], `hydrated ${hydrateCalls.length} times: ${JSON.stringify(hydrateCalls)}`);
});
