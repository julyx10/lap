import { describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { shallowMount } from '@vue/test-utils';
import FileInfo from '@/features/file-info/FileInfo.vue';
import { testI18n } from '../helpers';

vi.mock('@/shared/api', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/shared/api')>();
  return {
    ...actual,
    getTagsForFile: vi.fn(async () => []),
    getFileCollections: vi.fn(async () => []),
    getFacesForFile: vi.fn(async () => []),
    getMotionPhotoVideoPath: vi.fn(async () => ''),
  };
});

const file = {
  id: 42,
  name: 'sunset.jpg',
  file_path: '/photos/sunset.jpg',
  file_type: 1,
  size: 2048,
  width: 4000,
  height: 3000,
  taken_at: 1700000000,
  e_make: 'Canon',
  e_model: 'EOS R5',
  e_lens_model: 'RF 24-70mm F2.8',
  rating: 4,
  is_favorite: true,
  culling_flag: 1,
};

describe('FileInfo populated state', () => {
  it('renders the selected file identity and camera metadata', () => {
    setActivePinia(createPinia());
    const wrapper = shallowMount(FileInfo, {
      props: { fileInfo: file },
      global: { plugins: [testI18n] },
    });
    expect(wrapper.text()).toContain('sunset.jpg');
    expect(wrapper.text()).toContain('Canon EOS R5');
    expect(wrapper.text()).toContain('RF 24-70mm F2.8');
    wrapper.unmount();
  });
});
