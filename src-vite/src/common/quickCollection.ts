import { ref, watch } from 'vue';
import { emit as tauriEmit, listen as tauriListen } from '@tauri-apps/api/event';
import {
  addFilesToCollection,
  getCollectionFileIds,
  getCollectionSelectionCounts,
  getFileCollections,
  listCollections,
  removeFilesFromCollection,
} from '@/common/api';
import { libConfig } from '@/common/config';
import { fileInfoRevision } from '@/common/fileInfoRefresh';

export const quickCollectionFileIds = ref<Set<number>>(new Set());

let refreshSeq = 0;
let listenerInitialized = false;

export async function refreshQuickCollectionFileIds() {
  const seq = ++refreshSeq;
  const quickId = Number(libConfig.collection.quickCollectionId || 0);
  if (quickId <= 0) {
    quickCollectionFileIds.value = new Set();
    return;
  }
  const ids = await getCollectionFileIds(quickId);
  if (seq !== refreshSeq) return;
  quickCollectionFileIds.value = new Set(
    Array.isArray(ids) ? ids.map(Number).filter((id) => id > 0) : [],
  );
}

export function ensureQuickCollectionTracking() {
  if (listenerInitialized) return;
  listenerInitialized = true;
  watch(
    () => [libConfig._libraryId, libConfig.collection.quickCollectionId] as const,
    () => {
      void refreshQuickCollectionFileIds();
    },
    { immediate: true },
  );
  void tauriListen('refresh-collections', () => {
    void refreshQuickCollectionFileIds();
  });
}

export type QuickCollectionToggleResult = {
  action: 'added' | 'removed' | 'unset';
  collectionId?: number;
  collectionName?: string;
  hasCollectionsById?: Record<number, boolean>;
};

export async function toggleFilesInQuickCollection(
  fileIds: number[],
  t: (key: string, params?: Record<string, any>) => string,
  toast: { success: (msg: string) => void; info?: (msg: string) => void; warning?: (msg: string) => void },
): Promise<QuickCollectionToggleResult> {
  const uniqueIds = Array.from(new Set(fileIds.map(Number).filter((id) => id > 0)));
  if (!uniqueIds.length) return { action: 'unset' };

  const quickId = Number(libConfig.collection.quickCollectionId || 0);
  if (quickId <= 0) {
    (toast.info ?? toast.warning ?? toast.success)(t('collection.quick_not_set'));
    return { action: 'unset' };
  }

  const collections = await listCollections();
  const target = Array.isArray(collections)
    ? collections.find((item: any) => Number(item?.id) === quickId)
    : null;
  if (!target) {
    libConfig.collection.quickCollectionId = null;
    (toast.info ?? toast.warning ?? toast.success)(t('collection.quick_not_set'));
    return { action: 'unset' };
  }

  const counts = await getCollectionSelectionCounts(uniqueIds);
  const existingCount = Array.isArray(counts)
    ? Number(counts.find((row: any) => Number(row?.collection_id) === quickId)?.count || 0)
    : Number(counts?.[quickId] ?? counts?.[String(quickId)] ?? 0);
  const isRemoving = existingCount >= uniqueIds.length;

  let hasCollectionsById: Record<number, boolean> | undefined;
  if (isRemoving) {
    await removeFilesFromCollection(quickId, uniqueIds);
    const next = new Set(quickCollectionFileIds.value);
    for (const id of uniqueIds) next.delete(id);
    quickCollectionFileIds.value = next;
    if (uniqueIds.length <= 50) {
      const entries = await Promise.all(
        uniqueIds.map(async (id) => {
          const cols = await getFileCollections(id);
          return [id, Array.isArray(cols) && cols.length > 0] as const;
        }),
      );
      hasCollectionsById = Object.fromEntries(entries);
    }
    toast.success(
      uniqueIds.length === 1
        ? t('collection.quick_removed', { name: target.name })
        : t('collection.quick_removed_many', { count: uniqueIds.length, name: target.name }),
    );
  } else {
    await addFilesToCollection(quickId, uniqueIds);
    const next = new Set(quickCollectionFileIds.value);
    for (const id of uniqueIds) next.add(id);
    quickCollectionFileIds.value = next;
    hasCollectionsById = Object.fromEntries(uniqueIds.map((id) => [id, true]));
    toast.success(
      uniqueIds.length === 1
        ? t('collection.quick_added', { name: target.name })
        : t('collection.quick_added_many', { count: uniqueIds.length, name: target.name }),
    );
  }

  fileInfoRevision.value += 1;
  await tauriEmit('refresh-collections');
  return {
    action: isRemoving ? 'removed' : 'added',
    collectionId: quickId,
    collectionName: target.name,
    hasCollectionsById,
  };
}
