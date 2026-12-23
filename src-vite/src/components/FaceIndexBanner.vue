<template>
  <div v-if="visible" class="flex-none px-2 pt-1 pb-1.5" role="status" aria-live="polite">
    <div class="rounded-box bg-base-200/70 px-2 py-1.5 flex flex-col gap-1">
      <div class="flex items-center gap-2 min-w-0 text-xs">
        <IconUpdate class="w-4 h-4 shrink-0 animate-spin text-primary" />
        <span class="min-w-0 flex-1 truncate">{{ stageLabel }}</span>
        <span v-if="facesFound > 0" class="shrink-0 text-base-content/50 tabular-nums">
          {{ $t('face_index.faces_found', { count: facesFound.toLocaleString() }) }}
        </span>
        <button type="button" class="btn btn-ghost btn-xs h-6 min-h-0 px-1.5" @click="$emit('cancel')">
          <IconClose class="w-3.5 h-3.5" />
          {{ $t('face_index.cancel') }}
        </button>
      </div>
      <ProgressBar :percent="percent" />
      <span v-if="clusterText" class="text-[11px] leading-tight text-base-content/50 truncate">
        {{ clusterText }}
      </span>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed } from 'vue';
import { useI18n } from 'vue-i18n';
import ProgressBar from '@/components/ProgressBar.vue';
import { IconClose, IconUpdate } from '@/common/icons';

const props = defineProps<{
  visible: boolean;
  indexProgress: { current: number; total: number; faces_found: number; phase: string };
  clusterProgress: { phase: string; current: number; total: number };
}>();

defineEmits<{ (event: 'cancel'): void }>();

const { t } = useI18n();

const isClustering = computed(() => props.indexProgress.phase === 'clustering');
const facesFound = computed(() => Number(props.indexProgress.faces_found || 0));

const stageLabel = computed(() => {
  if (isClustering.value) return t('face_index.clustering');
  return t('face_index.indexing', {
    current: Number(props.indexProgress.current || 0).toLocaleString(),
    total: Number(props.indexProgress.total || 0).toLocaleString(),
  });
});

const clusterText = computed(() => {
  if (!isClustering.value) return '';
  const { phase, current, total } = props.clusterProgress;
  switch (phase) {
    case 'incremental_assign':
      return t('face_index.cluster_incremental_assign', { current, total });
    case 'graph':
      return t('face_index.cluster_graph', { percent: current });
    case 'iterate':
      return t('face_index.cluster_iterate', { current, total });
    case 'converged':
      return t('face_index.cluster_converged', { current });
    case 'assign':
      return t('face_index.cluster_assign', { current, total });
    case 'thumbnail':
      return t('face_index.cluster_thumbnail');
    default:
      return '';
  }
});

const percent = computed(() => {
  if (!isClustering.value) {
    const total = Number(props.indexProgress.total || 0);
    return total > 0 ? Math.min(100, (Number(props.indexProgress.current || 0) / total) * 100) : 0;
  }
  const { phase, current, total } = props.clusterProgress;
  if (phase === 'graph') return Math.max(0, Math.min(100, Number(current || 0)));
  if (phase === 'converged') return 100;
  if (phase === 'thumbnail') {
    const count = Number(total || 0);
    return count > 0 ? Math.min(100, (Number(current || 0) / count) * 100) : 0;
  }
  if (['iterate', 'assign', 'incremental_assign'].includes(phase)) {
    const count = Number(total || 0);
    return count > 0 ? Math.min(100, (Number(current || 0) / count) * 100) : 0;
  }
  return 0;
});
</script>
