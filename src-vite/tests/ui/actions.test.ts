import { describe, expect, it } from 'vitest';
import { nextTick } from 'vue';
import TButton from '@/components/ui/TButton.vue';
import PanelActionButton from '@/components/ui/PanelActionButton.vue';
import ModalDialog from '@/components/ui/ModalDialog.vue';
import { mountWithI18n } from '../helpers';
import { IconClose } from '@/shared/lib/icons';

describe('TButton', () => {
  it('emits click and supports keyboard activation', async () => {
    const wrapper = mountWithI18n(TButton, { props: { text: 'Run' } });
    const button = wrapper.get('[role="button"]');
    await button.trigger('click');
    await button.trigger('keydown', { key: 'Enter' });
    expect(wrapper.emitted('click')).toHaveLength(2);
    expect(wrapper.text()).toContain('Run');
  });

  it('does not emit when disabled and is not tabbable', async () => {
    const wrapper = mountWithI18n(TButton, { props: { text: 'Run', disabled: true } });
    const button = wrapper.get('[role="button"]');
    await button.trigger('click');
    expect(wrapper.emitted('click')).toBeUndefined();
    expect(button.attributes('tabindex')).toBe('-1');
    expect(button.attributes('aria-disabled')).toBe('true');
  });
});

describe('PanelActionButton', () => {
  it('emits click and forwards disabled state', async () => {
    const wrapper = mountWithI18n(PanelActionButton, { slots: { default: 'Action' } });
    await wrapper.get('button').trigger('click');
    expect(wrapper.emitted('click')).toHaveLength(1);
    const disabled = mountWithI18n(PanelActionButton, { props: { disabled: true } });
    await disabled.get('button').trigger('click');
    expect(disabled.emitted('click')).toBeUndefined();
    expect(disabled.get('button').attributes('disabled')).toBeDefined();
  });
});

describe('ModalDialog', () => {
  it('renders a dialog and emits cancel from the close button', async () => {
    const wrapper = mountWithI18n(ModalDialog, {
      props: { title: 'Dialog', hideClose: false },
      slots: { default: 'Body' },
      attachTo: document.body,
    });
    await nextTick();
    const dialog = document.body.querySelector('[role="dialog"]');
    expect(dialog).toBeTruthy();
    expect(dialog?.textContent).toContain('Dialog');
    expect(dialog?.textContent).toContain('Body');
    const buttons = document.body.querySelectorAll('[role="button"]');
    buttons[buttons.length - 1]?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    await nextTick();
    expect(wrapper.emitted('cancel')).toHaveLength(1);
    wrapper.unmount();
  });

  it('can hide the close button', async () => {
    const wrapper = mountWithI18n(ModalDialog, {
      props: { title: 'Dialog', hideClose: true },
      slots: { default: 'Body' },
      attachTo: document.body,
    });
    await nextTick();
    expect(document.body.querySelector('[role="dialog"]')).toBeTruthy();
    expect(document.body.querySelectorAll('[role="button"]')).toHaveLength(0);
    wrapper.unmount();
  });
});
