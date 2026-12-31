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

    <!-- Unified lower-right background activity pill + stacked popover -->
    <div v-if="activitySummary.count > 0" ref="activityContainerRef" class="relative ml-2 shrink-0 max-w-[45%]">
      <button
        type="button"
        class="max-w-full px-2 py-0.5 flex items-center gap-1.5 rounded-full text-xs font-mono cursor-pointer transition-colors"
        :class="[
          showActivityPopover ? 'bg-base-200 ring-1 ring-base-content/15' : 'bg-base-300 hover:bg-base-200/80',
          activitySummary.hasWarning && !activitySummary.hasRunning ? 'text-warning' : 'text-primary',
        ]"
        :title="activityPillTooltip"
        :aria-expanded="showActivityPopover"
        aria-haspopup="dialog"
        @click.stop="toggleActivityPopover"
      >
        <component
          :is="activityPillIcon"
          class="t-icon-size-xs shrink-0"
          :class="{ 'animate-spin': activitySummary.hasRunning }"
          aria-hidden="true"
        />
        <template v-if="singleTask">
          <span class="shrink-0">{{ singleTask.title }}</span>
          <span v-if="singleTask.detail" class="min-w-0 max-w-36 truncate opacity-80">· {{ singleTask.detail }}</span>
          <span v-if="singleTaskProgress" class="shrink-0 tabular-nums">· {{ singleTaskProgress }}</span>
        </template>
        <template v-else>
          <span class="truncate tabular-nums">{{ activitySummary.pillText }}</span>
          <span
            v-if="activitySummary.hasWarning"
            class="inline-block size-1.5 shrink-0 rounded-full bg-warning"
            aria-hidden="true"
          ></span>
        </template>
        <IconArrowUp
          class="size-3 shrink-0 opacity-60 transition-transform duration-150"
          :class="{ 'rotate-180': showActivityPopover }"
          aria-hidden="true"
        />
      </button>

      <div
        v-if="showActivityPopover"
        role="dialog"
        :aria-label="$t('statusbar.activity.title')"
        class="absolute right-0 bottom-full mb-1.5 z-50 w-96 max-w-[calc(100vw-1rem)] rounded-box border border-base-content/15 bg-base-200/95 shadow-xl backdrop-blur-md text-base-content"
        @click.stop
      >
        <div class="flex items-center justify-between gap-2 px-3 py-2 border-b border-base-content/10">
          <div class="flex items-center gap-2 min-w-0">
            <span class="text-xs font-semibold tracking-wide text-base-content/85 truncate">{{ $t('statusbar.activity.title') }}</span>
            <span class="inline-flex items-center justify-center rounded-full bg-base-300 px-1.5 py-0.5 text-[11px] font-mono tabular-nums text-base-content/70">
              {{ activitySummary.count }}
            </span>
          </div>
          <button
            type="button"
            class="p-0.5 rounded hover:bg-base-300 text-base-content/60 hover:text-base-content cursor-pointer"
            :aria-label="$t('msgbox.close')"
            @click="showActivityPopover = false"
          >
            <IconClose class="size-3.5" />
          </button>
        </div>

        <ul class="max-h-72 overflow-y-auto divide-y divide-base-content/10">
          <li
            v-for="task in activitySummary.tasks"
            :key="task.id"
            class="px-3 py-2.5 flex flex-col gap-1.5"
            :title="task.tooltip || undefined"
          >
            <div class="flex items-center justify-between gap-2 min-w-0">
              <div class="flex items-center gap-1.5 min-w-0 flex-1">
                <component
                  :is="getTaskIcon(task)"
                  class="size-3.5 shrink-0"
                  :class="getTaskIconClass(task)"
                  aria-hidden="true"
                />
                <span class="text-xs font-medium text-base-content shrink-0">{{ task.title }}</span>
                <span v-if="task.detail" class="text-xs text-base-content/60 truncate min-w-0">· {{ task.detail }}</span>
              </div>
              <div class="flex items-center gap-2 shrink-0">
                <span
                  v-if="formatActivityProgress(task)"
                  class="text-[11px] font-mono tabular-nums"
                  :class="task.status === 'warning' ? 'text-warning' : 'text-base-content/70'"
                >
                  {{ formatActivityProgress(task) }}
                </span>
                <button
                  v-if="task.actionLabel"
                  type="button"
                  class="btn btn-xs btn-ghost h-5 min-h-0 px-1.5 text-[11px]"
                  @click="handleTaskAction(task.id)"
                >
                  {{ task.actionLabel }}
                </button>
              </div>
            </div>
            <progress
              v-if="task.status === 'running' || computeActivityPercent(task) !== null"
              class="progress h-1.5 w-full"
              :class="task.status === 'warning' ? 'progress-warning' : task.status === 'paused' ? 'progress-neutral' : 'progress-primary'"
              :value="computeActivityPercent(task) ?? undefined"
              max="100"
            ></progress>
          </li>
        </ul>
      </div>
    </div>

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
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { config, libConfig } from '@/common/config';
import { invoke } from '@tauri-apps/api/core';
import { emit, listen, type UnlistenFn } from '@tauri-apps/api/event';
import { useUIStore } from '@/stores/uiStore';
import { useActivityStore } from '@/stores/activityStore';
import {
  computeActivityPercent,
  formatActivityProgress,
  formatSingleActivitySummary,
  summarizeActivityTasks,
  type ActivityTask,
} from '@/common/activityCenter';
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
  IconArrowUp,
  IconClose,
  IconPhoto,
  IconVideo,
  IconList,
  IconLivePhoto,
  IconPause,
  IconUpdate,
  IconUpdateAlert,
  IconUpdateDot,
  IconCalendarDay,
  IconCameraAperture,
  IconCamera,
  IconLocation,
  IconFile,
  IconFolder,
  IconFolders,
} from '@/common/icons';

interface XmpWritebackStatus {
  libraryId: string;
  pending: number;
  failed: number;
  failures: { fileId: number; error: string; conflict: boolean }[];
}
const ui = useUIStore();
const activityStore = useActivityStore();
const toast = useToast();
const { t } = useI18n();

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

const showActivityPopover = ref(false);
const activityContainerRef = ref<HTMLElement | null>(null);

const unifiedTasks = computed<ActivityTask[]>(() => {
  const list: ActivityTask[] = [...activityStore.activeTasks];
  if (xmpStatus.value && xmpStatus.value.pending > 0) {
    const failed = xmpStatus.value.failed;
    const waiting = xmpWaiting.value;
    if (failed > 0) {
      list.push({
        id: 'xmp-writeback',
        title: t('settings.metadata.failed_short', { count: failed }),
        detail: waiting > 0 ? t('settings.metadata.pending_short', { count: waiting }) : undefined,
        status: 'warning',
        priority: 5,
        actionLabel: t('statusbar.activity.review'),
        tooltip: t('settings.metadata.tasks_title'),
      });
    } else if (waiting > 0) {
      list.push({
        id: 'xmp-writeback',
        title: t('statusbar.activity.saving_xmp'),
        current: waiting,
        status: 'running',
        priority: 80,
        actionLabel: t('statusbar.activity.review'),
        tooltip: t('settings.metadata.tasks_title'),
      });
    }
  }
  return list;
});

const activitySummary = computed(() =>
  summarizeActivityTasks(unifiedTasks.value, count => t('statusbar.activity.processes_running', { count })),
);
const singleTask = computed(() => (activitySummary.value.count === 1 ? activitySummary.value.tasks[0] : null));
const singleTaskProgress = computed(() => (singleTask.value ? formatActivityProgress(singleTask.value) : ''));
const activityPillIcon = computed(() => {
  if (activitySummary.value.hasRunning) return IconUpdate;
  if (activitySummary.value.hasWarning) return IconUpdateAlert;
  return IconUpdateDot;
});
const activityPillTooltip = computed(() => {
  if (activitySummary.value.count === 0) return '';
  if (singleTask.value) {
    return singleTask.value.tooltip || formatSingleActivitySummary(singleTask.value);
  }
  return activitySummary.value.tasks.map(formatSingleActivitySummary).join('\n');
});

function getTaskIcon(task: ActivityTask) {
  if (task.status === 'running') return IconUpdate;
  if (task.status === 'warning') return IconUpdateAlert;
  if (task.status === 'paused') return IconPause;
  return IconUpdateDot;
}

function getTaskIconClass(task: ActivityTask) {
  if (task.status === 'running') return 'animate-spin text-primary';
  if (task.status === 'warning') return 'text-warning';
  return 'text-base-content/60';
}

function toggleActivityPopover() {
  showActivityPopover.value = !showActivityPopover.value;
}

function handleTaskAction(taskId: string) {
  if (taskId === 'xmp-writeback') {
    showActivityPopover.value = false;
    openXmpDialog();
    return;
  }
  activityStore.triggerTaskAction(taskId);
}

function handleActivityOutsidePointerDown(event: PointerEvent) {
  if (!showActivityPopover.value) return;
  const target = event.target as Node | null;
  if (target && activityContainerRef.value?.contains(target)) return;
  showActivityPopover.value = false;
}

function handleActivityKeyDown(event: KeyboardEvent) {
  if (!showActivityPopover.value || event.key !== 'Escape') return;
  event.preventDefault();
  event.stopImmediatePropagation();
  showActivityPopover.value = false;
}

watch(() => activitySummary.value.count, (count) => {
  if (count === 0) {
    showActivityPopover.value = false;
  }
  scheduleFit();
});

watch(showActivityPopover, (open) => {
  if (open) {
    window.addEventListener('pointerdown', handleActivityOutsidePointerDown, true);
    window.addEventListener('keydown', handleActivityKeyDown, true);
  } else {
    window.removeEventListener('pointerdown', handleActivityOutsidePointerDown, true);
    window.removeEventListener('keydown', handleActivityKeyDown, true);
  }
});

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
  showActivityPopover.value = false;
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
  emptyMessage: {
    type: String,
    default: '',
  },
});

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
  window.removeEventListener('pointerdown', handleActivityOutsidePointerDown, true);
  window.removeEventListener('keydown', handleActivityKeyDown, true);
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
