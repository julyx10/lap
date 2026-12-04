import { onScopeDispose } from 'vue';
import { getFileThumbs } from '@/shared/api';
import { getCachedThumbnailDataUrl, getThumbnailDataUrl } from '@/shared/lib/utils';
import { createThumbnailScheduler } from '@/features/media/lib/thumbnailScheduler';

interface Options {
  rows: () => any[];
  range: () => { start: number; end: number };
  visibleCount: () => number;
  thumbnailSize: () => number;
  libraryId: () => string | null;
}

const thumbnailPlaceholder = new URL('@/assets/images/image-file.png', import.meta.url).href;
const isRealFileItem = (item: any) => !!item && !item.isPlaceholder && typeof item.id === 'number';
const isItemRow = (item: any) => item?.type === 'item';

export function useContentThumbnails(options: Options) {
  // Track current thumbnail request to enable cancellation when switching folders
  let currentThumbRequestId = 0;
  let thumbnailRefreshVersion = 0;
  let thumbnailPriorities = new Map<number, number>();
  const checkedThumbnailFiles = new Set<number>();
  let rawThumbnailPolicyRevision = 0;
  const appliedRawThumbnailPolicies = new Set<string>();

  function invalidateRawThumbnailPolicy() {
    rawThumbnailPolicyRevision++;
    appliedRawThumbnailPolicies.clear();
    invalidateThumbnailRequests();
  }
  const thumbnailScheduler = createThumbnailScheduler({
    // Cache-read IPC has a separate budget from backend background generation.
    priority: (task: any) => task.requestId !== currentThumbRequestId ? null
      : thumbnailPriorities.get(Number(task.file.id)) ?? (task.viewportBound ? null : 2),
    loadBatch: (tasks: any[]) => getFileThumbs(tasks.map(({ file }: any) => ({ fileId: file.id })), tasks[0].thumbnailSize, tasks[0].forceRegenerate),
  });

  function invalidateThumbnailRequests() {
    currentThumbRequestId++;
    thumbnailPriorities.clear();
    checkedThumbnailFiles.clear();
    thumbnailScheduler.refresh();
  }

  function refreshThumbnailViewport() {
    const start = Math.max(0, options.range().start);
    const end = options.range().end >= start ? options.range().end
      : start + Math.max(1, options.visibleCount()) - 1;
    const buffer = Math.max(40, Math.min(options.visibleCount(), 120));
    const rows = options.rows();
    const priorities = new Map<number, number>();
    for (let index = Math.max(0, start - buffer); index <= Math.min(rows.length - 1, end + buffer); index++) {
      const row = rows[index];
      const file = isItemRow(row) ? row.file : row;
      if (isRealFileItem(file)) priorities.set(Number(file.id), index >= start && index <= end ? 0 : 1);
    }
    for (const id of checkedThumbnailFiles) { if (!priorities.has(id)) checkedThumbnailFiles.delete(id); }
    thumbnailPriorities = priorities;
    thumbnailScheduler.refresh();
  }

  onScopeDispose(() => {
    currentThumbRequestId++;
    thumbnailScheduler.dispose();
  });
  // All grid loads share one queue with centrally capped batch size and concurrency.
  async function getFileListThumb(files: any[], { bustCache = false, viewportBound = true } = {}) {
    const requestId = currentThumbRequestId;
    const thumbnailSize = options.thumbnailSize();
    const refreshVersion = bustCache ? ++thumbnailRefreshVersion : 0;
    const group = `${requestId}:${thumbnailSize}:${refreshVersion}`;
    refreshThumbnailViewport();

    const candidates = files.filter((file: any) => isRealFileItem(file)
      && (bustCache || !file.thumbnail || file.rawThumbnailStale || !checkedThumbnailFiles.has(Number(file.id)))
      && (!viewportBound || thumbnailPriorities.has(Number(file.id))));
    const load = async (file: any) => {
      // Explicit setting changes survive file-object replacement and album switches.
      const policyKey = Number(file.file_type) === 3 && rawThumbnailPolicyRevision > 0
        ? `${rawThumbnailPolicyRevision}:${options.libraryId()}:${file.id}` : '';
      const forceRegenerate = !!policyKey && !appliedRawThumbnailPolicies.has(policyKey);
      const cached = getCachedThumbnailDataUrl(file.id, thumbnailSize);
      if (!bustCache && !forceRegenerate && cached && checkedThumbnailFiles.has(Number(file.id))) {
        file.thumbnail = cached;
        file.rawThumbnailStale = false;
        return;
      }
      try {
        // group includes the refresh version, keeping forced refreshes independent.
        const batchGroup = forceRegenerate ? `${group}:raw-policy` : group;
        const key = `${batchGroup}:${file.id}:${file.modified_at || 0}`;
        checkedThumbnailFiles.add(Number(file.id));
        if (forceRegenerate) appliedRawThumbnailPolicies.add(policyKey);
        const thumb = await thumbnailScheduler.request(key, batchGroup, {
          file, requestId, thumbnailSize, viewportBound, forceRegenerate,
        });
        if (forceRegenerate && thumb === undefined) appliedRawThumbnailPolicies.delete(policyKey);
        if (!thumb || requestId !== currentThumbRequestId) return;
        if (thumb.error_code === 0) {
          file.thumbnail = getThumbnailDataUrl(thumb, thumbnailPlaceholder, bustCache, thumbnailSize, Number(file.modified_at || 0));
          file.rawThumbnailStale = false;
        } else if (thumb.error_code === 1) {
          file.rawThumbnailStale = false;
          file.thumbnail = thumbnailPlaceholder;
        }
      } catch (error) {
        if (forceRegenerate) appliedRawThumbnailPolicies.delete(policyKey);
        checkedThumbnailFiles.delete(Number(file.id));
        console.error('Error fetching thumbnail:', error);
      }
    };
    // Large explicit refreshes retain offscreen demand, but enqueue just one batch
    // at a time. Visible work can take priority before the next batch is submitted.
    const windowSize = viewportBound ? Math.max(1, candidates.length) : 4;
    for (let start = 0; start < candidates.length; start += windowSize) {
      if (requestId !== currentThumbRequestId) return;
      await Promise.all(candidates.slice(start, start + windowSize).map(load));
    }
  }

  return {
    getFileListThumb,
    refreshThumbnailViewport,
    invalidateThumbnailRequests,
    invalidateRawThumbnailPolicy,
    hasCheckedThumbnail: (id: number) => checkedThumbnailFiles.has(id),
  };
}
