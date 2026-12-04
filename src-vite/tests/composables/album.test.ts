import { describe, expect, it, vi } from 'vitest';
import { nextTick, ref } from 'vue';
import { createPinia, setActivePinia } from 'pinia';
import { useAlbumRootPath } from '@/composables/useAlbumRootPath';
import {
  clearFolderFileCounts,
  getCountedFolderPaths,
  getFolderFileCount,
  setFolderFileCount,
} from '@/composables/useAlbumSelection';

const getAlbum = vi.fn();
vi.mock('@/shared/api', () => ({ getAlbum: (...args: any[]) => getAlbum(...args) }));

describe('useAlbumRootPath', () => {
  it('loads and caches an album path', async () => {
    setActivePinia(createPinia());
    getAlbum.mockResolvedValue({ id: 1, path: '/album' });
    const id = ref<number | null>(1);
    const { albumRootPath, load } = useAlbumRootPath(id, { immediate: false });
    await load();
    expect(albumRootPath.value).toBe('/album');
    await load();
    expect(getAlbum).toHaveBeenCalledTimes(1);
  });

  it('clears for missing album and does not cache empty results', async () => {
    setActivePinia(createPinia());
    getAlbum.mockResolvedValue({ id: 2, path: '' });
    const id = ref<number | null>(2);
    const { albumRootPath, load } = useAlbumRootPath(id);
    await load();
    expect(albumRootPath.value).toBe('');
    id.value = null;
    await load();
    expect(albumRootPath.value).toBe('');
  });
});

describe('folder file counts', () => {
  it('sets, gets, lists and clears counts', () => {
    clearFolderFileCounts();
    setFolderFileCount('/a', 3);
    setFolderFileCount('/b', 5);
    expect(getFolderFileCount('/a')).toBe(3);
    expect(getFolderFileCount('/missing')).toBe(0);
    expect(getCountedFolderPaths().sort()).toEqual(['/a', '/b']);
    clearFolderFileCounts();
    expect(getCountedFolderPaths()).toEqual([]);
  });
});
