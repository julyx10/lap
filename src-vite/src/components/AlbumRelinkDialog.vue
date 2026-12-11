<template>
  <ModalDialog class="w-115 select-none" :title="t('album.relink.title')" @cancel="closeRelink">
    <p class="m-2 ui-section-label">{{ t('album.relink.hint') }}</p>
    <div class="space-y-3">
      <section class="ui-section">
        <div class="ui-section-header">{{ t('album.relink.current') }}</div>
        <div class="ui-section-row">
          <div class="min-w-0 space-y-1">
            <p class="break-all">{{ relinkOldPath }}</p>
            <p v-if="relinkSummary" class="ui-section-label-desp">{{ t('album.relink.summary', { files: relinkSummary.files.toLocaleString(), folders: relinkSummary.folders.toLocaleString(), size: formatFileSize(relinkSummary.size) }) }}</p>
          </div>
        </div>
      </section>
      <section class="ui-section">
        <div class="ui-section-header">{{ t('album.relink.new_location') }}</div>
        <div class="ui-section-row">
          <p v-if="relinkTarget" class="min-w-0 flex-1 break-all">{{ relinkTarget }}</p>
          <button class="btn btn-sm" :disabled="relinkSaving || relinkLoading" @click="chooseRelinkFolder">{{ t(relinkTarget ? 'album.relink.change' : 'album.relink.choose') }}</button>
        </div>
        <div v-if="relinkChecking || relinkComplete" class="ui-section-row">
          <div class="min-w-0 flex-1 space-y-2">
            <div v-if="relinkChecking" class="space-y-1" role="status">
              <progress class="progress progress-primary w-full" :aria-label="t('album.relink.checking', { checked: relinkChecked.toLocaleString() })"></progress>
              <p>{{ t('album.relink.checking', { checked: relinkChecked.toLocaleString() }) }}</p>
            </div>
            <template v-if="relinkComplete">
              <p>{{ t('album.relink.comparison', { matched: relinkMatched.toLocaleString(), changed: relinkChanged.toLocaleString(), missing: relinkMissing.toLocaleString(), added: relinkAdded.toLocaleString() }) }}</p>
          <label v-if="relinkMatched === 0" class="flex items-start gap-2 text-warning">
            <input v-model="relinkAcceptUnmatched" type="checkbox" class="checkbox checkbox-xs mt-1" />
            {{ t('album.relink.zero') }}
          </label>
        </template>
          </div>
        </div>
      </section>
      <p v-if="relinkError" role="alert" class="break-words text-error">{{ relinkError }}</p>
    </div>
    <div class="mt-4 flex justify-end space-x-4 select-none">
        <button class="t-button-default" :disabled="relinkSaving" @mouseup.left.stop.prevent="closeRelink" @click="!$event.detail && closeRelink()">{{ t('msgbox.cancel') }}</button>
        <button class="t-button-primary" :disabled="!relinkComplete || relinkSaving || relinkChecking || (relinkMatched === 0 && !relinkAcceptUnmatched)" @mouseup.left.stop.prevent="confirmRelink" @click="!$event.detail && confirmRelink()">{{ t(relinkSaving ? 'album.relink.saving' : 'album.relink.action') }}</button>
    </div>
  </ModalDialog>
</template>

<script setup lang="ts">
import { ref, watch, onMounted, onUnmounted } from 'vue';
import { invoke, Channel } from '@tauri-apps/api/core';
import { emit as tauriEmit } from '@tauri-apps/api/event';
import { useI18n } from 'vue-i18n';
import { useLibraryStore } from '@/stores/libraryStore';
import { useUIStore } from '@/stores/uiStore';
import { useToast } from '@/common/toast';
import { formatFileSize, openFolderDialog } from '@/common/utils';
import ModalDialog from '@/components/ModalDialog.vue';

const props = defineProps<{ album: { id: number; name: string; path: string } }>();
const emit = defineEmits(['cancel', 'relinked']);
const libStore = useLibraryStore();
const uiStore = useUIStore();
const toast = useToast();
const { t } = useI18n();
let disposed = false;

interface RelinkSummary { files: number; folders: number; size: number }
interface RelinkComparison { target: string; checked: number; matched: number; changed: number; missing: number; added: number }
const relinkLoading = ref(false);
const relinkChecking = ref(false);
const relinkSaving = ref(false);
const relinkComplete = ref(false);
const relinkError = ref('');
const relinkSummary = ref<RelinkSummary | null>(null);
const relinkOldPath = ref('');
const relinkTarget = ref('');
const relinkChecked = ref(0);
const relinkMatched = ref(0);
const relinkChanged = ref(0);
const relinkMissing = ref(0);
const relinkAdded = ref(0);
const relinkAcceptUnmatched = ref(false);
let relinkRequest = 0;
const relinkLibrary = libStore._libraryId;
let activeCheck = '';
function cancelCheck() {
  if (activeCheck) void invoke('cancel_album_relink', { requestId: activeCheck }).catch(console.error);
}
function errorText(error: unknown) {
  const key = String(error);
  return t(key.startsWith('album.relink.errors.') ? key : 'album.relink.errors.failed');
}

async function openRelink() {
  relinkOldPath.value = props.album.path;
  relinkTarget.value = '';
  relinkSummary.value = null;
  relinkError.value = '';
  relinkComplete.value = false;
  relinkLoading.value = true;
  const request = ++relinkRequest;
  try {
    const result = await invoke<RelinkSummary>('preview_album_relink', { libraryId: relinkLibrary, albumId: props.album.id, expectedPath: relinkOldPath.value, target: null, requestId: crypto.randomUUID(), onProgress: new Channel() });
    if (request === relinkRequest) relinkSummary.value = result;
  } catch (error) {
    if (request === relinkRequest) relinkError.value = errorText(error);
  } finally {
    if (request === relinkRequest) relinkLoading.value = false;
  }
}
function closeRelink() {
  if (relinkSaving.value) return;
  cancelCheck();
  ++relinkRequest;
  emit('cancel');
}
async function chooseRelinkFolder() {
  let selected: string | null = null;
  try {
    const folder = await openFolderDialog(t('album.relink.new_location'));
    if (typeof folder === 'string') selected = folder;
  }
  catch (error) { relinkError.value = errorText(error); return; }
  if (!selected || disposed) return;
  cancelCheck();
  const request = ++relinkRequest;
  const requestId = crypto.randomUUID();
  activeCheck = requestId;
  relinkTarget.value = selected;
  relinkComplete.value = false;
  relinkAcceptUnmatched.value = false;
  relinkError.value = '';
  relinkChecked.value = relinkMatched.value = relinkChanged.value = relinkMissing.value = relinkAdded.value = 0;
  relinkChecking.value = true;
  const onProgress = new Channel<{ checked: number }>();
  onProgress.onmessage = progress => {
    if (request !== relinkRequest || disposed) {
      // Also cancel if closing raced with registration of the backend job.
      void invoke('cancel_album_relink', { requestId }).catch(console.error);
      return;
    }
    relinkChecked.value = progress.checked;
  };
  try {
    const result = await invoke<RelinkComparison>('preview_album_relink', { libraryId: relinkLibrary, albumId: props.album.id, expectedPath: relinkOldPath.value, target: selected, requestId, onProgress });
    if (request !== relinkRequest || disposed) return;
    relinkTarget.value = result.target;
    relinkChecked.value = result.checked;
    relinkMatched.value = result.matched;
    relinkChanged.value = result.changed;
    relinkMissing.value = result.missing;
    relinkAdded.value = result.added;
    relinkComplete.value = true;
  } catch (error) {
    if (request === relinkRequest) relinkError.value = errorText(error);
  } finally {
    if (activeCheck === requestId) activeCheck = '';
    if (request === relinkRequest) relinkChecking.value = false;
  }
}
async function confirmRelink() {
  if (relinkSaving.value || !relinkComplete.value || relinkChecking.value || (!relinkMatched.value && !relinkAcceptUnmatched.value)) return;
  relinkSaving.value = true;
  relinkError.value = '';
  try {
    const updated = await invoke<any>('relink_album', { libraryId: relinkLibrary, albumId: props.album.id, expectedPath: relinkOldPath.value, target: relinkTarget.value });
    if (disposed || libStore._libraryId !== relinkLibrary) return;
    ++relinkRequest;
    toast.success(t('album.relink.success'));
    const pathsChanged = { message: 'album-relinked', libraryId: relinkLibrary, albumId: props.album.id, oldPath: relinkOldPath.value, newPath: updated.path };
    await Promise.all([tauriEmit('message-from-image-viewer', pathsChanged), tauriEmit('message-from-content', pathsChanged)]).catch(console.error);
    await tauriEmit('albums-refreshed', { albums: [updated], libraryId: relinkLibrary, refreshFolders: true, renamedFolder: { albumId: props.album.id, oldPath: relinkOldPath.value, newPath: updated.path } }).catch(console.error);
    emit('relinked', updated);
  } catch (error) {
    relinkError.value = errorText(error);
  } finally {
    relinkSaving.value = false;
  }
}
watch(() => libStore._libraryId, () => { cancelCheck(); ++relinkRequest; emit('cancel'); });


function handleKeyDown(event: KeyboardEvent) {
  if (event.key === 'Escape' && uiStore.isInputActive('AlbumRelink')) {
    event.preventDefault();
    event.stopImmediatePropagation();
    closeRelink();
  }
}
onMounted(() => {
  uiStore.pushInputHandler('AlbumRelink');
  window.addEventListener('keydown', handleKeyDown, true);
  void openRelink();
});
onUnmounted(() => {
  disposed = true;
  cancelCheck();
  ++relinkRequest;
  window.removeEventListener('keydown', handleKeyDown, true);
  uiStore.removeInputHandler('AlbumRelink');
});
</script>
