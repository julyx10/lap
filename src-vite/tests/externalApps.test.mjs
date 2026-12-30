import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

const read = path => fs.readFileSync(new URL(path, import.meta.url), 'utf8');

test('external apps are picked and forgotten through the backend', () => {
  const dialog = read('../src/components/ExternalAppsDialog.vue');
  assert.doesNotMatch(dialog, /@tauri-apps\/plugin-dialog/);
  assert.match(dialog, /await pickExternalApp\(/);
  assert.match(dialog, /forgetExternalApp\(/);
});

test('apps already in Settings are handed to the backend at startup', () => {
  const main = read('../src/main.js');
  assert.match(main, /seedExternalApps\(/);
});

test('launching an app never shows an untranslated dialog', () => {
  assert.doesNotMatch(read('../../src-tauri/src/t_cmds.rs'), /Allow Lap to open your files/);
});
