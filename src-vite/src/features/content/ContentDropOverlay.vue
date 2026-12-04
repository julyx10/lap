<template>
  <div v-if="visible" class="drop-overlay">
    <div class="drop-overlay-content">
      <IconDownload class="h-16 w-16" />
      <span>{{ $t('msgbox.drop_import.overlay') }}</span>
    </div>
  </div>
</template>

<script setup lang="ts">
import { IconDownload } from '@/shared/lib/icons';

defineProps<{ visible: boolean }>();
</script>
