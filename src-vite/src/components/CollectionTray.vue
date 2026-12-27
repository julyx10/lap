<template>
  <section
    data-collection-tray-root="true"
    :data-collection-drop-new="collections.length === 0 ? 'true' : undefined"
    class="collection-tray min-h-0 flex flex-col border-t border-base-content/5"
    :class="libConfig.activePane === 'collection' ? '' : 'sidebar-pane-inactive'"
  >
    <PanelHeader
      class="cursor-pointer"
      :title="$t('collection.title')"
      :count="collections.length"
      @click="$emit('toggle-expanded')"
    >
      <template #leading>
        <TButton
          :icon="IconRight"
          :buttonSize="'small'"
          iconClasses="transition-transform duration-200"
          :iconStyle="{ transform: expanded ? 'rotate(90deg)' : 'rotate(0deg)' }"
          @click.stop="$emit('toggle-expanded')"
        />
      </template>
      <template v-if="isItemDragging || expanded" #actions>
        <span v-if="isItemDragging" class="badge badge-sm badge-primary badge-outline shrink-0">
          {{ $t('collection.drop_title_hint') }}
        </span>
        <TButton
          v-if="expanded"
          :icon="IconAdd"
          :buttonSize="'small'"
          :tooltip="$t('collection.add')"
          :disabled="collections.length >= maxCollectionCount"
          @click.stop="addCollection"
        />
      </template>
    </PanelHeader>

    <transition
      enter-active-class="transition-all duration-200 ease-out"
      enter-from-class="opacity-0 -translate-y-1"
      enter-to-class="opacity-100 translate-y-0"
      leave-active-class="transition-all duration-150 ease-in"
      leave-from-class="opacity-100 translate-y-0"
      leave-to-class="opacity-0 -translate-y-1"
    >
      <div v-if="expanded" class="flex min-h-0 flex-1 transform-gpu overflow-hidden">
        <div class="min-h-0 flex-1 overflow-x-hidden overflow-y-auto pb-1">
          <div v-if="collections.length > 10" class="mx-1 mb-2 px-1 shrink-0">
            <SearchInput v-model="searchQuery" :placeholder="$t('collection.search')" />
          </div>
          <VueDraggable
            v-model="collections"
            class="px-1"
            :animation="150"
            handle=".collection-drag-handle"
            direction="vertical"
            :group="{ name: 'collection-tray', pull: false, put: false }"
            :force-fallback="true"
            ghost-class="sidebar-reorder-placeholder"
            :revertOnSpill="true"
            :bubble-scroll="false"
            :disabled="reorderingCollectionId === null || !canReorderCollections"
            @start="setReorderDragging(true); onReorderStart()"
            @end="setReorderDragging(false); onReorderEnd($event)"
            @drop.stop
          >
            <div
              v-for="collection in filteredCollections"
              :key="collection.id"
              :data-collection-reorder-area="reorderingCollectionId === collection.id ? 'true' : undefined"
              :data-collection-drop-id="renamingId === collection.id ? undefined : collection.id"
              :class="[
                'sidebar-item group border-2 border-transparent transition-colors',
                selectedId === collection.id ? 'sidebar-item-selected' : 'sidebar-item-hover',
              ]"
              @click="selectCollection(collection)"
              @contextmenu.prevent.stop="openCollectionMenu(collection, $event)"
            >
            <IconDragHandle
              v-if="reorderingCollectionId === collection.id && canReorderCollections"
              class="collection-drag-handle p-1 w-6 h-6 shrink-0 cursor-ns-resize text-base-content/30"
              :title="$t('menu.album.reorder')"
              @click.stop
            />
            <IconCollection class="pr-1 w-6 h-6 shrink-0" />
            <input
              v-if="renamingId === collection.id"
              ref="renameInputRef"
              v-model="renameValue"
              class="input px-1 min-w-0 flex-1 text-base"
              maxlength="64"
              @click.stop
              @mousedown.stop
              @keydown.enter.prevent="commitRename(collection)"
              @keydown.escape.prevent="cancelRename"
              @blur="commitRename(collection)"
            />
            <span v-else class="sidebar-item-label" @dblclick.stop="startRename(collection)">{{ collection.name }}</span>
            <div class="ml-auto flex flex-row items-center text-base-content/30">
              <span
                v-if="renamingId !== collection.id && Number(libConfig.collection.quickCollectionId || 0) === collection.id"
                class="mr-1 px-1 py-0.5 rounded text-[10px] leading-none font-medium bg-primary/15 text-primary shrink-0"
                :title="$t('collection.quick_collection')"
              >Q</span>
              <span
                v-if="renamingId !== collection.id && getCollectionDisplayCount(collection) > 0"
                class="sidebar-item-count shrink-0"
              >
                {{ getCollectionDisplayCount(collection).toLocaleString() }}
              </span>
              <div
                v-if="renamingId !== collection.id"
                :class="[
                  selectedId === collection.id ? '' : 'hidden group-hover:block',
                ]"
              >
                <ContextMenu
                  :ref="(menu: any) => { if (menu) collectionMenus[collection.id] = menu; else delete collectionMenus[collection.id]; }"
                  :iconMenu="IconMore"
                  :menuItems="collectionMenuItems(collection)"
                  :smallIcon="true"
                />
              </div>
            </div>
            </div>
          </VueDraggable>
          <div v-if="collections.length > 0 && filteredCollections.length === 0" class="sidebar-empty text-sm">
            <span class="text-center">{{ $t('collection.not_found') }}</span>
          </div>
          <div
            v-if="!isLoadingCollections && collections.length === 0 && !renamingId"
            class="mt-2 px-3 py-3 flex flex-col items-center gap-1 text-center text-base-content/50"
          >
            <span class="text-sm">{{ $t('collection.empty_content') }}</span>
            <span class="text-xs">{{ $t('collection.drop_here') }}</span>
          </div>
        </div>
      </div>
    </transition>

    <MessageBox
      v-if="deleteTarget"
      :title="$t('collection.delete_confirm_title')"
      :message="$t('collection.delete_confirm_message', { name: deleteTarget.name })"
      :OkText="$t('collection.delete_confirm_ok')"
      :cancelText="$t('msgbox.cancel')"
      :warningOk="true"
      @ok="confirmDelete"
      @cancel="deleteTarget = null"
    />
    <MessageBox
      v-if="clearTarget"
      :title="$t('collection.clear_confirm_title')"
      :message="$t('collection.clear_confirm_message', { name: clearTarget.name })"
      :OkText="$t('collection.clear_confirm_ok')"
      :cancelText="$t('msgbox.cancel')"
      @ok="confirmClear"
      @cancel="clearTarget = null"
    />
  </section>
</template>

<script setup lang="ts">
import PanelHeader from '@/components/PanelHeader.vue';
import { useReorderCursor } from '@/common/utils';
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { emit as tauriEmit, listen } from '@tauri-apps/api/event';
import { useI18n } from 'vue-i18n';
import { useUIStore } from '@/stores/uiStore';
import { config, libConfig } from '@/common/config';
import { clearCollection, createCollection, deleteCollection as deleteCollectionApi, getCollectionCounts, listCollections, renameCollection, reorderCollections } from '@/common/api';
import { useLibraryChangeRefresh } from '@/composables/useLibraryChangeRefresh';
import { IconAdd, IconRight, IconRename, IconMore, IconCollection, IconRemove, IconDragHandle, IconOrder } from '@/common/icons';
import { VueDraggable, type DraggableEvent } from 'vue-draggable-plus';
import ContextMenu from '@/components/ContextMenu.vue';
import MessageBox from '@/components/MessageBox.vue';
import SearchInput from '@/components/SearchInput.vue';
import TButton from '@/components/TButton.vue';

const setReorderDragging = useReorderCursor();

const props = defineProps({
  expanded: {
    type: Boolean,
    required: true,
  },
});

const emit = defineEmits(['toggle-expanded']);

const { t } = useI18n();
const uiStore = useUIStore();
type Collection = {
  id: number;
  name: string;
  sortOrder?: number;
  count: number;
};

const collections = ref<Collection[]>([]);
const isLoadingCollections = ref(true);
const maxCollectionCount = computed(() => Math.max(1, Number(config.main.maxCollectionCount) || 100));
const searchQuery = ref('');
const filteredCollections = computed(() => {
  const query = searchQuery.value.trim().toLocaleLowerCase();
  return query
    ? collections.value.filter(collection => collection.name.toLocaleLowerCase().includes(query))
    : collections.value;
});
watch(() => collections.value.length, (count) => {
  if (count <= 10) searchQuery.value = '';
});
watch(() => libConfig.activePane, () => {
  if (libConfig.activePane === 'collection') void loadCollections();
});
const selectedId = ref<number | null>(Number(libConfig.collection.selectedId || 0) || null);
const getCollectionDisplayCount = (collection: Collection) => Number(libConfig.collection.counts?.[String(collection.id)] || 0);
const reorderingCollectionId = ref<number | null>(null);
const isReorderingDrag = ref(false);
const collectionMenus = ref<Record<number, { open: (x: number, y: number) => void }>>({});
const renamingId = ref<number | null>(null);
const renameValue = ref('');
const renameInputRef = ref<HTMLInputElement | HTMLInputElement[] | null>(null);
const isItemDragging = ref(false);
const canReorderCollections = computed(() =>
  collections.value.length > 1 && !searchQuery.value.trim() && renamingId.value === null && !isItemDragging.value
);
watch(canReorderCollections, (canReorder) => {
  if (!canReorder) reorderingCollectionId.value = null;
});
watch(() => props.expanded, (expanded) => {
  if (expanded) return;
  reorderingCollectionId.value = null;
});
watch(() => libConfig._libraryId, () => { reorderingCollectionId.value = null; });
const deleteTarget = ref<Collection | null>(null);
const clearTarget = ref<Collection | null>(null);
let unlistenCollectionFilesDropped: (() => void) | null = null;
let unlistenCollectionsChanged: (() => void) | null = null;
let unlistenContentItemsDragState: (() => void) | null = null;
let unlistenLibrarySwitched: (() => void) | null = null;
let collectionCountRequest = 0;
let collectionListRequest = 0;
let isCollectionTrayMounted = true;

async function refreshCollectionCounts() {
  const request = ++collectionCountRequest;
  const libraryId = libConfig._libraryId;
  const counts = await getCollectionCounts();
  if (isCollectionTrayMounted && request === collectionCountRequest && counts && libraryId === libConfig._libraryId) {
    libConfig.collection.counts = counts;
  }
}
useLibraryChangeRefresh(refreshCollectionCounts);

onMounted(async () => {
  document.addEventListener('pointerdown', handleReorderOutsidePointerDown, true);
  try {
    await loadCollections();
  } finally {
    isLoadingCollections.value = false;
  }
  unlistenCollectionFilesDropped = await listen('collection-files-dropped', async () => {
    await loadCollections();
  });
  unlistenCollectionsChanged = await listen('collections-changed', async () => {
    await loadCollections();
  });
  unlistenContentItemsDragState = await listen('content-items-drag-state', (event: any) => {
    isItemDragging.value = Boolean(event.payload?.dragging);
  });
  unlistenLibrarySwitched = await listen('library-switched', async () => {
    selectedId.value = Number(libConfig.collection.selectedId || 0) || null;
    reorderingCollectionId.value = null;
    renamingId.value = null;
    renameValue.value = '';
    deleteTarget.value = null;
    await loadCollections();
  });
});

onBeforeUnmount(() => {
  isCollectionTrayMounted = false;
  collectionCountRequest++;
  document.removeEventListener('pointerdown', handleReorderOutsidePointerDown, true);
  uiStore.removeInputHandler('CollectionTrayDrag');
  unlistenCollectionFilesDropped?.();
  unlistenCollectionFilesDropped = null;
  unlistenCollectionsChanged?.();
  unlistenCollectionsChanged = null;
  unlistenContentItemsDragState?.();
  unlistenContentItemsDragState = null;
  unlistenLibrarySwitched?.();
  unlistenLibrarySwitched = null;
});

async function loadCollections(preferredId?: number) {
  const request = ++collectionListRequest;
  const libraryId = libConfig._libraryId;
  const [result] = await Promise.all([
    listCollections(),
    refreshCollectionCounts(),
  ]);
  if (
    !isCollectionTrayMounted
    || request !== collectionListRequest
    || libraryId !== libConfig._libraryId
  ) return;
  const countMap = libConfig.collection.counts || {};
  collections.value = Array.isArray(result)
    ? result.map((item: any) => ({
      id: Number(item.id),
      name: String(item.name || ''),
      sortOrder: Number(item.sortOrder || 0),
      count: Number(countMap[String(item.id)] || 0),
    }))
    : [];

  const nextSelectedId = Number(preferredId || libConfig.collection.selectedId || selectedId.value || 0);
  const selected = collections.value.find(item => item.id === nextSelectedId) || null;
  if (selected) {
    selectedId.value = selected.id;
    libConfig.collection.selectedId = selected.id;
  } else {
    selectedId.value = null;
    libConfig.collection.selectedId = null;
  }
}

function selectCollection(collection: Collection) {
  libConfig.activePane = 'collection';
  selectedId.value = collection.id;
  libConfig.collection.selectedId = collection.id;
  uiStore.requestCountUpdate({ source: 'collection', id: Number(collection.id) });
  libConfig.collection.activateTick = Number(libConfig.collection.activateTick || 0) + 1;
}

async function addCollection() {
  if (collections.value.length >= maxCollectionCount.value) return;
  const collection = await createCollection(t('collection.default_name', { index: collections.value.length + 1 }));
  if (!collection?.id) return;
  await loadCollections(Number(collection.id));
  const created = collections.value.find(item => item.id === Number(collection.id));
  if (created) {
    selectCollection(created);
    startRename(created);
  }
}

async function startRename(collection: Collection) {
  selectCollection(collection);
  renamingId.value = collection.id;
  renameValue.value = collection.name;
  await nextTick();
  const input = Array.isArray(renameInputRef.value)
    ? renameInputRef.value[0]
    : renameInputRef.value;
  input?.focus({ preventScroll: true });
  input?.select();
}

async function commitRename(collection: Collection) {
  if (renamingId.value !== collection.id) return;
  const nextName = renameValue.value.trim();
  if (nextName && nextName !== collection.name) {
    await renameCollection(collection.id, nextName);
    await loadCollections(collection.id);
    await tauriEmit('refresh-content');
  }
  cancelRename();
}

function cancelRename() {
  renamingId.value = null;
  renameValue.value = '';
}

function deleteCollection(collection: Collection) {
  deleteTarget.value = collection;
}

async function confirmDelete() {
  const target = deleteTarget.value;
  if (!target) return;
  const wasSelected = Number(libConfig.collection.selectedId || 0) === target.id;
  const targetIndex = collections.value.findIndex(item => item.id === target.id);
  const replacementId = wasSelected && targetIndex >= 0
    ? collections.value[targetIndex + 1]?.id || collections.value[targetIndex - 1]?.id
    : undefined;
  deleteTarget.value = null;
  if (Number(libConfig.collection.quickCollectionId || 0) === target.id) {
    libConfig.collection.quickCollectionId = null;
  }
  await deleteCollectionApi(target.id);
  await loadCollections(replacementId);
  await tauriEmit('refresh-content');
}

async function confirmClear() {
  const target = clearTarget.value;
  if (!target) return;
  clearTarget.value = null;
  await clearCollection(target.id);
  await loadCollections(Number(libConfig.collection.selectedId || 0));
  await tauriEmit('refresh-content');
}

function openCollectionMenu(collection: Collection, event: MouseEvent) {
  collectionMenus.value[collection.id]?.open(event.clientX, event.clientY);
}

function toggleQuickCollection(collection: Collection) {
  const isCurrent = Number(libConfig.collection.quickCollectionId || 0) === collection.id;
  libConfig.collection.quickCollectionId = isCurrent ? null : collection.id;
}

function collectionMenuItems(collection: Collection) {
  const isQuick = Number(libConfig.collection.quickCollectionId || 0) === collection.id;
  return [
    {
      label: t(isQuick ? 'collection.unset_quick' : 'collection.set_quick'),
      icon: IconCollection,
      action: () => toggleQuickCollection(collection),
    },
    { label: "-", action: null },
    {
      label: t('collection.rename'),
      icon: IconRename,
      action: () => startRename(collection),
    },
    { label: "-", action: null },
    {
      label: t('menu.album.reorder'),
      icon: IconOrder,
      disabled: !canReorderCollections.value,
      action: () => { reorderingCollectionId.value = collection.id; },
    },
    { label: "-", action: null },
    {
      label: t('collection.delete'),
      icon: IconRemove,
      action: () => deleteCollection(collection),
    },
    {
      label: t('collection.clear'),
      action: () => { clearTarget.value = collection; },
    },
  ];
}

function handleReorderOutsidePointerDown(event: PointerEvent) {
  if (event.button !== 0 || reorderingCollectionId.value === null || isReorderingDrag.value) return;
  if (event.target instanceof Element && event.target.closest('[data-collection-reorder-area]')) return;
  reorderingCollectionId.value = null;
}

function onReorderStart() {
  isReorderingDrag.value = true;
  uiStore.removeInputHandler('CollectionTrayDrag');
  uiStore.pushInputHandler('CollectionTrayDrag');
}

async function onReorderEnd({ oldIndex, newIndex }: DraggableEvent) {
  isReorderingDrag.value = false;
  setTimeout(() => uiStore.removeInputHandler('CollectionTrayDrag'), 0);
  if (oldIndex === newIndex) return;
  try {
    await reorderCollections(collections.value.map((collection, sortOrder) => ({ id: collection.id, sortOrder })));
  } catch (error) {
    console.error('Failed to reorder collections:', error);
    await loadCollections();
  }
}
</script>
