import { createI18n } from 'vue-i18n';
import { mount, type MountingOptions } from '@vue/test-utils';
import type { Component } from 'vue';

const i18n = createI18n({
  legacy: false,
  locale: 'en',
  fallbackLocale: 'en',
  messages: {
    en: {
      'menu.tag.clear_search': 'Clear search',
    },
  },
});

export function mountWithI18n(component: Component, options: MountingOptions<any> = {}) {
  return mount(component, {
    ...options,
    global: {
      ...options.global,
      plugins: [i18n, ...(options.global?.plugins || [])],
    },
  });
}
