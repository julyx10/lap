import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import vm from 'node:vm';
import ts from 'typescript';

const source = await readFile(new URL('../src/common/sequences.ts', import.meta.url), 'utf8');
const module = new vm.SourceTextModule(ts.transpile(source, { module: ts.ModuleKind.ESNext }));
await module.link(() => { throw new Error('Unexpected dependency'); });
await module.evaluate();
const { collapseSequences, formatSequenceDuration } = module.namespace;

const mk = (id, name, taken_date, dir = '/photos/trip', e_date_time = '2025:01:01 00:00:00') => ({
  id,
  name,
  file_path: `${dir}/${name}`,
  file_type: 1,
  taken_date,
  e_date_time,
});

test('groups 3-frame exposure bracket into one card', () => {
  const files = [
    mk(1, 'DSC_0100.ARW', 1000),
    mk(2, 'DSC_0101.ARW', 1001),
    mk(3, 'DSC_0102.ARW', 1002),
    mk(4, 'DSC_0200.ARW', 2000),
  ];
  const out = collapseSequences(files);
  assert.equal(out.length, 2);
  assert.equal(out[0].id, 1);
  assert.equal(out[0]._sequence.count, 3);
  assert.equal(out[0]._sequence.durationSec, 2);
  assert.equal(out[1].id, 4);
  assert.equal(out[1]._sequence, undefined);
});

test('splits two timelapse shoots in the same folder separated by a large time gap', () => {
  const shoot1 = [0, 1, 2, 3, 4].map(i => mk(10 + i, `TL_${String(i + 1).padStart(4, '0')}.JPG`, 10000 + i * 5));
  const shoot2 = [5, 6, 7, 8, 9].map(i => mk(10 + i, `TL_${String(i + 1).padStart(4, '0')}.JPG`, 20000 + (i - 5) * 5));
  const out = collapseSequences([...shoot1, ...shoot2]);
  assert.equal(out.length, 2);
  assert.equal(out[0]._sequence.count, 5);
  assert.equal(out[1]._sequence.count, 5);
});

test('does not group across different folders or fewer than 3 frames', () => {
  const files = [
    mk(1, 'IMG_0001.JPG', 1000, '/a'),
    mk(2, 'IMG_0002.JPG', 1001, '/a'),
    mk(3, 'IMG_0003.JPG', 1002, '/b'),
  ];
  const out = collapseSequences(files);
  assert.equal(out.length, 3);
  assert.equal(out[0]._sequence, undefined);
});

test('handles ungrouped RAW+JPEG pairs sharing the same frame counter (e.g. GR-IV)', () => {
  const files = [
    mk(1, 'R0000001.DNG', 1000),
    mk(2, 'R0000001.JPG', 1000),
    mk(3, 'R0000002.DNG', 1001),
    mk(4, 'R0000002.JPG', 1001),
    mk(5, 'R0000003.DNG', 1002),
    mk(6, 'R0000003.JPG', 1002),
  ];
  const out = collapseSequences(files);
  assert.equal(out.length, 1);
  assert.equal(out[0]._sequence.count, 6);
  assert.equal(out[0]._sequence.durationSec, 2);
});

test('does not group casual street shots with irregular 6-16s gaps (R0000049-R0000052)', () => {
  const files = [
    mk(49, 'R0000049.DNG', 1764755417),
    mk(50, 'R0000050.DNG', 1764755433), // +16s
    mk(51, 'R0000051.DNG', 1764755447), // +14s
    mk(52, 'R0000052.DNG', 1764755453), // +6s
  ];
  const out = collapseSequences(files);
  assert.equal(out.length, 4);
  assert.equal(out[0]._sequence, undefined);
});

test('does not group files lacking EXIF e_date_time', () => {
  const files = [
    mk(1, 'DSC_0100.ARW', 1000, '/photos/trip', ''),
    mk(2, 'DSC_0101.ARW', 1001, '/photos/trip', ''),
    mk(3, 'DSC_0102.ARW', 1002, '/photos/trip', ''),
  ];
  const out = collapseSequences(files);
  assert.equal(out.length, 3);
  assert.equal(out[0]._sequence, undefined);
});

test('formats sequence durations concisely', () => {
  assert.equal(formatSequenceDuration(12), '12s');
  assert.equal(formatSequenceDuration(300), '5m');
});
