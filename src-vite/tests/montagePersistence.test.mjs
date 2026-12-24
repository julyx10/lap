import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import vm from 'node:vm';
import { createApp, nextTick, watch } from 'vue';
import { createPinia, defineStore } from 'pinia';
import { createPersistedState } from 'pinia-plugin-persistedstate';
import ts from 'typescript';

const mainSource = await readFile(new URL('../src/main.js', import.meta.url), 'utf8');
const montageSource = await readFile(new URL('../src/views/Montage.vue', import.meta.url), 'utf8');
const listenerStart = mainSource.indexOf("listen('montage-config-changed'");
const listener = mainSource.slice(listenerStart, mainSource.indexOf('\n})', listenerStart) + 3);
const watcherStart = montageSource.indexOf('watch(() => config.montage,');
const watcher = montageSource.slice(watcherStart, montageSource.indexOf('}, { deep: true });', watcherStart) + '}, { deep: true });'.length);

test('custom page dimensions are rounded and bounded by both output limits', () => {
  const start = montageSource.indexOf('type CustomPageSide =');
  const end = montageSource.indexOf('const pageSize =', start);
  const code = ts.transpile(montageSource.slice(start, end));
  const config = { montage: { customWidth: 3508, customHeight: 2480 } };
  const setSide = new Function('config', 'MONTAGE_MAX_PAGE_SIDE', 'MONTAGE_MAX_PAGE_PIXELS',
    code + '\nreturn setCustomPageSide;')(config, 12000, 40_000_000);
  const input = valueAsNumber => ({ target: { valueAsNumber, value: '' } });
  setSide('customWidth', input(99999));
  assert.equal(config.montage.customWidth, 12000);
  setSide('customHeight', input(99999));
  assert.equal(config.montage.customHeight, 3333);
  setSide('customWidth', input(1234.8));
  assert.equal(config.montage.customWidth, 1235);
  setSide('customWidth', input(NaN));
  assert.equal(config.montage.customWidth, 1235);
  setSide('customWidth', input(0));
  assert.equal(config.montage.customWidth, 1);
});

test('montage loads selected metadata in one batch and preserves selection order', async () => {
  const start = montageSource.indexOf('async function loadFiles(');
  const end = montageSource.indexOf('\n}', start) + 2;
  const requests = [];
  const load = new Function('getFilesByIds', 'getThumbUrl', 'config', 'getActiveEditVersion', ts.transpile(montageSource.slice(start, end)) + ';return loadFiles;')(
    async ids => { requests.push(ids); return [{ id: 1, file_type: 1 }, { id: 2, file_type: 2 }, { id: 3, file_type: 1 }]; },
    id => `thumb-${id}`, { settings: { thumbnailSize: 512 } }, () => '');
  const result = await load([3, 2, 1, 99]);
  assert.deepEqual(requests, [[3, 2, 1, 99]]);
  assert.deepEqual(result.map(file => [file.id, file.thumbnail]), [[3, 'thumb-3'], [1, 'thumb-1']]);
});

test('main-window writes preserve collage preferences after cross-window sync', async () => {
  const data = new Map();
  const storage = { getItem: key => data.get(key) ?? null, setItem: (key, value) => data.set(key, value) };
  const useConfig = defineStore('configStore', {
    state: () => ({ montage: { mode: 'grid', spacing: 1, margin: 0, format: 0, quality: 0 }, settings: { language: 'en' } }),
    persist: true,
  });
  function windowStore() {
    const pinia = createPinia();
    pinia.use(createPersistedState({ storage }));
    createApp({}).use(pinia);
    return useConfig(pinia);
  }
  const main = windowStore();
  const collage = windowStore();
  const listeners = [];
  for (const [currentWindowLabel, config] of [['main', main], ['montage', collage]]) {
    vm.runInNewContext(listener, { config, currentWindowLabel,
      listen: (_name, callback) => listeners.push(callback),
    });
  }
  let events = 0;
  const stop = vm.runInNewContext(watcher, { config: collage, watch,
    tauriEmit: async (_name, payload) => {
      events++;
      for (const callback of listeners) callback({ payload });
    },
  });
  try {
    Object.assign(collage.montage, { mode: 'pile', spacing: 2.5, margin: 10, format: 2, quality: 1 });
    await nextTick();
    main.settings.language = 'zh';
    await nextTick();
    const reopened = windowStore();
    assert.deepEqual({ ...reopened.montage }, { mode: 'pile', spacing: 2.5, margin: 10, format: 2, quality: 1 });
    assert.equal(events, 1);
    assert.equal(reopened.settings.language, 'zh');
  } finally {
    stop();
  }
});
