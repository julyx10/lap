<template>
  <ModalDialog v-if="visible" class="w-120" :title="$t('import_files.title')" @cancel="emit('close')">
    <div class="mb-3 text-sm break-all">{{ target }}</div>
    <div v-if="importing" role="status" aria-live="polite" class="text-sm">
      {{ $t('import_files.progress', { processed, total }) }}
      <progress class="progress mt-2 w-full" :value="processed" :max="total"></progress>
    </div>
    <div v-else class="mb-2 text-sm">
      {{ $t('import_files.summary', { imported: success, failed: errors.length }) }}
    </div>
    <div v-if="errors.length" class="max-h-64 overflow-y-auto whitespace-pre-wrap break-all text-xs text-error select-text">
      <div v-for="(error, index) in errors" :key="index" class="mb-2">{{ error }}</div>
    </div>
  </ModalDialog>
</template>

<script setup lang="ts">
import ModalDialog from '@/components/ui/ModalDialog.vue';

defineProps<{
  visible: boolean;
  target: string;
  importing: boolean;
  processed: number;
  total: number;
  success: number;
  errors: string[];
}>();

const emit = defineEmits<{ close: [] }>();
</script>
