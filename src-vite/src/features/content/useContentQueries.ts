import { config } from '@/app/config';
import { browserFilters, type BrowserFilterState } from '@/features/content/lib/browserFilters';
import { SIDEBAR } from '@/shared/lib/constants';
import {
  getCollectionCountAndSum as apiGetCollectionCountAndSum,
  getCollectionFiles as apiGetCollectionFiles,
  getCollectionGroupFileIds as apiGetCollectionGroupFileIds,
  getCollectionGroupedQueryRows as apiGetCollectionGroupedQueryRows,
  getCollectionQueryFileIds as apiGetCollectionQueryFileIds,
  getGroupedFilePosition as apiGetGroupedFilePosition,
  getGroupedQueryRows as apiGetGroupedQueryRows,
  getGroupFileIds as apiGetGroupFileIds,
  getQueryCountAndSum as apiGetQueryCountAndSum,
  getQueryFileIds as apiGetQueryFileIds,
  getQueryFilePosition as apiGetQueryFilePosition,
  getQueryFiles as apiGetQueryFiles,
  getQueryTimeLine as apiGetQueryTimeLine,
  getSmartGroupedQueryRows as apiGetSmartGroupedQueryRows,
  getSmartGroupFileIds as apiGetSmartGroupFileIds,
  getSmartQueryCountAndSum as apiGetSmartQueryCountAndSum,
  getSmartQueryFileIds as apiGetSmartQueryFileIds,
  getSmartQueryFilePosition as apiGetSmartQueryFilePosition,
  getSmartQueryFiles as apiGetSmartQueryFiles,
  getSmartQueryTimeLine as apiGetSmartQueryTimeLine,
} from '@/shared/api';

export interface ContentQueryParams {
  searchFileType?: number;
  sortType?: number;
  sortOrder?: number;
  randomSeed?: number;
  searchFileName?: string;
  searchAllSubfolders?: string;
  searchFolder?: string;
  addedSince?: number;
  startDate?: number;
  endDate?: number;
  calendarSort?: number;
  folderSort?: number;
  categorySort?: number;
  make?: string;
  model?: string;
  lensMake?: string;
  lensModel?: string;
  locationCc?: string | null;
  locationDepth?: number;
  locationAdmin1?: string;
  locationName?: string;
  isFavorite?: boolean;
  rating?: number;
  cullingFlag?: number;
  tagId?: number;
  tagFilter?: { ids: number[]; any: boolean } | null;
  personId?: number;
  gpsMinLat?: number | null;
  gpsMaxLat?: number | null;
  gpsMinLon?: number | null;
  gpsMaxLon?: number | null;
  browserFilters?: Partial<BrowserFilterState> | null;
  [predicate: string]: unknown;
}

export function useContentQueries(isScanStreaming: () => boolean) {
  function browserQuery(params: ContentQueryParams) {
    const suppressFilters = config.main.sidebarIndex === SIDEBAR.SMART_ALBUM || isScanStreaming();
    const activeFilters = suppressFilters ? {} : { ...browserFilters };
    return { ...params, browserFilters: params?.browserFilters ?? activeFilters };
  }

  return {
    getSmartQueryCountAndSum: (params: ContentQueryParams) => apiGetSmartQueryCountAndSum(browserQuery(params)),
    getSmartQueryTimeLine: (params: ContentQueryParams) => apiGetSmartQueryTimeLine(browserQuery(params)),
    getSmartQueryFiles: (params: ContentQueryParams, offset: number, limit: number) => apiGetSmartQueryFiles(browserQuery(params), offset, limit),
    getSmartGroupedQueryRows: (params: ContentQueryParams, offset: number, limit: number) => apiGetSmartGroupedQueryRows(browserQuery(params), offset, limit),
    getSmartGroupFileIds: (params: ContentQueryParams, groupId: string) => apiGetSmartGroupFileIds(browserQuery(params), groupId),
    getSmartQueryFileIds: (params: ContentQueryParams) => apiGetSmartQueryFileIds(browserQuery(params)),
    getSmartQueryFilePosition: (params: ContentQueryParams, fileId: number) => apiGetSmartQueryFilePosition(browserQuery(params), fileId),
    getQueryCountAndSum: (params: ContentQueryParams) => apiGetQueryCountAndSum(browserQuery(params)),
    getQueryTimeLine: (params: ContentQueryParams) => apiGetQueryTimeLine(browserQuery(params)),
    getQueryFiles: (params: ContentQueryParams, offset: number, limit: number) => apiGetQueryFiles(browserQuery(params), offset, limit),
    getGroupedQueryRows: (params: ContentQueryParams, offset: number, limit: number) => apiGetGroupedQueryRows(browserQuery(params), offset, limit),
    getGroupedFilePosition: (params: ContentQueryParams, fileId: number) => apiGetGroupedFilePosition(browserQuery(params), fileId),
    getGroupFileIds: (params: ContentQueryParams, groupId: string) => apiGetGroupFileIds(browserQuery(params), groupId),
    getQueryFileIds: (params: ContentQueryParams) => apiGetQueryFileIds(browserQuery(params)),
    getQueryFilePosition: (params: ContentQueryParams, fileId: number) => apiGetQueryFilePosition(browserQuery(params), fileId),
    getCollectionCountAndSum: (id: number, params: ContentQueryParams) => apiGetCollectionCountAndSum(id, browserQuery(params)),
    getCollectionFiles: (id: number, params: ContentQueryParams, offset: number, limit: number) => apiGetCollectionFiles(id, browserQuery(params), offset, limit),
    getCollectionGroupedQueryRows: (id: number, params: ContentQueryParams, offset: number, limit: number) => apiGetCollectionGroupedQueryRows(id, browserQuery(params), offset, limit),
    getCollectionGroupFileIds: (id: number, params: ContentQueryParams, groupId: string) => apiGetCollectionGroupFileIds(id, browserQuery(params), groupId),
    getCollectionQueryFileIds: (id: number, params: ContentQueryParams) => apiGetCollectionQueryFileIds(id, browserQuery(params)),
  };
}
