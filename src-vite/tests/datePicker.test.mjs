import ts from 'typescript';
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import vm from 'node:vm';

const require = createRequire(import.meta.url);
const dateFns = require('date-fns');

const source = await readFile(new URL('../src/common/datePicker.ts', import.meta.url), 'utf8');
const compiled = ts.transpileModule(source, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
}).outputText;

const mod = { exports: {} };
vm.runInNewContext(compiled, {
  module: mod,
  exports: mod.exports,
  require: (id) => {
    if (id === 'date-fns') return dateFns;
    throw new Error(`Unexpected import: ${id}`);
  },
});

const {
  DEFAULT_MIN_YEAR,
  getDefaultMaxYear,
  clampYear,
  computeYearGridStart,
  parsePickerValue,
  formatPickerValue,
  stepDateTimeSegment,
  applySegmentDigit,
  buildCalendarMonthCells,
  buildYearGrid,
} = mod.exports;

test('parsePickerValue handles date-only, ISO datetime, EXIF colon dates, and invalid inputs', () => {
  assert.deepStrictEqual({ ...parsePickerValue('2026-12-12', false) }, {
    year: 2026,
    month: 12,
    day: 12,
    hour: 0,
    minute: 0,
    second: 0,
  });
  assert.deepStrictEqual({ ...parsePickerValue('2024:02:29 16:38:11', true) }, {
    year: 2024,
    month: 2,
    day: 29,
    hour: 16,
    minute: 38,
    second: 11,
  });
  assert.deepStrictEqual({ ...parsePickerValue('2024/06/15T09:05:01', false) }, {
    year: 2024,
    month: 6,
    day: 15,
    hour: 0,
    minute: 0,
    second: 0,
  });
  assert.equal(parsePickerValue('2025-02-29', false), null);
  assert.equal(parsePickerValue('2026-13-01', false), null);
  assert.equal(parsePickerValue('2026-12-12T24:00:00', true), null);
  assert.equal(parsePickerValue('', true), null);
});

test('formatPickerValue formats with and without time consistently', () => {
  const seg = { year: 2026, month: 4, day: 5, hour: 8, minute: 9, second: 3 };
  assert.equal(formatPickerValue(seg, false), '2026-04-05');
  assert.equal(formatPickerValue(seg, true), '2026-04-05T08:09:03');
});

test('stepDateTimeSegment clamps leap days and wraps ranges cleanly', () => {
  const leapDay = { year: 2024, month: 2, day: 29, hour: 23, minute: 59, second: 0 };
  assert.deepStrictEqual({ ...stepDateTimeSegment(leapDay, 'year', 1) }, {
    year: 2025,
    month: 2,
    day: 28,
    hour: 23,
    minute: 59,
    second: 0,
  });
  assert.equal(stepDateTimeSegment(leapDay, 'hour', 1).hour, 0);
  assert.equal(stepDateTimeSegment(leapDay, 'second', -1).second, 59);
  assert.equal(stepDateTimeSegment({ ...leapDay, month: 1 }, 'month', -1).month, 12);
});

test('applySegmentDigit handles multi-digit and immediate single-digit advance', () => {
  const base = { year: 2026, month: 5, day: 15, hour: 10, minute: 20, second: 30 };
  const firstMonth = applySegmentDigit(base, 'month', '', '1');
  assert.equal(firstMonth.segments.month, 1);
  assert.equal(firstMonth.advance, false);
  const secondMonth = applySegmentDigit(firstMonth.segments, 'month', firstMonth.buffer, '2');
  assert.equal(secondMonth.segments.month, 12);
  assert.equal(secondMonth.advance, true);

  const singleMonth = applySegmentDigit(base, 'month', '', '3');
  assert.equal(singleMonth.segments.month, 3);
  assert.equal(singleMonth.advance, true);

  let y = { segments: base, buffer: '', advance: false };
  for (const ch of ['2', '0', '1', '9']) {
    y = applySegmentDigit(y.segments, 'year', y.buffer, ch);
  }
  assert.equal(y.segments.year, 2019);
  assert.equal(y.advance, true);
});

test('buildCalendarMonthCells and buildYearGrid generate full fixed grids', () => {
  const feb2024 = buildCalendarMonthCells(2024, 2);
  assert.equal(feb2024.length, 42);
  assert.ok(feb2024.some((cell) => cell.inCurrentMonth && cell.day === 29));
  assert.deepStrictEqual([...buildYearGrid(2020)], [2020, 2021, 2022, 2023, 2024, 2025, 2026, 2027, 2028, 2029, 2030, 2031]);
});

test('year bounds clamp stepping, 4-digit entry, and align decade grid from 1900 to current year', () => {
  const currentYear = getDefaultMaxYear();
  assert.equal(DEFAULT_MIN_YEAR, 1900);
  assert.equal(clampYear(1850), 1900);
  assert.equal(clampYear(currentYear + 10), currentYear);
  assert.equal(computeYearGridStart(1900), 1900);
  assert.equal(computeYearGridStart(2026, { minYear: 1900, maxYear: 2026 }), 2020);

  const atMin = { year: 1900, month: 6, day: 15, hour: 0, minute: 0, second: 0 };
  assert.equal(stepDateTimeSegment(atMin, 'year', -1).year, 1900);

  const atMax = { year: currentYear, month: 6, day: 15, hour: 0, minute: 0, second: 0 };
  assert.equal(stepDateTimeSegment(atMax, 'year', 1).year, currentYear);

  let y = { segments: atMin, buffer: '', advance: false };
  for (const ch of ['1', '8', '5', '0']) {
    y = applySegmentDigit(y.segments, 'year', y.buffer, ch);
  }
  assert.equal(y.segments.year, 1900);
  assert.equal(y.advance, true);
});

test('DatePicker replaces native datetime-local and cally across FileInfo, EditCaptureMetadataDialog, and SmartAlbumEdit', async () => {
  const [fileInfo, captureDialog, smartAlbum] = await Promise.all([
    readFile(new URL('../src/components/FileInfo.vue', import.meta.url), 'utf8'),
    readFile(new URL('../src/components/EditCaptureMetadataDialog.vue', import.meta.url), 'utf8'),
    readFile(new URL('../src/components/SmartAlbumEdit.vue', import.meta.url), 'utf8'),
  ]);
  assert.match(fileInfo, /<DatePicker[\s\S]*?v-model="dateDraft"[\s\S]*?with-time/);
  assert.doesNotMatch(fileInfo, /datetime-local/);
  assert.match(captureDialog, /<DatePicker[\s\S]*?v-model="dateInput"[\s\S]*?with-time/);
  assert.doesNotMatch(captureDialog, /datetime-local/);
  assert.match(smartAlbum, /h\(DatePicker,/);
  assert.doesNotMatch(smartAlbum, /calendar-date|cally/);
  const datePickerSource = await readFile(new URL('../src/components/DatePicker.vue', import.meta.url), 'utf8');
  assert.doesNotMatch(datePickerSource, /@keydown\.stop="onSegmentKeydown/);
});
