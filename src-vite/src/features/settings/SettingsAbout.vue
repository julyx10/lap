<template>
  <div class="flex flex-col items-start justify-start gap-4 h-full t-text-secondary cursor-default">

    <!-- logo -->
    <div class="px-2 flex w-full flex-row items-center justify-start gap-4">
      <div class="shrink-0">
        <img :src="iconLogo" class="w-20 h-20 select-none [-webkit-app-region:no-drag]" draggable="false" />
      </div>
      <div class="flex flex-col text-left">
        <h3 class="text-xl">{{ packageInfo.name }}</h3>
        <p class="mt-2 t-section-label">{{ $t('settings.about.package.app_description') }}</p>
      </div>
    </div>

    <!-- package info -->
    <div class="w-full px-2">
      <div class="space-y-3 py-4 text-left border-t border-line/10 ">
        <div class="grid grid-cols-[84px_1fr] items-start gap-3 text-sm">
          <div>{{ $t('settings.about.package.version') }}</div>
          <div>{{ displayVersion }}</div>
        </div>

        <div class="grid grid-cols-[84px_1fr] items-start gap-3 text-sm">
          <div>{{ $t('settings.about.package.build_time') }}</div>
          <div>{{ buildTime }}</div>
        </div>

        <div class="grid grid-cols-[84px_1fr] items-start gap-3 text-sm">
          <div>{{ $t('settings.about.package.license') }}</div>
          <div>{{ packageInfo.license }}</div>
        </div>

        <div class="grid grid-cols-[84px_1fr] items-center gap-1 text-sm">
          <div>{{ $t('settings.about.package.link') }}</div>
          <div class="flex flex-wrap items-center justify-start">
            <!-- <a
              :href="packageInfo.homepage"
              target="_blank"
              class="inline-flex items-center gap-1.5 rounded-box px-2 py-1 text-xs transition-colors hover:bg-surface/50 hover:text-brand"
            >
              <IconLink class="t-icon-size-sm" />
              <span>{{ $t('settings.about.package.website') }}</span>
            </a> -->
            <a
              :href="packageInfo.repository"
              target="_blank"
              class="inline-flex items-center gap-1.5 rounded-box px-2 py-1 text-xs transition-colors hover:bg-surface/50 hover:text-brand"
            >
              <IconGithub class="t-icon-size-sm" />
              <span>{{ $t('settings.about.package.github') }}</span>
            </a>
            <a
              :href="issuesUrl"
              target="_blank"
              class="inline-flex items-center gap-1.5 rounded-box px-2 py-1 text-xs transition-colors hover:bg-surface/50 hover:text-brand"
            >
              <IconFocus class="t-icon-size-sm" />
              <span>{{ $t('settings.about.package.feedback') }}</span>
            </a>
            <a
              :href="privacyUrl"
              target="_blank"
              class="inline-flex items-center gap-1.5 rounded-box px-2 py-1 text-xs transition-colors hover:bg-surface/50 hover:text-brand"
            >
              <IconLock class="t-icon-size-sm" />
              <span>{{ $t('settings.about.package.privacy') }}</span>
            </a>
          </div>
        </div>
        <div class="grid grid-cols-[84px_1fr] items-center gap-1 text-sm">
          <div>{{ $t('settings.about.package.sponsor') }}</div>
          <div class="flex items-center justify-start">
            <a
              href="https://ko-fi.com/julyx10"
              target="_blank"
              rel="noopener noreferrer"
              class="inline-flex items-center gap-1.5 rounded-box px-2 py-1 text-xs transition-colors hover:bg-surface/50 hover:text-brand"
            >
              <IconHeart class="t-icon-size-sm" />
              <span>{{ $t('settings.about.package.sponsor_action') }}</span>
            </a>
          </div>
        </div>
      </div>
    </div>

    <!-- updates -->
    <TSection as="div" class="w-full">
      <TSectionHeader>
        <template #title><span>{{ $t('settings.about.section_updates') }}</span></template>
      </TSectionHeader>
      <div class="t-section-row gap-4">
        <div class="min-w-0 flex-1 flex flex-col gap-0.5 text-sm leading-5">
          <div>{{ updateStatusText }}</div>
          <progress
            v-if="isDownloadingUpdate"
            class="progress progress-primary mt-1 h-1.5 w-full"
            :value="downloadPercent === null ? undefined : downloadPercent"
            max="100"
          ></progress>
        </div>
        <button
          class="btn btn-sm btn-ghost rounded-box bg-surface border border-line/30 t-text-secondary t-text-hover shrink-0"
          :disabled="isCheckingUpdate || isInstallingUpdate || isDownloadingUpdate"
          @click="handleUpdateAction"
        >
          <span v-if="isCheckingUpdate || isInstallingUpdate || isDownloadingUpdate" class="loading loading-spinner loading-xs"></span>
          <span v-else>{{ updateButtonText }}</span>
        </button>
      </div>
      <div class="t-section-row gap-4">
        <div class="flex flex-col gap-0.5 text-sm leading-5">
          <div>{{ $t('settings.general.auto_check_updates') }}</div>
        </div>
        <input type="checkbox" class="toggle toggle-primary toggle-sm" v-model="config.settings.autoCheckUpdates" />
      </div>
    </TSection>
  </div>
</template>

<script setup lang="ts">
import { computed, ref, onMounted } from 'vue';
import { useI18n } from 'vue-i18n';
import { getLocaleMessages } from '@/shared/lib/localeMessages';
import { getPackageInfo, getBuildTime } from '@/shared/api';
import { useAppUpdater } from '@/shared/platform/updater';
import TSection from '@/components/ui/TSection.vue';
import TSectionHeader from '@/components/ui/TSectionHeader.vue';
import { config } from '@/app/config';
import { IconGithub, IconLink, IconLock, IconFocus, IconHeart } from '@/shared/lib/icons';
import iconLogo from '@/assets/images/icon.png';

const packageInfo = ref<any>({
  name: '',
  description: '',
  version: '',
  commit_hash: '',
  license: '',
  authors: [],
  homepage: '',
  repository: ''
});
const buildTime = ref('');
const displayVersion = computed(() => {
  const version = packageInfo.value.version || '';
  const commitHash = packageInfo.value.commit_hash || packageInfo.value.commitHash || '';
  return commitHash ? `${version} (${commitHash})` : version;
});
const privacyUrl = computed(() => {
  const repo = packageInfo.value.repository || '';
  if (!repo) return 'https://github.com/julyx10/lap/blob/main/PRIVACY.md';
  return repo.endsWith('/') ? `${repo}blob/main/PRIVACY.md` : `${repo}/blob/main/PRIVACY.md`;
});
const issuesUrl = computed(() => {
  const repo = packageInfo.value.repository || '';
  if (!repo) return 'https://github.com/julyx10/lap/issues';
  return repo.endsWith('/') ? `${repo}issues` : `${repo}/issues`;
});
const { locale, messages } = useI18n();
const localeMsg = computed(() => getLocaleMessages(messages.value, locale.value));
const {
  isCheckingUpdate,
  isInstallingUpdate,
  isDownloadingUpdate,
  isUpdateReadyToRestart,
  updateAvailable,
  updateVersion,
  downloadProgressLabel,
  downloadPercent,
  checkError,
  updateButtonText,
  handleUpdateAction,
} = useAppUpdater(localeMsg, { toastPlacement: 'center', silent: true });

// Status line for the Updates section: reflects the current update state.
const updateStatusText = computed(() => {
  const au = localeMsg.value.settings.about.auto_update;
  if (isDownloadingUpdate.value) return downloadProgressLabel.value;
  if (isInstallingUpdate.value) return au.installing;
  if (isCheckingUpdate.value) return au.checking;
  if (checkError.value) return checkError.value;
  if (isUpdateReadyToRestart.value) return au.update_installed_waiting_restart;
  if (updateAvailable.value && updateVersion.value) {
    return au.new_version_available.replace('{version}', updateVersion.value);
  }
  return au.latest_version;
});

onMounted(async () => {
  try {
    packageInfo.value = await getPackageInfo();
    const time = await getBuildTime();
    buildTime.value = time || '';
  } catch (error) {
    console.error('Failed to load about info:', error);
  }
});
</script>
