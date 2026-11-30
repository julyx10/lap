import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { computed, nextTick, ref } from 'vue';
import ts from 'typescript';

const read = (path) => readFile(new URL(path, import.meta.url), 'utf8');

const thumbnailSource = await read('../src/components/Thumbnail.vue');
const storeSource = await read('../src/stores/configStore.js');
const settingsSource = await read('../src/views/Settings.vue');
const contentSource = await read('../src/components/Content.vue');
const mainSource = await read('../src/main.js');
const utilsSource = await read('../src/common/utils.ts');

const shortcutsExports = {};
new Function('exports', ts.transpile(await read('../src/common/shortcuts.ts'), {
  target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS,
}))(shortcutsExports);
const { matchesShortcut, findShortcutMatches } = shortcutsExports;

function extractObject(source, marker) {
  const start = source.indexOf(marker);
  assert.ok(start >= 0, `${marker} not found`);
  const open = source.indexOf('{', start);
  let depth = 0;
  for (let i = open; i < source.length; i++) {
    if (source[i] === '{') depth++;
    if (source[i] === '}') depth--;
    if (depth === 0) return source.slice(open, i + 1);
  }
  throw new Error(`unbalanced object for ${marker}`);
}

function extractFunction(source, name) {
  const sf = ts.createSourceFile('f.ts', source, ts.ScriptTarget.ES2022, true);
  let found = null;
  const visit = (node) => {
    if (ts.isFunctionDeclaration(node) && node.name?.text === name) found = node;
    node.forEachChild(visit);
  };
  visit(sf);
  assert.ok(found, `${name} not found`);
  return ts.createPrinter({}).printNode(ts.EmitHint.Unspecified, found, sf);
}

function loadFunction(source, name) {
  const exports = {};
  new Function('exports', ts.transpile(extractFunction(source, name), {
    target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS,
  }))(exports);
  return exports[name];
}

// The real formatters, sliced out of utils.ts like other tests do.
const formatFileSize = loadFunction(utilsSource, 'formatFileSize');
const getMediaItemSize = loadFunction(utilsSource, 'getMediaItemSize');

function tooltipState({ config, file, window }) {
  const containerRef = { value: null };
  let watchCallback = null;
  window.addEventListener = window.addEventListener ?? (() => {});
  window.removeEventListener = window.removeEventListener ?? (() => {});
  // Single-slot fake timer: firing `tick` simulates the dwell delay elapsing.
  const timers = {
    pending: null,
    setTimeout: (fn, delay) => { timers.pending = { fn, delay }; return 1; },
    clearTimeout: () => { timers.pending = null; },
  };
  const deps = {
    computed,
    ref,
    nextTick,
    watch: (getter, callback) => { watchCallback = callback; },
    onMounted: () => {},
    onBeforeUnmount: () => {},
    props: { file },
    containerRef,
    config,
    window,
    setTimeout: timers.setTimeout,
    clearTimeout: timers.clearTimeout,
    formatFileSize,
    getMediaItemSize,
    formatTimestamp: (timestamp) => `ts:${timestamp}`,
  };
  const hoverBlock = thumbnailSource
    .slice(thumbnailSource.indexOf('const HOVER_INFO_DELAY'),
      thumbnailSource.indexOf('function handleDoubleClick'));
  const factory = new Function(...Object.keys(deps),
    ts.transpile(hoverBlock, { target: ts.ScriptTarget.ES2022 })
    + '\nreturn { showHoverInfo, hoverInfoStyle, hoverInfoName, hoverInfoPath, hoverInfoSize, hoverInfoDate, scheduleHoverInfo, cancelHoverInfo, tooltipRef, onThumbnailPointerEnter, onThumbnailPointerLeave, hoverInfoEntering };');
  const state = factory(...Object.values(deps));
  state.containerRef = containerRef;
  state.timers = timers;
  // Stub the tooltip element so placement can be measured, like the template ref.
  state.tooltipRef.value = { offsetWidth: 200, offsetHeight: 80 };
  // Simulate the config watch firing, as Vue would when the setting changes.
  state.setConfig = (enabled) => {
    config.settings.grid.hoverInfoTooltip = enabled;
    watchCallback(enabled);
  };
  state.tick = () => { const pending = timers.pending; timers.pending = null; pending?.fn(); };
  // Resolve the async placement (hidden render -> measure -> visible).
  state.settled = async () => { await nextTick(); await Promise.resolve(); };
  return state;
}

test('default config keeps the hover info tooltip opt-in (issue #441)', () => {
  const grid = extractObject(storeSource, 'grid: {');
  const gridSettings = new Function(`return (${grid.replace(/^grid: /, '')});`)();
  assert.equal(gridSettings.hoverInfoTooltip, false);
});

test('H toggles the tooltip in the content context without conflicting with other bindings', () => {
  for (const platform of ['mac', 'windows', 'linux']) {
    for (const shift of [false, true]) {
      const event = { key: 'h', code: 'KeyH', altKey: false, ctrlKey: false, metaKey: false, shiftKey: shift };
      assert.equal(matchesShortcut('view.hoverInfoTooltip', event, platform), true);
      assert.deepEqual(findShortcutMatches('content', event, platform), ['view.hoverInfoTooltip']);
    }
  }
});

test('tooltip only appears while the feature is enabled and the pointer rests on the thumbnail', () => {
  const config = { settings: { grid: { hoverInfoTooltip: false } } };
  const file = { name: 'IMG_0001.JPG', file_path: '/photos/IMG_0001.JPG', size: 2048, modified_at: 1700000000 };
  const rect = { left: 10, width: 100, top: 120, bottom: 220 };
  const state = tooltipState({ config, file, window: { innerWidth: 800, innerHeight: 420 } });
  state.containerRef.value = { getBoundingClientRect: () => rect };

  // Disabled: resting on the thumbnail schedules nothing.
  state.scheduleHoverInfo();
  state.tick();
  assert.equal(state.showHoverInfo.value, false);

  config.settings.grid.hoverInfoTooltip = true;
  // Pointer leaves before the dwell delay: nothing shows.
  state.scheduleHoverInfo();
  state.cancelHoverInfo();
  state.tick();
  assert.equal(state.showHoverInfo.value, false);

  // Pointer rests past the dwell delay: tooltip shows.
  state.scheduleHoverInfo();
  assert.equal(state.showHoverInfo.value, false);
  assert.equal(state.timers.pending.delay, 500);
  state.tick();
  assert.equal(state.showHoverInfo.value, true);
  state.cancelHoverInfo();
  assert.equal(state.showHoverInfo.value, false);
});

test('re-enabling while the pointer rests on the thumbnail shows the tooltip immediately, without re-entering or dwelling', () => {
  const config = { settings: { grid: { hoverInfoTooltip: false } } };
  const file = { name: 'IMG_0001.JPG', file_path: '/photos/IMG_0001.JPG', size: 2048, modified_at: 1700000000 };
  const rect = { left: 10, width: 100, top: 120, bottom: 220 };
  const state = tooltipState({ config, file, window: { innerWidth: 800, innerHeight: 420 } });
  state.containerRef.value = { getBoundingClientRect: () => rect };

  // Pointer enters while disabled: nothing scheduled.
  state.onThumbnailPointerEnter();
  state.tick();
  assert.equal(state.showHoverInfo.value, false);

  // Toggle on via hotkey while still hovering: shown immediately, no dwell.
  state.setConfig(true);
  assert.equal(state.showHoverInfo.value, true);

  // Toggle off and on again: still shown without leaving the thumbnail.
  state.setConfig(false);
  assert.equal(state.showHoverInfo.value, false);
  state.setConfig(true);
  assert.equal(state.showHoverInfo.value, true);

  // Pointer leave cancels even after re-enabling.
  state.onThumbnailPointerLeave();
  state.tick();
  assert.equal(state.showHoverInfo.value, false);
});

test('tooltip is positioned below the thumbnail and flips above near the viewport bottom', async () => {
  const config = { settings: { grid: { hoverInfoTooltip: true } } };
  const file = { name: 'IMG_0001.JPG', file_path: '/photos/IMG_0001.JPG' };
  const highRect = { left: 10, width: 100, top: 120, bottom: 220 };
  const lowRect = { left: 10, width: 100, top: 580, bottom: 680 };

  const high = tooltipState({ config, file, window: { innerWidth: 800, innerHeight: 420 } });
  high.containerRef.value = { getBoundingClientRect: () => highRect };
  high.scheduleHoverInfo();
  high.tick();
  await high.settled();
  const below = high.hoverInfoStyle.value;
  assert.equal(below.position, 'fixed');
  assert.equal(below.visibility, 'visible');
  assert.equal(below.top, `${highRect.bottom + 6}px`);
  // Centered on the 100px thumbnail with the measured 200px tooltip, clamped to the viewport.
  assert.equal(below.left, '8px');
  assert.equal(below.transform, undefined);

  // Viewport bottom just below the thumbnail: flip above.
  const low = tooltipState({ config, file, window: { innerWidth: 800, innerHeight: 700 } });
  low.containerRef.value = { getBoundingClientRect: () => lowRect };
  low.scheduleHoverInfo();
  low.tick();
  await low.settled();
  const above = low.hoverInfoStyle.value;
  assert.equal(above.top, `${lowRect.top - 80 - 6}px`);
  assert.equal(above.transform, undefined);

  // The fade/zoom class only starts on the visible frame, not while measuring.
  assert.equal(high.hoverInfoEntering.value, true);
});

test('tooltip fades in with a quick settle-zoom animation', async () => {
  const config = { settings: { grid: { hoverInfoTooltip: true } } };
  const file = { name: 'IMG_0001.JPG', file_path: '/photos/IMG_0001.JPG' };
  const rect = { left: 10, width: 100, top: 120, bottom: 220 };
  const state = tooltipState({ config, file, window: { innerWidth: 800, innerHeight: 420 } });
  state.containerRef.value = { getBoundingClientRect: () => rect };
  state.scheduleHoverInfo();
  state.tick();
  // Hidden measuring frame: visible element, no animation yet.
  assert.equal(state.showHoverInfo.value, true);
  assert.equal(state.hoverInfoEntering.value, false);
  assert.equal(state.hoverInfoStyle.value.visibility, 'hidden');
  await state.settled();
  assert.equal(state.hoverInfoEntering.value, true);
  assert.equal(state.hoverInfoStyle.value.visibility, 'visible');

  // No persistent inline transform: the animation class is the only source of
  // transform, and it ends at scale(1).
  assert.equal(state.hoverInfoStyle.value.transform, undefined);
  // The tuning knobs live as CSS variables next to the animation.
  assert.match(thumbnailSource, /--hover-info-duration: 200ms/);
  assert.match(thumbnailSource, /--hover-info-start-scale: 0\.5/);
  assert.match(thumbnailSource, /animation: hover-info-in var\(--hover-info-duration\) var\(--hover-info-easing\)/);
  assert.match(thumbnailSource, /@keyframes hover-info-in/);
});

test('tooltip fields show name, parent path, size and modified date', () => {
  const config = { settings: { grid: { hoverInfoTooltip: true } } };
  const state = tooltipState({
    config,
    file: { name: 'IMG_0001.JPG', file_path: '/photos/trip/IMG_0001.JPG', size: 2 * 1024 * 1024, modified_at: 1700000000 },
    window: { innerWidth: 800, innerHeight: 420 },
  });
  assert.equal(state.hoverInfoName.value, 'IMG_0001.JPG');
  assert.equal(state.hoverInfoPath.value, '/photos/trip');
  assert.equal(state.hoverInfoSize.value, '2.00 MB');
  assert.equal(state.hoverInfoDate.value, 'ts:1700000000');

  // Windows paths and files without a parent directory.
  const windows = tooltipState({ config, file: { name: 'a.jpg', file_path: 'C:\\photos\\a.jpg', size: 0, modified_at: 0 }, window: { innerWidth: 800, innerHeight: 420 } });
  assert.equal(windows.hoverInfoPath.value, 'C:\\photos');
  const noParent = tooltipState({ config, file: { name: 'a.jpg', file_path: 'a.jpg', size: 0, modified_at: 0 }, window: { innerWidth: 800, innerHeight: 420 } });
  assert.equal(noParent.hoverInfoPath.value, '');
});

test('the scroll listener is installed only while the tooltip is scheduled', () => {
  const config = { settings: { grid: { hoverInfoTooltip: true } } };
  const file = { name: 'a.jpg', file_path: '/photos/a.jpg' };
  const window = { innerWidth: 800, innerHeight: 420, listeners: new Set() };
  window.addEventListener = (type, fn, capture) => { window.listeners.add(`${type}:${capture}:${fn.name}`); };
  window.removeEventListener = (type, fn, capture) => { window.listeners.delete(`${type}:${capture}:${fn.name}`); };
  const state = tooltipState({ config, file, window });
  state.containerRef.value = { getBoundingClientRect: () => ({ left: 10, top: 20, bottom: 120, width: 100 }) };
  assert.equal(window.listeners.size, 0);
  state.scheduleHoverInfo();
  assert.equal(window.listeners.size, 2); // scroll + resize
  state.cancelHoverInfo();
  assert.equal(window.listeners.size, 0);
});

test('template renders the tooltip below the thumbnail and wires the pointer handlers', () => {
  assert.match(thumbnailSource, /@pointerenter="onThumbnailPointerEnter"/);
  assert.match(thumbnailSource, /@pointerleave="onThumbnailPointerLeave"/);
  assert.match(thumbnailSource, /v-if="showHoverInfo"/);
  assert.match(thumbnailSource, /ref="tooltipRef"/);
  const tooltip = thumbnailSource.slice(thumbnailSource.indexOf('<!-- hover info tooltip'));
  assert.match(tooltip, /hoverInfoName/);
  assert.match(tooltip, /hoverInfoPath/);
  assert.match(tooltip, /hoverInfoSize/);
  assert.match(tooltip, /hoverInfoDate/);
  // Each field gets its own line; the old joined "size · date" line is gone.
  assert.doesNotMatch(tooltip, /·/);
});

test('Content.vue toggles the setting on the H shortcut and Settings.vue exposes the toggle', () => {
  assert.match(contentSource, /if \(!event\.repeat && matchesShortcut\('view\.hoverInfoTooltip', event, shortcutPlatform\)\) \{[\s\S]*?config\.settings\.grid\.hoverInfoTooltip = enabled;[\s\S]*?tauriEmit\('settings-gridHoverInfoTooltip-changed', enabled\);/);
  assert.match(settingsSource, /<input type="checkbox" class="toggle toggle-primary toggle-sm" v-model="config\.settings\.grid\.hoverInfoTooltip" \/>/);
});

test('Settings and main window keep the hover info toggle in sync', () => {
  assert.match(settingsSource, /watch\(\(\) => config\.settings\.grid\.hoverInfoTooltip, \(newValue\) => \{[\s\S]*?settings-gridHoverInfoTooltip-changed/);
  assert.match(settingsSource, /listen\('settings-gridHoverInfoTooltip-changed'/);
  assert.match(mainSource, /listen\('settings-gridHoverInfoTooltip-changed'/);
  assert.match(mainSource, /config\.setGridHoverInfoTooltip\(event\.payload\)/);
});
