<template>
  <div class="sidebar-panel-header" :class="card ? 'px-3 my-1' : 'px-2'">
    <slot name="leading" />

    <div
      v-if="tabs?.length"
      class="sidebar-header-tabs"
      role="tablist"
      :aria-label="ariaLabel || title || undefined"
    >
      <button
        v-for="tab in tabs"
        :key="tab.value"
        type="button"
        role="tab"
        class="sidebar-header-tab"
        :class="{ 'tab-active': modelValue === tab.value }"
        :aria-selected="modelValue === tab.value"
        :disabled="tab.disabled"
        @click="emit('update:modelValue', tab.value)"
      >
        <span class="truncate">{{ tab.label }}</span>
        <span v-if="tab.count && tab.count > 0" class="sidebar-panel-header-count">
          {{ tab.count.toLocaleString() }}
        </span>
      </button>
    </div>

    <div v-else class="flex min-w-0 flex-1 items-center gap-1.5">
      <span class="sidebar-panel-header-title">
        {{ title }}
      </span>
      <span v-if="count && count > 0" class="sidebar-panel-header-count">
        {{ count.toLocaleString() }}
      </span>
      <slot name="badge" />
    </div>

    <div v-if="$slots.actions" class="flex shrink-0 items-center gap-1">
      <slot name="actions" />
    </div>
  </div>
</template>

<script setup lang="ts">
export interface PanelHeaderTab {
  value: string;
  label: string;
  count?: number;
  disabled?: boolean;
}

withDefaults(defineProps<{
  title?: string;
  count?: number;
  tabs?: PanelHeaderTab[];
  modelValue?: string;
  ariaLabel?: string;
  card?: boolean;
}>(), {
  title: '',
  count: undefined,
  tabs: undefined,
  modelValue: undefined,
  ariaLabel: undefined,
  card: false,
});

const emit = defineEmits<{
  (e: 'update:modelValue', value: string): void;
}>();
</script>
