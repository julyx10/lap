import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';

const read = (path) => readFile(new URL(path, import.meta.url), 'utf8');
const thumbnail = await read('../src/components/Thumbnail.vue');
const infoTooltip = await read('../src/components/InfoTooltip.vue');
const store = await read('../src/stores/configStore.js');
const settings = await read('../src/views/Settings.vue');
const content = await read('../src/components/Content.vue');
const shortcuts = await read('../src/common/shortcuts.ts');
const main = await read('../src/main.js');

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

test('hover info remains opt-in', () => {
  const grid = extractObject(store, 'grid: {');
  const settingsObject = new Function(`return (${grid.replace(/^grid: /, '')});`)();
  assert.equal(settingsObject.hoverInfoTooltip, false);
});

test('the H shortcut and its content handler are removed', () => {
  assert.doesNotMatch(shortcuts, /view\.hoverInfoTooltip/);
  assert.doesNotMatch(content, /hoverInfoTooltip/);
});

test('Thumbnail uses InfoTooltip with a delayed custom trigger', () => {
  assert.match(thumbnail, /import InfoTooltip from '@\/components\/InfoTooltip\.vue'/);
  assert.match(thumbnail, /<InfoTooltip/);
  assert.match(thumbnail, /:disabled="!config\.settings\.grid\.hoverInfoTooltip"/);
  assert.match(thumbnail, /:hover-delay="500"/);
  assert.match(thumbnail, /:anchor="rootRef"/);
  assert.match(thumbnail, /<template #trigger="\{ enter, leave \}">/);
  assert.match(thumbnail, /<template #content>/);
  assert.match(thumbnail, /hoverInfoName/);
  assert.match(thumbnail, /hoverInfoPathItems/);
  assert.match(thumbnail, /buildFolderBreadcrumbs/);
  assert.match(thumbnail, /shortenFilename\(String\(props\.file\?\.name \|\| ''\), 32\)/);
  assert.match(thumbnail, /hoverInfoMeta/);
  assert.match(thumbnail, /hoverInfoType/);
  assert.match(thumbnail, /getThumbnailFormatLabel/);
  assert.match(thumbnail, /formatTakenDate/);
  assert.match(thumbnail, /file_info\.taken_at/);
  assert.match(thumbnail, /hoverInfoCamera/);
  assert.match(thumbnail, /hoverInfoExposure/);
  assert.match(thumbnail, /formatCaptureSettings/);
  assert.match(thumbnail, /hoverInfoLocation/);
  assert.match(thumbnail, /formatGeoLocation/);
  // The bespoke tooltip positioning/lifecycle implementation is gone.
  assert.doesNotMatch(thumbnail, /showHoverInfo|hoverInfoScrollListening|hover-info-in|onThumbnailPointerEnter/);
});

test('InfoTooltip exposes a generic trigger/content API and anchor', () => {
  assert.match(infoTooltip, /<slot\s+v-if="\$slots\.trigger"\s+name="trigger"/);
  assert.match(infoTooltip, /<slot name="content">/);
  assert.match(infoTooltip, /anchor\?: HTMLElement \| null/);
  assert.match(infoTooltip, /hoverDelay\?: number/);
  assert.match(infoTooltip, /disabled\?: boolean/);
  assert.match(infoTooltip, /role="tooltip"/);
  assert.match(infoTooltip, /w-max max-w-\[min\(420px,calc\(100vw-16px\)\)\]/);
  assert.match(infoTooltip, /<Transition name="info-tooltip-fade">/);
  assert.match(infoTooltip, /info-tooltip-fade-enter-active/);
});

test('settings and main window keep the tooltip setting in sync', () => {
  assert.match(settings, /watch\(\(\) => config\.settings\.grid\.hoverInfoTooltip, \(newValue\) => \{[\s\S]*?settings-gridHoverInfoTooltip-changed/);
  assert.match(settings, /listen\('settings-gridHoverInfoTooltip-changed'/);
  assert.match(main, /listen\('settings-gridHoverInfoTooltip-changed'/);
  assert.match(main, /config\.setGridHoverInfoTooltip\(event\.payload\)/);
});
