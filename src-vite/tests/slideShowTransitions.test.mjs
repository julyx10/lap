import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile, readdir } from 'node:fs/promises';
import ts from 'typescript';

const read = path => readFile(new URL(path, import.meta.url), 'utf8');

function slice(source, start, end) {
  const from = source.indexOf(start);
  const to = source.indexOf(end, from);
  assert.ok(from >= 0 && to > from, start);
  return source.slice(from, to);
}

async function createWheelHandler() {
  const source = await read('../src/components/Image.vue');
  const code = [
    slice(source, 'let swipeNavLock', '\n\nconst isWheelZooming'),
    slice(source, 'const NAV_DIRECTION_TIMEOUT_MS', 'const isSliding ='),
    slice(source, 'function resetSwipeState()', '// mouse wheel zoom'),
    slice(source, 'function handleImageWheel(', '// wheel zoom - Industry standard'),
  ].join('\n');
  const state = { now: 0, emitted: [], zooms: 0, timers: new Map(), nextTimer: 1 };
  const ref = value => ({ value });
  const env = {
    performance: { now: () => state.now },
    setTimeout: (fn, ms) => { const id = state.nextTimer++; state.timers.set(id, { fn, at: state.now + ms }); return id; },
    clearTimeout: id => state.timers.delete(id),
    updatePosition() {}, applyZoomFromWheel() {}, wheelZoom() { state.zooms++; },
    emit: (_, payload) => state.emitted.push(payload.message),
    gestureType: ref('none'), navDirection: ref(''), noTransition: ref(false), isWheelZooming: ref(false),
    config: { settings: { mouseWheelMode: 1 } },
    GESTURE_LOCK_THRESHOLD: 10, HORIZONTAL_NAV_THRESHOLD: 100,
  };
  const names = Object.keys(env);
  const js = ts.transpile(`let horizontalDeltaAccumulator = 0, verticalDeltaAccumulator = 0, gestureResetTimeout = null,
    wheelZoomTimeout = null, isTouchpadDevice = false;\n${code}\nreturn { handleImageWheel, beginNavTransition, handleTransitionStart, handleTransitionEnd };`, { target: ts.ScriptTarget.ES2022 });
  const navigation = new Function(...names, js)(...names.map(name => env[name]));
  const advance = ms => {
    state.now += ms;
    for (const [id, timer] of [...state.timers].sort((a, b) => a[1].at - b[1].at)) {
      if (timer.at <= state.now && state.timers.delete(id)) timer.fn();
    }
  };
  const swipe = deltas => {
    for (const deltaX of deltas) {
      navigation.handleImageWheel({ deltaX, deltaY: 0, deltaMode: 0, ctrlKey: false, preventDefault() {}, stopPropagation() {} });
      advance(16);
    }
  };
  return { state, swipe, advance, env, ...navigation };
}

const flick = [8, 25, 50, 80, 90, 70];
const momentum = [60, 45, 34, 26, 20, 15, 11, 8, 6, 4, 3, 2, 2, 1, 1, 1];

test('one trackpad swipe, including its momentum, moves exactly one photo', async () => {
  const { state, swipe, advance } = await createWheelHandler();
  swipe([...flick, ...momentum]);
  assert.deepEqual(state.emitted, ['next']);
  assert.equal(state.zooms, 0);
  advance(200); // gesture ends
  swipe([...flick, ...momentum]);
  assert.deepEqual(state.emitted, ['next', 'next']);
});

test('a new flick after the momentum dies down moves one more photo', async () => {
  const { state, swipe } = await createWheelHandler();
  swipe([...flick, ...momentum, ...flick, ...momentum]); // continuous event stream
  assert.deepEqual(state.emitted, ['next', 'next']);
  swipe(flick.map(delta => -delta)); // reversal
  assert.deepEqual(state.emitted, ['next', 'next', 'prev']);
});

test('the slide direction outlives the 150 ms wheel gesture reset', async () => {
  const { env, swipe, advance } = await createWheelHandler();
  swipe(flick);
  assert.equal(env.navDirection.value, 'next');
  advance(200);
  assert.equal(env.navDirection.value, 'next');
});

test('a previous slide finishing cannot clear the next navigation or its timeout', async () => {
  const { beginNavTransition, handleTransitionStart, handleTransitionEnd, advance, env } = await createWheelHandler();
  const first = { style: { display: '' } };
  const second = { style: { display: '' } };
  const hidden = { style: { display: 'none' } };
  beginNavTransition('next');
  handleTransitionStart(first);
  advance(1000);
  beginNavTransition('next');
  handleTransitionStart(hidden);
  handleTransitionEnd(hidden);
  handleTransitionEnd(first);
  advance(600);
  assert.equal(env.navDirection.value, 'next');
  handleTransitionStart(second);
  advance(1000);
  assert.equal(env.navDirection.value, 'next');
  handleTransitionEnd(second);
  assert.equal(env.navDirection.value, '');
});

test('slide show honors selected transition durations within the playback interval', async () => {
  const source = await read('../src/components/Image.vue');
  const code = slice(source, 'const slideShowDurationMs =', 'const slideShowStyle =');
  const props = { slideShowTransitionDuration: 2000, slideShowIntervalMs: 3000, slideShowTransitionMode: 0 };
  const duration = new Function('props', 'computed', code + ';return slideShowDurationMs;')(props, getter => ({ get value() { return getter(); } }));
  assert.equal(duration.value, 2000);
  props.slideShowTransitionDuration = 1500;
  assert.equal(duration.value, 1500);
  props.slideShowIntervalMs = 1000;
  assert.equal(duration.value, 800);
});

test('every locale names all slide show transitions and the speed setting', async () => {
  const dir = new URL('../src/locales/', import.meta.url);
  for (const name of (await readdir(dir)).filter(file => file.endsWith('.json'))) {
    const imageView = JSON.parse(await readFile(new URL(name, dir), 'utf8')).settings.image_view;
    // Indexes are persisted: 0 Slide, 1 Fade, 2 None, 3 Zoom, 4 Ken Burns.
    assert.equal(imageView.slide_show_transition_options.length, 5, name);
    assert.ok(imageView.slide_show_transition_options.every(label => typeof label === 'string' && label), name);
    assert.ok(imageView.slide_show_transition_speed, name);
    assert.equal(imageView.slide_show_transition_speed_options.length, 3, name);
    assert.ok(imageView.slide_show_transition_speed_options.every(label => typeof label === 'string' && label), name);
  }
});

test('Ken Burns animates a wrapper layer, never the zoomable image itself', async () => {
  const source = await read('../src/components/Image.vue');
  const wrapper = source.indexOf(":class=\"{ 'ken-burns': isKenBurns }\"");
  const image = source.indexOf('ref="activeImageEl"');
  assert.ok(wrapper > 0 && wrapper < image);
  assert.match(source, /@media \(prefers-reduced-motion: reduce\)[\s\S]*\.ken-burns[\s\S]*animation: none/);
});
