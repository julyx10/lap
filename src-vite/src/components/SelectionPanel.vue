<template>
  <div class="w-full h-full rounded-box bg-base-200 flex flex-col overflow-hidden">
    <PanelHeader card :title="$t('info_panel.bulk_actions')">
      <template #actions>
        <TButton
          :icon="IconClose"
          :tooltip="$t('msgbox.close')"
          :buttonSize="'small'"
          @click.stop="$emit('close')"
        />
      </template>
    </PanelHeader>

    <div class="mb-2 px-2 flex-1 overflow-y-auto overflow-x-hidden flex flex-col scroll-fade-bottom">
      <section class="ui-section">
        <div class="ui-section-header">
          <span>{{ $t('info_panel.selected_items') }}</span>
          <div class="ml-auto flex items-center gap-1">
            <span class="text-xs text-base-content/70" :title="selectionSummaryText" aria-live="polite">
              {{ selectionSummaryText }}
            </span>
            <ContextMenu
              :iconMenu="IconMore"
              :smallIcon="true"
              :disabled="selectedCount === 0"
              :tooltip="$t('info_panel.more')"
              :menuItems="resolveMoreMenuItems"
              @click.stop
            />
          </div>
        </div>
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
          class="min-h-20 flex items-center justify-center overflow-hidden rounded-box border border-base-content/10 bg-base-100/30 p-1"
        >
          <template v-if="selectedFiles.length > 0">
            <div class="grid gap-1.5 w-full"
              :style="{ gridTemplateColumns: `repeat(${thumbnailColumns}, 80px)` }">
              <div
                v-for="file in visibleSelectedFiles"
                :key="file.id"
                class="group/thumb relative h-20 min-w-0 cursor-pointer overflow-hidden rounded-box border"
                :class="Number(file.id) === activeFileId
                  ? 'border-primary ring-2 ring-primary ring-inset'
                  : 'border-base-content/5'"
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
                  class="absolute right-0.5 top-0.5 size-6 p-1.5 rounded-full cursor-pointer bg-base-100/30 text-base-content/70 opacity-0 transition-opacity hover:text-base-content hover:bg-base-100/70 group-hover/thumb:opacity-100 focus:opacity-100"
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
                class="flex h-20 min-w-0 items-center justify-center rounded-box border border-dashed border-base-content/20 bg-base-100/50 text-xs font-medium text-base-content/70"
                :title="$t('toolbar.filter.select_count', { count: selectedCount.toLocaleString() })"
              >
                +{{ hiddenSelectedCount }}
              </div>
            </div>
          </template>
          <span v-else class="flex h-20 w-full items-center justify-center text-sm text-base-content/50 select-none">
            {{ $t('info_panel.select_hint') }}
          </span>
        </div>

      </section>

      <!-- Organize -->
      <section class="ui-section">
        <div class="ui-section-header">
          <h2 >{{ $t('info_panel.organize') }}</h2>
        </div>
        <FavoriteRatingControl
          :favorite="multiSelectFavorite"
          :rating="multiSelectRating"
          :culling="multiSelectCulling"
          :disabled="selectedCount === 0"
          :favorite-label="$t('info_panel.favorite_all')"
          :unfavorite-label="$t('info_panel.unfavorite_all')"
          label-class="text-base-content/50"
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
            :icon="IconCalendar"
            :disabled="selectedCount === 0"
            @click="$emit('editTakenDate')"
          >
            {{ $t('file_info.edit_taken_at') }}
          </PanelActionButton>
          <PanelActionButton
            :icon="IconLocation"
            :disabled="selectedCount === 0"
            @click="$emit('editLocation')"
          >
            {{ $t('file_info.edit_location') }}
          </PanelActionButton>
        </div>
      </section>
    </div>
  </div>
</template>

<script setup lang="ts">
import PanelHeader from '@/components/PanelHeader.vue';
import { computed, ref, watch, onMounted, onBeforeUnmount, type CSSProperties } from 'vue';
import { useI18n } from 'vue-i18n';
import { formatFileSize } from '@/common/utils';
import {
  IconSelectAll,
  IconDeselect,
  IconClose,
  IconMore,
  IconTag,
  IconCollection,
  IconCalendar,
  IconLocation,
} from '@/common/icons';
import TButton from '@/components/TButton.vue';
import ContextMenu from '@/components/ContextMenu.vue';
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
  moreMenuItems: {
    type: Function as unknown as () => (() => Promise<any[]> | any[]),
    default: null,
  },
});

const emit = defineEmits([
  'previewCapacity',
  'close',
  'selectAll',
  'selectNone',
  'selectInvert',
  'favoriteAll',
  'unfavoriteAll',
  'setRatingAll',
  'setCullingAll',
  'tagAll',
  'addToCollection',
  'editTakenDate',
  'editLocation',
  'unselectFile',
  'focusFile',
]);

const { t } = useI18n();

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

const resolveMoreMenuItems = () => (props.moreMenuItems ? props.moreMenuItems() : []);

</script>
