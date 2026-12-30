<template>
  <div
    class="sidebar-panel min-h-0"
    :data-album-drop-zone="isMainPane ? true : undefined"
    @dragover="handleAlbumDragOver"
    @dragleave="handleAlbumDragLeave"
    @drop.prevent.stop="clearAlbumDrop"
  >
    <!-- albums -->
    <PanelHeader v-if="isMainPane" :title="$t('album.album_list')" :count="albums.length">
      <template v-if="albums.length > 0" #actions>
        <TButton
          :icon="IconAdd"
          :buttonSize="'small'"
          :tooltip="$t('menu.album.add')"
          @click="clickNewAlbum"
        />
        <TButton
          :icon="IconFolders"
          :buttonSize="'small'"
          :tooltip="$t('settings.browse.show_subfolder_files')"
          :disabled="selection.selected.value"
          :selected="!selection.selected.value && config.settings.showSubfolderFiles"
          @click="toggleShowSubfolderFiles"
        />
        <SortMenuButton
          kind="folder"
          :title="$t('settings.browse.folder_sort')"
          :disabled="!selectedFolder"
          :model-value="config.settings.folderSort"
          @update:model-value="setFolderSort"
        />
      </template>
    </PanelHeader>

    <div v-if="isMainPane && (isLoading || albums.length > 0)" class="mx-1 mb-2 px-1 shrink-0">
      <SearchInput v-model="folderSearch" :placeholder="$t('album.search_folders')" :loading="isFolderSearchLoading">
        <template #actions>
          <button
            type="button"
            :title="$t('album.favorite_folders_only')"
            :aria-pressed="favoriteFoldersOnly"
            class="cursor-pointer disabled:cursor-default"
            :class="[
              'rounded-box disabled:opacity-30',
              favoriteFoldersOnly ? 'text-primary!' : 'text-base-content/70 hover:text-base-content',
            ]"
            :disabled="!isLoading && albums.length === 0"
            @click="favoriteFoldersOnly = !favoriteFoldersOnly"
          >
            <component :is="favoriteFoldersOnly ? IconHeartFilled : IconHeart" class="w-4 h-4 cursor-pointer" />
          </button>
        </template>
      </SearchInput>
    </div>

    <div class="flex min-h-0 flex-1 transform-gpu overflow-hidden rounded-box">
      <ul
        ref="albumListRootRef"
        tabindex="0"
        data-album-list-root="true"
        class="min-h-0 flex-1 flex flex-col overflow-x-hidden overflow-y-auto rounded-box select-none outline-none"
        @keydown="handleLocalAlbumListKeyDown"
        @mousedown.capture="focusAlbumListRoot"
        @drop.prevent.stop
      >
        <!-- drag to change albums' display order -->
        <VueDraggable
          v-if="visibleAlbums.length > 0"
          v-model="albums"
          :disabled="!isMainPane || isFolderFiltering || reorderingAlbumId === null"
          handle=".album-drag-handle"
          direction="vertical"
          :group="{ name: 'album-folder', pull: false, put: false }"
          :force-fallback="true"
          ghost-class="sidebar-reorder-placeholder"
          :revertOnSpill="true"
          :bubble-scroll="false"
          :animation="150"
          @start="setReorderDragging(true); onDragStart()"
          @end="setReorderDragging(false); onDragEnd($event)"
        >
          <li
            v-for="album in visibleAlbums"
            :key="album.id"
            :data-album-id="album.id"
            :data-selected-album-folder="
              selection.albumId.value === album.id && !selection.selected.value ? 'true' : undefined
            "
          >
            <div
              :data-reordering-album="reorderingAlbumId === album.id && !isFolderFiltering ? 'true' : undefined"
              :data-file-drop-path="selectionSource === 'local' || album.is_accessible === false ? undefined : album.path"
              :data-file-drop-album-id="selectionSource === 'local' || album.is_accessible === false ? undefined : album.id"
              :class="[
                'mx-1 p-1 h-12 flex items-center rounded-box whitespace-nowrap cursor-pointer group border-2 border-transparent transition-colors duration-200 ease-in-out',
                selection.albumId.value === album.id
                  ? (selection.selected.value ? `${isMainSourceActive ? 'text-primary' : 'text-base-content/70 bg-base-100/30 hover:bg-base-100/70'} bg-base-100 hover:bg-base-100` : 'text-base-content hover:bg-base-100/30')
                  : 'hover:text-base-content hover:bg-base-100/30',
              ]"
              @click.stop="clickAlbum(album)"
              @dblclick.stop="dlbClickAlbum(album)"
              @contextmenu.prevent.stop="(e: MouseEvent) => handleAlbumContextMenu(album, e)"
            >
              <IconDragHandle
                v-if="reorderingAlbumId === album.id && !isFolderFiltering"
                class="album-drag-handle p-1 w-6 h-6 shrink-0 cursor-ns-resize text-base-content/30"
                :title="$t('menu.album.reorder')"
                @click.stop
                @dblclick.stop
              />
              <IconRight
                v-else
                class="album-tree-chevron"
                :class="[
                  isFolderFiltering
                    ? (shouldShowFilteredFolderTree(album.id) ? 'rotate-90 pointer-events-none' : 'opacity-0 pointer-events-none')
                    : (album.is_expanded ? 'rotate-90' : ''),
                ]"
                @click.stop="!isFolderFiltering && toggleAlbumExpansion(album)"
                @dblclick.stop
              />
              <div class="w-10 h-10 mr-2 rounded-box shrink-0 overflow-hidden border border-base-content/5 bg-base-content/5" @click.stop>
                <!-- Cover stays visible while scanning; status lives in the title badge. -->
                <img
                  v-if="album.cover_file_id && albumCovers[album.id] && !albumCoverErrors[album.id]"
                  :src="albumCovers[album.id]"
                  class="w-full h-full object-cover"
                  @error="albumCoverErrors[album.id] = true"
                  @click="clickAlbum(album)"
                >
                <div v-else
                  class="w-full h-full flex items-center justify-center cursor-pointer"
                  @click="clickAlbum(album)"
                >
                  <IconFolders class="w-6 h-6" />
                </div>
              </div>

              <div class="flex min-w-0 flex-1 flex-col overflow-hidden">
                <div class="flex min-w-0 items-center gap-1">
                  <span
                    class="min-w-0 truncate whitespace-pre"
                    :class="getAlbumBadgeState(album) === 'scanning' ? 'album-title-marquee' : ''"
                  >{{ album.name }}</span>
                  <span
                    v-if="album.is_accessible === false"
                    class="shrink-0 rounded-box bg-warning/10 px-1.5 py-0.5 text-xs leading-none text-warning/80"
                  >{{ t('offline.badge') }}</span>
                  <span
                    v-if="getAlbumBadgeState(album) === 'scanning'"
                    class="badge badge-sm badge-outline max-w-full min-w-0 shrink-0 cursor-default border-primary/20 bg-primary/10 font-medium text-primary/80"
                    @click.stop
                    @dblclick.stop
                  >{{ t('toolbar.tooltip.scanning') }}</span>
                  <span
                    v-else-if="getAlbumBadgeState(album) === 'queued'"
                    class="badge badge-sm badge-outline max-w-full min-w-0 shrink-0 cursor-default border-base-content/5 bg-base-content/5 font-medium text-base-content/70"
                    @click.stop
                    @dblclick.stop
                  >{{ t('toolbar.tooltip.scan_queued') }}</span>
                </div>
                <div
                  v-if="album.description"
                  class="text-xs overflow-hidden whitespace-nowrap text-ellipsis text-base-content/50"
                >{{ album.description }}</div>
              </div>

              <!-- Right side: Count and Status Icons -->
              <div class="ml-auto flex flex-row items-center text-base-content/30">
                <span
                  v-if="props.showTotalCount !== false && getAlbumDisplayCount(album) > 0"
                  class="sidebar-item-count shrink-0"
                >
                  {{ getAlbumDisplayCount(album).toLocaleString() }}
                </span>
                <div v-if="isMainPane"
                  :class="[
                    selection.albumId.value === album.id && selection.selected.value ? '' : 'hidden group-hover:block'
                  ]"
                >
                  <ContextMenu
                    :ref="(el: any) => { if (el) albumContextMenus[album.id] = el }"
                    :iconMenu="IconMore"
                    :menuItems="() => getMoreMenuItems(album)"
                    :smallIcon="true"
                  />
                </div>
              </div>
            </div>
            <transition
              enter-active-class="transition-all duration-200 ease-out overflow-hidden"
              enter-from-class="max-h-0"
              enter-to-class="max-h-96"
            >
              <div
                v-if="(isFolderFiltering ? shouldShowFilteredFolderTree(album.id) : album.is_expanded) && getAlbumQueueIndex(album.id, libConfig.index.albumQueue as any[]) === -1"
                class="ml-6 mr-2 my-1 p-1 rounded-box bg-base-300/30 border border-base-content/5"
              >
                <AlbumFolder
                  :ref="(el: any) => { if (el) albumFolderRefs[album.id] = el; else delete albumFolderRefs[album.id]; }"
                  :children="isFolderFiltering ? getFilteredFolderTree(album.id) : album.children"
                  :albumId="album.id"
                  :rootPath="album.path"
                  :unavailable="album.is_accessible === false"
                  :allowContextMenu="isMainPane"
                  :folderPicker="selectionSource === 'local'"
                  :filterVisiblePaths="isFolderFiltering ? getVisibleFolderPaths(album.id) : undefined"
                  :filterMatchedPaths="isFolderFiltering ? getMatchedFolderPaths(album.id) : undefined"
                  @folder-favorite-changed="refreshFolderSearchFolders"
                  @folder-path-changed="refreshFolderSearchFolders"
                  @root-renamed="handleRootRenamed"
                />
              </div>
            </transition>
          </li>
        </VueDraggable>

        <li
          v-if="isMainPane && showAlbumDrop"
          ref="albumDropRef"
          data-album-drop-new
          class="mx-1 my-1 p-2 min-h-12 flex items-center gap-2 rounded-box border-2 border-dashed border-primary/30 text-primary/70 transition-colors"
          :class="{ '!bg-primary/10 !border-primary/60': albumDropHovered }"
          @drop.prevent.stop="handleAlbumFolderDrop"
        >
          <IconAdd class="w-6 h-6 shrink-0" />
          <span class="text-sm">{{ $t('album.drop.add') }}</span>
        </li>

        <li v-if="!isFolderSearchLoading && visibleAlbums.length === 0 && albums.length > 0" class="sidebar-empty text-sm">
          <span class="text-center">{{ $t('album.no_folders_found') }}</span>
        </li>
        <li v-else-if="!isLoading && albums.length === 0" class="sidebar-empty text-sm">
          <span class="text-center">{{ $t('tooltip.not_found.albums') }}</span>
        </li>
      </ul>
    </div>

    <!-- edit album information -->
    <AlbumEdit
      v-if="showAlbumEdit"
      :albumId="isNewAlbum ? 0 : editingAlbumId"
      :busy="albumEditBusy"
      :initialFolderPath="isNewAlbum ? newAlbumFolderPath : ''"
      @ok="clickEditAlbum"
      @cancel="!albumEditBusy && (showAlbumEdit = false)"
    />

    <ImportOrganizeDialog
      v-if="importAlbum"
      :album="importAlbum"
      @complete="handleImportComplete"
      @cancel="importAlbum = null"
    />

    <IndexRecoveryDialog
      v-if="interruptedScan"
      :title="$t('search.index.recovery.title')"
      :message="$t('search.index.recovery.message')"
      :fileLabel="$t('search.index.recovery.file_label')"
      :filePath="interruptedScan.filePath"
      :skipLabel="$t('search.index.recovery.skip_once')"
      :continueText="$t('search.index.recovery.continue')"
      :cancelText="$t('msgbox.cancel')"
      @continue="confirmInterruptedScan"
      @cancel="interruptedScan = null"
    />
    <!-- Remove album dialog -->
    <MessageBox
      v-if="showRemoveAlbumMsgbox"
      :title="$t('msgbox.remove_album.title')"
      :message="$t('msgbox.remove_album.content', { album: selectedAlbum?.name })"
      :OkText="$t('msgbox.remove_album.ok')"
      :cancelText="$t('msgbox.cancel')"
      :warningOk="true"
      @ok="clickRemoveAlbum"
      @cancel="showRemoveAlbumMsgbox = false"
    />
  </div>
</template>

<script setup lang="ts">
import SearchInput from '@/components/SearchInput.vue';
import PanelHeader from '@/components/PanelHeader.vue';

import { applyAlbumAccess } from '@/common/albumRecovery';
import { useToast } from '@/common/toast';
import { getExternalDropPaths, getDroppedDirectoryNames, hasExternalDropIntent } from '@/common/externalDrop';
import { isReturningNativeFileDrag } from '@/common/nativeDrag';
import { externalDragKind, updateExternalDrag, resetExternalDrag, finishExternalDrag } from '@/common/externalDrag';
import { ref, watch, computed, onMounted, onBeforeUnmount, nextTick } from 'vue';
import { useI18n } from 'vue-i18n';
import { VueDraggable, type DraggableEvent } from 'vue-draggable-plus'
import { listen, emit as tauriEmit } from '@tauri-apps/api/event';
import { config, libConfig } from '@/common/config';
import { useUIStore } from '@/stores/uiStore';
import { useReorderCursor,
  scrollToFolder,
  getThumbUrl,
  getThumbnailDataUrl,
  getThumbnailDataUrlInflight,
  isWin,
  isMac,
  normalizePathForCompare,
  setThumbnailDataUrlInflight,
  openFolderDialog,
  isWithinRootPath,
} from '@/common/utils';
import { getAlbumQueueIndex, getAlbumScanState } from '@/common/scanStatus';
import { getAllAlbums, getAlbumVisibleCounts, getAllAlbumFolders, reorderAlbums, addAlbum, editAlbum, removeAlbum, getDragPayload, isDirectoryAccessible,
         fetchFolder, expandFinalFolder, getFileThumbById,
         getAlbum, checkAlbumAccessibility, cancelIndexing as cancelIndexingApi, getIndexRecoveryInfo, listenIndexFinished, recountAlbum } from '@/common/api';
import { Album, Folder } from '@/common/types';
import { useAlbumSelectionProvider, SelectionSource } from '@/composables/useAlbumSelection';
import { useLibraryChangeRefresh } from '@/composables/useLibraryChangeRefresh';

import AlbumFolder from '@/components/AlbumFolder.vue';
import AlbumEdit from '@/components/AlbumEdit.vue';
import ImportOrganizeDialog from '@/components/ImportOrganizeDialog.vue';
import ContextMenu from '@/components/ContextMenu.vue';
import MessageBox from '@/components/MessageBox.vue';
import IndexRecoveryDialog from '@/components/IndexRecoveryDialog.vue';
import SortMenuButton from '@/components/SortMenuButton.vue';
import TButton from '@/components/TButton.vue';

import {
  IconAdd,
  IconDownload,
  IconMore,
  IconEdit,
  IconRemove,
  IconUpdate,
  IconUpdateOff,
  IconRight,
  IconDragHandle,
  IconOrder,
  IconFolders,
  IconHeart,
  IconHeartFilled,
} from '@/common/icons';
import { SIDEBAR } from '@/common/constants';

const setReorderDragging = useReorderCursor();

const props = withDefaults(defineProps<{
  selectionSource: SelectionSource;
  titlebar?: string;
  showTotalCount?: boolean;
}>(), {
  showTotalCount: true,
});

/// i18n
const { t, locale, messages } = useI18n();
const localeMsg = computed(() => messages.value[locale.value] as any);
function toggleShowSubfolderFiles() {
  const value = !config.settings.showSubfolderFiles;
  config.setShowSubfolderFiles(value);
  void tauriEmit('settings-showSubfolderFiles-changed', value);
}

function setFolderSort(value: number) {
  if (!selectedFolder.value) return;
  config.setFolderSort(value);
  void tauriEmit('settings-folderSort-changed', value);
}

const uiStore = useUIStore();

const getAlbumDisplayCount = (album: Album) => {
  return Number(libConfig.album.counts?.[String(album.id)] || 0);
};

// Set up the selection context using provide/inject
// Pass the expandAndSelectFolder callback so the composable can trigger folder expansion
const selection = useAlbumSelectionProvider(
  props.selectionSource,
  async (albumIdVal: number, folderPathVal: string) => {
    await clickFinalSubFolder(albumIdVal, folderPathVal);
  }
);

let disposed = false;
const albumListeners: (() => void)[] = [];

async function registerAlbumListener(register: () => Promise<() => void>) {
  if (disposed) return;
  const unlisten = await register();
  if (disposed) unlisten();
  else albumListeners.push(unlisten);
}

let albumCountQueue: Promise<void> = Promise.resolve();
const pendingAlbumCounts = new Set<number>();
let albumCountTimer: ReturnType<typeof setTimeout> | undefined;

function queueAlbumVisibleCount(albumId: number) {
  if (props.selectionSource === 'local') return;
  pendingAlbumCounts.add(albumId);
  if (albumCountTimer) return;
  albumCountTimer = setTimeout(() => {
    albumCountTimer = undefined;
    const ids = [...pendingAlbumCounts];
    pendingAlbumCounts.clear();
    void refreshAlbumVisibleCounts(ids);
  }, 300);
}

async function refreshAlbumVisibleCounts(albumIds?: number[]) {
  if (props.selectionSource === 'local') return;
  const libraryId = libConfig._libraryId;
  // Full and scoped refreshes share one queue so older results cannot overwrite newer counts.
  albumCountQueue = albumCountQueue.then(async () => {
    if (disposed || libraryId !== libConfig._libraryId) return;
    const counts = await Promise.all((albumIds ?? [null]).map(id => getAlbumVisibleCounts(id)));
    if (disposed || libraryId !== libConfig._libraryId) return;
    if (!albumIds) {
      if (counts[0]) libConfig.album.counts = counts[0];
    } else {
      const next = { ...libConfig.album.counts };
      counts.forEach((count, index) => { if (count) next[albumIds[index]] = count[albumIds[index]] ?? 0; });
      libConfig.album.counts = next;
    }
  }).catch(error => console.error('Failed to refresh album counts:', error));
  await albumCountQueue;
}
useLibraryChangeRefresh(refreshAlbumVisibleCounts);

// Computed to check if we're in main album pane
const isMainPane = computed(() => props.selectionSource === 'album');
const showAlbumDrop = ref(false);
const albumDropHovered = ref(false);
const albumDropRef = ref<HTMLElement | null>(null);
const albumDropBusy = ref(false);

function clearAlbumDrop() {
  showAlbumDrop.value = false;
  albumDropHovered.value = false;
}
const canAcceptAlbumDrop = computed(() => isMainPane.value && !albumDropBusy.value
  && !albumEditBusy.value && !showAlbumEdit.value
  && uiStore.inputStack.every((name: string) => name === 'SearchBox'));
function acceptsAlbumDrag(event: DragEvent) {
  return canAcceptAlbumDrop.value && !isReturningNativeFileDrag(event)
    && hasExternalDropIntent(event.dataTransfer);
}
function handleWindowAlbumDrag(event: DragEvent) {
  if (!acceptsAlbumDrag(event)) return;
  event.preventDefault();
  updateExternalDrag(event);

}
function handleAlbumDragOver(event: DragEvent) {
  if (!acceptsAlbumDrag(event) || externalDragKind.value !== 'folders') return;
  event.preventDefault();
  const overPlaceholder = !!(event.target as Element)?.closest('[data-album-drop-new]');
  albumDropHovered.value = overPlaceholder;
  if (event.dataTransfer) event.dataTransfer.dropEffect = overPlaceholder ? 'copy' : 'none';
}
function handleAlbumDragLeave() { albumDropHovered.value = false; }
function finishAlbumDrag() {
  clearAlbumDrop();
  if (isMainPane.value) resetExternalDrag();
}
function handleWindowDragLeave(event: DragEvent) {
  if (!event.relatedTarget && (event.clientX <= 0 || event.clientY <= 0
    || event.clientX >= window.innerWidth || event.clientY >= window.innerHeight)) finishAlbumDrag();
}
function handleWindowDrop(event: DragEvent) {
  if (canAcceptAlbumDrop.value && hasExternalDropIntent(event.dataTransfer)) {
    const wasUnknown = externalDragKind.value === 'unknown';
    updateExternalDrag(event);
    if (externalDragKind.value === 'mixed') {
      event.preventDefault();
      event.stopPropagation();
      useToast().warning(t('album.drop.separate'));
    } else if (wasUnknown && externalDragKind.value !== 'files'
      && (event.target as Element)?.closest('[data-album-drop-zone]')) {
      // Protected data may reveal directories only at drop time. The Albums
      // pane remains usable even if no placeholder could be shown beforehand.
      event.preventDefault();
      event.stopPropagation();
      void handleAlbumFolderDrop(event);
    }
  }
  // Let the target read the shared classification and drag payload first.
  finishExternalDrag();
}
function cancelAlbumDrag(event: KeyboardEvent) {
  if (event.key === 'Escape') finishAlbumDrag();
}
async function handleAlbumFolderDrop(event: DragEvent) {
  const accepted = acceptsAlbumDrag(event)
    && externalDragKind.value !== 'files' && externalDragKind.value !== 'mixed';
  clearAlbumDrop();
  if (!accepted) return;
  const paths = getExternalDropPaths(event.dataTransfer);
  const directoryNames = getDroppedDirectoryNames(event.dataTransfer);
  // Read the native pasteboard immediately, before any directory checks/awaits.
  const nativePayload = isMac ? getDragPayload() : Promise.resolve(null);
  const libraryId = libConfig._libraryId;
  albumDropBusy.value = true;
  const toast = useToast();
  try {
    const native = await nativePayload;
    paths.push(...(native?.filePaths || []));
    // Some WebViews expose folder entries but withhold their absolute paths.
    // Let the user confirm the source rather than guessing or copying its contents.
    if (paths.length === 0) {
      for (const name of directoryNames) {
        if (libraryId !== libConfig._libraryId) return;
        const path = await openFolderDialog(t('album.drop.confirm_folder', { name }));
        if (!path) continue;
        paths.push(path);
      }
      if (directoryNames.length > 0 && paths.length === 0) return;
    }
    const knownAlbums = await getAllAlbums();
    if (libraryId !== libConfig._libraryId) return;
    if (!Array.isArray(knownAlbums)) throw new Error('Failed to load albums');
    let foundDirectory = false;
    for (const path of [...new Set(paths)]) {
      if (libraryId !== libConfig._libraryId) break;
      if (!await isDirectoryAccessible(path)) continue;
      if (libraryId !== libConfig._libraryId) break;
      foundDirectory = true;
      const existing = knownAlbums.find((a: Album) => normalizePathForCompare(a.path) === normalizePathForCompare(path));
      if (existing) {
        toast.warning(t('tooltip.album_exists'));
        await clickAlbum(existing);
        continue;
      }
      if (knownAlbums.some((a: Album) => isWithinRootPath(path, a.path) || isWithinRootPath(a.path, path))) {
        toast.warning(t('tooltip.album_nested'));
        continue;
      }
      try {
        const album = await createAndIndexAlbum(path, getFolderName(path), '', {
          fileTypes: 7, smallImageFilter: 0, excludedFolders: [],
        });
        knownAlbums.push(album);
      } catch (error) {
        console.error('Adding dropped album failed:', error);
        toast.error(t('album.edit.save_failed'));
      }
    }
    if (!foundDirectory && libraryId === libConfig._libraryId) toast.warning(t('album.drop.folders_only'));
  } catch (error) {
    console.error('Reading dropped folders failed:', error);
    toast.error(t('album.edit.save_failed'));
  } finally {
    albumDropBusy.value = false;
  }
}
watch(() => libConfig._libraryId, () => {
  finishAlbumDrag();
  clearTimeout(albumCountTimer);
  albumCountTimer = undefined;
  pendingAlbumCounts.clear();
});

const isMainSourceActive = computed(() => libConfig.activePane !== 'collection');
const albumListRootRef = ref<HTMLElement | null>(null);

// message boxes
const albumEditBusy = ref(false);
const showAlbumEdit = ref(false);           // show edit album
const showRemoveAlbumMsgbox = ref(false);   // show remove album
const importAlbum = ref<Album | null>(null);

const albums = ref<Album[]>([]);
const albumFolderRefs = ref<Record<number, InstanceType<typeof AlbumFolder>>>({});
const selectedFolder = computed(() => selection.selected.value || !selection.folderPath.value ? null : {
  albumId: selection.albumId.value,
  path: selection.folderPath.value,
});
const selectedFolderTree = computed(() => albumFolderRefs.value[selection.albumId.value]);
const isCreatingFolder = computed(() => !!selectedFolderTree.value?.isCreatingFolder);
const canCreateSelectedFolder = computed(() => !!selectedFolderTree.value?.canCreateSelectedFolder);
const albumCovers = ref<Record<number, string>>({});
const folderSearch = ref('');
const favoriteFoldersOnly = ref(false);
const isFolderSearchLoading = ref(false);
const folderSearchFolders = ref<AlbumFolderRecord[]>([]);
let folderSearchRequest = 0;
const isNewAlbum = ref(false);
const newAlbumFolderPath = ref('');
const editingAlbumId = ref(0);
const isLoading = ref(true);    // loading albums
watch([externalDragKind, canAcceptAlbumDrop], ([kind, enabled]) => {
  const visible = kind === 'folders' && enabled;
  if (visible && !showAlbumDrop.value) void nextTick(() => albumDropRef.value?.scrollIntoView({ block: 'nearest' }));
  showAlbumDrop.value = visible;
  if (!visible) albumDropHovered.value = false;
});

const isDragging = ref(false);  // dragging albums
const reorderingAlbumId = ref<number | null>(null);
const albumCoverErrors = ref<Record<number, boolean>>({});

interface FilteredAlbumResult {
  album: Album;
  rootFolderMatches: boolean;
  hasMatches: boolean;
  visibleFolderPaths: Set<string>;
  matchedFolderPaths: Set<string>;
  folderTree: Folder[];
}

interface AlbumFolderRecord extends Folder {
  album_id: number;
}

const FOLDER_SEARCH_DEBOUNCE_MS = 150;
const appliedFolderSearch = ref('');
let folderSearchDebounceTimer: ReturnType<typeof setTimeout> | null = null;
watch(folderSearch, (value) => {
  if (folderSearchDebounceTimer) clearTimeout(folderSearchDebounceTimer);
  folderSearchDebounceTimer = null;
  if (!value.trim()) {
    appliedFolderSearch.value = value;
    return;
  }
  folderSearchDebounceTimer = setTimeout(() => {
    folderSearchDebounceTimer = null;
    appliedFolderSearch.value = folderSearch.value;
  }, FOLDER_SEARCH_DEBOUNCE_MS);
});
const normalizedFolderSearch = computed(() => appliedFolderSearch.value.trim().toLocaleLowerCase());
const isFolderFiltering = computed(() =>
  isMainPane.value && (normalizedFolderSearch.value.length > 0 || favoriteFoldersOnly.value)
);
const folderSearchFoldersByAlbum = computed(() => {
  const foldersByAlbum = new Map<number, AlbumFolderRecord[]>();
  for (const folder of folderSearchFolders.value) {
    const albumId = Number(folder.album_id);
    const folders = foldersByAlbum.get(albumId) || [];
    folders.push(folder);
    foldersByAlbum.set(albumId, folders);
  }
  return foldersByAlbum;
});
const folderSearchCollator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });

function getRelativeFolderPath(folderPath: string, rootPath: string) {
  if (!folderPath.startsWith(rootPath)) return folderPath;
  return folderPath.slice(rootPath.length).replace(/^[\\/]+/, '');
}

function getFolderName(folderPath: string) {
  return folderPath.replace(/[\\/]+$/, '').split(/[\\/]/).filter(Boolean).pop() || folderPath;
}

function getFolderSearchPaths(folders: AlbumFolderRecord[], rootPath: string, query: string) {
  const visiblePaths = new Set<string>();
  const matchedPaths = new Set<string>();
  const hasQuery = query.length > 0;

  for (const folder of folders) {
    const relativePath = getRelativeFolderPath(folder.path, rootPath);
    const isMatch = !hasQuery || folder.name.toLocaleLowerCase().includes(query)
      || (/[\\/]/.test(query) && relativePath.toLocaleLowerCase().includes(query));
    if (isMatch) {
      matchedPaths.add(folder.path);
      let ancestorPath = folder.path;
      while (ancestorPath.startsWith(rootPath) && ancestorPath !== rootPath) {
        visiblePaths.add(ancestorPath);
        const separatorIndex = Math.max(ancestorPath.lastIndexOf('/'), ancestorPath.lastIndexOf('\\'));
        ancestorPath = separatorIndex >= 0 ? ancestorPath.slice(0, separatorIndex) : rootPath;
      }
    }
  }

  return {
    visibleFolderPaths: visiblePaths,
    matchedFolderPaths: matchedPaths,
    hasMatches: visiblePaths.size > 0,
  };
}

function buildFilteredFolderTree(folders: AlbumFolderRecord[], visible: ReadonlySet<string>) {
  const nodes = new Map<string, Folder>();
  const roots: Folder[] = [];

  for (const folder of folders) {
    if (visible.has(folder.path)) nodes.set(folder.path, { ...folder, is_expanded: false, children: [] });
  }
  for (const folder of nodes.values()) {
    const separatorIndex = Math.max(folder.path.lastIndexOf('/'), folder.path.lastIndexOf('\\'));
    const parentPath = separatorIndex >= 0 ? folder.path.slice(0, separatorIndex) : '';
    const parent = nodes.get(parentPath);
    if (parent) parent.children?.push(folder);
    else roots.push(folder);
  }
  sortFolderTree(roots, Number(config.settings.folderSort));
  return roots;
}

function sortFolderTree(folders: Folder[], sort: number) {
  const compareFolders = (a: Folder, b: Folder) => {
    const aTime = a.modified_at ?? a.created_at ?? 0;
    const bTime = b.modified_at ?? b.created_at ?? 0;
    switch (sort) {
      case 1: return folderSearchCollator.compare(b.name, a.name);
      case 2: return aTime - bTime;
      case 3: return bTime - aTime;
      default: return folderSearchCollator.compare(a.name, b.name);
    }
  };
  folders.sort(compareFolders);
  for (const folder of folders) {
    if (folder.children?.length) sortFolderTree(folder.children, sort);
  }
}

async function loadCachedAlbumTree(album: Album) {
  const records = (await getAllAlbumFolders() || [])
    .filter((folder: AlbumFolderRecord) => Number(folder.album_id) === Number(album.id));
  const root = records.find((folder: AlbumFolderRecord) => folder.path === album.path) || {
    id: -Number(album.id),
    album_id: Number(album.id),
    name: getFolderName(album.path),
    path: album.path,
    has_subfolders: records.length > 0,
  };
  const folders = [root, ...records.filter((folder: AlbumFolderRecord) => folder.path !== album.path)];
  album.children = buildFilteredFolderTree(folders, new Set(folders.map((folder: AlbumFolderRecord) => folder.path)));
}

const filteredAlbumResults = computed<FilteredAlbumResult[]>(() => {
  const query = normalizedFolderSearch.value;
  if (!query && !favoriteFoldersOnly.value) {
    return albums.value.map(album => ({
      album,
      rootFolderMatches: false,
      visibleFolderPaths: new Set<string>(),
      matchedFolderPaths: new Set<string>(),
      hasMatches: false,
      folderTree: [],
    }));
  }

  return albums.value.flatMap((album) => {
    const albumFolders = folderSearchFoldersByAlbum.value.get(Number(album.id)) || [];
    const rootFolder = albumFolders.find(folder => folder.path === album.path) || {
      id: -Number(album.id),
      album_id: Number(album.id),
      name: getFolderName(album.path),
      path: album.path,
    };
    const rootFolderMatches = query.length > 0
      && (!favoriteFoldersOnly.value || rootFolder.is_favorite)
      && getFolderName(album.path).toLocaleLowerCase().includes(query);
    const rootFolderVisible = rootFolderMatches
      || (!query && favoriteFoldersOnly.value && rootFolder.is_favorite);
    const folders = albumFolders.filter(folder => folder.path !== album.path);
    const matchingFolders = favoriteFoldersOnly.value
      ? folders.filter(folder => folder.is_favorite)
      : folders;
    const folderPaths = getFolderSearchPaths(matchingFolders, album.path, query);
    if (!rootFolderVisible && !folderPaths.hasMatches) return [];
    const { visibleFolderPaths, matchedFolderPaths } = folderPaths;
    visibleFolderPaths.add(rootFolder.path);
    if (rootFolderMatches) matchedFolderPaths.add(rootFolder.path);
    return [{
      album,
      rootFolderMatches,
      hasMatches: true,
      visibleFolderPaths,
      matchedFolderPaths,
      folderTree: buildFilteredFolderTree([rootFolder, ...folders], visibleFolderPaths),
    }];
  });
});

const visibleAlbums = computed(() => filteredAlbumResults.value.map(result => result.album));
const filteredAlbumResultsById = computed(() =>
  new Map(filteredAlbumResults.value.map(result => [Number(result.album.id), result])));
const getFilteredAlbumResult = (albumId: number) => filteredAlbumResultsById.value.get(Number(albumId));
const getVisibleFolderPaths = (albumId: number) => getFilteredAlbumResult(albumId)?.visibleFolderPaths || new Set<string>();
const getMatchedFolderPaths = (albumId: number) => getFilteredAlbumResult(albumId)?.matchedFolderPaths || new Set<string>();
const getFilteredFolderTree = (albumId: number) => getFilteredAlbumResult(albumId)?.folderTree || [];
const shouldShowFilteredFolderTree = (albumId: number) => {
  const result = getFilteredAlbumResult(albumId);
  return isFolderFiltering.value && Boolean(result?.hasMatches);
};

async function loadFolderSearchFolders() {
  const request = ++folderSearchRequest;
  isFolderSearchLoading.value = true;
  try {
    const folders = await getAllAlbumFolders();
    if (request === folderSearchRequest && isFolderFiltering.value) {
      folderSearchFolders.value = folders || [];
    }
  } finally {
    if (request === folderSearchRequest) isFolderSearchLoading.value = false;
  }
}

function refreshFolderSearchFolders() {
  folderSearchFolders.value = [];
  folderSearchRequest += 1;
  isFolderSearchLoading.value = false;
  if (isFolderFiltering.value) void loadFolderSearchFolders();
}

const updateFolderPath = (folders: Folder[] | undefined, oldPath: string, newPath: string) => {
  if (!folders) return;
  const oldPathPrefix = `${oldPath}${oldPath.includes('\\') ? '\\' : '/'}`;
  for (const folder of folders) {
    if (folder.path === oldPath) {
      folder.path = newPath;
      folder.name = newPath.split(/[\\/]/).filter(Boolean).pop() || folder.name;
    } else if (folder.path.startsWith(oldPathPrefix)) {
      folder.path = `${newPath}${folder.path.slice(oldPath.length)}`;
    }
    updateFolderPath(folder.children, oldPath, newPath);
  }
};
const albumContextMenus = ref<Record<number, any>>({});

function handleAlbumContextMenu(album: Album, event: MouseEvent) {
  void (async () => {
    await clickAlbum(album);
    albumContextMenus.value[album.id]?.open?.(event.clientX, event.clientY);
  })();
}

const getAlbumById = (id: number) =>
  albums.value.find(album => Number(album.id) === Number(id));
const selectedAlbum = computed(() => getAlbumById(selection.albumId.value)) || {};
const editingAlbum = computed(() => getAlbumById(editingAlbumId.value));
const isAlbumQueued = (albumId: number) =>
  getAlbumQueueIndex(albumId, libConfig.index.albumQueue as any[]) >= 0;
const syncIndexStatus = () => {
  if ((libConfig.index.albumQueue as any[]).length > 0) {
    libConfig.index.status = 1;
  } else if ((libConfig.index.pausedAlbumIds as any[]).length > 0) {
    libConfig.index.status = 2;
  } else {
    libConfig.index.status = 0;
  }
};
const isAlbumPaused = (albumId: number | null | undefined) =>
  (libConfig.index.pausedAlbumIds as any[]).some(id => Number(id) === Number(albumId || 0));
const removePausedAlbum = (albumId: number | null | undefined) => {
  libConfig.index.pausedAlbumIds = (libConfig.index.pausedAlbumIds as any[]).filter(
    id => Number(id) !== Number(albumId || 0)
  );
};
const getAlbumStatus = (album: any) =>
  getAlbumScanState({
    albumId: album?.id,
    albumQueue: libConfig.index.albumQueue as any[],
    pausedAlbumIds: libConfig.index.pausedAlbumIds as any[],
    status: Number(libConfig.index.status || 0),
  });
const isAlbumScanning = (albumId: number) =>
  getAlbumScanState({
    albumId,
    albumQueue: libConfig.index.albumQueue as any[],
    pausedAlbumIds: libConfig.index.pausedAlbumIds as any[],
    status: Number(libConfig.index.status || 0),
  }) === 'scanning';
const getAlbumBadgeState = (album: any): 'scanning' | 'queued' | 'none' => {
  const state = getAlbumStatus(album);
  if (state === 'scanning' || state === 'queued') return state;
  return 'none';
};
const refreshAlbumAccess = async (album: Album) => {
  const libraryId = libConfig._libraryId;
  const available = await checkAlbumAccessibility(album.id);
  if (libraryId === libConfig._libraryId) album.is_accessible = available;
  return available;
};

const openAlbumEdit = async (albumId: number) => {
  if (!getAlbumById(albumId)) {
    const album = await getAlbum(albumId);
    if (!album) return;
    if (!getAlbumById(albumId)) {
      albums.value.push(album);
    }
  }
  editingAlbumId.value = albumId;
  isNewAlbum.value = false;
  showAlbumEdit.value = true;
};

const handleImportComplete = async () => {
  if (!importAlbum.value) return;
  const album = getAlbumById(Number(importAlbum.value.id));
  const updated = await recountAlbum(Number(importAlbum.value.id));
  if (album && updated) Object.assign(album, updated);
  if (album?.is_expanded) await expandAlbum(album, true);
  await refreshAlbumVisibleCounts();
  await tauriEmit('import-files-added', { albumId: Number(importAlbum.value.id) });
};

// Get menu items for a specific album (function for lazy evaluation)
const getMoreMenuItems = async (album: any) => {
  const isAccessible = await refreshAlbumAccess(album);
  const canCancelScan = isAlbumQueued(album.id) || isAlbumPaused(album.id);
  return [
    {
      label: localeMsg.value.menu.album.edit,
      icon: IconEdit,
      action: () => openAlbumEdit(album.id)
    },
    {
      label: canCancelScan ? t('search.index.cancel') : t('menu.album.scan'),
      icon: canCancelScan ? IconUpdateOff : IconUpdate,
      disabled: !isAccessible && !canCancelScan,
      action: () => canCancelScan ? clickCancelIndexAlbum(album.id) : startAccessibleAlbumScan(album.id)
    },
    {
      label: t('menu.album.import_folder'),
      icon: IconDownload,
      disabled: !isAccessible,
      action: () => { importAlbum.value = album; }
    },
    {
      label: "-",   // separator
      action: () => {}
    },
    ...(isMainPane.value ? [{
      label: t('menu.album.reorder'),
      icon: IconOrder,
      disabled: albums.value.length < 2 || isFolderFiltering.value,
      action: () => { reorderingAlbumId.value = album.id; },
    }] : []),
    {
      label: "-",   // separator
      action: () => {}
    },
    {
      label: localeMsg.value.menu.album.remove_album,
      icon: IconRemove,
      danger: true,
      action: () => {
        showRemoveAlbumMsgbox.value = true;
      }
    },
  ];
};

// Load cover thumbnail for a single album
const loadAlbumCover = async (
  albumId: number,
  coverFileId: number | null,
  bustCache = false,
) => {
  delete albumCoverErrors.value[albumId];
  if (coverFileId) {
    let url = getThumbUrl(coverFileId, bustCache, config.settings.thumbnailSize);
    if (isWin && !url.startsWith('data:')) {
      const inflight = getThumbnailDataUrlInflight(coverFileId, config.settings.thumbnailSize);
      const dataUrl = await (inflight || setThumbnailDataUrlInflight(
        coverFileId,
        config.settings.thumbnailSize,
        getFileThumbById(coverFileId, config.settings.thumbnailSize, false)
          .then(thumb => getThumbnailDataUrl(thumb, '', false, config.settings.thumbnailSize))
      ));
      url = dataUrl || url;
    }
    if (url) {
      albumCovers.value = {
        ...albumCovers.value,
        [albumId]: url,
      };
    }
  } else {
    delete albumCovers.value[albumId];
  }
};

const loadAlbumCovers = async () => {
  for (const album of albums.value) {
    await loadAlbumCover(album.id, album.cover_file_id ?? null);
  }
};

onMounted( async () => {
  document.addEventListener('pointerdown', handleReorderOutsidePointerDown, true);
  document.addEventListener('dragenter', handleWindowAlbumDrag, true);
  document.addEventListener('dragover', handleWindowAlbumDrag, true);
  document.addEventListener('dragleave', handleWindowDragLeave);
  document.addEventListener('drop', handleWindowDrop, true);
  document.addEventListener('dragend', finishAlbumDrag);
  document.addEventListener('keydown', cancelAlbumDrag);
  window.addEventListener('blur', finishAlbumDrag);
  if (albums.value.length === 0) {
    // Startup defers the full filesystem probe until the first content paint.
    const loadedAlbums = await getAllAlbums(uiStore.startupReady || !isMainPane.value);
    if (disposed) return;
    if (Array.isArray(loadedAlbums)) {
      albums.value = loadedAlbums;
      void refreshAlbumVisibleCounts();
      await loadAlbumCovers();
      if (disposed) return;
    }
    isLoading.value = false;

    if (Array.isArray(loadedAlbums) && selection.albumId.value > 0) {
      // expand and select the current album and folder
      clickFinalSubFolder(selection.albumId.value, selection.folderPath.value);
    }
  }

  // listen for album-cover-changed event
  await registerAlbumListener(() => listen('album-cover-changed', async (event: any) => {
    const eventAlbumId = Number(event.payload?.albumId || 0);
    const fileId = Number(event.payload?.fileId || 0);
    const album = getAlbumById(eventAlbumId);
    if (album) {
      if (fileId) {
        // manual update
        album.cover_file_id = fileId;
      } else {
        // indexing finished update, reload album to get new cover
        const updatedAlbums = await getAllAlbums();
        const updatedAlbum = updatedAlbums?.find((a: Album) => a.id === eventAlbumId);
        if (updatedAlbum) {
          album.cover_file_id = updatedAlbum.cover_file_id;
        }
      }
      
      // Update the cover in albumCovers
      await loadAlbumCover(eventAlbumId, album.cover_file_id ?? null, true);
    }
  }));

  await registerAlbumListener(() => listen<{ libraryId: string; albumId: number; path: string; changed: boolean }>('album-folder-scanned', ({ payload }) => {
    if (payload.libraryId !== libConfig._libraryId) return;
    if (payload.changed) queueAlbumVisibleCount(payload.albumId);
    for (const folder of folderSearchFolders.value) {
      if (folder.album_id === payload.albumId && folder.path === payload.path) folder.is_unscanned = false;
    }
    const album = getAlbumById(payload.albumId);
    const update = (folders: Folder[] = []) => {
      for (const folder of folders) {
        if (folder.path === payload.path) folder.is_unscanned = false;
        if (folder.children) update(folder.children);
      }
    };
    if (album) update(album.children);
  }));

  // Keep the sidebar folder selection in sync with content navigation.
  await registerAlbumListener(() => listen('expand-album-folder', async (event: any) => {
    if (props.selectionSource === 'local') return;
    const { albumId, folderPath } = event.payload;
    if (albumId && folderPath) {
      await clickFinalSubFolder(albumId, folderPath);
    }
  }));

  await registerAlbumListener(() => listen('album-folder-paths-migrated', (event: any) => {
    for (const migration of event.payload || []) {
      const albumId = Number(migration?.albumId || 0);
      const oldPath = String(migration?.oldPath || '');
      const newPath = String(migration?.newPath || '');
      const album = getAlbumById(albumId);
      if (!album || !oldPath || !newPath) continue;
      updateFolderPath(album.children, oldPath, newPath);
      if (
        selection.albumId.value === albumId &&
        !selection.selected.value &&
        selection.folderPath.value === oldPath
      ) {
        selection.folderPath.value = newPath;
      }
    }
    refreshFolderSearchFolders();
  }));

  // listen for index finished
  await registerAlbumListener(() => listenIndexFinished(async (event: any) => {
    const { album_id, library_id } = event.payload;
    if (library_id && library_id !== libConfig._libraryId) return;
    void refreshAlbumVisibleCounts();
    const album = getAlbumById(album_id);
    if (album) {
      const updatedAlbum = await getAlbum(album_id);
      if (updatedAlbum) {
        album.indexed = updatedAlbum.indexed;
        album.file_types = updatedAlbum.file_types;
        album.small_image_filter = updatedAlbum.small_image_filter;
        album.excluded_folders = updatedAlbum.excluded_folders;
        album.is_accessible = updatedAlbum.is_accessible ?? album.is_accessible;
        album.total = updatedAlbum.total;
        album.cover_file_id = updatedAlbum.cover_file_id;
        album.last_scan_time = updatedAlbum.last_scan_time;
        album.last_scan_count = updatedAlbum.last_scan_count;
        album.skipped_count = updatedAlbum.skipped_count;
        album.skipped_size = updatedAlbum.skipped_size;
        album.failed_count = updatedAlbum.failed_count;
        album.failed_size = updatedAlbum.failed_size;
        album.merged_count = updatedAlbum.merged_count;
        album.merged_size = updatedAlbum.merged_size;
        
        // Reload the cover thumbnail
        await loadAlbumCover(album_id, album.cover_file_id ?? null);
        
        // Refresh folder tree if album is expanded (to show newly indexed folders)
        if (album.is_expanded) {
          await expandAlbum(album, true); // forceRefresh = true
        }
      }
    }
    refreshFolderSearchFolders();
  }));

  await registerAlbumListener(() => listen('albums-refreshed', async (event: any) => {
    if (event.payload?.libraryId && event.payload.libraryId !== libConfig._libraryId) return;
    const refreshedAlbums = Array.isArray(event.payload?.albums) ? event.payload.albums : [];
    const refreshFolders = event.payload?.refreshFolders !== false;
    const selectedAlbumId = selection.albumId.value;
    let selectedFolderPath = selection.folderPath.value;
    const shouldRestoreSelectedFolder = !selection.selected.value && !!selectedFolderPath;
    const renamedFolder = event.payload?.renamedFolder;
    if (renamedFolder?.albumId === selectedAlbumId &&
      isWithinRootPath(selectedFolderPath, renamedFolder.oldPath)) {
      selectedFolderPath = renamedFolder.newPath + selectedFolderPath.slice(renamedFolder.oldPath.length);
      selection.folderPath.value = selectedFolderPath;
    }

    for (const updatedAlbum of refreshedAlbums) {
      const albumId = Number(updatedAlbum?.id || 0);
      if (albumId <= 0) continue;
      const album = getAlbumById(albumId);
      if (!album) continue;

      if (updatedAlbum.path && album.path !== updatedAlbum.path) {
        if (albumId === selectedAlbumId && isWithinRootPath(selectedFolderPath, album.path)) {
          selectedFolderPath = updatedAlbum.path + selectedFolderPath.slice(album.path.length);
          selection.folderPath.value = selectedFolderPath;
        }
        album.path = updatedAlbum.path;
      }

      album.is_accessible = updatedAlbum.is_accessible ?? album.is_accessible;
      album.total = updatedAlbum.total;
      album.indexed = updatedAlbum.indexed;
      album.last_scan_time = updatedAlbum.last_scan_time;
      album.last_scan_count = updatedAlbum.last_scan_count;
      album.skipped_count = updatedAlbum.skipped_count;
      album.skipped_size = updatedAlbum.skipped_size;
      album.failed_count = updatedAlbum.failed_count;
      album.failed_size = updatedAlbum.failed_size;
      album.merged_count = updatedAlbum.merged_count;
      album.merged_size = updatedAlbum.merged_size;
      const previousCoverFileId = Number(album.cover_file_id || 0);
      if (updatedAlbum.cover_file_id !== undefined) {
        album.cover_file_id = updatedAlbum.cover_file_id;
      }
      if (Number(album.cover_file_id || 0) !== previousCoverFileId) {
        await loadAlbumCover(albumId, album.cover_file_id ?? null, true);
      }
      if (refreshFolders && album.is_expanded) {
        if (shouldRestoreSelectedFolder && albumId === selectedAlbumId) {
          await clickFinalSubFolder(albumId, selectedFolderPath);
        } else {
          await expandAlbum(album, true);
        }
      }
    }
    if (event.payload?.refreshCounts) await refreshAlbumVisibleCounts();
    refreshFolderSearchFolders();
  }));

});

watch(() => config.settings.folderSort, (sort) => {
  for (const album of albums.value) {
    if (album.children?.length) sortFolderTree(album.children, Number(sort));
  }
});


watch(() => [config.main.sidebarIndex, libConfig.activePane], () => {
  if (isMainPane.value && libConfig.activePane === 'main' && config.main.sidebarIndex === SIDEBAR.ALBUM) {
    void refreshAlbumVisibleCounts();
  }
});

watch(isFolderFiltering, (filtering) => {
  if (!filtering) {
    refreshFolderSearchFolders();
    return;
  }
  reorderingAlbumId.value = null;
  void loadFolderSearchFolders();
});

onBeforeUnmount(() => {
  disposed = true;
  clearTimeout(albumCountTimer);
  if (folderSearchDebounceTimer) clearTimeout(folderSearchDebounceTimer);
  if (isMainPane.value) resetExternalDrag();
  document.removeEventListener('pointerdown', handleReorderOutsidePointerDown, true);
  document.removeEventListener('dragenter', handleWindowAlbumDrag, true);
  document.removeEventListener('dragover', handleWindowAlbumDrag, true);
  document.removeEventListener('dragleave', handleWindowDragLeave);
  document.removeEventListener('drop', handleWindowDrop, true);
  document.removeEventListener('dragend', finishAlbumDrag);
  document.removeEventListener('keydown', cancelAlbumDrag);
  window.removeEventListener('blur', finishAlbumDrag);
  albumListeners.splice(0).forEach(unlisten => unlisten());
  uiStore.removeInputHandler('AlbumListDrag');
});

/// Add a new album
const clickNewAlbum = () => {
  if (albumDropBusy.value || albumEditBusy.value || showAlbumEdit.value) return;
  newAlbumFolderPath.value = '';
  editingAlbumId.value = 0;
  isNewAlbum.value = true;
  showAlbumEdit.value = true;
};

// Refresh albums function
const refreshAlbums = async () => {
  isLoading.value = true;
  try {
    const loadedAlbums = await getAllAlbums();
    if (disposed || !Array.isArray(loadedAlbums)) return;
    albums.value = loadedAlbums;
    refreshFolderSearchFolders();
    selection.albumId.value = 0;      // show all files
    selection.folderPath.value = "";
    selection.selected.value = false;
  } catch (error) {
    console.error('Failed to refresh albums:', error);
  } finally {
    isLoading.value = false;
  }
};

const handleRootRenamed = (payload: { albumId: number; newPath: string }) => {
  const album = albums.value.find((item: any) => item.id === payload.albumId);
  if (!album) return;

  album.path = payload.newPath;
};

async function createAndIndexAlbum(path: string, name: string, description: string,
  filters: { fileTypes: number; smallImageFilter: number; excludedFolders: string[] }, scanImmediately = true) {
  const libraryId = libConfig._libraryId;
  const album = await addAlbum(path, name, description, filters, scanImmediately);
  if (!album) throw new Error('Could not create album');
  if (libraryId !== libConfig._libraryId) return album;
  config.leftPanel.show = true;
  albums.value.push(album);
  await clickAlbum(album);
  await tauriEmit('albums-refreshed');
  await tauriEmit('library-total-refreshed');
  if (scanImmediately && libraryId === libConfig._libraryId) await clickIndexAlbum(album.id);
  return album;
}

/// edit album information or add new album
const clickEditAlbum = async (folderPathParam: string, newName: string, newDescription: string, isNew: boolean,
  filters: { fileTypes: number; smallImageFilter: number; excludedFolders: string[] }, filtersChanged: boolean, scanImmediately = true) => {
  if (albumEditBusy.value) return;
  albumEditBusy.value = true;
  let interruptedScan: { id: number; libraryId: string; position: number; status: number; paused: boolean } | null = null;
  try {
    if (isNew) {
      await createAndIndexAlbum(folderPathParam, newName, newDescription, filters, scanImmediately);
      showAlbumEdit.value = false;
    } else {
      const current = editingAlbum.value;
      const scopeChanged = current?.file_types !== filters.fileTypes
        || Number(current?.small_image_filter || 0) !== filters.smallImageFilter
        || JSON.stringify([...(current?.excluded_folders || [])].sort()) !== JSON.stringify(filters.excludedFolders);
      if (scopeChanged) {
        const id = editingAlbumId.value;
        const position = getAlbumQueueIndex(id, libConfig.index.albumQueue as any[]);
        if (position >= 0) interruptedScan = {
          id, position, libraryId: libConfig._libraryId,
          status: Number(libConfig.index.status), paused: isAlbumPaused(id),
        };
        await clickCancelIndexAlbum(id);
      }
      const result = await editAlbum(editingAlbumId.value, newName, newDescription, filters);
      if (!result) throw new Error('Could not save album');
      if (current) Object.assign(current, { name: newName, description: newDescription,
        file_types: filters.fileTypes, small_image_filter: filters.smallImageFilter, excluded_folders: filters.excludedFolders });
      if (scopeChanged && current && selection.albumId.value === current.id) clickAlbum(current);
      showAlbumEdit.value = false;
      await tauriEmit('album-updated', { albumId: editingAlbumId.value, name: newName, description: newDescription, filtersChanged });
      if (filtersChanged) {
        libConfig.clearLazySidebarCounts();
        await tauriEmit('albums-refreshed', { albums: await getAllAlbums(), refreshFolders: true });
        await refreshAlbumVisibleCounts();
        await tauriEmit('library-total-refreshed');
      }
      if (scopeChanged) await clickIndexAlbum(editingAlbumId.value);
    }
  } catch (error) {
    console.error('Saving album failed:', error);
    // Restore only scans interrupted by this save, never an already-paused album.
    if (interruptedScan && interruptedScan.libraryId === libConfig._libraryId
      && getAlbumQueueIndex(interruptedScan.id, libConfig.index.albumQueue as any[]) === -1) {
      const { id, position, status, paused } = interruptedScan;
      const queue = libConfig.index.albumQueue as number[];
      // Another album may already be running; keep that queue head in place.
      queue.splice(Math.min(queue.length, Math.max(queue.length ? 1 : 0, position)), 0, id);
      if (!paused) removePausedAlbum(id);
      if (status === 1) syncIndexStatus();
      else if (queue.length === 1) libConfig.index.status = status;
    }
    useToast().error(t('album.edit.save_failed'));
  } finally {
    albumEditBusy.value = false;
  }
};

/// Index an album
const clickIndexAlbum = async (albumId: number) => {
  removePausedAlbum(albumId);
  if (getAlbumQueueIndex(albumId, libConfig.index.albumQueue as any[]) === -1) {
    libConfig.index.albumQueue.push(albumId);
  }
  // Always set status to 1 — handles both fresh start and resume from paused-in-queue
  libConfig.index.status = 1;
}

const interruptedScan = ref<{ albumId: number; libraryId: string; filePath: string } | null>(null);

async function startAccessibleAlbumScan(albumId: number) {
  const libraryId = libConfig._libraryId;
  const album = getAlbumById(albumId);
  if (!album || !(await refreshAlbumAccess(album))) return;
  if (libraryId !== libConfig._libraryId || isAlbumQueued(albumId)) return;
  const filePath = await getIndexRecoveryInfo(albumId);
  if (libraryId !== libConfig._libraryId || isAlbumQueued(albumId)) return;
  if (typeof filePath === 'string') {
    interruptedScan.value = { albumId, libraryId, filePath };
    return;
  }
  await clickIndexAlbum(albumId);
}

async function confirmInterruptedScan(skipFile: boolean) {
  const scan = interruptedScan.value;
  interruptedScan.value = null;
  if (scan && scan.libraryId === libConfig._libraryId && getAlbumById(scan.albumId) && !isAlbumQueued(scan.albumId)) {
    if (skipFile && scan.filePath) libConfig.index.skipFiles[scan.albumId] = scan.filePath;
    await clickIndexAlbum(scan.albumId);
  }
}

async function clickCancelIndexAlbum(albumId: number) {
  const index = getAlbumQueueIndex(albumId, libConfig.index.albumQueue as any[]);
  if (index === -1 && !isAlbumPaused(albumId)) return;

  removePausedAlbum(albumId);
  if (index >= 0) libConfig.index.albumQueue.splice(index, 1);
  delete libConfig.index.skipFiles[albumId];
  await cancelIndexingApi(albumId);
  syncIndexStatus();
  if (index === 0 && libConfig.index.albumQueue.length > 0) {
    setTimeout(() => {
      tauriEmit('trigger-next-album');
    }, 1000);
  }
}

/// Remove an album from the list
const clickRemoveAlbum = async () => {
  const albumId = selection.albumId.value;
  const removedAlbumIndex = albums.value.findIndex(album => Number(album.id) === Number(albumId));
  if (albumId > 0 && isAlbumScanning(albumId)) {
    await clickCancelIndexAlbum(albumId);
  }

  const removedAlbum = await removeAlbum(selection.albumId.value);
  if(removedAlbum) {
    showRemoveAlbumMsgbox.value = false;

    // Keep scan state consistent when the removed album was queued or paused.
    libConfig.index.albumQueue = (libConfig.index.albumQueue as any[]).filter(
      id => Number(id) !== Number(albumId)
    );
    removePausedAlbum(albumId);
    if ((libConfig.index.albumQueue as any[]).length === 0 && (libConfig.index.pausedAlbumIds as any[]).length === 0) {
      libConfig.index.albumName = '';
      libConfig.index.phase = 'discovering';
      libConfig.index.discovered = 0;
      libConfig.index.processed = 0;
      libConfig.index.searchReady = 0;
      libConfig.index.indexed = 0;
      libConfig.index.total = 0;
      libConfig.index.searchTotal = 0;
      libConfig.index.failed = 0;
    }
    syncIndexStatus();

    // remove the album from the list
    albums.value = albums.value.filter(album => album.id !== albumId);
    if (albums.value.length < 2) {
      reorderingAlbumId.value = null;
    }
    showAlbumEdit.value = false; // Close the edit dialog if it's open

    tauriEmit('albums-refreshed');
    tauriEmit('library-total-refreshed');

    const nextSelectedAlbum = removedAlbumIndex > 0
      ? albums.value[removedAlbumIndex - 1]
      : albums.value[0];
    if (nextSelectedAlbum) {
      await clickAlbum(nextSelectedAlbum);
    } else {
      selection.resetSelection();
    }
  }
};

/// click a album to select it
const clickAlbum = async (album: Album) => {
  if (isMainPane.value) {
    uiStore.setActivePane('left-sidebar');
  }

  // In MoveTo dialog, disable album selection and toggle expansion instead
  if (!isMainPane.value) {
    await expandAlbum(album);
    return;
  }

  const libraryId = libConfig._libraryId;
  const selectionChanged = !isMainSourceActive.value || config.main.sidebarIndex !== SIDEBAR.ALBUM
    || selection.albumId.value !== album.id || !selection.selected.value;
  selection.selectAlbum(album);
  requestAnimationFrame(() => {
    setTimeout(async () => {
      const previous = album.is_accessible;
      const isAccessible = await refreshAlbumAccess(album);
      if (libraryId !== libConfig._libraryId) return;
      await applyAlbumAccess(album, isAccessible, libraryId, { previousAvailable: previous, selectionChanged });
      if (!isAccessible) {
        if (!album.children) await loadCachedAlbumTree(album);
      } else if (!album.children) {
        const subFolders = await fetchFolder(album.path, false, config.settings.folderSort);
        if (subFolders) {
          album.children = [subFolders];
          // A leaf album still has a useful root-folder node for folder
          // actions and context. Show it when the album is selected.
          if (!subFolders.has_subfolders) {
            album.is_expanded = true;
          }
        }
      }
    }, 0);
  });
};

/// dlb click album to select it and expand/collapse its folders
const dlbClickAlbum = async (album: any) => {
  await clickAlbum(album);
  await expandAlbum(album);
};

/// click album icon to expand or collapse next level folders
const expandAlbum = async (album: any, forceRefresh = false) => {
  const willExpand = forceRefresh ? true : !album.is_expanded;

  album.is_expanded = willExpand; 
  
  await refreshAlbumAccess(album);
  if (album.is_expanded && album.is_accessible === false) {
    if (!album.children || forceRefresh) await loadCachedAlbumTree(album);
    return;
  }
  if (album.is_expanded && (!album.children || forceRefresh)) {
    const subFolders = await fetchFolder(album.path, false, config.settings.folderSort);
    if(subFolders) {
      album.children = [subFolders];
    }
  }
};

const toggleAlbumExpansion = async (album: Album) => {
  await expandAlbum(album);
};

/// click folder to select
const clickFolder = async (albumIdVal: number, folder: Folder) => {
  console.log('AlbumList.vue-clickFolder:', folder);
  if (isMainPane.value) {
    uiStore.setActivePane('left-sidebar');
  }
  await selection.selectFolder(albumIdVal, folder);
};

const focusAlbumListRoot = (event: MouseEvent) => {
  // If clicking on an input, don't focus the album list root
  // This prevents inputs inside (like folder renaming) from blurring
  if (event.target instanceof HTMLInputElement) {
    return;
  }
  if (isMainPane.value) {
    uiStore.setActivePane('left-sidebar');
  }
  albumListRootRef.value?.focus({ preventScroll: true });
};

const waitForNextFrame = () => new Promise<void>((resolve) => {
  window.requestAnimationFrame(() => resolve());
});

const focusExpandedFolderTree = async (albumId: number) => {
  await nextTick();
  await waitForNextFrame();
  const albumListRoot = albumListRootRef.value;
  const folderTreeRoot = albumListRoot?.querySelector(
    `[data-album-id="${albumId}"] [data-folder-tree-root="true"]`
  ) as HTMLElement | null;
  folderTreeRoot?.focus({ preventScroll: true });
};

const shouldHandleAlbumListNavigation = (key: string) => {
  if (isDragging.value || (props.selectionSource !== 'local' && uiStore.inputStack.length > 0)) return false;
  if (isMainPane.value && uiStore.activePane !== 'left-sidebar') return false;
  if (document.activeElement !== albumListRootRef.value) return false;

  const navigationKeys = ['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'Home', 'End', 'Enter'];
  return navigationKeys.includes(key) && albums.value.length > 0;
};

const handleAlbumListKeyDown = async (key: string) => {
  if (!shouldHandleAlbumListNavigation(key)) return;

  const currentIndex = albums.value.findIndex(album => album.id === selection.albumId.value);
  const fallbackIndex = currentIndex >= 0 ? currentIndex : 0;
  const currentAlbum = albums.value[fallbackIndex];
  if (!currentAlbum) return;

  switch (key) {
    case 'ArrowUp':
      selection.selectAlbum(albums.value[Math.max(0, fallbackIndex - 1)] ?? currentAlbum);
      break;
    case 'ArrowDown':
      selection.selectAlbum(albums.value[Math.min(albums.value.length - 1, fallbackIndex + 1)] ?? currentAlbum);
      break;
    case 'ArrowRight':
      if (selection.selected.value) {
        if (!currentAlbum.is_expanded || !currentAlbum.children || currentAlbum.children.length === 0) {
          await expandAlbum(currentAlbum);
        }

        const rootFolder = currentAlbum.children?.[0];
        if (rootFolder) {
          await clickFolder(currentAlbum.id, rootFolder);
          await focusExpandedFolderTree(currentAlbum.id);
        }
      }
      break;
    case 'Home':
      selection.selectAlbum(albums.value[0] ?? currentAlbum);
      break;
    case 'End':
      selection.selectAlbum(albums.value[albums.value.length - 1] ?? currentAlbum);
      break;
    case 'Enter':
      selection.selectAlbum(currentAlbum);
      break;
  }
};

const handleLocalAlbumListKeyDown = (event: KeyboardEvent) => {
  if (!shouldHandleAlbumListNavigation(event.key)) return;
  event.preventDefault();
  void handleAlbumListKeyDown(event.key);
};

/// click the final sub-folder to select it
const clickFinalSubFolder = async (albumIdVal: number, folderPathVal: string) => {

  console.log('AlbumList.vue-clickFinalSubFolder:', albumIdVal, folderPathVal);
  let album = getAlbumById(albumIdVal);
  if(!album) {
    return;
  }

  // If navigating to the album root path, select the root folder directly.
  // expandFinalFolder returns null for the root path (empty relative path),
  // so we handle it here instead.
  if (folderPathVal === album.path) {
    if (selection.selected.value) {
      clickAlbum(album);
      return;
    }
    await expandAlbum(album, true);
    const rootFolder = album.children?.[0];
    if (rootFolder) {
      await clickFolder(album.id, rootFolder);
      scrollToFolder(albumListRootRef.value, rootFolder.path);
    }
    return;
  }

  if (selection.selected.value) {  // album is selected
    clickAlbum(album);
  } else {    // album's sub-folder is selected
    // expand the album's folder
    await expandAlbum(album, true);

    // recursively expand the final sub-folder path
    const folder: Folder | null = await expandFinalFolder(album, folderPathVal);
    if (folder) {
      await clickFolder(album.id, folder);
      scrollToFolder(albumListRootRef.value, folder.path);
    }
  }
};

/// drag albums to change their display order
const onDragStart = () => {
  isDragging.value = true;
  uiStore.removeInputHandler('AlbumListDrag');
  uiStore.pushInputHandler('AlbumListDrag');
};

const onDragEnd = async ({ oldIndex, newIndex }: DraggableEvent) => {
  isDragging.value = false;
  setTimeout(() => uiStore.removeInputHandler('AlbumListDrag'), 0);
  if (oldIndex === newIndex) return;
  try {
    await reorderAlbums(albums.value.map((album, displayOrder) => ({ id: album.id, displayOrder })));
  } catch (error) {
    console.error('Failed to reorder albums:', error);
    const restoredAlbums = await getAllAlbums();
    if (Array.isArray(restoredAlbums)) {
      albums.value = restoredAlbums;
      await loadAlbumCovers();
    }
  }
}

function handleReorderOutsidePointerDown(event: PointerEvent) {
  if (event.button !== 0 || reorderingAlbumId.value === null || isDragging.value) return;
  if (event.target instanceof Element && event.target.closest('[data-reordering-album="true"]')) return;
  reorderingAlbumId.value = null;
}

// Expose methods
defineExpose({
  isCreatingFolder,
  canCreateSelectedFolder,
  selectedFolder,
  startNewFolder: async () => { await selectedFolderTree.value?.startNewFolder(); },
  albums,
  clickNewAlbum,
  openAlbumEdit,
  refreshAlbums,
  clickFinalSubFolder,
});

</script>


<style scoped>
.album-title-marquee {
  background-image: linear-gradient(
    100deg,
    var(--color-primary) 0%,
    var(--color-primary) 40%,
    color-mix(in oklab, var(--color-primary) 55%, var(--color-base-100)) 50%,
    var(--color-primary) 60%,
    var(--color-primary) 100%
  );
  background-size: 250% 100%;
  color: var(--color-primary);
  -webkit-text-fill-color: transparent;
  background-clip: text;
  -webkit-background-clip: text;
  animation: album-title-marquee 2.2s linear infinite;
}

@media (prefers-reduced-motion: reduce) {
  .album-title-marquee {
    background: none;
    color: var(--color-primary);
    -webkit-text-fill-color: currentColor;
    animation: none;
  }
}

@keyframes album-title-marquee {
  from {
    background-position: 150% 0;
  }
  to {
    background-position: -150% 0;
  }
}
</style>
