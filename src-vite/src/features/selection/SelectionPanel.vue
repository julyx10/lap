<template>
  <div class="w-full h-full rounded-box bg-panel flex flex-col overflow-hidden">
    <TPanelHeader>
      <template #title>
        <span>{{ $t('info_panel.bulk_actions') }}</span>
      </template>
      <template #actions>
        <TButton
          :icon="IconClose"
          :tooltip="$t('msgbox.close')"
          :buttonSize="'small'"
          @click.stop="$emit('close')"
        />
      </template>
    </TPanelHeader>

    <div class="mb-2 px-2 flex-1 overflow-y-auto overflow-x-hidden flex flex-col">
      <TSection>
        <TSectionHeader>
          <template #title>
            <span>{{ $t('info_panel.selected_items') }}</span>
          </template>
          <template #summary>
            <span class="text-xs t-text-secondary" :title="selectionSummaryText" aria-live="polite">
              {{ selectionSummaryText }}
            </span>
          </template>
        </TSectionHeader>
        <div class="flex flex-wrap items-center gap-1">
          <PanelActionButton
            :icon="IconSelectAll"
            :disabled="fileCount === 0"
            @click="$emit('selectAll')"
          >
            {{ $t('menu.select.all') }}
          </PanelActionButton>
          <PanelActionButton
            :icon="IconDeselect"
            :disabled="selectedCount === 0"
            @click="$emit('selectNone')"
          >
            {{ $t('menu.select.none') }}
          </PanelActionButton>
          <PanelActionButton
            :disabled="selectedCount === 0"
            @click="$emit('selectInvert')"
          >
            {{ $t('menu.select.invert') }}
          </PanelActionButton>
        </div>
        <div
          ref="thumbnailArea"
          class="min-h-20 flex items-center justify-center overflow-hidden rounded-box border border-line/10 bg-surface/30 p-1"
        >
          <template v-if="selectedFiles.length > 0">
            <div class="grid gap-1.5 w-full"
              :style="{ gridTemplateColumns: `repeat(${thumbnailColumns}, 80px)` }">
              <div
                v-for="file in visibleSelectedFiles"
                :key="file.id"
                class="group/thumb relative h-20 min-w-0 cursor-pointer overflow-hidden rounded-box border"
                :class="Number(file.id) === activeFileId
                  ? 'border-brand ring-2 ring-brand ring-inset'
                  : 'border-line/5'"
                :title="file.name || file.file_path"
                :aria-current="Number(file.id) === activeFileId ? 'true' : undefined"
                @click="$emit('focusFile', file.id)"
              >
                <img
                  v-if="file.thumbnail"
                  :src="file.thumbnail"
                  class="h-full w-full object-cover"
                  :style="getSelectedThumbnailStyle(file)"
                  loading="lazy"
                />
                <div v-else class="h-full w-full skeleton"></div>
                <IconClose
                  class="absolute right-0.5 top-0.5 size-6 p-1.5 rounded-full cursor-pointer bg-surface/30 t-text-secondary opacity-0 transition-opacity t-text-hover hover:bg-surface/70 group-hover/thumb:opacity-100 focus:opacity-100"
                  role="button"
                  tabindex="0"
                  :title="$t('info_panel.deselect')"
                  :aria-label="$t('info_panel.deselect')"
                  @click.stop="$emit('unselectFile', file.id)"
                  @keydown.enter.stop.prevent="$emit('unselectFile', file.id)"
                  @keydown.space.stop.prevent="$emit('unselectFile', file.id)"
                />
              </div>
              <div
                v-if="hiddenSelectedCount > 0"
                class="flex h-20 min-w-0 items-center justify-center rounded-box border border-dashed border-line/20 bg-surface/50 text-xs font-semibold t-text-secondary"
                :title="$t('toolbar.filter.select_count', { count: selectedCount.toLocaleString() })"
              >
                +{{ hiddenSelectedCount }}
              </div>
            </div>
          </template>
          <span v-else class="flex h-20 w-full items-center justify-center text-sm t-text-muted select-none">
            {{ $t('info_panel.select_hint') }}
          </span>
        </div>

      </TSection>

      <!-- Organize -->
      <TSection>
        <TSectionHeader>
          <template #title><h2>{{ $t('info_panel.organize') }}</h2></template>
        </TSectionHeader>
        <FavoriteRatingControl
          :favorite="multiSelectFavorite"
          :rating="multiSelectRating"
          :culling="multiSelectCulling"
          :disabled="selectedCount === 0"
          :favorite-label="$t('info_panel.favorite_all')"
          :unfavorite-label="$t('info_panel.unfavorite_all')"
          label-class="t-text-muted"
          inactive-rating-class="t-text-secondary"
          @favorite="(favorite) => $emit(favorite ? 'favoriteAll' : 'unfavoriteAll')"
          @rating="(rating) => $emit('setRatingAll', rating)"
          @culling="(cullingFlag) => $emit('setCullingAll', cullingFlag)"
        />
        <div class="flex flex-wrap items-center gap-1">
          <PanelActionButton
            :icon="IconTag"
            :disabled="selectedCount === 0"
            @click="$emit('tagAll')"
          >
            {{ $t('menu.meta.tag') }}
          </PanelActionButton>
          <PanelActionButton
            :icon="IconCollection"
            :disabled="selectedCount === 0"
            @click="$emit('addToCollection')"
          >
            {{ $t('menu.meta.collection') }}
          </PanelActionButton>
        </div>
      </TSection>

      <!-- file actions -->
      <TSection>
        <TSectionHeader>
          <template #title><h2>{{ $t('info_panel.file_actions') }}</h2></template>
        </TSectionHeader>
        <div class="flex flex-wrap items-center gap-1">
          <PanelActionButton
            :icon="IconRename"
            :disabled="selectedCount === 0 || originalsUnavailable"
            @click="$emit('rename')"
          >
            {{ $t('menu.file.rename') }}
          </PanelActionButton>
          <PanelActionButton
            :icon="IconCopy"
            :disabled="selectedCount === 0 || clipboardUnavailable"
            @click="$emit('copyToClipboard')"
          >
            {{ $t('menu.file.copy') }}
          </PanelActionButton>
          <PanelActionButton
            :icon="IconFileArrowRight"
            :disabled="selectedCount === 0 || originalsUnavailable"
            @click="$emit('moveWithinLibrary')"
          >
            {{ $t('menu.file.move_within_library') }}
          </PanelActionButton>
          <PanelActionButton
            :disabled="selectedCount === 0 || originalsUnavailable"
            @click="$emit('moveToFolder')"
          >
            {{ $t('menu.file.move_to_folder') }}
          </PanelActionButton>
          <PanelActionButton
            :disabled="selectedCount === 0 || originalsUnavailable"
            @click="$emit('copyToFolder')"
          >
            {{ $t('menu.file.copy_to_folder') }}
          </PanelActionButton>
          <PanelActionButton
            :icon="IconTrash"
            :disabled="selectedCount === 0 || originalsUnavailable"
            danger
            @click="$emit('trash')"
          >
            {{ $t(config.settings.fileDeleteBehavior === 'permanent' ? 'menu.file.delete' : 'msgbox.move_to_trash.title') }}
          </PanelActionButton>
        </div>
      </TSection>

      <!-- more actions mirrored from the multi-select context menu -->
      <TSection v-if="visibleMoreActions.length > 0 || querySource === 'collection'">
        <TSectionHeader>
          <template #title><h2>{{ $t('info_panel.more_actions') }}</h2></template>
        </TSectionHeader>
        <div class="flex flex-wrap items-center gap-1">
          <PanelActionButton
            v-for="item in visibleMoreActions"
            :key="item.label"
            :icon="item.icon"
            :disabled="selectedCount === 0 || Boolean(item.disabled)"
            @click="onMoreActionClick(item, $event)"
          >
            {{ item.label }}
          </PanelActionButton>
          <PanelActionButton
            v-if="querySource === 'collection'"
            :icon="IconCollection"
            :disabled="selectedCount === 0"
            @click="$emit('removeFromCollection')"
          >
            {{ $t('menu.file.remove_from_collection') }}
          </PanelActionButton>
        </div>
      </TSection>
    </div>
  </div>
</template>

<script setup lang="ts">
import { config } from '@/app/config';
import { computed, ref, watch, onMounted, onBeforeUnmount, type CSSProperties } from 'vue';
import { useI18n } from 'vue-i18n';
import { getLocaleMessages } from '@/shared/lib/localeMessages';
import { formatFileSize, formatTimestamp, isMac } from '@/shared/lib/utils';
import TSection from '@/components/ui/TSection.vue';
import TSectionHeader from '@/components/ui/TSectionHeader.vue';
import {
  IconSelectAll,
  IconDeselect,
  IconClose,
  IconCopy,
  IconFileArrowRight,
  IconTag,
  IconTrash,
  IconRename,
  IconCollection,
} from '@/shared/lib/icons';
import TButton from '@/components/ui/TButton.vue';
import TPanelHeader from '@/components/ui/TPanelHeader.vue';
import FavoriteRatingControl from '@/components/ui/FavoriteRatingControl.vue';
import PanelActionButton from '@/components/ui/PanelActionButton.vue';

const props = defineProps({
  selectedFiles: {
    type: Array as () => any[],
    default: () => [],
  },
  fileCount: {
    type: Number,
    default: 0,
  },
  clipboardUnavailable: { type: Boolean, default: false },
  originalsUnavailable: { type: Boolean, default: false },
  selectedCount: {
    type: Number,
    default: 0,
  },
  activeFileId: {
    type: Number,
    default: 0,
  },
  selectedSize: {
    type: Number,
    default: 0,
  },
  querySource: {
    type: String,
    default: '',
  },
  moreActions: {
    type: Array as () => any[],
    default: () => [],
  },
});

const emit = defineEmits([
  'previewCapacity',
  'close',
  'selectAll',
  'selectNone',
  'selectInvert',
  'moveWithinLibrary',
  'moveToFolder',
  'copyToFolder',
  'trash',
  'rename',
  'favoriteAll',
  'unfavoriteAll',
  'setRatingAll',
  'setCullingAll',
  'tagAll',
  'addToCollection',
  'copyToClipboard',
  'removeFromCollection',
  'unselectFile',
  'focusFile',
  'moreAction',
  'moreActionMenu',
]);

const { locale, messages, t } = useI18n();
const localeMsg = computed(() => getLocaleMessages(messages.value, locale.value));

const thumbnailArea = ref<HTMLElement | null>(null);
const thumbnailColumns = ref(1);
let thumbnailResizeObserver: ResizeObserver | null = null;
onMounted(() => {
  thumbnailResizeObserver = new ResizeObserver(([entry]) => {
    thumbnailColumns.value = Math.max(1, Math.floor((entry.contentRect.width + 6) / 86));
  });
  if (thumbnailArea.value) thumbnailResizeObserver.observe(thumbnailArea.value);
});
onBeforeUnmount(() => thumbnailResizeObserver?.disconnect());

watch(thumbnailColumns, columns => emit('previewCapacity', columns * 4), { immediate: true });

const visibleSelectedFiles = computed(() => {
  const capacity = thumbnailColumns.value * 4;
  const needsOverflow = props.selectedCount > Math.min(props.selectedFiles.length, capacity);
  return props.selectedFiles.slice(0, Math.max(0, capacity - (needsOverflow ? 1 : 0)));
});
const hiddenSelectedCount = computed(() => Math.max(0, props.selectedCount - visibleSelectedFiles.value.length));
const selectionSummaryText = computed(() => {
  if (props.selectedCount <= 0) return '';
  const countText = t('toolbar.filter.select_count', { count: props.selectedCount.toLocaleString() });
  return `${countText} · ${formatFileSize(props.selectedSize)}`;
});

function getSelectedThumbnailStyle(file: any): CSSProperties {
  return { rotate: `${Number(file?.rotate || 0)}deg` };
}

const multiSelectDateRange = computed(() => {
  if (props.selectedFiles.length === 0) return '';
  const dates = props.selectedFiles
    .map((f: any) => f.created_at)
    .filter(Boolean)
    .sort();
  if (dates.length === 0) return '';
  const first = formatTimestamp(dates[0], 'date');
  const last = formatTimestamp(dates[dates.length - 1], 'date');
  return first === last ? first : `${first} - ${last}`;
});

const multiSelectTypeBreakdown = computed(() => {
  const images = props.selectedFiles.filter((f: any) => f.file_type === 1).length;
  const videos = props.selectedFiles.filter((f: any) => f.file_type === 2).length;
  const parts = [];
  if (images > 0) parts.push(`${images} ${images === 1 ? localeMsg.value.info_panel.type_image : localeMsg.value.info_panel.type_images}`);
  if (videos > 0) parts.push(`${videos} ${videos === 1 ? localeMsg.value.info_panel.type_video : localeMsg.value.info_panel.type_videos}`);
  return parts.join(' · ');
});

const multiSelectRating = computed(() => {
  if (!props.selectedFiles.length) return 0;
  const ratings = props.selectedFiles.map((f: any) => Number(f.rating || 0));
  const first = ratings[0];
  return ratings.every((rating: number) => rating === first) ? first : null;
});

const multiSelectFavorite = computed(() => {
  if (!props.selectedFiles.length) return false;
  const favorites = props.selectedFiles.map((f: any) => Boolean(f.is_favorite));
  const first = favorites[0];
  return favorites.every((favorite: boolean) => favorite === first) ? first : null;
});

const multiSelectCulling = computed(() => {
  if (!props.selectedFiles.length) return 0;
  const cullingFlags = props.selectedFiles.map((file: any) => Number(file.culling_flag ?? file.cullingFlag ?? 0));
  const first = cullingFlags[0];
  return cullingFlags.every((cullingFlag: number) => cullingFlag === first) ? first : null;
});

const visibleMoreActions = computed(() =>
  props.moreActions.filter((item: any) => item?.label && !item.hidden && !item.hideInSelectionPanel && (item.action || item.children?.length))
);

// Items with a direct action fire immediately; submenu parents (e.g. "Open in
// external app...") hand the click to the parent so it can pop the same
// ContextMenu submenu the right-click menu uses.
function onMoreActionClick(item: any, event: MouseEvent) {
  if (item?.children?.length) emit('moreActionMenu', item, event);
  else emit('moreAction', item.action);
}

</script>
