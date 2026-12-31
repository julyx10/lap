import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import ts from 'typescript';
import { computed, markRaw, ref } from 'vue';

// Load getDisplayGeometry from utils.ts and getAspectRatio from layout.ts without DOM/Tauri imports.
const utilsSource = fs.readFileSync(new URL('../src/common/utils.ts', import.meta.url), 'utf8');
const geomStart = utilsSource.indexOf('export function getEditedDimensions(');
const geomEnd = utilsSource.indexOf('export function getPreviewUrl(', geomStart);
assert.ok(geomStart >= 0 && geomEnd > geomStart);
const geomCode = ts.transpile(
  utilsSource.slice(geomStart, geomEnd).replace(/export /g, ''),
  { target: ts.ScriptTarget.ES2022 },
);
const { getDisplayGeometry } = new Function(
  'getRawDisplayOptions',
  geomCode + '; return { getDisplayGeometry };',
)(() => ({ preferPair: false }));

const layoutSource = fs.readFileSync(new URL('../src/common/layout.ts', import.meta.url), 'utf8');
const aspectStart = layoutSource.indexOf('export function getAspectRatio(');
const aspectEnd = layoutSource.indexOf('export function calculateJustifiedLayout(', aspectStart);
assert.ok(aspectStart >= 0 && aspectEnd > aspectStart);
const aspectCode = ts.transpile(
  layoutSource.slice(aspectStart, aspectEnd).replace(/export /g, ''),
  { target: ts.ScriptTarget.ES2022 },
);
const { getAspectRatio } = new Function(aspectCode + '; return { getAspectRatio };')();

test('getAspectRatio(getDisplayGeometry(file)) inverts once without double-inverting rotated photos', () => {
  const landscape = { id: 1, width: 6000, height: 4000, rotate: 0 };
  assert.equal(getAspectRatio(getDisplayGeometry(landscape)), 1.5);
  assert.equal(getAspectRatio(getDisplayGeometry({ ...landscape, rotate: 90 })), 4000 / 6000);
  assert.equal(getAspectRatio(getDisplayGeometry({ ...landscape, rotate: -90 })), 4000 / 6000);
  assert.equal(getAspectRatio(getDisplayGeometry({ ...landscape, rotate: 270 })), 4000 / 6000);
  assert.equal(getAspectRatio(getDisplayGeometry({ ...landscape, rotate: 180 })), 1.5);

  const edited = { id: 2, width: 6000, height: 4000, edit_dimensions: [3000, 1500], rotate: 90 };
  assert.equal(getAspectRatio(getDisplayGeometry(edited)), 0.5);
});

// Verify symmetric rotate-left / rotate-right items in fileMenu.ts (normalizing CRLF for Windows).
const menuSource = fs.readFileSync(new URL('../src/common/fileMenu.ts', import.meta.url), 'utf8').replace(/\r\n/g, '\n');
const locale = JSON.parse(fs.readFileSync(new URL('../src/locales/en.json', import.meta.url), 'utf8'));
const icons = Object.fromEntries([...new Set(menuSource.match(/\bIcon\w+/g))].map(name => [name, {}]));
const menuCode = ts.transpile(
  menuSource.replace(/^import[\s\S]*?from ['"][^'"]+['"];?\n/gm, '').replace(/export /g, ''),
  { target: ts.ScriptTarget.ES2022 },
);
const deps = {
  computed, markRaw, ...icons,
  config: { externalAppsFor: () => [], defaultExternalApp: () => null, main: { sidebarIndex: 0 }, settings: { face: { enabled: false } } },
  libConfig: { album: { id: 1 }, activePane: 'album' }, SIDEBAR: { ALBUM: 1 },
  DEFAULT_PLATFORM: 'windows', getShortcutLabel: id => id, isWin: true,
  isOriginalUnavailable: file => !!file?.unavailable,
  isOriginalStorageUnavailable: file => !!file?.unavailable,
  requiresOriginalAction: () => false,
  requiresLocalContent: () => false,
  isPreviewOnlyDocument: () => false,
};
const useFileMenuItems = new Function(...Object.keys(deps), menuCode + ';return useFileMenuItems;')(...Object.values(deps));

test('context menus expose catalog-only rotate-left and rotate-right for images and disable them for videos', () => {
  const calls = [];
  const file = ref({ id: 1, name: 'photo.jpg', file_type: 1, unavailable: true });
  const menu = useFileMenuItems(file, ref(locale), false, key => key, action => calls.push(action));
  const left = menu.value.find(item => item.action?.actionName === 'rotate-left');
  const right = menu.value.find(item => item.action?.actionName === 'rotate-right');
  assert.ok(left && right);
  // Catalog-only rotation remains available even when the original file is offline.
  assert.equal(left.disabled, false);
  assert.equal(right.disabled, false);
  left.action();
  right.action();
  assert.deepEqual(calls, ['rotate-left', 'rotate-right']);

  // Videos disable rotate-left and rotate-right.
  file.value = { id: 2, name: 'clip.mp4', file_type: 2 };
  const videoLeft = menu.value.find(item => item.action?.actionName === 'rotate-left');
  const videoRight = menu.value.find(item => item.action?.actionName === 'rotate-right');
  assert.equal(videoLeft.disabled, true);
  assert.equal(videoRight.disabled, true);

  // Multi-select menu also exposes both rotate-left and rotate-right.
  const multiMenu = useFileMenuItems(file, ref(locale), false, key => key, action => calls.push(action), {
    selectMode: ref(true),
    selectionCount: ref(3),
    selectionMediaKind: ref('image'),
    selectionHasUnavailable: ref(true),
  });
  const multiLeft = multiMenu.value.find(item => item.action?.actionName === 'rotate-left');
  const multiRight = multiMenu.value.find(item => item.action?.actionName === 'rotate-right');
  assert.ok(multiLeft && multiRight);
  assert.equal(multiLeft.disabled, false);
  assert.equal(multiRight.disabled, false);
});

test('hover rotate buttons are opt-in by default and sync across windows', () => {
  const configStore = fs.readFileSync(new URL('../src/stores/configStore.js', import.meta.url), 'utf8');
  const settings = fs.readFileSync(new URL('../src/views/Settings.vue', import.meta.url), 'utf8');
  const main = fs.readFileSync(new URL('../src/main.js', import.meta.url), 'utf8');

  assert.match(configStore, /hoverRotateButtons:\s*false\b/);
  assert.match(settings, /watch\(\(\) => config\.settings\.grid\.hoverRotateButtons, \(newValue\) => \{[\s\S]*?settings-gridHoverRotateButtons-changed/);
  assert.match(settings, /listen\('settings-gridHoverRotateButtons-changed'/);
  assert.match(main, /listen\('settings-gridHoverRotateButtons-changed'/);
});
