import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import ts from 'typescript';
import { computed, reactive, ref, shallowReactive, watch, nextTick } from 'vue';

const source = readFileSync(new URL('../src/components/GridView.vue', import.meta.url), 'utf8');
const code = ts.transpile(source.slice(source.indexOf('const labelRange ='), source.indexOf('watch([needsTagLabels, needsPeopleLabels]')),
  { target: ts.ScriptTarget.ES2022 });

test('card label settings retain persisted values when adding and reordering options', () => {
  const constants = readFileSync(new URL('../src/common/constants.ts', import.meta.url), 'utf8');
  const start = constants.indexOf('export const GRID_LABEL =');
  const end = constants.indexOf('export type CardLabels', start);
  const { labels, order } = new Function(ts.transpile(constants.slice(start, end).replaceAll('export ', '')) + ';return { labels: GRID_LABEL, order: GRID_LABEL_ORDER };')();
  assert.equal(labels.LOCATION, 5);
  assert.equal(labels.TAGS, 9);
  assert.equal(labels.PEOPLE, 10);
  const settings = readFileSync(new URL('../src/views/Settings.vue', import.meta.url), 'utf8');
  const optionsCode = settings.slice(settings.indexOf('const gridLabelOptions ='), settings.indexOf('const thumbnailBadgeOptions ='));
  const locale = JSON.parse(readFileSync(new URL('../src/locales/en.json', import.meta.url), 'utf8'));
  const options = new Function('computed', 'localeMsg', 'GRID_LABEL_ORDER', optionsCode + ';return gridLabelOptions.value;')(
    computed, ref(locale), order);
  assert.deepEqual(options.map(option => option.value), [0, 1, 2, 3, 4, 9, 10, 5, 6, 7, 8]);
  assert.deepEqual(options.slice(5, 8).map(option => option.label), ['Tags', 'People', 'Location']);
});

test('card labels query only the visible files and only the selected fields', async () => {
  const config = reactive({ settings: { grid: { style: 0, labelPrimary: 1, labelSecondary: 3 } } });
  const library = reactive({ _libraryId: 'test' });
  const renderItems = ref(Array.from({ length: 50000 }, (_, index) => ({ id: index + 1 })));
  const requests = [];
  let delayRequest = false;
  let finishRequest;
  const create = new Function('ref', 'computed', 'shallowReactive', 'watch', 'config', 'libConfig', 'renderItems',
    'GRID_LABEL', 'getFileItem', 'getCardLabels', 'setTimeout', 'clearTimeout',
    code + ';return { labelRange, labelRevision, cardLabels };');
  let timer;
  const flush = async () => { await nextTick(); if (timer) { const run = timer; timer = undefined; await run(); } };
  const state = create(ref, computed, shallowReactive, watch, config, library, renderItems, { TAGS: 9, PEOPLE: 10 }, item => item,
    async (id, ids, tags, people) => {
      requests.push({ id, ids, tags, people });
      if (delayRequest) await new Promise(resolve => { finishRequest = resolve; });
      return Object.fromEntries(ids.map(fileId => [fileId, { tags: [], people: [] }]));
    }, run => { timer = run; return 1; }, () => { timer = undefined; });
  state.labelRange.value = { start: 10000, end: 10003 };
  await flush();
  assert.equal(requests.length, 0);

  config.settings.grid.labelSecondary = 9;
  await flush();
  assert.deepEqual(requests[0], { id: 'test', ids: [10001, 10002, 10003], tags: true, people: false });
  await flush();
  assert.equal(requests.length, 1);

  state.labelRange.value = { start: 10001, end: 10004 };
  await flush();
  assert.deepEqual(requests[1].ids, [10004]);
  assert.equal(state.cardLabels.size, 3);

  state.labelRevision.value++;
  await flush();
  assert.deepEqual(requests[2].ids, [10002, 10003, 10004]);

  config.settings.grid.labelPrimary = 10;
  await flush();
  assert.equal(requests[3].people, true);
  assert.equal(state.cardLabels.size, 3);

  delayRequest = true;
  state.labelRange.value = { start: 20000, end: 20003 };
  const first = flush();
  await nextTick();
  await Promise.resolve();
  assert.equal(requests.length, 5);

  state.labelRange.value = { start: 30000, end: 30003 };
  const obsolete = flush();
  await nextTick();
  state.labelRange.value = { start: 40000, end: 40003 };
  const latest = flush();
  await nextTick();
  assert.equal(requests.length, 5);

  delayRequest = false;
  finishRequest();
  await Promise.all([first, obsolete, latest]);
  assert.equal(requests.length, 6);
  assert.deepEqual(requests[5].ids, [40001, 40002, 40003]);
  assert.deepEqual([...state.cardLabels.keys()], [40001, 40002, 40003]);
});

test('montage truncates long captions without measuring every prefix', () => {
  const montage = readFileSync(new URL('../src/views/Montage.vue', import.meta.url), 'utf8');
  const start = montage.indexOf('if (ctx.measureText(text).width > maxWidth)');
  const end = montage.indexOf('ctx.fillText', start);
  const truncate = new Function('text', 'maxWidth', 'ctx', montage.slice(start, end) + ';return text;');
  let calls = 0;
  const ctx = { measureText: text => { calls++; return { width: Array.from(text).length }; } };
  assert.equal(truncate('📷'.repeat(2000), 30, ctx), '📷'.repeat(29) + '…');
  assert.ok(calls < 15);
  assert.equal(truncate('abc', 1, ctx), '');
  assert.equal(truncate('abc', 3, ctx), 'abc');
});

test('montage loads only the current caption field and ignores stale responses', async () => {
  const montage = readFileSync(new URL('../src/views/Montage.vue', import.meta.url), 'utf8');
  const code = ts.transpile(montage.slice(montage.indexOf('const captionLabels ='), montage.indexOf('const preservedFreeformLayout =')));
  const mode = ref('card');
  const captionField = ref(1);
  const files = ref([{ id: 2 }, { id: 1 }]);
  const requests = [];
  const state = new Function('ref', 'computed', 'watch', 'mode', 'captionField', 'files', 'libraryId', 'GRID_LABEL', 'getCardLabels',
    code + ';return { captionLabels, captionLabelsLoading };')(
    ref, computed, watch, mode, captionField, files, 'library', { TAGS: 9, PEOPLE: 10 },
    (...args) => new Promise(resolve => requests.push({ args, resolve })));
  await nextTick();
  assert.equal(requests.length, 0);
  captionField.value = 9;
  await nextTick();
  assert.deepEqual(requests[0].args, ['library', [1, 2], true, false]);
  assert.equal(state.captionLabelsLoading.value, true);
  captionField.value = 10;
  await nextTick();
  assert.deepEqual(requests[1].args, ['library', [1, 2], false, true]);
  requests[0].resolve({ 1: { tags: [['old', 'old']], people: [] } });
  await nextTick();
  assert.deepEqual(state.captionLabels.value, {});
  requests[1].resolve({ 1: { tags: [], people: ['Alex'] } });
  await nextTick();
  assert.deepEqual(state.captionLabels.value[1].people, ['Alex']);
  assert.equal(state.captionLabelsLoading.value, false);
  files.value = files.value.slice().reverse();
  await nextTick();
  assert.equal(requests.length, 2);
});
