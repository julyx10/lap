import { ref, watch, type Ref } from 'vue';
import type { BrowserFilterState } from './lib/browserFilters';
import type { ContentQueryParams } from './useContentQueries';

interface CountContext {
  source: string;
  libraryId: string | null;
  collectionId: number | null;
  params: ContentQueryParams | null;
}

interface Options {
  open: Ref<boolean>;
  loading: Ref<boolean>;
  filters: BrowserFilterState;
  context: () => CountContext;
  searchCounts: () => { matched: number; baseline: number | null };
  count: (context: CountContext, params: ContentQueryParams) => Promise<readonly number[] | null>;
}

export function useBrowserFilterCounts(options: Options) {
  const baseline = ref<number | null>(null);
  const matched = ref<number | null>(null);

  watch(() => {
    // Closed/loading panels do not traverse query/filter state or issue IPC.
    if (!options.open.value || options.loading.value) return null;
    const context = options.context();
    return JSON.stringify(context.source === 'search'
      ? { context, search: options.searchCounts() }
      : { context, filters: { ...options.filters } });
  }, async (snapshot, _, onCleanup) => {
    let active = true;
    onCleanup(() => { active = false; });
    baseline.value = null;
    matched.value = null;
    if (!snapshot) return;
    const state = JSON.parse(snapshot) as {
      context: CountContext;
      search?: { matched: number; baseline: number | null };
      filters?: BrowserFilterState;
    };
    if (state.search) {
      matched.value = state.search.matched;
      baseline.value = state.search.baseline;
      return;
    }
    const params = { ...state.context.params, browserFilters: state.filters };
    // Preserve the query scope while removing the panel's predicates.
    const base = { ...params, searchFileType: 0, fileType: 0, favoritesOnly: false,
      browserFilters: { favorite: -1, rating: -1, culling: -1, tags: -1, ratingOp: 'gte' } };
    try {
      const [result, total] = await Promise.all([
        options.count(state.context, params), options.count(state.context, base),
      ]);
      if (!active || !result || !total) return;
      matched.value = Number(result[0]);
      baseline.value = Number(total[0]);
    } catch {
      // A failed count leaves the denominator unknown; never display a false zero.
    }
  }, { immediate: true });

  return { baseline, matched };
}
