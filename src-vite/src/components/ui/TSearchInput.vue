<template>
  <div
    class="group flex h-8 min-w-0 items-center rounded-box border border-line/10 bg-surface/40 transition-colors focus-within:border-2 focus-within:border-brand!"
    :class="[disabled ? 'opacity-50' : '', hovered && !disabled ? 'border-line/30' : '']"
    @pointerenter="hovered = true"
    @pointerleave="hovered = false"
    @click="focus"
  >
    <IconSearch class="ml-2 h-4 w-4 shrink-0 t-text-muted group-focus-within:text-brand/70" />
    <input
      ref="inputRef"
      v-bind="$attrs"
      type="text"
      :value="modelValue"
      :disabled="disabled"
      :placeholder="placeholder"
      :aria-label="ariaLabel || placeholder"
      class="w-full min-w-0 border-none bg-transparent px-2 text-sm t-placeholder-muted focus:outline-none focus:ring-0 disabled:opacity-50"
      @input="update"
      @focus="emit('focus', $event)"
      @blur="emit('blur', $event)"
      @keydown.esc.prevent.stop="clear"
    />
    <span v-if="loading" class="loading loading-spinner loading-xs mr-2 t-text-muted"></span>
    <button
      v-if="modelValue"
      type="button"
      class="mr-1 cursor-pointer rounded-box p-1 t-text-muted t-text-hover disabled:cursor-default disabled:opacity-30"
      :disabled="disabled"
      :aria-label="$t('menu.tag.clear_search')"
      @click="clear"
    >
      <IconClose class="h-4 w-4" />
    </button>
    <slot name="trailing" />
  </div>
</template>

<script setup lang="ts">
import { ref } from 'vue';
import { IconClose, IconSearch } from '@/shared/lib/icons';

defineOptions({ inheritAttrs: false });

withDefaults(defineProps<{
  modelValue?: string;
  placeholder?: string;
  ariaLabel?: string;
  disabled?: boolean;
  loading?: boolean;
}>(), {
  modelValue: '',
  placeholder: '',
  ariaLabel: '',
  disabled: false,
  loading: false,
});

const emit = defineEmits<{
  'update:modelValue': [value: string];
  clear: [];
  focus: [event: FocusEvent];
  blur: [event: FocusEvent];
}>();

const inputRef = ref<HTMLInputElement | null>(null);
const hovered = ref(false);

function update(event: Event) {
  emit('update:modelValue', (event.target as HTMLInputElement).value);
}

function clear() {
  emit('update:modelValue', '');
  emit('clear');
  inputRef.value?.focus();
}

function focus() {
  inputRef.value?.focus();
}

function isFocused() {
  return document.activeElement === inputRef.value;
}

function blur() {
  inputRef.value?.blur();
}

defineExpose({ focus, blur, isFocused });
</script>
