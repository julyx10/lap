<template>
  <div class="absolute inset-0 flex items-center justify-center px-6" data-tauri-drag-region>
    <div class="max-w-3xl w-full text-center">
      <div class="mb-12 flex flex-col items-center">
        <img :src="iconLogo" class="w-32 h-32 select-none" draggable="false" />
        <div>
          <h2 class="text-xl font-semibold text-base-content/70">
            {{ appName }}
          </h2>
          <p class="mt-2 ui-section-label">
            {{ $t('settings.about.package.app_description') }}
          </p>
        </div>
      </div>

      <div class="grid grid-cols-1 md:grid-cols-3 gap-3 text-left">
        <div class="rounded-box bg-base-100/70 p-4">
          <IconFolders class="w-6 h-6 mb-2" />
          <h3 class="ui-section-label">{{ $t('welcome.add_album_title') }}</h3>
          <p class="my-2 ui-section-label-desp">{{ $t('welcome.add_album_description') }}</p>
          <button class="mt-4 btn btn-primary btn-sm rounded-box" @click="requestAddAlbum">
            <IconAdd class="w-4 h-4" />
            {{ $t('menu.album.add') }}
          </button>
        </div>
        <div class="rounded-box bg-base-100/30 p-4">
          <IconFolderCog class="w-6 h-6 mb-2" />
          <h3 class="ui-section-label">{{ $t('welcome.smart_album_title') }}</h3>
          <p class="mt-2 ui-section-label-desp">{{ $t('welcome.smart_album_description') }}</p>
        </div>
        <div class="rounded-box bg-base-100/30 p-4">
          <IconSearch class="w-6 h-6 mb-2" />
          <h3 class="ui-section-label">{{ $t('welcome.text_search_title') }}</h3>
          <p class="mt-2 ui-section-label-desp">{{ $t('welcome.text_search_description') }}</p>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref, onMounted } from 'vue';
import { emit as tauriEmit } from '@tauri-apps/api/event';
import { getPackageInfo } from '@/common/api';
import { IconAdd, IconFolderCog, IconFolders, IconSearch } from '@/common/icons';
import iconLogo from '@/assets/images/icon.png';
const appName = ref('');

onMounted(async () => {
  try {
    const packageInfo = await getPackageInfo();
    appName.value = packageInfo.name;
  } catch (error) {
    console.error('Failed to load app name:', error);
  }
});

const requestAddAlbum = () => {
  tauriEmit('add-album-requested');
};
</script>
