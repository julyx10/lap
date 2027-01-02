import ts from 'typescript';
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import vm from 'node:vm';

const source = await readFile(new URL('../src/common/captureMetadata.ts', import.meta.url), 'utf8');
const compiled = ts.transpileModule(source, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
}).outputText;

const store = new Map();
const mockStorage = {
  getItem: (key) => (store.has(key) ? store.get(key) : null),
  setItem: (key, val) => store.set(key, String(val)),
  clear: () => store.clear(),
};

const mod = { exports: {} };
vm.runInNewContext(compiled, {
  module: mod,
  exports: mod.exports,
  localStorage: mockStorage,
});
const {
  timestampToLocalInputValue,
  localInputValueToTimestamp,
  computeShiftOffsetSeconds,
  clampInitialMapZoom,
  loadLastPickedLocation,
  saveLastPickedLocation,
} = mod.exports;

test('timestamp roundtrip behaves consistently', () => {
  const ts = 1718454896;
  const localStr = timestampToLocalInputValue(ts);
  assert.match(localStr, /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}$/);
  assert.equal(localInputValueToTimestamp(localStr), ts);
  assert.equal(localInputValueToTimestamp('2024-02-30T10:00:00'), null);
  assert.equal(localInputValueToTimestamp('invalid'), null);
});

test('computeShiftOffsetSeconds handles forward and backward shifts', () => {
  assert.equal(
    computeShiftOffsetSeconds({ direction: 1, days: 1, hours: 2, minutes: 3, seconds: 4 }),
    86400 + 7200 + 180 + 4,
  );
  assert.equal(
    computeShiftOffsetSeconds({ direction: -1, days: 0, hours: 8, minutes: 30, seconds: 0 }),
    -(8 * 3600 + 30 * 60),
  );
});

test('Content.vue onMetadataSaved and onCaptureMetadataSaved ignore null and placeholder slots and refresh affected scopes', async () => {
  const contentSource = await readFile(new URL('../src/components/Content.vue', import.meta.url), 'utf8');
  const start = contentSource.indexOf('function smartQueryHasRuleField(');
  const end = contentSource.indexOf('async function openCommentEditor(', start);
  assert.ok(start >= 0 && end > start, 'onMetadataSaved / onCaptureMetadataSaved range not found');

  const transpiled = ts.transpile(contentSource.slice(start, end), {
    target: ts.ScriptTarget.ES2022,
  });
  const file1 = { id: 1, taken_date: 100 };
  const fileList = { value: [null, { isPlaceholder: true }, file1, undefined] };
  const selectedItemIndex = { value: 2 };
  const showCommentMsgbox = { value: true };
  const captureEditDialog = { value: { mode: 'date', files: [file1] } };
  const fileInfoRevision = { value: 0 };
  const synced = [];

  const tempViewMode = { value: 'none' };
  const groupedModeActive = { value: false };
  const effectiveGroupBy = { value: 0 };
  const currentQueryParams = { value: {} };
  const currentQuerySource = { value: 'query' };
  const currentSmartQueryParams = { value: null };
  const currentCollectionId = { value: null };
  const currentSearchFileIds = { value: [] };
  let clearedLazyCounts = 0;
  let sidebarRefreshCount = 0;
  const imageViewerSession = { value: { mode: 'normal' } };
  const libConfig = {
    library: { item: 0 },
    clearLazySidebarCounts: () => { clearedLazyCounts++; },
  };
  const config = {
    main: { sidebarIndex: 0 },
    search: { sortType: 3 },
  };
  const GROUP = { DAY: 2, MONTH: 3, LOCATION: 5, YEAR: 8 };
  const SORT_TYPE = { TAKEN_DATE: 0, NAME: 3 };
  const SIDEBAR = { LIBRARY: 0, CALENDAR: 2, LOCATION: 3 };
  const LIB_ITEM = { ALL: 0, TODAY: 2 };
  let rememberedFocusCount = 0;
  let updatedContentCount = 0;
  let capturedSelectionCount = 0;
  let invalidatedThumbsCount = 0;
  let currentContentRequestId = 0;
  let pendingSelectionRestore = null;
  const tempFileListCalls = [];
  const tempMapClusterCalls = [];

  const fn = new Function(
    'fileList',
    'selectedItemIndex',
    'activeSelectedFile',
    'showCommentMsgbox',
    'captureEditDialog',
    'fileInfoRevision',
    'isRealFileItem',
    'syncFileMetaToImageViewer',
    'selectMode',
    'getActionableSelectedItemsForAction',
    'confirmLargeBatch',
    'tempViewMode',
    'groupedModeActive',
    'effectiveGroupBy',
    'currentQueryParams',
    'currentQuerySource',
    'currentSmartQueryParams',
    'currentCollectionId',
    'currentSearchFileIds',
    'libConfig',
    'config',
    'GROUP',
    'SORT_TYPE',
    'SIDEBAR',
    'LIB_ITEM',
    'rememberFocusedFileForPresentationRefresh',
    'captureSelectionForFileListRefresh',
    'pendingSelectionRestore',
    'invalidateThumbnailRequests',
    'currentContentRequestId',
    'getFileList',
    'getMapSearchClusterFileList',
    'updateContent',
    'refreshLibraryTotalCount',
    'imageViewerSession',
    `${transpiled}; return { onMetadataSaved, onCaptureMetadataSaved };`,
  );

  const { onMetadataSaved, onCaptureMetadataSaved } = fn(
    fileList,
    selectedItemIndex,
    { get value() { return fileList.value[selectedItemIndex.value]; } },
    showCommentMsgbox,
    captureEditDialog,
    fileInfoRevision,
    (item) => !!item && !item.isPlaceholder && typeof item.id === 'number',
    (id, changes) => synced.push({ id, changes }),
    { value: false },
    async () => [],
    async () => true,
    tempViewMode,
    groupedModeActive,
    effectiveGroupBy,
    currentQueryParams,
    currentQuerySource,
    currentSmartQueryParams,
    currentCollectionId,
    currentSearchFileIds,
    libConfig,
    config,
    GROUP,
    SORT_TYPE,
    SIDEBAR,
    LIB_ITEM,
    () => { rememberedFocusCount++; },
    () => { capturedSelectionCount++; },
    pendingSelectionRestore,
    () => { invalidatedThumbsCount++; },
    currentContentRequestId,
    async (params, requestId, sourceContext) => {
      tempFileListCalls.push({ params, requestId, sourceContext });
    },
    async (ids, params, requestId) => {
      tempMapClusterCalls.push({ ids, params, requestId });
    },
    async () => { updatedContentCount++; },
    async () => { sidebarRefreshCount++; },
    imageViewerSession,
  );

  onMetadataSaved([file1], { taken_date: 200 });
  assert.equal(file1.taken_date, 200);
  assert.equal(fileInfoRevision.value, 1);
  assert.equal(synced.length, 1);
  assert.equal(clearedLazyCounts, 1);
  assert.equal(sidebarRefreshCount, 1);

  // Batch > 50 items in normal mode (no session.files) must not throw and syncs focused item
  const largeBatch = Array.from({ length: 60 }, (_, idx) => ({ id: idx + 1, taken_date: 250 }));
  onCaptureMetadataSaved([file1], largeBatch);
  assert.equal(file1.taken_date, 250);
  assert.equal(synced.length, 2);

  onCaptureMetadataSaved([file1], [{ id: 1, taken_date: 300, e_date_time: '2026:01:01 00:00:00' }]);
  assert.equal(file1.taken_date, 300);
  assert.equal(captureEditDialog.value, null);
  assert.equal(fileInfoRevision.value, 3);
  assert.equal(updatedContentCount, 0);

  // Re-sorts when viewing non-calendar list sorted by taken date (including inline onMetadataSaved)
  config.search.sortType = SORT_TYPE.TAKEN_DATE;
  onMetadataSaved([file1], { taken_date: 350, e_date_time: '2026:01:01 12:00:00' });
  assert.equal(rememberedFocusCount, 1);
  assert.equal(updatedContentCount, 1);

  onCaptureMetadataSaved([file1], [{ id: 1, taken_date: 400, e_date_time: '2026:01:02 00:00:00' }]);
  assert.equal(rememberedFocusCount, 2);
  assert.equal(updatedContentCount, 2);

  // Re-groups when grouped by location and GPS changed outside Location sidebar
  groupedModeActive.value = true;
  effectiveGroupBy.value = GROUP.LOCATION;
  onCaptureMetadataSaved([file1], [{ id: 1, taken_date: 400, e_date_time: '2026:01:02 00:00:00', gps_latitude: 35.6, gps_longitude: 139.7, geo_cc: 'JP' }]);
  assert.equal(rememberedFocusCount, 3);
  assert.equal(updatedContentCount, 3);

  // Re-queries Calendar view when capture date changes, even when sorted by name
  config.main.sidebarIndex = SIDEBAR.CALENDAR;
  config.search.sortType = SORT_TYPE.NAME;
  groupedModeActive.value = false;
  onCaptureMetadataSaved([file1], [{ id: 1, taken_date: 500, e_date_time: '2026:01:03 00:00:00', gps_latitude: 35.6, gps_longitude: 139.7, geo_cc: 'JP' }]);
  assert.equal(updatedContentCount, 4);

  // Does NOT re-query ungrouped Calendar view when only GPS changes
  onCaptureMetadataSaved([file1], [{ id: 1, taken_date: 500, e_date_time: '2026:01:03 00:00:00', gps_latitude: 34.7, gps_longitude: 135.5, geo_cc: 'JP' }]);
  assert.equal(updatedContentCount, 4);

  // Re-queries Location sidebar view when GPS changes
  config.main.sidebarIndex = SIDEBAR.LOCATION;
  onCaptureMetadataSaved([file1], [{ id: 1, taken_date: 500, e_date_time: '2026:01:03 00:00:00', gps_latitude: 48.8, gps_longitude: 2.3, geo_cc: 'FR' }]);
  assert.equal(updatedContentCount, 5);

  // Re-queries Smart Album when date_taken or location/has_gps rules exist
  config.main.sidebarIndex = SIDEBAR.LIBRARY;
  currentQuerySource.value = 'smart';
  currentSmartQueryParams.value = { rules: [{ field: 'date_taken', op: 'after', value: '2025-01-01' }] };
  onCaptureMetadataSaved([file1], [{ id: 1, taken_date: 600, e_date_time: '2026:01:04 00:00:00', gps_latitude: 48.8, gps_longitude: 2.3, geo_cc: 'FR' }]);
  assert.equal(updatedContentCount, 6);
  // Unrelated GPS change in date-only smart album skips refresh
  onCaptureMetadataSaved([file1], [{ id: 1, taken_date: 600, e_date_time: '2026:01:04 00:00:00', gps_latitude: 51.5, gps_longitude: -0.1, geo_cc: 'GB' }]);
  assert.equal(updatedContentCount, 6);
  // Location rule refreshes on GPS change
  currentSmartQueryParams.value = { rules: [{ field: 'has_gps', op: 'is', value: true }] };
  onCaptureMetadataSaved([file1], [{ id: 1, taken_date: 600, e_date_time: '2026:01:04 00:00:00', gps_latitude: null, gps_longitude: null, geo_cc: null }]);
  assert.equal(updatedContentCount, 7);

  // Re-queries temporary location view in place via getFileList without resetting tempViewMode
  currentQuerySource.value = 'query';
  currentSmartQueryParams.value = null;
  tempViewMode.value = 'location';
  currentQueryParams.value = { locationDepth: 1, locationCc: 'GB', locationAdmin1: '', locationName: '', searchFileType: 0 };
  onCaptureMetadataSaved([file1], [{ id: 1, taken_date: 600, e_date_time: '2026:01:04 00:00:00', gps_latitude: 35.6, gps_longitude: 139.7, geo_cc: 'JP' }]);
  assert.equal(tempViewMode.value, 'location');
  assert.equal(updatedContentCount, 7);
  assert.equal(tempFileListCalls.length, 1);
  assert.equal(tempFileListCalls[0].params.locationCc, 'GB');
  assert.equal(capturedSelectionCount, 0);
  assert.equal(invalidatedThumbsCount, 1);

  // Re-queries temporary map cluster view when GPS changes
  tempViewMode.value = 'map';
  currentQuerySource.value = 'search';
  currentSearchFileIds.value = [1];
  currentQueryParams.value = { gpsMinLat: 35, gpsMaxLat: 36, gpsMinLon: 139, gpsMaxLon: 140 };
  onCaptureMetadataSaved([file1], [{ id: 1, taken_date: 600, e_date_time: '2026:01:04 00:00:00', gps_latitude: 40.7, gps_longitude: -74.0, geo_cc: 'US' }]);
  assert.equal(tempMapClusterCalls.length, 1);
  assert.equal(updatedContentCount, 7);
});

test('FileInfo.vue renders Location header and editLocation trigger when location fields are enabled even without location values', async () => {
  const fileInfoSource = await readFile(new URL('../src/components/FileInfo.vue', import.meta.url), 'utf8');
  assert.match(fileInfoSource, /<div v-if="hasVisibleFields\('location'\)" class="shrink-0">/);
  assert.match(fileInfoSource, /@click\.stop="emit\('editLocation'\)"/);
  assert.match(fileInfoSource, /<div v-if="showMapPanel && hasLocationInfo" class="file-info-grid p-2">/);
});

test('saveLastPickedLocation and loadLastPickedLocation persist valid coordinates and clamp zoom', () => {
  mockStorage.clear();
  assert.equal(loadLastPickedLocation(), null);
  assert.equal(clampInitialMapZoom(18), 13);
  assert.equal(clampInitialMapZoom(2), 4);
  assert.equal(clampInitialMapZoom('bad', 10), 10);

  saveLastPickedLocation(35.6762, 139.6503, 17);
  assert.deepStrictEqual({ ...loadLastPickedLocation() }, {
    latitude: 35.6762,
    longitude: 139.6503,
    zoom: 13,
  });

  saveLastPickedLocation(99, 139.6503, 10);
  assert.deepStrictEqual({ ...loadLastPickedLocation() }, {
    latitude: 35.6762,
    longitude: 139.6503,
    zoom: 13,
  });
});

test('computeShiftOffsetSeconds clamps negative and non-finite inputs to zero', () => {
  assert.equal(computeShiftOffsetSeconds({ direction: 1, days: -2, hours: 1 }), 3600);
  assert.equal(computeShiftOffsetSeconds({ direction: -1, days: Number.NaN, minutes: 5 }), -300);
  assert.equal(computeShiftOffsetSeconds({ direction: 1, days: Number.NaN, hours: Number.NaN }), 0);
});

test('EditCaptureMetadataDialog places lat/lon inputs above the map and handles Escape globally', async () => {
  const dialogSource = await readFile(new URL('../src/components/EditCaptureMetadataDialog.vue', import.meta.url), 'utf8');
  const latInputIndex = dialogSource.indexOf('v-model="coordsInput"');
  const mapIndex = dialogSource.indexOf('<MapView');
  const clearIndex = dialogSource.indexOf('@click="clearValue"');
  const cancelIndex = dialogSource.indexOf('@click="close"');
  assert.ok(latInputIndex > 0 && mapIndex > latInputIndex, 'Latitude/Longitude inputs should appear above MapView');
  assert.ok(clearIndex > mapIndex && clearIndex < cancelIndex, 'Clear button should appear after MapView and before Cancel');
  assert.ok(!dialogSource.includes("{{ formattedPickedGps || '—' }}"), 'Empty GPS should not render a placeholder dash');
  assert.ok(dialogSource.includes("window.addEventListener('keydown', handleKeyDown)"), 'Dialog should handle Escape globally across both date and gps modes');
});

test('MapView editable mode normalizes wrapped longitudes and uses semi-transparent pin cursor', async () => {
  const mapSource = await readFile(new URL('../src/components/MapView.vue', import.meta.url), 'utf8');
  const cssSource = await readFile(new URL('../src/assets/app.css', import.meta.url), 'utf8');
  assert.ok(mapSource.includes('latlng.wrap()'), 'MapView should wrap longitudes past ±180 degrees');
  assert.ok(mapSource.includes("editable ? 'map-pin-cursor' : ''"), 'MapView should apply map-pin-cursor only when editable');
  assert.ok(cssSource.includes('.map-pin-cursor .leaflet-grab'), 'app.css should override leaflet grab cursor in editable mode');
  assert.ok(cssSource.includes("width='25' height='41'") && cssSource.includes("opacity='0.72'") && cssSource.includes(') 12 40, crosshair'), 'pin cursor should match Leaflet 25x41 marker size, stay semi-transparent, and anchor at tip (12, 40)');
});
