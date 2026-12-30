<template>
  <div class="sidebar-panel" @pointerdown.capture="activateTagPanel" @focusin="activateTagPanel">
    <PanelHeader :title="$t('tag.title')" :count="tags.length">
      <template #actions>
        <TButton
          :icon="IconTagAdd"
          buttonSize="small"
          :tooltip="$t('msgbox.new_tag.title')"
          @click="clickAddTag()"
        />
        <TButton
          :icon="IconMultiSelect"
          buttonSize="small"
          :selected="libConfig.tag.multi"
          :disabled="!tags.length && !libConfig.tag.multi"
          :tooltip="$t(libConfig.tag.multi ? 'tag.exit_multi_filter' : 'tag.multi_filter')"
          @click="toggleMultiFilter()"
        />
        <SortMenuButton v-model="config.settings.tagSort" kind="category" />
      </template>
    </PanelHeader>
    <div ref="dragBounds" class="relative flex flex-col grow min-h-0 overflow-hidden">
      <div v-if="tags.length > 0" class="relative mx-1 mb-2 px-1 shrink-0">
        <SearchInput
          ref="searchInputRef"
          v-model="search"
          :placeholder="$t('menu.tag.search')"
          :maxlength="255"
          :class="{ invisible: dragged !== null && dragPreview?.tag.parent_id !== null }"
        />
        <div
          v-if="dragged !== null && dragPreview?.tag.parent_id !== null"
          data-tag-drop-root
          class="absolute inset-y-0 inset-x-1 flex items-center px-2 rounded-box border border-dashed border-primary/40 bg-base-200 text-sm text-primary transition-colors select-none"
          :class="{ 'bg-primary/15 border-primary ring-1 ring-inset ring-primary': dropTarget === null }"
        >
          {{ $t("tag.root") }}
        </div>
      </div>
      <div
        v-if="libConfig.tag.multi"
      class="mx-2 mb-2 px-2 h-8 flex items-center gap-1.5 rounded-box bg-base-100/30 border border-base-content/5 shrink-0 select-none"
    >
      <input
        type="checkbox"
        class="checkbox checkbox-xs shrink-0"
        :class="{ 'checkbox-primary': allVisibleSelected || someVisibleSelected }"
        :checked="allVisibleSelected"
        :indeterminate.prop="someVisibleSelected"
        :disabled="!rows.length"
        :title="$t(allVisibleSelected ? 'menu.select.none' : 'menu.select.all')"
        :aria-label="$t(allVisibleSelected ? 'menu.select.none' : 'menu.select.all')"
        @change="toggleSelectAllVisible"
      />
      <span
        class="min-w-0 flex-1 truncate text-xs tabular-nums text-base-content/70"
        :title="filterCountLabel"
      >
        {{ excludedTagIds.length ? `+${selectedTagIds.length} −${excludedTagIds.length}` : filterCountLabel }}
      </span>
      <div class="inline-flex shrink-0 items-center rounded-box bg-base-200/70 p-0.5 border border-base-content/5">
        <button
          v-for="any in [false, true]"
          :key="String(any)"
          type="button"
          class="h-5 px-1.5 rounded-box text-xs leading-none cursor-pointer transition-colors"
          :class="libConfig.tag.matchAny === any ? 'bg-primary/15 text-primary font-medium' : 'text-base-content/50 hover:text-base-content'"
          :aria-pressed="libConfig.tag.matchAny === any"
          :title="$t(any ? 'tag.match_any_hint' : 'tag.match_all_hint')"
          @click="libConfig.tag.matchAny = any"
        >{{ any ? 'OR' : 'AND' }}</button>
      </div>
      <TButton
        :icon="IconRemove"
        buttonSize="small"
        :buttonClasses="selectedTagIds.length ? 'hover:text-error' : ''"
        :disabled="!selectedTagIds.length || saving"
        :tooltip="$t('tag.delete_selected')"
        @click="prepareBatchDelete()"
      />
      <TButton
        :icon="IconClose"
        buttonSize="small"
        :tooltip="$t('tag.exit_multi_filter')"
        @click="toggleMultiFilter()"
      />
    </div>

    <div ref="tagList" class="grow min-h-0 flex flex-col overflow-y-auto overflow-x-hidden">
      <ul v-if="rows.length" role="tree" :aria-multiselectable="!!libConfig.tag.multi">
        <li
          v-for="tag in rows"
          :key="tag.id"
          role="treeitem"
          :aria-level="tag.depth + 1"
          :aria-expanded="tag.hasChildren ? expanded(tag.id) : undefined"
          :aria-selected="isTagSelected(tag.id)"
          :aria-checked="libConfig.tag.multi ? (isTagExcluded(tag.id) ? 'mixed' : isTagSelected(tag.id)) : undefined"
        >
          <div
            :id="`tag-${tag.id}`"
            class="sidebar-item group select-none focus:outline-none"
            :class="[
              tagRowClass(tag.id),
              {
                'opacity-30 bg-base-content/5 ring-1 ring-inset ring-base-content/20':
                  dragged === tag.id,
                'opacity-50':
                  dragged !== null && dragged !== tag.id && excludedDropIds.has(tag.id),
                'bg-primary/15! text-primary! ring-1 ring-inset ring-primary/60':
                  dropTarget === tag.id,
              },
            ]"
            :style="{ paddingLeft: `${4 + tag.depth * 16}px` }"
            :data-tag-drop-id="tag.id"
            tabindex="0"
            @keydown.enter.stop.prevent="selectTag(tag)"
            @keydown.space.stop.prevent="selectTag(tag)"
            @pointerdown="startDrag($event, tag)"
            @dragstart.prevent
            @click="selectTag(tag, $event)"
            @dblclick.stop="!libConfig.tag.multi && edit(tag)"
          >
            <button
              v-if="tag.hasChildren"
              class="cursor-pointer size-6 shrink-0 flex items-center justify-center"
              :aria-label="tag.name"
              @click.stop="toggle(tag.id)"
            >
              <IconRight
                class="size-6 p-1 transition-transform"
                :class="{ 'rotate-90': expanded(tag.id) }"
              />
            </button>
            <span v-else class="size-6 shrink-0" aria-hidden="true" />
            <!-- The row handles the click: a native toggle cannot cycle through three states. -->
            <span v-if="libConfig.tag.multi" class="mr-1 flex shrink-0" :title="nextTagStateHint(tag.id)">
              <input type="checkbox" class="checkbox checkbox-xs pointer-events-none"
                :class="{ 'checkbox-primary': isTagSelected(tag.id), 'checkbox-error': isTagExcluded(tag.id) }"
                :checked="isTagSelected(tag.id)" :indeterminate.prop="isTagExcluded(tag.id)"
                tabindex="-1" aria-hidden="true" />
            </span>
            <IconTag class="w-5 h-5 pr-1 shrink-0" />
            <TagNameInput
              v-if="editor && tag.id === (editor.id ?? -1)"
              :key="tag.id"
              :initial-name="editor.name"
              :saving="saving"
              :error="error"
              @save="saveEditor"
              @cancel="cancelEditor"
              @clear-error="error = ''"
            />
            <span v-else class="sidebar-item-label" :class="{ 'line-through': isTagExcluded(tag.id) }">{{
              search ? tag.path : tag.name
            }}</span>
            <span v-if="Number(tag.count) > 0" class="sidebar-item-count">{{
              Number(tag.count).toLocaleString()
            }}</span>
            <div
              v-if="!editor && !libConfig.tag.multi"
              class="ml-auto"
              :class="libConfig.tag.id === tag.id ? '' : 'hidden group-hover:block'"
              @click.stop
            >
              <ContextMenu
                :iconMenu="IconMore"
                :menuItems="() => tagMenu(tag)"
                :smallIcon="true"
              />
            </div>
          </div>
        </li>
      </ul>
      <div v-if="!loading && !rows.length" class="sidebar-empty text-sm">
        <span>{{ $t(failed ? "tag.load_failed" : "tag.not_found") }}</span>
        <button
          v-if="!failed && tags.length === 0"
          type="button"
          class="t-button-primary flex items-center gap-1.5"
          @click="clickAddTag()"
        >
          <IconTagAdd class="w-4 h-4" />
          {{ $t('msgbox.new_tag.title') }}
        </button>
      </div>
      </div>
      <div
        v-if="dragPreview"
        class="absolute z-20 pointer-events-none select-none flex items-center rounded-box bg-base-100/95 border border-base-content/15 shadow-lg text-base-content px-1"
        :style="{
          left: `${dragPreview.left}px`,
          top: `${dragPreview.top}px`,
          width: `${dragPreview.width}px`,
          height: `${dragPreview.height}px`,
          paddingLeft: `${4 + Number(dragPreview.tag.depth || 0) * 16}px`,
        }"
      >
        <IconRight
          v-if="dragPreview.tag.hasChildren"
          class="size-6 p-1 shrink-0 transition-transform"
          :class="{ 'rotate-90': expanded(dragPreview.tag.id) }"
        />
        <span v-else class="size-6 shrink-0" aria-hidden="true" />
        <IconTag class="w-5 h-5 pr-1 shrink-0 text-primary" />
        <span class="sidebar-item-label">{{
          search ? dragPreview.tag.path : dragPreview.tag.name
        }}</span>
        <span v-if="Number(dragPreview.tag.count) > 0" class="sidebar-item-count">{{
          Number(dragPreview.tag.count).toLocaleString()
        }}</span>
      </div>
    </div>
  </div>
  <MessageBox
    v-if="deleteTarget"
    :title="deleteTarget.mode === 'single'
      ? $t('msgbox.delete_tag.title', { tag: deleteTarget.name })
      : $t('tag.delete_selected_title', { count: deleteTarget.rootCount })"
    :warningOk="true"
    :focusCancel="true"
    :isLoading="saving"
    :OkText="$t('msgbox.delete_tag.ok')"
    :cancelText="$t('msgbox.cancel')"
    @ok="confirmDelete"
    @cancel="deleteTarget = null"
  >
    <p class="text-sm whitespace-pre-line wrap-break-word">
      {{
        deleteTarget.mode === 'batch'
          ? (deleteTarget.totalCount > deleteTarget.rootCount
            ? $t('tag.delete_selected_with_subtags', { total: deleteTarget.totalCount })
            : $t('tag.delete_selected_message'))
          : $t('tag.delete_tree')
      }}
    </p>
    <div
      v-if="deleteTarget.mode === 'batch' && deleteTarget.names.length"
      class="flex flex-wrap gap-1.5 rounded-box border border-base-content/10 bg-base-300/30 p-2.5 max-h-36 overflow-y-auto"
    >
      <span
        v-for="(name, index) in deleteTarget.names.slice(0, 12)"
        :key="index"
        class="badge badge-sm badge-outline max-w-full border-base-content/5 bg-base-content/5 font-medium text-base-content/70"
      >
        <span class="truncate">{{ name }}</span>
      </span>
      <span
        v-if="deleteTarget.names.length > 12"
        class="badge badge-sm border-0 bg-base-300 text-base-content/70 tabular-nums"
      >
        +{{ (deleteTarget.names.length - 12).toLocaleString() }}
      </span>
    </div>
  </MessageBox>
</template>

<script setup lang="ts">
import SearchInput from '@/components/SearchInput.vue';
import PanelHeader from '@/components/PanelHeader.vue';
import {
  ref,
  computed,
  watch,
  nextTick,
  onMounted,
  onBeforeUnmount,
} from "vue";
import { emit as emitEvent, listen } from "@tauri-apps/api/event";
import { useI18n } from "vue-i18n";
import { useToast } from "@/common/toast";
import { useUIStore } from "@/stores/uiStore";
import { selectFilterTag, exitTagFilter, enterTagFilter, sameTagFilter, includeTags } from '@/common/tagFilter';
import { useLibraryChangeRefresh } from "@/composables/useLibraryChangeRefresh";
import { config, libConfig } from "@/common/config";
import { SIDEBAR } from "@/common/constants";
import {
  getAllTags,
  getTagCounts,
  createTag,
  renameTag,
  deleteTags,
  moveTag,
  getTagSubtreeInfo,
} from "@/common/api";
import {
  tagRows,
  ancestorIds,
  subtreeIds,
  selectedTagRoots,
  selectedTagSubtreeCount,
  isValidTagName,
  type LibraryTag,
} from "@/common/tagTree";
import {
  IconClose,
  IconMultiSelect,
  IconMore,
  IconTag,
  IconTagAdd,
  IconRight,
  IconRename,
  IconRemove,
} from "@/common/icons";
import ContextMenu from "./ContextMenu.vue";
import TButton from "./TButton.vue";
import MessageBox from "./MessageBox.vue";
import TagNameInput from "./TagNameInput.vue";
import SortMenuButton from "./SortMenuButton.vue";

defineProps<{ titlebar: string }>();
defineEmits(["editDataChanged"]);
const { t } = useI18n();
const toast = useToast();
const uiStore = useUIStore();
const tagsChangeSource = crypto.randomUUID();
const tags = ref<LibraryTag[]>([]);
const search = ref("");
const searchInputRef = ref<InstanceType<typeof SearchInput> | null>(null);
const loading = ref(true);
const failed = ref(false);
const saving = ref(false);
const error = ref("");
const editor = ref<{
  id: number | null;
  name: string;
  parent: number | null;
} | null>(null);
type DeleteTarget =
  | { mode: "single"; ids: [number]; name: string; tagCount: number }
  | { mode: "batch"; ids: number[]; names: string[]; rootCount: number; totalCount: number };
const deleteTarget = ref<DeleteTarget | null>(null);
type DraggedTagSnapshot = LibraryTag & { depth?: number; hasChildren?: boolean; count?: number };
type DragPreviewState = {
  tag: DraggedTagSnapshot;
  left: number;
  top: number;
  width: number;
  height: number;
};
const dragged = ref<number | null>(null);
const dragPreview = ref<DragPreviewState | null>(null);
const dragBounds = ref<HTMLElement | null>(null);
const tagList = ref<HTMLElement | null>(null);
const dropTarget = ref<number | null | undefined>(undefined);
const rows = computed(() =>
  tagRows(
    editor.value?.id === null
      ? [
          ...tags.value,
          {
            id: -1,
            name: editor.value.name,
            parent_id: editor.value.parent,
            path: editor.value.name,
          },
        ]
      : tags.value,
    search.value,
    libConfig.tag.collapsedTagIds || [],
    config.settings.tagSort,
    -1,
  ),
);
const expanded = (id: number) =>
  !!search.value || !(libConfig.tag.collapsedTagIds || []).includes(id);
function toggle(id: number) {
  if (search.value) return;
  const closed = libConfig.tag.collapsedTagIds || [];
  libConfig.tag.collapsedTagIds = closed.includes(id)
    ? closed.filter((value: number) => value !== id)
    : [...closed, id];
}
function activateTagPanel() {
  uiStore.setActivePane('left-sidebar');
  libConfig.activePane = 'main';
}
const selectedTagIds = computed<number[]>(() => libConfig.tag.selectedIds || []);
const excludedTagIds = computed<number[]>(() => libConfig.tag.excludedIds || []);
const filterCountLabel = computed(() => {
  const selected = t('tag.selected_count', { count: selectedTagIds.value.length.toLocaleString() });
  if (!excludedTagIds.value.length) return selected;
  return `${selected} · ${t('tag.excluded_count', { count: excludedTagIds.value.length.toLocaleString() })}`;
});
const visibleRowIds = computed<number[]>(() => rows.value.map(row => row.id));
const selectedVisibleCount = computed(() => {
  if (!selectedTagIds.value.length || !visibleRowIds.value.length) return 0;
  const selected = new Set(selectedTagIds.value);
  return visibleRowIds.value.filter(id => selected.has(id)).length;
});
const allVisibleSelected = computed(
  () => visibleRowIds.value.length > 0 && selectedVisibleCount.value === visibleRowIds.value.length,
);
const someVisibleSelected = computed(
  () => selectedVisibleCount.value > 0 && !allVisibleSelected.value,
);
let lastSelectedTagId: number | null = null;
function toggleSelectAllVisible() {
  if (!libConfig.tag.multi) return;
  const visible = new Set(visibleRowIds.value);
  if (allVisibleSelected.value) {
    libConfig.tag.selectedIds = selectedTagIds.value.filter(id => !visible.has(id));
  } else {
    includeTags(libConfig.tag, visibleRowIds.value);
  }
}
function toggleMultiFilter() {
  if (libConfig.tag.multi) {
    void exitMultiFilter();
  } else {
    enterTagFilter(libConfig.tag);
    lastSelectedTagId = libConfig.tag.id ?? null;
  }
}
function isTagExcluded(id: number) {
  return libConfig.tag.multi && excludedTagIds.value.includes(id);
}
function nextTagStateHint(id: number) {
  if (isTagSelected(id)) return t('tag.exclude');
  return isTagExcluded(id) ? t('tag.stop_excluding') : undefined;
}
function isTagSelected(id: number) {
  return libConfig.tag.multi ? selectedTagIds.value.includes(id) : libConfig.tag.id === id;
}
function tagRowClass(id: number) {
  if (!libConfig.tag.multi) {
    return libConfig.tag.id === id ? 'sidebar-item-selected' : 'sidebar-item-hover';
  }
  const isCurrent = libConfig.tag.id === id;
  const isChecked = selectedTagIds.value.includes(id);
  return [
    isCurrent ? 'bg-base-100 hover:bg-base-100' : 'hover:bg-base-100/30',
    isTagExcluded(id) ? 'text-error' : isChecked ? 'text-primary' : (isCurrent ? '' : 'hover:text-base-content'),
  ];
}
async function exitMultiFilter() {
  lastSelectedTagId = null;
  exitTagFilter(libConfig.tag);
  const id = libConfig.tag.id;
  if (id == null) return;
  search.value = '';
  reveal(id);
  libConfig.tag.activateTick++;
  await nextTick();
  if (libConfig.tag.multi || libConfig.tag.id !== id) return;
  const row = document.getElementById(`tag-${id}`);
  row?.scrollIntoView({ block: 'nearest' });
}
async function handleFilterEscape(event: KeyboardEvent) {
  if (event.key !== 'Escape' || event.isComposing) return;
  const canHandle = () => !disposed && !event.defaultPrevented && libConfig.tag.multi && !editor.value
    && uiStore.activePane === 'left-sidebar' && config.main.sidebarIndex === SIDEBAR.TAG && libConfig.activePane === 'main'
    && !uiStore.inputStack.length && !document.fullscreenElement && !document.querySelector('[role="dialog"]');
  if (!canHandle()) return;
  // A new task lets preview/fullscreen handlers consume Escape before we recheck.
  await new Promise<void>(resolve => setTimeout(resolve, 0));
  if (!canHandle()) return;
  if (search.value && searchInputRef.value?.input === document.activeElement) search.value = '';
  else exitMultiFilter();
}
function selectTag(tag: LibraryTag, event?: MouseEvent) {
  if (suppressDragClick) return;
  if (event?.shiftKey && (libConfig.tag.multi || lastSelectedTagId != null)) {
    if (!libConfig.tag.multi) enterTagFilter(libConfig.tag);
    const anchorId = lastSelectedTagId ?? libConfig.tag.id;
    const start = anchorId != null ? visibleRowIds.value.indexOf(anchorId) : -1;
    const end = visibleRowIds.value.indexOf(tag.id);
    if (start >= 0 && end >= 0) {
      const range = visibleRowIds.value.slice(Math.min(start, end), Math.max(start, end) + 1);
      includeTags(libConfig.tag, range);
      libConfig.tag.id = tag.id;
      lastSelectedTagId = tag.id;
      return;
    }
  }
  selectFilterTag(libConfig.tag, tag.id, !!(event?.metaKey || event?.ctrlKey));
  lastSelectedTagId = tag.id;
}
function reveal(id: number) {
  const ancestors = new Set(ancestorIds(tags.value, id));
  libConfig.tag.collapsedTagIds = (libConfig.tag.collapsedTagIds || []).filter(
    (value: number) => !ancestors.has(value),
  );
}
function cancelEditor() {
  if (!saving.value) editor.value = null;
}
function clickAddTag(parent: number | null = null) {
  if (saving.value || editor.value) return;
  error.value = "";
  search.value = "";
  const base = t("msgbox.new_tag.title");
  let name = base;
  let index = 0;
  const names = new Set(
    tags.value
      .filter((tag) => tag.parent_id === parent)
      .map((tag) => tag.name.toLocaleLowerCase()),
  );
  while (names.has(name.toLocaleLowerCase())) name = `${base} ${++index}`;
  editor.value = { id: null, name, parent };
  if (parent !== null) {
    const open = new Set([parent, ...ancestorIds(tags.value, parent)]);
    libConfig.tag.collapsedTagIds = (
      libConfig.tag.collapsedTagIds || []
    ).filter((id: number) => !open.has(id));
  }
}
function edit(tag: LibraryTag) {
  if (saving.value || editor.value) return;
  error.value = "";
  search.value = "";
  editor.value = { id: tag.id, name: tag.name, parent: tag.parent_id };
  reveal(tag.id);
}
async function saveEditor(value: string) {
  const target = editor.value;
  if (!target || saving.value) return;
  const name = value.trim();
  if (!isValidTagName(name)) {
    error.value = t("tag.invalid_name");
    return;
  }
  if (
    target.id !== null &&
    tags.value.find((tag) => tag.id === target.id)?.name === name
  ) {
    editor.value = null;
    return;
  }
  if (
    tags.value.some(
      (tag) =>
        tag.id !== target.id &&
        tag.parent_id === target.parent &&
        tag.name.toLocaleLowerCase() === name.toLocaleLowerCase(),
    )
  ) {
    error.value = t("tag.name_exists");
    return;
  }
  saving.value = true;
  try {
    const result =
      target.id === null
        ? await createTag(name, target.parent)
        : await renameTag(target.id, name);
    if (!result) throw new Error("save failed");
    editor.value = null;
    search.value = "";
    await load();
    const id = target.id ?? result.id;
    reveal(id);
    libConfig.tag.id = id;
    await notifyChanged();
    await nextTick();
    document.getElementById(`tag-${id}`)?.scrollIntoView({ block: "nearest" });
  } catch {
    error.value = t("tag.name_save_failed");
  } finally {
    saving.value = false;
  }
}
function tagMenu(tag: LibraryTag): any[] {
  return [
    {
      label: t("menu.tag.add_subtag"),
      icon: IconTagAdd,
      action: () => clickAddTag(tag.id),
    },
    { label: t("menu.tag.rename"), icon: IconRename, action: () => edit(tag) },
    { label: "-", action: null },
    {
      label: t("tag.delete_tag"),
      icon: IconRemove,
      danger: true,
      action: () => prepareDelete(tag),
    },
  ];
}
let dragStart: {
  id: number;
  pointer: number;
  x: number;
  y: number;
  offsetX: number;
  offsetY: number;
  minLeft: number;
  width: number;
  height: number;
  tag: DraggedTagSnapshot;
  parent: number | null;
} | null = null;
const excludedDropIds = ref(new Set<number>());
let suppressDragClick = false;
function updateDragPreviewPosition(clientX: number, clientY: number) {
  if (!dragStart) return;
  const boundsEl = dragBounds.value ?? tagList.value;
  const bounds = boundsEl?.getBoundingClientRect();
  if (!bounds) return;
  const innerWidth = tagList.value?.clientWidth || bounds.width;
  const minLeft = Math.min(dragStart.minLeft, Math.max(0, innerWidth - dragStart.width));
  const maxLeft = Math.max(minLeft, innerWidth - dragStart.width - minLeft);
  const rawLeft = clientX - bounds.left - dragStart.offsetX;
  const rawTop = clientY - bounds.top - dragStart.offsetY;
  dragPreview.value = {
    tag: dragStart.tag,
    left: Math.min(Math.max(rawLeft, minLeft), maxLeft),
    top: Math.min(Math.max(rawTop, 0), Math.max(0, bounds.height - dragStart.height)),
    width: dragStart.width,
    height: dragStart.height,
  };
}
function startDrag(event: PointerEvent, tag: DraggedTagSnapshot) {
  if (libConfig.tag.multi || event.metaKey || event.ctrlKey) return;
  if (
    event.button !== 0 ||
    !event.isPrimary ||
    editor.value ||
    saving.value ||
    (event.target as Element).closest("button, input, [role=button]")
  )
    return;
  const rowEl = event.currentTarget as HTMLElement | null;
  if (!rowEl) return;
  const rect = rowEl.getBoundingClientRect();
  const bounds = (dragBounds.value ?? tagList.value)?.getBoundingClientRect();
  stopDrag();
  dragStart = {
    id: tag.id,
    pointer: event.pointerId,
    x: event.clientX,
    y: event.clientY,
    offsetX: event.clientX - rect.left,
    offsetY: event.clientY - rect.top,
    minLeft: bounds ? Math.max(0, rect.left - bounds.left) : 0,
    width: rect.width,
    height: rect.height,
    tag: { ...tag },
    parent: tag.parent_id,
  };
  window.addEventListener("pointermove", dragMove);
  window.addEventListener("pointerup", finishDrag);
  window.addEventListener("pointercancel", stopDrag);
  window.addEventListener("blur", stopDrag);
  window.addEventListener("keydown", cancelDrag);
}
function dragMove(event: PointerEvent) {
  if (!dragStart || event.pointerId !== dragStart.pointer) return;
  if (dragged.value === null) {
    if (
      Math.hypot(event.clientX - dragStart.x, event.clientY - dragStart.y) < 5
    )
      return;
    dragged.value = dragStart.id;
    excludedDropIds.value = subtreeIds(tags.value, dragStart.id);
    document.documentElement.classList.add("tag-dragging");
    suppressDragClick = true;
    uiStore.pushInputHandler("TagDrag");
  }
  event.preventDefault();
  updateDragPreviewPosition(event.clientX, event.clientY);
  const element = document.elementFromPoint(event.clientX, event.clientY);
  dropTarget.value = undefined;
  const inDragBounds = Boolean(element && (dragBounds.value?.contains(element) || tagList.value?.contains(element)));
  if (!inDragBounds) return;
  if (element!.closest("[data-tag-drop-root]")) {
    if (dragStart.parent !== null) dropTarget.value = null;
    return;
  }
  if (!tagList.value?.contains(element)) return;
  const target = element.closest<HTMLElement>("[data-tag-drop-id]");
  if (!target) return;
  const id = Number(target.dataset.tagDropId);
  if (!excludedDropIds.value.has(id) && id !== dragStart.parent)
    dropTarget.value = id;
}
function finishDrag(event: PointerEvent) {
  if (!dragStart || event.pointerId !== dragStart.pointer) return;
  if (dragged.value !== null) dragMove(event);
  const id = dragged.value;
  const parent = dropTarget.value;
  stopDrag();
  if (id !== null && parent !== undefined) void move(id, parent);
}
function cancelDrag(event: KeyboardEvent) {
  if (event.key === "Escape") stopDrag();
}
function stopDrag() {
  dragStart = null;
  dragged.value = null;
  dragPreview.value = null;
  excludedDropIds.value = new Set();
  dropTarget.value = undefined;
  document.documentElement.classList.remove("tag-dragging");
  uiStore.removeInputHandler("TagDrag");
  window.removeEventListener("pointermove", dragMove);
  window.removeEventListener("pointerup", finishDrag);
  window.removeEventListener("pointercancel", stopDrag);
  window.removeEventListener("blur", stopDrag);
  window.removeEventListener("keydown", cancelDrag);
  if (suppressDragClick)
    setTimeout(() => {
      suppressDragClick = false;
    }, 0);
}
async function move(id: number, parent: number | null) {
  if (saving.value) return;
  if (parent !== null && subtreeIds(tags.value, id).has(parent)) {
    toast.error(t("tag.invalid_move"));
    return;
  }
  saving.value = true;
  try {
    await moveTag(id, parent);
    await load();
    reveal(id);
    await notifyChanged();
  } catch {
    toast.error(t("tag.move_failed"));
  } finally {
    saving.value = false;
  }
}
async function prepareDelete(tag: LibraryTag) {
  if (saving.value) return;
  const library = libConfig._libraryId;
  try {
    const info = await getTagSubtreeInfo(tag.id);
    if (!disposed && library === libConfig._libraryId && info.tag_count > 0)
      deleteTarget.value = { mode: "single", ids: [tag.id], name: tag.name, tagCount: info.tag_count };
  } catch {
    toast.error(t("tag.load_failed"));
  }
}
function prepareBatchDelete() {
  if (saving.value) return;
  const roots = selectedTagRoots(tags.value, selectedTagIds.value);
  if (!roots.length) return;
  const totalCount = selectedTagSubtreeCount(tags.value, roots);
  const tagById = new Map(tags.value.map(item => [item.id, item]));
  if (roots.length === 1 && totalCount === 1) {
    const tag = tagById.get(roots[0]);
    if (tag) {
      deleteTarget.value = { mode: "single", ids: [tag.id], name: tag.name, tagCount: 1 };
      return;
    }
  }
  const names = roots.map(id => {
    const tag = tagById.get(id);
    return tag ? (tag.path ? tag.path.replaceAll("|", " / ") : tag.name) : String(id);
  });
  deleteTarget.value = { mode: "batch", ids: roots, names, rootCount: roots.length, totalCount };
}
async function confirmDelete() {
  if (!deleteTarget.value || saving.value) return;
  const ids = deleteTarget.value.ids;
  saving.value = true;
  try {
    if (!(await deleteTags(ids)))
      throw new Error("delete failed");
    deleteTarget.value = null;
    await load();
    await notifyChanged();
  } catch {
    toast.error(t("tag.delete_failed"));
  } finally {
    saving.value = false;
  }
}
async function notifyChanged() {
  await emitEvent("tags-changed", { source: tagsChangeSource });
  if (
    config.main.sidebarIndex === SIDEBAR.TAG &&
    libConfig.activePane === "main"
  )
    libConfig.tag.activateTick++;
}
let request = 0;
let disposed = false;
let unlisten: (() => void) | undefined;
async function load() {
  const current = ++request;
  const library = libConfig._libraryId;
  try {
    const [all, counts] = await Promise.all([getAllTags(0), getTagCounts()]);
    if (disposed || current !== request || library !== libConfig._libraryId)
      return;
    if (!all || !counts) throw new Error("load failed");
    tags.value = all.map((tag: LibraryTag) => ({
      ...tag,
      count: Number(counts[String(tag.id)] || 0),
    }));
    libConfig.tag.counts = counts;
    const validIds = new Set(tags.value.map(tag => tag.id));
    if (libConfig.tag.previousId != null && !validIds.has(libConfig.tag.previousId)) libConfig.tag.previousId = null;
    libConfig.tag.selectedIds = (libConfig.tag.selectedIds || []).filter((id: number) => validIds.has(id));
    libConfig.tag.excludedIds = (libConfig.tag.excludedIds || []).filter((id: number) => validIds.has(id));
    if (!tags.value.some((tag) => tag.id === libConfig.tag.id))
      libConfig.tag.id = libConfig.tag.multi ? null : (tags.value[0]?.id ?? null);
    if (!tags.value.length && libConfig.tag.multi)
      exitTagFilter(libConfig.tag);
    failed.value = false;
  } catch {
    if (current === request) failed.value = true;
  } finally {
    if (current === request) loading.value = false;
  }
}
useLibraryChangeRefresh(load);
onMounted(async () => {
  window.addEventListener("keydown", handleFilterEscape, true);
  const stop = await listen<{ source?: string; deletedTagIds?: number[]; patchedTagId?: number; patchedTagFilter?: { ids: number[]; any: boolean }; library?: string }>(
    "tags-changed",
    async (event) => {
      if (event.payload?.source === tagsChangeSource) return;
      const library = libConfig._libraryId;
      const deletedIds = event.payload?.library === library ? event.payload?.deletedTagIds : undefined;
      const filterIds = libConfig.tag.multi
        ? [...libConfig.tag.selectedIds, ...(libConfig.tag.excludedIds || [])] : [libConfig.tag.id];
      const affectsView = !deletedIds || filterIds.some(id => {
        if (id == null) return false;
        const branch = subtreeIds(tags.value, Number(id));
        return deletedIds.some(deleted => branch.has(deleted));
      });
      await load();
      if (!disposed && library === libConfig._libraryId && affectsView && config.main.sidebarIndex === SIDEBAR.TAG
        && !(event.payload?.library === libConfig._libraryId && (libConfig.tag.multi
          ? sameTagFilter(event.payload?.patchedTagFilter, { ids: libConfig.tag.selectedIds, any: Boolean(libConfig.tag.matchAny), exclude: libConfig.tag.excludedIds })
          : event.payload?.patchedTagId === Number(libConfig.tag.id))))
        libConfig.tag.activateTick++;
    },
  );
  if (disposed) stop();
  else unlisten = stop;
  await load();
  if (libConfig.tag.id != null) reveal(libConfig.tag.id);
});
onBeforeUnmount(() => {
  window.removeEventListener("keydown", handleFilterEscape, true);
  stopDrag();
  disposed = true;
  request++;
  unlisten?.();
});
watch(
  () => libConfig._libraryId,
  () => {
    editor.value = null;
    deleteTarget.value = null;
    stopDrag();
    void load();
  },
);
watch(
  () => [config.main.sidebarIndex, libConfig.activePane],
  () => {
    if (config.main.sidebarIndex === SIDEBAR.TAG) void load();
  },
);
watch(
  () => libConfig.tag.id,
  (id) => {
    if (id != null && !libConfig.tag.multi && tags.value.length) reveal(id);
  },
);
defineExpose({ clickAddTag });
</script>
