<template>
  <ModalDialog class="w-120" :title="$t('file_info.customize_fields')" position-key="file-info-fields" @cancel="emit('cancel')">
    <div class="overflow-y-auto max-h-[65vh] select-none mb-1">
      <TSection :aria-label="$t('file_info.general')">
        <div class="t-section-row">
          <div>{{ $t('file_info.field_preset') }}</div>
          <select class="select select-bordered select-sm w-auto min-w-0 max-w-[65%]" :value="preset" @change="applyPreset(($event.target as HTMLSelectElement).value)">
            <option value="default">{{ $t('file_info.fields_default') }}</option>
            <option value="all">{{ $t('file_info.fields_all') }}</option>
            <option value="custom" disabled>{{ $t('file_info.fields_custom') }}</option>
          </select>
        </div>
        <label class="t-section-row cursor-pointer">
          <div>{{ $t('file_info.hide_empty_fields') }}</div>
          <input v-model="config.infoPanel.hideEmptyFields" type="checkbox" class="toggle toggle-primary toggle-sm shrink-0" />
        </label>
      </TSection>
      <TSection v-for="group in fileInfoFieldGroups" :key="group.key" :aria-labelledby="`info-fields-${group.key}`">
        <TSectionHeader>
          <template #title>
            <h2 :id="`info-fields-${group.key}`">{{ $t(group.label) }}</h2>
          </template>
          <template v-if="group.key === 'cameraSettings'" #actions>
            <button
              type="button"
              class="text-xs text-brand hover:underline cursor-pointer"
              @click="toggleVisibleCameraSettings"
            >
              {{ allVisibleCameraSettingsSelected ? $t('menu.select.none') : $t('menu.select.all') }}
            </button>
          </template>
        </TSectionHeader>
        <div class="grid gap-x-3 gap-y-2" :class="group.key === 'cameraSettings' ? 'grid-cols-1' : 'grid-cols-2'">
          <div v-for="field in group.fields" :key="field.key" class="flex items-center gap-1">
          <label class="flex items-center gap-2 text-xs">
            <input type="checkbox" class="checkbox checkbox-primary checkbox-xs shrink-0"
              :checked="selected.includes(field.key)"
              @change="toggle(field.key, ($event.target as HTMLInputElement).checked)" />
            <span>{{ field.label === 'GPS' ? 'GPS' : $t(field.label) }}</span>
          </label>
          <InfoTooltip v-if="group.key === 'cameraSettings'" :label="$t(field.label)" :text="$t('file_info.camera_settings_hint')" />
          </div>
        </div>
      </TSection>
    </div>
  </ModalDialog>
</template>

<script setup lang="ts">
import { computed, ref, watch, onMounted, onBeforeUnmount } from 'vue';
import ModalDialog from '@/components/ui/ModalDialog.vue';
import TSection from '@/components/ui/TSection.vue';
import TSectionHeader from '@/components/ui/TSectionHeader.vue';
import InfoTooltip from '@/components/ui/InfoTooltip.vue';
import { config } from '@/app/config';
import {
  fileInfoFieldGroups,
  allFileInfoFields,
  defaultFileInfoFields,
  normalizeFileInfoFields,
} from '@/shared/lib/fileInfoFields';
import { useUIStore } from '@/stores/uiStore';

const emit = defineEmits(['cancel']);
const uiStore = useUIStore();
const selected = computed(() => normalizeFileInfoFields(config.infoPanel.fields));
const matchesFields = (fields: string[]) => selected.value.length === fields.length && fields.every(key => selected.value.includes(key));
const preset = ref(matchesFields(defaultFileInfoFields) ? 'default' : matchesFields(allFileInfoFields) ? 'all' : 'custom');
watch(selected, () => { preset.value = 'custom'; }, { flush: 'sync' });
function applyPreset(value: string) {
  if (value === 'default') config.infoPanel.fields = [...defaultFileInfoFields];
  else if (value === 'all') config.infoPanel.fields = [...allFileInfoFields];
  preset.value = value;
}
function toggle(key: string, checked: boolean) {
  config.infoPanel.fields = normalizeFileInfoFields(checked ? [...selected.value, key] : selected.value.filter(value => value !== key));
}
const cameraSettingKeys = computed(() =>
  fileInfoFieldGroups.find(group => group.key === 'cameraSettings')?.fields.map(field => field.key) || []);
const allVisibleCameraSettingsSelected = computed(() =>
  cameraSettingKeys.value.length > 0 && cameraSettingKeys.value.every(key => selected.value.includes(key)));
function toggleVisibleCameraSettings() {
  const keys = cameraSettingKeys.value;
  const next = allVisibleCameraSettingsSelected.value
    ? selected.value.filter(key => !keys.includes(key))
    : [...selected.value, ...keys.filter(key => !selected.value.includes(key))];
  config.infoPanel.fields = normalizeFileInfoFields(next);
}
function onKeyDown(event: KeyboardEvent) {
  if (event.key === 'Escape') {
    event.stopImmediatePropagation();
    emit('cancel');
  }
}
onMounted(() => {
  uiStore.pushInputHandler('FileInfoFieldsDialog');
  window.addEventListener('keydown', onKeyDown);
});
onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKeyDown);
  uiStore.removeInputHandler('FileInfoFieldsDialog');
});
</script>
