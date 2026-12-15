import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import ts from 'typescript';

// Options-API store definition, evaluated without Pinia: state() gives the
// data, actions are bound to it, getters read from it.
function loadStore() {
  const source = readFileSync(new URL('../src/stores/uiStore.js', import.meta.url), 'utf8');
  const { outputText } = ts.transpileModule(source, {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  });
  const definition = { exports: {} };
  const require = (name) => {
    assert.equal(name, 'pinia');
    return { defineStore: (_id, options) => options };
  };
  new Function('require', 'exports', outputText)(require, definition.exports);
  const options = definition.exports.useUIStore;
  const store = options.state();
  for (const [name, action] of Object.entries(options.actions)) store[name] = action.bind(store);
  store.getFileVersion = options.getters.getFileVersion(store);
  return store;
}

function fill(store, paths, firstIndex = 0) {
  for (let index = firstIndex; index < paths.length; index += 1) store.updateFileVersion(paths[index]);
}

test('file versions are unique across paths, so one path changing cannot hide another change', () => {
  const store = loadStore();
  store.updateFileVersion('/a.jpg');
  store.updateFileVersion('/b.jpg');
  store.updateFileVersion('/a.jpg');
  assert.equal(store.getFileVersion('/a.jpg'), 3);
  assert.equal(store.getFileVersion('/b.jpg'), 2);
  assert.equal(store.getFileVersion('/missing.jpg'), 0);
});

test('the version map keeps at most the cap and drops the least recently updated paths', () => {
  const store = loadStore();
  // More paths than the cap plus one check interval, so recycling has run at least once.
  const paths = Array.from({ length: 24576 }, (_, index) => `/p/${index}.jpg`);
  fill(store, paths);
  assert.ok(Object.keys(store.fileVersions).length <= 20000, `kept ${Object.keys(store.fileVersions).length} entries`);
  assert.equal(store.getFileVersion(paths[0]), 0, 'oldest path is recycled');

  // Re-inserting a path makes it the most recent entry again.
  const oldestKept = Object.keys(store.fileVersions)[0];
  const survivor = paths[0];
  store.updateFileVersion(survivor);
  const recycled = store.recycleFileVersions();
  assert.ok(recycled > 0);
  const kept = Object.keys(store.fileVersions);
  assert.ok(kept.length <= 20000, `kept ${kept.length} entries`);
  assert.ok(kept.includes(survivor), 'recently updated path survives');
  assert.equal(store.getFileVersion(oldestKept), 0, 'least recently updated path is recycled first');
});

test('a change after an entry was recycled is still visible to a holder of an older version', () => {
  const store = loadStore();
  const watched = '/watched.jpg';
  store.updateFileVersion(watched);
  const seenBeforeScan = store.getFileVersion(watched);

  // A scan touches 20,481 other files; the watched path falls out of the map.
  fill(store, Array.from({ length: 20481 }, (_, index) => `/scan/${index}.jpg`));
  assert.equal(store.getFileVersion(watched), 0);

  store.updateFileVersion(watched);
  const seenAfterEdit = store.getFileVersion(watched);
  assert.notEqual(seenAfterEdit, seenBeforeScan);
  assert.ok(seenAfterEdit > seenBeforeScan);
});
