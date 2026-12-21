// Run with: node --test tests/montageLayout.test.ts
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { computeMontageLayout, shuffled, type MontageMode, type MontageItem } from '../src/common/montageLayout.ts';

const EPS = 1e-6;
const ratios = [1.5, 0.67, 1, 1.78, 0.75, 1.33, 0.56];
const photosOf = (n: number) => Array.from({ length: n }, (_, i) => ({ fileId: i + 1, ratio: ratios[i % ratios.length] }));
const style = { spacing: 0.01, border: 0.008, rotation: 15 };
const pageRatios = [297 / 210, 210 / 297, 16 / 9, 1];

test('page margin insets all layouts equally in physical page coordinates', () => {
  const margin = 0.08;
  for (const mode of ['card', 'grid', 'mosaic', 'masonry', 'pile'] as MontageMode[]) {
    for (const ratio of pageRatios) {
      const photos = photosOf(7);
      assert.deepEqual(computeMontageLayout(photos, ratio, mode, { ...style, margin: 0 }, 7),
        computeMontageLayout(photos, ratio, mode, style, 7));
      const items = computeMontageLayout(photos, ratio, mode, { ...style, margin }, 7);
      assert.equal(items.length, photos.length);
      for (const item of items) {
        assert.ok(item.x >= margin - EPS && item.x + item.w <= 1 - margin + EPS);
        assert.ok(item.y >= margin * ratio - EPS && item.y + item.h <= 1 - margin * ratio + EPS);
      }
    }
  }
  const grid = computeMontageLayout(photosOf(4), 1, 'grid', { ...style, margin }, 7);
  assert.ok(Math.abs(grid[0].x - (margin + style.spacing)) < EPS);
  assert.ok(Math.abs(grid[0].y - (margin + style.spacing)) < EPS);
  assert.ok(Math.abs(grid[0].border - style.border) < EPS);
});

test('custom narrow and tall pages keep all photo frames valid', () => {
  for (const mode of ['card', 'grid', 'mosaic', 'masonry', 'pile'] as MontageMode[]) {
    for (const pageRatio of [12000, 1 / 12000, 8, 1 / 8]) {
      const items = computeMontageLayout(photosOf(100), pageRatio, mode, { spacing: 0.05, border: 0.04, rotation: 15 }, 7);
      assert.equal(items.length, 100);
      for (const item of items) {
        assert.ok(item.w > 0 && item.h > 0);
        assert.ok(item.x >= -EPS && item.y >= -EPS && item.x + item.w <= 1 + EPS && item.y + item.h <= 1 + EPS, mode);
      }
    }
  }
});

function overlaps(a: MontageItem, b: MontageItem) {
  return a.x + a.w > b.x + EPS && b.x + b.w > a.x + EPS && a.y + a.h > b.y + EPS && b.y + b.h > a.y + EPS;
}

for (const mode of ['card', 'grid', 'mosaic', 'masonry', 'pile'] as MontageMode[]) {
  test(`${mode}: every photo is placed once, inside the page`, () => {
    for (const n of [2, 3, 7, 50]) {
      for (const pageRatio of pageRatios) {
        const items = computeMontageLayout(photosOf(n), pageRatio, mode, style, 7);
        assert.equal(items.length, n);
        assert.deepEqual(items.map(i => i.fileId).sort((a, b) => a - b), photosOf(n).map(p => p.fileId));
        for (const item of items) {
          assert.ok(item.w > 0 && item.h > 0);
          assert.ok(item.x >= -EPS && item.y >= -EPS, `${mode} n=${n}: ${JSON.stringify(item)}`);
          assert.ok(item.x + item.w <= 1 + EPS && item.y + item.h <= 1 + EPS, `${mode} n=${n}: ${JSON.stringify(item)}`);
        }
      }
    }
  });

  test(`${mode}: same seed gives the same layout, photos keep the given order`, () => {
    const a = computeMontageLayout(photosOf(7), 1.5, mode, style, 42);
    assert.deepEqual(computeMontageLayout(photosOf(7), 1.5, mode, style, 42), a);
    assert.deepEqual(a.map(i => i.fileId), [1, 2, 3, 4, 5, 6, 7]);
    assert.ok(a.every(i => i.border === style.border));
  });
}

test('pile: another seed gives other positions', () => {
  const a = computeMontageLayout(photosOf(7), 1.5, 'pile', style, 42);
  assert.notDeepEqual(computeMontageLayout(photosOf(7), 1.5, 'pile', style, 43), a);
});

test('shuffled keeps every item', () => {
  const items = Array.from({ length: 20 }, (_, i) => i);
  assert.deepEqual(shuffled(items).sort((a, b) => a - b), items);
});

for (const mode of ['card', 'grid', 'mosaic', 'masonry'] as MontageMode[]) {
  test(`${mode}: photos never overlap and are not rotated`, () => {
    for (const n of [2, 3, 7, 50]) {
      for (const pageRatio of pageRatios) {
        const items = computeMontageLayout(photosOf(n), pageRatio, mode, style, 1);
        items.forEach((a, i) => {
          assert.equal(a.rotation, 0);
          items.slice(i + 1).forEach(b => assert.ok(!overlaps(a, b), `${mode} n=${n} ratio=${pageRatio}`));
        });
      }
    }
  });
}

test('mosaic covers the page except the gaps', () => {
  for (const n of [2, 3, 7, 50]) {
    for (const pageRatio of pageRatios) {
      const noGap = { spacing: 0, border: 0, rotation: 0 };
      const items = computeMontageLayout(photosOf(n), pageRatio, 'mosaic', noGap, 1);
      const area = items.reduce((sum, i) => sum + i.w * i.h, 0);
      assert.ok(Math.abs(area - 1) < 0.01, `n=${n} ratio=${pageRatio}: area ${area}`);
    }
  }
});

test('masonry preserves photo proportions on portrait and landscape pages', () => {
  const photos = photosOf(50);
  for (const pageRatio of pageRatios) {
    const items = computeMontageLayout(photos, pageRatio, 'masonry', style, 1);
    items.forEach((item, i) => assert.ok(Math.abs(item.w * pageRatio / item.h - photos[i].ratio) < EPS));
  }
});

test('pile photos keep their aspect ratio and are rotated within the maximum', () => {
  const pageRatio = 1.5;
  const photos = photosOf(7);
  photos[0].ratio = 5;
  for (const border of [0, 0.04]) {
    const items = computeMontageLayout(photos, pageRatio, 'pile', { spacing: 0, border, rotation: 15 }, 0);
    items.forEach((item, i) => {
      assert.ok(Math.abs(item.rotation) <= 15);
      const ratio = (item.w - 2 * item.border) / (item.h / pageRatio - 2 * item.border);
      assert.ok(Math.abs(ratio - photos[i].ratio) < 1e-6);
    });
  }
});
