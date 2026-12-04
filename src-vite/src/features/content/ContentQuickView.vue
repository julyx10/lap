<template>
  <div
    class="absolute inset-0 z-60 flex items-center justify-center overflow-hidden bg-panel/95 backdrop-blur-lg"
    :class="showStatusBar ? 'mt-12 mb-8' : 'mt-12'"
  >
    <div
      class="relative flex h-full w-full items-center justify-center"
      @mousemove="handleMouseMove"
      @mouseleave="handleMouseLeave"
    >
      <MediaViewer
        ref="mediaRef"
        :in-collection="inCollection"
        :suppress-auto-navigator="suppressAutoNavigator"
        :mode="0"
        :isFullScreen="false"
        :file="file"
        :nextFilePath="nextFilePath"
        :hasPrevious="hasPrevious"
        :hasNext="hasNext"
        :fileIndex="fileIndex"
        :fileCount="fileCount"
        :isSlideShow="isSlideShow"
        :canSlideShow="true"
        :imageScale="imageScale"
        :imageMinScale="imageMinScale"
        :imageMaxScale="imageMaxScale"
        :showOverlayNav="false"
        v-model:isZoomFit="zoomFit"
        @viewport-change="emit('viewportChange', $event)"
        @prev="emit('navigate', 'prev')"
        @next="emit('navigate', 'next')"
        @toggle-slide-show="emit('toggleSlideShow')"
        @scale="emit('scale', $event)"
        @item-action="emit('itemAction', $event)"
        @view-background-change="emit('viewBackgroundChange', $event)"
        @close="emit('close')"
        @slideshow-next="emit('slideshowNext')"
      />
      <div class="pointer-events-none absolute inset-1 z-90 flex items-center justify-between">
        <ContentNavButton
          quick
          direction="prev"
          :active="hoverLeft"
          :disabled="!hasPrevious"
          @navigate="emit('navigate', 'prev')"
        />
        <ContentNavButton
          quick
          direction="next"
          :active="hoverRight"
          :disabled="!hasNext"
          @navigate="emit('navigate', 'next')"
        />
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref } from 'vue';
import MediaViewer from '@/features/media/MediaViewer.vue';
import ContentNavButton from '@/features/content/ContentNavButton.vue';

defineProps<{
  file: any;
  nextFilePath: string;
  hasPrevious: boolean;
  hasNext: boolean;
  fileIndex: number;
  fileCount: number;
  isSlideShow: boolean;
  imageScale: number;
  imageMinScale: number;
  imageMaxScale: number;
  inCollection: boolean;
  suppressAutoNavigator: boolean;
  showStatusBar: boolean;
}>();

const emit = defineEmits<{
  navigate: [direction: 'prev' | 'next'];
  toggleSlideShow: [];
  scale: [event: any];
  itemAction: [action: any];
  viewBackgroundChange: [value: any];
  close: [];
  slideshowNext: [];
  viewportChange: [value: any];
}>();

const zoomFit = defineModel<boolean>('zoomFit', { required: true });
const mediaRef = ref<any>(null);
const hoverLeft = ref(false);
const hoverRight = ref(false);

function handleMouseMove(event: MouseEvent) {
  const rect = (event.currentTarget as HTMLElement).getBoundingClientRect();
  const x = event.clientX - rect.left;
  hoverLeft.value = x >= 0 && x < rect.width * 0.1;
  hoverRight.value = x <= rect.width && x > rect.width * 0.9;
}

function handleMouseLeave() {
  hoverLeft.value = false;
  hoverRight.value = false;
}

function getMediaViewer() {
  return mediaRef.value;
}

defineExpose({ getMediaViewer });
</script>
