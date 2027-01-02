import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { computed, reactive, ref, watch } from 'vue';
import ts from 'typescript';

const source = readFileSync(new URL('../src/components/Content.vue', import.meta.url), 'utf8');
const between = (start, end) => source.slice(source.indexOf(start), source.indexOf(end, source.indexOf(start)));
const functions = between('const FILE_TYPE_IMAGE =', 'const emptyFilesMessage =')
  + between('const activeFileTypeMask =', 'const handleSortTypeSelect =');
function fixture(smart = false) {
  const config = reactive({ main: { sidebarIndex: smart ? 2 : 0 }, search: { fileType: 0, favoritesOnly: false } });
  const browserFilters = reactive({ favorite: -1, rating: -1, culling: -1, tags: -1 });
  const album = { query: { rules: [{ field: 'rating', value: 5 }] } };
  const deps = { config, browserFilters, SIDEBAR: { SMART_ALBUM: 2 }, computed, ref, watch,
    isFixedAiResultView: ref(false), isSmartAlbumView: ref(smart),
    smartAlbumFileTypeMask: ref(0), tempViewMode: ref('none'), isScanStreamingMode: ref(false),
    hasActiveToolbarSearch: ref(false),
    rememberFocusedFileForPresentationRefresh() {}, getActiveCustomSmartAlbum: () => album,
    fileTypeOptions: ref([{value:0,label:'All'},{value:5,label:'Images'},{value:4,label:'RAW'},{value:2,label:'Video'}]) };
  const api = new Function(...Object.keys(deps), ts.transpile(functions, {target: ts.ScriptTarget.ES2022})
    + ';return {setBrowserFileType, isFavoritesFilterDisabled, activeFavoritesOnly, activeFileTypeMask};')(...Object.values(deps));
  return { ...deps, ...api, album };
}

test('Favorites filter composes with media types, and All does not clear it', () => {
  const f = fixture();
  f.setBrowserFileType(5);
  f.browserFilters.favorite = 1;
  assert.equal(f.config.search.fileType, 5);
  assert.equal(f.activeFileTypeMask.value, 5);
  assert.equal(f.browserFilters.favorite, 1);
  f.setBrowserFileType(0);
  assert.equal(f.config.search.fileType, 0);
  assert.equal(f.browserFilters.favorite, 1);
  f.browserFilters.favorite = -1;
  assert.equal(f.browserFilters.favorite, -1);
});

test('legacy favoritesOnly migrates to browserFilters.favorite without editing smart album rules', async () => {
  const f = fixture(true);
  const before = structuredClone(f.album);
  f.config.search.favoritesOnly = true;
  await Promise.resolve();
  assert.equal(f.browserFilters.favorite, 1);
  assert.equal(f.config.search.favoritesOnly, false);
  assert.deepEqual(f.album, before);
});

test('fixed AI ordering allows Favorite filtering, while temporary fixed views remain disabled', () => {
  const f = fixture();
  f.isFixedAiResultView.value = true;
  assert.equal(f.isFavoritesFilterDisabled.value, false);
  for (const mode of ['similar', 'person', 'album']) {
    f.tempViewMode.value = mode;
    assert.equal(f.isFavoritesFilterDisabled.value, true);
  }
  f.tempViewMode.value = 'none';
  assert.equal(f.isFavoritesFilterDisabled.value, false);
});

test('ordinary and collection query snapshots include the independent Favorite condition', async () => {
  const config = { search: { fileType: 5, favoritesOnly: true, sortType: 0, sortOrder: 0 }, settings: {} };
  const deps = { config, activeFavoritesOnly: ref(true), currentQueryParams: ref({}),
    currentQuerySource: ref('query'), currentCollectionId: ref(null), currentSmartQueryParams: ref(null),
    currentSearchFileIds: ref([]), createRandomSeed: () => 1, categorySortForGroup: () => 0,
    effectiveGroupBy: ref(0), withBrowserFilters: p => ({ ...p, browserFilters: {} }), hasActiveToolbarSearch: ref(false) };
  const queryStart = between('async function getFileList(', "  if (sourceContext?.source === 'smart') {");
  const collectionStart = between('async function getCollectionFileList(', '  isLoading.value = true;');
  const api = new Function(...Object.keys(deps), ts.transpile(queryStart + '}\n' + collectionStart + '}\n',
    { target: ts.ScriptTarget.ES2022 }) + ';return {getFileList, getCollectionFileList};')(...Object.values(deps));
  await api.getFileList({ searchFolder: '/photos' }, 1);
  assert.equal(deps.currentQueryParams.value.isFavorite, true);
  assert.equal(deps.currentQueryParams.value.searchFileType, 5);
  assert.equal(deps.currentQueryParams.value.searchFolder, '/photos');
  await api.getCollectionFileList(42, 1);
  assert.equal(deps.currentQuerySource.value, 'collection');
  assert.equal(deps.currentQueryParams.value.isFavorite, true);
  assert.equal(deps.currentQueryParams.value.searchFileType, 5);
});

test('toolbar media filter does not rewrite smart album rules', () => {
  const f = fixture(true);
  f.album.query.rules.push({ field: 'file_type', operator: 'is_not', value: 4 });
  const before = structuredClone(f.album);
  f.setBrowserFileType(4);
  assert.equal(f.config.search.fileType, 4);
  assert.deepEqual(f.album, before);
  f.setBrowserFileType(0);
  assert.deepEqual(f.album, before);
});
