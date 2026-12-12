<template>
  <ModalDialog class="w-110" :title="dialogHeader.title" :subtitle="dialogHeader.subtitle" @cancel="closeOrCancel">
    <section class="space-y-2">
      <div class="space-y-2 px-1 text-sm" role="status" aria-live="polite">
        <div class="flex items-center justify-between gap-2 text-base-content/70">
          <span>{{ $t(running ? (cancelled ? 'msgbox.file_refresh.cancelling' : 'msgbox.file_refresh.running') : cancelled ? 'msgbox.file_refresh.cancelled' : 'msgbox.file_refresh.complete') }}</span>
          <span class="tabular-nums">{{ processed.toLocaleString() }} / {{ selectionIds.length.toLocaleString() }}</span>
        </div>
        <progress class="progress progress-primary w-full" :value="processed" :max="Math.max(selectionIds.length, 1)"></progress>
        <div class="flex flex-wrap gap-x-3 gap-y-1 text-base-content/50">
          <span>{{ $t('msgbox.file_refresh.succeeded', { count: succeeded.toLocaleString() }) }}</span>
          <span v-if="warned" class="text-warning">{{ $t('msgbox.file_refresh.metadata_failed', { count: warned.toLocaleString() }) }}</span>
          <span v-if="skipped">{{ $t('msgbox.file_refresh.skipped', { count: skipped.toLocaleString() }) }}</span>
          <span :class="{ 'text-error/70': failed > 0 }">{{ $t('msgbox.file_refresh.failed', { count: failed.toLocaleString() }) }}</span>
        </div>
        <div
          v-if="issueDetails.length > 0"
          class="max-h-36 overflow-y-auto rounded-box border border-base-content/10 bg-base-200/40 px-2.5 py-2 space-y-1 text-xs"
        >
          <div
            v-for="item in issueDetails"
            :key="item.key"
            class="leading-snug wrap-break-word"
            :class="item.kind === 'error' ? 'text-error/80' : 'text-warning'"
          >
            <span class="font-medium">{{ item.name }}:</span> {{ item.message }}
          </div>
        </div>
      </div>
    </section>
    <div class="mt-4 flex justify-end gap-4">
      <button class="t-button-default" :disabled="running && cancelled" @click="closeOrCancel">
        {{ $t(running ? 'msgbox.cancel' : 'msgbox.close') }}
      </button>
    </div>
  </ModalDialog>
</template>

<script setup lang="ts">
import { computed, onMounted, onBeforeUnmount, ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { invoke } from '@tauri-apps/api/core';
import { config, libConfig } from '@/common/config';
import { getRawDisplayOptions } from '@/common/rawDisplay';
import { formatSelectionDialogHeader } from '@/common/utils';
import { useUIStore } from '@/stores/uiStore';
import ModalDialog from '@/components/ModalDialog.vue';

type FileRefreshResult = { file: any; size_delta: number; skipped: boolean; warning?: string | null; error?: string | null };
type RefreshIssueDetail = { key: string; name: string; message: string; kind: 'error' | 'warning' };
const props = defineProps<{ fileIds: number[]; fileName?: string; fileNames?: Record<number, string>; libraryId: string; finishRefresh: (results: FileRefreshResult[]) => Promise<void> }>();
const emit = defineEmits(['close']);
const { t } = useI18n();
const uiStore = useUIStore();
const selectionIds = [...new Set(props.fileIds)];
const dialogHeader = computed(() =>
  formatSelectionDialogHeader(t('menu.file.refresh_file_info'), t, selectionIds.length, props.fileName),
);
const running = ref(true);
const cancelled = ref(false);
const processed = ref(0);
const succeeded = ref(0);
const skipped = ref(0);
const failed = ref(0);
const warned = ref(0);
const issueDetails = ref<RefreshIssueDetail[]>([]);
let disposed = false;

function formatErrorMessage(error: unknown): string {
  if (error instanceof Error) return error.message || String(error);
  return typeof error === 'string' ? error : String(error || 'Unknown error');
}
function recordIssue(fileId: number, kind: 'error' | 'warning', message: string, file?: any) {
  const name = String(file?.name || props.fileNames?.[fileId] || `#${fileId}`);
  issueDetails.value.push({ key: `${fileId}-${kind}-${issueDetails.value.length}`, name, message, kind });
}

function closeOrCancel() {
  if (running.value) {
    cancelled.value = true;
  } else emit('close');
}
function handleKeyDown(event: KeyboardEvent) {
  if (!uiStore.isInputActive('RefreshFileInfoDialog')) return;
  if (event.key === 'Escape' || (event.key === 'Enter' && !running.value)) {
    event.preventDefault();
    closeOrCancel();
  }
}
watch(() => libConfig._libraryId, () => { cancelled.value = true; if (!running.value) emit('close'); });
onMounted(async () => {
  uiStore.pushInputHandler('RefreshFileInfoDialog');
  window.addEventListener('keydown', handleKeyDown);
  await runRefresh();
});
async function runRefresh() {
  if (disposed || libConfig._libraryId !== props.libraryId) { running.value = false; return; }
  const results: FileRefreshResult[] = [];
  running.value = true;
  processed.value = 0;
  // Sequential background commands bound memory and permit cancellation between
  // files. The backend also checks the library under its library-switch lock.
  let batchId: number | undefined;
  try {
    batchId = await invoke<number>('begin_file_refresh_batch', { libraryId: props.libraryId });
    for (const fileId of selectionIds) {
      if (disposed || cancelled.value || libConfig._libraryId !== props.libraryId) {
        cancelled.value = true;
        break;
      }
      try {
        const result = await invoke<FileRefreshResult | null>('refresh_selected_file_info', { libraryId: props.libraryId, fileId, batchId, thumbnailSize: config.settings.thumbnailSize, rawDisplayOptions: getRawDisplayOptions() });
        if (result) {
          results.push(result);
          if (result.warning) {
            warned.value++;
            recordIssue(fileId, 'warning', result.warning, result.file);
          }
          if (result.error) {
            failed.value++;
            recordIssue(fileId, 'error', result.error, result.file);
          } else if (!result.warning) {
            if (result.skipped) skipped.value++;
            else succeeded.value++;
          }
        } else {
          failed.value++;
          recordIssue(fileId, 'error', 'No refresh result returned');
        }
      } catch (error) {
        console.error('Failed to refresh selected file:', fileId, error);
        failed.value++;
        recordIssue(fileId, 'error', formatErrorMessage(error));
      }
      processed.value++;
    }
  } catch (error) {
    console.error('Failed to start file refresh batch:', error);
    failed.value += selectionIds.length - processed.value;
  } finally {
    if (batchId !== undefined) {
      try { await invoke('end_file_refresh_batch', { batchId }); }
      catch (error) { console.error('Failed to release refresh index:', error); }
    }
    try {
      if (!disposed && libConfig._libraryId === props.libraryId) await props.finishRefresh(results);
    } catch (error) {
      console.error('Failed to apply file refresh results:', error);
    } finally {
      running.value = false;
      if (!disposed && cancelled.value) emit('close');
    }
  }
}
onBeforeUnmount(() => {
  disposed = true;
  cancelled.value = true;
  window.removeEventListener('keydown', handleKeyDown);
  uiStore.removeInputHandler('RefreshFileInfoDialog');
});
</script>
