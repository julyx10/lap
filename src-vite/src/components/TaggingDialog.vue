<template>
  <ModalDialog class="h-[min(36rem,calc(100dvh-2rem))] w-125"
    :scrollable="false"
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
    <section class="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto">
      <div v-if="(photo && fileIds.length === 1) || batchPhotoIds.length" class="flex shrink-0 flex-wrap items-center gap-2">
        <button type="button" class="t-button-default" :disabled="!canEditTags || !!editor || generating"
          @click="generateKeywords">{{ $t('tag.suggest_keywords') }}</button>
        <button v-if="generating && batchPhotoIds.length" type="button" class="t-button-default"
          :disabled="stopAfterPhoto" @click="stopAfterPhoto = true">{{ $t('tag.stop_keywords') }}</button>
        <span v-if="generating" role="status">
          {{ batchPhotoIds.length
            ? $t(stopAfterPhoto ? 'tag.stopping_keywords' : 'tag.keyword_progress', { current: processedPhotos + 1, total: batchPhotoIds.length })
            : $t('tooltip.loading') }}
        </span>
        <span v-else-if="batchPhotoIds.length && processedPhotos" role="status">
          {{ $t('tag.keyword_processed', { count: processedPhotos, total: batchPhotoIds.length }) }}
        </span>
      </div>
      <div v-if="keywordSources.size" class="flex max-h-[min(9rem,24dvh)] shrink-0 flex-wrap gap-1 overflow-y-auto rounded-box border border-base-content/10 p-2">
        <button v-for="name in keywordSources.keys()" :key="name" type="button"
          class="rounded-box border px-2 py-1 text-sm cursor-pointer disabled:cursor-default"
          :class="!excludedKeywords.has(name)
            ? 'border-blue-700 bg-blue-700 text-white hover:bg-blue-800'
            : 'border-base-content/20 bg-transparent text-base-content hover:border-base-content/50'"
          :aria-pressed="!excludedKeywords.has(name)" :disabled="isApplyingTags"
          @click="toggleKeyword(name)">{{ name }}</button>
      </div>
      <p v-if="keywordErrors.length" role="alert" class="text-error">
        {{ $t('tag.keyword_analysis_failed', { count: keywordErrors.length }) }} {{ keywordErrors[0] }}
      </p>
      <p v-else-if="!generating && processedPhotos && !keywordSources.size" role="status">
        {{ $t('tag.no_keyword_matches') }}
      </p>
      <p v-if="keywordSaveFailed" role="alert" class="text-error">{{ $t('tag.keyword_save_failed') }}</p>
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
      </div>
      <div
        ref="tagListContainer"
        class="relative min-h-24 flex-1 rounded-box overflow-hidden bg-base-100/30 border border-base-content/10"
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
        :disabled="!canEditTags || editor !== null || (generating && !hasKeywordChoices)"
        @click="clickOk"
      >
        {{ $t(generating ? "tag.save_ready_tags" : hasKeywordChoices ? "tag.save_selected_tags" : "msgbox.ok") }}
      </button>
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
} from "@/common/api";
import {
  IconTagAdd,
  IconTag,
  IconRight,
  IconFilter,
  IconHistory,
} from "@/common/icons";
import {
  tagRows,
  subtreeIds,
  tagBreadcrumbSegments,
  formatTagBreadcrumb,
  isValidTagName,
  type LibraryTag,
} from "@/common/tagTree";
import { invoke } from "@tauri-apps/api/core";
import { SMART_TAG_CATEGORIES } from "@/common/smartTags";
import { config, libConfig } from "@/common/config";
import { useUIStore } from "@/stores/uiStore";
import TagNameInput from "./TagNameInput.vue";
import ModalDialog from "./ModalDialog.vue";
import { formatSelectionDialogHeader } from "@/common/utils";
import VirtualScroll from "./VirtualScroll.vue";

const props = defineProps({
  fileIds: { type: Array as () => number[], default: () => [] },
  photo: Boolean,
  batchPhotoIds: { type: Array as () => number[], default: () => [] },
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
const catalogLoadFailed = ref(false);
const selectionLoadFailed = ref(false);
const tagLoadFailed = computed(
  () => catalogLoadFailed.value || selectionLoadFailed.value,
);
const canEditTags = computed(
  () =>
    dialogLibraryId === libConfig._libraryId &&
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
const generating = ref(false);
const processedPhotos = ref(0);
const keywordErrors = ref<string[]>([]);
const keywordSources = ref(new Map<string, Set<number>>());
const excludedKeywords = ref(new Set<string>());
const hasKeywordChoices = computed(() => keywordSources.value.size > excludedKeywords.value.size);
const stopAfterPhoto = ref(false);
const keywordSaveFailed = ref(false);

function toggleKeyword(name: string) {
  if (!excludedKeywords.value.delete(name)) excludedKeywords.value.add(name);
}

function getKeywordsByFile() {
  const byFile = new Map<number, string[]>();
  for (const [name, ids] of keywordSources.value) {
    if (excludedKeywords.value.has(name)) continue;
    for (const id of ids) {
      const names = byFile.get(id) ?? [];
      names.push(name);
      byFile.set(id, names);
    }
  }
  return byFile;
}

let keywordRequest = 0;
function clearKeywords() {
  keywordRequest++;
  generating.value = false;
  processedPhotos.value = 0;
  keywordErrors.value = [];
  keywordSources.value.clear();
  excludedKeywords.value.clear();
  stopAfterPhoto.value = false;
  keywordSaveFailed.value = false;
}
watch(() => [libConfig._libraryId, ...props.fileIds], clearKeywords, { flush: "sync" });

async function generateKeywords() {
  clearKeywords();
  const request = keywordRequest;
  generating.value = true;
  const libraryId = libConfig._libraryId;
  const active = () => !disposed && request === keywordRequest;
  const threshold = config.smartTagSearchThreshold;
  const subjects = SMART_TAG_CATEGORIES.flatMap(group => group.items.map(item => ({
    name: item.id, prompt: item.prompt, threshold: item.threshold ?? threshold,
  })));
  for (const name of ["flower", "tree", "mountain", "lake", "beach", "waterfall", "bird",
    "butterfly", "dog", "cat", "bridge", "boat", "train", "airplane", "snow", "sunset"]) {
    subjects.push({ name, prompt: `a photograph of ${name}`, threshold });
  }
  const suggest = (fileId: number) => invoke<string[]>("generate_keywords", { libraryId, fileId, subjects });
  const ids = props.batchPhotoIds.length ? props.batchPhotoIds : [props.fileIds[0]];
  try {
    for (const fileId of ids) {
      if (!active() || stopAfterPhoto.value) break;
      try {
        const names = await suggest(fileId);
        if (!active()) break;
        for (const name of names) {
          const files = keywordSources.value.get(name) ?? new Set<number>();
          files.add(fileId);
          keywordSources.value.set(name, files);
        }
      } catch (cause) {
        if (!active()) break;
        keywordErrors.value.push(String(cause));
      }
      processedPhotos.value++;
    }
  } finally {
    if (active()) generating.value = false;
  }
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
  if (!canEditTags.value || editor.value || (generating.value && !hasKeywordChoices.value)) return;
  if (generating.value) {
    keywordRequest++;
    generating.value = false;
  }
  keywordSaveFailed.value = false;
  const keywordsByFile = getKeywordsByFile();
  const includesKeywords = keywordsByFile.size > 0;
  const add = Array.from(tagChanges.value)
    .filter(([, action]) => action === "add")
    .map(([id]) => id);
  const remove = Array.from(tagChanges.value)
    .filter(([, action]) => action === "remove")
    .map(([id]) => id);
  if (!add.length && !remove.length && !includesKeywords) {
    emit("cancel");
    return;
  }
  isApplyingTags.value = true;
  const library = libConfig._libraryId;
  const tagId = Number(libConfig.tag.id);
  const filter = libConfig.tag.multi ? {
    ids: [...libConfig.tag.selectedIds].map(Number), any: Boolean(libConfig.tag.matchAny),
    branches: libConfig.tag.selectedIds.map(id => [...subtreeIds(allTags.value, Number(id))]),
  } : undefined;
  const branch = add.length === 0 && remove.length > 0 && allTags.value.some(tag => tag.id === tagId)
    ? subtreeIds(allTags.value, tagId) : null;
  try {
    const targets = add.length || remove.length ? props.fileIds : [...keywordsByFile.keys()];
    const result = await applyTagsToFiles(targets, add, remove, { libraryId: library, keywordsByFile: Object.fromEntries(keywordsByFile) });
    if (library !== libConfig._libraryId || disposed) return;
    if (result !== null) {
      recordRecentAssignedTags(add);
      emit("ok", result, !includesKeywords && add.length === 0 && remove.length > 0 && (filter || branch)
        ? { library, tagId, branch: branch ?? new Set<number>(), filter } : null);
    } else {
      keywordSaveFailed.value = true;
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
