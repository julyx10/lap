<template>
  <ModalDialog class="w-160" :title="dialogHeader.title" :subtitle="dialogHeader.subtitle" position-key="batch-rename" @cancel="close">
    <form class="min-h-0 space-y-2 overflow-y-auto pr-1 text-sm" @submit.prevent="submit">
      <section class="ui-section">
        <div class="grid grid-cols-[8rem_minmax(0,1fr)] items-center gap-x-4 gap-y-2">
          <label class="ui-section-label flex min-h-8 items-center" for="batch-rename-name">{{ $t('msgbox.batch_rename.name') }}</label>
          <input
            id="batch-rename-name"
            ref="nameInput"
            v-model="name"
            :disabled="saving"
            :placeholder="$t('msgbox.batch_rename.placeholder')"
            class="input input-sm w-full text-sm"
          />

          <label class="ui-section-label flex min-h-8 items-center" for="batch-rename-start">{{ $t('msgbox.batch_rename.start') }}</label>
          <input
            id="batch-rename-start"
            v-model.number="start"
            :disabled="saving"
            type="number"
            min="1"
            max="4294967295"
            step="1"
            class="input input-sm w-full text-sm"
          />

          <label class="ui-section-label flex min-h-8 items-center" for="batch-rename-digits">{{ $t('msgbox.batch_rename.digits') }}</label>
          <select id="batch-rename-digits" v-model.number="digits" :disabled="saving" class="select select-sm w-full text-sm">
            <option :value="0">{{ $t('msgbox.batch_rename.no_padding') }}</option>
            <option v-for="n in 6" :key="n" :value="n">{{ n }}</option>
          </select>
        </div>
      </section>

      <section class="px-2">
        <div class="flex justify-between py-1">
          <span class="flex items-center gap-1">
            {{ $t('msgbox.batch_rename.preview') }}
            <InfoTooltip
              :label="$t('msgbox.batch_rename.preview')"
              :text="$t('msgbox.batch_rename.preview_limit')"
            />
          </span>
          <span v-if="preview && !pending" class="ml-auto text-sm text-base-content/50">{{ $t('msgbox.batch_rename.count', { count: preview.items.length }) }}</span>
          <span v-if="pending" class="loading loading-spinner loading-xs"></span>
        </div>
        <div class="max-h-64 overflow-auto rounded-box border border-base-content/10 bg-base-100/30">
          <table class="table table-sm w-full table-fixed text-xs text-base-content/70">
            <thead class="sticky top-0 z-10 bg-base-200 text-xs uppercase tracking-widest font-bold text-base-content/50"><tr><th>{{ $t('msgbox.batch_rename.before') }}</th><th>{{ $t('msgbox.batch_rename.after') }}</th></tr></thead>
            <tbody>
              <tr v-for="item in visibleItems" :key="item.id">
                <td class="text-xs" :title="item.oldName">{{ shortenFilename(String(item.oldName || ''), 32) }}</td>
                <td class="text-xs" :title="item.newName">{{ shortenFilename(String(item.newName || ''), 32) }}<span v-if="item.companions"> (+{{ item.companions }})</span></td>
              </tr>
            </tbody>
          </table>
        </div>
        <p v-if="error" class="p-1 text-xs text-error whitespace-pre-wrap max-h-24 overflow-auto" role="alert">{{ error }}</p>
      </section>

      <div class="flex justify-end gap-4 p-2">
        <button type="button" class="t-button-default" :disabled="saving" @click="close">{{ $t('msgbox.cancel') }}</button>
        <button type="submit" class="t-button-primary" :disabled="!canSubmit">
          <span v-if="saving" class="loading loading-spinner loading-xs"></span>
          {{ $t('msgbox.batch_rename.rename') }}
        </button>
      </div>
    </form>
  </ModalDialog>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import ModalDialog from '@/components/ModalDialog.vue';
import InfoTooltip from '@/components/InfoTooltip.vue';
import { batchRenameFiles, previewBatchRename } from '@/common/api';
import { formatSelectionDialogHeader, shortenFilename } from '@/common/utils';
import { useUIStore } from '@/stores/uiStore';

const props = defineProps<{ files: any[]; libraryId: string }>();
const emit = defineEmits(['cancel', 'done']);
const { t } = useI18n();
const uiStore = useUIStore();
const dialogHeader = computed(() =>
  formatSelectionDialogHeader(t('msgbox.batch_rename.title'), t, props.files.length, props.files[0]?.name),
);
const nameInput = ref<HTMLInputElement | null>(null);
const name = ref(String(props.files[0]?.name || t('msgbox.batch_rename.placeholder')).replace(/\.[^.]+$/, ''));
const start = ref(1);
const digits = ref(0);
const pending = ref(false);
const saving = ref(false);
const preview = ref<any>(null);
const error = ref('');
let timer: ReturnType<typeof setTimeout> | undefined;
let generation = 0;
let disposed = false;
const options = computed(() => ({ name: name.value, start: start.value, digits: digits.value }));
const ids = props.files.map(file => Number(file.id));
const visibleItems = computed(() => (preview.value?.items || []).slice(0, 100));
const canSubmit = computed(() => !pending.value && !saving.value && !error.value && preview.value?.items.length > 0);

function refreshPreview(delay = 0) {
  const request = ++generation;
  clearTimeout(timer);
  error.value = '';
  pending.value = true;
  const load = async () => {
    if (!name.value.trim() || !Number.isInteger(start.value) || start.value < 1 || start.value > 4294967295) {
      if (request === generation) { error.value = t('msgbox.batch_rename.invalid'); pending.value = false; }
      return;
    }
    try {
      const result = await previewBatchRename(props.libraryId, ids, options.value);
      if (disposed || request !== generation) return;
      if (preview.value && preview.value.items.length === result.items.length
        && preview.value.items.every((item: any, index: number) => item.id === result.items[index].id && item.oldName === result.items[index].oldName)) {
        for (let index = 0; index < result.items.length; index++) {
          preview.value.items[index].newName = result.items[index].newName;
          preview.value.items[index].companions = result.items[index].companions;
        }
        preview.value.errors = result.errors;
      } else {
        preview.value = result;
      }
      error.value = result.errors.join('\n');
    } catch (reason) {
      if (!disposed && request === generation) error.value = String(reason);
    } finally {
      if (!disposed && request === generation) pending.value = false;
    }
  };
  if (delay) timer = setTimeout(load, delay);
  else void load();
}
watch(options, (_, previous) => refreshPreview(previous ? 200 : 0), { immediate: true, flush: 'sync' });

async function submit() {
  if (!canSubmit.value) return;
  saving.value = true;
  try {
    const result = await batchRenameFiles(props.libraryId, ids, options.value, preview.value.items);
    emit('done', result);
  } catch (reason) {
    error.value = String(reason);
  } finally {
    saving.value = false;
  }
}
function close() { if (!saving.value) emit('cancel'); }
function keydown(event: KeyboardEvent) {
  if (event.key === 'Escape' && uiStore.isInputActive('BatchRenameDialog')) { event.preventDefault(); event.stopPropagation(); close(); }
}
onMounted(async () => {
  uiStore.pushInputHandler('BatchRenameDialog');
  window.addEventListener('keydown', keydown);
  await nextTick();
  nameInput.value?.select();
});
onBeforeUnmount(() => {
  disposed = true;
  generation++;
  clearTimeout(timer);
  window.removeEventListener('keydown', keydown);
  uiStore.removeInputHandler('BatchRenameDialog');
});
</script>
