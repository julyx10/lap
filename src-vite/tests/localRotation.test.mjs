import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import ts from 'typescript';
import { computed, markRaw, ref } from 'vue';

// Load getDisplayGeometry from utils.ts without DOM/Tauri imports.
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

test('getDisplayGeometry swaps width and height for 90 and 270 degree local rotations', () => {
  const base = { id: 1, width: 6000, height: 4000, rotate: 0 };
  assert.equal(getDisplayGeometry(base), base);

  assert.deepEqual(
    { width: getDisplayGeometry({ ...base, rotate: 90 }).width, height: getDisplayGeometry({ ...base, rotate: 90 }).height },
    { width: 4000, height: 6000 },
  );
  assert.deepEqual(
    { width: getDisplayGeometry({ ...base, rotate: -90 }).width, height: getDisplayGeometry({ ...base, rotate: -90 }).height },
    { width: 4000, height: 6000 },
  );
  assert.deepEqual(
    { width: getDisplayGeometry({ ...base, rotate: 270 }).width, height: getDisplayGeometry({ ...base, rotate: 270 }).height },
    { width: 4000, height: 6000 },
  );
  assert.deepEqual(
    { width: getDisplayGeometry({ ...base, rotate: 450 }).width, height: getDisplayGeometry({ ...base, rotate: 450 }).height },
    { width: 4000, height: 6000 },
  );
  assert.deepEqual(
    { width: getDisplayGeometry({ ...base, rotate: 180 }).width, height: getDisplayGeometry({ ...base, rotate: 180 }).height },
    { width: 6000, height: 4000 },
  );
  assert.deepEqual(
    { width: getDisplayGeometry({ ...base, rotate: 360 }).width, height: getDisplayGeometry({ ...base, rotate: 360 }).height },
    { width: 6000, height: 4000 },
  );
});

test('getDisplayGeometry combines edited dimensions with local rotation', () => {
  const edited = { id: 2, width: 6000, height: 4000, edit_dimensions: [3000, 1500], rotate: 90 };
  const result = getDisplayGeometry(edited);
  assert.equal(result.width, 1500);
  assert.equal(result.height, 3000);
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
