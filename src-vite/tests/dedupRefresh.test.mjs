import test from 'node:test';
import assert from 'node:assert/strict';
import { createBatchedRefresh } from '../src/common/dedupRefresh.js';

const tick = () => new Promise(resolve => setTimeout(resolve, 25));

test('successive deletions coalesce into one refresh batch', async () => {
  const rendered = [];
  const refresh = createBatchedRefresh(async ids => { rendered.push(ids); }, 5);
  refresh.schedule([1]);
  refresh.schedule([2, 1]);
  await tick();
  assert.deepEqual(rendered, [[1, 2]]);
  refresh.dispose();
});

test('a newer deletion invalidates an in-flight refresh before it applies stale rows', async () => {
  const rendered = [];
  let release;
  const pending = new Promise(resolve => { release = resolve; });
  const refresh = createBatchedRefresh(async (ids, isCurrent) => {
    if (ids.includes(1)) await pending;
    if (isCurrent()) rendered.push(ids);
  }, 5);
  refresh.schedule([1]);
  await tick();
  refresh.schedule([2]);
  release();
  await tick();
  assert.deepEqual(rendered, [[2]]);
  refresh.dispose();
});

test('disposal prevents pending and in-flight refreshes from applying', async () => {
  let current;
  let release;
  const pending = new Promise(resolve => { release = resolve; });
  const refresh = createBatchedRefresh(async (_ids, isCurrent) => { await pending; current = isCurrent(); }, 5);
  refresh.schedule([1]);
  await tick();
  refresh.dispose();
  release();
  await tick();
  assert.equal(current, false);
});

test('grouped deletion defers the virtual-list rebuild instead of filtering every placeholder', async () => {
  const content = await import('node:fs').then(({ readFileSync }) => readFileSync(
    new URL('../src/components/Content.vue', import.meta.url), 'utf8',
  ));
  const marker = 'if (!groupedModeActive.value) {\n        const deletedIdSet';
  const start = content.indexOf(marker);
  const end = content.indexOf('\n      }\n    }\n    if (shouldUpdateDedup', start);
  assert.ok(start >= 0 && end > start);
  const block = content.slice(start, end + '\n      }'.length);
  const run = new Function('groupedModeActive', 'fileList', 'deletedFileIds', 'totalFileCount',
    'totalFileSize', 'selectedItemIndex', 'getMediaItemSize',
    `${block}; return { files: fileList.value, count: totalFileCount.value, size: totalFileSize.value, index: selectedItemIndex.value };`);
  const virtualList = [{ id: 1 }, ...Array.from({ length: 100_000 }, (_, index) => ({ id: `ph-${index}`, isPlaceholder: true }))];
  const files = { value: virtualList };
  const result = run({ value: true }, files, [1], { value: 100_001 }, { value: 100 }, { value: 0 }, () => 1);
  assert.equal(result.files, virtualList, 'grouped indexes remain intact until the coalesced query rebuild');
  assert.equal(result.count, 100_001);
  assert.equal(result.size, 100);
});
