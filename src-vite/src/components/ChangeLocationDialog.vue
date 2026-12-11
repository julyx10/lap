<template>
  <ModalDialog class="w-120 select-none" :scrollable="false" :title="title"
    @cancel="!cancelDisabled && emit('cancel')">
    <div class="min-h-0 overflow-y-auto no-scrollbar p-1 space-y-4">
      <p class="text-sm text-base-content/50">{{ description }}</p>
      <div class="flex items-center gap-3 text-sm text-base-content/70">
        <span class="w-28 shrink-0 leading-8">{{ $t('settings.database.current_location_label') }}</span>
        <input type="text" readonly :value="currentLocation || '—'"
          class="w-full min-w-0 flex-1 bg-transparent border-none p-0 text-sm text-base-content/70 focus:border-none focus:ring-0 focus:outline-none" />
      </div>
      <div class="flex items-center gap-3 text-sm text-base-content/70">
        <span class="w-28 shrink-0 leading-8">{{ $t('settings.database.new_location_label') }}</span>
        <button v-if="!newLocation" type="button" class="btn btn-primary btn-sm rounded-box"
          :disabled="busy || selecting" @click="chooseFolder">
          <IconFolder class="w-4 h-4" />{{ $t('album.edit.select_folder') }}
        </button>
        <div v-else class="flex min-w-0 flex-1 items-center gap-2">
          <input type="text" readonly :value="newLocation"
            class="w-full min-w-0 flex-1 bg-transparent border-none p-0 text-sm text-base-content/70 focus:border-none focus:ring-0 focus:outline-none" />
          <TButton v-if="!fixedLocation" :icon="IconEdit" buttonSize="small" :selected="true"
            :disabled="busy || selecting" :tooltip="$t('album.edit.select_folder')" @click="chooseFolder" />
        </div>
      </div>
      <slot />
    </div>
    <div class="mt-4 flex shrink-0 justify-end gap-4">
      <button type="button" class="t-button-default" :disabled="cancelDisabled" @click="emit('cancel')">{{ cancelText || $t('msgbox.cancel') }}</button>
      <button type="button" class="t-button-primary" :disabled="!newLocation || busy || selecting || confirmDisabled" @click="emit('confirm')">{{ confirmText }}</button>
    </div>
  </ModalDialog>
</template>

<script setup lang="ts">
import { onBeforeUnmount, ref } from 'vue';
import { open } from '@tauri-apps/plugin-dialog';
import ModalDialog from '@/components/ModalDialog.vue';
import TButton from '@/components/TButton.vue';
import { IconEdit, IconFolder } from '@/common/icons';

const props = defineProps<{
  title: string;
  description: string;
  currentLocation: string;
  newLocation: string;
  confirmText: string;
  cancelText?: string;
  busy?: boolean;
  fixedLocation?: boolean;
  confirmDisabled?: boolean;
  cancelDisabled?: boolean;
}>();
const emit = defineEmits<{
  selected: [path: string];
  confirm: [];
  cancel: [];
  error: [error: unknown];
}>();
const selecting = ref(false);
let disposed = false;
onBeforeUnmount(() => { disposed = true; });

async function chooseFolder() {
  if (props.busy || props.fixedLocation || selecting.value) return;
  selecting.value = true;
  try {
    const path = await open({ title: props.title, multiple: false, directory: true });
    if (!disposed && !props.busy && typeof path === 'string' && path) emit('selected', path);
  } catch (error) {
    if (!disposed) emit('error', error);
  } finally {
    selecting.value = false;
  }
}
</script>
