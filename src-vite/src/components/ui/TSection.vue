<template>
  <component :is="as" class="t-section">
    <slot />
  </component>
</template>

<script setup lang="ts">
withDefaults(defineProps<{
  as?: string;
}>(), {
  as: 'section',
});
</script>
