import { describe, expect, it } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { shallowMount } from '@vue/test-utils';
import SettingsAbout from '@/features/settings/SettingsAbout.vue';
import DedupSettings from '@/features/dedup/DedupSettings.vue';
import { testI18n } from '../helpers';

describe('SettingsAbout', () => {
  it('renders package information and repository links', () => {
    const wrapper = shallowMount(SettingsAbout, { global: { plugins: [testI18n] } });
    expect(wrapper.text()).toContain('Lap');
    expect(wrapper.text()).toContain('GitHub');
    expect(wrapper.find('a[href*="github.com"]').exists()).toBe(true);
    wrapper.unmount();
  });
});

describe('DedupSettings', () => {
  it('renders keep-rule controls without preferred folders', async () => {
    setActivePinia(createPinia());
    const wrapper = shallowMount(DedupSettings, {
      global: {
        plugins: [testI18n],
        config: { renderStubDefaultSlot: true },
        stubs: {
          ModalDialog: { props: ['title'], template: '<div><h1>{{ title }}</h1><slot /></div>' },
        },
      },
    });
    expect(wrapper.text()).toContain('Keep rules');
    wrapper.unmount();
  });
});
