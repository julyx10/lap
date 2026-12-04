<template>
  <Transition name="selection-bar" appear>
    <div
      v-if="visible"
      class="absolute top-16 right-4 z-20 flex items-center gap-1 rounded-box border border-line/10 bg-panel/80 px-2 py-1 shadow-sm backdrop-blur-md"
      :class="{ 'pointer-events-none': disabled }"
      @pointerdown.stop
      @click.stop
    >
      <button
        class="flex cursor-pointer items-center gap-1 rounded-box px-1 text-brand"
        :aria-label="$t('toolbar.filter.show_selection_panel')"
        :title="$t('toolbar.filter.show_selection_panel')"
        @click="emit('open')"
      >
        {{ count > 0 ? $t('toolbar.filter.select_count', { count: count.toLocaleString() }) : $t('info_panel.select_hint') }}
        <IconChevronsRight class="size-4" />
      </button>
    </div>
  </Transition>
</template>

<script setup lang="ts">
import { IconChevronsRight } from '@/shared/lib/icons';

defineProps<{
  visible: boolean;
  count: number;
  disabled: boolean;
}>();

const emit = defineEmits<{ open: [] }>();
</script>
