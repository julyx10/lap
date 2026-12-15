<template>
  <ModalDialog class="w-135" :scrollable="false" :title="dialogHeader.title" :subtitle="dialogHeader.subtitle" position-key="edit-metadata" @cancel="close">
    <form class="flex flex-col gap-3 min-h-0 max-h-[70vh] overflow-hidden" @submit.prevent="save" @keydown.esc.stop.prevent="close">
      <div class="min-h-0 overflow-y-auto [scrollbar-width:none] [&::-webkit-scrollbar]:hidden rounded-box p-2 bg-base-300/30 border border-base-content/5">
        <p v-if="!visibleFields.length" class="px-1 text-sm text-base-content/70">
          {{ $t('file_info.edit_metadata_no_fields') }}
        </p>
        <div v-else class="grid grid-cols-[minmax(0,3fr)_minmax(0,2fr)] gap-x-3 gap-y-3 px-1">
          <div
            v-for="field in visibleFields"
            :key="field.key"
            class="min-w-0 flex flex-col gap-1"
            :class="{ 'col-span-2': !isPairedField(field.key) }"
          >
            <span class="flex items-center justify-between gap-2 text-sm text-base-content/70">
              <label :for="'metadata-' + field.key">{{ $t(field.label) }}</label>
              <span v-if="field.key === 'e_artist'" class="shrink-0 text-xs text-base-content/50">
                {{ $t('file_info.metadata_placeholders.e_artist_hint') }}
              </span>
            </span>
            <component
              :is="['comments', 'e_artist'].includes(field.key) ? 'textarea' : 'input'"
              :id="'metadata-' + field.key"
              :ref="el => { if (el) inputs[field.key] = el as HTMLElement; }"
              :placeholder="metadataPlaceholder(field.key)"
              :value="values[field.key]"
              :disabled="saving"
              :class="field.key === 'comments'
                ? 'w-full min-w-0 textarea textarea-sm min-h-20 max-h-50 px-1.5 text-sm font-medium'
                : field.key === 'e_artist'
                  ? 'w-full min-w-0 textarea textarea-sm min-h-14 max-h-32 px-1.5 text-sm font-medium'
                  : 'w-full min-w-0 input input-xs h-8 px-1.5 text-sm font-medium'"
              @input="update(field.key, $event)"
            />
          </div>
        </div>
      </div>
      <p v-if="failed" role="alert" class="shrink-0 text-error text-sm">{{ $t('file_info.metadata_save_failed') }}: {{ failed }}</p>
      <div class="flex shrink-0 justify-end gap-4">
        <button type="button" class="t-button-default" :disabled="saving" @click="close">{{ $t('msgbox.cancel') }}</button>
        <button v-if="visibleFields.length" type="submit" class="t-button-primary" :disabled="saving">{{ $t('msgbox.save') }}</button>
      </div>
    </form>
  </ModalDialog>
</template>

<script setup lang="ts">
import { computed, nextTick, onMounted, onBeforeUnmount, reactive, ref } from 'vue';
import ModalDialog from './ModalDialog.vue';
import { config, libConfig } from '@/common/config';
import { editFileMetadata } from '@/common/api';
import { editableMetadataFields, getVisibleEditableMetadataFields } from '@/common/fileInfoFields';
import { formatSelectionDialogHeader } from '@/common/utils';
import { useUIStore } from '@/stores/uiStore';
import { useI18n } from 'vue-i18n';

const props = defineProps<{ files: Record<string, any>[]; focusField?: string }>();
const emit = defineEmits(['saved', 'cancel']);
const libraryId = libConfig._libraryId;
const files = [...props.files];
const fileIds = files.map(file => Number(file.id));
const metadataDefaults: Record<string, string> = {
  e_artist: (config.settings.defaultCreator || '').trim(),
  e_copyright: (config.settings.defaultCopyright || '').trim(),
};
const touched = new Set<string>();
const values = reactive(Object.fromEntries(editableMetadataFields.map(({ key }) => {
  const first = files[0]?.[key] ?? '';
  const defaultValue = files.every(file => !(file[key] ?? '').trim()) ? metadataDefaults[key] : '';
  if (defaultValue) touched.add(key);
  return [key, defaultValue || (files.every(file => (file[key] ?? '') === first) ? first : '')];
})));
const visibleFields = computed(() => getVisibleEditableMetadataFields(config.infoPanel.fields));
const showTitleAndHeadline = computed(() => ['e_title', 'e_headline'].every(key =>
  visibleFields.value.some(field => field.key === key),
));
const showCityAndState = computed(() => ['e_city', 'e_state'].every(key =>
  visibleFields.value.some(field => field.key === key),
));
const showCountryAndCode = computed(() => ['e_country', 'e_country_code'].every(key =>
  visibleFields.value.some(field => field.key === key),
));
const isPairedField = (key: string) =>
  (showTitleAndHeadline.value && ['e_title', 'e_headline'].includes(key))
  || (showCityAndState.value && ['e_city', 'e_state'].includes(key))
  || (showCountryAndCode.value && ['e_country', 'e_country_code'].includes(key));
const inputs: Record<string, HTMLElement> = {};
const saving = ref(false);
const failed = ref('');
const ui = useUIStore();
const { t } = useI18n();
const dialogHeader = computed(() =>
  formatSelectionDialogHeader(t('file_info.edit_metadata'), t, files.length, files[0]?.name),
);
const currentYear = new Date().getFullYear();
const metadataPlaceholder = (key: string) => key === 'e_copyright'
  ? t('file_info.metadata_placeholders.e_copyright', { year: currentYear })
  : t(`file_info.metadata_placeholders.${key}`);
function update(key: string, event: Event) {
  values[key] = (event.target as HTMLInputElement).value;
  touched.add(key);
}
function close() {
  if (!saving.value) emit('cancel');
}
async function save() {
  if (saving.value) return;
  const changes = Object.fromEntries(visibleFields.value.filter(field => touched.has(field.key)).map(({ key }) => [key, values[key].trim()])
    .filter(([key, value]) => files.some(file => file[key] !== value)));
  saving.value = true;
  failed.value = '';
  try {
    if (Object.keys(changes).length) await editFileMetadata(libraryId, fileIds, changes);
    if (libraryId !== libConfig._libraryId) {
      emit('cancel');
      return;
    }
    emit('saved', files, changes);
  } catch (error) {
    console.error('Metadata save failed', { libraryId, fileIds, fields: Object.keys(changes), error });
    failed.value = error instanceof Error ? error.message : String(error);
  } finally {
    saving.value = false;
  }
}
onMounted(async () => {
  ui.pushInputHandler('EditMetadataDialog');
  await nextTick();
  const field = visibleFields.value.find(field => field.key === props.focusField) ?? visibleFields.value[0];
  if (field) inputs[field.key]?.focus();
});
onBeforeUnmount(() => ui.removeInputHandler('EditMetadataDialog'));
</script>
