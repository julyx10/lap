<template>
  <div class="t-section-header">
    <div class="min-w-0 flex-1">
      <slot name="title">{{ title }}</slot>
    </div>
    <slot name="summary" />
    <div v-if="$slots.actions" class="ml-auto flex shrink-0 items-center gap-1">
      <slot name="actions" />
    </div>
  </div>
</template>

<script setup lang="ts">
withDefaults(defineProps<{
  title?: string;
}>(), {
  title: '',
});
</script>
