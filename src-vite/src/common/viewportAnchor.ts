export interface AnchorBox {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface ViewportAnchorInput {
  /** Render items in display order (may include group headers and placeholders). */
  items: readonly any[];
  /** Returns the real file id for a render item, or 0 for headers/placeholders. */
  fileIdOf: (item: any) => number;
  /** Display index of the selected file, or -1. */
  selectedDisplayIndex: number;
  viewportStart: number;
  viewportEnd: number;
  isHorizontal: boolean;
  /** Per-display-index geometry, or null for a uniform grid. */
  boxes: readonly AnchorBox[] | null;
  /** Masonry boxes are not ordered by position. */
  masonry: boolean;
  columns: number;
  itemSize: number;
}

/**
 * Picks the file to remember for a view: the selected file while it is visible,
 * otherwise the first real file at the top (or left) of the viewport.
 */
export function pickViewportAnchorFileId(input: ViewportAnchorInput): number | null {
  const { items, fileIdOf, viewportStart, viewportEnd, isHorizontal, boxes, masonry } = input;
  if (items.length === 0 || viewportEnd <= viewportStart) return null;
  const columns = Math.max(1, Math.floor(input.columns) || 1);
  const step = Math.max(1, input.itemSize || 1);

  const bounds = (index: number) => {
    const box = boxes ? boxes[index] : null;
    if (box) {
      const start = isHorizontal ? box.x : box.y;
      return { start, end: start + (isHorizontal ? box.width : box.height) };
    }
    const start = Math.floor(index / columns) * step;
    return { start, end: start + step };
  };
  const isVisible = (index: number) => {
    const { start, end } = bounds(index);
    return end > viewportStart && start < viewportEnd;
  };

  const selected = input.selectedDisplayIndex;
  if (selected >= 0 && selected < items.length) {
    const id = fileIdOf(items[selected]);
    if (id > 0 && isVisible(selected)) return id;
  }

  if (boxes && masonry) {
    // Pick the top-most, then left-most visible file.
    let bestId = 0;
    let bestTop = Infinity;
    let bestLeft = Infinity;
    for (let i = 0; i < items.length; i++) {
      const box = boxes[i];
      if (!box || box.y + box.height <= viewportStart || box.y >= viewportEnd) continue;
      const id = fileIdOf(items[i]);
      if (id <= 0) continue;
      if (box.y < bestTop || (box.y === bestTop && box.x < bestLeft)) {
        bestId = id;
        bestTop = box.y;
        bestLeft = box.x;
      }
    }
    return bestId || null;
  }

  let startIndex: number;
  if (boxes) {
    // Boxes of row/linear layouts are ordered: binary search the first one
    // ending after the viewport start.
    let lo = 0;
    let hi = Math.min(items.length, boxes.length);
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (bounds(mid).end <= viewportStart) lo = mid + 1;
      else hi = mid;
    }
    startIndex = lo;
  } else {
    startIndex = Math.max(0, Math.floor(viewportStart / step) * columns);
  }

  for (let i = startIndex; i < items.length; i++) {
    const { start, end } = bounds(i);
    if (end <= viewportStart) continue;
    if (start >= viewportEnd) break;
    const id = fileIdOf(items[i]);
    if (id > 0) return id;
  }
  return null;
}
