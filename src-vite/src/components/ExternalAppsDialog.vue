<template>
  <ModalDialog
    class="w-120"
    :title="$t('settings.advanced.external_app.manage_external_apps')"
    :subtitle="$t('settings.advanced.external_app.description')"
    @cancel="close"
  >
    <template #title-actions>
      <button
        type="button"
        class="t-button-default btn-outline gap-1.5"
        :disabled="activeGroup.apps.length >= MAX_EXTERNAL_APPS"
        @click="selectExternalApp(activeTab)"
      >
        <IconAdd class="w-4 h-4" aria-hidden="true" />
        {{ $t('settings.advanced.external_app.add_app') }}
      </button>
    </template>
    <div class="flex flex-col gap-3 mb-1">
      <div role="tablist" class="mx-1 flex gap-6 border-b border-base-content/10" :aria-label="$t('settings.advanced.external_app.manage_external_apps')">
        <button
          v-for="group in externalAppGroups"
          :key="group.kind"
          type="button"
          role="tab"
          class="-mb-px cursor-pointer border-b-2 pb-2 text-sm transition-colors"
          :class="activeTab === group.kind
            ? 'border-primary text-base-content/70'
            : 'border-transparent text-base-content/50 hover:text-base-content/70'"
          :aria-selected="activeTab === group.kind"
          @click="activeTab = group.kind"
        >
          {{ group.label }}
        </button>
      </div>

      <div v-if="activeGroup.apps.length" class="rounded-box p-1 mx-1 bg-base-100/30 border border-base-content/5">
        <div
          v-for="app in activeGroup.apps"
          :key="app.id"
          class="group/app flex h-12 cursor-pointer items-center gap-2 rounded-box border border-transparent px-2 transition-colors"
          :class="selectedAppId === app.id
            ? 'bg-base-100 text-base-content'
            : 'text-base-content/70 hover:bg-base-100/30 hover:text-base-content'"
          tabindex="0"
          @click="selectedAppId = app.id"
          @keydown.enter.prevent="selectedAppId = app.id"
          @keydown.space.prevent="selectedAppId = app.id"
        >
          <IconExternal class="size-4 shrink-0" :class="activeGroup.defaultId === app.id ? 'text-primary' : 'text-base-content/30'" aria-hidden="true" />
          <div class="flex min-w-0 flex-1 items-center gap-2">
            <span class="truncate text-sm">{{ app.name || app.path }}</span>
            <span
              v-if="activeGroup.defaultId === app.id"
              class="badge badge-ghost badge-sm shrink-0 text-base-content/70"
            >
              {{ $t('settings.advanced.external_app.default_app') }}
            </span>
          </div>

          <div class="ml-auto flex h-full min-w-0 max-w-[48%] shrink-0 items-center justify-end text-right">
            <span class="truncate text-xs text-base-content/50 group-hover/app:hidden group-focus-within/app:hidden">{{ app.path }}</span>
            <div class="hidden shrink-0 items-center gap-0.5 group-hover/app:flex group-focus-within/app:flex" @click.stop @keydown.stop>
              <TButton
                :icon="IconChecked"
                :buttonSize="'small'"
                :tooltip="$t('settings.advanced.external_app.set_default')"
                :disabled="activeGroup.defaultId === app.id"
                @click="setDefaultExternalApp(activeTab, app.id)"
              />
              <TButton
                :icon="IconRemove"
                :buttonSize="'small'"
                :tooltip="$t('settings.advanced.external_app.remove_app')"
                @click="removeExternalApp(activeTab, app.id)"
              />
            </div>
          </div>
        </div>
      </div>
      <div v-else class="flex min-h-24 items-center justify-center rounded-box border border-base-content/5 bg-base-100/20 px-2 text-center text-xs text-base-content/50">
        {{ $t('settings.advanced.external_app.no_apps_added') }}
      </div>
    </div>
  </ModalDialog>
</template>

<script setup lang="ts">
import { MAX_EXTERNAL_APPS } from '@/common/constants';
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { forgetExternalApp, getExternalAppDisplayName, pickExternalApp } from '@/common/api';
import { config } from '@/common/config';
import { IconAdd, IconChecked, IconExternal, IconRemove } from '@/common/icons';
import ModalDialog from '@/components/ModalDialog.vue';
import TButton from '@/components/TButton.vue';
import { useUIStore } from '@/stores/uiStore';

type ExternalAppKind = 'image' | 'video';

const emit = defineEmits(['cancel']);
const { locale, messages, t } = useI18n();
const localeMsg = computed(() => messages.value[locale.value] as any);
const uiStore = useUIStore();
const activeTab = ref<ExternalAppKind>('image');
const selectedAppId = ref<string | null>(null);
const externalAppGroups = computed(() => ['image', 'video'].map((kind) => ({
  kind: kind as ExternalAppKind,
  label: kind === 'image'
    ? t('album.edit.images')
    : t('album.edit.videos'),
  apps: config.externalAppsFor(kind),
  defaultId: config.settings.externalApps?.[kind]?.defaultId || null,
})));
const activeGroup = computed(() =>
  externalAppGroups.value.find(group => group.kind === activeTab.value)!,
);
watch(activeTab, () => {
  selectedAppId.value = activeGroup.value.defaultId || null;
}, { immediate: true });

onMounted(() => {
  window.addEventListener('keydown', handleKeyDown);
  uiStore.pushInputHandler('ExternalAppsDialog');
});

onBeforeUnmount(() => {
  window.removeEventListener('keydown', handleKeyDown);
  uiStore.removeInputHandler('ExternalAppsDialog');
});

function close() {
  emit('cancel');
}

function handleKeyDown(event: KeyboardEvent) {
  if (event.key === 'Escape' && uiStore.isInputActive('ExternalAppsDialog')) {
    event.preventDefault();
    close();
  }
}

async function selectExternalApp(kind: ExternalAppKind) {
  if (config.externalAppsFor(kind).length >= MAX_EXTERNAL_APPS) return;
  let result: string | null = null;
  try {
    result = await pickExternalApp(kind === 'image'
      ? localeMsg.value.settings.advanced.external_app.external_image_editor
      : localeMsg.value.settings.advanced.external_app.external_video_app);
  } catch (error) {
    console.error('Failed to pick external app:', error);
  }
  if (!result) return;
  let displayName = '';
  try {
    displayName = await getExternalAppDisplayName(result);
  } catch {}

  const externalApps = config.settings.externalApps ??= {
    image: { defaultId: null, apps: [] },
    video: { defaultId: null, apps: [] },
  };
  const group = externalApps[kind];
  if (group.apps.length >= MAX_EXTERNAL_APPS || group.apps.some((app: any) => app.path === result)) return;

  const app = { id: `${kind}:${result}`, name: displayName, path: result };
  group.apps.push(app);
  if (!group.defaultId) group.defaultId = app.id;
}

function setDefaultExternalApp(kind: ExternalAppKind, id: string) {
  config.settings.externalApps[kind].defaultId = id;
  selectedAppId.value = id;
}

function removeExternalApp(kind: ExternalAppKind, id: string) {
  const group = config.settings.externalApps[kind];
  const path = group.apps.find((app: any) => app.id === id)?.path;
  group.apps = group.apps.filter((app: any) => app.id !== id);
  const stillUsed = (['image', 'video'] as const).some(other =>
    config.externalAppsFor(other).some((app: any) => app.path === path));
  if (path && !stillUsed) void forgetExternalApp(path);
  if (group.defaultId === id) group.defaultId = group.apps[0]?.id || null;
  if (selectedAppId.value === id) selectedAppId.value = group.defaultId || null;
}
</script>
