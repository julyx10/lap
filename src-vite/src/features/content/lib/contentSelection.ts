export type KeyboardSelectionDirection = 'prev' | 'next' | 'up' | 'down';

export interface SelectionRange {
  start: number;
  end: number;
}

/** Inclusive bounds for a shift/range selection, or null for invalid indexes. */
export function getSelectionRange(anchorIndex: number, targetIndex: number): SelectionRange | null {
  if (!Number.isInteger(anchorIndex) || !Number.isInteger(targetIndex)) return null;
  if (anchorIndex < 0 || targetIndex < 0) return null;
  return {
    start: Math.min(anchorIndex, targetIndex),
    end: Math.max(anchorIndex, targetIndex),
  };
}

export interface KeyboardTargetOptions {
  currentIndex: number;
  direction: KeyboardSelectionDirection;
  itemCount: number;
  columnCount: number;
  /** Grid geometry result; only used for vertical navigation. */
  geometryIndex?: number | null;
}

/**
 * Resolve the next item index for keyboard selection.
 *
 * Vertical navigation uses the grid geometry result when available, otherwise
 * falls back to the column count. Horizontal navigation is always one item.
 * Out-of-range targets return -1, matching the caller's "do not move" path.
 */
export function getKeyboardTargetIndex({
  currentIndex,
  direction,
  itemCount,
  columnCount,
  geometryIndex,
}: KeyboardTargetOptions): number {
  if (currentIndex < 0 || itemCount <= 0) return -1;

  if (direction === 'prev' || direction === 'next') {
    const next = currentIndex + (direction === 'next' ? 1 : -1);
    return next >= 0 && next < itemCount ? next : -1;
  }

  if (geometryIndex != null) {
    return geometryIndex >= 0 && geometryIndex < itemCount ? geometryIndex : -1;
  }

  const step = Math.max(1, Math.floor(columnCount) || 1);
  const next = Math.max(
    0,
    Math.min(itemCount - 1, currentIndex + (direction === 'down' ? step : -step)),
  );
  return next !== currentIndex ? next : -1;
}
