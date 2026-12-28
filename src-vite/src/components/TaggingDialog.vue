<template>
  <ModalDialog class="tagging-dialog w-125"
    :title="dialogHeader.title"
    :subtitle="dialogHeader.subtitle"
    :position-key="positionKey"
    @cancel="clickCancel"
  >
    <template #title-actions
      ><button
        class="t-button-default btn-outline gap-1.5"
        :disabled="!canEditTags"
        @click="edit()"
      >
        <IconTagAdd class="size-4" />{{ $t("msgbox.new_tag.title") }}
      </button></template
    >
    <section class="flex min-h-0 flex-col gap-3">
      <div class="flex items-center gap-2 shrink-0">
        <SearchInput ref="tagSearchInputRef" v-model="tagSearch" :placeholder="$t('menu.tag.search')" class="min-w-0 flex-1">
          <template #actions>
            <button type="button" class="shrink-0 cursor-pointer"
              :class="showSelectedOnly ? 'text-primary' : 'text-base-content/70 hover:text-base-content'"
              :title="$t('tag.show_selected_only')" :aria-label="$t('tag.show_selected_only')"
              :aria-pressed="showSelectedOnly" @pointerdown.prevent="toggleFilterFlag('selected', $event)" @click="toggleFilterFlag('selected', $event)">
              <IconFilter class="size-4" />
            </button>
          </template>
        </SearchInput>
        <button
          type="button"
          class="h-8 px-2.5 shrink-0 inline-flex items-center gap-1.5 rounded-box border text-xs cursor-pointer transition-colors"
          :class="showRecentOnly
            ? 'bg-primary/15 border-primary/40 text-primary font-medium'
            : 'border-base-content/20 bg-base-100 text-base-content/70 hover:text-base-content hover:border-base-content/30'"
          :title="$t('assign_tags.recent_link')"
          :aria-label="$t('assign_tags.recent_link')"
          :aria-pressed="showRecentOnly"
          @pointerdown.prevent="toggleFilterFlag('recent', $event)"
          @click="toggleFilterFlag('recent', $event)"
        >
          <IconHistory class="size-3.5 shrink-0" />
          <span>{{ $t('assign_tags.recent_link') }}</span>
        </button>
        <button
          v-if="canShowSuggest"
          type="button"
          class="h-8 px-2.5 shrink-0 inline-flex items-center gap-1.5 rounded-box border border-base-content/20 bg-base-100 text-xs text-base-content/70 hover:text-base-content hover:border-base-content/30 cursor-pointer transition-colors disabled:opacity-50 disabled:cursor-default"
          :disabled="!canEditTags || !!editor || isSuggesting"
          :title="$t('tag.suggest_tooltip')"
          :aria-label="$t('tag.suggest')"
          @click="suggestTags"
        >
          <span v-if="isSuggesting" class="loading loading-spinner loading-xs" aria-hidden="true" />
          <IconBolt v-else class="size-3.5 shrink-0" />
          <span>{{ $t('tag.suggest') }}</span>
        </button>
      </div>
      <div
        ref="selectedChipsContainer"
        class="flex h-[4.25rem] shrink-0 flex-wrap gap-1.5 overflow-y-auto rounded-box border border-base-content/10 bg-base-100/40 p-2"
        :class="selectedTagChips.length ? 'content-start' : 'items-center justify-center'"
      >
        <span
          v-if="!selectedTagChips.length"
          class="text-xs text-base-content/40"
        >
          {{ $t("tag.no_selected_tags") }}
        </span>
        <span
          v-for="tag in selectedTagChips"
          :key="tag.id"
          class="group/chip inline-flex max-w-full items-center gap-1 rounded-box border px-2 py-0.5 text-xs transition-colors"
          :class="tag.isNew
            ? 'border-primary/40 bg-primary/15 text-primary font-medium'
            : 'border-base-content/15 bg-base-200/80 text-base-content'"
          :title="formatTagBreadcrumb(tag.path || tag.name)"
        >
          <span class="truncate">{{ tag.name }}</span>
          <button
            type="button"
            class="size-3.5 shrink-0 inline-flex items-center justify-center rounded-full opacity-0 transition-opacity group-hover/chip:opacity-100 group-focus-within/chip:opacity-100 hover:bg-base-content/10 cursor-pointer disabled:cursor-default disabled:opacity-0"
            :disabled="!canEditTags || !!editor"
            :aria-label="tag.name"
            @click="toggleTag(tag.id)"
          >
            <IconClose class="size-3" />
          </button>
        </span>
      </div>
      <div
        ref="tagListContainer"
        class="relative min-h-0 shrink-0 rounded-box overflow-hidden bg-base-100/30 border border-base-content/10"
        :style="{ height: `min(50vh, ${TAG_ROW_HEIGHT * 8 + 2}px)` }"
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
          <div class="flex items-center flex-1 min-w-0" :style="{ paddingLeft: showRecentOnly ? undefined : `${tag.depth * 16}px` }">
          <template v-if="!showRecentOnly">
            <button v-if="tag.hasChildren" type="button"
              class="size-4 mr-1 shrink-0 flex items-center justify-center cursor-pointer text-base-content/70 hover:text-base-content"
              :aria-label="tag.name" :aria-expanded="!collapsed.includes(tag.id) || !!tagSearch"
              @keydown.enter.stop @keydown.space.stop @click.stop="toggleBranch(tag.id)">
              <IconRight class="size-4 transition-transform duration-200"
                :class="{ 'rotate-90': !collapsed.includes(tag.id) || tagSearch }" />
            </button>
            <span v-else class="size-4 mr-1 shrink-0" aria-hidden="true" />
          </template>
          <label
            v-if="!editor || tag.id !== (editor.id ?? -1)"
            class="dialog-choice-label flex-1"
            :class="{ 'dialog-choice-checked': selectedTags.has(tag.id) }"
            :title="formatTagBreadcrumb(tag.path || tag.name)"
            @click.stop
          >
            <input type="checkbox" class="checkbox checkbox-xs"
              :class="{ 'checkbox-primary': selectedTags.has(tag.id) || intermediateTags.has(tag.id) }"
              :disabled="!canEditTags || !!editor" :checked="selectedTags.has(tag.id)"
              :indeterminate="intermediateTags.has(tag.id)"
              @change="focusedTagIndex = index; toggleTag(tag.id)" />
            <IconTag class="w-4 h-4 shrink-0" />
            <span v-if="showRecentOnly" class="flex items-center min-w-0 flex-1 overflow-hidden">
              <template v-for="(part, partIndex) in tagBreadcrumbSegments(tag)" :key="partIndex">
                <span v-if="partIndex > 0" class="mx-1 shrink-0 text-base-content/30">&gt;</span>
                <span
                  :class="partIndex === tagBreadcrumbSegments(tag).length - 1
                    ? 'min-w-0 truncate'
                    : 'shrink-0 text-base-content/55'"
                >{{ part }}</span>
              </template>
            </span>
            <span v-else class="truncate">{{ tag.name }}</span>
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
        </div>
        </template>
        </VirtualScroll>
        <div v-if="isLoadingCatalog || isLoadingTags" class="absolute inset-0 flex items-center justify-center pointer-events-none">
          <span class="loading loading-spinner loading-sm" :aria-label="$t('tooltip.loading')" />
        </div>
        <div
          v-if="!filteredTags.length && !isLoadingCatalog"
          class="absolute inset-0 flex items-center justify-center text-base-content/50 pointer-events-none"
        >
          {{ $t(emptyTagMessageKey) }}
        </div>
      </div>
      <p v-if="editor && error" role="alert" class="text-xs text-error">{{ error }}</p>
      <p v-if="tagLoadFailed" class="text-sm text-error">
        {{ $t("tag.load_failed") }}
      </p>
    </section>
    <div class="mt-4 flex shrink-0 items-center justify-between gap-4">
      <div class="pl-1 min-w-0 flex-1">
        <p
          v-if="suggestError"
          role="alert"
          class="truncate text-xs text-error"
          :title="suggestError"
        >
          {{ suggestError }}
        </p>
        <p
          v-else-if="suggestMessage"
          role="status"
          class="truncate text-xs text-base-content/70"
          :title="suggestMessage"
        >
          {{ suggestMessage }}
        </p>
      </div>
      <div class="flex shrink-0 items-center gap-4">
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
    </div>
  </ModalDialog>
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
  suggestTagsForFile,
} from "@/common/api";
import {
  IconTagAdd,
  IconTag,
  IconRight,
  IconFilter,
  IconHistory,
  IconBolt,
  IconClose,
} from "@/common/icons";
import {
  tagRows,
  subtreeIds,
  tagBreadcrumbSegments,
  formatTagBreadcrumb,
  isValidTagName,
  type LibraryTag,
} from "@/common/tagTree";
import { config, libConfig } from "@/common/config";
import { useUIStore } from "@/stores/uiStore";
import TagNameInput from "./TagNameInput.vue";
import ModalDialog from "./ModalDialog.vue";
import { formatSelectionDialogHeader } from "@/common/utils";
import VirtualScroll from "./VirtualScroll.vue";

const props = defineProps({
  fileIds: { type: Array as () => number[], default: () => [] },
  photo: { type: Boolean, default: false },
  positionKey: { type: String, default: "" },
  fileName: { type: String, default: "" },
});
const emit = defineEmits(["ok", "cancel", "states-changed", "deleted"]);
const uiStore = useUIStore();
const toast = useToast();
const { t } = useI18n();
const dialogLibraryId = libConfig._libraryId;
const allTags = ref<LibraryTag[]>([]);
const dialogHeader = computed(() =>
  formatSelectionDialogHeader(t('tag.edit_tag'), t, props.fileIds.length, props.fileName),
);
const MAX_RECENT_TAGS = 12;
const tagSearch = ref("");
const showSelectedOnly = ref(false);
const showRecentOnly = ref(false);
const tagSearchInputRef = ref<InstanceType<typeof SearchInput> | null>(null);
const collapsed = ref<number[]>([]);
const focusedTagIndex = ref(-1);
const isLoadingTags = ref(true);
const isLoadingCatalog = ref(true);
const isApplyingTags = ref(false);
const isCreatingTag = ref(false);
const isSuggesting = ref(false);
const suggestMessage = ref("");
const suggestError = ref("");
let suggestRequest = 0;
const MAX_SUGGESTED_TAGS = 6;
const canShowSuggest = computed(
  () => props.photo && props.fileIds.length === 1 && allTags.value.length > 0,
);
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
const selectedChipOrder = ref<number[]>([]);
const selectedChipsContainer = ref<HTMLElement | null>(null);
let chipOrderInitialized = false;

function syncSelectedChipOrder() {
  if (isLoadingCatalog.value || isLoadingTags.value) return;
  if (!chipOrderInitialized) {
    selectedChipOrder.value = allTags.value
      .filter(tag => selectedTags.value.has(tag.id))
      .map(tag => tag.id);
    chipOrderInitialized = true;
    return;
  }
  const kept = selectedChipOrder.value.filter(id => selectedTags.value.has(id));
  const keptSet = new Set(kept);
  let addedAny = false;
  for (const id of selectedTags.value) {
    if (!keptSet.has(id)) {
      kept.push(id);
      addedAny = true;
    }
  }
  selectedChipOrder.value = kept;
  if (addedAny) {
    nextTick(() => {
      const el = selectedChipsContainer.value;
      if (el) el.scrollTop = el.scrollHeight;
    });
  }
}

watch([selectedTags, isLoadingCatalog, isLoadingTags], syncSelectedChipOrder);

const selectedTagChips = computed(() => {
  const byId = new Map(allTags.value.map(tag => [tag.id, tag]));
  const chips: Array<LibraryTag & { isNew: boolean }> = [];
  for (const id of selectedChipOrder.value) {
    const tag = byId.get(id);
    if (!tag || !selectedTags.value.has(id)) continue;
    chips.push({ ...tag, isNew: !initialSelectedTags.value.has(id) });
  }
  return chips;
});
const filteredTags = computed(() => {
  if (showRecentOnly.value) {
    const byId = new Map(allTags.value.map(tag => [tag.id, tag]));
    const recentIds = Array.isArray(libConfig.tag.recentIds) ? libConfig.tag.recentIds : [];
    const assigned = (id: number) => selectedTags.value.has(id) || intermediateTags.value.has(id);
    const query = tagSearch.value.trim().toLocaleLowerCase();
    return recentIds
      .map(id => byId.get(Number(id)))
      .filter((tag): tag is LibraryTag => {
        if (!tag) return false;
        if (showSelectedOnly.value && !assigned(tag.id)) return false;
        if (!query) return true;
        return !query || formatTagBreadcrumb(tag.path || tag.name).toLocaleLowerCase().includes(query);
      })
      .slice(0, MAX_RECENT_TAGS)
      .map(tag => ({ ...tag, depth: 0, hasChildren: false }));
  }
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
const emptyTagMessageKey = computed(() => {
  if (showRecentOnly.value && !tagSearch.value && !showSelectedOnly.value) return "tag.no_recent_tags";
  if (showSelectedOnly.value && !tagSearch.value) return "tag.no_selected_tags";
  return "tag.not_found";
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
function edit() {
  if (!canEditTags.value || editor.value) return;
  error.value = "";
  tagSearch.value = "";
  showRecentOnly.value = false;
  const base = t("msgbox.new_tag.title");
  let name = base;
  let index = 0;
  const names = new Set(
    allTags.value
      .filter((item) => item.parent_id === null)
      .map((item) => item.name.toLocaleLowerCase()),
  );
  while (names.has(name.toLocaleLowerCase())) name = `${base} ${++index}`;
  editor.value = { id: null, name, parent: null };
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
    allTags.value.some(
      (tag) =>
        tag.parent_id === null &&
        tag.name.toLocaleLowerCase() === name.toLocaleLowerCase(),
    )
  ) {
    error.value = t("tag.name_exists");
    return;
  }
  isCreatingTag.value = true;
  try {
    const result = await createTag(name, null);
    if (!result) throw new Error("save failed");
    editor.value = null;
    tagSearch.value = "";
    await loadAllTags();
    const id = result.id;
    const next = new Map(tagChanges.value);
    next.set(id, "add");
    tagChanges.value = next;
    setTagVisualState(id, "selected");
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
    const validRecent = (libConfig.tag.recentIds || []).filter((id: number) => ids.has(Number(id)));
    if (validRecent.length !== (libConfig.tag.recentIds || []).length) {
      libConfig.tag.recentIds = validRecent;
    }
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
function recordRecentAssignedTags(tagIds: number[]) {
  if (!tagIds.length) return;
  const current = Array.isArray(libConfig.tag.recentIds) ? libConfig.tag.recentIds.map(Number) : [];
  libConfig.tag.recentIds = [...new Set([...tagIds.slice().reverse(), ...current])].slice(0, MAX_RECENT_TAGS);
}
async function clickOk() {
  if (!canEditTags.value || editor.value) return;
  const add = Array.from(tagChanges.value)
    .filter(([, action]) => action === "add")
    .map(([id]) => id);
  const remove = Array.from(tagChanges.value)
    .filter(([, action]) => action === "remove")
    .map(([id]) => id);
  if (!add.length && !remove.length) {
    emit("cancel");
    return;
  }
  isApplyingTags.value = true;
  const library = libConfig._libraryId;
  const tagId = Number(libConfig.tag.id);
  const filter = libConfig.tag.multi ? {
    ids: [...libConfig.tag.selectedIds].map(Number), any: Boolean(libConfig.tag.matchAny),
    branches: libConfig.tag.selectedIds.map(id => [...subtreeIds(allTags.value, Number(id))]),
    exclude: [...(libConfig.tag.excludedIds || [])].map(Number),
    excludeBranches: (libConfig.tag.excludedIds || []).map(id => [...subtreeIds(allTags.value, Number(id))]),
  } : undefined;
  const branch = add.length === 0 && remove.length > 0 && allTags.value.some(tag => tag.id === tagId)
    ? subtreeIds(allTags.value, tagId) : null;
  try {
    const result = await applyTagsToFiles(props.fileIds, add, remove);
    if (library !== libConfig._libraryId || disposed) return;
    if (result !== null) {
      recordRecentAssignedTags(add);
      emit("ok", result, add.length === 0 && remove.length > 0 && (filter || branch)
        ? { library, tagId, branch: branch ?? new Set<number>(), filter } : null);
    }
  } finally {
    isApplyingTags.value = false;
  }
}
function toggleFilterFlag(kind: 'selected' | 'recent', event: MouseEvent) {
  if (event.button !== 0 || (event.type === 'click' && event.detail !== 0)) return;
  if (kind === 'selected') showSelectedOnly.value = !showSelectedOnly.value;
  else showRecentOnly.value = !showRecentOnly.value;
}

function expandAncestorsForTags(tagIds: number[]) {
  if (!collapsed.value.length) return;
  const byId = new Map(allTags.value.map(tag => [tag.id, tag]));
  const toExpand = new Set<number>();
  for (const id of tagIds) {
    let parentId = byId.get(id)?.parent_id ?? null;
    while (parentId != null) {
      toExpand.add(parentId);
      parentId = byId.get(parentId)?.parent_id ?? null;
    }
  }
  if (toExpand.size) {
    collapsed.value = collapsed.value.filter(id => !toExpand.has(id));
  }
}

async function suggestTags() {
  if (!canShowSuggest.value || !canEditTags.value || editor.value || isSuggesting.value) return;
  const request = ++suggestRequest;
  isSuggesting.value = true;
  suggestMessage.value = "";
  suggestError.value = "";
  const fileId = Number(props.fileIds[0]);
  const thresholds = config.imageSearchThresholds ?? [0.32, 0.29, 0.26, 0.255];
  const idx = config.settings?.imageSearch?.thresholdIndex ?? 2;
  const threshold = thresholds[idx] ?? 0.26;
  try {
    const result = await suggestTagsForFile(dialogLibraryId, fileId, threshold, MAX_SUGGESTED_TAGS);
    if (disposed || request !== suggestRequest || dialogLibraryId !== libConfig._libraryId) return;
    const existingIds = new Set(allTags.value.map(tag => tag.id));
    const matchedIds = (result?.tagIds ?? []).map(Number).filter(id => existingIds.has(id));
    if (!matchedIds.length) {
      suggestMessage.value = result?.needsMultilingualModel
        ? `${t("tag.suggest_no_matches")} ${t("tag.suggest_multilingual_hint")}`
        : t("tag.suggest_no_matches");
      return;
    }
    const newlyMatched = matchedIds.filter(id => !selectedTags.value.has(id));
    if (!newlyMatched.length) {
      suggestMessage.value = t("tag.suggest_already_selected");
      return;
    }
    for (const id of newlyMatched) {
      toggleTag(id);
    }
    expandAncestorsForTags(newlyMatched);
    if (showRecentOnly.value) showRecentOnly.value = false;
    suggestMessage.value = t("tag.suggest_matched", { count: newlyMatched.length });
  } catch (err) {
    if (disposed || request !== suggestRequest) return;
    console.error("Failed to suggest tags:", err);
    suggestError.value = t("tag.suggest_failed");
  } finally {
    if (!disposed && request === suggestRequest) isSuggesting.value = false;
  }
}

watch(() => [libConfig._libraryId, ...props.fileIds], () => {
  suggestRequest++;
  isSuggesting.value = false;
  suggestMessage.value = "";
  suggestError.value = "";
  chipOrderInitialized = false;
  selectedChipOrder.value = [];
});

function clickCancel() {
  if (!isApplyingTags.value) emit("cancel");
}
function handleKeyDown(event: KeyboardEvent) {
  if (
    !uiStore.isInputActive("TaggingDialog") ||
    editor.value ||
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
  const isCheckbox = target?.tagName === "INPUT" && (target as HTMLInputElement).type === "checkbox";
  const fromSearch = target === tagSearchInputRef.value?.input;
  const navigatingFromSearch = fromSearch && (event.key === "ArrowDown" || event.key === "ArrowUp" || event.key === "Enter");
  if (!navigatingFromSearch && target?.closest("input:not([type=checkbox]), textarea, select, button, a[href], [contenteditable]:not([contenteditable=false])")) return;
  if (event.key === "ArrowDown" || event.key === "ArrowUp") {
    event.preventDefault();
    const last = filteredTags.value.length - 1;
    if (last < 0) return;
    focusedTagIndex.value = focusedTagIndex.value < 0
      ? (event.key === "ArrowDown" ? 0 : last)
      : Math.max(0, Math.min(last, focusedTagIndex.value + (event.key === "ArrowDown" ? 1 : -1)));
    tagSearchInputRef.value?.blur();
    scrollToTag(focusedTagIndex.value);
  } else if (event.key === "Enter" && fromSearch) {
    event.preventDefault();
    const query = tagSearch.value.trim().toLocaleLowerCase();
    if (!query) {
      void clickOk();
      return;
    }
    const match = filteredTags.value.length === 1
      ? filteredTags.value[0]
      : filteredTags.value.find(
          (tag) =>
            tag.name.toLocaleLowerCase() === query ||
            formatTagBreadcrumb(tag.path || tag.name).toLocaleLowerCase() === query,
        );
    if (match) {
      toggleTag(match.id);
      const index = filteredTags.value.indexOf(match);
      focusedTagIndex.value = index;
      scrollToTag(index);
    }
  } else if (event.key === " " && focusedTagIndex.value >= 0 && !isCheckbox) {
    event.preventDefault();
    const tag = filteredTags.value[focusedTagIndex.value];
    if (tag) toggleTag(tag.id);
  } else if (
    !showRecentOnly.value &&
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
watch([tagSearch, showSelectedOnly, showRecentOnly], () => {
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
