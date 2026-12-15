import ts from 'typescript';
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { compile, computed, createSSRApp, ref, reactive } from 'vue';
import { renderToString } from 'vue/server-renderer';

const source = await readFile(new URL('../src/components/FileInfo.vue', import.meta.url), 'utf8');

test('searchable source metadata displays the indexed values, including empty values', () => {
  const start = source.indexOf('const sourceKeys =');
  const end = source.indexOf('const organizationMetadata', start);
  const keys = ['software'];
  const fields = ['e_software'];
  const details = Object.fromEntries(keys.map(key => [key, { values: [`stale ${key}`] }]));
  const rows = fileInfo => new Function('props', 'metadataDetails', 't', 'fieldVisible', 'displayField', ts.transpile(
    `${source.slice(start, end)}; return detailRows('source', ${JSON.stringify(keys)});`, { target: ts.ScriptTarget.ES2022 }
  ))({ fileInfo }, { value: details }, key => key, () => true, () => true);
  assert.deepEqual(rows(Object.fromEntries(fields.map((field, index) => [field, keys[index]]))).map(row => row.value), keys);
  assert.deepEqual(rows({}).map(row => row.value), keys.map(() => ''));
});
function section(key) {
  const markers = {
    organization: '<!-- Organization -->',
    camera_settings: '<!-- Camera Settings (MakerNotes) -->',
    source_metadata: '<!-- Source Metadata -->',
  };
  const marker = markers[key];
  assert.ok(marker, `unknown section: ${key}`);
  const markerIndex = source.indexOf(marker);
  assert.ok(markerIndex >= 0, `${key} marker not found`);
  const start = source.indexOf('<div', markerIndex);
  assert.ok(start >= 0, `${key} section start not found`);

  const tagPattern = /<div\b[^>]*>|<\/div>/g;
  tagPattern.lastIndex = start;
  let depth = 0;
  for (let match = tagPattern.exec(source); match; match = tagPattern.exec(source)) {
    depth += match[0].startsWith('</') ? -1 : 1;
    if (depth === 0) {
      return source.slice(start, tagPattern.lastIndex);
    }
  }
  throw new Error(`${key} section is unbalanced`);
}
async function render(key, overrides = {}) {
  const context = {
    detailSections: {source:{loading:false}},
    sourceDetailRows: [{ key: "software", value: "SOURCE SOFTWARE", source: "EXIF", label: "file_info.detail_fields.software" }], detailsLoading: false, detailsError: false,
    IconEdit: {}, editableMetadataFields: [], fieldVisible: () => false, organizationMetadata: [], showOrganizationPanel: true, showSourceMetadataPanel: false, hasSourceMetadata: true,
    toggleOrganization() {}, toggleSourceMetadata() {}, emit() {}, getShortcutLabel: () => 'M',
    isPrimaryGeneralInfo: false, displayTags: [], fileCollections: [], filePersons: [],
    config: { settings: { face: { enabled: false } } },
    fileInfo: { comments: '', e_description: 'ORIGINAL SOURCE TEXT' }, ...overrides,
  };
  const app = createSSRApp({ data: () => context, render: compile(section(key)) });
  app.config.globalProperties.$t = key => key;
  for (const name of ['IconRight', 'FavoriteRatingControl', 'TButton', 'IconRotate', 'IconCollection', 'IconPerson']) {
    app.component(name, { render: () => null });
  }
  return renderToString(app);
}

test('organization keeps catalog controls on the companion tab and displays editable metadata', async () => {
  const html = await render('organization');
  assert.doesNotMatch(html, /file_info.marks/);
  assert.doesNotMatch(html, /file_info.comment/);
  assert.doesNotMatch(html, /<template[\s>]/, 'description must be visible DOM, not inert template content');
  assert.doesNotMatch(html, /—/);
  assert.doesNotMatch(html, /<button[^>]*text-left/);
  assert.doesNotMatch(html, /ORIGINAL SOURCE TEXT/);
  const filled = await render('organization', { organizationMetadata: [{ key: 'comments', label: 'file_info.comment', value: 'USER DESCRIPTION' }] });
  assert.match(filled, /file_info.comment/);
  assert.match(filled, /USER DESCRIPTION/);
});

test('source metadata is hidden until expanded and displays source software', async () => {
  assert.doesNotMatch(await render('source_metadata'), /SOURCE SOFTWARE/);
  const expanded = await render('source_metadata', { showSourceMetadataPanel: true });
  assert.match(expanded, /SOURCE SOFTWARE/);
  assert.match(expanded, /file_info.detail_fields.software/);
  assert.doesNotMatch(source, /description: 'e_description'/);
});

test('location accepts zero coordinates and rejects missing or invalid coordinates', () => {
  const start = source.indexOf('const hasCoordinates = computed(');
  const end = source.indexOf('const cameraText', start);
  assert.ok(start >= 0 && end > start);
  const valid = fileInfo => new Function('computed', 'props', `${source.slice(start, end)}; return hasCoordinates.value;`)(computed, { fileInfo });
  for (const [lat, lon, expected] of [[0,0,true], ['0','120',true], [null,0,false], ['',0,false], [91,0,false], [0,181,false], ['bad',0,false]]) {
    assert.equal(valid({ gps_latitude: lat, gps_longitude: lon }), expected);
  }
});


test('section visibility follows field choices even when values are empty', () => {
  const start = source.indexOf('const hasCaptureInfo = computed(');
  const end = source.indexOf('const showBasicInfoPanel', start);
  const evaluate = selected => new Function('computed', 'hasVisibleFields', 'hideEmptyFields', 'sourceDetailRows',
    `${source.slice(start, end)}; return [hasCaptureInfo.value, hasLocationInfo.value, hasSourceMetadata.value];`
  )(computed, section => selected.includes(section), { value: false }, { value: [{ key: 'description' }] });
  assert.deepEqual(evaluate([]), [false, false, true]);
  assert.deepEqual(evaluate(['capture', 'source']), [true, false, true]);
});


test('GPS display uses DMS and hemisphere letters with correct rounding at boundaries', async () => {
  const utils = await readFile(new URL('../src/common/utils.ts', import.meta.url), 'utf8');
  const start = utils.indexOf('export function formatGpsCoordinates(');
  const end = utils.indexOf('/// format camera', start);
  assert.ok(start >= 0 && end > start);
  const code = ts.transpile(utils.slice(start, end).replace('export ', ''), { target: ts.ScriptTarget.ES2022 });
  const format = new Function(`${code}; return formatGpsCoordinates;`)();
  assert.equal(format(39.9042, 116.4074), '39°54′15.12″ N, 116°24′26.64″ E');
  assert.equal(format(-33.8688, -151.2093), '33°52′07.68″ S, 151°12′33.48″ W');
  assert.equal(format(0, 0), '0°00′00.00″ N, 0°00′00.00″ E');
  assert.equal(format(89.99999999, 179.99999999), '90°00′00.00″ N, 180°00′00.00″ E');
  for (const pair of [[null,0], ['',0], [' ',0], [91,0], [0,181], ['bad',0]]) assert.equal(format(...pair), '');
});


test('source metadata section is absent when no source fields are selected', async () => {
  assert.doesNotMatch(await render('source_metadata', { hasSourceMetadata: false }), /file_info.source_metadata/);
});


test('altitude accepts sea level and negative elevations but not missing or invalid values', () => {
  const start = source.indexOf('const hasAltitude = computed(');
  const end = source.indexOf('const cameraText', start);
  assert.ok(start >= 0 && end > start);
  const valid = altitude => new Function('computed', 'props', `${source.slice(start, end)}; return hasAltitude.value;`)(computed, { fileInfo: { gps_altitude: altitude } });
  for (const altitude of [0, -12.5, 1234, '0']) assert.equal(valid(altitude), true);
  for (const altitude of [null, undefined, '', ' ', NaN, Infinity, 'bad']) assert.equal(valid(altitude), false);
});

function detailsFixture(file = { id: 1, file_path: '/1.jpg', e_title: 'DB title' }, fieldVisible = key => !key.startsWith('cameraSettings.')) {
  const props = reactive({ fileInfo: file });
  const pending = [], calls = [], timers = [];
  const deps = {
    props, ref, computed, fieldVisible, displayField: key => fieldVisible(key), libConfig: { _libraryId: 'test' }, t: key => key,
    isOriginalUnavailable: file => file?.album_accessible === false,
    showSourceMetadataPanel: ref(true), showMetadataPanel: ref(true), showCameraSettingsPanel: ref(false), showMapPanel: ref(false),
    generalFileInfo: ref({}), refreshingFile: ref(null),
    activeInfoKey: { get value() { return `test:${props.fileInfo.id}`; } },
    setTimeout: callback => { const timer = { callback }; timers.push(timer); return timer; },
    clearTimeout: timer => { if (timer) timer.cancelled = true; },
    invoke: (command, args) => {
      calls.push({ command, args });
      return command === 'cancel_file_metadata_requests' ? Promise.resolve() : new Promise((resolve, reject) => pending.push({ args, resolve, reject }));
    },
  };
  const a = source.indexOf('type MetadataDetail =');
  const b = source.indexOf('const LoadingIcon', a);
  const w = source.indexOf('watch(() => [libConfig._libraryId, props.fileInfo?.id, props.fileInfo?.file_path');
  const c = source.indexOf('  const sameFile', w);
  const d = source.indexOf('}, { immediate: true });', c);
  assert.ok(a >= 0 && b > a && c > w && d > c);
  const body = ts.transpile(`${source.slice(a, b)}
    function changeFile(values, previous) { ${source.slice(c, d)} }
    return { changeFile, infoReady, metadataDetails, detailSections, loadMetadataDetails, sourceDetailRows };
  `, { target: ts.ScriptTarget.ES2022 });
  const state = new Function(...Object.keys(deps), body)(...Object.values(deps));
  const select = id => {
    const previous = ['test', props.fileInfo.id];
    props.fileInfo = { id, file_path: `/${id}.jpg`, e_title: `DB ${id}` };
    state.changeFile(['test', id], previous);
  };
  return { props, pending, calls, timers, state, select };
}
const settle = () => new Promise(resolve => setImmediate(resolve));

test('uncached file waits for all expanded sections and publishes successful fields with DB fallback', async () => {
  const f = detailsFixture();
  f.state.changeFile(['test', 1], undefined);
  assert.equal(f.pending.length, 2);
  assert.equal(f.state.infoReady.value, false);
  f.pending[0].resolve({ credit: { values: ['credit'], source: 'XMP' } });
  await settle();
  assert.equal(f.state.infoReady.value, false);
  assert.deepEqual(f.state.metadataDetails.value, {});
  f.pending[1].reject(new Error('read failed'));
  await settle();
  assert.equal(f.state.infoReady.value, true);
  assert.equal(f.state.metadataDetails.value.credit.values[0], 'credit');
  assert.ok(!f.state.sourceDetailRows.value.some(row => row.key === 'title'));
});

test('offline albums and cloud-only originals show DB immediately without any file-detail IPC', () => {
  for (const flags of [{ album_accessible: false }, { cloud_only: true }]) {
    const f = detailsFixture({ id: 1, e_title: 'DB title', ...flags });
    f.state.changeFile(['test', 1], undefined);
    assert.equal(f.state.infoReady.value, true);
    assert.equal(f.calls.length, 0);
    assert.deepEqual(f.state.metadataDetails.value, {});
  }
});

test('cached files show immediately and late replies cannot publish a previous file', async () => {
  const f = detailsFixture();
  f.state.changeFile(['test', 1], undefined);
  f.pending[0].resolve({ credit: { values: ['cached'], source: 'XMP' } });
  f.pending[1].resolve({});
  await settle();
  f.select(2);
  assert.equal(f.state.infoReady.value, false);
  f.select(1);
  assert.equal(f.state.infoReady.value, true);
  assert.equal(f.state.metadataDetails.value.credit.values[0], 'cached');
  f.pending[2].resolve({ credit: { values: ['stale'], source: 'XMP' } });
  f.pending[3].resolve({});
  f.pending[4].resolve({ credit: { values: ['cached'], source: 'XMP' } });
  f.pending[5].resolve({});
  await settle();
  assert.equal(f.state.metadataDetails.value.credit.values[0], 'cached');
});

test('timeout cancels reads and releases the complete DB-only panel', async () => {
  const f = detailsFixture();
  f.state.changeFile(['test', 1], undefined);
  for (const timer of f.timers) timer.callback();
  await settle();
  assert.equal(f.state.infoReady.value, true);
  assert.deepEqual(f.state.metadataDetails.value, {});
  assert.equal(f.calls.filter(call => call.command === 'cancel_file_metadata_requests').length, 2);
});

test('empty-file message is shown only when the parent confirms the new view is empty', async () => {
  const content = await readFile(new URL('../src/components/Content.vue', import.meta.url), 'utf8');
  assert.match(content, /:empty="hasConfirmedEmptyContent"/);
  const start = source.indexOf('<div v-else-if="empty"');
  const end = source.indexOf('\n  </div>\n</template>', start);
  assert.ok(start >= 0 && end > start);
  const template = source.slice(start, end).replace('v-else-if="empty"', 'v-if="empty"');
  for (const empty of [false, true]) {
    const app = createSSRApp({ data: () => ({ empty }), render: compile(template) });
    app.config.globalProperties.$t = key => key;
    app.component('IconFile', { render: () => null });
    const html = await renderToString(app);
    assert.equal(html.includes('file_info.empty_title'), empty);
  }
});


test('DB-only field choices do not start realtime metadata reads', () => {
  const f = detailsFixture(undefined, key => ['source.title', 'source.headline', 'capture.camera'].includes(key));
  f.state.changeFile(['test', 1], undefined);
  assert.equal(f.calls.length, 0);
  assert.equal(f.state.infoReady.value, true);
});

test('field choices allow no fields and reject unknown fields', async () => {
  const registry = await readFile(new URL('../src/common/fileInfoFields.ts', import.meta.url), 'utf8');
  const module = await import(`data:text/javascript;base64,${Buffer.from(ts.transpile(registry, {target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext})).toString('base64')}`);
  assert.deepEqual(module.normalizeFileInfoFields([]), []);
  assert.equal(module.allFileInfoFields.includes('source.description'), false);
  assert.deepEqual(module.normalizeFileInfoFields(['unknown', 'source.software', 'source.software']), ['source.software']);
  assert.deepEqual(module.normalizeFileInfoFields(undefined), module.normalizeFileInfoFields(module.defaultFileInfoFields));
  assert.equal(module.normalizeFileInfoFields(module.defaultFileInfoFields).length, module.defaultFileInfoFields.length);
  for (const locale of ['en','ar','cs','de','es','fr','hu','it','ja','ko','nl','pl','pt','ru','tr','uk','vi','zh-CN','zh-TW']) {
    const messages = JSON.parse(await readFile(new URL(`../src/locales/${locale}.json`, import.meta.url), 'utf8'));
    for (const group of module.fileInfoFieldGroups) {
      for (const key of [group.label, ...group.fields.map(field => field.label)].filter(key => key !== 'GPS')) {
        assert.equal(typeof key.split('.').reduce((object, part) => object?.[part], messages), 'string', `${locale}: ${key}`);
      }
    }
  }
});


test('auto-hide removes only empty fields, retaining zero values', () => {
  const start = source.indexOf('const hideEmptyFields =');
  const end = source.indexOf('const hasVisibleFields =', start);
  const config = reactive({ infoPanel: { hideEmptyFields: false } });
  const display = new Function('computed', 'config', 'fieldVisible', `${ts.transpile(source.slice(start, end))}; return displayField;`)(computed, config, key => key !== 'hidden');
  assert.equal(display('file.size', null), true);
  config.infoPanel.hideEmptyFields = true;
  for (const value of [null, undefined, '', '  ']) assert.equal(display('file.size', value), false);
  for (const value of [0, '0', 'text']) assert.equal(display('file.size', value), true);
  assert.equal(display('hidden', 'text'), false);
  assert.match(source, /v-if="displayField\('file.name'/);
  assert.match(source, /v-if="hasFileInfo"/);
});

test('auto-hide removes empty sections while retaining sections with selected content', () => {
  const start = source.indexOf('const hasCaptureInfo =');
  const end = source.indexOf('const showBasicInfoPanel', start);
  const selected = new Set(['capture.camera', 'location.gps', 'source.title']);
  const deps = {
    computed, hideEmptyFields: { value: true },
    displayField: (key, value) => selected.has(key) && value != null && String(value).trim() !== '',
    fieldVisible: key => selected.has(key), hasVisibleFields: () => true,
    cameraText: ref(''), captureTimeText: ref(''), exposureText: ref(''), props: { fileInfo: {} },
    captureDetailRows: ref([]), locationMetadata: ref([]), locationDetailRows: ref([]), sourceDetailRows: ref([]),
    hasCoordinates: ref(false), hasAltitude: ref(false), formatGeoLocation: () => '', locale: ref('en'),
  };
  const sections = new Function(...Object.keys(deps), `${source.slice(start, end)}; return [hasCaptureInfo, hasLocationInfo, hasSourceMetadata];`)(...Object.values(deps));
  assert.deepEqual(sections.map(section => section.value), [false, false, false]);
  deps.cameraText.value = 'Nikon';
  deps.hasAltitude.value = true;
  deps.sourceDetailRows.value = [{ key: 'title', value: 'Title' }];
  assert.deepEqual(sections.map(section => section.value), [true, true, true]);
  deps.hasAltitude.value = false;
  assert.equal(sections[1].value, false);
  deps.locationMetadata.value = [{ key: 'e_city', value: 'Kyoto' }];
  assert.equal(sections[1].value, true);
});

test('IPTC Core location fields stay hidden in default preset and appear when enabled', async () => {
  const registry = await readFile(new URL('../src/common/fileInfoFields.ts', import.meta.url), 'utf8');
  const module = await import(`data:text/javascript;base64,${Buffer.from(ts.transpile(registry, { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext })).toString('base64')}`);
  const iptcKeys = ['location.e_sublocation', 'location.e_city', 'location.e_state', 'location.e_country', 'location.e_country_code'];
  for (const key of iptcKeys) {
    assert.equal(module.defaultFileInfoFields.includes(key), false, `${key} should not be in defaultFileInfoFields`);
    assert.equal(module.allFileInfoFields.includes(key), true, `${key} should be in allFileInfoFields`);
  }
  assert.deepEqual(
    module.getVisibleEditableMetadataFields(module.defaultFileInfoFields).map(field => field.key),
    ['e_title', 'comments'],
  );
  assert.deepEqual(
    module.getVisibleEditableMetadataFields([...module.defaultFileInfoFields, 'location.e_city', 'location.e_country_code']).map(field => field.key),
    ['e_title', 'comments', 'e_city', 'e_country_code'],
  );
});

test('EditCaptureMetadataDialog blocks save during reset preview and keeps sync pendingReset', async () => {
  const dialog = await readFile(new URL('../src/components/EditCaptureMetadataDialog.vue', import.meta.url), 'utf8');
  assert.match(dialog, /type="submit"[^>]*:disabled="saving \|\| resetting \|\| !canSave"/);
  assert.match(dialog, /if \(saving\.value \|\| resetting\.value \|\| !canSave\.value\) return;/);
  assert.match(dialog, /watch\(\[dateInput, action\],[\s\S]*?\{\s*flush:\s*'sync'\s*\}\)/);
  assert.match(dialog, /@blur="searchOpen = false"/);
});


test('File section follows rendered fields and ignores the retired duration setting', () => {
  const start = source.indexOf('const hasFileInfo =');
  const end = source.indexOf('const hasCaptureInfo =', start);
  const generalFileInfo = ref({ file_type: 1 });
  const imageDetailRows = ref([]);
  const selected = new Set(['file.iccProfile']);
  let hideEmpty = true;
  const displayField = (key, value) => selected.has(key) && (!hideEmpty || (value != null && String(value).trim() !== ''));
  const hasInfo = new Function('computed', 'generalFileInfo', 'generalFolderBreadcrumbs', 'imageDetailRows', 'displayField',
    `${source.slice(start, end)}; return hasFileInfo;`)(computed, generalFileInfo, ref([]), imageDetailRows, displayField);
  assert.equal(hasInfo.value, false, 'missing selected ICC profile must not leave an empty section');
  imageDetailRows.value = [{ key: 'iccProfile', value: 'sRGB' }];
  assert.equal(hasInfo.value, true);
  imageDetailRows.value = [];
  selected.clear();
  selected.add('file.duration');
  generalFileInfo.value = { file_type: 2, duration: 15 };
  assert.equal(hasInfo.value, false, 'duration belongs to the filename badge');
  hideEmpty = false;
  generalFileInfo.value = { file_type: 2 };
  assert.equal(hasInfo.value, false, 'the legacy duration choice does not create a field');
  selected.clear();
  generalFileInfo.value = { file_type: 1, name: 'image.jpg' };
  assert.equal(hasInfo.value, false, 'no selected fields hides the section');
  selected.add('file.size');
  hideEmpty = true;
  generalFileInfo.value = { file_type: 1, size: 0 };
  assert.equal(hasInfo.value, true, 'zero bytes is a valid value');
});


test('File Info switches between paired files and shows duration only on MOV', async () => {
  const utils = await readFile(new URL('../src/common/utils.ts', import.meta.url), 'utf8');
  const helpers = utils.slice(utils.indexOf('export function formatVideoDurationBadge'), utils.indexOf('export function formatDuration'));
  const code = source.slice(source.indexOf('const isLivePhoto ='), source.indexOf('const generalFileUnavailable'));
  const watchStart = source.lastIndexOf('watch(', source.indexOf('props.fileInfo?.id, hasFileCompanion.value'));
  const watchCode = source.slice(watchStart, source.indexOf('const startRename', watchStart));
  const props = reactive({ fileInfo: {
    id: 1, name: 'IMG.HEIC', media_subtype: 'live_photo', live_photo_video_id: 2,
    live_photo_video_path: '/album/IMG.MOV', file_type: 1, size: 100, companion_size: 200,
  } });
  let resetCompanion;
  let companionLoads = 0;
  const tabs = new Function('computed', 'ref', 'props', 'getFileExtension', 'watch', 'getFileInfo', 'formatDuration', ts.transpile(
    `${helpers.replace('export function', 'function')}
${code}
${watchCode}
return { generalInfoTab, generalFileInfo, videoDurationBadge, primaryFileLabel, selectFileCompanionTab };`,
  ))(computed, ref, props, name => name.split('.').at(-1), (_, handler) => { resetCompanion = handler; },
    async id => {
      companionLoads++;
      return id === 2 ? { id, name: 'IMG.MOV', file_type: 2, size: 200, duration: 3 }
        : { id, name: 'RAW.JPG', file_type: 1, size: 300 };
    }, seconds => `0:0${seconds}`);

  resetCompanion([1, true, 2]);
  assert.equal(companionLoads, 0, 'companion must load lazily');
  assert.equal(tabs.primaryFileLabel.value, 'HEIC');
  assert.equal(tabs.generalFileInfo.value.size, 100);
  assert.equal(tabs.videoDurationBadge.value, '');
  await tabs.selectFileCompanionTab();
  assert.equal(companionLoads, 1);
  assert.equal(tabs.generalFileInfo.value.name, 'IMG.MOV');
  assert.equal(tabs.generalFileInfo.value.size, 200);
  assert.equal(tabs.videoDurationBadge.value, '0:03');

  props.fileInfo = {
    id: 4, name: 'RAW.NEF', file_type: 3, size: 400,
    media_subtype: 'raw_jpeg_pair', live_photo_video_id: 5, live_photo_video_path: '/album/RAW.JPG',
  };
  resetCompanion([4, true, 5]);
  assert.equal(tabs.generalInfoTab.value, 'primary');
  assert.equal(tabs.primaryFileLabel.value, 'RAW');
  assert.equal(tabs.generalFileInfo.value.size, 400);
  await tabs.selectFileCompanionTab();
  assert.equal(tabs.generalFileInfo.value.name, 'RAW.JPG');
  assert.equal(tabs.generalFileInfo.value.size, 300);
  assert.equal(tabs.videoDurationBadge.value, '');

  props.fileInfo = { id: 3, name: 'OTHER.JPG', file_type: 1 };
  resetCompanion([3, false, null]);
  await tabs.selectFileCompanionTab();
  assert.equal(tabs.generalInfoTab.value, 'primary');
  assert.equal(tabs.generalFileInfo.value.name, 'OTHER.JPG');
  assert.equal(tabs.videoDurationBadge.value, '');
});


test('StatusBar shows a Live Photo as one item with the combined size', async () => {
  const statusBar = await readFile(new URL('../src/components/StatusBar.vue', import.meta.url), 'utf8');
  const utils = await readFile(new URL('../src/common/utils.ts', import.meta.url), 'utf8');
  const templateStart = statusBar.indexOf('<div class="flex h-full');
  const templateEnd = statusBar.indexOf('<ContextMenu', templateStart);
  assert.ok(templateStart >= 0 && templateEnd > templateStart);
  const template = statusBar.slice(templateStart, templateEnd);
  const sizeHelper = utils.slice(utils.indexOf('export function getMediaItemSize'), utils.indexOf('export function formatFileSize'));
  const getMediaItemSize = new Function(ts.transpile(sizeHelper.replace('export function', 'function')) + '; return getMediaItemSize;')();
  const currentFile = { name: 'IMG.HEIC', file_type: 1, size: 100, companion_size: 200 };
  const formatFileSize = size => `${size} B`;
  const fieldSetup = statusBar.slice(statusBar.indexOf('const visibleFields ='), statusBar.indexOf('const containerClass'));
  const resolveFields = new Function(
    'computed', 'currentFile', 'config', 'normalizeStatusBarFields',
    'shortenFilename', 'formatCameraInfo', 'getFolderPath', 'formatTakenDate', 'formatCaptureSettings',
    'IconPhoto', 'IconVideo', 'IconFile', 'IconAspectRatio', 'IconCalendarDay',
    'IconFolder', 'IconFolders', 'IconCameraAperture', 'IconCamera', 'IconLocation',
    ts.transpile(fieldSetup) + '; return visibleFields();'
  );
  const icon = () => null;
  const visibleFields = resolveFields(
    callback => callback, { value: currentFile }, { settings: {} },
    () => [{ key: 'name', visible: true }],
    name => name, () => '', () => '', () => '', () => '',
    ...Array(10).fill(icon)
  );
  const app = createSSRApp({
    data: () => ({
      fileList: [currentFile], selectedFile: null, selectionCount: 0, emptyMessage: '',
      hasRealSelectedFile: true, itemPosition: '2 / 4', totalFileSize: 500,
      isLivePhoto: true, rawPairBadge: '', formatFileSize, visibleFields, currentFile, getMediaItemSize,
    }),
    render: compile(template),
  });
  app.config.globalProperties.$t = (key, args) => key === 'statusbar.items_summary'
    ? `${args.count} items (${args.size})`
    : 'LIVE';
  for (const name of ['IconList', 'IconLivePhoto']) app.component(name, { render: () => null });
  const html = await renderToString(app);
  assert.match(html, /2 \/ 4 items \(500 B\)/);
  assert.match(html, /IMG\.HEIC.*LIVE.*300 B/s);
});

test('inline metadata saves the captured file once and Escape discards edits', async () => {
  const start = source.indexOf('const metadataEdit ='), end = source.indexOf('// Rename logic', start);
  const calls = [], events = [];
  const props = {fileInfo:{id:10,e_title:'Old'}};
  const deps = {ref,props,libConfig:{_libraryId:'library'},fileInfoBusy:ref(false),uiStore:{pushInputHandler(){},removeInputHandler(){}},
    nextTick:async()=>{},watch(){},onBeforeUnmount(){},toast:{error(){}},t:key=>key,
    editFileMetadata:async(...args)=>{calls.push(args);},emit:(...args)=>events.push(args)};
  const editor = new Function(...Object.keys(deps),ts.transpile(source.slice(start,end),{target:ts.ScriptTarget.ES2022})+';return {startInlineMetadata,saveInlineMetadata,cancelInlineMetadata,metadataDraft};')(...Object.values(deps));
  await editor.startInlineMetadata('e_title');
  editor.metadataDraft.value='New';
  props.fileInfo={id:20,e_title:'Other'};
  await editor.saveInlineMetadata();await editor.saveInlineMetadata();
  assert.deepEqual(calls,[['library',[10],{e_title:'New'}]]);
  assert.equal(events[0][1][0].id,10);
  await editor.startInlineMetadata('e_title');editor.metadataDraft.value='Discard';
  editor.cancelInlineMetadata();await editor.saveInlineMetadata();
  assert.equal(calls.length,1);
});

test('metadata inline Enter is not forwarded to the global rename shortcut', async () => {
  const app = await readFile(new URL('../src/App.vue', import.meta.url), 'utf8');
  const start = app.indexOf('const handleKeyDown ='), end = app.indexOf('function normalizeScale', start);
  const events = [];
  const deps = {handleMainWindowScaleShortcut:()=>false,isMac:true,matchesShortcut:()=>false,
    useUIStore:()=>({isInputActive:name=>name==='FileInfo-metadata'}),emit:(...args)=>events.push(args)};
  const handler = new Function(...Object.keys(deps),ts.transpile(app.slice(start,end),{target:ts.ScriptTarget.ES2022})+';return handleKeyDown;')(...Object.values(deps));
  handler({key:'Enter'});
  assert.deepEqual(events,[]);
});

test('dynamic metadata inputs display their draft and update it on native input events', () => {
  const start = source.indexOf('<component', source.indexOf('<!-- Metadata -->'));
  const end = source.indexOf('/>',start)+2;
  const render = compile(source.slice(start,end));
  for (const key of ['e_title','comments']) {
    const context = {$t:key=>key,metadataEdit:{key},field:{key},metadataDraft:'Existing value',setMetadataInput(){},handleInlineMetadataKeydown(){},saveInlineMetadata(){},cancelInlineMetadata(){}};
    const vnode = render.call(context,context,[]);
    assert.equal(vnode.type,key==='comments'?'textarea':'input');
    assert.equal(vnode.props.value,'Existing value');
    vnode.props.onInput({target:{value:'Changed value'}});
    assert.equal(context.metadataDraft,'Changed value');
  }
});

test('inline metadata keys ignore IME composition and preserve modified Enter', () => {
  const start = source.indexOf('function handleInlineMetadataKeydown('), end = source.indexOf('function cancelInlineMetadata(', start);
  let saved=0, cancelled=0, prevented=0;
  const handler = new Function('saveInlineMetadata','cancelInlineMetadata',ts.transpile(source.slice(start,end),{target:ts.ScriptTarget.ES2022})+';return handleInlineMetadataKeydown;')(()=>{saved++;},()=>{cancelled++;});
  const event = (key, extra={}) => ({key,preventDefault(){prevented++;},...extra});
  handler(event('Enter',{isComposing:true}));
  handler(event('Escape',{isComposing:true}));
  handler(event('Enter',{keyCode:229}));
  handler(event('Escape',{keyCode:229}));
  handler(event('Enter',{shiftKey:true}));
  assert.deepEqual([saved,cancelled,prevented],[0,0,0]);
  handler(event('Enter'));
  handler(event('Escape'));
  assert.deepEqual([saved,cancelled,prevented],[1,1,2]);
});

test('failed inline metadata saves restore the original draft for retry', async () => {
  const start = source.indexOf('const metadataEdit ='), end = source.indexOf('// Rename logic', start);
  let fail=true; const calls=[];
  const props={fileInfo:{id:10,e_title:'Old'}};
  const deps={ref,props,libConfig:{_libraryId:'library'},fileInfoBusy:ref(false),uiStore:{pushInputHandler(){},removeInputHandler(){}},nextTick:async()=>{},watch(){},onBeforeUnmount(){},toast:{error(){}},t:key=>key,
    editFileMetadata:async(...args)=>{calls.push(args);if(fail)throw new Error('test failure');},emit(){},console:{error(){}}};
  const editor=new Function(...Object.keys(deps),ts.transpile(source.slice(start,end),{target:ts.ScriptTarget.ES2022})+';return {startInlineMetadata,saveInlineMetadata,metadataEdit,metadataDraft};')(...Object.values(deps));
  await editor.startInlineMetadata('e_title');editor.metadataDraft.value='  Draft  ';
  await editor.saveInlineMetadata();
  assert.equal(editor.metadataEdit.value.key,'e_title');
  assert.equal(editor.metadataDraft.value,'  Draft  ');
  fail=false;await editor.saveInlineMetadata();
  assert.equal(editor.metadataEdit.value,null);
  assert.deepEqual(calls[1],['library',[10],{e_title:'Draft'}]);
});

test('camera concepts cover raw fields, remain off by default and share controls', async () => {
  const source = await readFile(new URL('../src/common/fileInfoFields.ts', import.meta.url), 'utf8');
  const code = ts.transpile(source.replaceAll('export ', ''), { target: ts.ScriptTarget.ES2022 });
  const { cameraSettingsFields, cameraSettingsSelectionKey, defaultFileInfoFields, normalizeFileInfoFields } = new Function(`${code}; return { cameraSettingsFields, cameraSettingsSelectionKey, defaultFileInfoFields, normalizeFileInfoFields };`)();
  assert.equal(cameraSettingsFields.length, 1);
  assert.equal(defaultFileInfoFields.some(key => key.startsWith('cameraSettings.')), false);
  assert.equal(cameraSettingsSelectionKey('cameraSettings.filmSimulation'), 'cameraSettings.parameters');
  assert.equal(cameraSettingsSelectionKey('cameraSettings.pictureProfile'), 'cameraSettings.parameters');
  assert.equal(cameraSettingsSelectionKey('cameraSettings.dynamicRangeExpansion'), 'cameraSettings.parameters');
  assert.equal(cameraSettingsSelectionKey('cameraSettings.shadowCorrection'), 'cameraSettings.parameters');
  const raw = cameraSettingsFields.flatMap(field => field.sources);
  assert.equal(raw.length, 35);
  assert.equal(new Set(raw).size, 35);
  assert.deepEqual(normalizeFileInfoFields(['cameraSettings.filmSimulation']), []);
});

test('camera settings section is collapsed by default and renders rows when expanded', async () => {
  const collapsed = await render('camera_settings', {
    hasCameraSettings: true,
    showCameraSettingsPanel: false,
    toggleCameraSettings() {},
    cameraSettingsDetailRows: [
      { key: 'filmSimulation', label: 'file_info.detail_fields.filmSimulation', value: 'Classic Chrome' },
    ],
  });
  assert.match(collapsed, /file_info\.camera_settings/);
  assert.doesNotMatch(collapsed, /Classic Chrome/);

  const expanded = await render('camera_settings', {
    hasCameraSettings: true,
    showCameraSettingsPanel: true,
    toggleCameraSettings() {},
    cameraSettingsDetailRows: [
      { key: 'filmSimulation', label: 'file_info.detail_fields.filmSimulation', value: 'Classic Chrome' },
      { key: 'dynamicRange', label: 'file_info.detail_fields.dynamicRange', value: 'Auto (DR100)' },
    ],
  });
  assert.match(expanded, /Classic Chrome/);
  assert.match(expanded, /Auto \(DR100\)/);

  const hidden = await render('camera_settings', {
    hasCameraSettings: false,
    showCameraSettingsPanel: false,
    toggleCameraSettings() {},
    cameraSettingsDetailRows: [],
  });
  assert.doesNotMatch(hidden, /file_info\.camera_settings/);
});

test('selected camera settings load even when their section is collapsed', () => {
  const f = detailsFixture(undefined, key => key.startsWith('cameraSettings.'));
  f.state.changeFile(['test', 1], undefined);
  assert.equal(f.pending.length, 1);
  assert.equal(f.pending[0].args.section, 'cameraSettings');
});

test('camera fields follow manufacturer scope and unknown makes show only actual values', async () => {
  const source = await readFile(new URL('../src/common/fileInfoFields.ts', import.meta.url), 'utf8');
  const code = ts.transpile(source.replaceAll('export ', ''), { target: ts.ScriptTarget.ES2022 });
  const applies = new Function(`${code}; return cameraSettingsFieldApplies;`)();
  assert.equal(applies('filmSimulation', 'FUJIFILM', ''), true);
  assert.equal(applies('pictureStyle', 'FUJIFILM', ''), false);
  assert.equal(applies('pictureStyle', 'Canon', ''), true);
  assert.equal(applies('grainEffect', 'OM Digital Solutions', ''), true);
  assert.equal(applies('highlightCorrection', 'RICOH', ''), true);
  assert.equal(applies('filmSimulation', null, ''), false);
  assert.equal(applies('filmSimulation', null, 'Classic Chrome'), true);
});
