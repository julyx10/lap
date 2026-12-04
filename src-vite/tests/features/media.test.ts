import { effectScope, type EffectScope } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import * as thumbnailUtils from '@/shared/lib/utils';
import { useContentThumbnails } from '@/features/content/useContentThumbnails';
import assert from 'node:assert/strict';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { appendRawDisplayParams, getRawDisplayOptions, rawDisplayKey } from '@/features/media/lib/rawDisplay';
import {
  navigatorBox,
  navigatorLayout,
  navigatorPoint,
  type NavigatorViewport,
} from '@/features/media/lib/imageNavigator';
import { computeSharpnessGrid } from '@/features/media/lib/sharpnessGrid';
import { createThumbnailScheduler } from '@/features/media/lib/thumbnailScheduler';
import { useConfigStore } from '@/stores/configStore';

describe('raw display options', () => {
  beforeEach(() => setActivePinia(createPinia()));

  it('maps persisted settings to request options', () => {
    const config = useConfigStore();
    config.settings.rawPreviewSource = 'embedded';
    config.settings.groupRawJpegPairs = false;
    expect(getRawDisplayOptions()).toEqual({ mode: 'embedded', autoBright: false, preferPair: false });
    expect(rawDisplayKey()).toBe('embedded:false:false');
    config.settings.rawPreviewSource = 'brightened';
    config.settings.groupRawJpegPairs = true;
    config.settings.rawPairDisplaySource = 'jpeg';
    expect(getRawDisplayOptions()).toEqual({ mode: 'rendered', autoBright: true, preferPair: true });
  });

  it('writes query parameters', () => {
    const params = new URLSearchParams();
    appendRawDisplayParams(params, { mode: 'rendered', autoBright: true, preferPair: false });
    expect(params.get('rawPreviewMode')).toBe('rendered');
    expect(params.get('rawAutoBright')).toBe('true');
    expect(params.get('rawPairDisplay')).toBe('raw');
  });
});

const viewport: NavigatorViewport = {
  scale: 1,
  normX: 0.5,
  normY: 0.5,
  sourceWidth: 400,
  sourceHeight: 200,
  viewportWidth: 100,
  viewportHeight: 100,
  rotate: 0,
  pannable: true,
};

describe('image navigator geometry', () => {
  it('fits landscape and rotated sources inside the navigator', () => {
    const layout = navigatorLayout(viewport, { width: 200, height: 200 });
    expect(layout.width).toBeCloseTo(200);
    expect(layout.height).toBeCloseTo(100);
    expect(layout.left).toBeCloseTo(0);
    expect(layout.top).toBeCloseTo(50);
    const rotated = navigatorLayout({ ...viewport, rotate: 90 }, { width: 200, height: 200 });
    expect(rotated.width).toBeCloseTo(100);
    expect(rotated.height).toBeCloseTo(200);
  });

  it('maps center and box positions', () => {
    const layout = navigatorLayout(viewport, { width: 200, height: 200 });
    expect(navigatorPoint(viewport, layout, 100, 100)).toEqual({ normX: 0.5, normY: 0.5 });
    const box = navigatorBox(viewport, layout);
    expect(box.width).toBeCloseTo(50);
    expect(box.height).toBeCloseTo(50);
    expect(box.left).toBeCloseTo(75);
    expect(box.top).toBeCloseTo(25);
  });
});

describe('sharpness grid', () => {
  it('returns cells and a score for a gradient image', () => {
    const width = 32;
    const height = 32;
    const data = new Uint8ClampedArray(width * height * 4);
    for (let y = 0; y < height; y++) {
      for (let x = 0; x < width; x++) {
        const value = x < 16 ? 0 : 255;
        const i = (y * width + x) * 4;
        data[i] = data[i + 1] = data[i + 2] = value;
        data[i + 3] = 255;
      }
    }
    const grid = computeSharpnessGrid(data, width, height);
    expect(grid.columns).toBeGreaterThan(0);
    expect(grid.rows).toBeGreaterThan(0);
    expect(Array.isArray(grid.cells)).toBe(true);
    expect(grid.cells.some((cell) => cell.intensity > 0)).toBe(true);
  });
});

describe('thumbnail scheduler', () => {
  it('deduplicates requests, batches and prioritizes', async () => {
    const batches: any[][] = [];
    const scheduler = createThumbnailScheduler({
      loadBatch: vi.fn(async (payloads: any[]) => {
        batches.push(payloads);
        return payloads.map((payload) => `thumb:${payload.id}`);
      }),
      priority: (payload: any) => payload.priority,
      concurrency: 2,
      batchSize: 2,
    });
    const a = scheduler.request('a', 'g', { id: 'a', priority: 2 });
    const b = scheduler.request('b', 'g', { id: 'b', priority: 1 });
    const again = scheduler.request('a', 'g', { id: 'a', priority: 0 });
    await expect(Promise.all([a, b, again])).resolves.toEqual(['thumb:a', 'thumb:b', 'thumb:a']);
    expect(batches[0].map((payload) => payload.id)).toEqual(['a', 'b']);
    scheduler.dispose();
  });

  it('ignores payloads rejected by priority', async () => {
    const loadBatch = vi.fn();
    const scheduler = createThumbnailScheduler({ loadBatch, priority: () => null, concurrency: 1, batchSize: 1 });
    await expect(scheduler.request('a', 'g', { id: 'a' })).resolves.toBeUndefined();
    expect(loadBatch).not.toHaveBeenCalled();
  });
});

describe('thumbnail scheduling regressions', () => {
  const tick = () => new Promise<void>((resolve) => setImmediate(resolve));
  function backend() {
    type Payload = { id: number; context?: string; viewportBound?: boolean };
    const calls: { payloads: Payload[]; finish: (result?: number[]) => void; fail: () => void }[] = [];
    let active = 0;
    let maxActive = 0;
    const load = (payloads: Payload[]) =>
      new Promise<number[]>((resolve, reject) => {
        active++;
        maxActive = Math.max(maxActive, active);
        calls.push({
          payloads,
          finish(result = payloads.map((p) => p.id)) {
            active--;
            resolve(result);
          },
          fail() {
            active--;
            reject(new Error('read failed'));
          },
        });
      });
    return {
      calls,
      load,
      get maxActive() {
        return maxActive;
      },
    };
  }

  it('overlapping requests share batches and one global concurrency cap', async () => {
    const io = backend();
    const scheduler = createThumbnailScheduler({ loadBatch: io.load, priority: () => 0 });
    const first = Array.from({ length: 40 }, (_, id) => scheduler.request(String(id), 'size-512', { id }));
    const duplicate = scheduler.request('0', 'size-512', { id: 0 });
    assert.equal(duplicate, first[0]);
    await tick();
    assert.equal(io.calls.length, 4);
    assert.ok(io.calls.every((call) => call.payloads.length <= 4));
    for (let index = 0; index < 10; index++) {
      io.calls[index].finish();
      await tick();
    }
    assert.equal(io.maxActive, 4);
    assert.equal(io.calls.flatMap((call) => call.payloads).length, 40);
    assert.deepEqual(
      await Promise.all(first),
      Array.from({ length: 40 }, (_, id) => id),
    );
  });

  it('a new viewport discards queued old work and promotes visible items over prefetch', async () => {
    const io = backend();
    const retained = new Set([0, 1, 2, 3]);
    let visible = 0;
    const scheduler = createThumbnailScheduler({
      loadBatch: io.load,
      concurrency: 1,
      batchSize: 1,
      priority: (p) => (retained.has(p.id) ? (p.id === visible ? 0 : 1) : null),
    });
    const running = scheduler.request('0', 'same', { id: 0 });
    await tick();
    const old = scheduler.request('1', 'same', { id: 1 });
    const prefetch = scheduler.request('2', 'same', { id: 2 });
    const next = scheduler.request('3', 'same', { id: 3 });
    retained.delete(1);
    visible = 3;
    scheduler.refresh();
    assert.equal(await old, undefined);
    io.calls[0].finish();
    await tick();
    assert.equal(io.calls[1].payloads[0].id, 3);
    io.calls[1].finish();
    await tick();
    assert.equal(io.calls[2].payloads[0].id, 2);
    io.calls[2].finish();
    await Promise.all([running, prefetch, next]);
  });

  it('context invalidation between slot reservation and dispatch skips IPC and releases the slot', async () => {
    const io = backend();
    let context = 'old';
    const scheduler = createThumbnailScheduler({
      loadBatch: io.load,
      concurrency: 1,
      priority: (payload) => (payload.context === context ? 0 : null),
    });
    const old = scheduler.request('old:1', 'old', { id: 1, context: 'old' });
    queueMicrotask(() => {
      context = 'new';
      scheduler.refresh();
    });
    assert.equal(await old, undefined);
    await tick();
    assert.equal(io.calls.length, 0);
    const next = scheduler.request('new:1', 'new', { id: 1, context: 'new' });
    await tick();
    io.calls[0].finish();
    assert.equal(await next, 1);
  });

  it('synchronous dispatch failure rejects callers and permits retry', async () => {
    let fail = true;
    const scheduler = createThumbnailScheduler({
      priority: () => 0,
      concurrency: 1,
      loadBatch: (payloads) => {
        if (fail) throw new Error('dispatch failed');
        return payloads.map((p) => p.id);
      },
    });
    await assert.rejects(scheduler.request('1', 'same', { id: 1 }), /dispatch failed/);
    fail = false;
    assert.equal(await scheduler.request('1', 'same', { id: 1 }), 1);
  });

  it('disposing drops queued work while allowing running requests to finish', async () => {
    const io = backend();
    const scheduler = createThumbnailScheduler({ loadBatch: io.load, priority: () => 0, concurrency: 1, batchSize: 1 });
    const running = scheduler.request('0', 'same', { id: 0 });
    const queued = scheduler.request('1', 'same', { id: 1 });
    await tick();
    scheduler.dispose();
    assert.equal(await queued, undefined);
    assert.equal(await scheduler.request('2', 'same', { id: 2 }), undefined);
    io.calls[0].finish();
    assert.equal(await running, 0);
    await tick();
    assert.equal(io.calls.length, 1);
  });
});

describe('content thumbnail adapter', () => {
  let scope: EffectScope;
  afterEach(() => scope.stop());
  const tick = () => new Promise<void>((resolve) => setImmediate(resolve));
  function fixture(grouped = false) {
    setActivePinia(createPinia());
    scope = effectScope();
    const files = Array.from({ length: 100 }, (_, index) => ({
      id: index + 1,
      modified_at: 1,
      file_type: 1,
      thumbnail: '',
      rawThumbnailStale: false,
    }));
    const state = {
      library: 'one',
      size: 512,
      range: { start: 0, end: 1 },
      rows: grouped ? files.flatMap((file) => [{ type: 'group' }, { type: 'item', file }]) : files,
    };
    const batches: { files: { fileId: number }[]; forceRegenerate: boolean; finish: () => void; fail: () => void }[] =
      [];
    vi.mocked(invoke).mockImplementation(
      (_command, args: any) =>
        new Promise((resolve, reject) => {
          batches.push({
            ...args,
            finish: () => resolve(args.files.map(({ fileId }: { fileId: number }) => ({ id: fileId, error_code: 0 }))),
            fail: () => reject(new Error('IPC failed')),
          });
        }),
    );
    vi.spyOn(thumbnailUtils, 'getCachedThumbnailDataUrl').mockReturnValue(null);
    vi.spyOn(thumbnailUtils, 'getThumbnailDataUrl').mockImplementation((thumb: any) => `thumb:${thumb.id}`);
    const api = scope.run(() =>
      useContentThumbnails({
        rows: () => state.rows,
        range: () => state.range,
        visibleCount: () => 2,
        thumbnailSize: () => state.size,
        libraryId: () => state.library,
      }),
    )!;
    return { ...api, files, state, batches };
  }

  it.each([false, true])(
    'loads visible files in flat/grouped rows and skips already checked files (%s)',
    async (grouped) => {
      const f = fixture(grouped);
      const pending = f.getFileListThumb([f.files[0]]);
      await tick();
      expect(f.batches[0].files).toEqual([{ fileId: 1 }]);
      f.batches[0].finish();
      await pending;
      expect(f.files[0].thumbnail).toBe('thumb:1');
      await f.getFileListThumb([f.files[0]]);
      expect(f.batches).toHaveLength(1);
    },
  );

  it('drops queued old viewport work and gives newly visible files priority', async () => {
    const f = fixture();
    const old = f.getFileListThumb(f.files);
    await tick();
    expect(f.batches).toHaveLength(4);
    f.state.range = { start: 98, end: 99 };
    f.refreshThumbnailViewport();
    const fresh = f.getFileListThumb([f.files[98], f.files[99]]);
    f.batches.slice(0, 4).forEach((batch) => batch.finish());
    await tick();
    expect(f.batches[4].files.map((file) => file.fileId)).toEqual([99, 100]);
    // Drain retained prefetch batches as well as explicit visible demand.
    for (let cursor = 4; cursor < f.batches.length; cursor++) {
      f.batches[cursor].finish();
      await tick();
    }
    await Promise.all([old, fresh]);
  });

  it('does not apply in-flight results after library invalidation or disposal', async () => {
    const f = fixture();
    const old = f.getFileListThumb([f.files[0]]);
    await tick();
    f.state.library = 'two';
    f.invalidateThumbnailRequests();
    f.batches[0].finish();
    await old;
    expect(f.files[0].thumbnail).toBe('');
    const next = f.getFileListThumb([f.files[0]]);
    await tick();
    scope.stop();
    f.batches[1].finish();
    await next;
    expect(f.files[0].thumbnail).toBe('');
  });

  it('releases failed checks so the same file can retry', async () => {
    const f = fixture();
    vi.spyOn(console, 'log').mockImplementation(() => {});
    const first = f.getFileListThumb([f.files[0]]);
    await tick();
    f.batches[0].fail();
    await first;
    expect(f.hasCheckedThumbnail(1)).toBe(false);
    const retry = f.getFileListThumb([f.files[0]]);
    await tick();
    f.batches[1].finish();
    await retry;
    expect(f.files[0].thumbnail).toBe('thumb:1');
  });

  it('retains explicit offscreen demand and separates forced refreshes', async () => {
    const f = fixture();
    await f.getFileListThumb([f.files[99]]);
    expect(f.batches).toHaveLength(0);
    const normal = f.getFileListThumb([f.files[99]], { viewportBound: false });
    const refresh = f.getFileListThumb([f.files[99]], { viewportBound: false, bustCache: true });
    await tick();
    expect(f.batches).toHaveLength(2);
    f.batches.forEach((batch) => batch.finish());
    await Promise.all([normal, refresh]);
    expect(f.files[99].thumbnail).toBe('thumb:100');
  });

  it('applies RAW regeneration once per policy and library despite row replacement', async () => {
    const f = fixture();
    f.files[0].file_type = 3;
    f.invalidateRawThumbnailPolicy();
    for (const [library, expected] of [
      ['one', true],
      ['one', false],
      ['two', true],
    ] as const) {
      f.state.library = library;
      f.invalidateThumbnailRequests();
      f.files[0] = { ...f.files[0], thumbnail: '' };
      const pending = f.getFileListThumb([f.files[0]]);
      await tick();
      expect(f.batches.at(-1)?.forceRegenerate).toBe(expected);
      f.batches.at(-1)!.finish();
      await pending;
    }
  });
});
