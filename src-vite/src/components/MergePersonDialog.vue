<template>
  <ModalDialog
    class="w-120"
    :scrollable="false"
    :title="$t('merge_person.title')"
    :subtitle="$t('merge_person.description')"
    @cancel="handleCancel"
  >
    <div class="min-h-0 flex-1 flex flex-col gap-3">
      <div class="rounded-box p-2 bg-base-100/30 border border-base-content/10 min-h-0">
        <div class="flex flex-col gap-1 max-h-72 overflow-y-auto">
          <label
            v-for="person in candidates"
            :key="person.id"
            class="flex items-center gap-2 rounded-box px-2 py-1.5 cursor-pointer transition-colors"
            :class="targetId === person.id ? 'sidebar-item-selected' : 'sidebar-item-hover'"
          >
            <input v-model="targetId" class="radio radio-primary radio-xs shrink-0" type="radio" :value="person.id" />
            <span class="w-8 h-8 rounded-full overflow-hidden bg-base-300/70 shrink-0 flex items-center justify-center">
              <img v-if="person.thumbnail" :src="'data:image/jpeg;base64,' + person.thumbnail" class="w-full h-full object-cover" />
              <IconPerson v-else class="w-4 h-4 text-base-content/30" />
            </span>
            <span class="min-w-0 flex-1 flex flex-col">
              <span class="truncate text-sm">{{ person.name || $t('menu.person.unnamed') }}</span>
              <span class="text-xs text-base-content/50">
                {{ $t('merge_person.photo_count', { count: Number(person.count || 0).toLocaleString() }) }}
              </span>
            </span>
            <span v-if="targetId === person.id" class="text-xs text-primary shrink-0">{{ $t('merge_person.keep') }}</span>
          </label>
        </div>
      </div>

      <div v-if="selectedTarget" class="px-1 text-xs text-base-content/60">
        {{ $t('merge_person.result_hint', {
          name: selectedTarget.name || $t('menu.person.unnamed'),
          count: totalCount.toLocaleString(),
        }) }}
      </div>
      <div class="rounded-box border border-warning/40 bg-warning/10 px-2.5 py-2 text-xs text-warning">
        {{ $t('merge_person.warning') }}
      </div>
    </div>

    <!-- buttons -->
    <div class="mt-3 flex shrink-0 justify-end gap-4">
      <button
        type="button"
        class="t-button-default"
        :disabled="busy"
        @click="handleCancel"
      >
        {{ $t('msgbox.cancel') }}
      </button>
      <button
        type="button"
        class="t-button-primary"
        :disabled="busy || !targetId || sourceIds.length === 0"
        @click="confirm"
      >
        {{ busy ? $t('merge_person.merging') : $t('merge_person.confirm') }}
      </button>
    </div>
  </ModalDialog>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import ModalDialog from '@/components/ModalDialog.vue';
import { IconPerson } from '@/common/icons';
import { useUIStore } from '@/stores/uiStore';

const props = withDefaults(defineProps<{
  persons: any[];
  suggestedTargetId?: number | null;
  busy?: boolean;
}>(), {
  suggestedTargetId: null,
  busy: false,
});

const emit = defineEmits<{
  (event: 'cancel'): void;
  (event: 'confirm', value: { targetId: number; sourceIds: number[] }): void;
}>();

const ui = useUIStore();
const targetId = ref<number | null>(null);

const candidates = computed(() => {
  const seen = new Set<number>();
  const result: any[] = [];
  for (const person of props.persons || []) {
    const id = Number(person?.id || 0);
    if (!id || seen.has(id)) continue;
    seen.add(id);
    result.push(person);
  }
  return result;
});

const selectedTarget = computed(() =>
  candidates.value.find((person) => Number(person.id) === Number(targetId.value)) || null
);
const sourceIds = computed(() =>
  candidates.value
    .filter((person) => Number(person.id) !== Number(targetId.value))
    .map((person) => Number(person.id))
);
const totalCount = computed(() =>
  candidates.value.reduce((sum, person) => sum + Number(person?.count || 0), 0)
);

function chooseDefaultTarget() {
  const requested = Number(props.suggestedTargetId || 0);
  if (requested && candidates.value.some((person) => Number(person.id) === requested)) {
    targetId.value = requested;
    return;
  }
  const sorted = [...candidates.value].sort((a, b) => {
    const named = Number(Boolean(b.is_named)) - Number(Boolean(a.is_named));
    if (named !== 0) return named;
    return Number(b.count || 0) - Number(a.count || 0);
  });
  targetId.value = sorted.length ? Number(sorted[0].id) : null;
}

watch(() => props.persons, chooseDefaultTarget, { immediate: true });
watch(() => props.suggestedTargetId, chooseDefaultTarget);

function handleCancel() {
  if (props.busy) return;
  emit('cancel');
}

function confirm() {
  if (props.busy || !targetId.value || sourceIds.value.length === 0) return;
  emit('confirm', { targetId: Number(targetId.value), sourceIds: sourceIds.value });
}

function onKeyDown(event: KeyboardEvent) {
  if (event.key === 'Escape') {
    event.preventDefault();
    event.stopImmediatePropagation();
    handleCancel();
  }
}

onMounted(() => {
  ui.pushInputHandler('MergePersonDialog');
  window.addEventListener('keydown', onKeyDown, true);
});

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKeyDown, true);
  ui.removeInputHandler('MergePersonDialog');
});
</script>
