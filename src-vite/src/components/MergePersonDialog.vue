<template>
  <ModalDialog
    :title="$t('person.merge.title')"
    :width="500"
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
        class="min-h-48 max-h-[50vh] overflow-y-auto rounded-box p-2 bg-base-100/30 border border-base-content/10 select-none"
        @scroll="handleScroll"
      >
        <div
          v-for="person in persons"
          :key="person.id"
          class="group w-full p-2 flex items-center gap-2 rounded-box text-left cursor-pointer hover:bg-base-content/5 transition-colors"
          :class="targetId === person.id ? 'bg-primary/10 text-primary' : ''"
          tabindex="0"
          @click="selectTarget(person.id)"
          @keydown.enter.prevent="selectTarget(person.id)"
          @keydown.space.prevent="selectTarget(person.id)"
        >
          <!-- ticked = also merged (and deleted); clicked = the person everything merges into -->
          <input
            type="checkbox"
            class="checkbox checkbox-xs checkbox-primary shrink-0"
            :checked="isChecked(person.id)"
            tabindex="-1"
            @click.stop
            @change="toggleSource(person.id)"
          />
          <!-- same face size as the people sidebar: picking a target means recognising faces -->
          <div class="w-12.5 h-12.5 rounded-full overflow-hidden bg-base-300/70 ring-1 ring-base-content/5 shrink-0 flex items-center justify-center">
            <img
              v-if="person.thumbnail"
              :src="'data:image/jpeg;base64,' + person.thumbnail"
              class="w-full h-full object-cover"
            />
            <IconPerson v-else class="w-7 h-7 text-base-content/30" />
          </div>
          <span class="min-w-0 flex-1 truncate text-sm">{{ getPersonDisplayName(person) }}</span>
          <span
            v-if="targetId === person.id"
            class="shrink-0 rounded-box border border-primary/40 px-1.5 py-0.5 text-[10px] font-semibold tracking-wide"
          >
            {{ $t('person.merge.target') }}
          </span>
          <span v-if="person.count" class="sidebar-item-count shrink-0">
            {{ person.count.toLocaleString() }}
          </span>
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
        :disabled="targetId === null || checkedIds.length === 0 || applying || isLoading"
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

const props = defineProps<{
  // The person(s) whose faces are moved; they are deleted afterwards. Additional sources
  // are ticked in the list, and the row that is clicked is the one that survives. Everyone
  // is listed, so any person - the source included - can also be picked as the target.
  sourcePersons: any[];
}>();

const emit = defineEmits(['applied', 'cancel']);

const uiStore = useUIStore();
const toast = useToast();
const { t } = useI18n();

const persons = ref<any[]>([]);
const query = ref('');
// The row that survives: everything else is merged into it.
const targetId = ref<number | null>(null);
// Extra sources, ticked on top of `sourcePersons`.
const checkedIds = ref<number[]>([]);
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

// A person is either a source or the target, never both: picking one role drops the other.
function toggleSource(personId: number) {
  const id = Number(personId);
  if (!(id > 0)) return;
  if (targetId.value === id) targetId.value = null;
  checkedIds.value = isChecked(id)
    ? checkedIds.value.filter(checkedId => checkedId !== id)
    : [...checkedIds.value, id];
}

function selectTarget(personId: number) {
  const id = Number(personId);
  if (!(id > 0)) return;
  if (isChecked(id)) checkedIds.value = checkedIds.value.filter(checkedId => checkedId !== id);
  targetId.value = id;
}

onMounted(async () => {
  window.addEventListener('keydown', handleKeyDown);
  uiStore.pushInputHandler('MergePersonDialog');
  // The person the dialog was opened from starts as the source, the way its menu entry
  // promises ("merge into…"): pick a target and confirm. Untick it to merge a different
  // set of people instead.
  checkedIds.value = props.sourcePersons.map(p => Number(p.id)).filter(id => id > 0);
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
    targetId.value = null;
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
