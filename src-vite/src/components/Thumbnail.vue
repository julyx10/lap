<template>
  <InfoTooltip
    :label="hoverInfoName || $t('file_info.preview')"
    :disabled="!config.settings.grid.hoverInfoTooltip"
    :hover-delay="500"
    :anchor="rootRef"
    placement="bottom"
  >
    <template #trigger="{ enter, leave }">
      <div
        ref="rootRef"
        v-bind="$attrs"
        :class="[
          'border-2 flex flex-col items-center cursor-pointer group',
      thumbnailCornerClass,
      isTransitionDisabled ? 'transition-none' : 'transition-[background-color,color] ease-in-out duration-150 ',
      config.settings.grid.style === 0 ? 'p-1 w-fit h-fit' : 'w-full h-full',
      isActive
        ? (isContentActive ? 'border-primary' : 'border-primary/50')
        : 'border-transparent',
      config.settings.grid.style === 0 && isSelected ? 'bg-base-100 hover:bg-base-100' : 'hover:bg-base-100/30 hover:text-base-content ',
    ]"
    @click="handleThumbnailClick"
    @dblclick="handleDoubleClick"
    @contextmenu="handleContextMenu"
        @pointerenter="onTooltipEnter(enter)"
        @pointerleave="leave"
  >
    <div
      class="relative flex items-center justify-center"
      :style="layoutStyle"
    >
      <template v-if="file?._sequence">
        <div
          :class="[thumbnailCornerClass, 'pointer-events-none absolute top-0 right-0 w-[92%] h-[92%] bg-neutral-500/20 border border-neutral-400/25']"
        />
        <div
          :class="[thumbnailCornerClass, 'pointer-events-none absolute top-[3%] right-[3%] w-[94%] h-[94%] bg-neutral-500/35 border border-neutral-400/35']"
        />
      </template>
      <div
        ref="containerRef"
        data-thumbnail-container
        :class="[
          thumbnailCornerClass,
          'z-10 flex items-center justify-center overflow-hidden bg-base-100/70',
          file?._sequence ? 'absolute bottom-0 left-0 w-[94%] h-[94%] shadow-sm ring-1 ring-neutral-400/30' : 'relative w-full h-full',
        ]"
        @pointerenter="handlePointerEnter"
        @pointerleave="handlePointerLeave"
      >
      <IconPhoto v-if="!isThumbnailLoaded" class="absolute size-8 text-base-content/25" />
      <!-- image -->
      <img
        v-if="thumbnailSrc"
        :src="thumbnailSrc"
        draggable="false"
        :class="[thumbnailCornerClass, {
          'object-contain': fitRawPairPreview || (!isGeometryGridStyle && config.settings.grid.scaling === 0),
          'object-cover': !fitRawPairPreview && (isGeometryGridStyle || config.settings.grid.scaling === 1),
          'object-fill': !isGeometryGridStyle && config.settings.grid.scaling === 2,
          'transition-all': !isTransitionDisabled && normalizedRotate === 0,
          'transition-transform': !isTransitionDisabled && normalizedRotate !== 0,
          'opacity-0': !isThumbnailLoaded,
          'opacity-100': isThumbnailLoaded,
        }]"
        :style="imgStyle"
        loading="eager"
        @load="handleThumbnailLoad"
        @error="retryThumbnail"
      />
      <video
        v-if="showVideoPreview"
        ref="previewVideoRef"
        class="pointer-events-none absolute inset-0 transition-[transform,opacity] duration-200"
        :class="[thumbnailCornerClass, {
          'object-contain': !isGeometryGridStyle && config.settings.grid.scaling === 0,
          'object-cover': isGeometryGridStyle || config.settings.grid.scaling === 1,
          'object-fill': !isGeometryGridStyle && config.settings.grid.scaling === 2,
          'opacity-100': isVideoPreviewReady,
          'opacity-0': !isVideoPreviewReady,
        }]"
        :style="imgStyle"
        :poster="thumbnailSrc"
        draggable="false"
        muted
        autoplay
        loop
        playsinline
        preload="metadata"
        @canplay="isVideoPreviewReady = true"
        @playing="isVideoPreviewReady = true"
        @error="stopMediaPreview"
      ></video>
      <img
        v-if="showAnimatedImagePreview"
        :src="animatedImagePreviewSrc"
        draggable="false"
        class="pointer-events-none absolute inset-0 transition-[transform,opacity] duration-200"
        :class="[thumbnailCornerClass, {
          'object-contain': !isGeometryGridStyle && config.settings.grid.scaling === 0,
          'object-cover': isGeometryGridStyle || config.settings.grid.scaling === 1,
          'object-fill': !isGeometryGridStyle && config.settings.grid.scaling === 2,
          'opacity-100': isAnimatedImagePreviewReady,
          'opacity-0': !isAnimatedImagePreviewReady,
        }]"
        :style="previewMediaStyle"
        @load="isAnimatedImagePreviewReady = true"
        @error="stopMediaPreview"
      />

      <!-- Non-card hover treatment: bottom gradient instead of scaling the media. -->
      <div
        v-if="config.settings.grid.style !== 0"
        class="pointer-events-none absolute inset-x-0 bottom-0 z-5 h-1/2 bg-linear-to-t from-black/45 via-black/15 to-transparent transition-opacity duration-200 ease-out"
        :class="showHoverOverlay ? 'opacity-100' : 'opacity-0'"
        aria-hidden="true"
      ></div>

      <!-- Lightroom-style hover corner rotation arrows (catalog-only, non-destructive). -->
      <button
        v-if="canShowRotateButtons"
        type="button"
        class="absolute left-1 z-30 flex size-6 cursor-pointer items-center justify-center rounded-full bg-base-100/45 text-base-content/80 shadow-sm backdrop-blur-[2px] transition-opacity duration-150 ease-out hover:bg-base-100/85 hover:text-base-content"
        :class="[
          rotateLeftBottomClass,
          showRotateButtons ? 'opacity-100' : 'pointer-events-none opacity-0',
        ]"
        :title="t('menu.meta.rotate_left')"
        :aria-label="t('menu.meta.rotate_left')"
        @click.stop="emit('rotate', -90)"
        @dblclick.stop
        @mousedown.stop
      >
        <IconRotateLeft class="size-4" aria-hidden="true" />
      </button>
      <button
        v-if="canShowRotateButtons"
        type="button"
        class="absolute right-1 z-30 flex size-6 cursor-pointer items-center justify-center rounded-full bg-base-100/45 text-base-content/80 shadow-sm backdrop-blur-[2px] transition-opacity duration-150 ease-out hover:bg-base-100/85 hover:text-base-content"
        :class="[
          rotateRightBottomClass,
          showRotateButtons ? 'opacity-100' : 'pointer-events-none opacity-0',
        ]"
        :title="t('menu.meta.rotate_right')"
        :aria-label="t('menu.meta.rotate_right')"
        @click.stop="emit('rotate', 90)"
        @dblclick.stop
        @mousedown.stop
      >
        <IconRotateRight class="size-4" aria-hidden="true" />
      </button>

      <!-- Quick preview entry while selecting; unavailable/cloud-only files keep their warning. -->
      <IconZoomIn
        class="absolute right-0.5 bottom-0.5 z-30 size-6 cursor-pointer rounded-full bg-base-100/30 p-0.5 text-base-content/70 shadow-sm transition-opacity duration-150 ease-out hover:bg-base-100/70 hover:text-base-content"
        :class="showPreviewButton ? 'opacity-100' : 'pointer-events-none opacity-0'"
        :title="t('file_info.preview')"
        :aria-label="t('file_info.preview')"
        role="button"
        @click.stop="$emit('preview')"
        @dblclick.stop
      />

      <div v-if="originalUnavailable" class="pointer-events-none absolute right-0.5 bottom-0.5 z-20 thumb-badge" :aria-label="t('offline.original_unavailable')">
        <IconExclamation class="h-3.5 w-3.5 shrink-0 text-warning/70" />
      </div>
      <div v-else-if="file.cloud_only" class="absolute right-0.5 bottom-0.5 z-20 thumb-badge" :title="cloudOnlyLabel" :aria-label="cloudOnlyLabel">
        <IconCloud class="h-3.5 w-3.5 shrink-0" />
      </div>

      <!-- status badges -->
      <div
        v-if="statusBadges.length > 0"
        class="thumb-badge pointer-events-none invisible absolute"
        aria-hidden="true"
      >
        <span ref="statusBadgeMeasureRef" class="block size-[1.166667em]"></span>
      </div>
      <button
        v-if="file?._sequence"
        type="button"
        class="thumb-badge absolute left-0.5 bottom-0.5 z-20 cursor-pointer gap-1 px-1.5 hover:bg-primary hover:text-primary-content transition-colors"
        :title="$t('sequence.frames', { count: file._sequence.count })"
        @click.stop="emit('open-sequence', file._sequence)"
        @dblclick.stop
        @mousedown.stop
      >
        <IconStack class="w-3.5 h-3.5 shrink-0" />
        <span class="tabular-nums">{{ file._sequence.count }} · {{ formatSequenceDuration(file._sequence.durationSec) }}</span>
      </button>
      <div
        v-if="visibleStatusBadges.length > 0"
        class="thumb-badge pointer-events-none absolute left-0.5 top-0.5 z-10 max-w-[calc(100%-40px)] flex-nowrap gap-0 overflow-hidden"
        :style="{ paddingInline: statusBadgePadding + 'px', height: 'calc(1.166667em + 6px)' }"
      >
        <span
          v-for="badge in visibleStatusBadges"
          :key="badge.key"
          class="inline-flex shrink-0 items-center whitespace-nowrap"
          :style="{ width: statusBadgeWidth(badge) + 'px' }"
        >
          <component
            :is="badge.icon"
            :class="['size-[1.166667em] shrink-0', badge.iconClass]"
          />
          <svg v-if="badge.label" class="size-[1.166667em] shrink-0 tracking-normal tabular-nums" viewBox="0 0 14 14">
            <text x="7" y="7" font-size="12" text-anchor="middle" dominant-baseline="central" fill="currentColor">{{ badge.label }}</text>
          </svg>
        </span>
      </div>

      <!-- bottom badges -->
      <div
        v-if="thumbnailBadge"
        :class="[
          'pointer-events-none absolute left-0.5 z-10 flex items-center gap-0.5',
          hasBottomMediaBadges || file?._sequence ? 'bottom-6' : 'bottom-0.5',
        ]"
      >
        <div class="thumb-badge">
          {{ thumbnailBadge }}
        </div>
      </div>
      <div
        v-if="hasBottomMediaBadges && !file?._sequence"
        class="pointer-events-none absolute left-0.5 bottom-0.5 z-10 flex items-center gap-0.5"
      >
        <div
          v-if="isLivePhoto || isMotionPhoto"
          class="thumb-badge"
        >
          <IconLivePhoto class="h-3.5 w-3.5 shrink-0" />
          <span class="leading-none">{{ isLivePhoto ? t('image_viewer.live') : t('image_viewer.motion') }}</span>
        </div>
        <div
          v-if="isRawJpegPair"
          class="thumb-badge"
        >
          <span class="leading-none">{{ rawJpegPairBadge }}</span>
        </div>
        <div
          v-if="file.file_type === 2"
          class="thumb-badge"
        >
          <template v-if="videoDurationBadge">{{ videoDurationBadge }}</template>
          <IconVideo v-else class="h-3.5 w-3.5 shrink-0" />
        </div>
        <div
          v-if="dedupStatus"
          class="thumb-badge"
          :class="dedupStatus === 'keep' ? 'text-base-content/70' : 'text-error/70'"
        >
          {{ dedupStatus === 'keep' ? 'KEEP' : 'DUP' }}
        </div>
      </div>

      <!-- select checkbox -->
      <div v-if="selectMode" class="absolute right-0.5 top-0.5">
        <label class="flex items-center text-primary cursor-pointer" @click.stop @dblclick.stop>
          <input
            type="checkbox"
            class="checkbox checkbox-sm border-base-content/30 hover:border-base-content/70"
            :class="isSelected ? (isContentActive ? 'checkbox-primary' : 'checkbox-primary opacity-50') : ''"
            :checked="isSelected"
            @click.stop="(event: MouseEvent) => $emit('select-toggled', event.shiftKey)"
          />
        </label>
      </div>

      <!-- per-file menu; multi-select uses the shared context menu -->
      <div v-if="!selectMode" class="absolute right-0.5 top-0.5">
        <ContextMenu
          ref="contextMenuRef"
          :class="[
            !isSelected ? 'invisible group-hover:visible bg-base-300/30 rounded-box' : 'bg-base-300/30 rounded-box'
          ]"
          :iconMenu="IconMore"
          :menuItems="menuItems"
          :smallIcon="true"
          @open-change="handleContextMenuOpenChange"
        />
      </div>
      </div>
    </div>

    <!-- label -->
    <div 
      v-if="config.settings.grid.style === 0" 
      class="flex flex-col items-center" 
      :class="{ 
        'text-primary': isSelected && isContentActive,
        'text-primary/50': isSelected && !isContentActive,
      }"
      :style="{ width: layoutStyle.width }"
    >
      <span 
        class="w-full text-sm leading-5 text-center whitespace-pre text-nowrap text-ellipsis overflow-hidden"
        :style="{ lineHeight: `${labelMetrics.primaryLineHeight / 16}rem` }"
        :title="getCardLabelTitle(config.settings.grid.labelPrimary)"
      >
        {{ getGridLabelText(file, config.settings.grid.labelPrimary) }}
      </span>
      <span 
        class="w-full text-xs leading-4 text-center whitespace-pre text-nowrap text-ellipsis overflow-hidden"
        :style="{ lineHeight: `${labelMetrics.secondaryLineHeight / 16}rem` }"
        :title="getCardLabelTitle(config.settings.grid.labelSecondary)"
      >
        {{ getGridLabelText(file, config.settings.grid.labelSecondary) }}
      </span>
    </div>

      </div>
    </template>

    <template #content>
      <div class="text-xs leading-5 font-medium whitespace-nowrap">{{ hoverInfoName }}</div>
      <div v-if="hoverInfoPathText" class="max-w-[32ch] truncate text-xs leading-5 text-base-content/70">
        {{ hoverInfoPathText }}
      </div>
      <div v-if="hoverInfoMeta" class="text-xs leading-5 text-base-content/70 whitespace-normal wrap-break-word">{{ hoverInfoMeta }}</div>
      <div v-if="hoverInfoTaken" class="text-xs leading-5 text-base-content/70">
        {{ $t('file_info.taken_at') }} <span class="tabular-nums">{{ hoverInfoTaken }}</span>
      </div>
      <div v-if="hoverInfoCamera" class="text-xs leading-5 text-base-content/70 whitespace-nowrap overflow-hidden text-ellipsis">{{ hoverInfoCamera }}</div>
      <div v-if="hoverInfoExposure" class="text-xs leading-5 text-base-content/70 whitespace-normal wrap-break-word">{{ hoverInfoExposure }}</div>
      <div v-if="hoverInfoLocation" class="text-xs leading-5 text-base-content/70 whitespace-nowrap overflow-hidden text-ellipsis">{{ hoverInfoLocation }}</div>
    </template>
  </InfoTooltip>
</template>

<script setup lang="ts">
import { ensureQuickCollectionTracking, quickCollectionFileIds } from '@/common/quickCollection';
import { formatSequenceDuration } from '@/common/sequences';
ensureQuickCollectionTracking();
defineOptions({ inheritAttrs: false });

import { computed, nextTick, ref, watch, toRef, onBeforeUnmount, type CSSProperties, type Component } from 'vue';
import { useI18n } from 'vue-i18n';
import { useUIStore } from '@/stores/uiStore';
import { config } from '@/common/config';
import { cardItemMetrics } from '@/common/thumbnailSpacing';
import { formatTagBreadcrumb } from '@/common/tagTree';

const labelMetrics = computed(() => cardItemMetrics(1, true, true, config.settings.grid.spacing));
import { THUMBNAIL_BADGE, GRID_LABEL, type CardLabels } from '@/common/constants';
import { isMac, shortenFilename, formatFileSize, getMediaItemSize, formatDimensionText, formatVideoDurationBadge, formatTimestamp, formatCaptureSettings, formatCaptureSettingValue, formatCameraInfo, getAssetSrc, getThumbUrl, getFileExtension, formatRawPairBadge, buildFolderBreadcrumbs, formatTakenDate, formatGeoLocation, getActiveEditVersion } from '@/common/utils';
import { isWebViewVideoPlaybackDisabled, getGStreamerAvailability } from '@/common/video';
import { claimHoverPreview, releaseHoverPreview } from '@/common/hoverPreview';
import ContextMenu from '@/components/ContextMenu.vue';
import InfoTooltip from '@/components/InfoTooltip.vue';
import { isOriginalUnavailable } from '@/common/availability';
import { hasXmpSidecar } from '@/common/api';
import { isCloudOnlyFile } from '@/common/api';
import { useFileMenuItems } from '@/common/fileMenu';
import { useAlbumRootPath } from '@/composables/useAlbumRootPath';

import { 
  IconMore,
  IconExclamation,
  IconCloud,
  IconPhoto,
  IconVideo,
  IconHeartFilled,
  IconTag,
  IconCollection,
  IconStack,
  IconStarFilled,
  IconFlagFilled,
  IconFlagOff,
  IconLivePhoto,
  IconImageEdit,
  IconRotateLeft,
  IconRotateRight,
  IconZoomIn
} from '@/common/icons';

const props = defineProps({
  file: {
    type: Object,
    required: true,
  },
  isSelected: {
    type: Boolean,
    default: false,
  },
  isActive: {
    type: Boolean,
    default: false,
  },
  selectMode: {
    type: Boolean,
    default: false,
  },
  inCollection: Boolean,
  querySource: {
    type: String,
    default: '',
  },
  dedupStatus: {
    type: String as () => 'keep' | 'dup' | '',
    default: '',
  },
  gridSize: {
    type: Number,
    required: true,
  },
  cardLabels: {
    type: Object as () => CardLabels,
    default: undefined,
  },
});

const emit = defineEmits([
    'clicked',
    'dblclicked',
    'select-toggled',
    'action',
    'selection-context-menu',
  'preview',
  'rotate',
  'open-sequence',
]);

const isTransitionDisabled = ref(false);
let transitionTimeout: NodeJS.Timeout | null = null;

const rootRef = ref<HTMLElement | null>(null);
const containerRef = ref<HTMLElement | null>(null);
const contextMenuRef = ref<InstanceType<typeof ContextMenu> | null>(null);
const previewVideoRef = ref<HTMLVideoElement | null>(null);
const containerWidth = ref(0);
const containerHeight = ref(0);
let resizeObserver: ResizeObserver | null = null;
let previewTimer: ReturnType<typeof setTimeout> | null = null;
let animatedImagePreviewTimer: ReturnType<typeof setTimeout> | null = null;
const showVideoPreview = ref(false);
const isVideoPreviewReady = ref(false);
const showAnimatedImagePreview = ref(false);
const isAnimatedImagePreviewReady = ref(false);
const originalUnavailable = computed(() => isOriginalUnavailable(props.file));
const isVideoFile = computed(() => props.file?.file_type === 2);
const isLivePhoto = computed(() => props.file?.media_subtype === 'live_photo' && !!props.file?.live_photo_video_path);
const isMotionPhoto = computed(() => props.file?.media_subtype === 'motion_photo');
const isRawJpegPair = computed(() => props.file?.media_subtype === 'raw_jpeg_pair');
const rawJpegPairBadge = computed(() => formatRawPairBadge(props.file?.live_photo_video_path));
const previewVideoPath = computed(() => isLivePhoto.value ? props.file.live_photo_video_path : props.file?.file_path);
const canPreviewVideo = computed(() => (
  !originalUnavailable.value && (isVideoFile.value || isLivePhoto.value)
  && !!previewVideoPath.value
  && !isWebViewVideoPlaybackDisabled(previewVideoPath.value)
  // The companion video is checked live before playback.
  && (isLivePhoto.value || !props.file.cloud_only)
));
const ANIMATABLE_IMAGE_EXTENSIONS = new Set(['gif', 'png', 'apng', 'webp', 'avif']);
const isAnimatableImageFile = computed(() => ANIMATABLE_IMAGE_EXTENSIONS.has(
  getFileExtension(props.file?.name || props.file?.file_path || '').toLowerCase(),
));
const isGifFile = computed(() => getFileExtension(props.file?.name || props.file?.file_path || '').toLowerCase() === 'gif');
const animatedImagePreviewSrc = computed(() => getAssetSrc(props.file?.file_path || '', Number(props.file?.modified_at || 0)));
const canPreviewAnimatedImage = computed(() => !originalUnavailable.value && !props.file?.cloud_only
  && !getActiveEditVersion(props.file) && isAnimatableImageFile.value && !!animatedImagePreviewSrc.value);
const isGeometryGridStyle = computed(() => config.settings.grid.style === 2 || config.settings.grid.style === 3);
const isHovered = ref(false);
// In normal mode `isSelected` marks the active item, not a multi-selection.
const isMultiSelected = computed(() => props.selectMode && props.isSelected);
const selectedScale = computed(() =>
  isMultiSelected.value && config.settings.grid.style !== 0 ? 0.9 : 1,
);
const showHoverOverlay = computed(() =>
  isHovered.value && config.settings.grid.style !== 0,
);
const canPreviewFromThumbnail = computed(() =>
  props.selectMode
  && !originalUnavailable.value
  && !props.file?.cloud_only,
);
const showPreviewButton = computed(() =>
  canPreviewFromThumbnail.value && isHovered.value,
);
const isImageLikeFile = computed(() =>
  props.file?.file_type === 1 || props.file?.file_type === 3,
);
const canShowRotateButtons = computed(() => {
  if (config.settings.grid.hoverRotateButtons === false) return false;
  if (props.selectMode || !isImageLikeFile.value) return false;
  const w = containerWidth.value || props.gridSize;
  const h = containerHeight.value || props.gridSize;
  return w >= 88 && h >= 88;
});
const showRotateButtons = computed(() => canShowRotateButtons.value && isHovered.value);
const rotateLeftBottomClass = computed(() => {
  const hasLowerBadge = hasBottomMediaBadges.value || Boolean(props.file?._sequence);
  if (thumbnailBadge.value && hasLowerBadge) return 'bottom-12';
  if (thumbnailBadge.value || hasLowerBadge) return 'bottom-6';
  return 'bottom-1';
});
const rotateRightBottomClass = computed(() =>
  originalUnavailable.value || props.file?.cloud_only ? 'bottom-6' : 'bottom-1',
);
// Pair previews can have a different crop than the RAW dimensions used by layout.
const fitRawPairPreview = computed(() => isGeometryGridStyle.value && isRawJpegPair.value
  && config.settings.groupRawJpegPairs && config.settings.rawPairDisplaySource === 'jpeg'
  && !!props.file?.live_photo_video_path);
const thumbnailCornerClass = computed(() => (
  config.settings.grid.thumbnailCorners === 1 ? 'rounded-none' : 'rounded-box'
));
const thumbnailSrc = ref(props.file.thumbnail || '');
const isThumbnailLoaded = ref(false);
let thumbnailRetryCount = 0;

watch(
  [() => props.file?.id, () => props.file?.thumbnail],
  ([, src]) => {
    thumbnailSrc.value = String(src || '');
    isThumbnailLoaded.value = false;
    thumbnailRetryCount = 0;
  },
  { immediate: true },
);

function handleThumbnailLoad() {
  isThumbnailLoaded.value = true;
}

function retryThumbnail() {
  const isThumbnailProtocol = thumbnailSrc.value.startsWith('data:image/')
    || thumbnailSrc.value.startsWith('thumb://localhost')
    || thumbnailSrc.value.startsWith('http://thumb.localhost')
    || thumbnailSrc.value.startsWith('https://thumb.localhost');
  if (thumbnailRetryCount > 0 || !isThumbnailProtocol) {
    return;
  }
  thumbnailRetryCount++;
  isThumbnailLoaded.value = false;
  const retryUrl = getThumbUrl(props.file.id, true, config.settings.thumbnailSize, Number(props.file.modified_at || 0), getActiveEditVersion(props.file));
  thumbnailSrc.value = `${retryUrl}${retryUrl.includes('?') ? '&' : '?'}repair=true`;
}

// Robust ResizeObserver setup using watch to handle v-if
watch(containerRef, (el) => {
  if (resizeObserver) {
    resizeObserver.disconnect();
    resizeObserver = null;
  }
  if (el) {
    resizeObserver = new ResizeObserver((entries) => {
      for (const entry of entries) {
        containerWidth.value = entry.contentRect.width;
        containerHeight.value = entry.contentRect.height;
      }
    });
    resizeObserver.observe(el);
  }
});

onBeforeUnmount(() => {
  if (resizeObserver) {
    resizeObserver.disconnect();
  }
  stopMediaPreview();
});

watch(() => config.settings.grid.style, () => {
  isTransitionDisabled.value = true;
  if (transitionTimeout) {
    clearTimeout(transitionTimeout);
  }
  transitionTimeout = setTimeout(() => {
    isTransitionDisabled.value = false;
  }, 500);
});

watch(() => props.file.rotate, () => {
  isTransitionDisabled.value = true;
  if (transitionTimeout) {
    clearTimeout(transitionTimeout);
  }
  transitionTimeout = setTimeout(() => {
    isTransitionDisabled.value = false;
  }, 500);
});

watch(() => [props.file.file_path, props.file.live_photo_video_path, getActiveEditVersion(props.file)], () => {
  stopMediaPreview();
});

function handlePointerEnter() {
  isHovered.value = true;
  startMediaPreview();
}

function handlePointerLeave() {
  isHovered.value = false;
  stopMediaPreview();
}

function startMediaPreview() {
  if (!canPreviewVideo.value && !canPreviewAnimatedImage.value) return;
  claimHoverPreview(stopMediaPreview);
  startVideoPreview();
  startAnimatedImagePreview();
}

function stopMediaPreview() {
  stopVideoPreview();
  stopAnimatedImagePreview();
  releaseHoverPreview(stopMediaPreview);
}

let videoPreviewRequest = 0;

function startVideoPreview() {
  if (!canPreviewVideo.value || previewTimer || showVideoPreview.value) return;

  const request = ++videoPreviewRequest;
  previewTimer = setTimeout(async () => {
    previewTimer = null;
    const available = await getGStreamerAvailability();
    if (request !== videoPreviewRequest || !available) return;
    if (!canPreviewVideo.value || !previewVideoPath.value) return;
    // The catalog flag can be stale; playing an online-only video would download it.
    if (await isCloudOnlyFile(previewVideoPath.value) || request !== videoPreviewRequest) return;

    isVideoPreviewReady.value = false;
    showVideoPreview.value = true;
    await nextTick();

    const video = previewVideoRef.value;
    if (!video || request !== videoPreviewRequest) return;

    video.src = getAssetSrc(previewVideoPath.value);
    video.muted = true;

    try {
      await video.play();
    } catch {
      stopMediaPreview();
    }
  }, 400);
}

function stopVideoPreview() {
  videoPreviewRequest++;
  if (previewTimer) {
    clearTimeout(previewTimer);
    previewTimer = null;
  }

  const video = previewVideoRef.value;
  if (video) {
    video.pause();
    video.removeAttribute('src');
    video.load();
  }

  isVideoPreviewReady.value = false;
  showVideoPreview.value = false;
}

let animatedImagePreviewRequest = 0;

function startAnimatedImagePreview() {
  if (!canPreviewAnimatedImage.value || animatedImagePreviewTimer || showAnimatedImagePreview.value) return;

  const request = ++animatedImagePreviewRequest;
  const filePath = props.file?.file_path || '';
  animatedImagePreviewTimer = setTimeout(async () => {
    animatedImagePreviewTimer = null;
    if (!canPreviewAnimatedImage.value || !filePath) return;
    // The catalog flag can be stale; loading an online-only image would download it.
    if (await isCloudOnlyFile(filePath) || request !== animatedImagePreviewRequest
      || props.file?.file_path !== filePath || !canPreviewAnimatedImage.value) return;
    isAnimatedImagePreviewReady.value = false;
    showAnimatedImagePreview.value = true;
  }, 400);
}

function stopAnimatedImagePreview() {
  animatedImagePreviewRequest++;
  if (animatedImagePreviewTimer) {
    clearTimeout(animatedImagePreviewTimer);
    animatedImagePreviewTimer = null;
  }
  isAnimatedImagePreviewReady.value = false;
  showAnimatedImagePreview.value = false;
}

// --- Hover info tooltip (basic file info, issue #441) ---
const { albumRootPath: albumPath, load: loadHoverInfoAlbumPath } = useAlbumRootPath(
  computed(() => props.file?.album_id),
  { immediate: false },
);

const hoverInfoName = computed(() => shortenFilename(String(props.file?.name || ''), 32));
const hoverInfoPathItems = computed(() => {
  const path = String(props.file?.file_path || '');
  const slash = Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\'));
  const parent = slash > 0 ? path.slice(0, slash) : '';
  if (!parent || !albumPath.value) return [];
  return buildFolderBreadcrumbs(parent, albumPath.value);
});
const hoverInfoPathText = computed(() =>
  hoverInfoPathItems.value.map(item => item.label).join('>'),
);
const hoverInfoSize = computed(() => formatFileSize(getMediaItemSize(props.file)));
const hoverInfoDimension = computed(() => formatDimensionText(props.file?.width, props.file?.height));
const hoverInfoType = computed(() => getThumbnailFormatLabel(props.file));
const hoverInfoMeta = computed(() => [hoverInfoDimension.value, hoverInfoSize.value, hoverInfoType.value].filter(Boolean).join(' · '));

const hoverInfoTaken = computed(() => formatTakenDate(props.file));

const hoverInfoCamera = computed(() => {
  const file = props.file;
  const camera = formatCameraInfo(file?.e_make || '', file?.e_model || '');
  const lens = String(file?.e_lens_model || '').trim();
  return [camera, lens].filter(Boolean).join(' · ');
});

const hoverInfoExposure = computed(() => {
  const file = props.file;
  return formatCaptureSettings(
    file?.e_focal_length,
    file?.e_exposure_time,
    file?.e_f_number,
    file?.e_iso_speed,
    file?.e_exposure_bias,
    ' · ',
  );
});
const hoverInfoLocation = computed(() => formatGeoLocation(props.file, locale.value));

function onTooltipEnter(enter: () => void) {
  enter();
  if (!config.settings.grid.hoverInfoTooltip) return;
  void loadHoverInfoAlbumPath();
}

function emitThumbnailClick(event: MouseEvent) {
  emit('clicked', {
    shiftKey: event.shiftKey,
    metaKey: event.metaKey,
    ctrlKey: event.ctrlKey,
  });
}

function handleThumbnailClick(event: MouseEvent) {
  // Keep selection instantaneous. For a double-click, ignore the second click
  // and let handleDoubleClick suppress preview in selection mode.
  if (props.selectMode && event.detail > 1) return;
  emitThumbnailClick(event);
}

function handleDoubleClick(event: MouseEvent) {
  if (props.selectMode) return;
  if (isGifFile.value) {
    // The hover preview and viewer must not share an animated GIF resource.
    // Tear down the thumbnail image first, then give the viewer a fresh asset
    // URL so Chromium creates a new decoder from frame zero.
    stopMediaPreview();
    const filePath = props.file?.file_path;
    if (filePath) {
      uiStore.updateFileVersion(filePath);
    }
  }

  emit('dblclicked', {
    shiftKey: event.shiftKey,
    metaKey: event.metaKey,
    ctrlKey: event.ctrlKey,
  });
}

function handleContextMenu(event: MouseEvent) {
  event.preventDefault();
  event.stopPropagation();
  if (props.selectMode) {
    emit('selection-context-menu', event);
    return;
  }
  if (!props.isSelected) {
    emit('clicked', false);
  }
  contextMenuRef.value?.open?.(event.clientX, event.clientY, event);
}


const layoutStyle = computed(() => {
  const { style } = config.settings.grid;
  const size = props.gridSize;
  if (style === 0) return { width: `${size}px`, height: `${size}px` };
  if (style === 1) return { width: '100%', height: `${size}px` };
  return { width: '100%', height: '100%' };
});

const imgStyle = computed((): CSSProperties => {
  const { style } = config.settings.grid;
  const size = props.gridSize;
  const isRotated = props.file.rotate && props.file.rotate % 180 !== 0;

  if (isRotated) {
    let w = containerWidth.value;
    let h = containerHeight.value;

    // Optimization: For fixed-size grid (style 0), we know dimensions immediately
    if ((w === 0 || h === 0) && style === 0) {
      w = size;
      h = size;
    }

    if (w > 0 && h > 0) {
      return {
        position: 'absolute',
        left: '50%',
        top: '50%',
        width: `${h}px`,
        height: `${w}px`,
        maxWidth: 'none',
        maxHeight: 'none',
        flex: 'none',
        transform: `translate(-50%, -50%) rotate(${props.file.rotate}deg) scale(${selectedScale.value})`,
        opacity: 1,
      };
    }
    
    // Fallback: Hide until dimensions are known to prevent blinking/glitches
    return { opacity: 0 };
  }

  // Standard behavior for non-swapped rotations (0, 180, 360...)
  return {
    ...layoutStyle.value,
    transform: `rotate(${props.file.rotate || 0}deg) scale(${selectedScale.value})`,
    opacity: 1,
  } as CSSProperties;
});

const previewMediaStyle = computed((): CSSProperties => {
  const { opacity: _opacity, ...style } = imgStyle.value;
  return style;
});

const uiStore = useUIStore();
const isContentActive = computed(() =>
  uiStore.activePane === 'content' && uiStore.inputStack.length === 0
);
const { locale, messages, t } = useI18n();
const cloudOnlyLabel = computed(() => t(props.file?.metadata_pending ? 'offline.cloud_only_pending' : 'offline.cloud_only'));
const localeMsg = computed(() => messages.value[locale.value] as any);

const fileHasXmpSidecar = ref(false);
let xmpCheckSeq = 0;
async function refreshFileHasXmp() {
  const seq = ++xmpCheckSeq;
  const target = props.file;
  if (!target?.file_path || target.cloud_only || isOriginalUnavailable(target)) {
    fileHasXmpSidecar.value = false;
    return;
  }
  const exists = await hasXmpSidecar(target.file_path);
  if (seq === xmpCheckSeq && props.file?.file_path === target.file_path) {
    fileHasXmpSidecar.value = exists;
  }
}
function handleContextMenuOpenChange(isOpen: boolean) {
  if (isOpen) void refreshFileHasXmp();
}

const menuItems = useFileMenuItems(
  toRef(props, 'file'),
  localeMsg,
  isMac,
  t,
  (action) => emit('action', action),
  { inCollection: computed(() => props.inCollection), hasXmpSidecar: fileHasXmpSidecar },
);

const getGridLabelText = (file: any, option: number) => {
  switch (option) {
    case GRID_LABEL.EMPTY: return '';
    case GRID_LABEL.NAME: return shortenFilename(file.name) || ' ';
    case GRID_LABEL.SIZE: return formatFileSize(getMediaItemSize(file)) || ' ';
    case GRID_LABEL.DIMENSION: return formatDimensionText(file.width, file.height) || ' ';
    case GRID_LABEL.TIME: return formatTimestamp(file.taken_date, 'date_time') || ' ';
    case GRID_LABEL.LOCATION: return file.geo_name || ' ';
    case GRID_LABEL.CAMERA: return formatCameraInfo(file.e_make, file.e_model) || ' ';
    case GRID_LABEL.LENS: return file.e_lens_model || ' ';
    case GRID_LABEL.EXPOSURE: return formatCaptureSettings(file.e_focal_length, file.e_exposure_time, file.e_f_number, file.e_iso_speed, file.e_exposure_bias, ' · ') || ' ';
    case GRID_LABEL.TAGS: return props.cardLabels?.tags.map(([name]) => name).join(' · ') || ' ';
    case GRID_LABEL.PEOPLE: return props.cardLabels?.people.join(' · ') || ' ';
    default: return '';
  }
};

function getCardLabelTitle(option: number): string | undefined {
  if (option === GRID_LABEL.TAGS) return props.cardLabels?.tags.map(([, path]) => formatTagBreadcrumb(path)).join('\n') || undefined;
  if (option === GRID_LABEL.PEOPLE) return props.cardLabels?.people.join('\n') || undefined;
}

type ThumbnailBadge = {
  key: string;
  icon: Component;
  label?: string;
  iconClass?: string;
};

const normalizedRotate = computed(() => {
  const rotate = Number(props.file.rotate || 0) % 360;
  return rotate < 0 ? rotate + 360 : rotate;
});

const videoDurationBadge = computed(() => formatVideoDurationBadge(props.file));

function getThumbnailFormatLabel(file: any): string {
  const formatLabel = String(file?.format_label || '').trim();
  if (formatLabel) return formatLabel.toUpperCase();
  const extension = getFileExtension(String(file?.name || file?.file_path || '')).trim();
  return extension ? extension.toUpperCase() : '';
}

const thumbnailBadge = computed(() => {
  const summary = Number(config.settings.grid.thumbnailBadge || 0);
  if (summary === THUMBNAIL_BADGE.EMPTY) return '';

  const file = props.file || {};
  switch (summary) {
    case THUMBNAIL_BADGE.FILE_FORMAT:
      return getThumbnailFormatLabel(file);
    case THUMBNAIL_BADGE.ISO:
      return file.e_iso_speed ? `ISO ${formatCaptureSettingValue(file.e_iso_speed)}` : '';
    case THUMBNAIL_BADGE.SHUTTER_SPEED:
      return formatCaptureSettingValue(file.e_exposure_time);
    case THUMBNAIL_BADGE.APERTURE: {
      const fNumber = formatCaptureSettingValue(file.e_f_number).trim();
      return fNumber ? (fNumber.toLowerCase().startsWith('f/') ? fNumber : `f/${fNumber}`) : '';
    }
    case THUMBNAIL_BADGE.FOCAL_LENGTH:
      return formatCaptureSettingValue(file.e_focal_length);
    case THUMBNAIL_BADGE.EXPOSURE:
      return formatCaptureSettingValue(file.e_exposure_bias);
    default:
      return '';
  }
});

const hasBottomMediaBadges = computed(() => (
  isLivePhoto.value || isMotionPhoto.value || isRawJpegPair.value || props.file?.file_type === 2 || Boolean(props.dedupStatus)
));

const statusBadges = computed<ThumbnailBadge[]>(() => {
  const badges: ThumbnailBadge[] = [];
  const rating = Number(props.file.rating || 0);
  const cullingFlag = Number(props.file.culling_flag ?? props.file.cullingFlag ?? 0);
  const cullingIcon = cullingFlag === 1
    ? IconFlagFilled
    : cullingFlag === 2
      ? IconFlagOff
      : undefined;
  const cullingIconClass = cullingFlag === 1
    ? 'text-primary'
    : cullingFlag === 2
      ? 'text-error'
      : undefined;

  if (props.file.is_favorite) {
    badges.push({
      key: 'favorite',
      icon: IconHeartFilled,
      iconClass: 'text-error',
      label: rating > 0 ? String(rating) : undefined,
    });
  } else if (rating > 0) {
    badges.push({
      key: 'rating',
      icon: IconStarFilled,
      iconClass: 'text-warning',
      label: `${rating}`,
    });
  }
  if (cullingIcon) {
    badges.push({
      key: cullingFlag === 1 ? 'culling-pick' : 'culling-reject',
      icon: cullingIcon,
      iconClass: cullingIconClass,
    });
  }
  if (props.file.has_tags) badges.push({ key: 'tag', icon: IconTag });
  if (props.file.has_collections) {
    const inQuick = quickCollectionFileIds.value.has(Number(props.file.id));
    badges.push({
      key: 'collection',
      icon: IconCollection,
      iconClass: inQuick ? 'text-primary' : undefined,
    });
  }
  if (getActiveEditVersion(props.file)) badges.push({ key: 'edited', icon: IconImageEdit });

  return badges;
});

const statusBadgePadding = 3;
const statusBadgeMeasureRef = ref<HTMLElement | null>(null);
const statusBadgeCellWidth = ref(0);
watch(statusBadgeMeasureRef, (el, _previous, onCleanup) => {
  if (!el) return;
  const observer = new ResizeObserver(([entry]) => {
    statusBadgeCellWidth.value = entry.contentRect.width;
  });
  observer.observe(el);
  onCleanup(() => observer.disconnect());
});
const statusBadgeWidth = (badge: ThumbnailBadge) => statusBadgeCellWidth.value * (badge.label ? 2 : 1);
const overflowStatusBadge: ThumbnailBadge = { key: 'overflow', icon: IconMore };

const visibleStatusBadges = computed(() => {
  const badges = statusBadges.value;
  if (!statusBadgeCellWidth.value) return [];
  const availableWidth = containerWidth.value - 40 - 2 * statusBadgePadding;
  const widthOf = (items: ThumbnailBadge[]) =>
    items.reduce((width, badge) => width + statusBadgeWidth(badge), 0);

  if (widthOf(badges) <= availableWidth) return badges;
  for (let count = badges.length - 1; count >= 0; count--) {
    const visible = [...badges.slice(0, count), overflowStatusBadge];
    if (widthOf(visible) <= availableWidth) return visible;
  }
  return [];
});
</script>
