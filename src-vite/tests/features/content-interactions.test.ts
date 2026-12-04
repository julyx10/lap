import { describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { defineComponent, h } from 'vue';
import { flushPromises, shallowMount } from '@vue/test-utils';
import Content from '@/features/content/Content.vue';
import { useConfigStore } from '@/stores/configStore';
import { useLibraryStore } from '@/stores/libraryStore';
import { testI18n } from '../helpers';
import { getQueryFiles } from '@/shared/api';

const GridViewStub = defineComponent({
  name: 'GridView',
  setup() {
    return () => h('div', { class: 'grid-view-stub' });
  },
  methods: {
    scrollToPosition() {},
    getScrollTop() {
      return 0;
    },
    getColumnCount() {
      return 2;
    },
    getNextItemIndex() {
      return -1;
    },
    scrollToItem() {},
    centerItem() {},
    refreshLayout() {},
  },
});

const files = Array.from({ length: 4 }, (_, index) => ({
  id: index + 1,
  name: `photo-${index + 1}.jpg`,
  file_path: `/photo-${index + 1}.jpg`,
  file_type: 1,
  size: 10,
  isSelected: false,
}));

vi.mock('@/shared/api', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/shared/api')>();
  return {
    ...actual,
    getAppConfig: vi.fn(async () => ({ last_selected_item_index: -1 })),
    getQueryFiles: vi.fn(async () => files),
    getQueryCountAndSum: vi.fn(async () => [files.length, 40]),
    getQueryFileIds: vi.fn(async () => files.map((file) => file.id)),
    getQueryTimeLine: vi.fn(async () => []),
    getFileThumbs: vi.fn(async () => []),
    getFileThumb: vi.fn(async () => null),
    getFileThumbById: vi.fn(async () => null),
    getAllAlbums: vi.fn(async () => []),
    getAllAlbumFolders: vi.fn(async () => []),
    getAllAlbumFoldersIncludingExcluded: vi.fn(async () => []),
    listCollections: vi.fn(async () => []),
  };
});

async function mountContent() {
  setActivePinia(createPinia());
  const config = useConfigStore();
  const library = useLibraryStore();
  config.main.sidebarIndex = 0;
  library.album.id = 0;
  const wrapper = shallowMount(Content, {
    props: { titlebar: 'Library', libraryEmpty: false },
    global: { plugins: [testI18n], stubs: { GridView: GridViewStub } },
  });
  await flushPromises();
  // The sidebar watcher drives the initial query in the real app.
  config.search.sortType = (config.search.sortType || 0) + 1;
  await new Promise((resolve) => setTimeout(resolve, 50));
  await flushPromises();
  return { wrapper, config, library };
}

describe('Content component interactions', () => {
  it('selects all loaded files and exposes the count to the selection bar', async () => {
    const { wrapper } = await mountContent();
    await wrapper.vm.selectAll();
    await flushPromises();
    const bar = wrapper.findComponent({ name: 'ContentSelectionBar' });
    expect(bar.exists()).toBe(true);
    expect(bar.props('count')).toBe(files.length);
    wrapper.unmount();
  });

  it('clears selection through the grid select-none event', async () => {
    const { wrapper } = await mountContent();
    await wrapper.vm.selectAll();
    await flushPromises();
    wrapper.vm.selectNone();
    await flushPromises();
    expect(wrapper.findComponent({ name: 'ContentSelectionBar' }).props('count')).toBe(0);
    wrapper.unmount();
  });
});
