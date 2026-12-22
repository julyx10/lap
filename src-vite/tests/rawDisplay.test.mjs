import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import ts from 'typescript';
import { computed, ref } from 'vue';

const source = fs.readFileSync(new URL('../src/common/rawDisplay.ts', import.meta.url), 'utf8');
const js = ts.transpile(source.replace(/^import .*;$/gm, '').replace(/export /g, ''), { target: ts.ScriptTarget.ES2022 });
const settings = { rawPreviewSource: 'embedded', groupRawJpegPairs: false, rawPairDisplaySource: 'jpeg' };
const { getRawDisplayOptions, rawDisplayKey, appendRawDisplayParams } = new Function('useConfigStore', js + '; return { getRawDisplayOptions, rawDisplayKey, appendRawDisplayParams };')(() => ({ settings }));

test('preview modes generate three distinct cache keys and request policies', () => {
  const keys = new Set();
  for (const source of ['embedded', 'rendered', 'brightened']) {
      settings.rawPreviewSource = source;
      keys.add(rawDisplayKey());
      const params = new URLSearchParams();
      appendRawDisplayParams(params);
      assert.equal(params.get('rawPreviewMode'), source === 'embedded' ? 'embedded' : 'rendered');
      assert.equal(params.get('rawAutoBright'), String(source === 'brightened'));
  }
  assert.equal(keys.size, 3);
});

test('local RAW override removes paired JPEG preference without changing settings', () => {
  settings.groupRawJpegPairs = true;
  const before = { ...settings };
  const params = new URLSearchParams('rawPairDisplay=jpeg');
  appendRawDisplayParams(params, { mode: 'rendered', autoBright: false, preferPair: false });
  assert.equal(params.get('rawPairDisplay'), 'raw');
  assert.deepEqual(settings, before);
  assert.equal(getRawDisplayOptions().preferPair, true);
});

const imageSource = fs.readFileSync(new URL('../src/components/Image.vue', import.meta.url), 'utf8');
const selectionSource = ts.transpile(imageSource.slice(imageSource.indexOf('const rawModeSource ='), imageSource.indexOf('let rawAbortController')), { target: ts.ScriptTarget.ES2022 });

test('direct RAW buttons override the paired preview and respect embedded availability', () => {
  const defaults = { mode: 'embedded', autoBright: false, preferPair: true };
  const rawOverride = ref(null);
  const rawSource = ref('pair');
  const rawEmbeddedUnavailable = ref(true);
  const rawRequestPending = ref(false);
  const requestedRawOptions = computed(() => rawOverride.value || defaults);
  const { selectRawMode, selectRawPair } = new Function(
    'computed', 'ref', 'rawOverride', 'rawSource', 'rawRequestPending', 'rawSelectionVersion',
    'rawEmbeddedUnavailable', 'requestedRawOptions', 'getRawDisplayOptions',
    'IconEmbedded', 'IconRender', 'IconBrightness', 'props',
    selectionSource + '; return { selectRawMode, selectRawPair };',
  )(computed, ref, rawOverride, rawSource, rawRequestPending, ref(0), rawEmbeddedUnavailable,
    requestedRawOptions, () => defaults, {}, {}, {}, { editVersion: '' });
  selectRawMode('embedded');
  assert.equal(rawOverride.value, null);
  selectRawMode('brightened');
  assert.deepEqual(rawOverride.value, { mode: 'rendered', autoBright: true, preferPair: false });
  selectRawPair();
  assert.deepEqual(rawOverride.value, { mode: 'rendered', autoBright: true, preferPair: true });
});

const loaderSource = ts.transpile(imageSource.slice(imageSource.indexOf('async function loadRawImage'), imageSource.indexOf('watch(() => [scale.value')), { target: ts.ScriptTarget.ES2022 });

test('a superseded RAW response cannot replace the latest source or leak a blob URL', async () => {
  const requests = [];
  const urls = new Set();
  const load = new Function('fetch', 'props', 'getPreviewUrl', 'appendRawDisplayParams', 'requestedRawOptions', 'Image', 'rawObjectUrls', `let rawAbortController = null; const rawViewerId = 'test-viewer'; ${loaderSource}; return loadRawImage;`)(
    (_url, options) => new Promise(resolve => requests.push({ resolve, signal: options.signal })),
    { fileId: 42, fileVersion: 1 }, () => 'http://preview.localhost/test/42', appendRawDisplayParams,
    { value: { mode: 'rendered', autoBright: true, preferPair: false } },
    class { naturalWidth = 100; naturalHeight = 100; async decode() {} }, urls,
  );
  const older = load('photo.dng');
  const rejected = assert.rejects(older, /cancelled/);
  const newer = load('photo.dng');
  assert.equal(requests[0].signal.aborted, true);
  const response = () => ({ ok: true, blob: async () => new Blob(['image']), headers: new Headers({ 'X-Raw-Source': 'brightened', 'X-Raw-Embedded-Unavailable': 'true', 'X-Raw-Pair': 'JPEG' }) });
  requests[1].resolve(response());
  const latest = await newer;
  requests[0].resolve(response());
  await rejected;
  // preferPair is false: a response header must not expose a paired JPEG.
  assert.deepEqual(latest.raw, { source: 'brightened', unavailable: true, pair: null });
  assert.equal(urls.size, 1);
  URL.revokeObjectURL(latest.src);
});

const utilsSource = fs.readFileSync(new URL('../src/common/utils.ts', import.meta.url), 'utf8');
const previewUrlSource = ts.transpile(utilsSource.slice(utilsSource.indexOf('export function getPreviewUrl('), utilsSource.indexOf('const affinityExtensions')).replace('export ', ''), { target: ts.ScriptTarget.ES2022 });

test('editor URLs carry the selected RAW mode without opting into a companion image', () => {
  const getPreviewUrl = new Function('isWin', '_thumbLibraryId', 'useUIStore', 'appendRawDisplayParams', previewUrlSource + '; return getPreviewUrl;')(
    false, 'test-library', () => ({ getFileVersion: () => 7 }), appendRawDisplayParams,
  );
  const urls = new Set();
  for (const source of ['embedded', 'rendered', 'brightened']) {
      settings.rawPreviewSource = source;
      settings.groupRawJpegPairs = true;
      const url = getPreviewUrl(42, 'photo.dng', false, 3, true, { ...getRawDisplayOptions(), preferPair: false });
      urls.add(url);
      const params = new URL(url).searchParams;
      assert.equal(params.get('forEditing'), 'true');
      assert.equal(params.get('rawPreviewMode'), source === 'embedded' ? 'embedded' : 'rendered');
      assert.equal(params.get('rawAutoBright'), String(source === 'brightened'));
      assert.equal(params.get('rawPairDisplay'), 'raw');
      assert.equal(params.get('v'), '3');
      assert.equal(params.get('u'), '7');
  }
  assert.equal(urls.size, 3);
  const nonRaw = new URL(getPreviewUrl(42, 'photo.heic', false, 3, true)).searchParams;
  assert.equal(nonRaw.get('forEditing'), 'true');
  assert.equal(nonRaw.has('rawPreviewMode'), false);
  const browsing = new URL(getPreviewUrl(42, 'photo.dng')).searchParams;
  assert.equal(browsing.has('forEditing'), false);
  assert.equal(browsing.get('rawPairDisplay'), 'jpeg');
});

test('the editor resolves the displayed companion as its source and keeps the RAW target ID', async () => {
  const editor = fs.readFileSync(new URL('../src/views/ImageEditor.vue', import.meta.url), 'utf8');
  const loadSource = ts.transpile(editor.slice(editor.indexOf('async function loadFileInfo('), editor.indexOf('const isProcessing =')), { target: ts.ScriptTarget.ES2022 });
  const load = new Function('getFileInfo', 'getRawDisplayOptions', 'ref', 'getThumbUrl', 'getPreviewUrl', 'invoke', `
    const imageReady = ref(false), fileInfo = ref(null), editorTargetId = ref(0);
    const newFileName = ref(''), initialImageSrc = ref('');
    const versionState = ref(null), versionError = ref('');
    const libConfig = { _libraryId: 'test' };
    let editorFileRequest = 0, editorRawMode, editingRawOptions;
    let pendingVersion, savedControlState = '', allowClose = false;
    const closeEditorWindow = async () => {};
    ${loadSource}
    return { loadFileInfo, fileInfo, editorTargetId, initialImageSrc, getRawOptions: () => editingRawOptions };
  `);
  const raw = { id: 42, file_type: 3, media_subtype: 'raw_jpeg_pair', live_photo_video_id: 43, file_path: 'photo.dng' };
  const pair = { id: 43, file_type: 1, file_path: 'photo.heic', e_orientation: 6 };
  const files = new Map([[42, raw], [43, pair]]);
  const state = load(async id => files.get(id), getRawDisplayOptions, ref, () => '', id => `preview:${id}`,
    async () => ({ state: { activeVersionId: null, versions: [] } }));

  assert.equal(await state.loadFileInfo(42, 'pair'), true);
  assert.equal(state.fileInfo.value.file_path, 'photo.heic');
  assert.equal(state.fileInfo.value.e_orientation, 6);
  assert.equal(state.editorTargetId.value, 42);
  assert.equal(state.initialImageSrc.value, 'preview:43');
  assert.equal(state.getRawOptions(), undefined);

  assert.equal(await state.loadFileInfo(42, 'embedded'), true);
  assert.equal(state.fileInfo.value.file_path, 'photo.dng');
  assert.equal(state.getRawOptions().mode, 'embedded');

  files.delete(43);
  assert.equal(await state.loadFileInfo(42, 'pair'), true);
  assert.equal(state.fileInfo.value.file_path, 'photo.dng');
});

test('reopening the same RAW in a different preview mode reloads the editor', async () => {
  const editor = fs.readFileSync(new URL('../src/views/ImageEditor.vue', import.meta.url), 'utf8');
  const listener = editor.slice(editor.indexOf("async (event: any) => {", editor.indexOf("await listen('update-file'")), editor.indexOf('\n  });', editor.indexOf("await listen('update-file'")) + 4);
  const calls = [];
  const updateFile = new Function('calls', `
    const editorTargetId = { value: 42 }, isLoadingImage = { value: false };
    let editorRawMode = 'embedded', editorFileRequest = 0;
    async function loadFileInfo(id, mode) {
      editorFileRequest++;
      editorRawMode = mode;
      calls.push([id, mode]);
      return true;
    }
    const clearCrop = () => calls.push('crop');
    const resetResize = () => calls.push('resize');
    const initEditImage = () => calls.push('reload');
    return ${listener.replace('event: any', 'event')};
  `)(calls);
  await updateFile({ payload: { fileId: 42, rawMode: 'embedded' } });
  assert.deepEqual(calls, []);
  await updateFile({ payload: { fileId: 42, rawMode: 'brightened' } });
  assert.deepEqual(calls, [[42, 'brightened'], 'crop', 'resize', 'reload']);
});

test('save-as keeps the clicked source and edit parameters while checking filenames', async () => {
  const editor = fs.readFileSync(new URL('../src/views/ImageEditor.vue', import.meta.url), 'utf8');
  const saveSource = ts.transpile(editor.slice(editor.indexOf('const executeSave ='), editor.indexOf('</script>')), { target: ts.ScriptTarget.ES2022 });
  const files = [];
  const versions = [];
  const results = [];
  const state = { target: 42, source: '/album/photo.heic', crop: 12, baseName: 'photo' };
  let filenameChecked;
  const filenameCheck = new Promise(resolve => { filenameChecked = resolve; });
  const clickSave = new Function('state', 'editImage', 'checkFileExists', 'uiStore', 'sendToParent', `
    const cropStatus = { value: 0 }, effectiveSaveAsNew = { value: true };
    const libConfig = { _libraryId: 'test-lib' };
    const isSaving = { value: false }, showOverwriteConfirm = { value: false }, pendingDiscard = { value: null };
    const isProcessing = { get value() { return isSaving.value; } };
    const editorTargetId = { get value() { return state.target; } };
    const fileInfo = { get value() { return { file_path: state.source }; } };
    const newFileName = { get value() { return state.baseName; } };
    const getSelectedOutputFormat = () => 'jpg';
    const getFolderPath = path => path.slice(0, path.lastIndexOf('/'));
    const getFullPath = (folder, name) => folder + '/' + name;
    const combineFileName = (name, format) => name + '.' + format;
    const setEditParams = (destFilePath, outputFormat) => ({
      sourceFilePath: state.source, destFilePath, outputFormat, crop: { x: state.crop },
    });
    ${saveSource}
    return clickSave;
  `)(state, async params => { files.push(params); return true; }, () => filenameCheck,
    { updateFileVersion: path => versions.push(path), activeAdjustments: { filePath: '/other/raw.dng' } },
    event => results.push(event));

  const saving = clickSave();
  Object.assign(state, { target: 51, source: '/other/raw.dng', crop: 99, baseName: 'raw' });
  await clickSave();
  filenameChecked(false);
  await saving;

  assert.deepEqual(files, [{
    sourceFilePath: '/album/photo.heic', destFilePath: '/album/photo_1.jpg', outputFormat: 'jpg', crop: { x: 12 },
  }]);
  assert.deepEqual(versions, ['/album/photo.heic', '/album/photo_1.jpg']);
  assert.deepEqual(results, [{ type: 'success', sourceFileId: 42, saveAsNew: true, filePath: '/album/photo_1.jpg', libraryId: 'test-lib' }]);
});
