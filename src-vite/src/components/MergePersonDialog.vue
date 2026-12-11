<template>
  <ModalDialog
    :title="$t('person.merge.title')"
    :width="dialogWidth"
    @cancel="close"
  >
    <section class="space-y-3">
      <p class="text-xs text-base-content/60 leading-relaxed">
        {{ checkedIds.length > 0
          ? $t('person.merge.hint_many', { count: checkedIds.length.toLocaleString() })
          : $t('person.merge.hint') }}
      </p>

      <div class="flex items-center gap-2">
        <div class="grow h-8 flex items-center rounded-box overflow-hidden bg-base-100 border border-neutral-content/30 focus-within:border-primary">
          <IconSearch class="ml-2 w-4 h-4 text-base-content/70" />
          <input
            ref="searchInput"
            v-model="query"
            :placeholder="$t('menu.person.search')"
            class="w-full bg-transparent border-none focus:ring-0 px-2 text-sm placeholder-base-content/30 focus:outline-none"
          />
          <button v-if="query" class="mr-1 p-1 text-base-content/30 hover:text-base-content/70" @click="query = ''">
            <IconClose class="w-4 h-4" />
          </button>
        </div>
      </div>

      <div
        ref="listRef"
        class="min-h-64 max-h-[min(62vh,calc(100vh-240px))] overflow-y-auto rounded-box p-2 bg-base-100/30 border border-base-content/10 select-none"
        @scroll="handleScroll"
      >
        <!-- two columns: twice as many faces on screen while picking who to merge -->
        <div class="grid grid-cols-2 gap-x-2 gap-y-0.5">
          <div
            v-for="person in persons"
            :key="person.id"
            class="group w-full p-2 flex items-center gap-2 rounded-box text-left cursor-pointer hover:bg-base-content/5 transition-colors"
            :class="targetId === person.id ? 'bg-primary/10 text-primary' : ''"
            tabindex="0"
            @click="toggleChecked(person.id)"
            @keydown.enter.prevent="toggleChecked(person.id)"
            @keydown.space.prevent="toggleChecked(person.id)"
          >
            <!-- Clicking the row ticks it; the target is picked at the end of the row. -->
            <input
              type="checkbox"
              class="checkbox checkbox-xs checkbox-primary shrink-0"
              :checked="isChecked(person.id)"
              tabindex="-1"
              @click.stop
              @change="toggleChecked(person.id)"
            />
            <!-- bigger faces than the sidebar: here they decide who gets merged away -->
            <div class="w-16 h-16 rounded-full overflow-hidden bg-base-300/70 ring-1 ring-base-content/5 shrink-0 flex items-center justify-center">
              <img
                v-if="person.thumbnail"
                :src="'data:image/jpeg;base64,' + person.thumbnail"
                class="w-full h-full object-cover"
              />
              <IconPerson v-else class="w-9 h-9 text-base-content/30" />
            </div>
            <span class="min-w-0 flex-1 truncate text-sm">{{ getPersonDisplayName(person) }}</span>
            <!-- Everyone ticked takes part; the target is the one that survives. -->
            <span
              v-if="targetId === person.id"
              class="shrink-0 rounded-box border border-primary/40 px-1.5 py-0.5 text-[10px] font-semibold tracking-wide"
            >
              {{ $t('person.merge.target') }}
            </span>
            <button
              v-else-if="isChecked(person.id)"
              type="button"
              class="shrink-0 rounded-box border border-base-content/20 px-1.5 py-0.5 text-[10px] text-base-content/50
                     hover:border-primary/40 hover:text-primary transition-colors cursor-pointer"
              :title="$t('person.merge.set_target')"
              @click.stop="setTarget(person.id)"
            >
              {{ $t('person.merge.set_target') }}
            </button>
            <span v-if="person.count" class="sidebar-item-count shrink-0">
              {{ person.count.toLocaleString() }}
            </span>
          </div>
        </div>

        <div v-if="isLoading" class="py-4 flex items-center justify-center text-sm text-base-content/30">
          {{ $t('tooltip.loading') }}
        </div>
        <div
          v-else-if="persons.length === 0"
          class="min-h-24 flex items-center justify-center text-sm text-base-content/30"
        >
          {{ $t('tooltip.not_found.person') }}
        </div>
      </div>
    </section>

    <div class="mt-4 flex justify-end gap-3">
      <button class="t-button-default" @click="close">{{ $t('msgbox.cancel') }}</button>
      <button
        class="t-button-primary"
        :disabled="targetId === null || checkedIds.length < 2 || applying || isLoading"
        @click="apply"
      >
        {{ $t('person.merge.ok') }}
      </button>
    </div>
  </ModalDialog>
</template>

<script setup lang="ts">
import { nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { useToast } from '@/common/toast';
import { getPersonsPage, mergePersons } from '@/common/api';
import { config } from '@/common/config';
import { IconClose, IconPerson, IconSearch } from '@/common/icons';
import { personDisplayName } from '@/common/displayNames';
import ModalDialog from '@/components/ModalDialog.vue';
import { useUIStore } from '@/stores/uiStore';

const emit = defineEmits(['applied', 'cancel']);

const uiStore = useUIStore();
const toast = useToast();
const { t } = useI18n();

const persons = ref<any[]>([]);
const query = ref('');
// Two columns of 64px faces want ~800px; on a small screen stay inside the viewport
// (ModalDialog positions the dialog but never clamps its width).
const dialogWidth = Math.min(820, Math.max(480, window.innerWidth - 80));
// The people taking part: clicking a row ticks it.
const checkedIds = ref<number[]>([]);
// The one that survives; every other ticked person is merged into it and deleted.
const targetId = ref<number | null>(null);
const isLoading = ref(false);
const isLoadingMore = ref(false);
const hasMore = ref(false);
const applying = ref(false);
const searchInput = ref<HTMLInputElement | null>(null);
const listRef = ref<HTMLElement | null>(null);

const PAGE_SIZE = 100;
let requestId = 0;
let searchTimer: ReturnType<typeof setTimeout> | null = null;
let isMounted = true;

function getPersonDisplayName(person: any) {
  return personDisplayName(person, t);
}

function isChecked(personId: number): boolean {
  return checkedIds.value.includes(Number(personId));
}

/**
 * Tick or untick a person. Everyone ticked takes part in the merge; the target - the one
 * that survives - is always one of them and defaults to the first one ticked.
 */
function toggleChecked(personId: number) {
  const id = Number(personId);
  if (!(id > 0)) return;
  const next = isChecked(id)
    ? checkedIds.value.filter(checkedId => checkedId !== id)
    : [...checkedIds.value, id];
  checkedIds.value = next;
  if (targetId.value === null || !next.includes(targetId.value)) {
    targetId.value = next.length > 0 ? next[0] : null;
  }
}

/** Hand the "survivor" role to another ticked person. */
function setTarget(personId: number) {
  const id = Number(personId);
  if (!(id > 0) || !isChecked(id)) return;
  targetId.value = id;
}

onMounted(async () => {
  window.addEventListener('keydown', handleKeyDown);
  uiStore.pushInputHandler('MergePersonDialog');
  await load(true);
  await nextTick();
  searchInput.value?.focus();
});

onBeforeUnmount(() => {
  isMounted = false;
  requestId++;
  if (searchTimer) clearTimeout(searchTimer);
  window.removeEventListener('keydown', handleKeyDown);
  uiStore.removeInputHandler('MergePersonDialog');
});

watch(query, () => {
  if (searchTimer) clearTimeout(searchTimer);
  requestId++;
  searchTimer = setTimeout(() => {
    searchTimer = null;
    void load(true);
  }, 200);
});

function handleKeyDown(event: KeyboardEvent) {
  if (event.key === 'Escape' && uiStore.isInputActive('MergePersonDialog')) {
    event.preventDefault();
    close();
  }
}

function close() {
  if (!applying.value) emit('cancel');
}

async function load(reset: boolean) {
  if (!reset && (!hasMore.value || isLoadingMore.value || isLoading.value)) return;
  const id = reset ? ++requestId : requestId;
  if (reset) {
    isLoading.value = true;
    persons.value = [];
    hasMore.value = false;
  } else {
    isLoadingMore.value = true;
  }

  try {
    const page = await getPersonsPage({
      sort: config.settings.personSort,
      offset: reset ? 0 : persons.value.length,
      limit: PAGE_SIZE,
      search: query.value.trim(),
      refreshSummary: null,
    });
    if (!isMounted || id !== requestId) return;
    if (!page) return;

    // Everybody is listed - including the person the dialog was opened from - so any of
    // them can be picked as the target.
    const next = page.persons || [];
    persons.value = reset ? next : [...persons.value, ...next];
    hasMore.value = page.has_more;
  } finally {
    if (id === requestId) {
      isLoading.value = false;
      isLoadingMore.value = false;
    }
  }
}

function handleScroll(event: Event) {
  const el = event.currentTarget as HTMLElement;
  if (el.scrollTop + el.clientHeight < el.scrollHeight - 24) return;
  void load(false);
}

async function apply() {
  const target = Number(targetId.value || 0);
  if (!(target > 0) || applying.value) return;
  applying.value = true;
  try {
    // Ticked people are the sources; the target row can never be one of them (picking it
    // unticks it), which is also what the backend insists on.
    const ids = checkedIds.value.filter(id => id > 0 && id !== target);
    const result = await mergePersons(ids, target);
    if (!result) {
      toast.error(t('person.merge.failed'));
      return;
    }
    emit('applied', result);
  } finally {
    applying.value = false;
  }
}
</script>
