import { describe, expect, it } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { defineComponent, h } from 'vue';
import GridView from '@/features/content/components/GridView.vue';
import { mountWithI18n } from '../helpers';

const VirtualScrollStub = defineComponent({
  name: 'VirtualScroll',
  props: { items: { type: Array, default: () => [] } },
  setup(props, { slots }) {
    return () =>
      h(
        'div',
        (props.items as unknown[]).map((item, index) => slots.default?.({ item, index })),
      );
  },
});

const ThumbnailStub = defineComponent({
  name: 'ThumbnailStub',
  props: { file: { type: Object, default: null }, isSelected: Boolean, selectMode: Boolean },
  emits: ['clicked', 'select-toggled'],
  setup(props, { emit }) {
    return () =>
      h('div', [
        h(
          'button',
          {
            class: 'thumb',
            onClick: () => emit('clicked', { shiftKey: false, ctrlKey: false, metaKey: false, altKey: false }),
          },
          String((props.file as { name?: string } | null)?.name || ''),
        ),
        h('button', { class: 'thumb-select', onClick: () => emit('select-toggled', true) }, 'select'),
        h('span', { class: 'selected' }, props.isSelected ? 'selected' : ''),
      ]);
  },
});

const files = Array.from({ length: 8 }, (_, index) => ({
  id: index + 1,
  name: `photo-${index + 1}.jpg`,
  file_path: `/photo-${index + 1}.jpg`,
  file_type: 1,
  isSelected: index === 1,
}));

function mountGrid(overrides: Record<string, unknown> = {}) {
  setActivePinia(createPinia());
  return mountWithI18n(GridView, {
    props: {
      fileList: files,
      selectedItemIndex: 1,
      gridSize: 120,
      contentReady: true,
      ...overrides,
    },
    global: {
      stubs: { VirtualScroll: VirtualScrollStub, Thumbnail: ThumbnailStub },
    },
    attachTo: document.body,
  });
}

describe('Content grid interactions', () => {
  it('renders all rows and forwards thumbnail clicks with the file index', async () => {
    const wrapper = mountGrid();
    const thumbs = wrapper.findAll('.thumb');
    expect(thumbs).toHaveLength(files.length);
    await thumbs[2].trigger('click');
    expect(wrapper.emitted('item-clicked')?.[0]?.[0]).toBe(2);
    expect(wrapper.emitted('item-clicked')?.[0]?.[1]).toMatchObject({ shiftKey: false });
    wrapper.unmount();
  });

  it('forwards checkbox range selection with shift state', async () => {
    const wrapper = mountGrid({ selectMode: true });
    await wrapper.findAll('.thumb-select')[0].trigger('click');
    expect(wrapper.emitted('item-select-toggled')?.[0]).toEqual([0, true]);
    wrapper.unmount();
  });

  it('keeps the active item and multi-selection state visible on thumbnails', () => {
    const wrapper = mountGrid({ selectMode: true });
    const thumbnails = wrapper.findAllComponents(ThumbnailStub);
    expect(thumbnails[1].props('isSelected')).toBe(true);
    expect(thumbnails[0].props('isSelected')).toBe(false);
    wrapper.unmount();
  });
});
