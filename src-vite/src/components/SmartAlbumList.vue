<template>
  <div class="sidebar-panel">
    <PanelHeader :title="$t('album.smart_album_list')" :count="customSmartAlbums.length">
      <template #actions>
        <TButton
          :icon="IconAdd"
          :buttonSize="'small'"
          :tooltip="$t('album.add_smart_album')"
          @click="clickAddSmartAlbum"
        />
      </template>
    </PanelHeader>

    <div v-if="customSmartAlbums.length > 0" class="mx-1 mb-2 px-1 shrink-0">
      <SearchInput v-model="smartAlbumSearch" :placeholder="$t('album.search_smart_albums')" />
    </div>

    <div v-if="filteredSmartAlbums.length > 0" class="flex min-h-0 flex-1 transform-gpu overflow-hidden rounded-box">
      <VueDraggable
        v-model="customSmartAlbums"
        tag="ul"
        :disabled="reorderingSmartAlbumId === null || !canReorderSmartAlbums"
        handle=".smart-album-drag-handle"
        direction="vertical"
        :group="{ name: 'smart-album-list', pull: false, put: false }"
        :force-fallback="true"
        ghost-class="sidebar-reorder-placeholder"
        :revertOnSpill="true"
        :bubble-scroll="false"
        :animation="150"
        @start="setReorderDragging(true); onDragStart()"
        @end="setReorderDragging(false); onDragEnd($event)"
        @drop.stop
        class="min-h-0 flex-1 overflow-x-hidden overflow-y-auto select-none"
      >
        <li v-for="smartAlbum in filteredSmartAlbums" :key="smartAlbum.id">
          <div
            :data-smart-album-reorder-area="reorderingSmartAlbumId === smartAlbum.id ? 'true' : undefined"
            :class="[
              'sidebar-item sidebar-item-media group transition-colors',
              libConfig.smartAlbum.type === 'custom' && libConfig.smartAlbum.id === smartAlbum.id ? 'sidebar-item-selected' : 'sidebar-item-hover',
            ]"
            @click="clickCustomSmartAlbum(smartAlbum)"
            @contextmenu.prevent.stop="(event: MouseEvent) => handleSmartAlbumContextMenu(smartAlbum, event)"
          >
            <IconDragHandle
              v-if="reorderingSmartAlbumId === smartAlbum.id && canReorderSmartAlbums"
              class="smart-album-drag-handle p-1 w-6 h-6 shrink-0 cursor-ns-resize text-base-content/30"
              :title="$t('menu.album.reorder')"
              @click.stop
            />
            <div class="w-10 h-10 mr-2 rounded-box shrink-0 overflow-hidden border border-base-content/5 bg-base-content/5">
              <img
                v-if="getSmartAlbumCount(smartAlbum) > 0 && getSmartAlbumCoverSrc(smartAlbum) && Number(smartAlbumCoverErrors[smartAlbum.id]) !== Number(smartAlbum.coverFileId)"
                :src="getSmartAlbumCoverSrc(smartAlbum)"
                class="w-full h-full object-cover"
                @error="smartAlbumCoverErrors[smartAlbum.id] = Number(smartAlbum.coverFileId)"
              />
              <div v-else class="w-full h-full flex items-center justify-center text-base-content/30">
                <IconError class="w-5 h-5" />
              </div>
            </div>
            <span class="sidebar-item-label">{{ smartAlbum.name }}</span>
            <div class="ml-auto flex flex-row items-center text-base-content/30">
              <span
                v-if="hasSmartAlbumCount(smartAlbum)"
                class="sidebar-item-count shrink-0"
              >{{ getSmartAlbumCount(smartAlbum).toLocaleString() }}</span>
              <div :class="[isSmartAlbumSelected(smartAlbum) ? '' : 'hidden group-hover:flex']">
                <ContextMenu
                  :ref="(element: any) => { if (element) smartAlbumContextMenus[smartAlbum.id] = element }"
                  :iconMenu="IconMore"
                  :menuItems="getMoreMenuItems(smartAlbum)"
                  :smallIcon="true"
                />
              </div>
            </div>
          </div>
        </li>
      </VueDraggable>
    </div>
    <div v-else-if="customSmartAlbums.length > 0" class="sidebar-empty text-sm">
      <span class="text-center">{{ $t('album.no_smart_albums_found') }}</span>
    </div>
    <div v-else class="sidebar-empty text-sm">
      <span>{{ $t('album.no_smart_albums.description') }}</span>
      <button
        type="button"
        class="t-button-primary flex items-center gap-1.5"
        @click="clickAddSmartAlbum"
      >
        <IconAdd class="w-4 h-4" />
        {{ $t('album.add_smart_album') }}
      </button>
    </div>

    <SmartAlbumEdit
      v-if="showEditDialog"
      :smartAlbum="editingSmartAlbum"
      @ok="saveSmartAlbum"
      @cancel="closeEditDialog"
    />
    <MessageBox
      v-if="showDeleteDialog"
      :title="$t('album.smart_edit.remove_title')"
      :message="$t('album.smart_edit.delete_message', { name: deletingSmartAlbum?.name || '' })"
      :OkText="$t('album.smart_edit.delete')"
      :cancelText="$t('msgbox.cancel')"
      warningOk
      @ok="confirmDeleteSmartAlbum"
      @cancel="closeDeleteDialog"
    />
  </div>
</template>

<script setup lang="ts">
import SearchInput from '@/components/SearchInput.vue';
import { ref, computed, watch, onMounted, onBeforeUnmount } from 'vue';
import { useI18n } from 'vue-i18n';
import { listen } from '@tauri-apps/api/event';
import { VueDraggable, type DraggableEvent } from 'vue-draggable-plus';
import { config, libConfig } from '@/common/config';
import { useUIStore } from '@/stores/uiStore';
import { useReorderCursor, getThumbUrl, getThumbnailDataUrl, getThumbnailDataUrlInflight, isWin, setThumbnailDataUrlInflight } from '@/common/utils';
import { getFileThumbById, getSmartQueryCountAndSum } from '@/common/api';
import { useLibraryChangeRefresh } from '@/composables/useLibraryChangeRefresh';
import { IconAdd, IconDragHandle, IconEdit, IconMore, IconError, IconOrder, IconRemove } from '@/common/icons';
import TButton from '@/components/TButton.vue';
import PanelHeader from '@/components/PanelHeader.vue';
import ContextMenu from '@/components/ContextMenu.vue';
import SmartAlbumEdit from '@/components/SmartAlbumEdit.vue';
import MessageBox from '@/components/MessageBox.vue';

const setReorderDragging = useReorderCursor();

const customSmartAlbums = ref<any[]>([]);
const uiStore = useUIStore();
const { t } = useI18n();
const showEditDialog = ref(false);
const editingSmartAlbum = ref<any | null>(null);
const showDeleteDialog = ref(false);
const deletingSmartAlbum = ref<any | null>(null);
const smartAlbumContextMenus = ref<Record<string, any>>({});
const smartAlbumCoverErrors = ref<Record<string, number>>({});
const smartAlbumCoverUrls = ref<Record<string, string>>({});
const reorderingSmartAlbumId = ref<string | null>(null);
const isDraggingSmartAlbum = ref(false);
const smartAlbumSearch = ref('');
const canReorderSmartAlbums = computed(() => customSmartAlbums.value.length > 1 && !smartAlbumSearch.value.trim());
let smartAlbumCoverLoadToken = 0;
let smartCountRequest = 0;
let smartCountsDisposed = false;
const unlistenSmartCounts: (() => void)[] = [];

const filteredSmartAlbums = computed(() => {
  const query = smartAlbumSearch.value.trim().toLowerCase();
  if (!query) return customSmartAlbums.value;
  return customSmartAlbums.value.filter(smartAlbum => smartAlbum.name.toLowerCase().includes(query));
});

watch(() => libConfig.smartAlbums, (albums) => {
  customSmartAlbums.value = Array.isArray(albums) ? [...albums] : [];
}, { immediate: true });

// Counts are computed per smart query. Re-fetch whenever the set of albums or
// their queries change (id/updatedAt), so each
// album shows its own count instead of the currently-viewed query's count.
const smartAlbumCountSignature = computed(() =>
  (libConfig.smartAlbums || []).map((album: any) => `${album.id}:${album.updatedAt ?? album.createdAt ?? ''}`).join('|')
);

async function refreshSmartAlbumCounts() {
  const request = ++smartCountRequest;
  const libraryId = libConfig._libraryId;
  const albums = customSmartAlbums.value.filter((album: any) => {
    const rules = Array.isArray(album?.query?.rules) ? album.query.rules : [];
    return rules.length > 0;
  });
  if (albums.length === 0) return;

  const results = await Promise.all(albums.map(async (album: any) => {
    const query = album.query;
    try {
      const params = {
        version: Number(query.version || 1),
        match: query.match === 'any' ? 'any' : 'all',
        rules: query.rules,
        sortType: Number(album?.sort?.type ?? 0),
        sortOrder: Number(album?.sort?.order ?? 1),
        folderSort: Number(config.settings.folderSort || 0),
        calendarSort: Number(config.settings.calendarSort || 0),
        // Count/sum query is not grouped, so category ordering is irrelevant here.
        categorySort: 0,
      };
      const result = await getSmartQueryCountAndSum(params);
      return [String(album.id), Number(result?.[0] || 0)] as const;
    } catch {
      return [String(album.id), 0] as const;
    }
  }));

  if (smartCountsDisposed || request !== smartCountRequest || libraryId !== libConfig._libraryId) return;
  const countMap = Object.fromEntries(results);
  libConfig.smartAlbums = (libConfig.smartAlbums || []).map((album: any) => ({
    ...album,
    count: countMap[String(album.id)] ?? 0,
  }));
}
useLibraryChangeRefresh(refreshSmartAlbumCounts);

watch(
  () => [smartAlbumCountSignature.value, libConfig._libraryId],
  () => { void refreshSmartAlbumCounts(); },
  { immediate: true },
);

watch(canReorderSmartAlbums, (canReorder) => {
  if (!canReorder) reorderingSmartAlbumId.value = null;
});

watch(() => libConfig._libraryId, () => {
  reorderingSmartAlbumId.value = null;
});

const getSmartAlbumCoverSrc = (smartAlbum: any) => {
  const coverFileId = Number(smartAlbum?.coverFileId || 0);
  if (!coverFileId) return '';
  return isWin ? smartAlbumCoverUrls.value[String(smartAlbum.id)] || '' : getThumbUrl(coverFileId, false, config.settings.thumbnailSize);
};

const loadWindowsSmartAlbumCovers = async (albums: any[]) => {
  if (!isWin) return;
  const loadToken = ++smartAlbumCoverLoadToken;

  const covers = await Promise.all(albums.map(async (smartAlbum) => {
    const coverFileId = Number(smartAlbum?.coverFileId || 0);
    if (!coverFileId) return [String(smartAlbum.id), ''] as const;

    const inflight = getThumbnailDataUrlInflight(coverFileId, config.settings.thumbnailSize);
    const url = await (inflight || setThumbnailDataUrlInflight(
      coverFileId,
      config.settings.thumbnailSize,
      getFileThumbById(coverFileId, config.settings.thumbnailSize, false)
        .then(thumb => getThumbnailDataUrl(thumb, '', false, config.settings.thumbnailSize))
    ));
    return [String(smartAlbum.id), url || getThumbUrl(coverFileId, false, config.settings.thumbnailSize)] as const;
  }));

  if (loadToken !== smartAlbumCoverLoadToken) return;
  smartAlbumCoverUrls.value = Object.fromEntries(covers.filter(([, url]) => url));
};

watch(
  () => customSmartAlbums.value.map((smartAlbum: any) => [smartAlbum.id, smartAlbum.coverFileId]),
  () => { void loadWindowsSmartAlbumCovers(customSmartAlbums.value); },
  { immediate: true },
);

function clickCustomSmartAlbum(smartAlbum: any) {
  libConfig.smartAlbum.type = 'custom';
  libConfig.smartAlbum.id = smartAlbum.id;
}

const isSmartAlbumSelected = (smartAlbum: any) => libConfig.smartAlbum.type === 'custom' && libConfig.smartAlbum.id === smartAlbum.id;
const getSmartAlbumCount = (smartAlbum: any) => {
  return Number(smartAlbum?.count || 0);
};
const hasSmartAlbumCount = (smartAlbum: any) => getSmartAlbumCount(smartAlbum) > 0;

function clickAddSmartAlbum() {
  editingSmartAlbum.value = null;
  showEditDialog.value = true;
}

function handleSmartAlbumContextMenu(smartAlbum: any, event: MouseEvent) {
  clickCustomSmartAlbum(smartAlbum);
  smartAlbumContextMenus.value[smartAlbum.id]?.open?.(event.clientX, event.clientY);
}

const getMoreMenuItems = (smartAlbum: any) => [
  {
    label: t('album.smart_edit.title_edit'),
    icon: IconEdit,
    action: () => clickEditSmartAlbum(smartAlbum),
  },
  {
    label: "-",
    action: null
  },
  {
    label: t('menu.album.reorder'),
    icon: IconOrder,
    disabled: !canReorderSmartAlbums.value,
    action: () => { reorderingSmartAlbumId.value = smartAlbum.id; },
  },
  {
    label: "-",
    action: null
  },
  {
    label: t('album.smart_edit.delete'),
    icon: IconRemove,
    danger: true,
    action: () => clickDeleteSmartAlbum(smartAlbum),
  },
];

function handleReorderOutsidePointerDown(event: PointerEvent) {
  if (event.button !== 0 || reorderingSmartAlbumId.value === null || isDraggingSmartAlbum.value) return;
  if (event.target instanceof Element && event.target.closest('[data-smart-album-reorder-area]')) return;
  reorderingSmartAlbumId.value = null;
}

onMounted(async () => {
  document.addEventListener('pointerdown', handleReorderOutsidePointerDown, true);
  for (const eventName of ['album-updated', 'index_finished']) {
    const stop = await listen(eventName, (event: any) => {
      if (eventName === 'album-updated' && !event.payload?.filtersChanged) return;
      void refreshSmartAlbumCounts();
    });
    if (smartCountsDisposed) { stop(); return; }
    unlistenSmartCounts.push(stop);
  }
});

onBeforeUnmount(() => {
  smartCountsDisposed = true;
  ++smartCountRequest;
  unlistenSmartCounts.forEach(stop => stop());
  document.removeEventListener('pointerdown', handleReorderOutsidePointerDown, true);
  uiStore.removeInputHandler('SmartAlbumListDrag');
});

function onDragStart() {
  isDraggingSmartAlbum.value = true;
  uiStore.removeInputHandler('SmartAlbumListDrag');
  uiStore.pushInputHandler('SmartAlbumListDrag');
}

function onDragEnd({ oldIndex, newIndex }: DraggableEvent) {
  isDraggingSmartAlbum.value = false;
  setTimeout(() => uiStore.removeInputHandler('SmartAlbumListDrag'), 0);
  if (oldIndex === newIndex) return;
  libConfig.smartAlbums = [...customSmartAlbums.value];
}

function clickEditSmartAlbum(smartAlbum: any) {
  editingSmartAlbum.value = smartAlbum;
  showEditDialog.value = true;
}

function closeEditDialog() {
  showEditDialog.value = false;
  editingSmartAlbum.value = null;
}

function saveSmartAlbum(smartAlbum: any) {
  const albums = [...(libConfig.smartAlbums || [])];
  const index = albums.findIndex((item: any) => item.id === smartAlbum.id);
  if (index >= 0) {
    albums[index] = smartAlbum;
  } else {
    albums.push(smartAlbum);
  }
  libConfig.smartAlbums = albums;
  libConfig.smartAlbum.type = 'custom';
  libConfig.smartAlbum.id = smartAlbum.id;
  closeEditDialog();
}

function clickDeleteSmartAlbum(smartAlbum: any) {
  deletingSmartAlbum.value = smartAlbum;
  showDeleteDialog.value = true;
}

function closeDeleteDialog() {
  showDeleteDialog.value = false;
  deletingSmartAlbum.value = null;
}

function confirmDeleteSmartAlbum() {
  const smartAlbum = deletingSmartAlbum.value;
  if (!smartAlbum) return;
  libConfig.smartAlbums = (libConfig.smartAlbums || []).filter((item: any) => item.id !== smartAlbum.id);
  if (libConfig.smartAlbum.type === 'custom' && libConfig.smartAlbum.id === smartAlbum.id) {
    libConfig.smartAlbum.type = 'system';
    libConfig.smartAlbum.id = null;
  }
  closeDeleteDialog();
}
</script>
