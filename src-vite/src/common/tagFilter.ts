export interface TagFilterState {
  id: number | null;
  multi: boolean;
  selectedIds: number[];
  excludedIds?: number[];
  matchAny: boolean;
  previousId?: number | null;
}
export function enterTagFilter(state: TagFilterState) {
  if (state.multi) return;
  state.previousId = state.id;
  state.selectedIds = state.id ? [state.id] : [];
  state.excludedIds = [];
  state.matchAny = false;
  state.multi = true;
}
/** In the multi filter, each click moves a tag from off to included, excluded, then off. */
export function selectFilterTag(state: TagFilterState, id: number, modifier = false) {
  if (!state.multi && modifier) {
    enterTagFilter(state);
    includeTags(state, [id]);
  } else if (state.multi) {
    const included = state.selectedIds || [];
    const excluded = state.excludedIds || [];
    if (included.includes(id)) {
      state.selectedIds = included.filter(value => value !== id);
      state.excludedIds = [...excluded, id];
    } else if (excluded.includes(id)) {
      state.excludedIds = excluded.filter(value => value !== id);
    } else includeTags(state, [id]);
  }
  state.id = id;
}
export function exitTagFilter(state: TagFilterState) {
  if (!state.multi) return;
  if (state.previousId !== undefined) state.id = state.previousId;
  state.previousId = null;
  state.multi = false;
  state.selectedIds = [];
  state.excludedIds = [];
}

/** Add tags to the included set; a tag is never both included and excluded. */
export function includeTags(state: TagFilterState, ids: number[]) {
  state.selectedIds = [...new Set([...(state.selectedIds || []), ...ids])];
  state.excludedIds = (state.excludedIds || []).filter(id => !ids.includes(id));
}

type TagFilterValue = { ids: number[]; any: boolean; exclude?: number[] };

function sameIds(left: number[] = [], right: number[] = []) {
  const ids = new Set(left.map(Number));
  const other = new Set(right.map(Number));
  return ids.size === other.size && [...other].every(id => ids.has(id));
}

/** Compare filter membership independently of selection order. */
export function sameTagFilter(left: TagFilterValue | null | undefined,
  right: TagFilterValue | null | undefined): boolean {
  if (!left || !right || left.any !== right.any) return false;
  return sameIds(left.ids, right.ids) && sameIds(left.exclude, right.exclude);
}

/** Whether a file's tags satisfy the filter. Each branch is a tag with its subtags. */
export function matchesTagFilter(fileTagIds: number[], filter: {
  any: boolean; branches: Iterable<number>[]; excludeBranches?: Iterable<number>[];
}): boolean {
  const tags = new Set(fileTagIds.map(Number));
  const has = (branch: Iterable<number>) => [...branch].some(id => tags.has(id));
  const excluded = filter.excludeBranches || [];
  if (excluded.some(has)) return false;
  if (!filter.branches.length) return excluded.length > 0;
  return filter.any ? filter.branches.some(has) : filter.branches.every(has);
}

export function tagFilterTitle(included: string[], excluded: string[], any: boolean): string {
  return [included.join(any ? ' OR ' : ' AND '), ...excluded.map(name => `-${name}`)]
    .filter(Boolean)
    .join(', ');
}
