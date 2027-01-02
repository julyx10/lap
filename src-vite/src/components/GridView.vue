<template>
  <div
    ref="containerRef"
    class="w-full h-full"
    :class="[spacing.padding, {
      'pointer-events-none': uiStore.inputStack.length > 0,
    }]"
    @wheel="onWheel"
    @dragstart.capture.prevent
  >
    <VirtualScroll
      v-if="fileList.length > 0"
      ref="scroller"
      class="w-full h-full no-scrollbar"
      :class="{
        'pt-12': !isFilmstripView,
        'pb-8': !isFilmstripView && config.settings.showStatusBar,
        'pb-1': !isFilmstripView && !config.settings.showStatusBar,
      }"
      :items="renderItems"
      :direction="isFilmstripView && config.settings.grid.previewPosition < 2 ? 'horizontal' : 'vertical'"
      :grid-items="isFilmstripView ? 1 : columnCount"
      :item-size="isFilmstripView ? (config.settings.grid.previewPosition < 2 ? filmStripItemSize : itemHeight) : itemHeight"
      :item-secondary-size="!isFilmstripView ? itemWidth : (config.settings.grid.previewPosition >= 2 ? itemWidth : undefined)"
      :key="`${isFilmstripView}`"
      :geometry="virtualScrollGeometry"
      :content-height="virtualScrollContentHeight"
      :transition="isLayoutTransitioning"
      key-field="id"
      :emit-update="true"
      :buffer="4"
      v-slot="{ item, index }"
      @update="onUpdate"
      @scroll="onScroll"
    >
      <div
        v-if="isGroupRow(item)"
        class="w-full h-full flex items-center"
      >
        <div class="w-full h-8 px-1 flex items-center text-base-content/70 select-none bg-base-200/30 rounded-box">
          <div class="group flex items-center gap-1">
            <div
              class="flex shrink-0 items-center overflow-hidden transition-all duration-100 ease-out"
              :class="selectMode
                ? 'w-4 mr-1 opacity-100'
                : 'w-0 mr-0 opacity-0 group-hover:w-4 group-hover:mr-1 group-hover:opacity-100'"
            >
              <span v-if="isGroupSelectionLoading(item)" class="loading loading-spinner loading-xs text-primary"></span>
              <input
                v-else
                type="checkbox"
                class="checkbox checkbox-xs border-base-content/30 hover:border-base-content/70"
                :checked="getGroupSelectionState(item).checked"
                :indeterminate.prop="getGroupSelectionState(item).indeterminate"
                @change="(event) => $emit('group-select-toggled', item, (event.target as HTMLInputElement).checked)"
              />
            </div>
            <component :is="getGroupIcon(item)" class="w-4 h-4 shrink-0 text-base-content/70" />
            <Breadcrumb
              v-if="isFolderPathGroup()"
              :items="getFolderGroupBreadcrumbItems(item)"
              disabled
              class="min-w-0 flex-1 overflow-hidden"
            />
            <span v-else class="min-w-0 truncate text-sm text-base-content/70">{{ item.label }}</span>
          </div>
          <span class="ml-auto badge badge-xs shrink-0 text-xs text-base-content/50">
            {{ item.countLabel || Number(item.count || 0).toLocaleString() }}
          </span>
        </div>
      </div>
      <div
        v-else
        class="w-full h-full flex items-center justify-center overflow-hidden"
        :class="[
          { 'opacity-50': draggedFileIds.has(Number(getFileItem(item)?.id)) },
          !isGeometryGridStyle(config.settings.grid.style) && (!isFilmstripView || !isVerticalFilmstrip) ? spacing.x : '',
          !isGeometryGridStyle(config.settings.grid.style) && (!isFilmstripView || isVerticalFilmstrip) ? spacing.y : '',
        ]"
        @pointerdown="onItemPointerDown($event, getFileIndex(item, index), getFileItem(item))"
      >
        <Thumbnail
          v-if="getFileItem(item) && !getFileItem(item).isPlaceholder"
          :key="getThumbnailKey(item, index)"
          :id="'item-' + getFileIndex(item, index)"
          :file="getFileItem(item)"
          @open-sequence="emit('open-sequence', $event)"
          :card-labels="cardLabels.get(Number(getFileItem(item).id))"
          :is-selected="selectMode ? Boolean(getFileItem(item).isSelected) : getFileIndex(item, index) === selectedItemIndex"
          :is-active="getFileIndex(item, index) === selectedItemIndex"
          :select-mode="selectMode"
          :query-source="querySource"
          :in-collection="inCollection"
          :dedup-status="dedupStatuses[Number(getFileItem(item).id)]"
          :grid-size="gridSize"
          @clicked="(modifiers) => $emit('item-clicked', getFileIndex(item, index), modifiers)"
          @dblclicked="(modifiers) => $emit('item-dblclicked', getFileIndex(item, index), modifiers)"
          @preview="$emit('item-preview', getFileIndex(item, index))"
          @select-toggled="(shiftKey) => $emit('item-select-toggled', getFileIndex(item, index), shiftKey)"
          @action="(actionName) => $emit('item-action', { action: actionName, index: getFileIndex(item, index) })"
          @selection-context-menu="(event) => $emit('selection-context-menu', getFileIndex(item, index), event)"
        />
        <div
          v-else
          class="grid-placeholder-delayed border-2 border-transparent flex flex-col items-center pointer-events-none select-none"
          :class="[
            placeholderCornerClass,
            config.settings.grid.style === 0
              ? (isCardFlowMode ? 'p-1 w-full h-full' : 'p-1 w-fit h-fit')
              : 'w-full h-full',
          ]"
          aria-hidden="true"
        >
          <div
            class="flex items-center justify-center overflow-hidden bg-base-100/70"
            :class="[placeholderCornerClass, { 'w-full flex-1 min-h-0': isCardFlowMode }]"
            :style="isCardFlowMode ? undefined : placeholderBoxStyle"
          >
            <IconPhoto class="size-8 text-base-content/20" />
          </div>
          <div
            v-if="config.settings.grid.style === 0 && cardMetrics.labelHeight > 0"
            class="w-full shrink-0"
            :style="{ height: `${cardMetrics.labelHeight}px` }"
          ></div>
        </div>
      </div>
    </VirtualScroll>
    <!-- Empty State / Loading -->
    <div v-if="fileList.length === 0" class="absolute inset-0 flex flex-col items-center justify-center">
      <div class="text-base-content/50 flex flex-col items-center gap-2 text-center px-4">
        <Transition name="fade" appear>
          <div v-if="showDelayedLoading" class="flex flex-col items-center gap-2">
            <span class="loading loading-dots loading-lg text-primary"></span>
            <span>{{ $t('tooltip.loading') }}</span>
          </div>
        </Transition>
        <div v-if="contentReady" class="flex flex-col items-center gap-2">
          <IconSearch class="w-8 h-8" />
          <span class="text-sm">{{ emptyMessage }}</span>
          <span class="text-xs">{{ emptyHint }}</span>
        </div>
      </div>
    </div>

  </div>

</template>

<script setup lang="ts">

import { watch, ref, onMounted, onBeforeUnmount, computed, nextTick, toRaw, shallowReactive } from 'vue';
import { useI18n } from 'vue-i18n';
import { useUIStore } from '@/stores/uiStore';
import { config, libConfig } from '@/common/config';
import { listen } from '@tauri-apps/api/event';
import { getCardLabels } from '@/common/api';
import { thumbnailProfile } from '@/common/thumbnailProfiles';
import Thumbnail from '@/components/Thumbnail.vue';
import VirtualScroll from '@/components/VirtualScroll.vue';
import { GROUP, GROUP_HEADER_HEIGHT, GRID_LABEL, type CardLabels } from '@/common/constants';
import { pickViewportAnchorFileId } from '@/common/viewportAnchor';
import {
  calculateJustifiedLayout,
  calculateLinearRowLayout,
  calculateLinearColumnLayout,
  calculateMasonryLayout,
  calculateCardFlowLayout,
  calculateLinearCardRowLayout,
  calculateLinearCardColumnLayout,
  type Geometry,
} from '@/common/layout';
import { thumbnailSpacing, cardItemMetrics } from '@/common/thumbnailSpacing';
import { buildFolderBreadcrumbs, formatFolderBreadcrumb, isWithinRootPath, getDisplayGeometry } from '@/common/utils';
import Breadcrumb from '@/components/Breadcrumb.vue';
import {
  IconCalendarDay,
  IconCalendarMonth,
  IconCamera,
  IconCameraAperture,
  IconFile,
  IconFiles,
  IconFlag,
  IconFlagFilled,
  IconFlagOff,
  IconFolder,
  IconLocation,
  IconPhoto,
  IconSearch,
  IconStarFilled,
  IconVideo,
} from '@/common/icons';

const props = withDefaults(defineProps<{
  selectedItemIndex: number;
  fileList: any[];
  timelineData?: any[];
  sortType?: number;
  selectMode?: boolean;
  contentReady?: boolean;
  emptyMessage?: string;
  emptyHint?: string;
  layoutVersion?: number;
  groupBy?: number;
  groupSelectedCounts?: Record<string, number>;
  groupSelectionLoading?: Record<string, boolean>;
  folderGroupRoots?: Array<{ path: string; name?: string }>;
  querySource?: string;
  inCollection?: boolean;
  dedupStatuses?: Record<number, 'keep' | 'dup'>;
  draggedFileIds?: Set<number>;
  gridSize: number;
  selectionScrollSuppressed?: boolean;
  layoutSuspended?: boolean;
}>(), {
  selectedItemIndex: -1,
  timelineData: () => [],
  sortType: 0,
  selectMode: false,
  contentReady: false,
  emptyMessage: '',
  emptyHint: '',
  layoutVersion: 0,
  groupBy: 0,
  groupSelectedCounts: () => ({}),
  groupSelectionLoading: () => ({}),
  folderGroupRoots: () => [],
  querySource: '',
  inCollection: false,
  dedupStatuses: () => ({}),
  draggedFileIds: () => new Set<number>(),
  gridSize: 120,
  selectionScrollSuppressed: false,
});

const emit = defineEmits([
  'open-sequence',
  'item-clicked',
  'item-dblclicked',
  'item-preview',
  'item-select-toggled',
  'item-action',
  'selection-context-menu',
  'date-group-select',
  'group-select-toggled',
  'request-scroll',
  'visible-range-update',
  'scroll',
  'layout-update',
  'grid-size-change',
  'item-drag-start',
  'item-drag',
  'item-drag-end',
]);

const uiStore = useUIStore();
const { locale, messages } = useI18n();
const localeMsg = computed(() => messages.value[locale.value] as any);
const containerRef = ref<HTMLElement | null>(null);
const scroller = ref<any>(null);
const columnCount = ref(4);
const containerWidth = ref(0);

const groupHeaderHeight = computed(() => GROUP_HEADER_HEIGHT * Number(config.settings.scale || 1));
let pendingPointerDrag: {
  pointerId: number;
  index: number;
  startX: number;
  startY: number;
  hotspotXRatio: number;
  hotspotYRatio: number;
  active: boolean;
} | null = null;

function clearPointerDragListeners() {
  document.removeEventListener('pointermove', onDocumentPointerMove, true);
  document.removeEventListener('pointerup', onDocumentPointerUp, true);
  document.removeEventListener('pointercancel', onDocumentPointerUp, true);
}

function onItemPointerDown(event: PointerEvent, index: number, file: any) {
  if (index < 0) return;
  const target = event.target as HTMLElement;
  if (
    event.button !== 0
    || event.pointerType === 'touch'
    || target.closest('button, input, a, [role="button"]')
    || !file
    || file.isPlaceholder
  ) return;
  const itemElement = document.getElementById(`item-${index}`);
  const itemRect = itemElement?.getBoundingClientRect();
  pendingPointerDrag = {
    pointerId: event.pointerId,
    index,
    startX: event.clientX,
    startY: event.clientY,
    hotspotXRatio: itemRect?.width
      ? Math.max(0, Math.min(1, (event.clientX - itemRect.left) / itemRect.width))
      : 0.5,
    hotspotYRatio: itemRect?.height
      ? Math.max(0, Math.min(1, (event.clientY - itemRect.top) / itemRect.height))
      : 0.5,
    active: false,
  };
  document.addEventListener('pointermove', onDocumentPointerMove, true);
  document.addEventListener('pointerup', onDocumentPointerUp, true);
  document.addEventListener('pointercancel', onDocumentPointerUp, true);
}

function onDocumentPointerMove(event: PointerEvent) {
  const drag = pendingPointerDrag;
  if (!drag || event.pointerId !== drag.pointerId) return;
  if (!drag.active) {
    if (Math.hypot(event.clientX - drag.startX, event.clientY - drag.startY) < 6) return;
    drag.active = true;
    document.documentElement.style.userSelect = 'none';
    document.documentElement.style.webkitUserSelect = 'none';
    emit('item-drag-start', {
      event,
      index: drag.index,
      hotspotXRatio: drag.hotspotXRatio,
      hotspotYRatio: drag.hotspotYRatio,
    });
  }
  event.preventDefault();
  emit('item-drag', event);
}

function cancelPointerDrag() {
  pendingPointerDrag = null;
  document.documentElement.style.userSelect = '';
  document.documentElement.style.webkitUserSelect = '';
  clearPointerDragListeners();
}

function onDocumentPointerUp(event: PointerEvent) {
  const drag = pendingPointerDrag;
  if (!drag || event.pointerId !== drag.pointerId) return;
  if (drag.active) {
    event.preventDefault();
    event.stopPropagation();
    emit('item-drag-end', event);
  }
  pendingPointerDrag = null;
  document.documentElement.style.userSelect = '';
  document.documentElement.style.webkitUserSelect = '';
  clearPointerDragListeners();
}

const isCardFlowMode = computed(() => config.settings.grid.style === 0 && config.settings.grid.cardLayout === 'flow');

function isGeometryGridStyle(style: number) {
  return style === 2 || style === 3 || (style === 0 && config.settings.grid.cardLayout === 'flow');
}

const cardFlowOptions = computed(() => {
  const scale = Number(config.settings.scale || 1);
  return {
    chromeX: cardMetrics.value.paddingAndBorder,
    chromeY: cardMetrics.value.paddingAndBorder + cardMetrics.value.labelHeight,
    minImageWidth: Math.max(76 * scale, props.gridSize * 0.42),
  };
});

const cardFlowSpacing = computed(() => {
  const scale = Number(config.settings.scale || 1);
  return Math.max(Math.round(4 * scale), spacing.value.pixels);
});

const isFilmstripView = computed(() => config.settings.grid.viewMode === 'filmstrip');
const spacing = computed(() => thumbnailSpacing(config.settings.grid.spacing, config.settings.scale));
const renderItems = computed(() => props.fileList);
const labelRange = ref({ start: 0, end: 0 });
const needsTagLabels = computed(() => config.settings.grid.style === 0 &&
  [config.settings.grid.labelPrimary, config.settings.grid.labelSecondary].includes(GRID_LABEL.TAGS));
const needsPeopleLabels = computed(() => config.settings.grid.style === 0 &&
  [config.settings.grid.labelPrimary, config.settings.grid.labelSecondary].includes(GRID_LABEL.PEOPLE));
const visibleLabelIds = computed(() => {
  if (!needsTagLabels.value && !needsPeopleLabels.value) return [];
  const { start, end } = labelRange.value;
  return [...new Set(renderItems.value.slice(start, end).flatMap(item => {
    const file = getFileItem(item);
    const id = Number(file?.id);
    return !file?.isPlaceholder && id > 0 ? [id] : [];
  }))];
});
const cardLabels = shallowReactive(new Map<number, CardLabels>());
const labelRevision = ref(0);
let labelRequest: Promise<Record<number, CardLabels>> | undefined;

watch([visibleLabelIds, () => libConfig._libraryId, needsTagLabels, needsPeopleLabels, labelRevision],
  ([visible, library, tags, people, revision], [, oldLibrary, oldTags, oldPeople, oldRevision], onCleanup) => {
    if (library !== oldLibrary || tags !== oldTags || people !== oldPeople || revision !== oldRevision) cardLabels.clear();
    // Keep only the current viewport's labels, reusing overlapping items when scrolling.
    const visibleIds = new Set(visible);
    for (const id of cardLabels.keys()) {
      if (!visibleIds.has(id)) cardLabels.delete(id);
    }
    const missing = visible.filter(id => !cardLabels.has(id));
    if (!missing.length) return;

    let cancelled = false;
    const timer = setTimeout(async () => {
      await labelRequest?.catch(() => {});
      if (cancelled) return;
      try {
        labelRequest = getCardLabels(library, missing, tags, people);
        const result = await labelRequest;
        if (!cancelled) {
          for (const id of missing) cardLabels.set(id, result[id]);
        }
      } catch (error) {
        console.error('Failed to load card labels:', error);
      } finally {
        labelRequest = undefined;
      }
    }, 40);
    onCleanup(() => {
      cancelled = true;
      clearTimeout(timer);
    });
  });

watch([needsTagLabels, needsPeopleLabels], ([tags, people], _, onCleanup) => {
  const events = [...(tags ? ['tags-changed'] : []), ...(people ? ['people-changed', 'face_index_finished'] : [])];
  for (const event of events) {
    let cancelled = false;
    const listener = listen<{ library?: string }>(event, ({ payload }) => {
      if (!cancelled && (!payload?.library || payload.library === libConfig._libraryId)) labelRevision.value++;
    });
    onCleanup(() => {
      cancelled = true;
      void listener.then(unlisten => unlisten());
    });
  }
}, { immediate: true });
const hasGroupRows = computed(() =>
  !isFilmstripView.value &&
  (Number(props.groupBy || 0) > 0 || isGroupRow(renderItems.value[0]))
);

function getLayoutItems(): any[] {
  const items = renderItems.value;
  void props.layoutVersion;
  // Creating the iterator tracks item replacements without reading the array.
  void items[Symbol.iterator]();
  return toRaw(items);
}

function getGeometryItems(): any[] {
  const items = getLayoutItems();
  return items.some(item => item?.edit_dimensions || item?.paired_edit_dimensions)
    ? items.map(getDisplayGeometry) : items;
}

const fileIndexToRowIndex = computed(() => {
  const map = new Map<number, number>();
  if (!hasGroupRows.value) return map;
  getLayoutItems().forEach((item, rowIndex) => {
    if (!isGroupRow(item)) {
      const fileIndex = getFileIndex(item, rowIndex);
      if (fileIndex >= 0) map.set(fileIndex, rowIndex);
    }
  });
  return map;
});
const rowIndexToFileIndex = computed(() => {
  const map = new Map<number, number>();
  if (!hasGroupRows.value) return map;
  getLayoutItems().forEach((item, rowIndex) => {
    if (!isGroupRow(item)) {
      const fileIndex = getFileIndex(item, rowIndex);
      if (fileIndex >= 0) map.set(rowIndex, fileIndex);
    }
  });
  return map;
});

const groupedLayoutGeometryResult = computed(() => {
  if (!hasGroupRows.value || renderItems.value.length === 0 || containerWidth.value <= 0) {
    return { boxes: [], contentSize: 0 };
  }

  const { style } = config.settings.grid;
  const size = props.gridSize;
  const items = getLayoutItems();
  const boxes: Geometry[] = new Array(items.length);

  if (!isGeometryGridStyle(style)) {
    let y = 0;
    let col = 0;

    items.forEach((item, rowIndex) => {
      if (isGroupRow(item)) {
        if (col > 0) {
          y += itemHeight.value;
          col = 0;
        }
        boxes[rowIndex] = { x: 0, y, width: containerWidth.value, height: groupHeaderHeight.value };
        y += groupHeaderHeight.value;
        return;
      }

      boxes[rowIndex] = {
        x: col * itemWidth.value,
        y,
        width: itemWidth.value,
        height: itemHeight.value,
      };
      col += 1;
      if (col >= columnCount.value) {
        y += itemHeight.value;
        col = 0;
      }
    });

    if (col > 0) y += itemHeight.value;
    return { boxes, contentSize: y };
  }

  let y = 0;
  let groupFiles: any[] = [];
  let groupRowIndices: number[] = [];

  const flushGroup = () => {
    if (groupFiles.length === 0) return;
    const result = style === 0
      ? calculateCardFlowLayout(groupFiles, containerWidth.value, size, cardFlowSpacing.value, cardFlowOptions.value)
      : style === 3
        ? calculateMasonryLayout(groupFiles, containerWidth.value, size + spacing.value.pixels, spacing.value.pixels)
        : calculateJustifiedLayout(groupFiles, containerWidth.value, size, spacing.value.pixels);
    result.boxes.forEach((box, index) => {
      boxes[groupRowIndices[index]] = {
        ...box,
        y: box.y + y,
      };
    });
    y += result.containerHeight;
    groupFiles = [];
    groupRowIndices = [];
  };

  items.forEach((item, rowIndex) => {
    if (isGroupRow(item)) {
      flushGroup();
      boxes[rowIndex] = { x: 0, y, width: containerWidth.value, height: groupHeaderHeight.value };
      y += groupHeaderHeight.value;
      return;
    }
    groupFiles.push(getDisplayGeometry(getFileItem(item)));
    groupRowIndices.push(rowIndex);
  });
  flushGroup();

  return { boxes, contentSize: y };
});

const layoutGeometryResult = computed(previous => {
  if (props.layoutSuspended) return previous ?? { boxes: [], contentSize: 0 };
  if (props.fileList.length === 0) {
    return { boxes: [], contentSize: 0 };
  }

  const { style } = config.settings.grid;
  const size = props.gridSize;

  if (hasGroupRows.value) {
    return groupedLayoutGeometryResult.value;
  }

  if (isFilmstripView.value) {
    if (isGeometryGridStyle(style)) {
      const isVertical = config.settings.grid.previewPosition >= 2;
      if (isCardFlowMode.value) {
        if (isVertical) {
          if (containerWidth.value <= 0) return { boxes: [], contentSize: 0 };
          const result = calculateLinearCardColumnLayout(getGeometryItems(), containerWidth.value, cardFlowSpacing.value, cardFlowOptions.value);
          return { boxes: result.boxes, contentSize: result.containerHeight };
        }
        const result = calculateLinearCardRowLayout(getGeometryItems(), size, cardFlowSpacing.value, cardFlowOptions.value);
        return { boxes: result.boxes, contentSize: result.containerWidth };
      }
      if (isVertical) {
        if (containerWidth.value <= 0) return { boxes: [], contentSize: 0 };
        const result = calculateLinearColumnLayout(getGeometryItems(), containerWidth.value, spacing.value.pixels);
        return { boxes: result.boxes, contentSize: result.containerHeight };
      }
      const result = calculateLinearRowLayout(getGeometryItems(), size, spacing.value.pixels);
      return { boxes: result.boxes, contentSize: result.containerWidth };
    }
  } else {
    if (isCardFlowMode.value && containerWidth.value > 0) {
      const result = calculateCardFlowLayout(getGeometryItems(), containerWidth.value, size, cardFlowSpacing.value, cardFlowOptions.value);
      return { boxes: result.boxes, contentSize: result.containerHeight };
    }
    if (style === 2 && containerWidth.value > 0) {
      const result = calculateJustifiedLayout(getGeometryItems(), containerWidth.value, size, spacing.value.pixels);
      return { boxes: result.boxes, contentSize: result.containerHeight };
    }
    else if (style === 3 && containerWidth.value > 0) {
      const result = calculateMasonryLayout(getGeometryItems(), containerWidth.value, size + spacing.value.pixels, spacing.value.pixels);
      return { boxes: result.boxes, contentSize: result.containerHeight };
    }
  }
  return { boxes: [], contentSize: 0 };
});

const layoutGeometry = computed(() => layoutGeometryResult.value.boxes);
const layoutContentHeight = computed(() => layoutGeometryResult.value.contentSize);
const usesGeometryLayout = computed(() =>
  hasGroupRows.value ||
  isGeometryGridStyle(config.settings.grid.style)
);
const virtualScrollGeometry = computed(() =>
  usesGeometryLayout.value ? layoutGeometry.value : undefined
);
const virtualScrollContentHeight = computed(() =>
  usesGeometryLayout.value ? layoutContentHeight.value : undefined
);
const isLayoutTransitioning = ref(false);
const startGridSize = ref(0);
let layoutTransitionTimer: ReturnType<typeof setTimeout> | null = null;
let layoutAnchorVersion = 0;
let isInitialLayout = true;

const gap = 8; // Gap between items
const isVerticalFilmstrip = computed(() => isFilmstripView.value && config.settings.grid.previewPosition >= 2);
const spacingX = computed(() => isVerticalFilmstrip.value ? 0 : spacing.value.pixels);
const spacingY = computed(() => isFilmstripView.value && !isVerticalFilmstrip.value ? 0 : spacing.value.pixels);
const cardMetrics = computed(() => cardItemMetrics(config.settings.scale,
  config.settings.grid.labelPrimary > 0, config.settings.grid.labelSecondary > 0, config.settings.grid.spacing));
const placeholderCornerClass = computed(() => (
  config.settings.grid.thumbnailCorners === 1 ? 'rounded-none' : 'rounded-box'
));
const placeholderBoxStyle = computed(() => {
  const { style } = config.settings.grid;
  const size = props.gridSize;
  if (style === 0) return { width: `${size}px`, height: `${size}px` };
  if (style === 1) return { width: '100%', height: `${size}px` };
  return { width: '100%', height: '100%' };
});

// item width and height(including gap)
const itemWidth = computed(() => {
  const { style } = config.settings.grid;
  const size = props.gridSize;
  if (isVerticalFilmstrip.value && containerWidth.value > 0) {
    return containerWidth.value;
  }
  if (style === 0) return size + cardMetrics.value.frame + spacingX.value;
  return size + spacingX.value;
});

const itemHeight = computed(() => {
  const { style } = config.settings.grid;
  const size = props.gridSize;
  
  if (style === 0) {
    const { frame, labelHeight, paddingAndBorder } = cardMetrics.value;
    
    if (isVerticalFilmstrip.value && containerWidth.value > 0) {
      return containerWidth.value + paddingAndBorder + labelHeight + spacingY.value;
    }
    return size + frame + labelHeight + spacingY.value;
  }
  if (style === 1) return itemWidth.value - spacingX.value + gap * 0.5 + spacingY.value;
  
  if (isVerticalFilmstrip.value && containerWidth.value > 0) {
    return containerWidth.value;
  }
  return size;
});

const filmStripItemSize = computed(() => {
  return itemWidth.value;
});

let resizeObserver: ResizeObserver | null = null;
const showDelayedLoading = ref(false);
let loadingDelayTimer: ReturnType<typeof setTimeout> | null = null;

function updateColumnCount() {
  if (props.layoutSuspended) return;
  if (containerRef.value) {
    containerWidth.value = Math.max(0, containerRef.value.clientWidth - 2 * spacing.value.pixels);
    if (itemWidth.value > 0) {
      columnCount.value = Math.max(1, Math.floor(containerWidth.value / itemWidth.value));
    }
  }
}

let layoutRefreshPending = false;
function updateLayout() {
  if (props.layoutSuspended) {
    layoutRefreshPending = true;
    return;
  }
  layoutRefreshPending = false;
  updateColumnCount();
  emit('layout-update', { height: layoutContentHeight.value });
}

let refreshViewport: (() => Promise<void>) | undefined;
watch(() => props.layoutSuspended, suspended => {
  if (!suspended) {
    void refreshViewport?.();
    return;
  }
  ++layoutAnchorVersion;
  if (layoutTransitionTimer) {
    clearTimeout(layoutTransitionTimer);
    layoutTransitionTimer = null;
  }
  isLayoutTransitioning.value = false;
});

watch(() => [
  props.gridSize,
  config.settings.grid.style,
  config.settings.grid.cardLayout,
  config.settings.grid.spacing,
  config.settings.grid.labelPrimary,
  config.settings.grid.labelSecondary,
  config.settings.scale,
  isFilmstripView.value,
], async () => {
  if (isInitialLayout) {
    isInitialLayout = false;
    updateColumnCount();
    return;
  }

  const anchorVersion = ++layoutAnchorVersion;
  if (props.layoutSuspended) {
    layoutRefreshPending = true;
    return;
  }
  isLayoutTransitioning.value = true;
  updateColumnCount();

  await nextTick();
  if (anchorVersion !== layoutAnchorVersion || props.layoutSuspended) return;

  centerItem(props.selectedItemIndex);

  if (layoutTransitionTimer) clearTimeout(layoutTransitionTimer);
  layoutTransitionTimer = setTimeout(() => {
    layoutTransitionTimer = null;
    isLayoutTransitioning.value = false;
  }, 500);
});

watch(() => props.fileList, () => {
  updateLayout();
});

watch(() => props.timelineData, () => {
  updateLayout();
});

watch(() => props.layoutVersion, () => {
  updateLayout();
});

// Preserve the visual viewport anchor in Justified/Masonry when async metadata
// resolves placeholder aspect ratios above the current scroll position.
watch(layoutGeometry, (nextBoxes, prevBoxes) => {
  const el = scroller.value?.$el as HTMLElement | undefined;
  if (
    !el ||
    isFilmstripView.value ||
    !virtualScrollGeometry.value ||
    props.layoutSuspended ||
    isLayoutTransitioning.value ||
    !prevBoxes?.length ||
    prevBoxes.length !== nextBoxes.length
  ) {
    return;
  }
  const scrollTop = el.scrollTop;
  const topInset = viewportTopInset();
  if (scrollTop <= topInset) return;

  const viewportStart = scrollTop - topInset;
  let anchorIdx = -1;
  for (let i = 0; i < prevBoxes.length; i++) {
    const box = prevBoxes[i];
    if (box && box.y + box.height > viewportStart) {
      anchorIdx = i;
      break;
    }
  }
  if (anchorIdx < 0) return;

  const prevBox = prevBoxes[anchorIdx];
  const nextBox = nextBoxes[anchorIdx];
  if (!prevBox || !nextBox) return;
  const deltaY = nextBox.y - prevBox.y;
  if (Math.abs(deltaY) > 1) {
    el.scrollTop = Math.max(0, scrollTop + deltaY);
  }
}, { flush: 'post' });

watch(
  () => props.contentReady,
  (ready) => {
    if (loadingDelayTimer) {
      clearTimeout(loadingDelayTimer);
      loadingDelayTimer = null;
    }

    if (ready) {
      showDelayedLoading.value = false;
      return;
    }

    showDelayedLoading.value = false;
    loadingDelayTimer = setTimeout(() => {
      loadingDelayTimer = null;
      if (!props.contentReady) {
        showDelayedLoading.value = true;
      }
    }, 500);
  },
  { immediate: true }
);

watch(layoutContentHeight, (newHeight) => {
  emit('layout-update', { height: newHeight });
});

// While a drag-move reconciliation updates the list, the selection moves to
// the first moved item's slot — which may sit outside the viewport. That focus
// change must never drag the viewport along (issue #483: keep the scroll
// position after moving files).
watch(() => props.selectedItemIndex, (newValue) => {
  if (props.selectionScrollSuppressed) return;
  if (newValue !== -1) {
    scrollToItem(newValue);
  }
});

onMounted(() => {
  if (containerRef.value) {
    let viewportWidth = containerRef.value.clientWidth;
    let viewportHeight = containerRef.value.clientHeight;
    refreshViewport = async () => {
      if (props.layoutSuspended) return;
      const container = containerRef.value;
      if (!container) return;
      const { clientWidth, clientHeight } = container;
      const resized = viewportWidth !== clientWidth || viewportHeight !== clientHeight;
      if (!resized && !layoutRefreshPending) return;
      viewportWidth = clientWidth;
      viewportHeight = clientHeight;
      updateLayout();
      if (!resized || !clientWidth || !clientHeight) return;

      // Intended behavior: after a relayout (window resize, panel toggle) bring
      // the selected file back into view if the scroll position no longer shows it.
      await nextTick();
      const index = props.selectedItemIndex;
      if (containerRef.value !== container || props.layoutSuspended || props.selectionScrollSuppressed || index < 0) return;
      const displayIndex = fileIndexToRowIndex.value.get(index) ?? index;
      const fileId = anchorFileId(renderItems.value[displayIndex]);
      if (fileId && getVisibleAnchorFileId(index) !== fileId) {
        scrollToItem(index);
      }
    };
    resizeObserver = new ResizeObserver(refreshViewport);
    resizeObserver.observe(containerRef.value);
    updateLayout();

    // gesture events for macOS touchpad pinch
    containerRef.value.addEventListener('gesturestart', onGestureStart as any);
    containerRef.value.addEventListener('gesturechange', onGestureChange as any);
  }
  window.addEventListener('keydown', onKeyDown);
});

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKeyDown);
  clearPointerDragListeners();
  pendingPointerDrag = null;
  document.documentElement.style.userSelect = '';
  document.documentElement.style.webkitUserSelect = '';
  if (loadingDelayTimer) {
    clearTimeout(loadingDelayTimer);
    loadingDelayTimer = null;
  }
  if (layoutTransitionTimer) {
    clearTimeout(layoutTransitionTimer);
    layoutTransitionTimer = null;
  }
  if (containerRef.value) {
    containerRef.value.removeEventListener('gesturestart', onGestureStart as any);
    containerRef.value.removeEventListener('gesturechange', onGestureChange as any);
  }
  if (resizeObserver) {
    resizeObserver.disconnect();
  }
});

function onGestureStart(e: any) {
  e.preventDefault();
  startGridSize.value = props.gridSize;
}

function onGestureChange(e: any) {
  e.preventDefault();
  if (startGridSize.value > 0) {
    let newSize = Math.round(startGridSize.value * e.scale);
    const profile = thumbnailProfile(config.settings.thumbnailSize);
    newSize = Math.max(profile.minGridSize, Math.min(profile.maxGridSize, newSize));
    emit('grid-size-change', newSize);
  }
}

function onUpdate(startIndex: number, endIndex: number) {
  if (labelRange.value.start !== startIndex || labelRange.value.end !== endIndex) {
    labelRange.value = { start: startIndex, end: endIndex };
  }
  emit('visible-range-update', { startIndex, endIndex });
}

function onScroll(e: Event) {
  emit('scroll', e);
}

function onWheel(e: WheelEvent) {
  if (isFilmstripView.value && scroller.value) {
    const isHorizontal = config.settings.grid.previewPosition < 2;
    if (isHorizontal) {
      // If it's a vertical scroll (deltaY) and no horizontal scroll (deltaX),
      // translate it to horizontal scroll
      if (Math.abs(e.deltaY) > Math.abs(e.deltaX)) {
        scroller.value.$el.scrollLeft += e.deltaY;
        e.preventDefault(); // Prevent default vertical scrolling behavior if any
      }
    }
  }
}

function onKeyDown(e: KeyboardEvent) {
  // Prevent default scrolling for arrow keys and spacebar
  if (['ArrowUp', 'ArrowDown', 'Space', ' '].includes(e.key)) {
    // Allow default behavior if typing in an input
    const target = e.target as HTMLElement;
    if (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable) {
      return;
    }
    e.preventDefault();
  }
}

function scrollToItem(index: number, center = false) {
  if (!scroller.value) return;
  
  const el = scroller.value.$el;
  const displayIndex = fileIndexToRowIndex.value.get(index) ?? index;

  const renderedItem = center ? containerRef.value?.querySelector(`#item-${index}`) : null;
  if (renderedItem && !virtualScrollGeometry.value) {
    renderedItem.scrollIntoView({
      behavior: 'auto',
      block: 'center',
      inline: 'center',
    });
    return;
  }
  
  if (!isFilmstripView.value) {
    let itemTop = 0;
    let itemBottom = 0;

    if (virtualScrollGeometry.value && layoutGeometry.value[displayIndex]) {
      const box = layoutGeometry.value[displayIndex];
      itemTop = box.y;
      itemBottom = box.y + box.height;
    } else {
      // Normal Grid Logic
      const row = Math.floor(displayIndex / columnCount.value);
      itemTop = row * itemHeight.value;
      itemBottom = itemTop + itemHeight.value;
    }

    const scrollTop = el.scrollTop;
    const clientHeight = el.clientHeight;
    
    // Account for top and bottom padding (both scale with the root font size).
    const topPadding = 48 * Number(config.settings.scale || 1);
    const bottomPadding = (config.settings.showStatusBar ? 32 : 4) * Number(config.settings.scale || 1); // pb-8 = 32px, pb-1 = 4px

    if (center) {
      el.scrollTop = Math.min(
        Math.max(0, topPadding + (itemTop + itemBottom) / 2 - clientHeight / 2),
        Math.max(0, el.scrollHeight - clientHeight),
      );
      return;
    }
    
    const viewportTop = scrollTop;
    const viewportBottom = scrollTop + clientHeight - (topPadding + bottomPadding);

    // Only scroll if the item is not fully visible
    const isFullyVisible = itemTop >= viewportTop && itemBottom <= viewportBottom;
    
    if (!isFullyVisible) {
      if (itemTop < viewportTop) {
        // Item is above viewport, scroll to show it at the top
        el.scrollTop = itemTop;
      } else if (itemBottom > viewportBottom) {
        // Item is below viewport, scroll to show it at the bottom (accounting for bottom padding)
        el.scrollTop = itemBottom - clientHeight + (topPadding + bottomPadding);
      }
    }
  } else {
    // Filmstrip mode: center the item
    const isHorizontal = config.settings.grid.previewPosition < 2;
    let itemPos = 0;
    let itemSizeValue = 0;

    if (layoutGeometry.value[displayIndex]) {
      const box = layoutGeometry.value[displayIndex];
      itemPos = isHorizontal ? box.x : box.y;
      itemSizeValue = isHorizontal ? box.width : box.height;
    } else {
      const itemSizeConst = isHorizontal ? filmStripItemSize.value : itemHeight.value;
      itemPos = displayIndex * itemSizeConst;
      itemSizeValue = itemSizeConst;
    }

    const itemCenter = itemPos + itemSizeValue / 2;
    const clientSize = isHorizontal ? el.clientWidth : el.clientHeight;
    
    // Calculate target scroll to center the item
    let targetScroll = itemCenter - clientSize / 2;
    
    // Clamp to bounds
    targetScroll = Math.max(0, targetScroll);
    const maxScroll = (isHorizontal ? el.scrollWidth : el.scrollHeight) - clientSize;
    targetScroll = Math.min(targetScroll, maxScroll);
    
    el.scrollTo({
      [isHorizontal ? 'left' : 'top']: targetScroll,
      behavior: center ? 'auto' : 'smooth'
    });
  }
}

function scrollToPosition(scrollTop: number) {
  if (scroller.value && !isFilmstripView.value) {
    scroller.value.$el.scrollTop = scrollTop;
  }
}

function scrollToRowIndex(rowIndex: number) {
  const box = layoutGeometry.value[rowIndex];
  if (box) {
    scrollToPosition(box.y);
    return;
  }
  if (!scroller.value || isFilmstripView.value) return;
  const nextScrollTop = Math.max(0, rowIndex) * itemHeight.value;
  scroller.value.$el.scrollTop = nextScrollTop;
}

function getColumnCount() {
  return columnCount.value;
}

function getScrollTop() {
  return scroller.value ? scroller.value.$el.scrollTop : 0;
}

function getContainerWidth() {
  return containerWidth.value;
}

/** The scroll element's rendered metrics; the custom scrollbar maps through these. */
function getScrollMetrics() {
  const el = scroller.value?.$el as HTMLElement | undefined;
  if (!el) return null;
  return { scrollHeight: el.scrollHeight, clientHeight: el.clientHeight };
}

function anchorFileId(item: any): number {
  // Grouped layouts wrap files as { type: 'item', file, file_index }.
  const file = getFileItem(item);
  if (!file || file.isPlaceholder) return 0;
  const id = Number(file.id);
  return Number.isFinite(id) && id > 0 ? id : 0;
}

/** Padding at the top/bottom of the scroller (pt-12, pb-8/pb-1); both scale with the root font. */
function viewportTopInset() {
  return isFilmstripView.value ? 0 : 48 * Number(config.settings.scale || 1);
}

function viewportBottomInset() {
  return isFilmstripView.value ? 0 : (config.settings.showStatusBar ? 32 : 4) * Number(config.settings.scale || 1);
}

/**
 * Returns the file to remember for this view: the selected file while it is
 * visible, otherwise the first real file at the top of the viewport.
 */
function getVisibleAnchorFileId(selectedFileIndex = -1): number | null {
  const el = scroller.value?.$el as HTMLElement | undefined;
  const items = renderItems.value;
  if (!el || items.length === 0) return null;

  const filmstrip = isFilmstripView.value;
  const isHorizontal = filmstrip && config.settings.grid.previewPosition < 2;
  const clientSize = isHorizontal ? el.clientWidth : el.clientHeight;
  if (clientSize <= 0) return null;

  // Layout boxes are in content coordinates (after the top padding), while
  // scrollTop includes that padding; convert before comparing.
  const scrollOffset = isHorizontal ? el.scrollLeft : el.scrollTop;
  const viewportStart = scrollOffset - viewportTopInset();
  const viewportEnd = filmstrip
    ? scrollOffset + clientSize
    : viewportStart + Math.max(1, clientSize - viewportBottomInset());
  const useGeometry = layoutGeometry.value.length > 0
    && (filmstrip || Boolean(virtualScrollGeometry.value));
  const selectedDisplayIndex = selectedFileIndex >= 0
    ? (fileIndexToRowIndex.value.get(selectedFileIndex) ?? selectedFileIndex)
    : -1;

  return pickViewportAnchorFileId({
    items,
    fileIdOf: anchorFileId,
    selectedDisplayIndex,
    viewportStart,
    viewportEnd,
    isHorizontal,
    boxes: useGeometry ? layoutGeometry.value : null,
    masonry: useGeometry && !filmstrip && config.settings.grid.style === 3,
    columns: filmstrip ? 1 : columnCount.value,
    itemSize: isHorizontal ? filmStripItemSize.value : itemHeight.value,
  });
}

function isItemVisibleAtScrollTop(index: number, scrollTop: number) {
  const el = scroller.value?.$el;
  if (!el || isFilmstripView.value || el.clientHeight <= 0) return false;
  const displayIndex = fileIndexToRowIndex.value.get(index) ?? index;
  const box = virtualScrollGeometry.value ? layoutGeometry.value[displayIndex] : null;
  const top = box?.y ?? Math.floor(displayIndex / Math.max(1, columnCount.value)) * itemHeight.value;
  const bottom = top + (box?.height ?? itemHeight.value);
  const scroll = Math.min(scrollTop, Math.max(0, el.scrollHeight - el.clientHeight));
  const start = scroll - viewportTopInset();
  const end = start + el.clientHeight - viewportBottomInset();
  return bottom > start && top < end;
}

/** Scrolls so the item's row sits at the top of the viewport (filmstrip centers it). */
function scrollItemToTop(index: number) {
  if (!scroller.value || index < 0) return;
  if (isFilmstripView.value) {
    scrollToItem(index, true);
    return;
  }
  const displayIndex = fileIndexToRowIndex.value.get(index) ?? index;
  const box = virtualScrollGeometry.value ? layoutGeometry.value[displayIndex] : null;
  const top = box
    ? box.y
    : Math.floor(displayIndex / Math.max(1, columnCount.value)) * itemHeight.value;
  scrollToPosition(Math.max(0, top + viewportTopInset()));
}

function centerItem(index: number) {
  if (index >= 0) scrollToItem(index, true);
}

function getNextItemIndex(currentIndex: number, direction: 'up' | 'down', page = false): number {
  const pageHeight = Math.max(1, (scroller.value?.$el.clientHeight ?? 0) - viewportTopInset() - viewportBottomInset());
  const style = config.settings.grid.style;
  const supportsGeometryNavigation = hasGroupRows.value
    || style === 2
    || (!isFilmstripView.value && isGeometryGridStyle(style));
  if (!supportsGeometryNavigation || layoutGeometry.value.length === 0) {
    if (page && !hasGroupRows.value) {
      const step = Math.max(1, Math.floor(pageHeight / itemHeight.value)) * columnCount.value;
      return Math.max(0, Math.min(props.fileList.length - 1, currentIndex + (direction === 'down' ? step : -step)));
    }
    return -1;
  }

  const currentDisplayIndex = fileIndexToRowIndex.value.get(currentIndex) ?? currentIndex;

  const currentBox = layoutGeometry.value[currentDisplayIndex];
  if (!currentBox) return currentIndex;

  const centerX = currentBox.x + currentBox.width / 2;
  const currentY = currentBox.y;
  
  // Find all items in the target direction
  let candidates: { index: number; box: Geometry; diffY: number }[] = [];

  layoutGeometry.value.forEach((box, displayIndex) => {
    if (direction === 'down') {
      if (box.y > currentY + 1) { // +1 for tolerance
         const fileIndex = hasGroupRows.value
           ? rowIndexToFileIndex.value.get(displayIndex)
           : displayIndex;
         if (fileIndex !== undefined) candidates.push({ index: fileIndex, box, diffY: box.y - currentY });
      }
    } else {
      if (box.y < currentY - 1) { // -1 for tolerance
         const fileIndex = hasGroupRows.value
           ? rowIndexToFileIndex.value.get(displayIndex)
           : displayIndex;
         if (fileIndex !== undefined) candidates.push({ index: fileIndex, box, diffY: currentY - box.y });
      }
    }
  });

  if (candidates.length === 0) return currentIndex;

  // Arrow keys move one row; page keys target one viewport away.
  const targetDistance = page ? pageHeight : 0;
  const minDiffY = Math.min(...candidates.map(c => Math.abs(c.diffY - targetDistance)));
  
  // Filter candidates to only those in the closest row
  const rowCandidates = candidates.filter(c => Math.abs(Math.abs(c.diffY - targetDistance) - minDiffY) < 5); // 5px tolerance

  // Find item with closest centerX
  let closestIndex = -1;
  let minDistX = Infinity;

  rowCandidates.forEach(c => {
    const boxCenterX = c.box.x + c.box.width / 2;
    const dist = Math.abs(boxCenterX - centerX);
    if (dist < minDistX) {
      minDistX = dist;
      closestIndex = c.index;
    }
  });

  return closestIndex !== -1 ? closestIndex : currentIndex;
}

function getFileItem(item: any) {
  return isGroupRow(item) ? null : (item?.type === 'item' ? item.file : item);
}

function getFileIndex(item: any, displayIndex: number) {
  if (isGroupRow(item)) return -1;
  return Number(item?.file_index ?? displayIndex);
}

function getThumbnailKey(item: any, displayIndex: number) {
  const file = getFileItem(item);
  return `${getFileIndex(item, displayIndex)}:${file?.id || ''}`;
}

function isGroupRow(item: any) {
  return item?.type === 'group';
}

function getGroupSelectionState(item: any) {
  const groupId = String(item?.group_id || '');
  const selectedCount = Number(props.groupSelectedCounts[groupId] || 0);
  const count = Number(item?.count || 0);
  return {
    checked: count > 0 && selectedCount >= count,
    indeterminate: selectedCount > 0 && selectedCount < count,
  };
}

function isGroupSelectionLoading(item: any) {
  return Boolean(props.groupSelectionLoading[String(item?.group_id || '')]);
}

function getGroupIcon(item: any) {
  if (item?.icon) return item.icon;
  switch (Number(props.groupBy || 0)) {
    case GROUP.FOLDER:
      return IconFolder;
    case GROUP.DAY:
      return IconCalendarDay;
    case GROUP.MONTH:
    case GROUP.YEAR:
      return IconCalendarMonth;
    case GROUP.RATING:
      return IconStarFilled;
    case GROUP.CULLING:
      switch (Number(item?.group_id ?? 0)) {
        case 1:
          return IconFlagFilled;
        case 2:
          return IconFlagOff;
        default:
          return IconFlag;
      }
    case GROUP.FILE_TYPE:
      switch (item?.group_id) {
        case 'image':
        case 'raw':
          return IconPhoto;
        case 'video':
          return IconVideo;
        default:
          return IconFiles;
      }
    case GROUP.LOCATION:
      return IconLocation;
    case GROUP.CAMERA:
      return IconCamera;
    case GROUP.LENS:
      return IconCameraAperture;
    default:
      return IconFiles;
  }
}

function isFolderPathGroup() {
  return Number(props.groupBy || 0) === GROUP.FOLDER;
}

function getGroupTitleSegments(item: any) {
  const label = getFolderGroupLabel(item);
  if (!label) return [];
  if (label.includes(' > ')) {
    return label.split(' > ').map(part => part.trim()).filter(Boolean);
  }
  const normalized = label.replace(/\\/g, '/');
  return normalized.split('/').map(part => part.trim()).filter(Boolean);
}

function getFolderGroupBreadcrumbItems(item: any) {
  const folderPath = String(item?.label || '').trim();
  if (!folderPath || folderPath === 'Unknown folder') return [];

  const root = [...props.folderGroupRoots]
    .filter(root => root.path && isWithinRootPath(folderPath, root.path))
    .sort((a, b) => b.path.length - a.path.length)[0];

  if (root) {
    return buildFolderBreadcrumbs(folderPath, root.path, root.name || '');
  }

  return getGroupTitleSegments(item).map((label, index, segments) => ({
    label,
    path: segments.slice(0, index + 1).join('/'),
  }));
}

function getFolderGroupLabel(item: any) {
  const folderPath = String(item?.label || '').trim();
  if (!folderPath || folderPath === 'Unknown folder') return folderPath;

  const root = [...props.folderGroupRoots]
    .filter(root => root.path && isWithinRootPath(folderPath, root.path))
    .sort((a, b) => b.path.length - a.path.length)[0];
  if (!root) return folderPath;

  return formatFolderBreadcrumb(folderPath, root.path, root.name || '');
}

defineExpose({
  cancelPointerDrag,
  getColumnCount,
  scrollToItem,
  scrollToPosition,
  scrollToRowIndex,
  getScrollTop,
  getContainerWidth,
  getScrollMetrics,
  getVisibleAnchorFileId,
  scrollItemToTop,
  isItemVisibleAtScrollTop,
  centerItem,
  refreshLayout: updateLayout,
  getNextItemIndex
});

</script>

<style scoped>
.grid-placeholder-delayed {
  opacity: 0;
  animation: grid-placeholder-fade-in 140ms ease-out 150ms forwards;
}

@keyframes grid-placeholder-fade-in {
  from {
    opacity: 0;
  }
  to {
    opacity: 1;
  }
}
</style>
