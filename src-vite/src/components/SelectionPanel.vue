<template>
  <div class="w-full h-full rounded-box bg-base-200 flex flex-col overflow-hidden">
    <div class="my-2 px-2 flex items-center w-full shrink-0">
      <div class="min-w-0 pl-1">
        <span class="text-sm font-semibold text-primary/70">
          {{ $t('info_panel.select_title') }}
        </span>
      </div>
      <span class="ml-auto min-w-0 truncate pl-2 text-xs text-base-content/70" :title="selectionSummaryText" aria-live="polite">
        {{ selectionSummaryText }}
      </span>
      <div class="ml-1 flex shrink-0 items-center gap-1">
        <TButton
          :icon="IconClose"
          :tooltip="$t('msgbox.close')"
          :buttonSize="'small'"
          @click.stop="$emit('close')"
        />
      </div>
    </div>

    <div class="mb-2 px-2 flex-1 overflow-y-auto overflow-x-hidden flex flex-col">
      <div class="border-t border-base-content/5 px-1 py-3 space-y-3">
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
          class="min-h-20 flex items-center justify-center overflow-hidden"
        >
          <template v-if="selectedFiles.length > 0">
            <div class="grid grid-cols-[repeat(auto-fill,minmax(5rem,1fr))] gap-1.5 w-full">
              <div
                v-for="file in visibleSelectedFiles"
                :key="file.id"
                class="group/thumb relative h-20 min-w-0 overflow-hidden rounded-box border border-base-content/5 cursor-pointer"
                :title="file.name || file.file_path"
                @click="$emit('unselectFile', file.id)"
              >
                <img
                  v-if="file.thumbnail"
                  :src="file.thumbnail"
                  class="h-full w-full object-cover"
                  :style="getSelectedThumbnailStyle(file)"
                  loading="lazy"
                />
                <div v-else class="h-full w-full skeleton"></div>
                <div class="absolute inset-0 flex items-center justify-center bg-base-content/5 opacity-0 transition-opacity group-hover/thumb:opacity-100">
                  <span class="badge badge-sm badge-primary">{{ $t('info_panel.deselect') }}</span>
                </div>
              </div>
              <div
                v-if="hiddenSelectedCount > 0"
                class="flex h-20 min-w-0 items-center justify-center rounded-box border border-dashed border-base-content/20 bg-base-100/50 text-xs font-semibold text-base-content/70"
                :title="$t('toolbar.filter.select_count', { count: selectedCount.toLocaleString() })"
              >
                +{{ hiddenSelectedCount }}
              </div>
            </div>
          </template>
          <span v-else class="text-sm text-base-content/30 select-none">
            {{ $t('info_panel.select_hint') }}
          </span>
        </div>

      </div>

      <!-- Organize -->
      <div class="border-t border-base-content/5 px-1 py-4 space-y-3">
        <div class="text-[10px] uppercase tracking-widest font-bold text-base-content/30">
          {{ $t('info_panel.organize') }}
        </div>
        <FavoriteRatingControl
          :favorite="multiSelectFavorite"
          :rating="multiSelectRating"
          :culling="multiSelectCulling"
          :disabled="selectedCount === 0"
          :favorite-label="$t('info_panel.favorite_all')"
          :unfavorite-label="$t('info_panel.unfavorite_all')"
          label-class="text-base-content/30"
          inactive-rating-class="text-base-content/70"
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
          <PanelActionButton
            :icon="IconComment"
            :disabled="selectedCount === 0"
            @click="$emit('commentAll')"
          >
            {{ $t('menu.meta.comment') }}
          </PanelActionButton>
          <PanelActionButton
            :icon="IconRotate"
            :disabled="selectedCount === 0"
            @click="$emit('rotateAll')"
          >
            {{ rotateDisplayLabel }}
          </PanelActionButton>
          <template v-if="showPersonActions">
            <PanelActionButton
              :icon="IconLinkOff"
              :disabled="personActionsDisabled"
              :title="$t('person.batch.split_tip')"
              @click="$emit('splitPerson')"
            >
              {{ $t('person.batch.split') }}
            </PanelActionButton>
            <PanelActionButton
              :icon="personFacesAllLocked ? IconUnlock : IconLock"
              :disabled="personActionsDisabled"
              :title="personFacesAllLocked ? $t('person.batch.unlock_tip') : $t('person.batch.lock_tip')"
              @click="$emit('togglePersonLock')"
            >
              {{ personFacesAllLocked ? $t('person.batch.unlock') : $t('person.batch.lock') }}
            </PanelActionButton>
          </template>
        </div>
      </div>

      <!-- file actions -->
      <div class="border-t border-base-content/5 px-1 py-4 space-y-3">
        <div class="text-[10px] uppercase tracking-widest font-bold text-base-content/30">
          {{ $t('info_panel.file_actions') }}
        </div>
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

      </div>

      <!-- more actions mirrored from the multi-select context menu -->
      <div v-if="visibleMoreActions.length > 0 || querySource === 'collection'" class="border-t border-base-content/5 px-1 py-4 space-y-3">
        <div class="text-[10px] uppercase tracking-widest font-bold text-base-content/30">
          {{ $t('info_panel.more_actions') }}
        </div>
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
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { config } from '@/common/config';
import { SELECTED_THUMBNAIL_LIMIT } from '@/common/constants';
import { computed, type CSSProperties } from 'vue';
import { useI18n } from 'vue-i18n';
import { formatFileSize, formatTimestamp, isMac } from '@/common/utils';
import {
  IconSelectAll,
  IconDeselect,
  IconClose,
  IconCollection,
  IconComment,
  IconCopy,
  IconFileArrowRight,
  IconLinkOff,
  IconLock,
  IconRename,
  IconRotate,
  IconTag,
  IconTrash,
  IconUnlock,
} from '@/common/icons';
import TButton from '@/components/TButton.vue';
import FavoriteRatingControl from '@/components/FavoriteRatingControl.vue';
import PanelActionButton from '@/components/PanelActionButton.vue';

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
  // The People view: the grid is filtered by one person, so the selection is "these photos
  // of this person" and can be split off or locked in one go.
  showPersonActions: {
    type: Boolean,
    default: false,
  },
  personActionsDisabled: {
    type: Boolean,
    default: true,
  },
  personFacesAllLocked: {
    type: Boolean,
    default: false,
  },
});

const emit = defineEmits([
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
  'commentAll',
  'rotateAll',
  'splitPerson',
  'togglePersonLock',
  'removeFromCollection',
  'unselectFile',
  'moreAction',
  'moreActionMenu',
]);

const { locale, messages, t } = useI18n();
const localeMsg = computed(() => messages.value[locale.value] as any);

const visibleSelectedFiles = computed(() => props.selectedFiles.slice(0, SELECTED_THUMBNAIL_LIMIT));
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

const rotateDisplayLabel = computed(() => {
  const label = localeMsg.value.menu.meta.rotate;
  const angles = props.selectedFiles.map((file: any) => ((Number(file.rotate || 0) % 360) + 360) % 360);
  const angle = angles[0];
  return angle && angles.every(value => value === angle) ? `${label} (${angle}°)` : label;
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
