<template>
  <ModalDialog class="collection-dialog w-125" :title="dialogHeader.title" :subtitle="dialogHeader.subtitle" :position-key="positionKey" @cancel="close">
    <template #title-actions>
      <button
        type="button"
        class="t-button-default btn-outline gap-1.5"
        :disabled="creatingCollection || applying || isAddingCollection || collections.length >= config.main.maxCollectionCount"
        @click="startNewCollection"
      >
        <IconAdd class="w-4 h-4" aria-hidden="true" />
        {{ $t('collection.add') }}
      </button>
    </template>
    <section class="flex min-h-0 flex-col gap-3">
      <SearchInput ref="searchInput" v-model="query" :placeholder="$t('collection.search')">
        <template #actions>
          <button type="button" class="shrink-0 cursor-pointer"
            :class="showSelectedOnly ? 'text-primary' : 'text-base-content/70 hover:text-base-content'"
            :title="$t('tag.show_selected_only')" :aria-label="$t('tag.show_selected_only')"
            :aria-pressed="showSelectedOnly"
            @pointerdown.prevent="toggleSelectedFilter" @click="toggleSelectedFilter">
            <IconFilter class="size-4" />
          </button>
        </template>
      </SearchInput>
      <div class="relative min-h-0 shrink overflow-y-auto rounded-box p-2 bg-base-100/30 border border-base-content/10"
        :style="{ height: `min(50vh, 338px, max(192px, ${(visibleCollections.length + (isAddingCollection ? 1 : 0)) * 40 + 18}px))` }">
        <div v-if="isAddingCollection" class="px-7 py-1 flex items-center gap-1 text-primary">
          <IconCollection class="w-4 h-4 shrink-0" />
          <input
            ref="newCollectionNameInput"
            v-model="newCollectionName"
            type="text"
            maxlength="64"
            class="input input-sm px-2 min-w-0 flex-1 text-sm"
            :aria-label="$t('collection.add')"
            :readonly="creatingCollection"
            @click.stop
            @keydown.stop
            @keydown.enter.prevent="!$event.isComposing && addNewCollection()"
            @keydown.escape.prevent="cancelNewCollection"
            @blur="onNewCollectionBlur"
            @input="newCollectionNameEdited = true"
          />
        </div>
        <div
          v-for="collection in visibleCollections"
          :key="collection.id"
          :ref="element => setCollectionRowRef(Number(collection.id), element)"
          class="group flex h-10 w-full items-center gap-1 rounded-box p-2 text-left dialog-choice-row text-base"
          :class="activeCollectionId === Number(collection.id) ? 'sidebar-item-selected' : 'sidebar-item-hover'"
          :aria-selected="activeCollectionId === Number(collection.id)"
          tabindex="0"
          @click="activeCollectionId = Number(collection.id)"
          @keydown.enter.self.prevent="activeCollectionId = Number(collection.id)"
          @keydown.space.self.prevent="activeCollectionId = Number(collection.id)"
        >
          <label class="dialog-choice-label flex-1"
            :class="{ 'dialog-choice-checked': isSelected(collection.id) || isIntermediate(collection.id) }"
            @click.stop @dblclick.stop>
            <input
              type="checkbox"
              class="checkbox checkbox-xs"
              :class="{ 'checkbox-primary': isSelected(collection.id) || isIntermediate(collection.id) }"
              :checked="isSelected(collection.id)"
              :indeterminate="isIntermediate(collection.id)"
              :disabled="!hasSelectedFiles"
              @change="toggle(collection.id)"
            />
            <IconCollection class="w-4 h-4 shrink-0" />
            <span class="truncate">{{ collection.name }}</span>
          </label>
          <span
            v-if="Number(libConfig.collection.quickCollectionId || 0) === Number(collection.id)"
            class="px-1 py-0.5 rounded text-[10px] leading-none font-medium bg-primary/15 text-primary shrink-0"
            :title="$t('collection.quick_collection')"
          >Q</span>
          <span
            v-if="Number(collection.count || 0) > 0"
            class="sidebar-item-count shrink-0"
          >
            {{ Number(collection.count || 0).toLocaleString() }}
          </span>
        </div>
        <div v-if="visibleCollections.length === 0 && !isAddingCollection" class="absolute inset-0 flex items-center justify-center text-sm text-base-content/50 pointer-events-none">
          {{ $t('collection.not_found') }}
        </div>
      </div>
    </section>
    <div class="mt-4 flex shrink-0 justify-end gap-4">
      <button class="t-button-default" @click="close">{{ $t('msgbox.cancel') }}</button>
      <button class="t-button-primary" :disabled="changes.size === 0 || applying || creatingCollection || isAddingCollection" @click="apply">{{ $t('msgbox.ok') }}</button>
    </div>
  </ModalDialog>
</template>

<script setup lang="ts">
import SearchInput from '@/components/SearchInput.vue';
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { emit as tauriEmit } from '@tauri-apps/api/event';
import { useI18n } from 'vue-i18n';
import { useToast } from '@/common/toast';
import { addFilesToCollection, createCollection, getCollectionSelectionCounts, listCollections, removeFilesFromCollection } from '@/common/api';
import { IconAdd, IconCollection, IconFilter } from '@/common/icons';
import { config, libConfig } from '@/common/config';
import ModalDialog from '@/components/ModalDialog.vue';
import { formatSelectionDialogHeader } from '@/common/utils';
import { useUIStore } from '@/stores/uiStore';

const props = defineProps<{ fileIds: number[]; positionKey?: string; fileName?: string }>();
const emit = defineEmits(['applied', 'cancel', 'deleted']);
const collections = ref<any[]>([]);
const query = ref('');
const showSelectedOnly = ref(false);
const activeCollectionId = ref<number | null>(null);
const selectionCounts = ref(new Map<number, number>());
const changes = ref(new Map<number, 'add' | 'remove'>());
const applying = ref(false);
const creatingCollection = ref(false);
const isAddingCollection = ref(false);
const searchInput = ref<InstanceType<typeof SearchInput> | null>(null);
const newCollectionNameInput = ref<HTMLInputElement | null>(null);
const newCollectionName = ref('');
const newCollectionNameEdited = ref(false);
const collectionRowRefs = new Map<number, Element>();
const uiStore = useUIStore();
const toast = useToast();
const { t } = useI18n();

function showNameSaveError(error: unknown) {
  const message = error instanceof Error ? error.message : String(error);
  toast.error(t(message.includes('already exists') ? 'collection.name_exists' : 'collection.name_save_failed'));
}

const matchingCollections = computed(() => {
  const normalized = query.value.trim().toLocaleLowerCase();
  return normalized ? collections.value.filter(c => String(c.name).toLocaleLowerCase().includes(normalized)) : collections.value;
});
const visibleCollections = computed(() => showSelectedOnly.value
  ? matchingCollections.value.filter(collection => isSelected(collection.id) || isIntermediate(collection.id))
  : matchingCollections.value);
watch(visibleCollections, rows => {
  if (!rows.some(row => Number(row.id) === activeCollectionId.value)) activeCollectionId.value = null;
});
const dialogHeader = computed(() =>
  formatSelectionDialogHeader(t('collection.edit_collections'), t, props.fileIds.length, props.fileName),
);
const hasSelectedFiles = computed(() => props.fileIds.some(id => Number(id) > 0));

onMounted(async () => {
  window.addEventListener('keydown', handleKeyDown);
  uiStore.pushInputHandler('AddToCollectionDialog');
  await loadCollections();
  await loadSelectionCounts();
  await nextTick();
  if (activeCollectionId.value === null && visibleCollections.value.length) {
    activeCollectionId.value = Number(visibleCollections.value[0].id);
  }
  searchInput.value?.focus();
});

onBeforeUnmount(() => {
  window.removeEventListener('keydown', handleKeyDown);
  uiStore.removeInputHandler('AddToCollectionDialog');
});

function close() {
  if (!applying.value) emit('cancel');
}

function toggleSelectedFilter(event: MouseEvent) {
  // Apply pointer presses before focus/layout changes; clicks handle keyboard activation only.
  if (event.button !== 0 || (event.type === 'click' && event.detail !== 0)) return;
  showSelectedOnly.value = !showSelectedOnly.value;
}

function handleKeyDown(event: KeyboardEvent) {
  if (event.isComposing || event.defaultPrevented || !uiStore.isInputActive('AddToCollectionDialog')) return;
  if (event.key === 'Escape') {
    event.preventDefault();
    if (query.value) searchInput.value?.clear();
    else close();
    return;
  }
  if (
    event.key === 'Enter'
    && !isAddingCollection.value
    && !creatingCollection.value
    && !applying.value
    && changes.value.size > 0
    && !(event.target as HTMLElement | null)?.closest('input, textarea, select, button, a[href]')
  ) {
    event.preventDefault();
    void apply();
  }
}

async function toggle(id: number) {
  if (!hasSelectedFiles.value) return;
  const normalized = Number(id);
  activeCollectionId.value = normalized;
  const next = new Map(changes.value);
  const current = next.get(normalized);
  const initialCount = selectionCounts.value.get(normalized) || 0;
  if (current === 'add') {
    initialCount === 0 ? next.delete(normalized) : next.set(normalized, 'remove');
  } else if (current === 'remove') {
    next.delete(normalized);
  }
  else next.set(normalized, isSelected(normalized) ? 'remove' : 'add');
  changes.value = next;
  await nextTick();
  collectionRowRefs.get(normalized)?.scrollIntoView({ block: 'nearest' });
}

function isSelected(id: number) {
  if (!hasSelectedFiles.value) return false;
  const change = changes.value.get(Number(id));
  return change === 'add' || (change === undefined && selectionCounts.value.get(Number(id)) === props.fileIds.length);
}

function isIntermediate(id: number) {
  if (!hasSelectedFiles.value) return false;
  if (changes.value.has(Number(id))) return false;
  const count = selectionCounts.value.get(Number(id)) || 0;
  return count > 0 && count < props.fileIds.length;
}

function setCollectionRowRef(id: number, element: Element | null) {
  if (element) collectionRowRefs.set(id, element);
  else collectionRowRefs.delete(id);
}

async function loadCollections() {
  const result = await listCollections();
  const sidebarCounts = libConfig.collection.counts || {};
  collections.value = (result || []).map((collection: any) => ({
    ...collection,
    count: Number(sidebarCounts[String(collection.id)] || 0),
  }));
}

async function loadSelectionCounts() {
  if (!props.fileIds.length) return;
  const counts = await getCollectionSelectionCounts(props.fileIds);
  if (counts === null) return;
  selectionCounts.value = new Map(counts.map((entry: any) => [Number(entry.collection_id), Number(entry.count)]));
}

async function startNewCollection() {
  if (creatingCollection.value || applying.value || collections.value.length >= config.main.maxCollectionCount) return;
  if (isAddingCollection.value) {
    newCollectionNameInput.value?.focus();
    return;
  }
  query.value = '';
  showSelectedOnly.value = false;
  const names = new Set(collections.value.map(collection => String(collection.name).toLocaleLowerCase()));
  const baseName = t('collection.add');
  let name = baseName;
  let index = 0;
  while (names.has(name.toLocaleLowerCase())) name = `${baseName} ${++index}`;
  newCollectionName.value = name;
  newCollectionNameEdited.value = false;
  isAddingCollection.value = true;
  await nextTick();
  newCollectionNameInput.value?.focus();
  newCollectionNameInput.value?.select();
}

function cancelNewCollection() {
  if (creatingCollection.value) return;
  isAddingCollection.value = false;
  newCollectionName.value = '';
  newCollectionNameEdited.value = false;
}

function onNewCollectionBlur() {
  if (!newCollectionNameEdited.value) cancelNewCollection();
  else addNewCollection();
}

async function addNewCollection() {
  const name = newCollectionName.value.trim();
  if (!isAddingCollection.value || creatingCollection.value || applying.value || collections.value.length >= config.main.maxCollectionCount) return;
  if (!name) {
    cancelNewCollection();
    return;
  }
  creatingCollection.value = true;
  try {
    const collection = await createCollection(name);
    if (!collection?.id) {
      toast.error(t('collection.name_save_failed'));
      return;
    }
    await loadCollections();
    if (hasSelectedFiles.value) {
      const next = new Map(changes.value);
      next.set(Number(collection.id), 'add');
      changes.value = next;
    }
    isAddingCollection.value = false;
    newCollectionName.value = '';
    query.value = '';
    await nextTick();
    collectionRowRefs.get(Number(collection.id))?.scrollIntoView({ block: 'nearest' });
    await tauriEmit('collections-changed');
  } catch (error) {
    showNameSaveError(error);
  } finally {
    creatingCollection.value = false;
  }
}

async function apply() {
  const fileIds = [...new Set(props.fileIds.map(Number).filter(id => id > 0))];
  if (!fileIds.length || !changes.value.size || applying.value || creatingCollection.value || isAddingCollection.value) return;
  applying.value = true;
  try {
    const pendingChanges = [...changes.value];
    const settled: PromiseSettledResult<any>[] = [];
    for (const [collectionId, action] of pendingChanges) {
      try {
        settled.push({
          status: 'fulfilled',
          value: action === 'add'
            ? await addFilesToCollection(collectionId, fileIds)
            : await removeFilesFromCollection(collectionId, fileIds),
        });
      } catch (reason) {
        settled.push({ status: 'rejected', reason });
      }
    }
    const successfulChanges = pendingChanges.filter((_, index) => settled[index].status === 'fulfilled');
    const results = settled.flatMap((result, index) =>
      result.status === 'fulfilled' && pendingChanges[index][1] === 'add' ? [result.value] : []
    );
    const changedCollectionIds = successfulChanges.map(([collectionId]) => collectionId);
    const removedCollectionIds = successfulChanges
      .filter(([, action]) => action === 'remove')
      .map(([collectionId]) => collectionId);
    await tauriEmit('collections-changed');
    emit('applied', { fileIds, results, changedCollectionIds, removedCollectionIds, failed: settled.length - successfulChanges.length });
  } finally {
    applying.value = false;
  }
}
</script>

<style scoped>
/* Only the collection list scrolls; keep the dialog body and actions fixed. */
:deep(.collection-dialog > div:last-child) {
  overflow: hidden;
}
</style>
