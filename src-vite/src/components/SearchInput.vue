<template>
  <div ref="root" class="px-2 flex h-8 shrink-0 items-center rounded-box border border-base-content/20 bg-base-100 focus-within:border-primary focus-within:ring-1 focus-within:ring-inset focus-within:ring-primary transition-colors"
    :class="{ 'opacity-50': disabled }" @click.self="focus">
    <IconSearch class="size-4 shrink-0 text-base-content/50" @click="focus" />
    <input ref="input" v-model="model" type="text" :disabled="disabled" :maxlength="maxlength"
      :placeholder="placeholder" :aria-label="placeholder"
      class="w-full min-w-0 px-2 py-1 bg-transparent text-sm border-none focus:ring-0 focus:outline-none"
      @focus="onFocus" @blur="onBlur" @keydown="onKeyDown" />
    <span v-if="loading" class="loading loading-spinner loading-xs mr-2 text-base-content/30" />
    <button v-if="model" type="button" :disabled="disabled" :title="$t('menu.tag.clear_search')"
      :aria-label="$t('menu.tag.clear_search')"
      class="shrink-0 cursor-pointer text-base-content/70 hover:text-base-content disabled:cursor-default"
      @pointerdown.prevent="onClearPress" @click="onClearClick">
      <IconClose class="size-4" />
    </button>
    <div v-if="$slots.actions" class="ml-1 flex shrink-0 items-center">
      <slot name="actions" />
    </div>
  </div>
</template>

<script setup lang="ts">
import { onBeforeUnmount, ref } from 'vue';
import { IconClose, IconSearch } from '@/common/icons';

const props = withDefaults(defineProps<{ placeholder: string; disabled?: boolean; loading?: boolean; maxlength?: number }>(), {
  disabled: false, loading: false,
});
const model = defineModel<string>({ required: true });
const emit = defineEmits<{
  keydown: [event: KeyboardEvent];
  escape: [event: KeyboardEvent];
  focus: [event: FocusEvent];
  blur: [event: FocusEvent];
}>();
const input = ref<HTMLInputElement | null>(null);
const root = ref<HTMLElement | null>(null);

function focus() { input.value?.focus(); }
function blur() { input.value?.blur(); }
function clear() {
  if (props.disabled) return;
  model.value = '';
  focus();
}
function blurOnOutsidePress(event: PointerEvent) {
  if (event.target instanceof Node && !root.value?.contains(event.target)) blur();
}
function listenForOutsidePress() {
  document.addEventListener('pointerdown', blurOnOutsidePress, true);
}
function stopListeningForOutsidePress() {
  document.removeEventListener('pointerdown', blurOnOutsidePress, true);
}
function onFocus(event: FocusEvent) {
  listenForOutsidePress();
  emit('focus', event);
}
function onBlur(event: FocusEvent) {
  stopListeningForOutsidePress();
  emit('blur', event);
}
onBeforeUnmount(stopListeningForOutsidePress);
function onClearPress(event: PointerEvent) { if (event.button === 0) clear(); }
function onClearClick(event: MouseEvent) { if (event.detail === 0) clear(); }
function onKeyDown(event: KeyboardEvent) {
  if (event.isComposing) return;
  if (event.key === 'Escape' && model.value) {
    event.preventDefault();
    event.stopPropagation();
    clear();
    return;
  }
  emit('keydown', event);
  if (event.key === 'Escape' && !event.defaultPrevented) emit('escape', event);
}
defineExpose({ input, focus, blur, clear });
</script>
