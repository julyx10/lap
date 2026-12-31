import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import ts from 'typescript';
import { createThumbnailScheduler } from '../src/common/thumbnailScheduler.js';

const activitySource = fs.readFileSync(new URL('../src/common/activityCenter.ts', import.meta.url), 'utf8');
const transpiled = ts.transpile(
  activitySource.replace(/export /g, ''),
  { target: ts.ScriptTarget.ES2022 },
);
const {
  computeActivityPercent,
  formatActivityProgress,
  formatSingleActivitySummary,
  sortActivityTasks,
  summarizeActivityTasks,
  createDelayedWaveReporter,
} = new Function(
  transpiled + '; return { computeActivityPercent, formatActivityProgress, formatSingleActivitySummary, sortActivityTasks, summarizeActivityTasks, createDelayedWaveReporter };',
)();

test('computeActivityPercent handles count ratios, explicit percent, clamping, and indeterminate totals', () => {
  assert.equal(computeActivityPercent({ current: 500, total: 10000 }), 5);
  assert.equal(computeActivityPercent({ current: 40, total: 100 }), 40);
  assert.equal(computeActivityPercent({ current: 150, total: 100 }), 100);
  assert.equal(computeActivityPercent({ current: 0, total: 0 }), null);
  assert.equal(computeActivityPercent({ percent: 42.6 }), 43);
  assert.equal(computeActivityPercent({ percent: -5 }), 0);
  assert.equal(computeActivityPercent({ percent: 120 }), 100);
});

test('formatActivityProgress formats counts with percentages, count-only, and custom text', () => {
  assert.equal(formatActivityProgress({ current: 500, total: 10000 }), `${(500).toLocaleString()} / ${(10000).toLocaleString()} (5%)`);
  assert.equal(formatActivityProgress({ current: 40, total: 100 }), '40 / 100 (40%)');
  assert.equal(formatActivityProgress({ current: 12, total: 0 }), '12');
  assert.equal(formatActivityProgress({ percent: 67 }), '67%');
  assert.equal(formatActivityProgress({ progressText: '12 MB / 48 MB (25%)' }), '12 MB / 48 MB (25%)');
  assert.equal(formatActivityProgress({}), '');
});

test('summarizeActivityTasks shows single task status directly and collapses 2+ tasks to a process count', () => {
  const formatMulti = count => `${count} processes running`;

  const empty = summarizeActivityTasks([], formatMulti);
  assert.equal(empty.count, 0);
  assert.equal(empty.pillText, '');
  assert.equal(empty.hasRunning, false);

  const single = summarizeActivityTasks([
    { id: 'embedding', title: 'Updating search', current: 500, total: 10000, status: 'running', priority: 40 },
  ], formatMulti);
  assert.equal(single.count, 1);
  assert.equal(single.hasRunning, true);
  assert.equal(single.hasWarning, false);
  assert.equal(
    single.pillText,
    `Updating search · ${(500).toLocaleString()} / ${(10000).toLocaleString()} (5%)`,
  );

  const multi = summarizeActivityTasks([
    { id: 'embedding', title: 'Updating search', current: 500, total: 10000, status: 'running', priority: 40 },
    { id: 'thumbnails', title: 'Rendering thumbnails', current: 40, total: 100, status: 'running', priority: 30 },
    { id: 'xmp-writeback', title: 'XMP · 2 unsaved', status: 'warning', priority: 5 },
  ], formatMulti);
  assert.equal(multi.count, 3);
  assert.equal(multi.hasRunning, true);
  assert.equal(multi.hasWarning, true);
  assert.equal(multi.pillText, '3 processes running');
  assert.deepEqual(multi.tasks.map(task => task.id), ['xmp-writeback', 'thumbnails', 'embedding']);
});

test('sortActivityTasks orders warnings first, then running by priority, then paused and queued', () => {
  const sorted = sortActivityTasks([
    { id: 'q', title: 'Queued', status: 'queued', priority: 1 },
    { id: 'p', title: 'Paused', status: 'paused', priority: 1 },
    { id: 'r2', title: 'Run 2', status: 'running', priority: 40 },
    { id: 'r1', title: 'Run 1', status: 'running', priority: 10 },
    { id: 'w', title: 'Warn', status: 'warning', priority: 90 },
  ]);
  assert.deepEqual(sorted.map(task => task.id), ['w', 'r1', 'r2', 'p', 'q']);
});

test('formatSingleActivitySummary includes detail when present', () => {
  assert.equal(
    formatSingleActivitySummary({
      id: 'folder-scan:1',
      title: 'Scanning folder',
      detail: '2024',
      current: 25,
      total: 100,
      status: 'running',
    }),
    'Scanning folder · 2024 · 25 / 100 (25%)',
  );
});

test('createDelayedWaveReporter suppresses fast waves and reports sustained waves cleanly', () => {
  const emitted = [];
  const timers = new Map();
  let nextId = 1;
  const reporter = createDelayedWaveReporter({
    showDelayMs: 250,
    onChange: state => emitted.push(state),
    setTimer: (fn) => {
      const id = nextId++;
      timers.set(id, fn);
      return id;
    },
    clearTimer: (id) => {
      timers.delete(id);
    },
  });

  // Short wave finishes before timer fires -> zero emissions.
  reporter.update({ active: true, done: 0, total: 10 });
  reporter.update({ active: true, done: 10, total: 10 });
  reporter.update({ active: false, done: 0, total: 0 });
  assert.equal(timers.size, 0);
  assert.deepEqual(emitted, []);

  // Sustained wave crosses timer -> emits progress and clears on finish.
  reporter.update({ active: true, done: 2, total: 20 });
  assert.equal(timers.size, 1);
  const [fire] = timers.values();
  timers.clear();
  fire();
  assert.deepEqual(emitted, [{ active: true, done: 2, total: 20 }]);
  reporter.update({ active: true, done: 10, total: 20 });
  assert.deepEqual(emitted.at(-1), { active: true, done: 10, total: 20 });
  reporter.update({ active: false, done: 0, total: 0 });
  assert.deepEqual(emitted.at(-1), { active: false, done: 0, total: 0 });
});

test('thumbnailScheduler subscribeProgress tracks completed work and excludes evicted queued items', async () => {
  const tick = () => new Promise(resolve => setImmediate(resolve));
  const calls = [];
  const retained = new Set([1, 2, 3]);
  const events = [];
  const scheduler = createThumbnailScheduler({
    concurrency: 1,
    batchSize: 1,
    priority: payload => (retained.has(payload.id) ? 0 : null),
    loadBatch: payloads => new Promise(resolve => {
      calls.push({ payloads, finish: () => resolve(payloads.map(p => p.id)) });
    }),
  });
  const unsub = scheduler.subscribeProgress(state => events.push(state));

  const p1 = scheduler.request('1', 'g', { id: 1 });
  const p2 = scheduler.request('2', 'g', { id: 2 });
  const p3 = scheduler.request('3', 'g', { id: 3 });
  await tick();

  // Evict item 2 before it starts running: total shrinks from 3 to 2, done stays 0.
  retained.delete(2);
  scheduler.refresh();
  assert.equal(await p2, undefined);
  assert.deepEqual(events.at(-1), { active: true, done: 0, total: 2 });

  // Finish item 1 -> done becomes 1 of 2.
  calls[0].finish();
  await p1;
  assert.deepEqual(events.at(-1), { active: true, done: 1, total: 2 });

  await tick();
  // Finish item 3 -> wave ends and resets to inactive.
  calls[1].finish();
  await p3;
  assert.deepEqual(events.at(-1), { active: false, done: 0, total: 0 });
  unsub();
});
