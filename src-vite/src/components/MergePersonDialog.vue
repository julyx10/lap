<template>
  <ModalDialog :title="$t('merge_person.title')" @cancel="$emit('cancel')">
    <div class="w-[30rem] max-w-full flex flex-col gap-3">
      <p class="text-sm text-base-content/60">{{ $t('merge_person.description') }}</p>

      <div class="flex flex-col gap-1 max-h-72 overflow-y-auto pr-1">
        <label
          v-for="person in candidates"
          :key="person.id"
          class="flex items-center gap-2 rounded-box border px-2 py-1.5 cursor-pointer"
          :class="targetId === person.id ? 'border-primary bg-primary/5' : 'border-base-content/5 hover:bg-base-100/30'"
        >
          <input v-model="targetId" class="radio radio-primary radio-sm shrink-0" type="radio" :value="person.id" />
          <span class="w-9 h-9 rounded-full overflow-hidden bg-base-300/70 shrink-0 flex items-center justify-center">
            <img v-if="person.thumbnail" :src="'data:image/jpeg;base64,' + person.thumbnail" class="w-full h-full object-cover" />
            <IconPerson v-else class="w-5 h-5 text-base-content/30" />
          </span>
          <span class="min-w-0 flex-1 flex flex-col">
            <span class="truncate">{{ person.name || $t('menu.person.unnamed') }}</span>
            <span class="text-xs text-base-content/45">
              {{ $t('merge_person.photo_count', { count: Number(person.count || 0).toLocaleString() }) }}
            </span>
          </span>
          <span v-if="targetId === person.id" class="text-xs text-primary shrink-0">{{ $t('merge_person.keep') }}</span>
        </label>
      </div>

      <div v-if="selectedTarget" class="rounded-box bg-base-200/60 px-2.5 py-2 text-xs text-base-content/60">
        {{ $t('merge_person.result_hint', {
          name: selectedTarget.name || $t('menu.person.unnamed'),
          count: totalCount.toLocaleString(),
        }) }}
      </div>
      <div class="rounded-box border border-warning/40 bg-warning/10 px-2.5 py-2 text-xs text-warning">
        {{ $t('merge_person.warning') }}
      </div>

      <div class="flex justify-end gap-1.5 pt-1">
        <button type="button" class="btn btn-ghost btn-sm" :disabled="busy" @click="$emit('cancel')">
          {{ $t('msgbox.cancel') }}
        </button>
        <button
          type="button"
          class="btn btn-primary btn-sm"
          :disabled="busy || !targetId || sourceIds.length === 0"
          @click="confirm"
        >
          {{ busy ? $t('merge_person.merging') : $t('merge_person.confirm') }}
        </button>
      </div>
    </div>
  </ModalDialog>
</template>

<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import ModalDialog from '@/components/ModalDialog.vue';
import { IconPerson } from '@/common/icons';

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

function confirm() {
  if (!targetId.value || sourceIds.value.length === 0) return;
  emit('confirm', { targetId: Number(targetId.value), sourceIds: sourceIds.value });
}
</script>
