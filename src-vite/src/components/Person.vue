<template>
  <div class="sidebar-panel relative overflow-hidden">
    <PanelHeader :title="titlebar" :count="allPersonCount">
      <template #actions>
        <TButton
          :icon="IconUpdate"
          buttonSize="small"
          :tooltip="$t('menu.person.index_faces')"
          :disabled="isIndexing"
          @click="clickIndexFaces"
        />
        <ContextMenu :menuItems="personFilterMenuItems">
          <template #trigger="{ toggle }">
            <TButton
              :icon="IconFilter"
              buttonSize="small"
              :tooltip="$t('menu.person.min_unnamed_filter')"
              :selected="personMinFaces > 1 || showHiddenPersons"
              @click="toggle"
            />
          </template>
        </ContextMenu>
        <SortMenuButton v-model="config.settings.personSort" kind="category" />
      </template>
    </PanelHeader>

    <FaceIndexBanner
      :visible="isIndexing"
      :index-progress="indexProgress"
      :cluster-progress="clusterProgress"
      @cancel="clickCancelIndex"
    />

    <!-- Incomplete Indexing Warning Banner -->
    <div v-if="allPersons.length > 0 && incompleteCount > 0 && !isIndexing" class="flex-none px-2 py-2">
      <div class="p-3 rounded-box flex flex-row items-center gap-2">
        <IconUpdate class="w-5 h-5 shrink-0" />
        <span class="text-xs flex-1">
          {{ $t('face_index.incomplete', { count: incompleteCount.toLocaleString() }) }}
        </span>
        <button class="btn btn-xs btn-primary" @click="clickIndexFaces">
          {{ $t('face_index.resume') }}
        </button>
      </div>
    </div>

    <div v-if="!isUnindexedEmpty" class="mx-1 mb-2 px-1 shrink-0" :class="{ 'mt-2': isIndexing }">
      <SearchInput v-model="personSearch" :placeholder="$t('menu.person.search')" :disabled="personSearchDisabled">
        <template #actions>
          <button
            type="button"
            :title="$t('menu.person.favorite_only')"
            :aria-pressed="favoritePersonsOnly"
            class="cursor-pointer disabled:cursor-default"
            :class="[
              'rounded-box disabled:opacity-30',
              favoritePersonsOnly ? 'text-primary!' : 'text-base-content/70 hover:text-base-content',
            ]"
            :disabled="personSearchDisabled"
            @click="favoritePersonsOnly = !favoritePersonsOnly"
          >
            <component :is="favoritePersonsOnly ? IconHeartFilled : IconHeart" class="w-4 h-4 cursor-pointer" />
          </button>
        </template>
      </SearchInput>
    </div>

    <div v-if="!isUnindexedEmpty" class="mx-1 mb-2 px-1 shrink-0 flex items-center gap-1 overflow-x-auto whitespace-nowrap">
      <button
        type="button"
        class="shrink-0 rounded-full border px-2 py-1 text-xs transition-colors cursor-pointer"
        :class="selectedPersonGroupId === null ? 'border-primary bg-primary/10 text-primary' : 'border-base-content/10 hover:bg-base-200/60'"
        @click="selectGroupFilter(null)"
      >
        {{ $t('person_group.all') }}
      </button>
      <div
        v-for="group in personGroups"
        :key="group.id"
        class="shrink-0 flex items-center rounded-full border transition-colors"
        :class="selectedPersonGroupId === group.id ? 'border-primary bg-primary/10 text-primary' : 'border-base-content/10 hover:bg-base-200/60'"
      >
        <ContextMenu :menuItems="getGroupMenuItems(group)">
          <template #trigger="{ toggle }">
            <button
              type="button"
              class="flex items-center gap-1 px-2 py-1 text-xs cursor-pointer"
              @click="handleGroupCellClick(group, $event, toggle)"
            >
              <span>{{ group.name }}</span>
              <IconSelector
                v-if="selectedPersonGroupId === group.id"
                class="w-3 h-3 shrink-0 text-base-content/50"
              />
            </button>
          </template>
        </ContextMenu>
      </div>
      <button
        type="button"
        class="btn btn-ghost btn-xs btn-circle shrink-0"
        :title="$t('person_group.add')"
        :aria-label="$t('person_group.add')"
        @click="openCreateGroup"
      >
        <IconAdd class="w-3.5 h-3.5" />
      </button>
    </div>

    <div
      v-if="selectedPersonIds.size > 1"
      class="mx-1 mb-1 px-1 shrink-0 flex items-center gap-1.5 text-xs"
    >
      <span class="flex-1 truncate text-base-content/60">
        {{ $t('face_index.selected_count', { count: selectedPersonIds.size }) }}
      </span>
      <button type="button" class="btn btn-primary btn-xs" @click="openMergeForSelection">
        {{ $t('menu.person.merge') }}
      </button>
      <button type="button" class="btn btn-ghost btn-xs" @click="openGroupAssignmentForSelection">
        {{ $t('person_group.assign') }}
      </button>
      <button type="button" class="btn btn-ghost btn-xs" @click="clearPersonSelection">
        {{ $t('face_index.clear_selection') }}
      </button>
    </div>

    <!-- Person List -->
    <div
      v-if="allPersons.length > 0"
      class="grow overflow-x-hidden overflow-y-auto"
      @scroll="handlePersonListScroll"
    >
      <ul>
        <li v-for="person in sortedPersons" :key="person.id" :id="'person-' + person.id">
          <div
            :draggable="!isRenamingPerson"
            :class="[
              'sidebar-item gap-2 group',
              selectedPerson && selectedPerson.id === person.id && !isRenamingPerson ? 'sidebar-item-selected' : 'sidebar-item-hover',
              selectedPersonIds.has(person.id) ? 'ring-1 ring-primary/40' : '',
              dragOverId === person.id ? 'ring-2 ring-primary bg-primary/10' : '',
              dragSourceId === person.id ? 'opacity-60' : '',
            ]"
            @click="(e: MouseEvent) => handlePersonClick(person, e)"
            @contextmenu.prevent.stop="(e: MouseEvent) => handlePersonContextMenu(person, e)"
            @dragstart="onPersonDragStart(person, $event)"
            @dragover.prevent.stop="onPersonDragOver(person)"
            @dragleave="onPersonDragLeave(person)"
            @drop.prevent.stop="onPersonDrop(person, $event)"
            @dragend="onPersonDragEnd"
          >
            <!-- Multi-select mark -->
            <span v-if="selectedPersonIds.has(person.id)" class="shrink-0 text-primary">
              <IconChecked class="w-3.5 h-3.5" />
            </span>

            <!-- Face thumbnail -->
            <div class="w-8 h-8 rounded-full overflow-hidden bg-base-300/70 ring-1 ring-base-content/5 shrink-0 flex items-center justify-center">
              <img
                v-if="person.thumbnail"
                :src="'data:image/jpeg;base64,' + person.thumbnail"
                class="w-full h-full object-cover"
              />
              <IconPerson v-else class="w-5 h-5 text-base-content/30" />
            </div>

            <!-- Name input or display -->
            <PersonNameAutocomplete
              v-if="selectedPerson && selectedPerson.id === person.id && isRenamingPerson"
              v-model="person.name"
              class="flex-1"
              :exclude-person-id="person.id"
              :autofocus="true"
              maxlength="50"
              :placeholder="$t('menu.person.rename')"
              @select="(suggestion: any) => handleRenameSuggestion(person, suggestion)"
              @submit="handleRenamePerson"
              @cancel="cancelRenamePerson"
              @blur="handleRenamePerson"
            />
            <template v-else>
              <div class="min-w-0 flex-1 flex items-center gap-1.5 overflow-hidden">
                <span class="truncate" @dblclick.stop="startRenamePerson(person)">
                  {{ getPersonDisplayName(person) }}
                </span>
                <template v-if="selectedPersonGroupId === null && person.group_names?.length">
                  <span
                    v-for="groupName in person.group_names"
                    :key="groupName"
                    class="shrink-0 max-w-16 truncate rounded-full bg-base-content/10 px-1.5 text-[10px] leading-4 text-base-content/60"
                    :title="groupName"
                  >
                    {{ groupName }}
                  </span>
                </template>
              </div>
              <div class="ml-auto flex flex-row items-center gap-0.5 text-base-content/30">
                <IconHeartFilled v-if="person.is_pinned" class="w-3.5 h-3.5 shrink-0 text-primary" />
                <IconHide v-if="person.is_hidden" class="w-3 h-3 shrink-0" />
                <span v-if="person.count" class="sidebar-item-count shrink-0">
                  {{ person.count.toLocaleString() }}
                </span>
                <div :class="[
                    selectedPerson?.id === person.id ? '' : 'hidden group-hover:flex'
                  ]"
                >
                  <ContextMenu
                    :ref="(el: any) => { if (el) personContextMenus[person.id] = el }"
                    :iconMenu="IconMore"
                    :menuItems="getMoreMenuItems(person)"
                    :smallIcon="true"
                  />
                </div>
              </div>
            </template>
          </div>
        </li>
      </ul>
    </div>

    <div v-else-if="isLoadingPersons" class="sidebar-empty text-sm">
      <span class="text-center">{{ $t('tooltip.loading') }}</span>
    </div>

    <div v-else-if="personSearch" class="sidebar-empty text-sm">
      <span class="text-center">{{ $t('tooltip.not_found.person') }}</span>
    </div>

    <!-- Unindexed Empty State -->
    <div v-else-if="!isIndexing && incompleteCount > 0" class="sidebar-empty text-sm">
      <span>
        {{ $t('face_index.incomplete', { count: incompleteCount.toLocaleString() }) }}
      </span>
      <button class="t-button-primary flex items-center gap-1.5" @click="clickIndexFaces">
        <IconUpdate class="w-4 h-4" />
        {{ $t('menu.person.index_faces') }}
      </button>
    </div>

    <div v-else-if="!isIndexing" class="sidebar-empty text-sm">
      <span class="text-center">{{ $t('tooltip.not_found.person') }}</span>
    </div>
  </div>

  <!-- Delete person confirmation -->
  <MessageBox
    v-if="showDeletePersonMsgbox"
    :title="$t('msgbox.delete_person.title')"
    :message="`${$t('msgbox.delete_person.content', { person: getPersonDisplayName(deleteTargetPerson) })}`"
    :OkText="$t('msgbox.delete_person.ok')"
    :cancelText="$t('msgbox.cancel')"
    :warningOk="true"
    @ok="clickDeletePerson"
    @cancel="showDeletePersonMsgbox = false"
  />

  <!-- Reset faces confirmation -->
  <MessageBox
    v-if="showResetFacesMsgbox"
    :title="$t('msgbox.reset_faces.title')"
    :message="$t('msgbox.reset_faces.content')"
    :OkText="$t('msgbox.reset_faces.ok')"
    :cancelText="$t('msgbox.cancel')"
    :warningOk="true"
    @ok="confirmResetFaces"
    @cancel="showResetFacesMsgbox = false"
  />

  <MergePersonDialog
    v-if="mergeDialogVisible"
    :persons="mergeCandidates"
    :suggested-target-id="mergeSuggestedTargetId"
    :busy="isMerging"
    @cancel="closeMergeDialog"
    @confirm="confirmMerge"
  />

  <PersonGroupAssignDialog
    v-if="showGroupAssignDialog"
    :persons="groupAssignPersons"
    :groups="personGroups"
    @cancel="showGroupAssignDialog = false"
    @saved="handleGroupAssignSaved"
  />

  <MessageBox
    v-if="showGroupNameDialog"
    :title="groupNameDialogTitle"
    :showInput="true"
    :inputText="groupNameInput"
    :inputPlaceholder="$t('person_group.name_placeholder')"
    :errorMessage="groupNameError"
    :OkText="$t('msgbox.ok')"
    :cancelText="$t('msgbox.cancel')"
    @reset="groupNameError = ''"
    @ok="confirmGroupName"
    @cancel="closeGroupNameDialog"
  />

  <MessageBox
    v-if="showDeleteGroupMsgbox"
    :title="$t('person_group.delete_title')"
    :message="$t('person_group.delete_message', { name: deleteGroupTarget?.name || '' })"
    :OkText="$t('person_group.delete')"
    :cancelText="$t('msgbox.cancel')"
    warningOk
    @ok="confirmDeleteGroup"
    @cancel="showDeleteGroupMsgbox = false"
  />
  <MessageBox
    v-if="birthdayModalPerson"
    :title="`${$t('menu.person.set_birthday')} - ${getPersonDisplayName(birthdayModalPerson)}`"
    :subtitle="$t('menu.person.set_birthday_hint')"
    :thirdText="birthdayModalPerson.birth_date ? $t('menu.person.clear_birthday') : ''"
    :warningThird="true"
    :OkText="$t('msgbox.ok')"
    :cancelText="$t('msgbox.cancel')"
    @third="saveBirthdayModal(true)"
    @ok="saveBirthdayModal(false)"
    @cancel="closeBirthdayModal"
  >
    <div class="flex items-center gap-3 text-sm">
      <label class="flex flex-1 flex-col gap-1 text-xs text-base-content/70">
        <span>{{ $t('menu.person.birth_year') }}</span>
        <input
          v-model="birthdayYearInput"
          type="number"
          min="1900"
          :max="currentYear"
          placeholder="YYYY"
          class="px-2 py-1 input input-sm w-full"
          @keydown.enter.prevent="saveBirthdayModal(false)"
        />
      </label>
      <label class="flex flex-1 flex-col gap-1 text-xs text-base-content/70">
        <span>{{ $t('menu.person.birth_month') }}</span>
        <select v-model="birthdayMonthInput" class="select select-bordered select-sm w-full">
          <option value="">{{ $t('menu.person.birth_month_none') }}</option>
          <option v-for="m in 12" :key="m" :value="String(m).padStart(2, '0')">
            {{ String(m).padStart(2, '0') }}
          </option>
        </select>
      </label>
    </div>
  </MessageBox>
</template>

<script setup lang="ts">
import SearchInput from '@/components/SearchInput.vue';
import PanelHeader from '@/components/PanelHeader.vue';
import { ref, onMounted, onUnmounted, computed, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { config, libConfig } from '@/common/config';
import {
  getPersonsPage,
  renamePerson,
  setPersonBirthDate,
  deletePerson,
  indexFaces,
  cancelFaceIndex,
  isFaceIndexing,
  listenFaceIndexProgress,
  listenFaceIndexFinished,
  listenClusterProgress,
  listenPeopleChanged,
  getFaceStats,
  mergePersons,
  setPersonHidden,
  setPersonPinned,
  searchPersonNames,
  resetFaces,
  getPersonGroups,
  createPersonGroup,
  renamePersonGroup,
  deletePersonGroup,
} from '@/common/api';
import { useLibraryChangeRefresh } from '@/composables/useLibraryChangeRefresh';
import { SIDEBAR, PERSON_PAGE_SIZE } from '@/common/constants';
import { useToast } from '@/common/toast';
import {
  IconPerson,
  IconPersonGroup,
  IconMore,
  IconFilter,
  IconDot,
  IconRename,
  IconRemove,
  IconUpdate,
  IconHeart,
  IconHeartFilled,
  IconHide,
  IconUnhide,
  IconRestore,
  IconChecked,
  IconAdd,
  IconSelector,
  IconTrash,
  IconOk,
} from '@/common/icons';

import ContextMenu from '@/components/ContextMenu.vue';
import MessageBox from '@/components/MessageBox.vue';
import SortMenuButton from '@/components/SortMenuButton.vue';
import TButton from '@/components/TButton.vue';
import FaceIndexBanner from '@/components/FaceIndexBanner.vue';
import PersonNameAutocomplete from '@/components/PersonNameAutocomplete.vue';
import MergePersonDialog from '@/components/MergePersonDialog.vue';
import PersonGroupAssignDialog from '@/components/PersonGroupAssignDialog.vue';

const props = defineProps({
  titlebar: {
    type: String,
    required: true
  }
});

const emit = defineEmits(['editDataChanged']);

const { locale, messages } = useI18n();
const { t } = useI18n();
const localeMsg = computed(() => messages.value[locale.value] as any);
const toast = useToast();

// persons
const allPersons = ref<any[]>([]);
const selectedPerson = ref<any>(null);
const selectedPersonIds = ref<Set<number>>(new Set());
const showHiddenPersons = ref(false);
const favoritePersonsOnly = ref(false);
const personMinFaces = computed(() => {
  const value = Number(config.settings.personMinFaces ?? 3);
  return Number.isFinite(value) && value >= 1 ? value : 3;
});
const personFilterMenuItems = computed(() => {
  const makeItem = (count: number) => ({
    label: count === 1
      ? t('menu.person.min_unnamed_all')
      : t('menu.person.min_unnamed_count', { count }),
    icon: personMinFaces.value === count ? IconDot : undefined,
    action: () => {
      config.settings.personMinFaces = count;
    },
  });
  return [
    makeItem(1),
    { label: '-' },
    makeItem(2),
    makeItem(3),
    makeItem(5),
    makeItem(10),
    { label: '-' },
    {
      label: showHiddenPersons.value
        ? localeMsg.value.menu.person.hide_hidden
        : localeMsg.value.menu.person.show_hidden,
      icon: showHiddenPersons.value ? IconOk : undefined,
      action: () => toggleShowHiddenPersons(),
    },
  ];
});
const isRenamingPerson = ref(false);
const currentYear = new Date().getFullYear();
const birthdayModalPerson = ref<any | null>(null);
const birthdayYearInput = ref('');
const birthdayMonthInput = ref('');

function openBirthdayModal(person: any) {
  birthdayModalPerson.value = person;
  const raw = typeof person?.birth_date === 'string' ? person.birth_date.trim() : '';
  const parts = raw ? raw.split('-') : [];
  birthdayYearInput.value = parts[0] || '';
  birthdayMonthInput.value = parts[1] || '';
}

function closeBirthdayModal() {
  birthdayModalPerson.value = null;
}

async function saveBirthdayModal(clear = false) {
  const person = birthdayModalPerson.value;
  if (!person) return;
  let value: string | null = null;
  if (!clear) {
    const yearStr = String(birthdayYearInput.value || '').trim();
    if (yearStr) {
      const yearNum = Number(yearStr);
      if (!Number.isInteger(yearNum) || yearNum < 1900 || yearNum > currentYear) {
        return;
      }
      const monthStr = String(birthdayMonthInput.value || '').trim();
      value = monthStr ? `${yearNum}-${monthStr.padStart(2, '0')}` : `${yearNum}`;
    }
  }
  const result = await setPersonBirthDate(person.id, value);
  if (result !== null) {
    person.birth_date = value;
    closeBirthdayModal();
  }
}
const originalPersonName = ref('');
const isIndexing = ref(false);
const indexProgress = ref({
  current: 0,
  total: 0,
  faces_found: 0,
  phase: 'indexing'
});
const clusterProgress = ref({
  phase: '',
  current: 0,
  total: 0
});
const incompleteCount = ref(0);
const personContextMenus = ref<Record<number, any>>({});
const isLoadingPersons = ref(true);
const isLoadingMorePersons = ref(false);
const hasMorePersons = ref(false);
const allPersonCount = ref(0);
const personSearch = ref('');
const personSearchDisabled = computed(
  () => !isLoadingPersons.value && allPersonCount.value === 0 && !personSearch.value && !favoritePersonsOnly.value,
);
const isUnindexedEmpty = computed(
  () =>
    !isLoadingPersons.value &&
    !isIndexing.value &&
    allPersonCount.value === 0 &&
    !personSearch.value &&
    !favoritePersonsOnly.value &&
    selectedPersonGroupId.value === null &&
    incompleteCount.value > 0,
);

const mergeDialogVisible = ref(false);
const mergeCandidates = ref<any[]>([]);
const mergeSuggestedTargetId = ref<number | null>(null);
const isMerging = ref(false);
const deleteTargetPerson = ref<any>(null);
const dragSourceId = ref<number | null>(null);
const dragOverId = ref<number | null>(null);

const personGroups = ref<any[]>([]);
const selectedPersonGroupId = ref<number | null>(libConfig.person?.groupId ?? null);
const showGroupAssignDialog = ref(false);
const groupAssignPersons = ref<any[]>([]);
const showGroupNameDialog = ref(false);
const groupNameMode = ref<'create' | 'rename'>('create');
const groupNameTarget = ref<any>(null);
const groupNameInput = ref('');
const groupNameError = ref('');
const showDeleteGroupMsgbox = ref(false);
const deleteGroupTarget = ref<any>(null);
const groupNameDialogTitle = computed(() =>
  groupNameMode.value === 'rename' ? t('person_group.rename') : t('person_group.add')
);

let personLoadRequest = 0;
let personSearchTimer: ReturnType<typeof setTimeout> | null = null;
let peopleChangedTimer: ReturnType<typeof setTimeout> | null = null;
let isPersonMounted = true;
let renameInFlight = false;

const sortedPersons = computed(() => allPersons.value);

const getPersonDisplayName = (person: any) => person?.name || t('menu.person.unnamed');

function ensurePersonState() {
  if (!libConfig.person) {
    libConfig.person = { id: null, name: null, groupId: null, groupName: null };
    return;
  }
  if (!('groupId' in libConfig.person)) libConfig.person.groupId = null;
  if (!('groupName' in libConfig.person)) libConfig.person.groupName = null;
}

async function loadPersonGroups() {
  const result = await getPersonGroups();
  if (!Array.isArray(result)) return;
  personGroups.value = result;
  const selected = selectedPersonGroupId.value;
  let cleared = false;
  if (selected !== null) {
    const active = result.find((group: any) => Number(group.id) === Number(selected));
    if (!active) {
      selectedPersonGroupId.value = null;
      cleared = true;
      if (libConfig.person && Number(libConfig.person.groupId) === Number(selected)) {
        libConfig.person.groupId = null;
        libConfig.person.groupName = null;
      }
    } else if (libConfig.person && Number(libConfig.person.groupId) === Number(selected)) {
      libConfig.person.groupName = active.name;
    }
  }
  if (cleared) await loadPersons(true, true);
}

function getGroupMenuItems(group: any) {
  return [
    {
      label: t('person_group.rename'),
      icon: IconRename,
      action: () => openRenameGroup(group),
    },
    { label: '-', action: null },
    {
      label: t('person_group.remove'),
      icon: IconRemove,
      danger: true,
      action: () => askDeleteGroup(group),
    },
  ];
}

function handleGroupCellClick(group: any, event: MouseEvent, toggle: (event: MouseEvent) => void) {
  if (selectedPersonGroupId.value !== null
    && Number(selectedPersonGroupId.value) === Number(group.id)) {
    toggle(event);
    return;
  }
  void selectGroupFilter(group);
}

async function selectGroupFilter(group: any | null) {
  const groupId = group ? Number(group.id) : null;
  selectedPersonGroupId.value = groupId;
  selectedPerson.value = null;
  clearPersonSelection();
  ensurePersonState();
  if (libConfig.person) {
    libConfig.person.id = null;
    libConfig.person.name = null;
    libConfig.person.groupId = groupId;
    libConfig.person.groupName = group ? group.name : null;
  }
  await loadPersons(true, true);
}

function openGroupAssignment(persons: any[]) {
  const seen = new Set<number>();
  const selected = persons.filter((person: any) => {
    const id = Number(person?.id || 0);
    if (!id || seen.has(id)) return false;
    seen.add(id);
    return true;
  });
  if (selected.length === 0) return;
  groupAssignPersons.value = selected;
  showGroupAssignDialog.value = true;
}

function openGroupAssignmentForSelection() {
  if (selectedPersonIds.value.size === 0) return;
  openGroupAssignment(allPersons.value.filter((person: any) => selectedPersonIds.value.has(person.id)));
}

async function handleGroupAssignSaved() {
  showGroupAssignDialog.value = false;
  groupAssignPersons.value = [];
  toast.success(t('person_group.saved'));
  await loadPersonGroups();
  await loadPersons(true, true);
}

function openCreateGroup() {
  groupNameMode.value = 'create';
  groupNameTarget.value = null;
  groupNameInput.value = '';
  groupNameError.value = '';
  showGroupNameDialog.value = true;
}

function openRenameGroup(group: any) {
  groupNameMode.value = 'rename';
  groupNameTarget.value = group;
  groupNameInput.value = group?.name || '';
  groupNameError.value = '';
  showGroupNameDialog.value = true;
}

function closeGroupNameDialog() {
  showGroupNameDialog.value = false;
  groupNameTarget.value = null;
  groupNameError.value = '';
}

async function confirmGroupName(name: string) {
  const trimmed = String(name || '').trim();
  if (!trimmed) {
    groupNameError.value = t('person_group.name_required');
    return;
  }
  const isRename = groupNameMode.value === 'rename';
  const target = groupNameTarget.value;
  const result = isRename
    ? await renamePersonGroup(Number(target?.id), trimmed)
    : await createPersonGroup(trimmed);
  if (!result) {
    groupNameError.value = t('person_group.save_failed');
    return;
  }
  if (isRename && libConfig.person && Number(libConfig.person.groupId) === Number(result.id)) {
    libConfig.person.groupName = result.name;
  }
  closeGroupNameDialog();
  await loadPersonGroups();
}

function askDeleteGroup(group: any) {
  deleteGroupTarget.value = group;
  showDeleteGroupMsgbox.value = true;
}

async function confirmDeleteGroup() {
  const target = deleteGroupTarget.value;
  showDeleteGroupMsgbox.value = false;
  deleteGroupTarget.value = null;
  if (!target) return;
  const deleted = await deletePersonGroup(Number(target.id));
  if (!deleted) {
    toast.error(t('person_group.delete_failed'));
    return;
  }
  if (selectedPersonGroupId.value !== null && Number(selectedPersonGroupId.value) === Number(target.id)) {
    selectedPersonGroupId.value = null;
    selectedPerson.value = null;
    clearPersonSelection();
    ensurePersonState();
    if (libConfig.person) {
      libConfig.person.id = null;
      libConfig.person.name = null;
      libConfig.person.groupId = null;
      libConfig.person.groupName = null;
    }
    await loadPersons(true, true);
  }
  await loadPersonGroups();
}

const personPanelMenuItems = computed(() => [
  {
    label: localeMsg.value.menu.person.index_faces,
    icon: IconUpdate,
    action: () => clickIndexFaces(),
    disabled: isIndexing.value,
  },
  { label: "-", action: null },
  { label: "-", action: null },
  {
    label: localeMsg.value.menu.person.reset_index,
    icon: IconTrash,
    danger: true,
    action: () => clickResetFaces(),
    disabled: isIndexing.value,
  },
]);

// message boxes
const showDeletePersonMsgbox = ref(false);
const showResetFacesMsgbox = ref(false);

function handlePersonContextMenu(person: any, event: MouseEvent) {
  if (!selectedPersonIds.value.has(person.id)) {
    selectedPersonIds.value = new Set();
    selectPerson(person);
  }
  personContextMenus.value[person.id]?.open?.(event.clientX, event.clientY);
}

function handlePersonClick(person: any, event: MouseEvent) {
  if (event.metaKey || event.ctrlKey) {
    const next = new Set(selectedPersonIds.value);
    if (next.has(person.id)) next.delete(person.id);
    else next.add(person.id);
    selectedPersonIds.value = next;
    return;
  }
  if (selectedPersonIds.value.size > 0) clearPersonSelection();
  selectPerson(person);
}

function clearPersonSelection() {
  selectedPersonIds.value = new Set();
}

function getMoreMenuItems(person: any) {
  const batchSelected = selectedPersonIds.value.has(person.id) && selectedPersonIds.value.size > 1;
  const items: any[] = [
    {
      label: localeMsg.value.menu.person.rename,
      icon: IconRename,
      action: () => startRenamePerson(person),
    },
    {
      label: localeMsg.value.menu.person.set_birthday || t('menu.person.set_birthday'),
      action: () => openBirthdayModal(person),
    },
    {
      label: t('person_group.assign'),
      icon: IconPersonGroup,
      action: () => openGroupAssignment(
        batchSelected
          ? allPersons.value.filter((candidate: any) => selectedPersonIds.value.has(candidate.id))
          : [person]
      ),
    },
  ];
  if (batchSelected) {
    items.push({
      label: t('menu.person.merge_selected', { count: selectedPersonIds.value.size }),
      icon: IconPerson,
      action: () => openMergeForSelection(),
    });
  }
  items.push(
    { label: "-", action: null },
    {
      label: person.is_pinned ? localeMsg.value.menu.person.unfavorite : localeMsg.value.menu.person.favorite,
      icon: person.is_pinned ? IconHeartFilled : IconHeart,
      action: () => toggleFavorite(person),
    },
    {
      label: localeMsg.value.menu.person.hide,
      icon: IconHide,
      action: () => hidePerson(person),
    },
    { label: "-", action: null },
    {
      label: t('menu.person.remove'),
      icon: IconRemove,
      danger: true,
      action: () => {
        deleteTargetPerson.value = person;
        showDeletePersonMsgbox.value = true;
      },
    },
  );
  return items;
}

function onPersonDragStart(person: any, event: DragEvent) {
  if (isRenamingPerson.value) {
    event.preventDefault();
    return;
  }
  dragSourceId.value = person.id;
  event.dataTransfer?.setData('text/plain', String(person.id));
  if (event.dataTransfer) event.dataTransfer.effectAllowed = 'move';
}

function onPersonDragOver(person: any) {
  if (!dragSourceId.value || dragSourceId.value === person.id) return;
  dragOverId.value = person.id;
}

function onPersonDragLeave(person: any) {
  if (dragOverId.value === person.id) dragOverId.value = null;
}

function onPersonDrop(target: any, event: DragEvent) {
  event.preventDefault();
  const sourceId = dragSourceId.value;
  dragSourceId.value = null;
  dragOverId.value = null;
  if (!sourceId || sourceId === target.id) return;
  const source = allPersons.value.find((person) => person.id === sourceId);
  if (source) openMergeDialog([source, target], target.id);
}

function onPersonDragEnd() {
  dragSourceId.value = null;
  dragOverId.value = null;
}

function openMergeDialog(persons: any[], suggestedTargetId: number | null = null) {
  const seen = new Set<number>();
  const candidates: any[] = [];
  for (const person of persons) {
    const id = Number(person?.id || 0);
    if (!id || seen.has(id)) continue;
    seen.add(id);
    candidates.push(person);
  }
  if (candidates.length < 2) return;
  mergeCandidates.value = candidates;
  mergeSuggestedTargetId.value = suggestedTargetId;
  mergeDialogVisible.value = true;
}

function openMergeForSelection() {
  if (selectedPersonIds.value.size < 2) return;
  const persons = allPersons.value.filter((person) => selectedPersonIds.value.has(person.id));
  openMergeDialog(persons, null);
}

function closeMergeDialog() {
  if (isMerging.value) return;
  mergeDialogVisible.value = false;
  mergeCandidates.value = [];
  mergeSuggestedTargetId.value = null;
}

async function confirmMerge(payload: { targetId: number; sourceIds: number[] }) {
  if (isMerging.value) return;
  isMerging.value = true;
  try {
    const result = await mergePersons(payload.sourceIds, payload.targetId);
    if (!result) {
      toast.error(t('merge_person.failed'));
      return;
    }
    const activeId = Number(libConfig.person?.id || 0);
    const selectMerged = activeId === payload.targetId || payload.sourceIds.includes(activeId);
    mergeDialogVisible.value = false;
    mergeCandidates.value = [];
    mergeSuggestedTargetId.value = null;
    clearPersonSelection();
    await loadPersons(true, true);
    if (selectMerged) {
      const target = allPersons.value.find((person) => person.id === result.id) || result;
      if (target) selectPerson(target);
    }
  } finally {
    isMerging.value = false;
  }
}

async function toggleShowHiddenPersons() {
  showHiddenPersons.value = !showHiddenPersons.value;
  clearPersonSelection();
  await loadPersons(true, true);
}

async function toggleFavorite(person: any) {
  const ok = await setPersonPinned(person.id, !person.is_pinned);
  if (!ok) {
    toast.error(t('menu.person.update_failed'));
    return;
  }
  await loadPersons(true, true);
}

async function hidePerson(person: any) {
  const ok = await setPersonHidden(person.id, true);
  if (!ok) {
    toast.error(t('menu.person.update_failed'));
    return;
  }
  const next = new Set(selectedPersonIds.value);
  next.delete(person.id);
  selectedPersonIds.value = next;
  await loadPersons(true, true);
}

// Event listener unsubscribe functions
let unlistenProgress: (() => void) | null = null;
let unlistenFinished: (() => void) | null = null;
let unlistenCluster: (() => void) | null = null;
let unlistenPeopleChanged: (() => void) | null = null;

onMounted(async () => {
  loadPersons();
  loadPersonGroups();
  checkFaceStats();

  const [isRunning, progress] = await isFaceIndexing();
  if (!isPersonMounted) return;

  if (isRunning) {
    isIndexing.value = true;
    if (progress) {
      indexProgress.value = progress;
    }
  }

  const progressUnlisten = await listenFaceIndexProgress((event: any) => {
    isIndexing.value = true;
    indexProgress.value = event.payload;
  });
  if (!isPersonMounted) {
    progressUnlisten();
    return;
  }
  unlistenProgress = progressUnlisten;

  const finishedUnlisten = await listenFaceIndexFinished((event: any) => {
    isIndexing.value = false;
    indexProgress.value = { current: 0, total: 0, faces_found: 0, phase: 'indexing' };
    clusterProgress.value = { phase: '', current: 0, total: 0 };
    loadPersons(true, true);
    checkFaceStats();
  });
  if (!isPersonMounted) {
    finishedUnlisten();
    return;
  }
  unlistenFinished = finishedUnlisten;

  const clusterUnlisten = await listenClusterProgress((event: any) => {
    clusterProgress.value = event.payload;
  });
  if (!isPersonMounted) {
    clusterUnlisten();
    return;
  }
  unlistenCluster = clusterUnlisten;

  const peopleChangedUnlisten = await listenPeopleChanged(() => {
    if (isRenamingPerson.value) return;
    if (peopleChangedTimer) clearTimeout(peopleChangedTimer);
    peopleChangedTimer = setTimeout(() => {
      peopleChangedTimer = null;
      void loadPersons(true, true);
      void loadPersonGroups();
      void checkFaceStats();
    }, 120);
  });
  if (!isPersonMounted) {
    peopleChangedUnlisten();
    return;
  }
  unlistenPeopleChanged = peopleChangedUnlisten;
});

watch(() => config.settings.personSort, () => {
  loadPersons();
});

watch(favoritePersonsOnly, () => {
  clearPersonSelection();
  void loadPersons(true, true);
});

watch(personMinFaces, () => {
  clearPersonSelection();
  void loadPersons(true, true);
});

watch(personSearch, () => {
  if (personSearchTimer) clearTimeout(personSearchTimer);
  personLoadRequest++;
  allPersons.value = [];
  hasMorePersons.value = false;
  isLoadingPersons.value = true;
  isLoadingMorePersons.value = false;
  personSearchTimer = setTimeout(() => {
    personSearchTimer = null;
    void loadPersons();
  }, 200);
});

onUnmounted(() => {
  isPersonMounted = false;
  personLoadRequest++;
  if (personSearchTimer) clearTimeout(personSearchTimer);
  if (peopleChangedTimer) clearTimeout(peopleChangedTimer);
  if (unlistenProgress) unlistenProgress();
  if (unlistenFinished) unlistenFinished();
  if (unlistenCluster) unlistenCluster();
  if (unlistenPeopleChanged) unlistenPeopleChanged();
});

async function loadPersons(reset = true, validateSelectedPerson = false) {
  if (!reset && (!hasMorePersons.value || isLoadingMorePersons.value || isLoadingPersons.value)) return;

  const requestId = reset ? ++personLoadRequest : personLoadRequest;
  const libraryId = libConfig._libraryId;
  const search = personSearch.value.trim();
  if (reset) {
    isLoadingPersons.value = true;
    allPersons.value = [];
    hasMorePersons.value = false;
  } else {
    isLoadingMorePersons.value = true;
  }

  try {
    const page = await getPersonsPage({
      sort: config.settings.personSort,
      offset: reset ? 0 : allPersons.value.length,
      limit: PERSON_PAGE_SIZE,
      search,
      includeHidden: showHiddenPersons.value,
      onlyFavorite: favoritePersonsOnly.value,
      groupId: selectedPersonGroupId.value,
      minUnnamedFaces: personMinFaces.value,
      refreshSummary: validateSelectedPerson
        ? { selectedPersonId: libConfig.person?.id ?? null }
        : null,
    });
    if (!isPersonMounted || requestId !== personLoadRequest || libraryId !== libConfig._libraryId) return;

    if (page) {
      const selectedPersonWasFiltered = validateSelectedPerson && page.selected_person_visible === false;
      if (selectedPersonWasFiltered) {
        selectedPerson.value = null;
        if (libConfig.person) {
          libConfig.person.id = null;
          libConfig.person.name = null;
        }
      }
      allPersons.value = reset
        ? page.persons
        : [...allPersons.value, ...page.persons];
      hasMorePersons.value = page.has_more;
      allPersonCount.value = page.total;
      if (
        allPersons.value.length > 0
        && !selectedPerson.value
        && !selectedPersonWasFiltered
        && libConfig.person?.groupId == null
      ) {
        const index = allPersons.value.findIndex(p => p.id === libConfig.person?.id);
        selectPerson(allPersons.value[index >= 0 ? index : 0]);
      }
    } else if (libConfig.person) {
      libConfig.person.id = null;
    }
  } finally {
    if (requestId === personLoadRequest) {
      isLoadingPersons.value = false;
      isLoadingMorePersons.value = false;
    }
  }
}

function handlePersonListScroll(event: Event) {
  const target = event.currentTarget as HTMLElement;
  if (target.scrollTop + target.clientHeight < target.scrollHeight - 24) return;
  void loadPersons(false);
}

function selectPerson(person: any) {
  if (isRenamingPerson.value) return;
  selectedPerson.value = person;
  ensurePersonState();
  if (!libConfig.person) {
    libConfig.person = { id: null, name: null, groupId: null, groupName: null };
  }
  libConfig.person.groupId = null;
  libConfig.person.groupName = null;
  libConfig.person.id = person.id;
  libConfig.person.name = person.name;
}

function startRenamePerson(person: any) {
  if (!person || isRenamingPerson.value) return;
  selectPerson(person);
  isRenamingPerson.value = true;
  originalPersonName.value = person.name || '';
  person.name = person.name || '';
}

async function handleRenameSuggestion(person: any, suggestion: any) {
  if (!person || !suggestion || Number(suggestion.id) === Number(person.id)) {
    isRenamingPerson.value = false;
    return;
  }
  const original = originalPersonName.value;
  person.name = original;
  isRenamingPerson.value = false;
  openMergeDialog([person, { ...suggestion, is_named: true }], Number(suggestion.id));
}

async function handleRenamePerson() {
  if (!isRenamingPerson.value || renameInFlight) return;
  const person = selectedPerson.value;
  if (!person) {
    isRenamingPerson.value = false;
    return;
  }
  const newName = String(person.name || '').trim();
  if (newName.length === 0 || newName === String(originalPersonName.value || '').trim()) {
    isRenamingPerson.value = false;
    person.name = originalPersonName.value;
    return;
  }

  renameInFlight = true;
  try {
    const matches = await searchPersonNames(newName, 20);
    const existing = (Array.isArray(matches) ? matches : []).find((item: any) =>
      Number(item.id) !== Number(person.id)
      && String(item.name || '').trim().toLowerCase() === newName.toLowerCase()
    );
    if (existing) {
      person.name = originalPersonName.value;
      isRenamingPerson.value = false;
      openMergeDialog([person, { ...existing, is_named: true }], Number(existing.id));
      return;
    }
    const result = await renamePerson(person.id, newName);
    if (result) {
      isRenamingPerson.value = false;
      await loadPersons(true, true);
    }
  } finally {
    renameInFlight = false;
  }
}

function cancelRenamePerson() {
  if (selectedPerson.value) {
    selectedPerson.value.name = originalPersonName.value;
  }
  isRenamingPerson.value = false;
}

async function clickDeletePerson() {
  const target = deleteTargetPerson.value || selectedPerson.value;
  if (!target) return;
  showDeletePersonMsgbox.value = false;
  const result = await deletePerson(target.id);
  if (result) {
    const wasSelected = selectedPerson.value?.id === target.id;
    const index = allPersons.value.findIndex(p => p.id === target.id);
    allPersons.value = allPersons.value.filter(p => p.id !== target.id);
    const nextSelection = new Set(selectedPersonIds.value);
    nextSelection.delete(target.id);
    selectedPersonIds.value = nextSelection;
    allPersonCount.value = Math.max(0, allPersonCount.value - 1);
    if (wasSelected) {
      if (index > 0) selectPerson(allPersons.value[index - 1]);
      else if (allPersons.value.length > 0) selectPerson(allPersons.value[0]);
      else {
        selectedPerson.value = null;
        if (libConfig.person) libConfig.person.id = null;
      }
    }
  }
  deleteTargetPerson.value = null;
}

function faceClusterThreshold() {
  const face = config.settings.face;
  const thresholdIndex = face?.clusterThresholdIndex ?? 2;
  const thresholds = config.faceClusterThresholds ?? [0.35, 0.45, 0.55, 0.65];
  return thresholds[thresholdIndex] ?? 0.55;
}

// Called from title bar context menu
async function clickIndexFaces() {
  if (isIndexing.value) return;
  isIndexing.value = true;
  try {
    await indexFaces(faceClusterThreshold());
    await loadPersons(true, true);
    await checkFaceStats();
  } catch (e) {
    console.error('indexFaces error:', e);
    isIndexing.value = false;
  }
}

async function clickCancelIndex() {
  await cancelFaceIndex();
}

function clickResetFaces() {
  if (isIndexing.value) return;
  showResetFacesMsgbox.value = true;
}

async function confirmResetFaces() {
  showResetFacesMsgbox.value = false;
  const ok = await resetFaces();
  if (ok) {
    toast.success(t('settings.people.reset_index_success'));
    selectedPerson.value = null;
    selectedPersonIds.value = new Set();
    selectedPersonGroupId.value = null;
    if (libConfig.person) {
      libConfig.person.id = null;
      libConfig.person.name = null;
      libConfig.person.groupId = null;
      libConfig.person.groupName = null;
    }
    await loadPersons(true, true);
    await loadPersonGroups();
    await checkFaceStats();
  } else {
    toast.error(t('settings.people.reset_index_failed'));
  }
}

async function checkFaceStats() {
  const stats = await getFaceStats();
  if (stats) {
    incompleteCount.value = stats.unprocessed;
  }
}

useLibraryChangeRefresh(() => {
  selectedPersonGroupId.value = libConfig.person?.groupId ?? null;
  void loadPersonGroups();
  void loadPersons(true, true);
  void checkFaceStats();
});

watch(() => [config.main.sidebarIndex, libConfig.activePane], () => {
  if (libConfig.activePane === 'main' && config.main.sidebarIndex === SIDEBAR.PERSON) {
    selectedPersonGroupId.value = libConfig.person?.groupId ?? null;
    void loadPersonGroups();
    void loadPersons(true, true);
    void checkFaceStats();
  }
});

defineExpose({
  clickIndexFaces,
  clickCancelIndex,
  loadPersons,
  isIndexing,
});
</script>
