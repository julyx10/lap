import { effectScope, nextTick, reactive, ref, type EffectScope } from 'vue';
import { useBrowserFilterCounts } from '@/features/content/useBrowserFilterCounts';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { browserFilters, passesBrowserFilters } from '@/features/content/lib/browserFilters';
import { useContentQueries, type ContentQueryParams } from '@/features/content/useContentQueries';
import { useConfigStore } from '@/stores/configStore';
import { SIDEBAR } from '@/shared/lib/constants';

type QueryCall = { name: string; args: unknown[] };
const { queryCalls } = vi.hoisted(() => ({ queryCalls: [] as QueryCall[] }));
const queryNames = [
  'getCollectionCountAndSum',
  'getCollectionFiles',
  'getCollectionGroupFileIds',
  'getCollectionGroupedQueryRows',
  'getCollectionQueryFileIds',
  'getGroupedFilePosition',
  'getGroupedQueryRows',
  'getGroupFileIds',
  'getQueryCountAndSum',
  'getQueryFileIds',
  'getQueryFilePosition',
  'getQueryFiles',
  'getQueryTimeLine',
  'getSmartGroupedQueryRows',
  'getSmartGroupFileIds',
  'getSmartQueryCountAndSum',
  'getSmartQueryFileIds',
  'getSmartQueryFilePosition',
  'getSmartQueryFiles',
  'getSmartQueryTimeLine',
];
vi.mock('@/shared/api', () => {
  const capture =
    (name: string) =>
    (...args: unknown[]) => {
      queryCalls.push({ name, args });
      return Promise.resolve([]);
    };
  return Object.fromEntries(
    [
      'getCollectionCountAndSum',
      'getCollectionFiles',
      'getCollectionGroupFileIds',
      'getCollectionGroupedQueryRows',
      'getCollectionQueryFileIds',
      'getGroupedFilePosition',
      'getGroupedQueryRows',
      'getGroupFileIds',
      'getQueryCountAndSum',
      'getQueryFileIds',
      'getQueryFilePosition',
      'getQueryFiles',
      'getQueryTimeLine',
      'getSmartGroupedQueryRows',
      'getSmartGroupFileIds',
      'getSmartQueryCountAndSum',
      'getSmartQueryFileIds',
      'getSmartQueryFilePosition',
      'getSmartQueryFiles',
      'getSmartQueryTimeLine',
    ].map((name) => [name, capture(name)]),
  );
});

describe('browser filters', () => {
  beforeEach(() => {
    Object.assign(browserFilters, {
      favorite: -1,
      rating: -1,
      culling: -1,
      tags: -1,
      ratingOp: 'gte',
    });
  });

  it('passes files with no active filters', () => {
    expect(passesBrowserFilters({ favorite: false, rating: 0, culling_flag: 0 })).toBe(true);
  });

  it('applies favorite, rating, culling and tag filters', () => {
    browserFilters.favorite = 1;
    expect(passesBrowserFilters({ is_favorite: false })).toBe(false);
    expect(passesBrowserFilters({ is_favorite: true })).toBe(true);
    browserFilters.rating = 2;
    expect(passesBrowserFilters({ is_favorite: true, rating: 1 })).toBe(false);
    expect(passesBrowserFilters({ is_favorite: true, rating: 3 })).toBe(true);
    browserFilters.culling = 1;
    expect(passesBrowserFilters({ is_favorite: true, rating: 3, culling_flag: 1 })).toBe(true);
    browserFilters.tags = 1;
    expect(passesBrowserFilters({ is_favorite: true, rating: 3, culling_flag: 1, has_tags: true })).toBe(true);
    expect(passesBrowserFilters({ is_favorite: true, rating: 3, culling_flag: 1, has_tags: false })).toBe(false);
  });
});

const contentPinia = createPinia();
setActivePinia(contentPinia);

describe('content queries', () => {
  beforeEach(() => {
    setActivePinia(contentPinia);
    queryCalls.length = 0;
    const config = useConfigStore();
    config.main.sidebarIndex = SIDEBAR.ALBUM;
    Object.assign(browserFilters, { favorite: 1, rating: -1, culling: -1, tags: -1, ratingOp: 'gte' });
  });

  it('injects browser filters for normal queries', async () => {
    const queries = useContentQueries(() => false);
    await queries.getQueryFiles({ searchFolder: '/a' }, 0, 0);
    expect(queryCalls[0]).toMatchObject({ name: 'getQueryFiles' });
    expect((queryCalls[0].args[0] as ContentQueryParams).browserFilters).toEqual({
      favorite: 1,
      rating: -1,
      culling: -1,
      tags: -1,
      ratingOp: 'gte',
    });
  });

  it('suppresses filters for smart albums', async () => {
    const config = useConfigStore();
    config.main.sidebarIndex = SIDEBAR.SMART_ALBUM;
    const queries = useContentQueries(() => false);
    await queries.getSmartQueryFiles({ searchText: 'a' }, 0, 0);
    expect((queryCalls[0].args[0] as ContentQueryParams).browserFilters).toEqual({});
  });

  it('suppresses filters while streaming and keeps explicit empty filters', async () => {
    const streaming = useContentQueries(() => true);
    await streaming.getQueryFiles({ searchText: 'x' }, 0, 0);
    expect((queryCalls[0].args[0] as ContentQueryParams).browserFilters).toEqual({});
    const normal = useContentQueries(() => false);
    await normal.getQueryFiles({ browserFilters: {} }, 0, 0);
    expect((queryCalls[1].args[0] as ContentQueryParams).browserFilters).toEqual({});
  });

  it('wraps collection ids and query args', async () => {
    const queries = useContentQueries(() => false);
    await queries.getCollectionFiles(7, { searchText: 'x' }, 1, 2);
    expect(queryCalls[0].name).toBe('getCollectionFiles');
    expect(queryCalls[0].args[0]).toBe(7);
    expect((queryCalls[0].args[1] as ContentQueryParams).browserFilters).toBeTruthy();
  });
});

describe('browser filter counts', () => {
  let scope: EffectScope;
  afterEach(() => scope.stop());
  function fixture(open = true) {
    scope = effectScope();
    const state = reactive({
      source: 'query',
      libraryId: 'one',
      collectionId: null as number | null,
      params: { searchFolder: '/photos', searchFileType: 2 },
    });
    const filters = reactive({ favorite: 1, rating: -1, culling: -1, tags: -1, ratingOp: 'gte' });
    const search = reactive({ matched: 3, baseline: 10 as number | null });
    const count = vi.fn(async (_context: unknown, _params: ContentQueryParams): Promise<number[]> => [4, 100]);
    const opened = ref(open),
      loading = ref(false);
    const context = vi.fn(() => ({ ...state }));
    const result = scope.run(() =>
      useBrowserFilterCounts({
        open: opened,
        loading,
        filters,
        context,
        searchCounts: () => ({ ...search }),
        count,
      }),
    )!;
    return { state, filters, search, count, opened, loading, context, ...result };
  }
  const settle = async () => {
    await nextTick();
    await Promise.resolve();
    await nextTick();
  };

  it('does not read query context or count while closed; opening issues one pair', async () => {
    const f = fixture(false);
    f.filters.rating = 5;
    f.state.params.searchFolder = '/other';
    await settle();
    expect(f.context).not.toHaveBeenCalled();
    expect(f.count).not.toHaveBeenCalled();
    f.opened.value = true;
    await settle();
    expect(f.count).toHaveBeenCalledTimes(2);
    expect(f.count.mock.calls[0][1]).toMatchObject({
      searchFolder: '/other',
      searchFileType: 2,
      browserFilters: { rating: 5 },
    });
    expect(f.count.mock.calls[1][1]).toMatchObject({
      searchFolder: '/other',
      searchFileType: 0,
      browserFilters: { rating: -1 },
    });
  });

  it('ignores result-count updates for normal queries and deduplicates equal query snapshots', async () => {
    const f = fixture();
    await settle();
    f.search.matched = 50;
    f.search.baseline = 100;
    f.state.params = { ...f.state.params };
    await settle();
    expect(f.count).toHaveBeenCalledTimes(2);
    f.filters.rating = 3;
    await settle();
    expect(f.count).toHaveBeenCalledTimes(4);
  });

  it('uses captured search counts with no count IPC', async () => {
    const f = fixture(false);
    f.state.source = 'search';
    f.opened.value = true;
    await settle();
    expect(f.matched.value).toBe(3);
    expect(f.baseline.value).toBe(10);
    f.search.matched = 2;
    await settle();
    expect(f.matched.value).toBe(2);
    expect(f.count).not.toHaveBeenCalled();
  });

  it('invalidates pending results on close, library switch and disposal', async () => {
    const f = fixture(false);
    const pending: ((value: number[]) => void)[] = [];
    f.count.mockImplementation(() => new Promise((resolve) => pending.push(resolve)));
    f.opened.value = true;
    await nextTick();
    f.state.libraryId = 'two';
    await nextTick();
    pending[0]([99]);
    pending[1]([100]);
    await settle();
    expect(f.matched.value).toBeNull();
    pending[2]([2]);
    pending[3]([5]);
    await settle();
    expect(f.matched.value).toBe(2);
    f.filters.rating = 4;
    await nextTick();
    f.opened.value = false;
    await nextTick();
    pending[4]([88]);
    pending[5]([99]);
    await settle();
    expect(f.matched.value).toBeNull();
    f.opened.value = true;
    await nextTick();
    scope.stop();
    pending[6]([66]);
    pending[7]([77]);
    await settle();
    expect(f.matched.value).toBeNull();
  });

  it('pauses counting during reload and refreshes once loading completes', async () => {
    const f = fixture();
    await settle();
    f.loading.value = true;
    await nextTick();
    f.filters.rating = 4;
    await settle();
    expect(f.count).toHaveBeenCalledTimes(2);
    expect(f.baseline.value).toBeNull();
    f.loading.value = false;
    await settle();
    expect(f.count).toHaveBeenCalledTimes(4);
  });

  it('keeps failed counts unknown and retries on the next query change', async () => {
    const f = fixture(false);
    f.count.mockRejectedValueOnce(new Error('IPC unavailable'));
    f.opened.value = true;
    await settle();
    expect(f.baseline.value).toBeNull();
    f.filters.rating = 2;
    await settle();
    expect(f.baseline.value).toBe(4);
  });
});
