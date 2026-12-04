<template>
  <div class="isolate flex-1 overflow-hidden bg-panel">
    <div v-if="file" class="flex h-full w-full items-center justify-center">
      <MediaViewer
        ref="mediaRef"
        :in-collection="inCollection"
        :suppress-auto-navigator="suppressAutoNavigator"
        :mode="1"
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
        v-model:isZoomFit="zoomFit"
        @viewport-change="emit('viewportChange', $event)"
        @close="emit('close')"
        @prev="emit('navigate', 'prev')"
        @next="emit('navigate', 'next')"
        @toggle-slide-show="emit('toggleSlideShow')"
        @scale="emit('scale', $event)"
        @item-action="emit('itemAction', $event)"
        @view-background-change="emit('viewBackgroundChange', $event)"
        @slideshow-next="emit('slideshowNext')"
      />
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref } from 'vue';
import MediaViewer from '@/features/media/MediaViewer.vue';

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

function getMediaViewer() {
  return mediaRef.value;
}

defineExpose({ getMediaViewer });
</script>
