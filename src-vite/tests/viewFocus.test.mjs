import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import ts from 'typescript';
import { ref } from 'vue';

function loadTsModule(url) {
  const source = fs.readFileSync(new URL(url, import.meta.url), 'utf8');
  const compiled = ts.transpileModule(source, {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  }).outputText;
  const mod = { exports: {} };
  new Function('exports', 'module', compiled)(mod.exports, mod);
  return mod.exports;
}

const { createViewFocusHistory, buildViewFocusKey } = loadTsModule('../src/common/viewFocusHistory.ts');
const { pickViewportAnchorFileId } = loadTsModule('../src/common/viewportAnchor.ts');

// ---------------------------------------------------------------------------
// Viewport anchor selection
// ---------------------------------------------------------------------------

const uniform = (ids) => ids.map((id) => ({ id }));

// Mirrors GridView.getFileItem: grouped rows wrap files as { type: 'item', file }.
const fileIdOf = (item) => {
  if (!item || item.type === 'group') return 0;
  const file = item.type === 'item' ? item.file : item;
  return file && !file.isPlaceholder && Number(file.id) > 0 ? Number(file.id) : 0;
};

test('uniform grid returns the first file of the top visible row when selection scrolled away', () => {
  // 4 columns, 100px rows; files 1..40 -> rows 0..9.
  const items = uniform(Array.from({ length: 40 }, (_, i) => i + 1));
  const id = pickViewportAnchorFileId({
    items, fileIdOf, selectedDisplayIndex: 0,
    viewportStart: 520, viewportEnd: 900, isHorizontal: false,
    boxes: null, masonry: false, columns: 4, itemSize: 100,
  });
  // Row 5 (520 falls inside 500..600) starts at index 20 -> file 21.
  assert.equal(id, 21);
});

test('a visible selected file wins over the top anchor', () => {
  const items = uniform(Array.from({ length: 40 }, (_, i) => i + 1));
  const id = pickViewportAnchorFileId({
    items, fileIdOf, selectedDisplayIndex: 26,
    viewportStart: 520, viewportEnd: 900, isHorizontal: false,
    boxes: null, masonry: false, columns: 4, itemSize: 100,
  });
  assert.equal(id, 27);
});

test('grouped rows skip headers and unwrap { type: "item", file } entries', () => {
  const items = [
    { type: 'group', group_id: 'g1' },
    { type: 'item', file: { id: 11 }, file_index: 0 },
    { type: 'item', file: { id: 12 }, file_index: 1 },
    { type: 'group', group_id: 'g2' },
    { type: 'item', file: { isPlaceholder: true }, file_index: 2 },
    { type: 'item', file: { id: 14 }, file_index: 3 },
  ];
  const boxes = [
    { x: 0, y: 0, width: 400, height: 40 },
    { x: 0, y: 40, width: 100, height: 100 },
    { x: 100, y: 40, width: 100, height: 100 },
    { x: 0, y: 140, width: 400, height: 40 },
    { x: 0, y: 180, width: 100, height: 100 },
    { x: 100, y: 180, width: 100, height: 100 },
  ];
  const id = pickViewportAnchorFileId({
    items, fileIdOf, selectedDisplayIndex: 1,
    viewportStart: 150, viewportEnd: 500, isHorizontal: false,
    boxes, masonry: false, columns: 4, itemSize: 100,
  });
  // Header g2 and the placeholder are skipped; selected file 11 is off-screen.
  assert.equal(id, 14);
});

test('masonry picks the top-most, then left-most visible file regardless of order', () => {
  const items = uniform([1, 2, 3, 4]);
  const boxes = [
    { x: 0, y: 0, width: 100, height: 300 },
    { x: 100, y: 0, width: 100, height: 120 },
    { x: 100, y: 120, width: 100, height: 200 },
    { x: 0, y: 300, width: 100, height: 100 },
  ];
  const id = pickViewportAnchorFileId({
    items, fileIdOf, selectedDisplayIndex: -1,
    viewportStart: 150, viewportEnd: 400, isHorizontal: false,
    boxes, masonry: true, columns: 2, itemSize: 100,
  });
  // File 1 (0..300) is still visible and starts highest.
  assert.equal(id, 1);
});

test('horizontal filmstrip uses x geometry', () => {
  const items = uniform([1, 2, 3, 4, 5]);
  const boxes = items.map((_, i) => ({ x: i * 120, y: 0, width: 120, height: 90 }));
  const id = pickViewportAnchorFileId({
    items, fileIdOf, selectedDisplayIndex: 0,
    viewportStart: 250, viewportEnd: 600, isHorizontal: true,
    boxes, masonry: false, columns: 1, itemSize: 120,
  });
  assert.equal(id, 3);
});

// ---------------------------------------------------------------------------
// View focus history persistence
// ---------------------------------------------------------------------------

function createMemoryStorage() {
  const store = new Map();
  let writeCount = 0;
  return {
    getItem(key) {
      return store.has(key) ? store.get(key) : null;
    },
    setItem(key, value) {
      writeCount += 1;
      store.set(key, String(value));
    },
    get writeCount() {
      return writeCount;
    },
  };
}

test('viewFocusHistory persists fileId + scrollTop + layoutKey across restarts and isolates libraries', () => {
  const storage = createMemoryStorage();
  const firstSession = createViewFocusHistory({ storage, maxEntries: 10 });

  const libAAll = buildViewFocusKey('lib-a', ['library', 'all']);
  const libAAlbum = buildViewFocusKey('lib-a', ['album', 42]);
  const libBAll = buildViewFocusKey('lib-b', ['library', 'all']);

  assert.notEqual(libAAll, libBAll);
  assert.equal(firstSession.remember(libAAll, 501, 1234.6, 'grid|0|120|1000|500'), true);
  assert.equal(firstSession.remember(libAAlbum, 88), true);
  assert.equal(firstSession.remember(libBAll, 999, 0, 'grid|0|120|1000|100'), true);

  // Repeating the identical entry does not trigger an extra storage write.
  const writesBefore = storage.writeCount;
  assert.equal(firstSession.remember(libAAll, 501, 1235, 'grid|0|120|1000|500'), false);
  assert.equal(storage.writeCount, writesBefore);

  // Changing only scrollTop updates storage.
  assert.equal(firstSession.remember(libAAll, 501, 1400, 'grid|0|120|1000|500'), true);
  assert.equal(storage.writeCount, writesBefore + 1);

  // Simulate app restart with a fresh instance reading the same storage.
  const secondSession = createViewFocusHistory({ storage, maxEntries: 10 });
  assert.deepEqual(secondSession.get(libAAll), {
    fileId: 501,
    scrollTop: 1400,
    layoutKey: 'grid|0|120|1000|500',
  });
  assert.deepEqual(secondSession.get(libAAlbum), { fileId: 88 });
  assert.deepEqual(secondSession.get(libBAll), {
    fileId: 999,
    scrollTop: 0,
    layoutKey: 'grid|0|120|1000|100',
  });
});

test('viewFocusHistory evicts the least recently visited view', () => {
  const storage = createMemoryStorage();
  const history = createViewFocusHistory({ storage, maxEntries: 2 });

  const k1 = buildViewFocusKey('lib-1', ['library', 'all']);
  const k2 = buildViewFocusKey('lib-1', ['tag', 3]);
  const k3 = buildViewFocusKey('lib-1', ['calendar', 2026, 5, -1]);

  history.remember(k1, 10);
  history.remember(k2, 20);
  // Touch k1 so k2 becomes the oldest entry.
  assert.deepEqual(history.get(k1), { fileId: 10 });
  history.remember(k3, 30);

  assert.deepEqual(history.get(k1), { fileId: 10 });
  assert.equal(history.get(k2), null);
  assert.deepEqual(history.get(k3), { fileId: 30 });
});

test('viewFocusHistory peek reads an entry without touching its recency', () => {
  const storage = createMemoryStorage();
  const history = createViewFocusHistory({ storage, maxEntries: 2 });
  history.remember('k1', 1);
  history.remember('k2', 2);
  const writes = storage.writeCount;
  assert.deepEqual(history.peek('k1'), { fileId: 1 });
  assert.equal(history.peek('missing'), null);
  assert.equal(storage.writeCount, writes);
  history.remember('k3', 3);
  assert.equal(history.peek('k1'), null);
  assert.deepEqual(history.get('k2'), { fileId: 2 });
});

test('viewFocusHistory persists only the most recent 20 views by default', () => {
  const storage = createMemoryStorage();
  const history = createViewFocusHistory({ storage });
  for (let id = 1; id <= 21; id++) history.remember(`album-${id}`, id);
  const restarted = createViewFocusHistory({ storage });
  assert.equal(restarted.size(), 20);
  assert.equal(restarted.get('album-1'), null);
  assert.deepEqual(restarted.get('album-21'), { fileId: 21 });
});

test('viewFocusHistory persists the selection independently of the viewport anchor', () => {
  const storage = createMemoryStorage();
  const history = createViewFocusHistory({ storage });
  history.remember('all', 120, 600, 'grid', 10);
  assert.equal(history.remember('all', 120, 600, 'grid', 11), true);
  assert.deepEqual(createViewFocusHistory({ storage }).get('all'), {
    fileId: 120, selectedFileId: 11, scrollTop: 600, layoutKey: 'grid',
  });
});

test('viewFocusHistory supports legacy numeric entries and ignores corrupt storage data', () => {
  const storage = createMemoryStorage();
  const k1 = buildViewFocusKey('lib-1', ['library', 'all']);
  storage.setItem('lap.viewFocusHistory.v1', JSON.stringify([[k1, 77]]));
  const migrated = createViewFocusHistory({ storage });
  assert.deepEqual(migrated.get(k1), { fileId: 77 });

  storage.setItem('lap.viewFocusHistory.v1', '{not valid json');
  const history = createViewFocusHistory({ storage });
  assert.equal(history.size(), 0);
  assert.equal(buildViewFocusKey('', ['library', 'all']), null);
  assert.equal(buildViewFocusKey('lib-1', []), null);
  assert.equal(history.remember(null, 10), false);
  assert.equal(history.remember('k', 0), false);
  assert.equal(history.remember('k', -5), false);
  assert.equal(history.size(), 0);
});

// ---------------------------------------------------------------------------
// Scrollbar mapping between item offsets and the rendered scroll range
// ---------------------------------------------------------------------------

const contentSource = fs.readFileSync(new URL('../src/components/Content.vue', import.meta.url), 'utf8');
function contentBetween(start, end) {
  const a = contentSource.indexOf(start);
  const b = contentSource.indexOf(end, a);
  assert.ok(a >= 0 && b > a, `${start} .. ${end}`);
  return contentSource.slice(a, b);
}

const scrollCode = [
  contentBetween('function gridScrollPadding()', 'function handleGridScroll('),
  contentBetween('function handleScrollUpdate(', '// Keyboard navigation actions'),
].join('\n');

function scrollbarFixture({
  metrics = true, scale = 1, showStatusBar = true, contentHeight = 800,
  scrollHeight = 1000, clientHeight = 200, containerHeight = 200,
  total = 100, pageSize = 10, columns = 4, itemSize = 100,
} = {}) {
  const scrollPosition = ref(0);
  const scrollTops = [];
  const gridViewRef = {
    value: {
      getScrollMetrics: metrics ? () => ({ scrollHeight, clientHeight }) : undefined,
      scrollToPosition: (top) => scrollTops.push(top),
    },
  };
  const deps = {
    isFilmstripView: ref(false),
    scrollbarTotal: ref(total),
    scrollbarPageSize: ref(pageSize),
    columnCount: ref(columns),
    layoutContentHeight: ref(contentHeight),
    itemSize: ref(itemSize),
    containerHeight: ref(containerHeight),
    config: { settings: { scale, showStatusBar } },
    scrollPosition,
    gridViewRef,
    gridScrollContainerRef: ref(null),
  };
  const fn = new Function(
    ...Object.keys(deps),
    `${ts.transpile(scrollCode)}; return { updateScrollPosition, handleScrollUpdate };`,
  )(...Object.values(deps));
  return { ...fn, scrollPosition, scrollTops };
}

test('dragging the scrollbar and reading the scroll event back agree on the rendered height', () => {
  for (const scale of [1, 1.25, 1.5]) {
    const f = scrollbarFixture({ scale });
    f.handleScrollUpdate(45);
    assert.equal(f.scrollPosition.value, 45);
    assert.equal(f.scrollTops.length, 1);
    // The scroll event reports the element's own scrollHeight.
    f.updateScrollPosition(f.scrollTops.at(-1), 1000);
    assert.equal(f.scrollPosition.value, 45, `scale ${scale} jumped after drag`);
  }
});

test('fallback mapping without rendered metrics round-trips with the rendered scrollHeight', () => {
  const f = scrollbarFixture({ metrics: false, scale: 1.5, contentHeight: 800, containerHeight: 200, showStatusBar: true });
  f.handleScrollUpdate(45);
  // 800 + (48 + 32) * 1.5 = 920 total; max scroll = 920 - 200 = 720; half = 360.
  assert.equal(f.scrollTops.at(-1), 360);
  f.updateScrollPosition(360, 920);
  assert.equal(f.scrollPosition.value, 45);
});

test('fallback without a scroll event uses the same scaled padding as the rendered scroller', () => {
  const f = scrollbarFixture({ metrics: false, scale: 1.5, contentHeight: 800, containerHeight: 200, showStatusBar: true });
  f.updateScrollPosition(360, 0);
  assert.equal(f.scrollPosition.value, 45);
});
