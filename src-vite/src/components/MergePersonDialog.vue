<template>
  <ModalDialog
    :title="$t('person.merge.title')"
    :width="500"
    :position-key="positionKey"
    @cancel="close"
  >
    <section class="space-y-3">
      <p class="text-xs text-base-content/60 leading-relaxed">
        {{ checkedIds.length > 1
          ? $t('person.merge.hint_many', { count: checkedIds.length.toLocaleString(), name: keepName })
          : $t('person.merge.hint', { name: keepName }) }}
      </p>

      <!-- Who survives: the dialog is opened for this person, everyone ticked joins it. -->
      <div class="flex items-center gap-2 rounded-box bg-primary/10 px-2 py-2 text-primary">
        <div class="w-12.5 h-12.5 rounded-full overflow-hidden bg-base-300/70 ring-1 ring-base-content/5 shrink-0 flex items-center justify-center">
          <img
            v-if="keepPerson?.thumbnail"
            :src="'data:image/jpeg;base64,' + keepPerson.thumbnail"
            class="w-full h-full object-cover"
          />
          <IconPerson v-else class="w-7 h-7 text-primary/50" />
        </div>
        <span class="min-w-0 flex-1 truncate text-sm">{{ keepName }}</span>
        <span class="shrink-0 rounded-box border border-current/30 px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide">
          {{ $t('person.merge.keep') }}
        </span>
      </div>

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
          :class="isChecked(person.id) ? 'bg-primary/10 text-primary' : ''"
          tabindex="0"
          @click="toggleCheck(person.id)"
          @keydown.enter.prevent="toggleCheck(person.id)"
          @keydown.space.prevent="toggleCheck(person.id)"
        >
          <input
            type="checkbox"
            class="checkbox checkbox-xs checkbox-primary shrink-0"
            :checked="isChecked(person.id)"
            tabindex="-1"
            @click.stop
            @change="toggleCheck(person.id)"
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
        :disabled="checkedIds.length === 0 || applying || isLoading"
        @click="apply"
      >
        {{ $t('person.merge.ok') }}
      </button>
    </div>
  </ModalDialog>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { useToast } from '@/common/toast';
import { getPersonsPage, mergePersons } from '@/common/api';
import { config } from '@/common/config';
import { IconClose, IconPerson, IconSearch } from '@/common/icons';
import { personDisplayName } from '@/common/displayNames';
import ModalDialog from '@/components/ModalDialog.vue';
import { useUIStore } from '@/stores/uiStore';

const props = defineProps<{
  // The person that survives: every ticked person is merged into this one, then deleted.
  keepPerson: any;
  positionKey?: string;
}>();

const emit = defineEmits(['applied', 'cancel']);

const uiStore = useUIStore();
const toast = useToast();
const { t } = useI18n();

const persons = ref<any[]>([]);
const query = ref('');
// Ticking several persons merges them all into `keepPerson` in one go.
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

// Auto-generated person names ("Person 3") are stored untranslated and shown translated.
const keepName = computed(() => (props.keepPerson ? getPersonDisplayName(props.keepPerson) : ''));

function getPersonDisplayName(person: any) {
  return personDisplayName(person, t);
}

function isChecked(personId: number): boolean {
  return checkedIds.value.includes(Number(personId));
}

function toggleCheck(personId: number) {
  const id = Number(personId);
  if (!(id > 0)) return;
  checkedIds.value = isChecked(id)
    ? checkedIds.value.filter(checkedId => checkedId !== id)
    : [...checkedIds.value, id];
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

    // The kept person cannot merge into itself, so it is not a candidate.
    const next = (page.persons || []).filter((p: any) => Number(p.id) !== Number(props.keepPerson?.id));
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
  const ids = checkedIds.value.filter(id => id > 0);
  if (ids.length === 0 || applying.value) return;
  applying.value = true;
  try {
    const result = await mergePersons(ids, Number(props.keepPerson.id));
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
