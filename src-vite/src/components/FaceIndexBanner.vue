<template>
  <div v-if="visible" class="flex-none p-2" role="status" aria-live="polite">
    <div class="rounded-box bg-base-100/70 px-2 py-1.5 flex flex-col gap-2">
      <div class="flex items-center gap-2 min-w-0 text-xs">
        <IconUpdate class="w-4 h-4 shrink-0 animate-spin text-primary" />
        <span class="face-title-marquee min-w-0 flex-1 text-sm truncate">{{ stageLabel }}</span>
        <span v-if="facesFound > 0" class="shrink-0 text-base-content/50 tabular-nums">
          {{ $t('face_index.faces_found', { count: facesFound.toLocaleString() }) }}
        </span>
        <TButton
          :icon="IconClose"
          buttonSize="small"
          buttonClasses="h-6! w-6! min-h-0!"
          :tooltip="$t('face_index.cancel')"
          @click="$emit('cancel')"
        />
      </div>
      <ProgressBar :percent="percent" />
      <span v-if="clusterText" class="text-xs leading-tight text-base-content/50 truncate">
        {{ clusterText }}
      </span>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed } from 'vue';
import { useI18n } from 'vue-i18n';
import ProgressBar from '@/components/ProgressBar.vue';
import TButton from '@/components/TButton.vue';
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
  const total = Number(props.indexProgress.total || 0);
  const current = Number(props.indexProgress.current || 0);
  if (!(total > 0)) {
    return t('face_index.indexing', { current: '', total: '' })
      .replace(/\s*\/\s*$/, '')
      .trim();
  }
  const safeCurrent = Number.isFinite(current) && current > 0 ? current : 0;
  return t('face_index.indexing', {
    current: safeCurrent.toLocaleString(),
    total: total.toLocaleString(),
  });
});

const clusterText = computed(() => {
  if (!isClustering.value) return '';
  const { phase, current, total } = props.clusterProgress;
  const cur = Number(current || 0);
  const tot = Number(total || 0);
  const safeCur = Number.isFinite(cur) && cur > 0 ? cur : 0;
  switch (phase) {
    case 'incremental_assign':
      return tot > 0
        ? t('face_index.cluster_incremental_assign', {
            current: safeCur.toLocaleString(),
            total: tot.toLocaleString(),
          })
        : '';
    case 'graph':
      return t('face_index.cluster_graph', { percent: safeCur });
    case 'iterate':
      return tot > 0
        ? t('face_index.cluster_iterate', {
            current: safeCur.toLocaleString(),
            total: tot.toLocaleString(),
          })
        : '';
    case 'converged':
      return t('face_index.cluster_converged', { current: safeCur });
    case 'assign':
      return tot > 0
        ? t('face_index.cluster_assign', {
            current: safeCur.toLocaleString(),
            total: tot.toLocaleString(),
          })
        : '';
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

<style scoped>
.face-title-marquee {
  background-image: linear-gradient(
    100deg,
    var(--color-primary) 0%,
    var(--color-primary) 40%,
    color-mix(in oklab, var(--color-primary) 55%, var(--color-base-100)) 50%,
    var(--color-primary) 60%,
    var(--color-primary) 100%
  );
  background-size: 250% 100%;
  color: var(--color-primary);
  -webkit-text-fill-color: transparent;
  background-clip: text;
  -webkit-background-clip: text;
  animation: face-title-marquee 2.2s linear infinite;
}

@media (prefers-reduced-motion: reduce) {
  .face-title-marquee {
    background: none;
    color: var(--color-primary);
    -webkit-text-fill-color: currentColor;
    animation: none;
  }
}

@keyframes face-title-marquee {
  from {
    background-position: 150% 0;
  }
  to {
    background-position: -150% 0;
  }
}
</style>
