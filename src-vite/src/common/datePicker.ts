import { addDays, getDaysInMonth, isToday, startOfMonth, startOfWeek } from 'date-fns';

export interface DateTimeSegments {
  year: number;
  month: number;
  day: number;
  hour: number;
  minute: number;
  second: number;
}

export type DateTimeSegmentKey = keyof DateTimeSegments;

export interface CalendarDayCell {
  year: number;
  month: number;
  day: number;
  key: string;
  inCurrentMonth: boolean;
  isToday: boolean;
}

export interface YearBounds {
  minYear?: number;
  maxYear?: number;
}

export const DEFAULT_MIN_YEAR = 1900;

export function getDefaultMaxYear(): number {
  return new Date().getFullYear();
}

export function normalizeYearBounds(bounds?: YearBounds): { minYear: number; maxYear: number } {
  const minRaw = bounds?.minYear ?? DEFAULT_MIN_YEAR;
  const maxRaw = bounds?.maxYear ?? getDefaultMaxYear();
  const minYear = Math.min(9999, Math.max(1, Math.trunc(minRaw)));
  const maxYear = Math.min(9999, Math.max(minYear, Math.trunc(maxRaw)));
  return { minYear, maxYear };
}

export function clampYear(year: number, bounds?: YearBounds): number {
  const { minYear, maxYear } = normalizeYearBounds(bounds);
  return Math.min(maxYear, Math.max(minYear, Math.trunc(year)));
}

export function computeYearGridStart(year: number, bounds?: YearBounds): number {
  const { minYear } = normalizeYearBounds(bounds);
  const clamped = clampYear(year, bounds);
  return minYear + Math.floor((clamped - minYear) / 12) * 12;
}

const pad2 = (value: number) => String(Math.trunc(value)).padStart(2, '0');
const pad4 = (value: number) => String(Math.trunc(value)).padStart(4, '0');

export function isValidCalendarDate(year: number, month: number, day: number): boolean {
  if (!Number.isInteger(year) || !Number.isInteger(month) || !Number.isInteger(day)) return false;
  if (year < 1 || year > 9999 || month < 1 || month > 12 || day < 1) return false;
  const check = new Date(year, month - 1, day, 0, 0, 0, 0);
  check.setFullYear(year);
  return check.getFullYear() === year && check.getMonth() === month - 1 && check.getDate() === day;
}

export function currentDateTimeSegments(): DateTimeSegments {
  const now = new Date();
  return {
    year: now.getFullYear(),
    month: now.getMonth() + 1,
    day: now.getDate(),
    hour: now.getHours(),
    minute: now.getMinutes(),
    second: now.getSeconds(),
  };
}

/// Accepts YYYY-MM-DD, YYYY-MM-DDTHH:mm:ss, YYYY:MM:DD HH:mm:ss, YYYY/MM/DD, etc.
export function parsePickerValue(raw: string, withTime: boolean): DateTimeSegments | null {
  const text = String(raw || '').trim();
  if (!text) return null;

  const match = text.match(
    /^(\d{4})[-:/](\d{1,2})[-:/](\d{1,2})(?:[T\s]+(\d{1,2}):(\d{1,2})(?::(\d{1,2}))?)?$/,
  );
  if (!match) return null;

  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  if (!isValidCalendarDate(year, month, day)) return null;

  if (!withTime && match[4] !== undefined) {
    // Allow pasting full timestamps into a date-only picker by ignoring time components.
  }

  const hour = withTime && match[4] !== undefined ? Number(match[4]) : 0;
  const minute = withTime && match[5] !== undefined ? Number(match[5]) : 0;
  const second = withTime && match[6] !== undefined ? Number(match[6]) : 0;

  if (
    !Number.isInteger(hour) || hour < 0 || hour > 23
    || !Number.isInteger(minute) || minute < 0 || minute > 59
    || !Number.isInteger(second) || second < 0 || second > 59
  ) {
    return null;
  }

  return { year, month, day, hour, minute, second };
}

export function formatPickerValue(segments: DateTimeSegments, withTime: boolean): string {
  const datePart = `${pad4(segments.year)}-${pad2(segments.month)}-${pad2(segments.day)}`;
  if (!withTime) return datePart;
  return `${datePart}T${pad2(segments.hour)}:${pad2(segments.minute)}:${pad2(segments.second)}`;
}

export function clampDayInMonth(year: number, month: number, day: number): number {
  const ref = new Date(2000, month - 1, 1);
  ref.setFullYear(year);
  const maxDay = getDaysInMonth(ref);
  return Math.min(Math.max(day, 1), maxDay);
}

function wrapRange(value: number, delta: number, min: number, max: number): number {
  const span = max - min + 1;
  return min + ((((value - min + delta) % span) + span) % span);
}

export function stepDateTimeSegment(
  segments: DateTimeSegments,
  key: DateTimeSegmentKey,
  delta: number,
  bounds?: YearBounds,
): DateTimeSegments {
  const next = { ...segments };
  const step = delta >= 0 ? 1 : -1;
  switch (key) {
    case 'year':
      next.year = clampYear(next.year + step, bounds);
      next.day = clampDayInMonth(next.year, next.month, next.day);
      break;
    case 'month':
      next.month = wrapRange(next.month, step, 1, 12);
      next.day = clampDayInMonth(next.year, next.month, next.day);
      break;
    case 'day': {
      const ref = new Date(2000, next.month - 1, 1);
      ref.setFullYear(next.year);
      const maxDay = getDaysInMonth(ref);
      next.day = wrapRange(next.day, step, 1, maxDay);
      break;
    }
    case 'hour':
      next.hour = wrapRange(next.hour, step, 0, 23);
      break;
    case 'minute':
      next.minute = wrapRange(next.minute, step, 0, 59);
      break;
    case 'second':
      next.second = wrapRange(next.second, step, 0, 59);
      break;
  }
  return next;
}

export function applySegmentDigit(
  segments: DateTimeSegments,
  key: DateTimeSegmentKey,
  buffer: string,
  digit: string,
  bounds?: YearBounds,
): { segments: DateTimeSegments; buffer: string; advance: boolean } {
  const nextBuffer = buffer + digit;
  const maxLen = key === 'year' ? 4 : 2;
  const numeric = Number(nextBuffer);
  const next = { ...segments };

  if (key === 'year') {
    if (nextBuffer.length >= 4) {
      next.year = clampYear(numeric, bounds);
      next.day = clampDayInMonth(next.year, next.month, next.day);
      return { segments: next, buffer: '', advance: true };
    }
    if (numeric >= 1) next.year = numeric;
    return { segments: next, buffer: nextBuffer, advance: false };
  }

  const maxMap: Record<Exclude<DateTimeSegmentKey, 'year'>, [number, number]> = {
    month: [1, 12],
    day: [1, clampDayInMonth(next.year, next.month, 31)],
    hour: [0, 23],
    minute: [0, 59],
    second: [0, 59],
  };
  const [min, max] = maxMap[key];

  if (nextBuffer.length >= maxLen) {
    next[key] = Math.min(max, Math.max(min, numeric));
    if (key === 'month') next.day = clampDayInMonth(next.year, next.month, next.day);
    return { segments: next, buffer: '', advance: true };
  }

  // First digit: if multiplying by 10 already exceeds max, commit single digit and advance immediately.
  if (numeric * 10 > max) {
    next[key] = Math.min(max, Math.max(min, numeric));
    if (key === 'month') next.day = clampDayInMonth(next.year, next.month, next.day);
    return { segments: next, buffer: '', advance: true };
  }

  if (numeric >= min) {
    next[key] = numeric;
    if (key === 'month') next.day = clampDayInMonth(next.year, next.month, next.day);
  }
  return { segments: next, buffer: nextBuffer, advance: false };
}

export function buildCalendarMonthCells(viewYear: number, viewMonth: number): CalendarDayCell[] {
  const monthStart = startOfMonth(new Date(2000, viewMonth - 1, 1));
  monthStart.setFullYear(viewYear);
  const gridStart = startOfWeek(monthStart, { weekStartsOn: 0 });
  const cells: CalendarDayCell[] = [];

  for (let i = 0; i < 42; i++) {
    const date = addDays(gridStart, i);
    const year = date.getFullYear();
    const month = date.getMonth() + 1;
    const day = date.getDate();
    cells.push({
      year,
      month,
      day,
      key: `${pad4(year)}-${pad2(month)}-${pad2(day)}`,
      inCurrentMonth: year === viewYear && month === viewMonth,
      isToday: isToday(date),
    });
  }
  return cells;
}

export function buildYearGrid(startYear: number): number[] {
  return Array.from({ length: 12 }, (_, index) => startYear + index);
}
