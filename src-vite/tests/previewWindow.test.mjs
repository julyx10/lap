import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import ts from 'typescript';

const source = fs.readFileSync(new URL('../src/components/MediaViewer.vue', import.meta.url), 'utf8');
const component = ts.transpile(source.slice(source.indexOf('const previewFullScreen ='), source.indexOf('const desktopAppWindow =')), { target: ts.ScriptTarget.ES2022 });
const manager = ts.transpile(fs.readFileSync(new URL('../src/common/previewWindow.ts', import.meta.url), 'utf8').replace(/^import .*;$/gm, '').replace(/export /g, ''), { target: ts.ScriptTarget.ES2022 });

function setup({ isWin = false, maximized = false } = {}) {
  let nativeFull = false;
  let exitGate;
  let exitStarted;
  let focused = true;
  let restoredWidth = 1200;
  let failExit = false;
  const calls = [];
  const viewport = Object.assign(new EventTarget(), { innerWidth: 1200, innerHeight: 800 });
  viewport.addEventListener('preview-window-focus-restored', e => calls.push([e.type]));
  const listeners = new Set();
  const timers = new Map();
  let nextTimer = 0;
  const config = { mediaViewer: { isFullScreen: false } };
  const appWindow = {
    setShadow: async value => { calls.push(['shadow', value]); },
    innerSize: async () => ({ width: restoredWidth, height: 800 }),
    isFocused: async () => focused,
    isFullscreen: async () => nativeFull,
    isMaximized: async () => maximized,
    unmaximize: async () => { calls.push(['unmaximize']); maximized = false; },
    maximize: async () => { calls.push(['maximize']); maximized = true; },
    setFullscreen: async value => {
      if (!value && failExit) throw new Error('native exit failed');
      if (!value && exitGate) { exitStarted(); await exitGate; }
      nativeFull = value;
      calls.push(['fullscreen', value]);
    },
    onResized: async callback => { listeners.add(callback); return () => listeners.delete(callback); },
  };
  const getCurrentWindow = () => appWindow;
  const getCurrentWebview = () => ({ setFocus: async () => calls.push(['focus']) });
  const lifecycle = new Function('getCurrentWindow', 'getCurrentWebview', 'window', 'Event', 'setTimeout', 'clearTimeout', 'ref', manager + '; return { runPreviewWindowOperation, recoverPreviewWindowFocus, capturePreviewViewport, previewWindowLayoutSuspended, setWindowsFullscreen };')(
    getCurrentWindow, getCurrentWebview, viewport, Event,
    fn => { const id = ++nextTimer; timers.set(id, fn); return id; }, id => timers.delete(id), value => ({ value }),
  );
  const create = new Function('ref', 'computed', 'props', 'config', 'getCurrentWindow', 'runPreviewWindowOperation', 'recoverPreviewWindowFocus', 'emit', 'isWin', 'nextTick', 'window', 'capturePreviewViewport', 'previewWindowLayoutSuspended', 'setWindowsFullscreen', 'const mediaRef = { value: null }; const isLivePhotoLike = { value: false };' + component + '; return { toggleFullScreen, exitPreviewFullScreen, dispose() { previewDisposed = true; stopPreviewResizeListener(); return exitPreviewFullScreen(); }, get full() { return previewFullScreen.value; } };');
  return {
    calls, config, timers, listeners, viewport,
    setRestoredWidth: width => { restoredWidth = width; },
    failNextExit: () => { failExit = true; },
    get layoutSuspended() { return lifecycle.previewWindowLayoutSuspended.value; },
    make: () => create(v => ({ value: v }), f => ({ get value() { return f(); } }), { mode: 0, isFullScreen: false }, config, getCurrentWindow, lifecycle.runPreviewWindowOperation, lifecycle.recoverPreviewWindowFocus, () => {}, isWin, async () => { calls.push(['layout']); }, viewport, lifecycle.capturePreviewViewport, lifecycle.previewWindowLayoutSuspended, lifecycle.setWindowsFullscreen),
    get nativeFull() { return nativeFull; },
    unfocus: () => { focused = false; },
    resize: async () => { await Promise.all([...listeners].map(fn => fn())); await new Promise(resolve => setImmediate(resolve)); },
    blockExit() {
      const started = new Promise(resolve => { exitStarted = resolve; });
      let release;
      exitGate = new Promise(resolve => { release = resolve; });
      return { started, release };
    },
  };
}

test('layout resumes after the restored native viewport arrives or the wait expires', async () => {
  for (const restored of [true, false]) {
    const t = setup();
    const preview = t.make();
    await preview.toggleFullScreen();
    t.setRestoredWidth(1920);
    t.viewport.innerWidth = 1920;
    const exit = preview.dispose();
    await new Promise(resolve => setImmediate(resolve));
    assert.equal(t.nativeFull, false);
    assert.equal(t.layoutSuspended, true);
    t.viewport.innerWidth = 1600;
    t.viewport.dispatchEvent(new Event('resize'));
    assert.equal(t.layoutSuspended, true);
    if (restored) {
      t.setRestoredWidth(1280);
      t.viewport.innerWidth = 1280;
      t.viewport.dispatchEvent(new Event('resize'));
    } else {
      for (const timer of t.timers.values()) timer();
    }
    await exit;
    assert.equal(t.layoutSuspended, false);
  }
});

test('native exit failure releases the layout suspension', async ({ mock }) => {
  const log = mock.method(console, 'error', () => {});
  const t = setup();
  const preview = t.make();
  await preview.toggleFullScreen();
  t.failNextExit();
  await preview.dispose();
  assert.equal(t.nativeFull, true);
  assert.equal(t.layoutSuspended, false);
  assert.equal(log.mock.callCount(), 1);
});

test('normal Windows window commits fullscreen layout before resizing and keeps it through exit', async () => {
  const t = setup({ isWin: true });
  const preview = t.make();
  await preview.toggleFullScreen();
  assert.deepEqual(t.calls.slice(0, 3), [['layout'], ['shadow', false], ['fullscreen', true]]);
  const gate = t.blockExit();
  const exiting = preview.exitPreviewFullScreen();
  await gate.started;
  assert.equal(preview.full, true);
  gate.release();
  await exiting;
  assert.equal(preview.full, false);
});

test('maximized Windows preview delegates entry and restoration to native fullscreen', async () => {
  for (const exit of ['exitPreviewFullScreen', 'dispose']) {
    const t = setup({ isWin: true, maximized: true });
    const preview = t.make();
    await preview.toggleFullScreen();
    await preview[exit]();
    assert.deepEqual(t.calls.filter(([name]) => ['shadow', 'fullscreen', 'maximize', 'unmaximize'].includes(name)), [
      ['shadow', false],
      ['fullscreen', true],
      ['fullscreen', false],
      ['shadow', true],
    ]);
    assert.ok(t.calls.some(([name]) => name === 'focus'));
  }
});

test('old preview cleanup finishes before a reopened preview captures native state', async () => {
  const t = setup();
  const first = t.make(); await first.toggleFullScreen();
  const gate = t.blockExit();
  const closing = first.dispose(); await gate.started;
  assert.equal(t.layoutSuspended, true);
  const second = t.make(); const opening = second.toggleFullScreen();
  await Promise.resolve(); assert.equal(second.full, false);
  gate.release(); await closing; await opening;
  assert.equal(second.full, true); assert.equal(t.nativeFull, true);
  assert.equal(t.config.mediaViewer.isFullScreen, true);
  assert.equal(t.timers.size, 0, 'new session cancels old focus recovery');
  const focusCount = t.calls.filter(c => c[0] === 'focus').length;
  await t.resize(); assert.equal(t.calls.filter(c => c[0] === 'focus').length, focusCount);
});

test('closing fullscreen restores keyboard focus after component disposal and final resize', async () => {
  const t = setup(); const preview = t.make(); await preview.toggleFullScreen();
  await preview.dispose();
  assert.equal(t.nativeFull, false);
  assert.equal(t.layoutSuspended, false);
  assert.equal(t.config.mediaViewer.isFullScreen, true);
  assert.ok(t.calls.some(c => c[0] === 'preview-window-focus-restored'));
  const count = t.calls.filter(c => c[0] === 'focus').length;
  await t.resize(); assert.equal(t.calls.filter(c => c[0] === 'focus').length, count + 1);
  t.unfocus(); await t.resize(); assert.equal(t.calls.filter(c => c[0] === 'focus').length, count + 1);
  for (const fn of [...t.timers.values()]) fn();
  assert.equal(t.timers.size, 0); assert.equal(t.listeners.size, 0);
});

test('button exit remembers non-fullscreen and still restores keyboard focus', async () => {
  const t = setup(); const preview = t.make(); await preview.toggleFullScreen();
  await preview.exitPreviewFullScreen();
  assert.equal(preview.full, false); assert.equal(t.nativeFull, false);
  assert.equal(t.config.mediaViewer.isFullScreen, false);
  assert.ok(t.calls.some(c => c[0] === 'preview-window-focus-restored'));
});

test('a preview disposed while queued never enters fullscreen', async () => {
  const t = setup(); const preview = t.make();
  const opening = preview.toggleFullScreen(); const closing = preview.dispose();
  await opening; await closing;
  assert.equal(preview.full, false); assert.equal(t.nativeFull, false);
  assert.equal(t.calls.length, 0);
});


test('closing immediately after button exit preserves final-resize focus recovery', async () => {
  const t = setup(); const preview = t.make(); await preview.toggleFullScreen();
  await preview.exitPreviewFullScreen();
  assert.equal(t.timers.size, 1);
  await preview.dispose();
  assert.equal(t.timers.size, 1, 'no-op exit keeps the preceding recovery alive');
  assert.equal(t.listeners.size, 1);
  const count = t.calls.filter(c => c[0] === 'focus').length;
  await t.resize();
  assert.equal(t.calls.filter(c => c[0] === 'focus').length, count + 1);
  assert.equal(t.config.mediaViewer.isFullScreen, false);
  for (const fn of [...t.timers.values()]) fn();
  assert.equal(t.listeners.size, 0);
});

test('a disposed queued entry also preserves preceding focus recovery', async () => {
  const t = setup(); const first = t.make(); await first.toggleFullScreen();
  await first.dispose();
  const second = t.make();
  const opening = second.toggleFullScreen(); const closing = second.dispose();
  await opening; await closing;
  assert.equal(t.nativeFull, false);
  assert.equal(t.timers.size, 1);
  const count = t.calls.filter(c => c[0] === 'focus').length;
  await t.resize();
  assert.equal(t.calls.filter(c => c[0] === 'focus').length, count + 1);
});

test('preview navigation reports boundaries without emitting a navigation event', () => {
  const start = source.indexOf('const triggerPrev = () => {');
  const code = ts.transpile(source.slice(start, source.indexOf('const handleToggleSlideShow', start)), { target: ts.ScriptTarget.ES2022 });
  for (const direction of ['prev', 'next']) {
    for (const available of [false, true]) {
      const events = [], messages = [];
      const props = { hasPrevious: available, hasNext: available };
      const localeMsg = {value:{tooltip:{image_viewer:{first_image:'first',last_image:'last'}}}};
      const controls = new Function('props', 'localeMsg', 'emit', 'showMessage', `${code}; return {prev:triggerPrev,next:triggerNext};`)(props, localeMsg, value=>events.push(value), value=>messages.push(value));
      controls[direction]();
      assert.deepEqual(events, available ? [direction] : []);
      assert.deepEqual(messages, available ? [] : [direction === 'prev' ? 'first' : 'last']);
    }
  }
});
