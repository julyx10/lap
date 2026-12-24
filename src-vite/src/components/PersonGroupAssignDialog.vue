<template>
  <ModalDialog
    class="w-100"
    :scrollable="false"
    :title="$t('person_group.assign_title')"
    :subtitle="$t('person_group.assign_description', { count: persons.length })"
    @cancel="handleCancel"
  >
    <div class="min-h-0 flex-1 flex flex-col gap-3">
      <div class="rounded-box p-2 bg-base-100/30 border border-base-content/10 min-h-0">
        <div v-if="loading" class="py-6 text-center text-sm text-base-content/50">
          {{ $t('tooltip.loading') }}
        </div>
        <div v-else-if="groups.length === 0" class="py-6 text-center text-sm text-base-content/50">
          {{ $t('person_group.empty') }}
        </div>
        <div v-else class="max-h-72 overflow-y-auto flex flex-col gap-1">
          <label
            v-for="group in groups"
            :key="group.id"
            class="flex h-8 items-center gap-2 rounded-box px-2 py-1 text-sm cursor-pointer sidebar-item-hover"
          >
            <input
              class="checkbox checkbox-xs shrink-0"
              :class="{ 'checkbox-primary': membershipState(group.id) !== 'none' }"
              type="checkbox"
              :checked="membershipState(group.id) === 'all'"
              :indeterminate="membershipState(group.id) === 'some'"
              @change="toggleGroup(group.id)"
            />
            <span class="min-w-0 flex-1 truncate">{{ group.name }}</span>
            <span class="text-xs text-base-content/40 tabular-nums shrink-0">
              {{ group.personCount ?? group.person_count ?? 0 }}
            </span>
          </label>
        </div>
      </div>

      <p v-if="error" class="px-1 text-xs text-error">{{ error }}</p>
    </div>

    <!-- buttons -->
    <div class="mt-3 flex shrink-0 justify-end gap-4">
      <button
        type="button"
        class="t-button-default"
        :disabled="saving"
        @click="handleCancel"
      >
        {{ $t('msgbox.cancel') }}
      </button>
      <button
        type="button"
        class="t-button-primary"
        :disabled="loading || saving || groups.length === 0"
        @click="save"
      >
        <span v-if="saving" class="loading loading-spinner loading-xs mr-1"></span>
        {{ $t('msgbox.ok') }}
      </button>
    </div>
  </ModalDialog>
</template>

<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import ModalDialog from '@/components/ModalDialog.vue';
import { getPersonGroupMemberships, setPersonGroups } from '@/common/api';
import { useUIStore } from '@/stores/uiStore';

const props = defineProps<{
  persons: any[];
  groups: any[];
}>();

const emit = defineEmits<{
  (event: 'cancel'): void;
  (event: 'saved'): void;
}>();

const { t } = useI18n();
const ui = useUIStore();
const loading = ref(true);
const saving = ref(false);
const error = ref('');
const memberships = ref<Map<number, Set<number>>>(new Map());

function selectedPersonIds() {
  return [...new Set(props.persons.map(person => Number(person.id)).filter(id => id > 0))];
}

function membershipState(groupId: number): 'none' | 'some' | 'all' {
  const ids = selectedPersonIds();
  if (ids.length === 0) return 'none';
  const count = ids.filter(personId => memberships.value.get(personId)?.has(groupId)).length;
  if (count === 0) return 'none';
  return count === ids.length ? 'all' : 'some';
}

function toggleGroup(groupId: number) {
  const remove = membershipState(groupId) === 'all';
  const next = new Map<number, Set<number>>();
  for (const personId of selectedPersonIds()) {
    const groupIds = new Set(memberships.value.get(personId) || []);
    if (remove) groupIds.delete(groupId);
    else groupIds.add(groupId);
    next.set(personId, groupIds);
  }
  memberships.value = next;
}

function handleCancel() {
  if (saving.value) return;
  emit('cancel');
}

async function save() {
  if (saving.value) return;
  saving.value = true;
  error.value = '';
  try {
    const batches = new Map<string, { personIds: number[]; groupIds: number[] }>();
    for (const personId of selectedPersonIds()) {
      const groupIds = [...(memberships.value.get(personId) || [])].sort((a, b) => a - b);
      const key = JSON.stringify(groupIds);
      const batch = batches.get(key) || { personIds: [], groupIds };
      batch.personIds.push(personId);
      batches.set(key, batch);
    }
    for (const batch of batches.values()) {
      if (!(await setPersonGroups(batch.personIds, batch.groupIds))) {
        error.value = t('person_group.update_failed');
        return;
      }
    }
    emit('saved');
  } finally {
    saving.value = false;
  }
}

function onKeyDown(event: KeyboardEvent) {
  if (event.key === 'Escape') {
    event.preventDefault();
    event.stopImmediatePropagation();
    handleCancel();
  }
}

onMounted(async () => {
  ui.pushInputHandler('PersonGroupAssignDialog');
  window.addEventListener('keydown', onKeyDown, true);
  const result = await getPersonGroupMemberships(selectedPersonIds());
  const next = new Map<number, Set<number>>();
  for (const personId of selectedPersonIds()) next.set(personId, new Set());
  if (Array.isArray(result)) {
    for (const membership of result) {
      next.set(Number(membership.personId), new Set((membership.groupIds || []).map(Number)));
    }
  } else {
    error.value = t('person_group.load_failed');
  }
  memberships.value = next;
  loading.value = false;
});

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKeyDown, true);
  ui.removeInputHandler('PersonGroupAssignDialog');
});
</script>
