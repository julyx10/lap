import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { computed, ref } from 'vue';
import ts from 'typescript';

const source = await readFile(new URL('../src/components/FileInfo.vue', import.meta.url), 'utf8');
const storeSource = await readFile(new URL('../src/stores/configStore.js', import.meta.url), 'utf8');

function previewPanels({ isVideoFile, config }) {
  const start = source.indexOf('const canShowHistogram = computed(');
  const end = source.indexOf('const hasPreviewNavigator');
  assert.ok(start >= 0 && end > start, 'preview panel computeds not found');
  return new Function('computed', 'isVideoFile', 'config',
    `${ts.transpile(source.slice(start, end))} return { canShowHistogram: canShowHistogram.value, showHistogramPanel: showHistogramPanel.value };`
  )(computed, isVideoFile, config);
}

function previewAction(name, args) {
  const start = source.indexOf(`function ${name}(`);
  const end = source.indexOf('\n}', start) + '\n}'.length;
  assert.ok(start >= 0 && end > start, `${name} not found`);
  return new Function(...args, ts.transpile(source.slice(start, end)) + `\nreturn ${name};`);
}

test('the thumbnail is always available and the histogram remains optional', () => {
  const image = ref(false);
  const config = { infoPanel: { showHistogram: false } };
  assert.deepEqual(previewPanels({ isVideoFile: image, config }), {
    canShowHistogram: true,
    showHistogramPanel: false,
  });
  config.infoPanel.showHistogram = true;
  assert.deepEqual(previewPanels({ isVideoFile: image, config }), {
    canShowHistogram: true,
    showHistogramPanel: true,
  });
});

test('histogram stays unavailable for video files', () => {
  const video = ref(true);
  const config = { infoPanel: { showHistogram: true } };
  assert.deepEqual(previewPanels({ isVideoFile: video, config }), {
    canShowHistogram: false,
    showHistogramPanel: false,
  });
});

test('toggleHistogram flips only the histogram flag and ignores videos', () => {
  const config = { infoPanel: { showHistogram: false } };
  const makeToggle = previewAction('toggleHistogram', ['canShowHistogram', 'config']);
  const image = makeToggle({ value: true }, config);
  image();
  assert.equal(config.infoPanel.showHistogram, true);
  image();
  assert.equal(config.infoPanel.showHistogram, false);

  const video = makeToggle({ value: false }, config);
  video();
  assert.equal(config.infoPanel.showHistogram, false);
});

test('togglePreview changes only the section visibility and preserves the histogram choice', () => {
  const config = { infoPanel: { showPreview: false, showHistogram: true } };
  const toggle = previewAction('togglePreview', ['config'])(config);
  toggle();
  assert.deepEqual(config.infoPanel, { showPreview: true, showHistogram: true });
  toggle();
  assert.deepEqual(config.infoPanel, { showPreview: false, showHistogram: true });
});

test('the template always renders the thumbnail and keeps the histogram conditional', () => {
  assert.doesNotMatch(source, /v-if="showThumbnailPanel"/);
  assert.doesNotMatch(source, /showThumbnailPanel/);
  assert.match(source, /v-if="showHistogramPanel"/);
  assert.match(source, /@click\.stop="toggleHistogram"/);
  assert.match(source, /v-if="showPreviewPanel && canShowHistogram"/);
  assert.doesNotMatch(source, /togglePreviewPanel/);
});

test('persisted previewMode migrates to the histogram flag', () => {
  const start = storeSource.indexOf('deserialize: (value) => {');
  assert.ok(start >= 0, 'deserialize not found');
  const bodyStart = start + 'deserialize: (value) => {'.length;
  const body = storeSource.slice(bodyStart, storeSource.lastIndexOf('return state;') + 'return state;'.length);
  const deserialize = new Function('value', body);
  const migrate = (mode) => deserialize(JSON.stringify({ infoPanel: { previewMode: mode } }));
  assert.deepEqual(migrate('histogram').infoPanel, { showHistogram: true });
  assert.deepEqual(migrate('thumbnail').infoPanel, { showHistogram: false });
  assert.equal('showThumbnail' in migrate('histogram').infoPanel, false);
  assert.equal('previewRestore' in migrate('histogram').infoPanel, false);
});

test('configStore no longer persists thumbnail or preview-restore flags', () => {
  assert.match(storeSource, /showHistogram: false,/);
  assert.doesNotMatch(storeSource, /showThumbnail:/);
  assert.doesNotMatch(storeSource, /previewRestore:/);
});
