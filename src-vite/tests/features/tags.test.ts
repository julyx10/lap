import { describe, expect, it } from 'vitest';
import { ancestorIds, isValidTagName, subtreeIds, tagRows } from '@/features/sidebar/lib/tagTree';
import { enterTagFilter, exitTagFilter, selectFilterTag } from '@/features/sidebar/lib/tagFilter';
import { getSmartTagById, SMART_TAG_CATEGORIES } from '@/features/sidebar/lib/smartTags';

const tags = [
  { id: 1, name: 'Places', parent_id: null, path: 'Places', count: 2 },
  { id: 2, name: 'France', parent_id: 1, path: 'Places|France', count: 2 },
  { id: 3, name: 'Paris', parent_id: 2, path: 'Places|France|Paris', count: 1 },
  { id: 4, name: 'Clients', parent_id: null, path: 'Clients', count: 1 },
  { id: 5, name: 'Paris', parent_id: 4, path: 'Clients|Paris', count: 1 },
];

describe('tag tree', () => {
  it('rejects empty, delimiters and overlong names', () => {
    for (const name of ['', ' ', 'a,b', 'a;b', 'a|b', 'bad\0name', 'a'.repeat(256)]) {
      expect(isValidTagName(name)).toBe(false);
    }
    for (const name of [' tag', 'tag ', 'a/b', 'a\\b', 'two words', 'a*b', '*', '旅行', 'a'.repeat(255)]) {
      expect(isValidTagName(name)).toBe(true);
    }
  });

  it('builds rows with depth, distinct paths and collapse boundaries', () => {
    expect(tagRows(tags).map((t) => [t.id, t.depth])).toEqual([
      [4, 0],
      [5, 1],
      [1, 0],
      [2, 1],
      [3, 2],
    ]);
    expect(tagRows(tags, '', [1]).map((t) => t.id)).toEqual([4, 5, 1]);
    expect(ancestorIds(tags, 3)).toEqual([2, 1]);
    expect([...subtreeIds(tags, 1)].sort((a, b) => a - b)).toEqual([1, 2, 3]);
  });

  it('filters by leaf/path while keeping ancestors', () => {
    expect(tagRows(tags, 'paris', [1, 4]).map((t) => t.id)).toEqual([4, 5, 1, 2, 3]);
    expect(tagRows(tags, 'france', [1]).map((t) => t.id)).toEqual([1, 2, 3]);
    expect(tagRows(tags, 'missing')).toEqual([]);
    expect(
      tagRows(tags, '', [], 3)
        .filter((t) => t.depth === 0)
        .map((t) => t.id),
    ).toEqual([1, 4]);
  });

  it('keeps drafts last among siblings', () => {
    const draft = { id: -1, name: 'A draft', path: 'A draft', parent_id: 1, count: 0 };
    const rows = tagRows([...tags, draft], '', [], 1, -1);
    expect(rows.filter((t) => t.parent_id === 1).at(-1)?.id).toBe(-1);
  });

  it('handles deep trees iteratively', () => {
    const deep = Array.from({ length: 2000 }, (_, index) => ({
      id: index + 1,
      parent_id: index || null,
      name: `node-${index}`,
      path: `node-${index}`,
    }));
    const rows = tagRows(deep);
    expect(rows).toHaveLength(2000);
    expect(rows.at(-1)?.depth).toBe(1999);
    expect(subtreeIds(deep, 1).size).toBe(2000);
  });
});

describe('tag filter', () => {
  it('enters multi-select and toggles ids', () => {
    const state = { id: 2, multi: false, selectedIds: [], matchAny: false };
    enterTagFilter(state);
    expect(state).toMatchObject({ multi: true, selectedIds: [2], matchAny: false });
    selectFilterTag(state, 3);
    expect(state.selectedIds).toEqual([2, 3]);
    selectFilterTag(state, 2);
    expect(state.selectedIds).toEqual([3]);
    selectFilterTag(state, 4, true);
    expect(state.id).toBe(4);
  });

  it('exits and restores the previous tag', () => {
    const state = { id: 2, multi: false, selectedIds: [], matchAny: true };
    enterTagFilter(state);
    selectFilterTag(state, 3);
    exitTagFilter(state);
    expect(state).toMatchObject({ id: 2, multi: false, selectedIds: [] });
  });
});

describe('smart tags', () => {
  it('resolves known ids and ignores unknown ones', () => {
    expect(getSmartTagById('landscape')?.id).toBe('landscape');
    expect(getSmartTagById('missing')).toBeNull();
    expect(getSmartTagById(null)).toBeNull();
    expect(SMART_TAG_CATEGORIES.length).toBeGreaterThan(0);
  });
});
