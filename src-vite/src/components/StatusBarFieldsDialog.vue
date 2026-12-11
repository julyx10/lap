<template>
  <ModalDialog class="w-100" :title="$t('statusbar.customize_title')" @cancel="emit('cancel')">
    <template #title-actions>
      <TButton :icon="IconRestore" buttonSize="small"
        :title="$t('statusbar.restore_defaults')" :aria-label="$t('statusbar.restore_defaults')"
        @click="restoreDefaults" />
    </template>
    <div class="rounded-box p-2 bg-base-100/30 border border-base-content/10 min-h-0">
    <VueDraggable
      v-model="fields"
      handle=".status-bar-drag-handle"
      direction="vertical"
      :group="{ name: 'status-bar-fields', pull: false, put: false }"
      :force-fallback="true"
      :revert-on-spill="true"
      :bubble-scroll="false"
      ghost-class="sidebar-reorder-placeholder"
      :animation="150"
      @start="setReorderDragging(true)"
      @end="setReorderDragging(false)"
      class="relative transform-gpu overflow-x-hidden overflow-y-auto max-h-[60vh]"
    >
      <div v-for="field in fields" :key="field.key" class="group/status-field flex h-8 items-center gap-1 rounded-box px-2 py-1 text-sm dialog-choice-row"
        :class="activeField === field.key ? 'sidebar-item-selected' : 'sidebar-item-hover'"
        @click="activeField = field.key">
        <IconDragHandle class="status-bar-drag-handle p-1 w-6 h-6 shrink-0 cursor-ns-resize text-base-content/30 hover:text-base-content touch-none"
          :class="activeField === field.key ? 'opacity-100' : 'invisible pointer-events-none group-hover/status-field:visible group-hover/status-field:pointer-events-auto'" @click.stop aria-hidden="true" />
        <label class="dialog-choice-label" :class="{ 'dialog-choice-checked': field.visible }" @click.stop>
          <input
            type="checkbox"
            class="checkbox checkbox-xs"
            :class="{ 'checkbox-primary': field.visible }"
            :checked="field.visible"
            @change="setFieldVisibility(field.key, ($event.target as HTMLInputElement).checked)"
          />
          <span>{{ $t(statusBarFields[field.key]) }}</span>
        </label>
      </div>
    </VueDraggable>
    </div>
  </ModalDialog>
</template>

<script setup lang="ts">
import { useReorderCursor } from '@/common/utils';
import { computed, onBeforeUnmount, onMounted, ref } from 'vue';
import { emit as emitWindowEvent } from '@tauri-apps/api/event';
import { VueDraggable } from 'vue-draggable-plus';
import TButton from '@/components/TButton.vue';
import ModalDialog from '@/components/ModalDialog.vue';
import { config } from '@/common/config';
import { IconDragHandle, IconRestore } from '@/common/icons';
import { normalizeStatusBarFields, statusBarFields } from '@/common/statusBarFields';
import { useUIStore } from '@/stores/uiStore';

const setReorderDragging = useReorderCursor();

const emit = defineEmits(['cancel']);
const ui = useUIStore();
const activeField = ref<string | null>(normalizeStatusBarFields(config.settings.statusBarFields)[0]?.key ?? null);

const fields = computed({
  get: () => normalizeStatusBarFields(config.settings.statusBarFields),
  set: value => {
    const updated = normalizeStatusBarFields(value);
    config.settings.statusBarFields = updated;
    void emitWindowEvent('status-bar-fields-changed', updated);
  },
});

function restoreDefaults() {
  fields.value = normalizeStatusBarFields(null);
  activeField.value = fields.value[0]?.key ?? null;
}

function setFieldVisibility(key: string, visible: boolean) {
  activeField.value = key;
  fields.value = fields.value.map(field => field.key === key ? { ...field, visible } : field);
}

function onKeyDown(event: KeyboardEvent) {
  if (event.key !== 'Escape') return;
  event.preventDefault();
  event.stopImmediatePropagation();
  emit('cancel');
}

onMounted(() => {
  ui.pushInputHandler('StatusBarFieldsDialog');
  window.addEventListener('keydown', onKeyDown, true);
});
onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKeyDown, true);
  ui.removeInputHandler('StatusBarFieldsDialog');
});
</script>
