<template>
  <div :class="containerClass" @contextmenu.prevent.stop="menu?.open($event.clientX, $event.clientY)">
    <div class="flex h-full flex-1 min-w-0 items-center gap-4 overflow-hidden whitespace-nowrap text-base-content/70">
      <div v-if="fileList.length || selectedFile || selectionCount || emptyMessage" class="flex items-center gap-1 shrink-0">
        <IconList class="t-icon-size-xs" />
        <span>{{ emptyMessage || $t('statusbar.items_summary', { count: itemPosition, size: formatFileSize(totalFileSize) }) }}</span>
        <span v-if="selectionCount">{{ $t('statusbar.selection_summary', { count: selectionCount.toLocaleString(), size: formatFileSize(selectionSize) }) }}</span>
      </div>
      <div v-if="!selectionCount && hasRealSelectedFile" ref="fieldsContainer" class="flex flex-1 flex-nowrap items-center min-w-0 h-full overflow-hidden gap-x-4">
        <div
          v-for="(field, index) in displayedFields"
          :key="field.key"
          class="flex h-full items-center gap-1"
          :class="index === displayedFields.length - 1 ? 'flex-1 min-w-0' : 'flex-none'"
        >
          <component :is="field.icon" class="t-icon-size-xs shrink-0" aria-hidden="true" />
          <span class="truncate" :title="field.value">{{ field.value }}</span>
          <span v-if="field.key === 'name' && (isLivePhoto || rawPairBadge)" class="inline-flex shrink-0 items-center gap-0.5 rounded bg-base-content/10 px-1 text-xs font-medium">
            <IconLivePhoto v-if="isLivePhoto" class="size-3" aria-hidden="true" />
            {{ isLivePhoto ? $t('image_viewer.live') : rawPairBadge }}
          </span>
          <span v-if="field.key === 'name'" class="shrink-0">({{ formatFileSize(getMediaItemSize(currentFile)) }})</span>
        </div>
      </div>
      <div v-if="!selectionCount && hasRealSelectedFile" ref="measureContainer" class="pointer-events-none invisible absolute left-0 top-0 flex h-full w-max gap-x-4" aria-hidden="true">
        <div v-for="field in visibleFields" :key="`measure-${field.key}`" class="flex h-full items-center gap-1 whitespace-nowrap">
          <component :is="field.icon" class="t-icon-size-xs shrink-0" aria-hidden="true" />
          <span>{{ field.value }}</span>
          <span v-if="field.key === 'name' && (isLivePhoto || rawPairBadge)" class="inline-flex shrink-0 items-center gap-0.5 rounded bg-base-content/10 px-1 text-xs font-medium">
            <IconLivePhoto v-if="isLivePhoto" class="size-3" aria-hidden="true" />
            {{ isLivePhoto ? $t('image_viewer.live') : rawPairBadge }}
          </span>
          <span v-if="field.key === 'name'" class="shrink-0">({{ formatFileSize(getMediaItemSize(currentFile)) }})</span>
        </div>
      </div>
    </div>
    <button v-if="xmpStatus && xmpStatus.pending > 0" type="button" :class="progressClass"
      :title="$t('settings.metadata.tasks_title')" @click="openXmpDialog">
      <component :is="xmpWaiting > 0 ? IconUpdate : IconUpdateDot" class="t-icon-size-xs shrink-0"
        :class="{ 'animate-spin': xmpWaiting > 0 }" />
      <span class="truncate text-right">{{ $t(xmpStatus.failed ? 'settings.metadata.failed_short' : 'settings.metadata.pending_short', { count: xmpStatus.failed || xmpWaiting }) }}</span>
    </button>
    <ModalDialog v-if="showXmpDialog" class="w-[32rem]" :title="$t('settings.metadata.tasks_title')" @cancel="showXmpDialog = false">
      <div class="flex min-h-0 flex-col gap-3">
        <p v-if="xmpStatus" role="status">{{ xmpStatus.pending
          ? $t('settings.metadata.write_status', { pending: xmpWaiting, failed: xmpStatus.failed })
          : $t('settings.metadata.saved') }}</p>
        <p v-if="xmpError" role="alert" class="break-words text-error">{{ xmpError }}</p>
        <p v-if="xmpStatus?.failures.some(failure => failure.conflict)" class="text-xs text-base-content/50">{{ $t('settings.metadata.conflict_hint') }}</p>
        <ul v-if="xmpStatus?.failures.length" class="max-h-[50vh] overflow-y-auto rounded-box border border-base-content/10 bg-base-100/30 divide-y divide-base-content/10">
          <li v-for="failure in xmpStatus.failures" :key="failure.fileId" class="flex flex-col gap-2 p-3">
            <p class="break-words text-error">{{ failure.error }}</p>
            <div class="flex flex-wrap gap-2">
              <button type="button" class="btn btn-xs" :disabled="xmpBusy" @click="resolveXmp(failure.fileId, 'retry')">{{ $t('settings.metadata.retry') }}</button>
              <template v-if="failure.conflict">
                <button type="button" class="btn btn-xs" :disabled="xmpBusy" @click="resolveXmp(failure.fileId, 'read')">{{ $t('settings.metadata.read_external') }}</button>
                <button type="button" class="btn btn-xs" :disabled="xmpBusy" @click="resolveXmp(failure.fileId, 'overwrite')">{{ $t('settings.metadata.overwrite') }}</button>
              </template>
            </div>
          </li>
        </ul>
        <p v-if="xmpStatus && xmpStatus.failed > xmpStatus.failures.length" class="text-xs text-base-content/50">{{ $t('settings.metadata.more_failures', { count: xmpStatus.failures.length }) }}</p>
      </div>
    </ModalDialog>
    <ContextMenu ref="menu" :menu-items="menuItems"><template #trigger></template></ContextMenu>
    <StatusBarFieldsDialog v-if="showFieldsDialog" @cancel="showFieldsDialog = false" />
    <div
      v-if="folderScan || showUpdateIcon"
      :class="progressClass"
      :title="folderScan?.path"
    >
      <component :is="folderScan ? IconUpdate : updateIconComponent" class="t-icon-size-xs shrink-0" :class="{ 'animate-spin': folderScan || isUpdateAnimating }" />
      <template v-if="folderScan">
        <span class="shrink-0">{{ $t('album.edit.scanning') }}</span>
        <span class="min-w-0 max-w-40 truncate">{{ folderScanName }}</span>
        <span class="shrink-0">· {{ $t('album.edit.items_count_without_size', { count: folderScan.total > 0 ? `${folderScan.current.toLocaleString()}/${folderScan.total.toLocaleString()}` : folderScan.current.toLocaleString() }) }}</span>
      </template>
      <span v-else-if="scanText" class="truncate text-right">{{ scanText }}</span>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { config, libConfig } from '@/common/config';
import { invoke } from '@tauri-apps/api/core';
import { emit, listen, type UnlistenFn } from '@tauri-apps/api/event';
import { useUIStore } from '@/stores/uiStore';
import { useToast } from '@/common/toast';
import ModalDialog from '@/components/ModalDialog.vue';
import { normalizeStatusBarFields } from '@/common/statusBarFields';
import ContextMenu from '@/components/ContextMenu.vue';
import StatusBarFieldsDialog from '@/components/StatusBarFieldsDialog.vue';
import {
  formatFileSize,
  formatRawPairBadge,
  getMediaItemSize,
  shortenFilename,
  formatDimensionText,
  formatTakenDate,
  formatCaptureSettings,
  formatCameraInfo,
  getFolderPath,
} from '@/common/utils';
import {
  IconAspectRatio,
  IconPhoto,
  IconVideo,
  IconList,
  IconLivePhoto,
  IconUpdate,
  IconUpdateDot,
  IconCalendarDay,
  IconCameraAperture,
  IconCamera,
  IconLocation,
  IconFile,
  IconFolder,
  IconFolders,
} from '@/common/icons';

const progressClass = 'ml-2 max-w-[40%] shrink-0 px-1 py-1 flex items-center gap-1 rounded-full bg-base-300 text-primary text-xs font-mono';

interface XmpWritebackStatus {
  libraryId: string;
  pending: number;
  failed: number;
  failures: { fileId: number; error: string; conflict: boolean }[];
}
const ui = useUIStore();
const toast = useToast();
const xmpStatus = ref<XmpWritebackStatus | null>(null);
const xmpWaiting = computed(() => Math.max(0, (xmpStatus.value?.pending ?? 0) - (xmpStatus.value?.failed ?? 0)));
const showXmpDialog = ref(false);
const xmpBusy = ref(false);
const xmpError = ref('');
let xmpTimer: ReturnType<typeof setTimeout> | undefined;
let unlistenXmp: UnlistenFn | undefined;
let xmpRefreshTimer: ReturnType<typeof setTimeout> | undefined;
let xmpStopped = false;
let xmpRequest = 0;

async function refreshXmpStatus() {
  const request = ++xmpRequest;
  try {
    const status = await invoke<XmpWritebackStatus>('get_xmp_writeback_status');
    if (xmpStopped || request !== xmpRequest || status.libraryId !== libConfig._libraryId) return;
    xmpStatus.value = status;
    xmpError.value = '';
  } catch (error) {
    if (!xmpStopped && request === xmpRequest) xmpError.value = String(error);
  }
}
async function pollXmpStatus() {
  if (!xmpBusy.value) await refreshXmpStatus();
  if (!xmpStopped) xmpTimer = setTimeout(pollXmpStatus, 30000);
}
async function startXmpUpdates() {
  try {
    const unlisten = await listen<{ libraryId: string }>('xmp-writeback-changed', ({ payload }) => {
      if (xmpStopped || xmpBusy.value || payload.libraryId !== libConfig._libraryId || xmpRefreshTimer) return;
      // Coalesce bursts of per-file commits without polling more frequently.
      xmpRefreshTimer = setTimeout(() => {
        xmpRefreshTimer = undefined;
        if (!xmpStopped && !xmpBusy.value) void refreshXmpStatus();
      }, 50);
    });
    if (xmpStopped) { unlisten(); return; }
    unlistenXmp = unlisten;
  } catch (error) {
    console.error('Could not subscribe to XMP updates:', error);
  }
  if (!xmpStopped) void pollXmpStatus();
}
function openXmpDialog() {
  showXmpDialog.value = true;
  void refreshXmpStatus();
}
async function resolveXmp(fileId: number, action: 'retry' | 'read' | 'overwrite') {
  const libraryId = xmpStatus.value?.libraryId;
  if (!libraryId || xmpBusy.value) return;
  xmpBusy.value = true;
  ++xmpRequest;
  try {
    const changes = await invoke<Record<string, unknown> | null>('resolve_xmp_writeback', { libraryId, fileId, action });
    if (changes && libraryId === libConfig._libraryId) {
      const payload = { message: 'update-file-meta', libraryId, fileId, changes };
      await Promise.all([emit('message-from-image-viewer', payload), emit('message-from-content', payload), emit('tags-changed')]);
    }
  } catch (error) {
    toast.error(String(error));
  } finally {
    await refreshXmpStatus();
    xmpBusy.value = false;
  }
}
function handleXmpKeyDown(event: KeyboardEvent) {
  if (event.key !== 'Escape') return;
  event.preventDefault();
  event.stopImmediatePropagation();
  showXmpDialog.value = false;
}
watch(showXmpDialog, visible => {
  if (visible) {
    ui.pushInputHandler('XmpWritebackDialog');
    window.addEventListener('keydown', handleXmpKeyDown, true);
  } else {
    ui.removeInputHandler('XmpWritebackDialog');
    window.removeEventListener('keydown', handleXmpKeyDown, true);
  }
});
watch(() => libConfig._libraryId, () => {
  ++xmpRequest;
  xmpStatus.value = null;
  xmpError.value = '';
  showXmpDialog.value = false;
  if (!xmpStopped) void refreshXmpStatus();
});

const props = defineProps({
  fileList: {
    type: Array as () => any[],
    default: () => [],
  },
  selectedItemIndex: {
    type: Number,
    default: -1,
  },
  selectionCount: { type: Number, default: 0 },
  selectionSize: { type: Number, default: 0 },
  totalFileCount: {
    type: Number,
    default: 0,
  },
  totalFileSize: {
    type: Number,
    default: 0,
  },
  selectedFile: {
    type: Object as () => any,
    default: null,
  },
  isEmbedded: {
    type: Boolean,
    default: false,
  },
  showUpdateIcon: {
    type: Boolean,
    default: false,
  },
  isUpdateAnimating: {
    type: Boolean,
    default: false,
  },
  updateIcon: {
    type: String as () => 'update' | 'dot',
    default: 'update',
  },
  folderScan: {
    type: Object as () => { path: string; current: number; total: number } | null,
    default: null,
  },
  scanText: {
    type: String,
    default: '',
  },
  emptyMessage: {
    type: String,
    default: '',
  },
});

const folderScanName = computed(() => props.folderScan?.path.split(/[\\/]/).filter(Boolean).pop() || props.folderScan?.path || '');

const updateIconComponent = computed(() =>
  props.updateIcon === 'dot' ? IconUpdateDot : IconUpdate
);

const { t } = useI18n();
const menu = ref<InstanceType<typeof ContextMenu> | null>(null);
const showFieldsDialog = ref(false);
const menuItems = computed(() => [
  { label: t('statusbar.customize'), action: () => { showFieldsDialog.value = true; } },
]);
const currentFile = computed(() => {
  if (props.selectedFile) return props.selectedFile;
  return props.fileList[props.selectedItemIndex];
});
const normalizedRotate = computed(() => ((Number(currentFile.value?.rotate || 0) % 360) + 360) % 360);
const itemPosition = computed(() => {
  const total = props.totalFileCount.toLocaleString();
  return props.selectionCount || props.selectedItemIndex < 0 ? total : `${(props.selectedItemIndex + 1).toLocaleString()} / ${total}`;
});
const isLivePhoto = computed(() =>
  currentFile.value?.media_subtype === 'live_photo' && !!currentFile.value?.live_photo_video_path
);
const rawPairBadge = computed(() => currentFile.value?.media_subtype === 'raw_jpeg_pair'
  ? formatRawPairBadge(currentFile.value.live_photo_video_path)
  : '');
const hasRealSelectedFile = computed(() => {
  const file = currentFile.value;
  return !!file && !file.isPlaceholder;
});
const visibleFields = computed(() => {
  const file = currentFile.value;
  if (!file) return [];
  const dimension = file.width && file.height ? formatDimensionText(file.width, file.height, true) : '';
  const fields = {
    name: { icon: file.file_type === 1 || file.file_type === 3 ? IconPhoto : IconVideo, value: shortenFilename(file.name, 32) },
    dimension: { icon: IconAspectRatio, value: dimension && (normalizedRotate.value ? `${dimension} · ${normalizedRotate.value}°` : dimension) },
    folder: { icon: IconFolder, value: getFolderPath(file.file_path) },
    album_name: { icon: IconFolders, value: file.album_name },
    colorInfo: {
      icon: IconFile,
      value: [file.icc_profile, file.color_space, file.bit_depth > 0 ? `${file.bit_depth} bit` : ''].filter(Boolean).join(' · '),
    },
    takenDate: { icon: IconCalendarDay, value: formatTakenDate(file) },
    exposure: { icon: IconCameraAperture, value: formatCaptureSettings(file.e_focal_length, file.e_exposure_time, file.e_f_number, file.e_iso_speed, file.e_exposure_bias) },
    camera: { icon: IconCamera, value: formatCameraInfo(file.e_make, file.e_model) },
    lens: { icon: IconCameraAperture, value: file.e_lens_model },
    location: { icon: IconLocation, value: file.geo_name || file.geo_admin2 || file.geo_admin1 || file.geo_cc },
  } as Record<string, { icon: typeof IconFile; value: string }>;
  return normalizeStatusBarFields(config.settings.statusBarFields)
    .filter(field => field.visible && fields[field.key].value)
    .map(({ key }) => ({ key, ...fields[key] }));
});
const containerClass = computed(() => {
  const base = 'px-2 h-8 flex items-center justify-between text-sm cursor-default bg-base-300';
  if (props.isEmbedded) return base;
  return `${base} absolute bottom-0 left-0 right-0 z-30`;
});
const fieldsContainer = ref<HTMLElement | null>(null);
const measureContainer = ref<HTMLElement | null>(null);
const fitCount = ref(0);
const displayedFields = computed(() => visibleFields.value.slice(0, fitCount.value));
const FIELD_GAP = 16;
const MIN_LAST_FIELD_WIDTH = 32;
let fieldsResizeObserver: ResizeObserver | null = null;
let fitScheduled = false;

function scheduleFit() {
  if (fitScheduled) return;
  fitScheduled = true;
  void nextTick(() => {
    fitScheduled = false;
    measureFit();
  });
}

function measureFit() {
  if (!fieldsContainer.value || !measureContainer.value || visibleFields.value.length === 0) {
    fitCount.value = 0;
    return;
  }
  const available = fieldsContainer.value.clientWidth;
  const widths = Array.from(measureContainer.value.children, child => child.getBoundingClientRect().width);
  if (!available) {
    fitCount.value = 0;
    return;
  }
  let count = widths.length;
  while (count > 0) {
    const before = widths.slice(0, count - 1).reduce((sum, width) => sum + width, 0);
    const gaps = FIELD_GAP * Math.max(0, count - 1);
    if (before + gaps + widths[count - 1] <= available) break;
    if (before + gaps + MIN_LAST_FIELD_WIDTH <= available) break;
    count--;
  }
  fitCount.value = count;
}

onMounted(() => {
  void startXmpUpdates();
  fieldsResizeObserver = new ResizeObserver(scheduleFit);
  if (fieldsContainer.value) fieldsResizeObserver.observe(fieldsContainer.value);
  scheduleFit();
});
onBeforeUnmount(() => {
  xmpStopped = true;
  ui.removeInputHandler('XmpWritebackDialog');
  window.removeEventListener('keydown', handleXmpKeyDown, true);
  clearTimeout(xmpTimer);
  clearTimeout(xmpRefreshTimer);
  unlistenXmp?.();
  fieldsResizeObserver?.disconnect();
});
watch(fieldsContainer, (element) => {
  fieldsResizeObserver?.disconnect();
  if (element) fieldsResizeObserver?.observe(element);
  scheduleFit();
}, { flush: 'post' });
watch(visibleFields, scheduleFit, { deep: true });
</script>
