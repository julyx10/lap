<template>
  <button
    :class="buttonClass"
    :disabled="disabled"
    @pointerdown.stop
    @click="onClick"
    @dblclick.stop
  >
    <span class="preview-press-icon pointer-events-none flex">
      <component :is="icon" class="h-8 w-8" />
    </span>
  </button>
</template>

<script setup lang="ts">
import { computed } from 'vue';
import { IconArrowDown, IconArrowUp, IconLeft, IconRight } from '@/shared/lib/icons';

const props = withDefaults(defineProps<{
  direction: 'prev' | 'next';
  vertical?: boolean;
  disabled?: boolean;
  quick?: boolean;
  active?: boolean;
}>(), {
  vertical: false,
  disabled: false,
  quick: false,
  active: true,
});

const emit = defineEmits<{ navigate: [] }>();

const icon = computed(() => {
  if (props.vertical) return props.direction === 'prev' ? IconArrowUp : IconArrowDown;
  return props.direction === 'prev' ? IconLeft : IconRight;
});

const buttonClass = computed(() => {
  const base = ['preview-press-button rounded-full bg-surface/30 p-2'];
  if (props.quick) {
    base.push('transition-opacity duration-200');
    if (!props.active) return [...base, 'pointer-events-none opacity-0'];
    if (props.disabled) return [...base, 'pointer-events-none cursor-default opacity-30 t-text-disabled'];
    return [...base, 'pointer-events-auto opacity-100 t-text-secondary t-text-hover hover:bg-surface/70 cursor-pointer'];
  }
  base.push('pointer-events-auto');
  if (props.disabled) return [...base, 't-text-muted'];
  return [...base, 't-text-secondary t-text-hover hover:bg-surface/70 cursor-pointer'];
});

function onClick(event: MouseEvent) {
  if (props.quick) event.stopPropagation();
  emit('navigate');
}
</script>
