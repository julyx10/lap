import { ref, watch, onScopeDispose, type Ref } from 'vue';
import { listen } from '@tauri-apps/api/event';
import { getAlbum } from '@/common/api';
import { libConfig } from '@/common/config';

const albumPathCache = new Map<string, string>();

/**
 * Resolve the root path of an album for breadcrumb-style paths.
 * FileInfo loads it eagerly; the thumbnail tooltip loads it only when hovered.
 */
export function useAlbumRootPath(
  albumId: Ref<number | null | undefined>,
  options: { immediate?: boolean } = {},
) {
  const albumRootPath = ref('');
  let requestSeq = 0;

  async function load() {
    const id = Number(albumId.value || 0);
    const request = ++requestSeq;
    albumRootPath.value = '';
    if (!id) return;

    const key = `${libConfig._libraryId}:${id}`;
    const cached = albumPathCache.get(key);
    if (cached !== undefined) {
      albumRootPath.value = cached;
      return;
    }

    const album = await getAlbum(id).catch(() => null);
    if (request !== requestSeq || Number(albumId.value || 0) !== id) return;
    const path = String(album?.path || '');
    // Do not cache a failed/empty lookup; a later load may succeed.
    if (path) albumPathCache.set(key, path);
    albumRootPath.value = path;
  }

  let disposed = false;
  let unlisten: (() => void) | undefined;
  void listen<{ libraryId?: string; albums?: { id: number; path: string }[] } | undefined>('albums-refreshed', ({ payload }) => {
    // Some refreshes (for example, removing an album) omit the payload.
    if (!payload) return;
    if (payload.libraryId && payload.libraryId !== libConfig._libraryId) return;
    for (const album of payload.albums || []) {
      if (!album.path) continue;
      albumPathCache.set(`${libConfig._libraryId}:${album.id}`, album.path);
      if (Number(albumId.value) === album.id) { ++requestSeq; albumRootPath.value = album.path; }
    }
  }).then(stop => { if (disposed) stop(); else unlisten = stop; }).catch(console.error);
  onScopeDispose(() => { disposed = true; ++requestSeq; unlisten?.(); });

  if (options.immediate !== false) watch(albumId, load, { immediate: true });
  return { albumRootPath, load };
}
