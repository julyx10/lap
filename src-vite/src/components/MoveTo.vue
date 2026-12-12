<template>
  <ModalDialog class="w-125" :hide-close="isLoading" :title="title" :subtitle="subtitle" position-key="move-to" @cancel="clickCancel">
    <template #title-actions>
      <button
        type="button"
        class="t-button-default btn-outline gap-1.5"
        :disabled="isLoading || !canCreateFolder || creatingFolder || renamingFolder"
        :title="$t('msgbox.new_folder.title')"
        @click="startNewFolder"
      >
        <IconNewFolder class="size-4" />{{ $t('msgbox.new_folder.title') }}
      </button>
    </template>
    <!-- select album and folder -->
    <div class="h-[min(50vh,400px)] overflow-auto rounded-box p-2 bg-base-100/30 border border-base-content/10" :inert="isLoading">
      <AlbumList ref="albumListRef" 
        selectionSource="destFolder"
        :showTotalCount="false"
      />
    </div>

    <!-- action buttons -->
    <div class="mt-4 flex justify-end gap-4">
      <button v-if="cancelText.length > 0" 
        class="t-button-default" 
        :disabled="isLoading"
        @click="clickCancel"
      >{{ cancelText }}</button>

      <button 
        class="t-button-primary" 
        :disabled="isLoading || (libConfig.destFolder.albumId ?? 0) == 0 || libConfig.destFolder.selected || creatingFolder || renamingFolder"
        @click="clickOk"
      >{{ OkText }}</button>
    </div>
  </ModalDialog>
</template>

<script setup lang="ts">
import { computed, ref, onMounted, onUnmounted } from 'vue';
import { libConfig } from '@/common/config';
import { listen, type Event } from '@tauri-apps/api/event';
import { useUIStore } from '@/stores/uiStore';
import { IconNewFolder } from '@/common/icons';

import ModalDialog from '@/components/ModalDialog.vue';
import AlbumList from '@/components/AlbumList.vue';

interface KeyPayload {
  key: string;
}

const props = defineProps({
  isLoading: { type: Boolean, default: false },
  title: {
    type: String,
    required: true
  },
  subtitle: {
    type: String,
    default: ''
  },
  message: {
    type: String,
    required: true
  },
  OkText: {
    type: String, 
    default: 'OK'
  },
  cancelText: { 
    type: String, 
    default: 'Cancel' 
  },  
});

const emit = defineEmits(['ok', 'cancel']);
const uiStore = useUIStore();
const albumListRef = ref<InstanceType<typeof AlbumList> | null>(null);
const canCreateFolder = computed(() => !!albumListRef.value?.canCreateSelectedFolder);
const creatingFolder = computed(() => !!albumListRef.value?.isCreatingFolder);
const renamingFolder = computed(() => uiStore.isInputActive('AlbumFolder-rename'));
const startNewFolder = () => {
  void albumListRef.value?.startNewFolder?.();
};

let unlistenKeydown: () => void;

onMounted(async () => {
  unlistenKeydown = await listen<KeyPayload>('global-keydown', handleKeyDown);
  uiStore.pushInputHandler('MoveTo');
});

onUnmounted(() => {
  if (unlistenKeydown) {
    unlistenKeydown();
  }
  uiStore.removeInputHandler('MoveTo');
});

function handleKeyDown(event: Event<KeyPayload>) {
  if (!uiStore.isInputActive('MoveTo')) return;

  const { key } = event.payload;
  switch (key) {
    case 'Enter':
      clickOk();
      break;
    case 'Escape':
      clickCancel();
      break;
    default:
      break;
  }
}

const clickOk = () => {
  if (!props.isLoading && (libConfig.destFolder.albumId ?? 0) > 0 && !libConfig.destFolder.selected && !creatingFolder.value && !renamingFolder.value) {
    emit('ok');
  }
};

const clickCancel = () => {
  if (props.isLoading) return;
  emit('cancel');
};

defineExpose({ clickOk, clickCancel });

</script>
