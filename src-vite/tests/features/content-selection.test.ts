import { describe, expect, it } from 'vitest';
import { getKeyboardTargetIndex, getSelectionRange } from '@/features/content/lib/contentSelection';

describe('selection ranges', () => {
  it('normalizes forward and backward ranges', () => {
    expect(getSelectionRange(2, 6)).toEqual({ start: 2, end: 6 });
    expect(getSelectionRange(6, 2)).toEqual({ start: 2, end: 6 });
    expect(getSelectionRange(3, 3)).toEqual({ start: 3, end: 3 });
  });

  it('rejects invalid indexes', () => {
    expect(getSelectionRange(-1, 2)).toBeNull();
    expect(getSelectionRange(2, -1)).toBeNull();
    expect(getSelectionRange(1.5, 2)).toBeNull();
    expect(getSelectionRange(Number.NaN, 2)).toBeNull();
  });
});

describe('keyboard selection navigation', () => {
  const base = { itemCount: 10, columnCount: 4 };

  it('moves one item for horizontal navigation and stops at edges', () => {
    expect(getKeyboardTargetIndex({ ...base, currentIndex: 3, direction: 'next' })).toBe(4);
    expect(getKeyboardTargetIndex({ ...base, currentIndex: 3, direction: 'prev' })).toBe(2);
    expect(getKeyboardTargetIndex({ ...base, currentIndex: 0, direction: 'prev' })).toBe(-1);
    expect(getKeyboardTargetIndex({ ...base, currentIndex: 9, direction: 'next' })).toBe(-1);
  });

  it('moves by columns for vertical navigation', () => {
    expect(getKeyboardTargetIndex({ ...base, currentIndex: 2, direction: 'down' })).toBe(6);
    expect(getKeyboardTargetIndex({ ...base, currentIndex: 6, direction: 'up' })).toBe(2);
    expect(getKeyboardTargetIndex({ ...base, currentIndex: 8, direction: 'down' })).toBe(9);
    expect(getKeyboardTargetIndex({ ...base, currentIndex: 2, direction: 'up' })).toBe(0);
  });

  it('prefers valid grid geometry without leaving the item range', () => {
    expect(getKeyboardTargetIndex({ ...base, currentIndex: 5, direction: 'down', geometryIndex: 8 })).toBe(8);
    expect(getKeyboardTargetIndex({ ...base, currentIndex: 5, direction: 'down', geometryIndex: -1 })).toBe(-1);
    expect(getKeyboardTargetIndex({ ...base, currentIndex: 5, direction: 'down', geometryIndex: 10 })).toBe(-1);
    expect(getKeyboardTargetIndex({ ...base, currentIndex: 5, direction: 'next', geometryIndex: 8 })).toBe(6);
  });

  it('handles empty lists and degenerate column counts', () => {
    expect(getKeyboardTargetIndex({ ...base, itemCount: 0, currentIndex: 0, direction: 'next' })).toBe(-1);
    expect(getKeyboardTargetIndex({ ...base, currentIndex: -1, direction: 'next' })).toBe(-1);
    expect(getKeyboardTargetIndex({ itemCount: 5, columnCount: 0, currentIndex: 1, direction: 'down' })).toBe(2);
    expect(getKeyboardTargetIndex({ itemCount: 1, columnCount: 4, currentIndex: 0, direction: 'down' })).toBe(-1);
  });
});
