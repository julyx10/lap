<template>
  <button
    type="button"
    class="inline-flex min-h-0 items-center gap-1 rounded-box transition-colors focus-visible:outline-2 focus-visible:outline-brand disabled:pointer-events-none"
    :class="[sizeClass, buttonClass]"
    :disabled="disabled"
    @click="emit('click', $event)"
  >
    <component
      v-if="icon"
      :is="icon"
      :class="iconClass"
    />
    <span class="whitespace-nowrap">
      <slot />
    </span>
  </button>
</template>

<script setup lang="ts">
import { computed, type Component } from 'vue';

const props = withDefaults(defineProps<{
  icon?: Component;
  disabled?: boolean;
  danger?: boolean;
  primary?: boolean;
  selected?: boolean;
  size?: 'default' | 'small';
}>(), {
  disabled: false,
  danger: false,
  primary: false,
  selected: false,
  size: 'default',
});

const emit = defineEmits<{
  click: [event: MouseEvent];
}>();

const sizeClass = computed(() => props.size === 'small'
  ? 'h-6 px-1.5 text-xs'
  : 'h-8 px-2 text-xs');

const iconClass = computed(() => props.size === 'small' ? 'h-3 w-3 shrink-0' : 'h-3.5 w-3.5 shrink-0');

const buttonClass = computed(() => {
  if (props.disabled) return 't-text-disabled';
  if (props.danger) return 'text-error/70 hover:text-error hover:t-bg-error-soft cursor-pointer';
  if (props.primary) return 'text-on-brand/70 bg-brand/70 hover:text-on-brand hover:bg-brand cursor-pointer';
  if (props.selected) return 't-text-secondary bg-surface/30 t-text-hover cursor-pointer';
  return 't-text-secondary hover:bg-surface t-text-hover cursor-pointer';
});
</script>
