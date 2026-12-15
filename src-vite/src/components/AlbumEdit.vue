<template>
  <ModalDialog class="w-115" :scrollable="false" :inert="relinkOpen || undefined" :title="isNewAlbum ? $t('album.edit.title_add') : $t('album.edit.title')" position-key="album-edit" @cancel="clickCancel">
    <div role="tablist" class="mx-1 mb-2 flex shrink-0 gap-4 border-b border-base-content/10" :aria-label="$t('album.edit.title')">
      <button
        v-for="tab in ['general', 'exclusions']"
        :key="tab"
        type="button"
        role="tab"
        class="-mb-px cursor-pointer border-b-2 pb-2 text-sm transition-colors"
        :class="activeTab === tab
          ? 'border-primary text-base-content/70'
          : 'border-transparent text-base-content/50 hover:text-base-content/70'"
        :aria-selected="activeTab === tab"
        @click="activeTab = tab"
      >
        {{ $t(`album.edit.tab_${tab}`) }}
      </button>
    </div>
    <section v-show="activeTab === 'general'" class="min-h-0 overflow-y-auto no-scrollbar space-y-2">
      <div class="ui-section">
        <div class="ui-section-row gap-4">
          <div class="ui-section-label w-32 shrink-0">{{ $t('album.edit.folder') }}</div>
          <div class="min-w-0 flex-1">
            <div class="h-8 flex items-center gap-2" :class="{ 'justify-end': selectedFolder !== '' }">
              <input v-if="selectedFolder !== ''"
                type="text"
                readonly
                :value="selectedFolder"
                class="w-full bg-transparent border-none p-0 text-sm text-base-content/70 focus:border-none focus:ring-0 focus:outline-none"
              />
              <button v-if="!isNewAlbum && album?.is_accessible === false" class="btn btn-sm shrink-0" :disabled="busy || isScanning" @click="openRelink">{{ t('album.relink.action') }}…</button>
              <button v-if="selectedFolder === ''"
                class="btn btn-primary btn-sm rounded-box"
                @click="clickSelectFolder"
              >
                <IconFolder class="w-4 h-4" />
                {{ $t('album.edit.select_folder') }}
              </button>
              <TButton v-if="isNewAlbum && selectedFolder !== ''"
                :icon="IconEdit"
                :tooltip="$t('album.edit.select_folder')"
                :selected="true"
                @click="clickSelectFolder"
              />
            </div>
            <p v-if="isNewAlbum && selectedFolder" class="mt-1 text-xs text-base-content/50" role="status" aria-live="polite">
              <span v-if="previewError" class="text-warning">{{ $t('album.edit.preview_unavailable') }}</span>
              <template v-else-if="previewLoading || previewCount === null">{{ $t('album.edit.files_counting') }}</template>
              <template v-else>{{ formatCount(previewCount, previewSize) }}</template>
            </p>
            <p v-if="!isNewAlbum && album?.is_accessible === false" class="mt-1 text-xs text-warning/70">{{ t('album.relink.unavailable_hint') }}</p>
          </div>
        </div>

        <div class="ui-section-row gap-4">
          <div class="ui-section-label w-32 shrink-0">{{ $t('album.edit.name') }}</div>
          <div class="flex min-w-0 flex-1 items-center justify-end">
            <input
              ref="inputNameRef"
              v-model="inputNameValue"
              type="text"
              maxlength="255"
              :disabled="selectedFolder === ''"
              class="input input-xs w-full px-1.5 text-sm font-medium"
            />
          </div>
        </div>

        <div class="ui-section-row items-start gap-4">
          <div class="ui-section-label w-32 shrink-0 pt-1">{{ $t('album.edit.description') }}</div>
          <div class="min-w-0 flex-1">
            <textarea
              v-model="inputDescriptionValue"
              rows="2"
              maxlength="1024"
              :placeholder="$t('album.edit.description_placeholder')"
              :disabled="selectedFolder === ''"
              class="textarea textarea-sm min-h-14 max-h-50 w-full px-1.5 text-sm font-medium"
            ></textarea>
          </div>
        </div>

      </div>

      <div v-if="isNewAlbum" class="flex items-center gap-1 px-1">
        <label class="flex items-center gap-2 text-sm cursor-pointer">
          <input v-model="scanImmediately" type="checkbox" class="checkbox checkbox-xs" :disabled="busy" />
          {{ $t('album.edit.scan_immediately') }}
        </label>
        <InfoTooltip v-if="activeTab === 'general'" :label="$t('album.edit.scan_immediately')" :text="$t('album.edit.scan_immediately_hint')" />
      </div>

      <div v-if="!isNewAlbum && selectedFolder" class="ui-section space-y-2">
        <div class="ui-section-header flex flex-wrap items-center justify-between gap-2">
          <span>{{ $t('album.edit.section_scan') }}</span>
          <span class="text-sm font-normal text-base-content/70">
            <template v-if="isScanning">
              {{ scanTotalCount > 0
                ? formatCount(scanDisplayCount, scanTotalSize, 'items')
                : $t('album.edit.scanning') }}
            </template>
            <template v-else>
              {{ indexedStats ? formatCount(scanDisplayCount, indexedStats[1] + skippedFileSize + failedFileSize, 'items')
                : $t(indexedStats === undefined ? 'album.edit.items_counting' : 'album.edit.stats_unavailable') }}
            </template>
          </span>
        </div>
        <progress v-if="isScanning && scanTotalCount <= 0" class="progress progress-primary w-full" :aria-label="$t('album.edit.scanning')"></progress>
        <div v-else-if="scanBarTotal > 0" class="flex h-2 overflow-hidden rounded-full bg-base-content/10" role="img" :aria-label="scanBarDescription">
          <span v-for="segment in scanSegments" :key="segment.key" :class="segment.color" :style="{ width: `${segment.count / scanBarTotal * 100}%` }" aria-hidden="true"></span>
        </div>
        <div v-if="isScanning || indexedStats" class="grid grid-cols-2 gap-x-4 gap-y-2 text-sm">
          <span v-for="segment in scanSegments" :key="segment.key" class="flex min-w-0 items-center gap-1.5" :class="segment.key === 'failed' ? 'text-error/70' : 'text-base-content/70'">
            <span class="size-2 shrink-0 rounded-full" :class="segment.color" aria-hidden="true"></span>
            <span>{{ $t(segment.label) }} {{ segment.count.toLocaleString() }}</span>
            <InfoTooltip v-if="segment.key === 'skipped' && activeTab === 'general'" :hover-delay="500" :label="$t(segment.label)" :text="$t(`${segment.label}_hint`)" />
          </span>
        </div>
        <p v-if="!isScanning" class="ui-section-label-desp">
          {{ hasFullScan ? `${$t('album.edit.last_full_scan')}: ${lastScanTime}` : $t('album.edit.not_fully_scanned') }}
        </p>
      </div>
    </section>

    <section v-show="activeTab === 'exclusions'" class="flex min-h-0 min-w-0 flex-1 flex-col gap-2 overflow-hidden text-sm">
      <fieldset :disabled="busy || !selectedFolder" class="flex min-h-0 min-w-0 w-full flex-1 flex-col">
        <div class="ui-section flex min-h-0 min-w-0 w-full flex-col">
          <div class="ui-section-row min-h-8 justify-between gap-4">
            <div class="ui-section-label flex shrink-0 items-center gap-1">
              <span>{{ $t('album.edit.file_types') }}</span>
              <InfoTooltip :hover-delay="500" :label="$t('album.edit.file_types')" :text="$t('album.edit.file_types_hint')" />
            </div>
            <div class="flex min-w-0 flex-wrap items-center justify-end gap-x-4 gap-y-1">
              <label v-for="type in fileTypeOptions" :key="type.value" class="flex items-center gap-1.5 cursor-pointer">
                <input v-model="excludedFileTypes" type="checkbox" :value="type.value" class="checkbox checkbox-primary checkbox-xs" />
                {{ $t(type.label) }}
              </label>
            </div>
          </div>
          <p v-if="fileTypes === 0" class="text-right text-xs text-error">{{ $t('album.edit.file_types_required') }}</p>

          <div class="ui-section-row min-h-8 justify-between gap-4">
            <div class="ui-section-label flex shrink-0 items-center gap-1">
              <label for="album-pixel-filter">{{ $t('album.edit.pixel_filter') }}</label>
              <InfoTooltip :hover-delay="500" :label="$t('album.edit.pixel_filter')" :text="$t('album.edit.pixel_hint')" />
            </div>
            <select id="album-pixel-filter" v-model="smallImageFilter" class="select select-bordered select-sm w-auto shrink-0">
              <option :value="0">{{ $t('album.edit.filter_off') }}</option>
              <option v-for="size in [160, 320, 640]" :key="size" :value="size">{{ size }} px</option>
            </select>
          </div>

          <div class="flex min-h-0 min-w-0 w-full flex-col gap-2">
            <div class="ui-section-label flex items-center gap-1">
              <span>{{ $t('album.edit.excluded_folders') }}</span>
              <InfoTooltip :hover-delay="500" :label="$t('album.edit.excluded_folders')" :text="$t('album.edit.excluded_hint')" />
            </div>
            <SearchInput
              v-if="showFolderSearch"
              v-model="folderSearch"
              class="w-full min-w-0 shrink-0"
              :placeholder="$t('album.edit.search_folders')"
            />
            <p v-if="foldersLoading" class="text-base-content/50">{{ $t('album.edit.loading_folders') }}</p>
            <p v-else-if="foldersError" class="text-warning">{{ $t('album.edit.folders_unavailable') }}</p>
            <p v-else-if="!visibleFolderNodes.length && !folderSearch.trim()" class="text-base-content/50">{{ $t('album.edit.no_subfolders') }}</p>
            <div v-if="selectedFolder && (visibleFolderNodes.length > 0 || folderSearch.trim())" class="min-h-0 min-w-0 w-full max-h-40 overflow-y-auto overflow-x-hidden overscroll-contain rounded-box border border-base-content/5 bg-base-100/30 p-1">
              <div
                v-for="node in visibleFolderNodes"
                :key="node.relPath"
                class="group flex h-7 w-full min-w-0 items-center gap-1 rounded-box pr-2 text-sm text-base-content/70 transition-colors hover:bg-base-content/5 hover:text-base-content"
                :style="{ paddingLeft: `${(!folderSearch.trim() ? node.depth : 0) * 16 + 4}px` }"
                :title="node.relPath"
              >
                <button
                  type="button"
                  class="flex size-6 shrink-0 items-center justify-center rounded"
                  :class="node.hasSubfolders ? 'cursor-pointer hover:bg-base-content/10' : 'opacity-0 pointer-events-none'"
                  :tabindex="node.hasSubfolders ? 0 : -1"
                  :aria-label="node.relPath"
                  :aria-expanded="node.hasSubfolders ? node.expanded : undefined"
                  @click.stop="toggleFolderExpand(node)"
                >
                  <span v-if="node.loading" class="loading loading-spinner loading-xs" aria-hidden="true"></span>
                  <IconRight v-else class="album-tree-chevron" :class="{ 'rotate-90': node.expanded }" />
                </button>
                <label class="flex min-w-0 flex-1 items-center gap-2" :class="node.inherited ? 'cursor-default opacity-60' : 'cursor-pointer'">
                  <input
                    type="checkbox"
                    :checked="node.excluded || node.inherited"
                    :disabled="node.inherited"
                    class="checkbox checkbox-primary checkbox-xs shrink-0"
                    @change="toggleFolderExcluded(node)"
                  />
                  <IconFolder class="size-4 shrink-0" />
                  <span class="min-w-0 flex-1 truncate" :class="{ 'italic text-warning/80': node.unavailable }">
                    {{ folderSearch.trim() && node.depth > 0 ? node.relPath : node.name }}
                  </span>
                </label>
              </div>
            </div>
          </div>
        </div>
      </fieldset>

      <div v-if="selectedFolder && activeTab === 'exclusions'" class="ui-section shrink-0 border-t border-base-content/10 pt-2" role="status" aria-live="polite" :aria-busy="previewLoading">
        <div class="flex flex-wrap items-center justify-between gap-x-4 gap-y-1 text-xs text-base-content/70">
          <span v-if="previewError" class="text-warning">{{ $t('album.edit.preview_unavailable') }}</span>
          <template v-else>
            <div class="flex items-center gap-1.5">
              <span class="text-base-content/50">{{ $t('album.edit.files_to_scan') }}:</span>
              <span v-if="previewLoading" class="loading loading-spinner loading-xs text-base-content/50" :aria-label="$t('album.edit.preview_updating')"></span>
              <span v-else-if="previewCount !== null">{{ formatCount(previewCount, previewSize) }}</span>
            </div>
            <div class="flex items-center gap-1.5">
              <span class="text-base-content/50">{{ $t('album.edit.excluded_files') }}:</span>
              <span v-if="previewLoading" class="loading loading-spinner loading-xs text-base-content/50" :aria-label="$t('album.edit.preview_updating')"></span>
              <span v-else-if="excludedPreviewCount !== null">{{ formatCount(excludedPreviewCount, excludedPreviewSize) }}</span>
            </div>
          </template>
        </div>
      </div>
    </section>

    <p v-if="validationError" class="mt-3 px-1 shrink-0 text-xs text-error" role="alert">{{ $t(validationError) }}</p>

    <!-- cancel and OK buttons -->
    <div class="mt-4 flex shrink-0 justify-end gap-4">
      <button 
        class="t-button-default"
        :disabled="busy"
        @mouseup.left.stop.prevent="clickCancel"
        @click="!$event.detail && clickCancel()"
      >
        {{ $t('msgbox.cancel') }}
      </button>
      <button 
        class="t-button-primary"
        :disabled="busy || inputNameValue.trim().length === 0 || selectedFolder.length === 0 || fileTypes === 0"
        @mouseup.left.stop.prevent="clickOk"
        @click="!$event.detail && clickOk()"
      >
        {{ filtersChanged && !isNewAlbum ? $t('album.edit.save_update') : $t('msgbox.ok') }}
      </button>
    </div>
  </ModalDialog>
  <AlbumRelinkDialog v-if="relinkOpen" :album="album" @cancel="relinkOpen = false" @relinked="handleRelinked" />
</template>

<script setup lang="ts">

import { ref, watch, onMounted, onUnmounted, computed } from 'vue';
import { useI18n } from 'vue-i18n';
import { countFolder, getAlbumScanCounts, getQueryCountAndSum, getAlbum, getAllAlbums, listAlbumSubfolders, listenIndexProgress, listenIndexFinished } from '@/common/api';
import { listen } from '@tauri-apps/api/event';
import { libConfig } from '@/common/config';
import { formatFileSize, formatTimestamp, openFolderDialog, getFolderName, isWithinRootPath } from '@/common/utils';
import { useUIStore } from '@/stores/uiStore';
import { useLibraryStore } from '@/stores/libraryStore';
import { getAlbumScanState } from '@/common/scanStatus';

import ModalDialog from '@/components/ModalDialog.vue';
import AlbumRelinkDialog from '@/components/AlbumRelinkDialog.vue';
import TButton from '@/components/TButton.vue';
import InfoTooltip from '@/components/InfoTooltip.vue';
import SearchInput from '@/components/SearchInput.vue';
import {
  buildVisibleExcludedFolderNodes,
  collectAncestorPaths,
  joinFsPath,
  normalizeExcludedFolders,
  type AlbumSubfolderEntry,
  type ExcludedFolderTreeNode,
} from '@/common/excludedFoldersTree';
import { IconFolder, IconEdit, IconRight } from '@/common/icons';

const props = defineProps({
  busy: { type: Boolean, default: false },
  albumId: {
    type: Number,
    required: true
  },
  initialFolderPath: {
    type: String, 
    default: '' 
  },
});

const emit = defineEmits(['ok', 'cancel']);
const uiStore = useUIStore();
const libStore = useLibraryStore();
const { t } = useI18n();
const isNewAlbum = computed(() => props.albumId <= 0);
const album = ref<any>(null);
const scanImmediately = ref(true);
const hasFullScan = computed(() => Number(album.value?.last_scan_time || 0) > 0);
const indexedStats = ref<[number, number] | null>();
let indexedStatsRequest = 0;

async function refreshIndexedStats() {
  if (isNewAlbum.value || !album.value?.path) return;
  const request = ++indexedStatsRequest;
  const libraryId = libConfig._libraryId;
  const [result, counts] = await Promise.all([getQueryCountAndSum({
    searchFileName: '', searchFileType: 0, sortType: 0, sortOrder: 0,
    searchAllSubfolders: album.value.path, searchFolder: '',
    startDate: 0, endDate: 0, calendarSort: 0,
    make: '', model: '', lensMake: '', lensModel: '',
    locationAdmin1: '', locationName: '', isFavorite: false, rating: -1, tagId: 0,
    browserFilters: {},
  }), getAlbumScanCounts(props.albumId)]);
  if (!disposed && request === indexedStatsRequest && libraryId === libConfig._libraryId) {
    indexedStats.value = result && counts ? result : null;
    if (counts) {
      skippedFileCount.value = counts.skippedCount;
      skippedFileSize.value = counts.skippedSize;
      failedFileCount.value = counts.failedCount;
      failedFileSize.value = counts.failedSize;
    }
  }
}
const lastScanTime = computed(() => formatTimestamp(Number(album.value?.last_scan_time || 0) / 1000, 'date_time'));

const relinkOpen = ref(false);
function openRelink() {
  clearTimeout(countTimer);
  ++countRequest;
  relinkOpen.value = true;
}
function handleRelinked(updated: any) {
  album.value = updated;
  selectedFolder.value = updated.path;
  void refreshIndexedStats();
  relinkOpen.value = false;
}

// select folder
const selectedFolder = ref('');
const validationError = ref('');
const activeTab = ref('general');
const excludedFileTypes = ref<number[]>([]);
const smallImageFilter = ref(0);
const excludedFolders = ref<string[]>([]);
const childrenByParent = ref<Record<string, AlbumSubfolderEntry[]>>({});
const expandedFolderPaths = ref<Set<string>>(new Set());
const loadingFolderPaths = ref<Set<string>>(new Set());
const folderSearch = ref('');
const foldersLoading = ref(false);
const foldersError = ref(false);
const fileTypeOptions = [
  { value: 1, label: 'album.edit.images' },
  { value: 4, label: 'album.edit.raw' },
  { value: 2, label: 'album.edit.videos' },
];
// Persist the existing inclusion mask; only the checkbox presentation is inverted.
const fileTypes = computed(() => 7 & ~excludedFileTypes.value.reduce((mask, type) => mask | type, 0));
const filters = computed(() => ({
  fileTypes: fileTypes.value,
  smallImageFilter: smallImageFilter.value,
  excludedFolders: normalizeExcludedFolders(excludedFolders.value),
}));
const initialFilters = ref(JSON.stringify(filters.value));
const filtersChanged = computed(() => JSON.stringify(filters.value) !== initialFilters.value);
const visibleFolderNodes = computed(() =>
  buildVisibleExcludedFolderNodes({
    rootFsPath: selectedFolder.value,
    childrenByParent: childrenByParent.value,
    expandedPaths: expandedFolderPaths.value,
    loadingPaths: loadingFolderPaths.value,
    excludedPaths: excludedFolders.value,
    searchQuery: folderSearch.value,
  }),
);
const showFolderSearch = computed(() => folderSearch.value.trim().length > 0 || visibleFolderNodes.value.length > 8);

async function loadFolderChildren(relPath: string, request: number): Promise<boolean> {
  if (!selectedFolder.value || relPath in childrenByParent.value || loadingFolderPaths.value.has(relPath)) {
    return relPath in childrenByParent.value;
  }
  loadingFolderPaths.value = new Set([...loadingFolderPaths.value, relPath]);
  try {
    const entries = await listAlbumSubfolders(joinFsPath(selectedFolder.value, relPath)) as AlbumSubfolderEntry[];
    if (request !== folderRequest || disposed) return false;
    childrenByParent.value = { ...childrenByParent.value, [relPath]: entries };
    return true;
  } catch {
    return false;
  } finally {
    if (loadingFolderPaths.value.has(relPath)) {
      const next = new Set(loadingFolderPaths.value);
      next.delete(relPath);
      loadingFolderPaths.value = next;
    }
  }
}

function toggleFolderExpand(node: ExcludedFolderTreeNode) {
  if (!node.hasSubfolders) return;
  const next = new Set(expandedFolderPaths.value);
  if (next.has(node.relPath)) {
    next.delete(node.relPath);
    expandedFolderPaths.value = next;
    return;
  }
  next.add(node.relPath);
  expandedFolderPaths.value = next;
  if (!(node.relPath in childrenByParent.value)) {
    void loadFolderChildren(node.relPath, folderRequest);
  }
}

function toggleFolderExcluded(node: ExcludedFolderTreeNode) {
  if (node.inherited) return;
  const exists = excludedFolders.value.includes(node.relPath);
  excludedFolders.value = exists
    ? excludedFolders.value.filter(path => path !== node.relPath)
    : [...excludedFolders.value, node.relPath];
}
let folderRequest = 0;
let countRequest = 0;
let countTimer: ReturnType<typeof setTimeout> | undefined;

const previewCount = ref<number | null>(null);
const previewSize = ref(0);
const excludedPreviewCount = ref<number | null>(null);
const excludedPreviewSize = ref(0);
const previewLoading = ref(false);
const previewError = ref(false);
// Reuse recent results within this dialog; serialize disk probes so rapid edits
// queue only the latest settings instead of starting concurrent directory walks.
const previewCache = new Map<string, { result: number[]; time: number }>();
let countRunning = false;
let disposed = false;

async function getPreviewCounts(path: string, settings: typeof filters.value) {
  const key = JSON.stringify([path, settings]);
  const cached = previewCache.get(key);
  if (cached && Date.now() - cached.time < 30000) return cached.result;
  const result = await countFolder(path, settings);
  if (result && !disposed) {
    previewCache.set(key, { result, time: Date.now() });
    if (previewCache.size > 32) previewCache.delete(previewCache.keys().next().value!);
  }
  return result;
}

async function refreshCount() {
  if (countRunning || disposed || relinkOpen.value || !selectedFolder.value) return;
  const request = countRequest;
  const path = selectedFolder.value;
  const settings = JSON.parse(JSON.stringify(filters.value));
  countRunning = true;
  try {
    if (disposed || request !== countRequest) return;
    const result = await getPreviewCounts(path, settings);
    if (disposed) return;
    if (request !== countRequest) return;
    // Subtract the remaining candidates from the unfiltered scope. Overlapping
    // type, pixel and folder rules therefore exclude each file only once.
    const baseline = result ? await getPreviewCounts(path, { fileTypes: 7, smallImageFilter: 0, excludedFolders: [] }) : null;
    if (disposed || request !== countRequest) return;
    previewError.value = !result || !baseline;
    if (result && baseline) {
      excludedPreviewCount.value = Math.max(0, baseline[5] - result[5]);
      excludedPreviewSize.value = Math.max(0, baseline[6] - result[6]);
      previewCount.value = result[5];
      previewSize.value = result[6];
    }
  } catch {
    if (!disposed && request === countRequest) previewError.value = true;
  } finally {
    countRunning = false;
    if (!disposed && request === countRequest) previewLoading.value = false;
    else if (!disposed) {
      clearTimeout(countTimer);
      countTimer = setTimeout(refreshCount, 300);
    }
  }
}

function schedulePreview(reset = false) {
  ++countRequest;
  clearTimeout(countTimer);
  if (reset) {
    previewCount.value = null;
    excludedPreviewCount.value = null;
    excludedPreviewSize.value = 0;
    previewSize.value = 0;
  }
  previewError.value = false;
  previewLoading.value = !!selectedFolder.value;
  countTimer = setTimeout(refreshCount, 300);
}
watch([fileTypes, excludedFolders, smallImageFilter], () => schedulePreview(), { deep: true });


// input 
const inputNameRef = ref<HTMLInputElement | null>(null);
const inputNameValue = ref('');
const inputDescriptionValue = ref('');

// indexing progress
const indexedCount = ref(0);
const skippedCount = ref(0);
const failedCount = ref(0);
const scanTotalCount = ref(-1);
const scanTotalSize = ref(0);
const skippedFileCount = ref(0);
const skippedFileSize = ref(0);
const failedFileCount = ref(0);
const failedFileSize = ref(0);
const isScanning = computed(() => {
  if (isNewAlbum.value) return false;
  return getAlbumScanState({
    albumId: props.albumId,
    albumQueue: libStore.index.albumQueue as any[],
    pausedAlbumIds: libStore.index.pausedAlbumIds as any[],
    status: Number(libStore.index.status || 0),
  }) === 'scanning';
});

const scanDisplayCount = computed(() => isScanning.value
  ? indexedCount.value + skippedCount.value + failedCount.value
  : Number(indexedStats.value?.[0] || 0) + skippedFileCount.value + failedFileCount.value);
const indexedSummaryCount = computed(() => Math.max(0, isScanning.value
  ? indexedCount.value
  : Number(indexedStats.value?.[0] || 0)));
const displaySkippedCount = computed(() => isScanning.value ? skippedCount.value : skippedFileCount.value);
const displayFailedCount = computed(() => isScanning.value ? failedCount.value : failedFileCount.value);

const scanBarTotal = computed(() => Math.max(0, scanDisplayCount.value,
  isScanning.value ? scanTotalCount.value : 0));
const scanSegments = computed(() => [
  { key: 'indexed', label: 'album.edit.indexed_files', count: indexedSummaryCount.value,
    color: 'bg-primary' },
  { key: 'skipped', label: 'album.edit.skipped_files', count: displaySkippedCount.value,
    color: 'bg-base-content/40' },
  { key: 'failed', label: 'album.edit.failed_files', count: displayFailedCount.value,
    color: 'bg-error' },
  { key: 'pending', label: 'album.edit.pending_files', count: isScanning.value
    ? Math.max(0, scanBarTotal.value - scanDisplayCount.value) : 0,
    color: 'bg-base-content/10' },
].filter(segment => segment.count > 0));
const scanBarDescription = computed(() => scanSegments.value
  .map(segment => `${t(segment.label)} ${segment.count.toLocaleString()}`).join(', '));

const formatCount = (count: number, size: number, unit: 'files' | 'items' = 'files') => size > 0
  ? t(`album.edit.${unit}_count`, { count: count.toLocaleString(), size: formatFileSize(size) })
  : t(`album.edit.${unit}_count_without_size`, { count: count.toLocaleString() });

let unlistenIndexProgress: (() => void) | undefined;
let unlistenIndexFinished: (() => void) | undefined;
let unlistenFolderScanned: (() => void) | undefined;

watch(() => selectedFolder.value, async (newPath) => {
  validationError.value = '';
  skippedFileCount.value = 0;
  skippedFileSize.value = 0;
  failedFileCount.value = 0;
  failedFileSize.value = 0;
  const request = ++folderRequest;
  childrenByParent.value = {};
  expandedFolderPaths.value = new Set();
  loadingFolderPaths.value = new Set();
  foldersError.value = false;
  folderSearch.value = '';
  previewCache.clear();
  if (!newPath) return;
  if (isNewAlbum.value) {
    inputNameValue.value = getFolderName(newPath);
    inputDescriptionValue.value = '';
    excludedFolders.value = [];
  }
  schedulePreview(true);
  foldersLoading.value = true;
  try {
    const ok = await loadFolderChildren('', request);
    if (request !== folderRequest || disposed) return;
    if (!ok) {
      foldersError.value = true;
      return;
    }
    // Expand saved nested exclusions so they appear checked in place within the tree.
    for (const ancestor of collectAncestorPaths(excludedFolders.value)) {
      if (request !== folderRequest || disposed) return;
      if (await loadFolderChildren(ancestor, request)) {
        expandedFolderPaths.value = new Set([...expandedFolderPaths.value, ancestor]);
      }
    }
  } finally {
    if (request === folderRequest && !disposed) foldersLoading.value = false;
  }
});

onMounted(async () => {
  window.addEventListener('keydown', handleKeyDown);
  uiStore.pushInputHandler('AlbumEdit');
  
  // listen for index progress
  unlistenIndexProgress = await listenIndexProgress((event: any) => {
    const { album_id, current, skipped, failed, scan_total, scan_total_size } = event.payload;
    if (Number(album_id) === Number(props.albumId)) {
      indexedCount.value = current;
      skippedCount.value = Number(skipped || 0);
      failedCount.value = Number(failed || 0);
      scanTotalCount.value = Number(scan_total || 0);
      scanTotalSize.value = Number(scan_total_size || 0);
    }
  });

  if (disposed) { unlistenIndexProgress?.(); return; }

  // Refresh saved scan statistics without overwriting unsaved form fields.
  unlistenIndexFinished = await listenIndexFinished(async (event: any) => {
    if (Number(event.payload.album_id) !== Number(props.albumId)) return;
    const updated = await getAlbum(props.albumId);
    if (disposed || !updated) return;
    album.value = updated;
    void refreshIndexedStats();
    previewCache.clear();
    schedulePreview();
  });
  if (disposed) { unlistenIndexFinished?.(); return; }

  unlistenFolderScanned = await listen<{ libraryId: string; albumId: number }>('album-folder-scanned', ({ payload }) => {
    if (payload.libraryId === libConfig._libraryId && payload.albumId === props.albumId) void refreshIndexedStats();
  });
  if (disposed) { unlistenFolderScanned?.(); return; }

  if (isNewAlbum.value) {
    selectedFolder.value = props.initialFolderPath;
  } else {
    album.value = await getAlbum(props.albumId);
    if (disposed || !album.value) return;
    inputNameValue.value = album.value.name || '';
    inputDescriptionValue.value = album.value.description || '';
    excludedFileTypes.value = [1, 4, 2].filter(type => (Number(album.value.file_types ?? 7) & type) === 0);
    smallImageFilter.value = Number(album.value.small_image_filter || 0);
    excludedFolders.value = [...(album.value.excluded_folders || [])];
    initialFilters.value = JSON.stringify(filters.value);
    selectedFolder.value = album.value.path || '';
    void refreshIndexedStats();
  }

  if (selectedFolder.value) {
    setTimeout(() => {
      inputNameRef.value?.focus();
    }, 50); // 50ms delay
  }
});

onUnmounted(() => {
  disposed = true;
  ++folderRequest;
  ++countRequest;
  clearTimeout(countTimer);
  window.removeEventListener('keydown', handleKeyDown);
  uiStore.removeInputHandler('AlbumEdit');
  
  if (unlistenIndexProgress) unlistenIndexProgress();
  if (unlistenIndexFinished) unlistenIndexFinished();
  unlistenFolderScanned?.();
});

const clickSelectFolder = async () => {
  const folderPath = await openFolderDialog();
  if (folderPath) {
    selectedFolder.value = folderPath;
    // Auto focus name input after folder selected
    setTimeout(() => {
      inputNameRef.value?.focus();
    }, 100);
  }
};

function handleKeyDown(event: KeyboardEvent) {
  if (!uiStore.isInputActive('AlbumEdit')) return;

  if (relinkOpen.value) return;
  const { key } = event;
  const activeElement = document.activeElement;

  switch (key) {
    case 'Enter':
      // Let tab buttons and Exclusion controls handle Enter without saving.
      if ((activeElement === inputNameRef.value) || activeElement === document.body) {
        event.preventDefault();
        clickOk();
      }
      break;
    case 'Escape':
      clickCancel();
      break;
    default:
      break;
  }
}

const clickOk = async () => {
  if (props.busy || fileTypes.value === 0) return;
  validationError.value = '';
  if (inputNameValue.value.trim().length > 0 && selectedFolder.value.length > 0) {
    // Check if album with this path already exists
    if (isNewAlbum.value) {
      const path = selectedFolder.value;
      const albums = await getAllAlbums();
      if (disposed || path !== selectedFolder.value) return;
      const exists = albums?.some((album: any) => album.path === selectedFolder.value);
      if (exists) {
        validationError.value = 'tooltip.album_exists';
        return;
      }
      const isNested = albums?.some((album: any) =>
        isWithinRootPath(selectedFolder.value, album.path)
        || isWithinRootPath(album.path, selectedFolder.value)
      );
      if (isNested) {
        validationError.value = 'tooltip.album_nested';
        return;
      }
    }
    
    emit(
      'ok', 
      selectedFolder.value,
      inputNameValue.value, 
      inputDescriptionValue.value ? inputDescriptionValue.value : '',
      isNewAlbum.value,
      filters.value,
      filtersChanged.value,
      scanImmediately.value
    );
  }
};

const clickCancel = () => {
  if (relinkOpen.value) return;
  if (props.busy) return;
  emit('cancel');
};

</script>
