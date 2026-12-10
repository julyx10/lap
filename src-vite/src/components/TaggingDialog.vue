<template>
  <ModalDialog class="tagging-dialog w-125"
    :title="dialogTitle"
    :position-key="positionKey"
    @cancel="clickCancel"
  >
    <template #title-actions
      ><button
        class="t-button-default btn-outline gap-1.5 cursor-pointer"
        :disabled="!canEditTags"
        @click="edit()"
      >
        <IconTagAdd class="size-4" />{{ $t("msgbox.new_tag.title") }}
      </button></template
    >
    <section class="flex min-h-0 flex-col gap-3">
      <SearchInput ref="tagSearchInputRef" v-model="tagSearch" :placeholder="$t('menu.tag.search')">
        <template #actions>
          <button type="button" class="shrink-0 cursor-pointer"
            :class="showSelectedOnly ? 'text-primary' : 'text-base-content/70 hover:text-base-content'"
            :title="$t('tag.show_selected_only')" :aria-label="$t('tag.show_selected_only')"
            :aria-pressed="showSelectedOnly" @pointerdown.prevent="toggleSelectedFilter" @click="toggleSelectedFilter">
            <IconFilter class="size-4" />
          </button>
        </template>
      </SearchInput>
      <div
        ref="tagListContainer"
        class="relative min-h-0 shrink rounded-box overflow-hidden bg-base-100/30 border border-base-content/10"
        :style="{ height: `min(50vh, max(192px, ${tagContentHeight + 2}px))` }"
        role="tree"
        :aria-busy="isLoadingCatalog || isLoadingTags"
      >
        <VirtualScroll ref="tagScroller" :items="filteredTags" :item-size="TAG_ROW_HEIGHT"
          :geometry="tagGeometry" :content-height="tagContentHeight" :pinned-index="editorTagIndex">
        <template #default="{ item: tag, index }">
        <div
          :key="tag.id"
          :id="`dialog-tag-${tag.id}`"
          role="treeitem"
          :aria-level="tag.depth + 1"
          :aria-expanded="
            tag.hasChildren ? !collapsed.includes(tag.id) : undefined
          "
          class="group/tag-row h-full flex items-center py-2 pl-1 pr-1 rounded-box dialog-choice-row text-base"
          :class="{
            'sidebar-item-selected': focusedTagIndex === index,
            'sidebar-item-hover': focusedTagIndex !== index,
          }"
          @click="focusedTagIndex = index"
        >
          <div class="flex items-center flex-1 min-w-0" :style="{ paddingLeft: `${tag.depth * 16}px` }">
          <button v-if="tag.hasChildren" type="button"
            class="size-4 mr-1 shrink-0 flex items-center justify-center cursor-pointer text-base-content/70 hover:text-base-content"
            :aria-label="tag.name" :aria-expanded="!collapsed.includes(tag.id) || !!tagSearch"
            @keydown.enter.stop @keydown.space.stop @click.stop="toggleBranch(tag.id)">
            <IconRight class="size-4 transition-transform duration-200"
              :class="{ 'rotate-90': !collapsed.includes(tag.id) || tagSearch }" />
          </button>
          <span v-else class="size-4 mr-1 shrink-0" aria-hidden="true" />
          <label v-if="!editor || tag.id !== (editor.id ?? -1)" class="dialog-choice-label"
            :class="{ 'dialog-choice-checked': selectedTags.has(tag.id) }" @click.stop>
            <input type="checkbox" class="checkbox checkbox-xs"
              :class="{ 'checkbox-primary': selectedTags.has(tag.id) || intermediateTags.has(tag.id) }"
              :disabled="!canEditTags || !!editor" :checked="selectedTags.has(tag.id)"
              :indeterminate="intermediateTags.has(tag.id)"
              @change="focusedTagIndex = index; toggleTag(tag.id)" />
            <IconTag class="w-4 h-4 shrink-0" />
            <span class="truncate">{{ tag.name }}</span>
          </label>
          <TagNameInput
            v-if="editor && tag.id === (editor.id ?? -1)"
            :key="tag.id"
            :initial-name="editor.name"
            :saving="isCreatingTag"
            :error="error"
            compact
            class="select-text"
            @save="saveEditor"
            @cancel="cancelEditor"
            @clear-error="error = ''"
          />

          </div>
          <div
            v-if="!editor"
            class="shrink-0"
            :class="focusedTagIndex === index ? 'flex' : 'hidden group-hover/tag-row:flex'"
            @click.stop
          >
            <button
              class="p-1 text-base-content/30 hover:text-primary cursor-pointer"
              :disabled="!canEditTags"
              :title="$t('tag.add_child')"
              @click="edit(undefined, tag.id)"
            >
              <IconTagAdd class="size-4" />
            </button>
            <button
              class="p-1 text-base-content/30 hover:text-base-content cursor-pointer"
              :disabled="!canEditTags"
              :title="$t('menu.tag.rename')"
              @click="edit(tag)"
            >
              <IconRename class="size-4" />
            </button>
            <button
              class="p-1 text-base-content/30 hover:text-error cursor-pointer"
              :disabled="!canEditTags"
              :title="$t('tag.delete_tag')"
              @click="prepareDelete(tag)"
            >
              <IconRemove class="size-4" />
            </button>
          </div>
        </div>
        </template>
        </VirtualScroll>
        <div v-if="isLoadingCatalog || isLoadingTags" class="absolute inset-0 flex items-center justify-center pointer-events-none">
          <span class="loading loading-spinner loading-sm" :aria-label="$t('tooltip.loading')" />
        </div>
        <div
          v-if="!filteredTags.length && !isLoadingCatalog"
          class="absolute inset-0 flex items-center justify-center text-base-content/40 pointer-events-none"
        >
          {{ $t(showSelectedOnly ? "tag.no_selected_tags" : "tag.not_found") }}
        </div>
      </div>
      <p v-if="editor && error" role="alert" class="text-xs text-error">{{ error }}</p>
      <p v-if="tagLoadFailed" class="text-sm text-error">
        {{ $t("tag.load_failed") }}
      </p>
    </section>
    <div class="mt-4 flex shrink-0 justify-end gap-4">
      <button
        class="t-button-default"
        :disabled="isApplyingTags"
        @click="clickCancel"
      >
        {{ $t("msgbox.cancel") }}
      </button>
      <button
        class="t-button-primary"
        :disabled="!canEditTags || editor !== null"
        @click="clickOk"
      >
        {{ $t("msgbox.ok") }}
      </button>
    </div>
  </ModalDialog>
  <MessageBox
    v-if="deleteTarget"
    :title="$t('msgbox.delete_tag.title', { tag: deleteTarget.name })"
    :message="$t('tag.delete_tree')"
    :warningOk="true"
    :isLoading="isCreatingTag"
    :OkText="$t('msgbox.delete_tag.ok')"
    :cancelText="$t('msgbox.cancel')"
    @ok="confirmDelete"
    @cancel="deleteTarget = null"
  />
</template>

<script setup lang="ts">
import SearchInput from '@/components/SearchInput.vue';
import {
  ref,
  computed,
  watch,
  nextTick,
  onMounted,
  onBeforeUnmount,
} from "vue";
import { emit as tauriEmit, listen } from "@tauri-apps/api/event";
import { useI18n } from "vue-i18n";
import { useToast } from "@/common/toast";
import {
  getAllTags,
  createTag,
  getTagSelectionCounts,
  applyTagsToFiles,
  deleteTag,
  renameTag,
  getTagSubtreeInfo,
} from "@/common/api";
import {
  IconTagAdd,
  IconTag,
  IconRename,
  IconRemove,
  IconRight,
  IconFilter
} from "@/common/icons";
import {
  tagRows,
  ancestorIds,
  subtreeIds,
  isValidTagName,
  type LibraryTag,
} from "@/common/tagTree";
import { libConfig } from "@/common/config";
import { useUIStore } from "@/stores/uiStore";
import MessageBox from "./MessageBox.vue";
import TagNameInput from "./TagNameInput.vue";
import ModalDialog from "./ModalDialog.vue";
import { shortenFilename } from "@/common/utils";
import VirtualScroll from "./VirtualScroll.vue";

const props = defineProps({
  fileIds: { type: Array as () => number[], default: () => [] },
  positionKey: { type: String, default: "" },
  fileName: { type: String, default: "" },
});
const emit = defineEmits(["ok", "cancel", "states-changed", "deleted"]);
const uiStore = useUIStore();
const toast = useToast();
const { t } = useI18n();
const allTags = ref<LibraryTag[]>([]);
const dialogTitle = computed(() => {
  const title = t('tag.edit_tag');
  if (props.fileIds.length === 1) {
    return props.fileName ? `${title} - ${shortenFilename(props.fileName, 16)}` : title;
  }
  return `${title} - ${t('tag.selected_files', { count: props.fileIds.length.toLocaleString() })}`;
});
const tagSearch = ref("");
const showSelectedOnly = ref(false);
const tagSearchInputRef = ref<InstanceType<typeof SearchInput> | null>(null);
const collapsed = ref<number[]>([]);
const focusedTagIndex = ref(-1);
const isLoadingTags = ref(true);
const isLoadingCatalog = ref(true);
const isApplyingTags = ref(false);
const isCreatingTag = ref(false);
const catalogLoadFailed = ref(false);
const selectionLoadFailed = ref(false);
const tagLoadFailed = computed(
  () => catalogLoadFailed.value || selectionLoadFailed.value,
);
const canEditTags = computed(
  () =>
    !isLoadingTags.value &&
    !isLoadingCatalog.value &&
    !isApplyingTags.value &&
    !isCreatingTag.value &&
    !tagLoadFailed.value,
);
const selectedTags = ref<Set<number>>(new Set());
const intermediateTags = ref<Set<number>>(new Set());
const initialSelectedTags = ref<Set<number>>(new Set());
const initialIntermediateTags = ref<Set<number>>(new Set());
const tagChanges = ref<Map<number, "add" | "remove">>(new Map());
const filteredTags = computed(() => {
  let tags = editor.value?.id === null
    ? [...allTags.value, { id: -1, name: editor.value.name, parent_id: editor.value.parent, path: editor.value.name }]
    : allTags.value;
  if (showSelectedOnly.value) {
    const byId = new Map(tags.map(tag => [tag.id, tag]));
    const included = new Set<number>();
    const selected = new Set([...selectedTags.value, ...intermediateTags.value]);
    if (editor.value) selected.add(editor.value.id ?? -1);
    for (const id of selected) {
      let tag = byId.get(id);
      while (tag && !included.has(tag.id)) {
        included.add(tag.id);
        tag = tag.parent_id == null ? undefined : byId.get(tag.parent_id);
      }
    }
    tags = tags.filter(tag => included.has(tag.id));
  }
  return tagRows(tags, tagSearch.value, collapsed.value, 0, -1);
});
const editor = ref<{
  id: number | null;
  name: string;
  parent: number | null;
} | null>(null);
const TAG_ROW_HEIGHT = 40;
const tagListContainer = ref<HTMLElement | null>(null);
const tagScroller = ref<InstanceType<typeof VirtualScroll> | null>(null);
const tagListWidth = ref(0);
const tagGeometry = computed(() => {
  let y = 8;
  return filteredTags.value.map(tag => {
    const height = TAG_ROW_HEIGHT;
    const box = { x: 8, y, width: Math.max(0, tagListWidth.value - 16), height };
    y += height;
    return box;
  });
});
const tagContentHeight = computed(() => {
  const last = tagGeometry.value.at(-1);
  return last ? last.y + last.height + 8 : 0;
});
function scrollToTag(index: number) {
  const box = tagGeometry.value[index];
  const viewport = tagScroller.value?.$el as HTMLElement | undefined;
  if (!box || !viewport) return;
  const top = index === 0 ? 0 : box.y;
  const bottom = index === tagGeometry.value.length - 1 ? tagContentHeight.value : box.y + box.height;
  if (top < viewport.scrollTop) tagScroller.value?.scrollToPosition(top);
  else if (bottom > viewport.scrollTop + viewport.clientHeight)
    tagScroller.value?.scrollToPosition(bottom - viewport.clientHeight);
}
const editorTagIndex = computed(() => editor.value
  ? filteredTags.value.findIndex(tag => tag.id === (editor.value!.id ?? -1))
  : -1);
let tagListObserver: ResizeObserver | undefined;
watch(filteredTags, async (rows, previous) => {
  const focusedId = previous?.[focusedTagIndex.value]?.id;
  focusedTagIndex.value = focusedId == null ? -1 : rows.findIndex(tag => tag.id === focusedId);
  await nextTick();
  if (editor.value) scrollToTag(editorTagIndex.value);
  else {
    const viewport = tagScroller.value?.$el as HTMLElement | undefined;
    if (viewport) tagScroller.value?.scrollToPosition(Math.min(viewport.scrollTop, Math.max(0, tagContentHeight.value - viewport.clientHeight)));
  }
});
const error = ref("");
const deleteTarget = ref<
  (LibraryTag & { tag_count: number; file_count: number }) | null
>(null);
const tagsChangeSource = crypto.randomUUID();
let disposed = false;
let loadRequest = 0;
let unlisten: (() => void) | undefined;
function toggleBranch(id: number) {
  if (tagSearch.value) return;
  collapsed.value = collapsed.value.includes(id)
    ? collapsed.value.filter((value) => value !== id)
    : [...collapsed.value, id];
}
function cancelEditor() {
  if (!isCreatingTag.value) editor.value = null;
}
function edit(tag?: LibraryTag, parent: number | null = null) {
  if (!canEditTags.value || editor.value) return;
  error.value = "";
  tagSearch.value = "";
  const parentId = tag ? tag.parent_id : parent;
  const base = t("msgbox.new_tag.title");
  let name = tag?.name ?? base;
  let index = 0;
  const names = new Set(
    allTags.value
      .filter((item) => item.parent_id === parentId)
      .map((item) => item.name.toLocaleLowerCase()),
  );
  if (!tag)
    while (names.has(name.toLocaleLowerCase())) name = `${base} ${++index}`;
  editor.value = { id: tag?.id ?? null, name, parent: parentId };
  const open = new Set(
    parentId === null
      ? []
      : [parentId, ...ancestorIds(allTags.value, parentId)],
  );
  collapsed.value = collapsed.value.filter((id) => !open.has(id));
}
async function saveEditor(value: string) {
  const target = editor.value;
  if (!target || !canEditTags.value) return;
  const name = value.trim();
  if (!isValidTagName(name)) {
    error.value = t("tag.invalid_name");
    return;
  }
  if (
    target.id !== null &&
    allTags.value.find((tag) => tag.id === target.id)?.name === name
  ) {
    editor.value = null;
    return;
  }
  if (
    allTags.value.some(
      (tag) =>
        tag.id !== target.id &&
        tag.parent_id === target.parent &&
        tag.name.toLocaleLowerCase() === name.toLocaleLowerCase(),
    )
  ) {
    error.value = t("tag.name_exists");
    return;
  }
  isCreatingTag.value = true;
  try {
    const result =
      target.id === null
        ? await createTag(name, target.parent)
        : await renameTag(target.id, name);
    if (!result) throw new Error("save failed");
    editor.value = null;
    tagSearch.value = "";
    await loadAllTags();
    const id = target.id ?? result.id;
    const ancestors = new Set(ancestorIds(allTags.value, id));
    collapsed.value = collapsed.value.filter((value) => !ancestors.has(value));
    if (target.id === null) {
      const next = new Map(tagChanges.value);
      next.set(id, "add");
      tagChanges.value = next;
      setTagVisualState(id, "selected");
    }
    await tauriEmit("tags-changed", { source: tagsChangeSource });
    await nextTick();
    scrollToTag(filteredTags.value.findIndex(tag => tag.id === id));
  } catch {
    error.value = t("tag.name_save_failed");
  } finally {
    isCreatingTag.value = false;
  }
}
async function loadAllTags() {
  const request = ++loadRequest;
  const library = libConfig._libraryId;
  isLoadingCatalog.value = true;
  try {
    const tags = await getAllTags(0);
    if (disposed || request !== loadRequest || library !== libConfig._libraryId)
      return;
    if (!tags) throw new Error("load failed");
    allTags.value = tags;
    const ids = new Set(tags.map((tag: LibraryTag) => tag.id));
    for (const id of tagChanges.value.keys())
      if (!ids.has(id)) tagChanges.value.delete(id);
    catalogLoadFailed.value = false;
  } catch {
    if (request === loadRequest) catalogLoadFailed.value = true;
  } finally {
    if (request === loadRequest) isLoadingCatalog.value = false;
  }
}

let selectionRequest = 0;
async function loadExistingTagsForFiles(preserveChanges = false) {
  const request = ++selectionRequest;
  const library = libConfig._libraryId;
  isLoadingTags.value = true;
  try {
    const counts = props.fileIds.length
      ? await getTagSelectionCounts(props.fileIds)
      : [];
    if (
      disposed ||
      request !== selectionRequest ||
      library !== libConfig._libraryId
    )
      return;
    if (counts === null) {
      selectionLoadFailed.value = true;
      return;
    }
    selectionLoadFailed.value = false;
    const selected = new Set<number>();
    const intermediate = new Set<number>();
    for (const entry of counts) {
      const tagId = Number(entry.tag_id);
      if (Number(entry.count) === props.fileIds.length) selected.add(tagId);
      else if (Number(entry.count) > 0) intermediate.add(tagId);
    }
    initialSelectedTags.value = new Set(selected);
    initialIntermediateTags.value = new Set(intermediate);
    selectedTags.value = selected;
    intermediateTags.value = intermediate;
    if (!preserveChanges) tagChanges.value.clear();
    for (const [id, change] of tagChanges.value)
      setTagVisualState(id, change === "add" ? "selected" : "none");
  } finally {
    if (!disposed && request === selectionRequest) isLoadingTags.value = false;
  }
}

// TAG_SELECTION_TEST_BEGIN: keep these markers for the isolated selection tests.
function toggleTag(tagId: number) {
  if (!canEditTags.value || editor.value) return;
  const normalized = Number(tagId);
  const next = new Map(tagChanges.value);
  const current = next.get(normalized);
  const initialState = initialSelectedTags.value.has(normalized)
    ? "selected"
    : initialIntermediateTags.value.has(normalized)
      ? "intermediate"
      : "none";

  if (current === "add") {
    if (initialState === "none") {
      next.delete(normalized);
    } else {
      next.set(normalized, "remove");
    }
    setTagVisualState(normalized, "none");
  } else if (current === "remove") {
    next.delete(normalized);
    setTagVisualState(normalized, initialState);
  } else if (selectedTags.value.has(normalized)) {
    next.set(normalized, "remove");
    setTagVisualState(normalized, "none");
  } else {
    next.set(normalized, "add");
    setTagVisualState(normalized, "selected");
  }
  tagChanges.value = next;
}

function setTagVisualState(
  tagId: number,
  state: "selected" | "intermediate" | "none",
) {
  const selected = new Set(selectedTags.value);
  const intermediate = new Set(intermediateTags.value);
  selected.delete(tagId);
  intermediate.delete(tagId);
  if (state === "selected") selected.add(tagId);
  if (state === "intermediate") intermediate.add(tagId);
  selectedTags.value = selected;
  intermediateTags.value = intermediate;
}

// TAG_SELECTION_TEST_END
async function prepareDelete(tag: LibraryTag) {
  if (!canEditTags.value) return;
  const library = libConfig._libraryId;
  try {
    const info = await getTagSubtreeInfo(tag.id);
    if (!disposed && library === libConfig._libraryId && info.tag_count > 0)
      deleteTarget.value = { ...tag, ...info };
  } catch {
    toast.error(t("tag.load_failed"));
  }
}
async function confirmDelete() {
  if (!deleteTarget.value || !canEditTags.value) return;
  const library = libConfig._libraryId;
  const deletedTagIds = [...subtreeIds(allTags.value, deleteTarget.value.id)];
  isCreatingTag.value = true;
  try {
    if (!(await deleteTag(deleteTarget.value.id)))
      throw new Error("delete failed");
    if (disposed || library !== libConfig._libraryId) return;
    deleteTarget.value = null;
    emit("deleted", { library, deletedTagIds });
    await loadAllTags();
    await loadExistingTagsForFiles(true);
    const states = await applyTagsToFiles(props.fileIds, [], []);
    if (states !== null) emit("states-changed", states);
    await tauriEmit("tags-changed", { source: tagsChangeSource, library, deletedTagIds });
  } catch {
    toast.error(t("tag.delete_failed"));
  } finally {
    isCreatingTag.value = false;
  }
}
async function clickOk() {
  if (!canEditTags.value || editor.value) return;
  isApplyingTags.value = true;
  const add = Array.from(tagChanges.value)
    .filter(([, action]) => action === "add")
    .map(([id]) => id);
  const remove = Array.from(tagChanges.value)
    .filter(([, action]) => action === "remove")
    .map(([id]) => id);
  const library = libConfig._libraryId;
  const tagId = Number(libConfig.tag.id);
  const filter = libConfig.tag.multi ? {
    ids: [...libConfig.tag.selectedIds].map(Number), any: Boolean(libConfig.tag.matchAny),
    branches: libConfig.tag.selectedIds.map(id => [...subtreeIds(allTags.value, Number(id))]),
  } : undefined;
  const branch = add.length === 0 && remove.length > 0 && allTags.value.some(tag => tag.id === tagId)
    ? subtreeIds(allTags.value, tagId) : null;
  try {
    const result = await applyTagsToFiles(props.fileIds, add, remove);
    if (library !== libConfig._libraryId || disposed) return;
    if (result !== null) {
      emit("ok", result, add.length === 0 && remove.length > 0 && (filter || branch)
        ? { library, tagId, branch: branch ?? new Set<number>(), filter } : null);
    }
  } finally {
    isApplyingTags.value = false;
  }
}
function toggleSelectedFilter(event: MouseEvent) {
  if (event.button !== 0 || (event.type === 'click' && event.detail !== 0)) return;
  showSelectedOnly.value = !showSelectedOnly.value;
}

function clickCancel() {
  if (!isApplyingTags.value) emit("cancel");
}
function handleKeyDown(event: KeyboardEvent) {
  if (
    !uiStore.isInputActive("TaggingDialog") ||
    editor.value ||
    deleteTarget.value ||
    event.defaultPrevented
  )
    return;
  if (event.isComposing) return;
  if (event.key === "Escape") {
    event.preventDefault();
    if (tagSearch.value) {
      tagSearchInputRef.value?.clear();
    } else clickCancel();
    return;
  }
  const target = event.target as HTMLElement | null;
  const fromSearch = target === tagSearchInputRef.value?.input;
  const navigatingFromSearch = fromSearch && (event.key === "ArrowDown" || event.key === "ArrowUp");
  if (!navigatingFromSearch && target?.closest("input, textarea, select, button, a[href], [contenteditable]:not([contenteditable=false])")) return;
  if (event.key === "ArrowDown" || event.key === "ArrowUp") {
    event.preventDefault();
    const last = filteredTags.value.length - 1;
    focusedTagIndex.value = Math.max(
      0,
      Math.min(
        last,
        focusedTagIndex.value + (event.key === "ArrowDown" ? 1 : -1),
      ),
    );
    tagSearchInputRef.value?.blur();
    scrollToTag(focusedTagIndex.value);
  } else if (event.key === " " && focusedTagIndex.value >= 0) {
    event.preventDefault();
    const tag = filteredTags.value[focusedTagIndex.value];
    if (tag) toggleTag(tag.id);
  } else if (
    (event.key === "ArrowRight" || event.key === "ArrowLeft") &&
    focusedTagIndex.value >= 0
  ) {
    event.preventDefault();
    const tag = filteredTags.value[focusedTagIndex.value];
    if (
      tag?.hasChildren &&
      collapsed.value.includes(tag.id) === (event.key === "ArrowRight")
    )
      toggleBranch(tag.id);
  } else if (event.key === "Enter") {
    event.preventDefault();
    void clickOk();
  }
}
onMounted(async () => {
  uiStore.pushInputHandler("TaggingDialog");
  window.addEventListener("keydown", handleKeyDown);
  tagListObserver = new ResizeObserver(() => {
    tagListWidth.value = Math.max(0, (tagScroller.value?.$el as HTMLElement | undefined)?.clientWidth ?? 0);
  });
  // ModalDialog renders its slot on the next tick, after it becomes visible.
  void nextTick(() => {
    if (disposed || !tagListContainer.value) return;
    tagListWidth.value = Math.max(0, (tagScroller.value?.$el as HTMLElement | undefined)?.clientWidth ?? 0);
    tagListObserver?.observe(tagListContainer.value);
    if (tagScroller.value?.$el) tagListObserver?.observe(tagScroller.value.$el);
  });
  // Catalog and selection reads must not wait for event subscription.
  void Promise.all([loadAllTags(), loadExistingTagsForFiles()]).then(async () => {
    await nextTick();
    if (disposed) return;
    if (focusedTagIndex.value < 0 && filteredTags.value.length) focusedTagIndex.value = 0;
    tagSearchInputRef.value?.focus();
  });
  const stop = await listen<{ source?: string }>(
    "tags-changed",
    async (event) => {
      if (event.payload?.source === tagsChangeSource) return;
      await loadAllTags();
      if (!disposed) await loadExistingTagsForFiles(true);
    },
  );
  if (disposed) {
    stop();
    return;
  }
  unlisten = stop;

});
onBeforeUnmount(() => {
  disposed = true;
  tagListObserver?.disconnect();
  loadRequest++;
  selectionRequest++;
  unlisten?.();
  window.removeEventListener("keydown", handleKeyDown);
  uiStore.removeInputHandler("TaggingDialog");
});
watch(() => libConfig._libraryId, clickCancel);
watch(showSelectedOnly, enabled => {
  if (enabled) collapsed.value = [];
});
watch([tagSearch, showSelectedOnly], () => {
  focusedTagIndex.value = -1;
  tagScroller.value?.scrollToPosition(0);
});
</script>

<style scoped>
/* Keep the dialog body fixed; only the virtual tag viewport scrolls. */
:deep(.tagging-dialog > div:last-child) {
  overflow: hidden;
}
</style>
