import { describe, expect, it } from 'vitest';
import { nextTick } from 'vue';
import TSearchInput from '@/components/ui/TSearchInput.vue';
import TListRow from '@/components/ui/TListRow.vue';
import TPanelHeader from '@/components/ui/TPanelHeader.vue';
import TSection from '@/components/ui/TSection.vue';
import TDialogActions from '@/components/ui/TDialogActions.vue';
import { mountWithI18n } from '../helpers';

describe('TSearchInput', () => {
  it('emits updates and exposes input attrs', async () => {
    const wrapper = mountWithI18n(TSearchInput, {
      props: { modelValue: '', placeholder: 'Search' },
      attrs: { maxlength: '20' },
    });
    const input = wrapper.get('input');
    expect(input.attributes('placeholder')).toBe('Search');
    expect(input.attributes('maxlength')).toBe('20');
    await input.setValue('hello');
    expect(wrapper.emitted('update:modelValue')?.[0]).toEqual(['hello']);
  });

  it('clears on escape and button click', async () => {
    const wrapper = mountWithI18n(TSearchInput, { props: { modelValue: 'abc' } });
    const input = wrapper.get('input');
    await input.trigger('keydown', { key: 'Escape' });
    expect(wrapper.emitted('update:modelValue')?.[0]).toEqual(['']);
    expect(wrapper.emitted('clear')).toHaveLength(1);
    await wrapper.get('button').trigger('click');
    expect(wrapper.emitted('clear')).toHaveLength(2);
  });

  it('does not clear when disabled', async () => {
    const wrapper = mountWithI18n(TSearchInput, { props: { modelValue: 'abc', disabled: true } });
    expect(wrapper.get('input').attributes('disabled')).toBeDefined();
    expect(wrapper.get('button').attributes('disabled')).toBeDefined();
  });

  it('focuses the input when the container is clicked', async () => {
    const wrapper = mountWithI18n(TSearchInput, { props: { modelValue: '' }, attachTo: document.body });
    await wrapper.get('div.group').trigger('click');
    expect(document.activeElement).toBe(wrapper.get('input').element);
  });
});

describe('TListRow', () => {
  it('applies density, selection and root element', async () => {
    const wrapper = mountWithI18n(TListRow, {
      props: { as: 'button', density: 'compact', selected: true, bordered: false },
      slots: { default: 'Row' },
    });
    const root = wrapper.get('button');
    expect(root.classes()).toContain('t-list-row');
    expect(root.classes()).toContain('t-list-row-compact');
    expect(root.classes()).toContain('t-list-row-selected');
    expect(root.classes()).not.toContain('t-list-row-bordered');
  });

  it('uses hover styling when not selected', () => {
    const wrapper = mountWithI18n(TListRow, { slots: { default: 'Row' } });
    expect(wrapper.classes()).toContain('t-list-row-hover');
  });
});

describe('layout primitives', () => {
  it('TPanelHeader renders title and actions slots', () => {
    const wrapper = mountWithI18n(TPanelHeader, {
      slots: { title: '<span>Title</span>', actions: '<button>Action</button>' },
    });
    expect(wrapper.text()).toContain('Title');
    expect(wrapper.get('button').text()).toBe('Action');
  });

  it('TSection can render as div', () => {
    const wrapper = mountWithI18n(TSection, { props: { as: 'div' }, slots: { default: 'Body' } });
    expect(wrapper.element.tagName).toBe('DIV');
    expect(wrapper.classes()).toContain('t-section');
    expect(wrapper.text()).toBe('Body');
  });

  it('TDialogActions aligns actions at the end', () => {
    const wrapper = mountWithI18n(TDialogActions, { slots: { default: '<button>OK</button>' } });
    expect(wrapper.classes()).toContain('justify-end');
    expect(wrapper.get('button').text()).toBe('OK');
  });
});
