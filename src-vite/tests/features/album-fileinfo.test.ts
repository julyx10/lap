import { describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { flushPromises } from '@vue/test-utils';
import AlbumList from '@/features/albums/AlbumList.vue';
import FileInfo from '@/features/file-info/FileInfo.vue';
import { mountWithI18n } from '../helpers';

const albumsResult = vi.hoisted(() => ({ value: [] as Array<Record<string, unknown>> }));

vi.mock('@/shared/api', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/shared/api')>();
  return {
    ...actual,
    getAllAlbums: vi.fn(async () => albumsResult.value),
    getAllAlbumFolders: vi.fn(async () => []),
    getAlbumVisibleCounts: vi.fn(async () => ({})),
  };
});

describe('AlbumList empty state', () => {
  it('renders an empty library message after loading', async () => {
    albumsResult.value = [];
    setActivePinia(createPinia());
    const wrapper = mountWithI18n(AlbumList, {
      props: { titlebar: 'Albums', selectionSource: 'album' },
    });
    await flushPromises();
    expect(wrapper.text()).toContain('No albums found');
    expect(wrapper.find('.sidebar-empty').exists()).toBe(true);
    wrapper.unmount();
  });

  it('renders album rows from the catalog', async () => {
    albumsResult.value = [
      {
        id: 7,
        name: 'Travel',
        path: '/photos/travel',
        count: 2,
        is_accessible: true,
        is_expanded: false,
      },
    ];
    setActivePinia(createPinia());
    const wrapper = mountWithI18n(AlbumList, {
      props: { titlebar: 'Albums', selectionSource: 'album' },
    });
    await flushPromises();
    expect(wrapper.text()).toContain('Travel');
    expect(wrapper.text()).toContain('1');
    wrapper.unmount();
  });
});

describe('FileInfo empty state', () => {
  it('renders the empty selection hint and keeps the panel mounted', () => {
    setActivePinia(createPinia());
    const wrapper = mountWithI18n(FileInfo, { props: { empty: true } });
    expect(wrapper.text()).toContain('No item selected');
    expect(wrapper.text()).toContain('Select an item to view its details and metadata.');
    wrapper.unmount();
  });
});
