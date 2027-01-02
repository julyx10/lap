import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import ts from 'typescript';

const compile = (path, exports) => new Function(ts.transpile(
  readFileSync(new URL(path, import.meta.url), 'utf8').replace(/export /g, ''),
  { target: ts.ScriptTarget.ES2022 },
) + `; return { ${exports} };`)();

const { cardItemMetrics } = compile('../src/common/thumbnailSpacing.ts', 'cardItemMetrics');
const layout = compile(
  '../src/common/layout.ts',
  'calculateCardFlowLayout, calculateLinearCardRowLayout, calculateLinearCardColumnLayout, getAspectRatio',
);

function makeMixedPhotos(count) {
  const dims = [
    [4000, 3000], // 4:3 landscape
    [3000, 4000], // 3:4 portrait
    [6000, 4000], // 3:2 landscape
    [4000, 6000], // 2:3 portrait
    [3840, 2160], // 16:9 wide
    [2000, 2000], // 1:1 square
    [4000, 3000], // 4:3
    [2400, 3600], // 2:3
  ];
  return Array.from({ length: count }, (_, id) => {
    const [width, height] = dims[id % dims.length];
    return { id, width, height };
  });
}

test('card flow layout aligns every row flush, preserves exact gaps, and keeps monotonic y', () => {
  const photos = makeMixedPhotos(40);
  const metrics = cardItemMetrics(1, true, true, 1);
  const options = {
    chromeX: metrics.paddingAndBorder,
    chromeY: metrics.paddingAndBorder + metrics.labelHeight,
  };
  const containerWidth = 1100;
  const targetHeight = 180;
  const gap = 8;

  const result = layout.calculateCardFlowLayout(photos, containerWidth, targetHeight, gap, options);
  assert.equal(result.boxes.length, photos.length);
  assert(result.containerHeight > 0);

  // Group into rows by y and verify monotonic y.
  const rows = [];
  for (let i = 0; i < result.boxes.length; i++) {
    const box = result.boxes[i];
    assert(box.width > 0 && box.height > 0);
    if (i > 0) {
      assert(box.y >= result.boxes[i - 1].y, 'y must be monotonically non-decreasing for VirtualScroll binary search');
    }
    const lastRow = rows[rows.length - 1];
    if (!lastRow || lastRow.y !== box.y) {
      rows.push({ y: box.y, height: box.height, items: [{ index: i, box }] });
    } else {
      assert.equal(box.height, lastRow.height, 'every card in a row must share identical card height');
      lastRow.items.push({ index: i, box });
    }
  }

  assert(rows.length >= 4);
  for (let r = 0; r < rows.length; r++) {
    const row = rows[r];
    const isLast = r === rows.length - 1;
    // Verify consecutive gaps within row and zero overlap.
    for (let k = 1; k < row.items.length; k++) {
      const prev = row.items[k - 1].box;
      const curr = row.items[k].box;
      assert.equal(curr.x, prev.x + prev.width + gap, 'exact horizontal gap between adjacent cards');
    }
    const lastCard = row.items[row.items.length - 1].box;
    if (!isLast) {
      assert.equal(lastCard.x + lastCard.width, containerWidth, 'non-last rows must justify flush to containerWidth');
      assert.equal(rows[r + 1].y, row.y + row.height + gap, 'exact vertical gap between rows');
    } else {
      assert(lastCard.x + lastCard.width <= containerWidth + 1, 'last row must not overflow containerWidth');
    }

    // Verify every photo's inner image box matches its natural aspect ratio without cropping.
    const innerH = row.height - options.chromeY;
    assert(innerH >= targetHeight * 0.5 && innerH <= targetHeight * 1.65);
    for (const { index, box } of row.items) {
      const innerW = box.width - options.chromeX;
      const expectedAr = layout.getAspectRatio(photos[index]);
      const actualAr = innerW / innerH;
      const relErr = Math.abs(actualAr - expectedAr) / expectedAr;
      assert(relErr < 0.03, `expected uncropped aspect ${expectedAr.toFixed(3)}, got ${actualAr.toFixed(3)}`);
    }
  }
});

test('card flow handles extreme panoramas, ultra-tall screenshots, and rotated photos safely', () => {
  const photos = [
    { id: 1, width: 10000, height: 1000 }, // 10:1 panorama
    { id: 2, width: 400, height: 2400 },   // 1:6 tall screenshot
    { id: 3, width: 4000, height: 3000, rotate: 90 }, // rotated to 3:4 portrait
    { id: 4, width: 3000, height: 2000 },
    { id: 5, width: 2000, height: 3000 },
  ];
  const options = { chromeX: 12, chromeY: 56, minImageWidth: 80 };
  const result = layout.calculateCardFlowLayout(photos, 900, 180, 8, options);
  assert.equal(result.boxes.length, photos.length);

  for (const box of result.boxes) {
    assert(box.x >= 0 && box.x + box.width <= 900 + 1);
    assert(box.width >= 60, `card width ${box.width} should remain readable for labels`);
    assert(box.height >= options.chromeY + 40, `card height ${box.height} should not collapse`);
  }
  // Rotated photo (id 3) should have portrait inner aspect (< 1).
  const rotBox = result.boxes[2];
  const rotInnerAr = (rotBox.width - options.chromeX) / (rotBox.height - options.chromeY);
  assert(rotInnerAr < 0.85, `rotated 4:3 photo should render portrait, got ar=${rotInnerAr.toFixed(3)}`);
});

test('sparse last row stays at targetHeight rather than stretching across the container', () => {
  const photos = [
    { id: 1, width: 4000, height: 3000 },
    { id: 2, width: 4000, height: 3000 },
  ];
  const options = { chromeX: 12, chromeY: 48 };
  const result = layout.calculateCardFlowLayout(photos, 1400, 160, 8, options);
  assert.equal(result.boxes.length, 2);
  assert.equal(result.boxes[0].y, 0);
  assert.equal(result.boxes[1].y, 0);
  assert.equal(result.boxes[0].height, 160 + 48);
  assert(result.boxes[1].x + result.boxes[1].width < 600, 'sparse last row should remain left-aligned, not stretched');
});

test('linear card filmstrip row and column preserve uncropped aspect ratios and chrome', () => {
  const photos = makeMixedPhotos(6);
  const options = { chromeX: 12, chromeY: 48 };
  const row = layout.calculateLinearCardRowLayout(photos, 150, 8, options);
  assert.equal(row.boxes.length, 6);
  assert.equal(row.boxes[0].height, 198);
  assert.equal(row.boxes[1].x, row.boxes[0].x + row.boxes[0].width + 8);
  // 4:3 landscape card must be wider than 3:4 portrait card.
  assert(row.boxes[0].width > row.boxes[1].width);

  const col = layout.calculateLinearCardColumnLayout(photos, 220, 8, options);
  assert.equal(col.boxes.length, 6);
  assert.equal(col.boxes[0].width, 220);
  assert.equal(col.boxes[1].y, col.boxes[0].y + col.boxes[0].height + 8);
  // 3:4 portrait card must be taller than 4:3 landscape card.
  assert(col.boxes[1].height > col.boxes[0].height);
});

test('card flow DP scales cleanly to 50,000 photos in linear time', () => {
  const photos = makeMixedPhotos(50000);
  const options = { chromeX: 12, chromeY: 48 };
  const start = performance.now();
  const result = layout.calculateCardFlowLayout(photos, 1440, 180, 8, options);
  const elapsedMs = performance.now() - start;
  assert.equal(result.boxes.length, 50000);
  assert(result.containerHeight > 0);
  assert(elapsedMs < 250, `expected 50k card flow layout < 250ms, took ${elapsedMs.toFixed(1)}ms`);
});

test('every locale defines all card flow layout labels', () => {
  const localesDir = new URL('../src/locales/', import.meta.url);
  const files = readdirSync(localesDir).filter(f => f.endsWith('.json'));
  assert(files.length >= 19);
  for (const file of files) {
    const data = JSON.parse(readFileSync(new URL(file, localesDir), 'utf8'));
    const grid = data?.settings?.grid;
    assert(typeof grid?.card_layout === 'string' && grid.card_layout.length > 0, `${file}: missing card_layout`);
    assert(typeof grid?.card_layout_options?.grid === 'string' && grid.card_layout_options.grid.length > 0, `${file}: missing card_layout_options.grid`);
    assert(typeof grid?.card_layout_options?.flow === 'string' && grid.card_layout_options.flow.length > 0, `${file}: missing card_layout_options.flow`);
    assert(typeof grid?.card_flow_label === 'string' && grid.card_flow_label.length > 0, `${file}: missing card_flow_label`);
  }
});
