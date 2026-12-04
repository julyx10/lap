<template>
  <div class="mr-1 flex min-w-0 flex-1 flex-row items-center gap-1 overflow-hidden" data-tauri-drag-region>
    <TButton
      v-if="tempViewMode !== 'none'"
      :icon="IconPrev"
      button-size="medium"
      :tooltip="$t('toolbar.tooltip.back')"
      :selected="true"
      @click="emit('exitTemp')"
    />
    <component
      v-if="currentTitleIcon"
      :is="currentTitleIcon"
      class="t-icon-size-sm shrink-0"
      :class="{ 'cursor-pointer text-brand': tempViewMode !== 'none' }"
      @click="emit('titleClick')"
    />
    <Breadcrumb
      v-if="contentTitle"
      :items="items"
      :highlight="tempViewMode !== 'none'"
      size="large"
      class="min-w-0 overflow-hidden"
      @navigate="emit('navigate', $event)"
    />
  </div>
</template>

<script setup lang="ts">
import type { Component } from 'vue';
import { IconPrev } from '@/shared/lib/icons';
import Breadcrumb from '@/components/ui/Breadcrumb.vue';
import TButton from '@/components/ui/TButton.vue';

defineProps<{
  tempViewMode: string;
  currentTitleIcon: Component | null;
  contentTitle: string;
  items: any[];
}>();

const emit = defineEmits<{
  exitTemp: [];
  titleClick: [];
  navigate: [item: any];
}>();
</script>
