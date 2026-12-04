<template>
  <component
    :is="as"
    class="t-list-row"
    :class="[
      bordered && 't-list-row-bordered',
      densityClass,
      selected ? 't-list-row-selected' : 't-list-row-hover',
    ]"
  >
    <slot />
  </component>
</template>

<script setup lang="ts">
import { computed } from 'vue';

const props = withDefaults(defineProps<{
  as?: string;
  density?: 'compact' | 'custom';
  bordered?: boolean;
  selected?: boolean;
}>(), {
  as: 'div',
  density: 'compact',
  bordered: true,
  selected: false,
});

const densityClass = computed(() => ({
  compact: 't-list-row-compact',
  custom: '',
}[props.density]));
</script>
