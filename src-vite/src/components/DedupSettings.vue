<template>
  <ModalDialog class="w-130" :title="$t('info_panel.dedup.keep_rules.title')" position-key="dedup-keep-rules" @cancel="emit('cancel')">
    <div class="space-y-2 max-h-[65vh] overflow-y-auto select-none">
      <p class="ui-section-label mx-2">{{ $t('info_panel.dedup.keep_rules.description') }}</p>
      <section :aria-label="$t('info_panel.dedup.keep_rules.title')" class="p-2 space-y-3">
        <div class="space-y-2">
          <div class="flex items-start justify-between gap-2">
            <div class="min-w-0 flex items-start gap-1.5 ui-section-label">
              <span class="shrink-0" aria-hidden="true">①</span>
              <span class="min-w-0 flex flex-col gap-0.5">
                <span class="flex flex-wrap items-center gap-1.5">
                  {{ $t('info_panel.dedup.keep_rules.folders') }}
                  <span class="rounded-box border border-base-content/5 bg-base-100/30 px-1.5 text-xs font-medium text-base-content/50">
                    {{ $t('msgbox.manage_libraries.current') }}
                  </span>
                </span>
                <span class="text-xs text-base-content/30">{{ $t('info_panel.dedup.keep_rules.subfolders') }}</span>
              </span>
            </div>
            <PanelActionButton
              class="shrink-0"
              :icon="IconAdd"
              :title="$t('info_panel.dedup.keep_rules.add_folder')"
              :disabled="!folderPathsReady"
              @click="showFolderPicker = true"
            >
              {{ $t('info_panel.dedup.keep_rules.add_folder') }}
            </PanelActionButton>
          </div>
          <div class="ml-4 rounded-box bg-base-100/30 border border-base-content/10 text-sm">
            <div class="m-1 min-h-8 transform-gpu overflow-hidden rounded-box">
              <VueDraggable
                v-if="folderPathsReady && preferredFolderIds.length"
                :key="libConfig._libraryId"
                v-model="preferredFolderIds"
                tag="ul"
                class="max-h-64 overflow-x-hidden overflow-y-auto"
                handle=".preferred-folder-drag-handle"
                direction="vertical"
                :group="{ name: 'preferred-folders', pull: false, put: false }"
                :force-fallback="true"
                ghost-class="preferred-folder-reorder-placeholder"
                :revertOnSpill="true"
                :bubble-scroll="false"
                :animation="150"
                @start="setReorderDragging(true)"
                @end="setReorderDragging(false)"
              >
                <li
                  v-for="(folderId, index) in preferredFolderIds"
                  :key="folderId"
                  class="group/preferred-folder flex h-8 cursor-pointer items-center rounded-box border-2 border-transparent p-1 gap-1"
                  :class="selectedFolder === folderId ? 'bg-base-100 text-base-content' : 'hover:bg-base-100/30 hover:text-base-content'"
                  :aria-current="selectedFolder === folderId ? 'true' : undefined"
                  tabindex="0"
                  @click="selectedFolder = folderId"
                  @keydown.enter.self.prevent="selectedFolder = folderId"
                  @keydown.space.self.prevent="selectedFolder = folderId"
                >
                  <IconDragHandle
                    class="preferred-folder-drag-handle size-4 shrink-0 cursor-ns-resize text-base-content/30"
                    :class="selectedFolder !== folderId && folderActionVisibility"
                    aria-hidden="true"
                  />
                  <Breadcrumb
                    class="min-w-0 flex-1"
                    :icon="IconFolder"
                    :items="folderBreadcrumbItems(folderId, folderPaths.get(folderId) || '')"
                    size="small"
                    disabled
                  />
                  <TButton
                    class="shrink-0"
                    :class="selectedFolder !== folderId && folderActionVisibility"
                    :icon="IconRemove"
                    buttonSize="small"
                    :tooltip="$t('menu.album.remove')"
                    @click.stop="removeFolder(index)"
                  />
                </li>
              </VueDraggable>
              <p v-else-if="folderPathsReady || folderPathsFailed" class="flex min-h-8 items-center justify-center px-2 text-center text-xs text-base-content/50">
                {{ folderPathsFailed ? $t('msgbox.select_folder.error') : $t('info_panel.dedup.keep_rules.folders_skipped') }}
              </p>
            </div>
          </div>
        </div>
        <label class="flex items-center justify-between gap-3">
          <span class="min-w-0 flex items-center gap-1.5 ui-section-label">
            <span class="shrink-0" aria-hidden="true">②</span>
            <span class="min-w-0 flex flex-wrap items-center gap-x-2">
              <span>{{ $t('info_panel.dedup.keep_rules.format') }}</span>
              <span class="rounded-box border border-base-content/5 px-1.5 text-xs font-bold uppercase leading-normal tracking-wide text-base-content/30">{{ $t('info_panel.dedup.keep_rules.similar_only') }}</span>
            </span>
          </span>
          <select v-model="rules.preferFormat" class="select select-bordered select-sm w-auto max-w-[65%] shrink-0">
            <option value="ignore">{{ $t('info_panel.dedup.keep_rules.ignore') }}</option>
            <option value="raw">{{ $t('info_panel.dedup.keep_rules.raw_first') }}</option>
            <option value="jpegHeic">{{ $t('info_panel.dedup.keep_rules.jpeg_heic_first') }}</option>
          </select>
        </label>
        <label class="flex items-center justify-between gap-3">
          <span class="min-w-0 flex items-center gap-1.5 ui-section-label">
            <span class="shrink-0" aria-hidden="true">③</span>
            <span class="min-w-0 flex flex-wrap items-center gap-x-2">
              <span>{{ $t('info_panel.dedup.keep_rules.size') }}</span>
              <span class="rounded-box border border-base-content/5 px-1.5 text-xs font-bold uppercase leading-normal tracking-wide text-base-content/30">{{ $t('info_panel.dedup.keep_rules.similar_only') }}</span>
            </span>
          </span>
          <select v-model="rules.preferredSize" class="select select-bordered select-sm w-auto max-w-[65%] shrink-0">
            <option value="ignore">{{ $t('info_panel.dedup.keep_rules.ignore') }}</option>
            <option value="largestDimensions">{{ $t('info_panel.dedup.keep_rules.largest_dimensions') }}</option>
            <option value="smallestDimensions">{{ $t('info_panel.dedup.keep_rules.smallest_dimensions') }}</option>
            <option value="largestFileSize">{{ $t('info_panel.dedup.keep_rules.largest_file_size') }}</option>
            <option value="smallestFileSize">{{ $t('info_panel.dedup.keep_rules.smallest_file_size') }}</option>
          </select>
        </label>
        <label class="flex items-center justify-between gap-3">
          <span class="min-w-0 flex items-center gap-1.5 ui-section-label">
            <span class="shrink-0" aria-hidden="true">④</span>
            {{ $t('info_panel.dedup.keep_rules.time') }}
          </span>
          <select v-model="rules.preferredDate" class="select select-bordered select-sm w-auto max-w-[65%] shrink-0">
            <option value="createdEarliest">{{ $t('info_panel.dedup.keep_rules.created_earliest') }}</option>
            <option value="createdLatest">{{ $t('info_panel.dedup.keep_rules.created_latest') }}</option>
            <option value="modifiedEarliest">{{ $t('info_panel.dedup.keep_rules.modified_earliest') }}</option>
            <option value="modifiedLatest">{{ $t('info_panel.dedup.keep_rules.modified_latest') }}</option>
          </select>
        </label>
      </section>
    </div>
  </ModalDialog>
  <PreferredFolderDialog
    v-if="showFolderPicker"
    :folders="preferredFolderIds.map(id => folderPaths.get(id))"
    @add="addFolder"
    @cancel="showFolderPicker = false"
  />
</template>
<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { VueDraggable } from 'vue-draggable-plus';
import { getAllAlbumFoldersIncludingExcluded, getAllAlbums } from '@/common/api';
import { useReorderCursor, buildFolderBreadcrumbs } from '@/common/utils';
import { config, libConfig } from '@/common/config';
import { IconAdd, IconDragHandle, IconFolder, IconRemove, IconTrash } from '@/common/icons';
import { useUIStore } from '@/stores/uiStore';
import Breadcrumb from './Breadcrumb.vue';
import ModalDialog from './ModalDialog.vue';
import PanelActionButton from './PanelActionButton.vue';
import PreferredFolderDialog from './PreferredFolderDialog.vue';
import TButton from './TButton.vue';

const setReorderDragging = useReorderCursor();

const emit = defineEmits<{ cancel: [] }>();
const uiStore = useUIStore();
const rules = computed(() => config.dedup.keepRules);
const showFolderPicker = ref(false);
const selectedFolder = ref<number | null>(null);
const folderPaths = ref(new Map<number, string>());
const folderRootPaths = ref(new Map<number, string>());
const albumRootPaths = ref(new Map<number, string>());
const folderPathsReady = ref(false);
const folderPathsFailed = ref(false);
const preferredFolderIds = computed<number[]>({
  get: () => libConfig.dedupPreferredFolderIds,
  set: ids => { libConfig.dedupPreferredFolderIds = ids; },
});
const folderActionVisibility = 'opacity-0 pointer-events-none group-hover/preferred-folder:opacity-100 group-hover/preferred-folder:pointer-events-auto group-focus-within/preferred-folder:opacity-100 group-focus-within/preferred-folder:pointer-events-auto';

watch([() => libConfig._libraryId, () => libConfig._initialized], async ([libraryId, initialized], _, onCleanup) => {
  selectedFolder.value = null;
  showFolderPicker.value = false;
  folderPaths.value.clear();
  folderRootPaths.value.clear();
  albumRootPaths.value.clear();
  folderPathsReady.value = false;
  folderPathsFailed.value = false;
  if (!libraryId || !initialized) return;

  const ids = new Set(preferredFolderIds.value);
  if (!ids.size) {
    try {
      await loadAlbumRoots();
    } catch (error) {
      console.error('Failed to resolve album roots:', error);
    }
    folderPathsReady.value = true;
    return;
  }

  let active = true;
  onCleanup(() => { active = false; });
  try {
    const [folders] = await Promise.all([
      getAllAlbumFoldersIncludingExcluded(),
      loadAlbumRoots(),
    ]);
    if (!active || libraryId !== libConfig._libraryId) return;
    for (const folder of folders) {
      if (ids.has(folder.id)) {
        folderPaths.value.set(folder.id, folder.path);
        folderRootPaths.value.set(folder.id, albumRootPaths.value.get(Number(folder.album_id)) || '');
      }
    }
    const remainingIds = preferredFolderIds.value.filter(id => folderPaths.value.has(id));
    if (remainingIds.length !== preferredFolderIds.value.length) preferredFolderIds.value = remainingIds;
    folderPathsReady.value = true;
  } catch (error) {
    console.error('Failed to resolve preferred folders:', error);
    if (active) folderPathsFailed.value = true;
  }
}, { immediate: true });

function handleKeyDown(event: KeyboardEvent) {
  if (event.key !== 'Escape' || event.defaultPrevented) return;
  event.preventDefault();
  event.stopImmediatePropagation();
  if (showFolderPicker.value) showFolderPicker.value = false;
  else emit('cancel');
}

onMounted(() => {
  uiStore.pushInputHandler('DedupSettings');
  window.addEventListener('keydown', handleKeyDown);
});

onBeforeUnmount(() => {
  window.removeEventListener('keydown', handleKeyDown);
  uiStore.removeInputHandler('DedupSettings');
});

async function loadAlbumRoots() {
  const albums = await getAllAlbums();
  albumRootPaths.value = new Map<number, string>(albums
    .map((album: any) => [Number(album.id), String(album.path || '')] as const)
    .filter(([, path]) => Boolean(path)));
}

function addFolder(folder: { id: number; path: string; albumId?: number }) {
  folderPaths.value.set(folder.id, folder.path);
  folderRootPaths.value.set(folder.id, albumRootPaths.value.get(Number(folder.albumId)) || '');
  if (!preferredFolderIds.value.includes(folder.id)) preferredFolderIds.value.push(folder.id);
  showFolderPicker.value = false;
}

function folderBreadcrumbItems(folderId: number, folderPath: string) {
  const rootPath = folderRootPaths.value.get(folderId) || '';
  if (rootPath) return buildFolderBreadcrumbs(folderPath, rootPath);
  const parts = folderPath.replace(/\\/g, '/').split('/').filter(Boolean);
  return parts.map((label, index) => ({
    label,
    path: `/${parts.slice(0, index + 1).join('/')}`,
  }));
}

function removeFolder(index: number) {
  const [removed] = preferredFolderIds.value.splice(index, 1);
  if (selectedFolder.value === removed) selectedFolder.value = null;
}

</script>

<style scoped>
.preferred-folder-reorder-placeholder {
  visibility: hidden;
}
</style>
