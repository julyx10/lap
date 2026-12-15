<template>
  
  <div class="w-screen h-screen flex flex-col overflow-hidden select-none bg-base-300 text-base-content/70">
    <transition name="fade">
      <div
        v-if="isSwitchingLibrary"
        class="absolute inset-0 z-60 bg-base-300/60 backdrop-blur-sm flex items-center justify-center"
      >
        <span class="loading loading-spinner loading-lg text-primary"></span>
      </div>
    </transition>

    <!-- Title Bar -->
    <TitleBar v-if="showDesktopTitleBar" titlebar="Lap" viewName="Home" :icon="iconLogo"/>

    <!-- Main Content -->
    <div class="flex-1 flex overflow-hidden">

      <div v-if="!uiStore.isFullScreen" class="relative z-10 flex shrink-0 transition-transform duration-200 ease-in-out motion-reduce:transition-none"
        :class="{ 'overflow-hidden': !sidebarVisualVisible }" :inert="!showPanel"
        :style="{ width: sidebarLayoutVisible ? `calc(${leftPanelLayoutExpanded ? leftPanelWidth : sidebarRailWidth} + ${sidebarInset})` : '0px', transform: sidebarVisualVisible ? 'translateX(0)' : `translateX(calc(-100% - ${sidebarInset}))` }">
      <!-- left pane -->
      <div
        v-if="!uiStore.isFullScreen && sidebarMounted"
        ref="leftPanelRootRef"
        tabindex="-1"
        :class="[
          'relative flex my-1 ml-1 z-10 select-none outline-none',
          !sidebarFullHeight && isMac ? 'mt-12 mb-8': '',
        ]"
        :style="{ width: leftPanelLayoutExpanded ? leftPanelWidth : sidebarRailWidth, marginLeft: sidebarInset }"
        data-tauri-drag-region
        @focus="uiStore.setActivePane('left-sidebar')"
      >
          <div
            class="absolute inset-y-0 left-0 bg-base-200 rounded-box"
            :class="isDraggingSplitter ? '' : 'transition-[width] duration-200 ease-in-out'"
            :style="{ width: leftPanelVisualExpanded ? leftPanelWidth : sidebarRailWidth }"
          ></div>

          <!-- side bar -->
          <div 
            class="fixed min-w-16 bottom-10 z-10 flex flex-col items-center space-y-1"
            :style="{ top: showDesktopTitleBar ? '1rem' : '3.5rem', minWidth: sidebarRailWidth }"
            data-tauri-drag-region
          >
            <div v-for="item in visibleButtons" :key="item.index">
              <TButton
                :buttonSize="'large'"
                :icon="item.icon"
                text=""
                :tooltip="(item as any).tooltip || item.text"
                tooltipPlacement="right"
                :selected="config.main.sidebarIndex === item.index"
                :disabled="item.disabled"
                @click="clickSidebar(item.index)"
              />
            </div>

            <div class="flex-1"></div>

            <TButton 
              class="mt-auto"
              :class="showDebugBadge ? 'text-warning': ''"
              :buttonSize="'large'" 
              :icon="IconSettings" 
              text=""
              :tooltip="$t('sidebar.settings')"
              tooltipPlacement="right"
              @click="clickSettings"
            />
          </div>

          <!-- Clip the moving pane at the icon rail; keep the rail stationary. -->
          <div class="absolute inset-y-0 overflow-hidden"
            :class="{ 'pointer-events-none': !leftPanelVisualExpanded }"
            :style="{ left: sidebarRailWidth, width: `calc(${Number(config.leftPanel.width || 260) / 16}rem - ${sidebarRailWidth})` }"
            :inert="!showLeftPane">
          <div class="absolute inset-0 transition-transform duration-200 ease-in-out motion-reduce:transition-none"
            :class="leftPanelVisualExpanded ? 'translate-x-0' : '-translate-x-full'">
          <!-- library title -->
          <div
            v-if="leftPanelMounted || databaseCorrupted"
            class="absolute top-0 inset-x-0 z-10 h-10 pl-3 pr-1 border-b border-base-content/5 flex items-center gap-1"
            data-tauri-drag-region
          >
            <ContextMenu class="min-w-0" :menuItems="getLibraryMenuItems">
              <template #trigger="{ toggle }">
                <button
                  class="h-7 min-w-0 max-w-full px-2 flex items-center gap-1.5 rounded-box bg-base-100/30 border border-base-content/5 text-sm font-medium text-base-content hover:bg-base-100/60 hover:border-base-content/10 cursor-pointer transition-colors"
                  @click="toggle"
                >
                  <IconStack class="w-4 h-4 shrink-0 text-base-content/60" />
                  <span class="truncate max-w-32">{{ currentLibrary?.name || 'Library' }}</span>
                  <IconSelector class="w-3.5 h-3.5 shrink-0 text-base-content/50" />
                </button>
              </template>
            </ContextMenu>
            <div class="flex-1"></div>
            <button
              v-if="updateAvailable || isInstallingUpdate || isUpdateReadyToRestart || isReleaseNoteVisible"
              class="badge badge-sm border-0 p-2 font-medium transition-colors shrink-0"
              :class="isUpdateActionEnabled ? 'badge-primary cursor-pointer' : 'badge-neutral/60 cursor-default'"
              :disabled="isInstallingUpdate"
              :title="updateButtonTooltip"
              @click="handleUpdateAction"
            >
              <span v-if="isInstallingUpdate" class="loading loading-spinner loading-xs"></span>
              <span>{{ updateButtonText }}</span>
            </button>
            <TButton :icon="IconLeftPaneOff"
              :tooltip="$t('sidebar.hide_sidebar')" :shortcut="sidebarShortcut"
              @click="toggleSidebar" />
          </div>

          <!-- panel-->
          <div
            v-if="leftPanelMounted || libraryEmpty"
            class="absolute inset-0 pt-10 px-1 border-l border-base-content/5 flex flex-col overflow-hidden"
          >

            <!-- Component panel (flex-1 to fill remaining space) -->
            <div
              class="min-h-0 flex-1 overflow-hidden"
              :class="libConfig.activePane === 'collection' ? 'sidebar-pane-inactive' : ''"
              @mousedown.capture="activateMainPanel"
            >
              <component v-if="databaseCorrupted === false" ref="panelRef" 
                :key="libraryVersion"
                :is="activeSidebarButton.component"
                :titlebar="activeSidebarButton.text"
                v-bind="activeSidebarButton.props || {}"
              />
            </div>
            <div
              v-if="databaseCorrupted === false && showBottomCollectionTray && config.collectionTray.expanded"
              class="h-1 -mx-1 shrink-0 cursor-row-resize splitter-indicator splitter-horizontal"
              :class="{ 'splitter-dragging': isDraggingCollectionSplitter }"
              @mousedown="startDraggingCollectionSplitter"
            ></div>
            <CollectionTray
              v-if="databaseCorrupted === false && showBottomCollectionTray"
              :class="[
                'overflow-hidden -mx-1',
                isDraggingCollectionSplitter ? '' : 'transition-[height] duration-200 ease-out',
                config.collectionTray.expanded ? '' : 'h-10',
              ]"
              :style="collectionTrayStyle"
              :expanded="config.collectionTray.expanded"
              @toggle-expanded="toggleCollectionTray"
            />
          </div>
          </div>
          </div>
        </div>
      
      </div>

      <!-- splitter -->
      <div v-if="!uiStore.isFullScreen && sidebarLayoutVisible"
        class="w-1 shrink-0"
        :class="{
          'cursor-col-resize splitter-indicator splitter-vertical': leftPanelLayoutExpanded,
          'splitter-dragging': leftPanelLayoutExpanded && isDraggingSplitter,
        }" 
        @mousedown="startDraggingSplitter"
        @mouseup="stopDraggingSplitter"
      ></div>
       
      <!-- content area -->
      <div 
        :class="[
          'flex-1 flex relative z-0',
          showDesktopTitleBar ? 'rounded-tl-box' : '',
        ]"
      >
        <div v-if="databaseCorrupted" class="flex-1 flex flex-col items-center justify-center gap-3 p-8 text-center" role="alert">
          <h2 class="text-lg font-medium">{{ $t('library.database_corrupted') }}</h2>
          <p class="text-sm text-base-content/50">{{ $t('library.database_corrupted_hint') }}</p>
        </div>
        <TButton v-if="databaseCorrupted && !showPanel && !uiStore.isFullScreen"
          class="absolute top-2 z-10" :class="isMac ? 'left-[72px]' : 'left-2'"
          :icon="IconLeftPaneOn" :tooltip="$t('sidebar.show_sidebar')" :shortcut="sidebarShortcut"
          @click="toggleSidebar" />
        <Content v-else-if="databaseCorrupted === false" ref="contentRef" :key="libraryVersion" :titlebar="activeSidebarButton.text" :libraryEmpty="libraryEmpty" @startup-ready="finishStartup">
          <template v-if="!showPanel && !uiStore.isFullScreen" #title-leading>
            <TButton :icon="IconLeftPaneOn" :tooltip="$t('sidebar.show_sidebar')" :shortcut="sidebarShortcut"
              @click="toggleSidebar" />
            <IconSeparator class="-ml-2 -mr-1 size-6 shrink-0 text-base-content/15" aria-hidden="true" />
          </template>
        </Content>
      </div>
    </div>

    <!-- logo -->
    <!-- <div class="fixed bottom-2 left-6 text-xs text-base-content/30">
      <span>{{ appName }}</span>
    </div> -->

    <!-- Manage Libraries Dialog -->
    <ManageLibraries
      v-if="showManageLibraries"
      @ok="onManageLibrariesOk"
      @updated="onManageLibrariesUpdated"
      @cancel="showManageLibraries = false"
    />
  </div>

</template>

<script setup lang="ts">
import { defineAsyncComponent, ref, computed, onBeforeUnmount, onMounted, watch, nextTick } from 'vue';
import { useI18n } from 'vue-i18n';
import { emit, listen } from '@tauri-apps/api/event';
import { WebviewWindow } from '@tauri-apps/api/webviewWindow';
import { getName } from '@tauri-apps/api/app';
import { invoke } from '@tauri-apps/api/core';
import { applyAlbumAccess, recheckOfflineAlbums } from '@/common/albumRecovery';
import { config, libConfig } from '@/common/config';
import { useAppUpdater } from '@/common/updater';
import { useUIStore } from '@/stores/uiStore';
import { isWin, isMac, isLinux, SCALE_VALUES } from '@/common/utils';
import { getShortcutLabel, matchesShortcut, ShortcutPlatform } from '@/common/shortcuts';
import { SIDEBAR, SETTINGS_TAB, SETTINGS_BASE_WIDTH, SETTINGS_BASE_HEIGHT, PANEL_ANIMATION_MS } from '@/common/constants';
import { getAppConfig, getLibraryVisibleCounts, switchLibrary, cancelIndexing, cancelFaceIndex, healMissingThumbnails } from '@/common/api';
import { shouldHealAtStartup } from '@/common/thumbHeal';

// vue components
import Library from '@/components/Library.vue';
import AlbumList from '@/components/AlbumList.vue';
const SmartAlbumList = defineAsyncComponent(() => import('@/components/SmartAlbumList.vue'));
const Tag = defineAsyncComponent(() => import('@/components/Tag.vue'));
const Calendar = defineAsyncComponent(() => import('@/components/Calendar.vue'));
const Location = defineAsyncComponent(() => import('@/components/Location.vue'));
const Person = defineAsyncComponent(() => import('@/components/Person.vue'));
const Camera = defineAsyncComponent(() => import('@/components/Camera.vue'));

import TitleBar from '@/components/TitleBar.vue';
import TButton from '@/components/TButton.vue';
import Content from '@/components/Content.vue';
import ContextMenu from '@/components/ContextMenu.vue';
import CollectionTray from '@/components/CollectionTray.vue';
const ManageLibraries = defineAsyncComponent(() => import('@/components/ManageLibraries.vue'));
import iconLogo from '@/assets/images/icon.png';

import {
  IconTag,
  IconLocation,
  IconPerson,
  IconCamera,
  IconSearch,
  IconSettings,
  IconDot,
  IconPhotoAll,
  IconSelector,
  IconStack,
  IconCalendar,
  IconFolders,
  IconFolderCog, IconLeftPaneOn, IconLeftPaneOff, IconSeparator
} from '@/common/icons';

const isSwitchingLibrary = ref(false);
const libraryVersion = ref(0);
const libraryEmpty = ref(false);
// Mount library components only after the startup corruption check has completed.
const databaseCorrupted = ref<boolean | null>(null);
// Startup probe, issued immediately on mount so the Content gate (databaseCorrupted === false)
// does not wait behind listener registration and getAppConfig. Consumed once by the first
// checkLibraryEmpty; library switches probe afresh.
let startupCorruptionProbe: Promise<boolean> | null = null;

const checkLibraryEmpty = async () => {
  // Guard the corruption probe so this function never rejects: it is called fire-and-forget from
  // onMounted / the albums-refreshed listener, and awaited before the switching lock is released
  // and before emit('library-switched'). An unhandled rejection there would stick the overlay or
  // skip the switch notification. On IPC failure, keep the previous (non-corrupt) behaviour.
  try {
    databaseCorrupted.value = await (startupCorruptionProbe ?? invoke<boolean>('is_database_corrupted').catch(() => false));
    startupCorruptionProbe = null;
  } catch {
    databaseCorrupted.value = false;
  }
  if (databaseCorrupted.value) {
    libraryEmpty.value = false;
    // Note: do NOT force showPanel here — it writes the persisted config.leftPanel.show and would
    // leave the panel expanded after switching back to a healthy library. The library menu is kept
    // reachable while corrupt via `v-if="leftPanelMounted || databaseCorrupted"` in the template.
    return;
  }
  try {
    const albums = await invoke<any[]>('get_all_albums', { refreshAccessibility: false });
    libraryEmpty.value = (albums?.length ?? 0) === 0;
    if (libraryEmpty.value) {
      config.main.sidebarIndex = SIDEBAR.ALBUM;
    }
  } catch {
    libraryEmpty.value = false;
  }
};

/// i18n
const { locale, messages } = useI18n();
const localeMsg = computed(() => messages.value[locale.value] as any);

const uiStore = useUIStore();

// Panel component ref
const panelRef = ref<any>(null);
const contentRef = ref<any>(null);
const leftPanelRootRef = ref<HTMLElement | null>(null);
const showPanel = computed({
  get: () => config.leftPanel.show,
  set: (value: boolean) => { config.leftPanel.show = value; },
});

// Panel expansion is local; whole-sidebar visibility keeps its existing setting.
const showLeftPane = ref(true);
const sidebarShortcut = getShortcutLabel('app.sidebar.toggle');
function toggleSidebar() { showPanel.value = !showPanel.value; }

const sidebarMounted = ref(showPanel.value);
const sidebarVisualVisible = ref(showPanel.value);
const sidebarLayoutVisible = ref(showPanel.value);
let sidebarAnimationTimer: ReturnType<typeof setTimeout> | null = null;
let sidebarAnimationVersion = 0;
watch(showPanel, async visible => {
  const version = ++sidebarAnimationVersion;
  if (sidebarAnimationTimer) clearTimeout(sidebarAnimationTimer);
  sidebarAnimationTimer = null;
  if (visible) {
    sidebarMounted.value = true;
    sidebarLayoutVisible.value = true;
    await nextTick();
    await new Promise<void>(resolve => requestAnimationFrame(() => resolve()));
    if (version !== sidebarAnimationVersion) return;
    sidebarVisualVisible.value = true;
    await contentRef.value?.refreshCenteredGridLayout?.();
  } else {
    if (uiStore.activePane === 'left-sidebar') contentRef.value?.focusContent?.();
    sidebarVisualVisible.value = false;
    sidebarAnimationTimer = setTimeout(async () => {
      if (version !== sidebarAnimationVersion) return;
      sidebarAnimationTimer = null;
      sidebarLayoutVisible.value = false;
      sidebarMounted.value = false;
      await nextTick();
      await contentRef.value?.refreshCenteredGridLayout?.();
    }, PANEL_ANIMATION_MS);
  }
});

const leftPanelMounted = ref(showLeftPane.value);
const leftPanelVisualExpanded = ref(showLeftPane.value);
const leftPanelLayoutExpanded = ref(showLeftPane.value);
const sidebarFullHeight = ref(showLeftPane.value);
let leftPanelAnimationTimer: ReturnType<typeof setTimeout> | null = null;
let leftPanelAnimationVersion = 0;

function clearLeftPanelAnimationTimer() {
  if (leftPanelAnimationTimer) {
    clearTimeout(leftPanelAnimationTimer);
    leftPanelAnimationTimer = null;
  }
}

async function commitLeftPanelLayout(expanded: boolean) {
  leftPanelLayoutExpanded.value = expanded;
  await nextTick();
  await contentRef.value?.refreshCenteredGridLayout?.();
}

watch(showLeftPane, async (expanded) => {
  clearLeftPanelAnimationTimer();
  const animationVersion = ++leftPanelAnimationVersion;

  if (expanded) {
    sidebarFullHeight.value = true;
    leftPanelMounted.value = true;
    await nextTick();
    await new Promise<void>(resolve => requestAnimationFrame(() => resolve()));
    if (animationVersion !== leftPanelAnimationVersion) return;
    leftPanelVisualExpanded.value = true;
    leftPanelAnimationTimer = setTimeout(() => {
      if (animationVersion !== leftPanelAnimationVersion) return;
      leftPanelAnimationTimer = null;
      void commitLeftPanelLayout(true);
    }, PANEL_ANIMATION_MS);
    return;
  }

  leftPanelVisualExpanded.value = false;
  leftPanelAnimationTimer = setTimeout(() => {
    if (animationVersion !== leftPanelAnimationVersion) return;
    leftPanelAnimationTimer = null;
    sidebarFullHeight.value = false;
    void commitLeftPanelLayout(false).then(() => {
      if (animationVersion !== leftPanelAnimationVersion) return;
      leftPanelMounted.value = false;
    });
  }, PANEL_ANIMATION_MS);
});

// Library state
interface Library {
  id: string;
  name: string;
  created_at: number;
  hidden: boolean;
}

interface AppConfig {
  current_library_id: string;
  libraries: Library[];
}

const appConfig = ref<AppConfig | null>(null);
const currentLibrary = computed(() => 
  appConfig.value?.libraries.find(l => l.id === appConfig.value?.current_library_id) || null
);

// Manage Libraries dialog state
const showManageLibraries = ref(false);
const showDesktopTitleBar = isWin || isLinux;
// Native macOS window buttons do not scale with the root font size.
const sidebarRailWidth = isMac ? '64px' : '4rem';
const sidebarInset = isMac ? '4px' : '0.25rem';

/// Splitter for resizing the left pane
const isDraggingSplitter = ref(false);
const isDraggingCollectionSplitter = ref(false);

const appName = ref('');
const showDebugBadge = import.meta.env.DEV;
let unlistenOpenPreferences: (() => void) | null = null;
let unlistenOpenAbout: (() => void) | null = null;
let unlistenAlbumsRefreshed: (() => void) | null = null;
let unlistenAddAlbumRequested: (() => void) | null = null;
let unlistenEditAlbumRequested: (() => void) | null = null;
// Native Edit menu "Select All" routes to the photo selection via the backend event.
let unlistenMenuSelectAll: (() => void) | null = null;
const shortcutPlatform: ShortcutPlatform = isMac ? 'mac' : (isLinux ? 'linux' : 'windows');
const {
  updateAvailable,
  isCheckingUpdate,
  isInstallingUpdate,
  isUpdateReadyToRestart,
  isReleaseNoteVisible,
  updateButtonTooltip,
  updateButtonText,
  isUpdateActionEnabled,
  checkForUpdates,
  handleUpdateAction,
} = useAppUpdater(localeMsg);

// buttons
const buttons = computed(() =>  [
  { index: SIDEBAR.LIBRARY, icon: IconPhotoAll, component: Library, text: localeMsg.value.sidebar.library },
  { index: SIDEBAR.ALBUM, icon: IconFolders, component: AlbumList, text: localeMsg.value.sidebar.album, props: { selectionSource: 'album' } },
  { index: SIDEBAR.SMART_ALBUM, icon: IconFolderCog, component: SmartAlbumList, text: localeMsg.value.album.smart_album_list },
  { index: SIDEBAR.CALENDAR, icon: IconCalendar, component: Calendar, text: localeMsg.value.sidebar.calendar },
  { index: SIDEBAR.TAG, icon: IconTag, component: Tag, text: localeMsg.value.sidebar.tag },
  { index: SIDEBAR.PERSON, icon: IconPerson, component: Person, text: localeMsg.value.sidebar.people, hidden: !config.settings.face.enabled },
  { index: SIDEBAR.LOCATION, icon: IconLocation, component: Location, text: localeMsg.value.sidebar.location },
  { index: SIDEBAR.CAMERA, icon: IconCamera, component: Camera, text: localeMsg.value.sidebar.camera },
]);

const activeSidebarButton = computed(() =>
  buttons.value.find(item => item.index === config.main.sidebarIndex) || buttons.value[SIDEBAR.LIBRARY]
);

const leftPanelWidth = computed(() =>
  `${(Number(config.leftPanel.width || 260) / 16).toFixed(2)}rem`
);

const visibleButtons = computed(() =>
  buttons.value
    .map((item) => ({ ...item, disabled: libraryEmpty.value && item.index !== SIDEBAR.ALBUM }))
    .filter(item => !item.hidden)
    .sort((a, b) => a.index - b.index)
);

watch(() => config.settings.face.enabled, (enabled) => {
  if (!enabled && config.main.sidebarIndex === SIDEBAR.PERSON) {
    config.main.sidebarIndex = SIDEBAR.ALBUM;
  }
});

watch(() => config.libraryChangedVersion, async () => {
  appConfig.value = await getAppConfig();
});

const libraryFileCounts = ref<Record<string, number | null>>({});
let libraryCountsRefreshing = false;
function getLibraryMenuItems() {
  if (!libraryCountsRefreshing) {
    libraryCountsRefreshing = true;
    void Promise.all((appConfig.value?.libraries || []).filter(lib => !lib.hidden).map(async lib => {
      const counts = await getLibraryVisibleCounts(lib.id);
      libraryFileCounts.value[lib.id] = counts?.all ?? null;
    })).finally(() => { libraryCountsRefreshing = false; });
  }
  return libraryMenuItems.value;
}

const libraryMenuItems = computed(() => {
  const items: any[] = [];
  
  // Add all libraries for switching
  if (appConfig.value?.libraries) {
    for (const lib of appConfig.value.libraries) {
      if (lib.hidden) continue; // Skip hidden libraries
      const isSelected = lib.id === appConfig.value.current_library_id;
      items.push({
        label: lib.name,
        // ContextMenu snapshots items on open; a getter keeps its badge reactive.
        get count() {
          const count = libraryFileCounts.value[lib.id];
          return count === 0 ? undefined : count === null ? '—' : count?.toLocaleString(locale.value) ?? '…';
        },
        icon: isSelected ? IconDot : null,
        action: () => {
          if (!isSelected) {
            doSwitchLibrary(lib.id);
          }
        }
      });
    }
  }
  items.push({
    label: "-",
    action: () => {}
  });
  items.push({
    label: localeMsg.value.menu.library.manage,
    // icon: IconEdit,
    action: () => {
      showManageLibraries.value = true;
    }
  });
  return items;
});

let startupFinished = false;
function handleAccessRecovery() {
  if (isSwitchingLibrary.value || databaseCorrupted.value !== false) return;
  void recheckOfflineAlbums();
}

async function finishStartup() {
  if (startupFinished) return;
  startupFinished = true;
  uiStore.startupReady = true;
  // Nothing is indexing at this point, so this is the other natural moment to heal
  // cataloged files that never got a thumbnail row (scans finish rarely). The pass is a
  // full anti-join, so it runs weekly here rather than on every launch; scan completion
  // covers new files immediately.
  if (shouldHealAtStartup({ now: Date.now(), last: config.settings.thumbHealAt })) {
    config.settings.thumbHealAt = Date.now();
    void healMissingThumbnails();
  }
  performance.mark('startup-first-content-ready');
  void invoke('finish_startup', { model: config.settings.imageSearch.model || 0 }).catch(console.error);
  if (config.settings.autoCheckUpdates !== false) void checkForUpdates(false);
}
watch(databaseCorrupted, corrupted => {
  if (!corrupted) return;
  // Keep the library switcher reachable without changing persisted sidebar visibility.
  showLeftPane.value = true;
  void nextTick(() => requestAnimationFrame(() => requestAnimationFrame(() => finishStartup())));
});

// Migrate the removed Search destination, including asynchronously restored settings.
watch(() => config.main.sidebarIndex, index => {
  if (index === SIDEBAR.SEARCH) config.main.sidebarIndex = SIDEBAR.LIBRARY;
}, { immediate: true, flush: 'sync' });

onMounted(async () => {
  window.addEventListener('keydown', handleHomeKeyDown);
  // Fire the corruption probe first: it gates Content mounting and must not queue behind
  // listener registration and the config fetch below.
  startupCorruptionProbe = invoke<boolean>('is_database_corrupted').catch(() => false);
  const register = (event: string, handler: any) => listen(event, handler)
    .then((unlisten: any) => { return unlisten; });
  const configFetch = getAppConfig()
    .then((value: any) => { appConfig.value = value; })
    .catch(() => {});
  await Promise.all([
    register('app-open-preferences', () => { void clickSettings(); })
      .then((unlisten: any) => { unlistenOpenPreferences = unlisten; }),
    register('app-open-about', () => { void clickSettings(SETTINGS_TAB.ABOUT); })
      .then((unlisten: any) => { unlistenOpenAbout = unlisten; }),
    register('menu-select-all', () => { contentRef.value?.selectAll?.(); })
      .then((unlisten: any) => { unlistenMenuSelectAll = unlisten; }),
    register('add-album-requested', async () => {
      if (config.main.sidebarIndex !== SIDEBAR.ALBUM) config.main.sidebarIndex = SIDEBAR.ALBUM;
      await nextTick();
      (panelRef.value as any)?.clickNewAlbum?.();
    }).then((unlisten: any) => { unlistenAddAlbumRequested = unlisten; }),
    register('edit-album-requested', async (event: any) => {
      const albumId = Number(event.payload?.albumId || 0);
      if (albumId <= 0) return;
      if (config.main.sidebarIndex !== SIDEBAR.ALBUM) config.main.sidebarIndex = SIDEBAR.ALBUM;
      showPanel.value = true;
      showLeftPane.value = true;
      await nextTick();
      (panelRef.value as any)?.openAlbumEdit?.(albumId);
    }).then((unlisten: any) => { unlistenEditAlbumRequested = unlisten; }),
    register('albums-refreshed', async (event: any) => {
      const libraryId = event.payload?.libraryId || libConfig._libraryId;
      if (libraryId !== libConfig._libraryId) return;
      for (const album of event.payload?.albums || []) {
        if (typeof album.is_accessible === 'boolean') {
          await applyAlbumAccess(album, album.is_accessible, libraryId);
        }
      }
      void checkLibraryEmpty();
    }).then((unlisten: any) => { unlistenAlbumsRefreshed = unlisten; }),
    configFetch,
  ]);

  void checkLibraryEmpty();
  window.addEventListener('focus', handleAccessRecovery);

  try {
    const name = await getName();
    if (name) appName.value = name;
  } catch (e) {
    console.error('Failed to get app name:', e);
  }

});

onBeforeUnmount(() => {
  sidebarAnimationVersion++;
  leftPanelAnimationVersion++;
  if (sidebarAnimationTimer) clearTimeout(sidebarAnimationTimer);

  window.removeEventListener('focus', handleAccessRecovery);
  clearLeftPanelAnimationTimer();
  window.removeEventListener('keydown', handleHomeKeyDown);
  document.removeEventListener('mousemove', handleCollectionMouseMove);
  document.removeEventListener('mouseup', stopDraggingCollectionSplitter);
  unlistenOpenPreferences?.();
  unlistenOpenPreferences = null;
  unlistenMenuSelectAll?.();
  unlistenMenuSelectAll = null;
  unlistenOpenAbout?.();
  unlistenOpenAbout = null;
  unlistenAlbumsRefreshed?.();
  unlistenAlbumsRefreshed = null;
  unlistenAddAlbumRequested?.();
  unlistenAddAlbumRequested = null;
  unlistenEditAlbumRequested?.();
  unlistenEditAlbumRequested = null;
});

function handleHomeKeyDown(event: KeyboardEvent) {
  const target = event.target as HTMLElement | null;
  if (target?.tagName === 'INPUT' || target?.tagName === 'TEXTAREA' || target?.isContentEditable) {
    return;
  }

  if (event.key === 'Tab' && uiStore.inputStack.length === 0) {
    event.preventDefault();
    event.stopPropagation();
    if (uiStore.activePane === 'left-sidebar' || !showPanel.value || !leftPanelRootRef.value) {
      contentRef.value?.focusContent?.();
    } else {
      uiStore.setActivePane('left-sidebar');
      const albumListRoot = leftPanelRootRef.value.querySelector<HTMLElement>('[data-album-list-root="true"]');
      const folderTreeRoot = albumListRoot?.querySelector<HTMLElement>(
        '[data-selected-album-folder="true"] [data-folder-tree-root="true"]',
      );
      (folderTreeRoot || albumListRoot || leftPanelRootRef.value).focus({ preventScroll: true });
    }
    return;
  }

  if (matchesShortcut('app.search', event, shortcutPlatform)) {
    event.preventDefault();
    event.stopPropagation();
    if (!libraryEmpty.value && !databaseCorrupted.value) {
      window.dispatchEvent(new CustomEvent('focus-toolbar-search'));
    }
    return;
  }

  if (!matchesShortcut('app.sidebar.toggle', event, shortcutPlatform)) {
    return;
  }

  event.preventDefault();
  event.stopPropagation();
  toggleSidebar();
}

const doSwitchLibrary = async (libraryId: string) => {
  try {
    isSwitchingLibrary.value = true;
    databaseCorrupted.value = null;

    // Save current library state before switching. Index progress is runtime-only.
    await libConfig.saveNow();

    // Prevent auto-save during shutdown of the current library's background work.
    libConfig._initialized = false;

    // Cancel any running indexing before switching
    if (libConfig.index.status > 0 && libConfig.index.albumQueue.length > 0) {
      const queueCopy = [...libConfig.index.albumQueue];
      for (const albumId of queueCopy) {
        await cancelIndexing(albumId);
      }
    }
    
    // Cancel face indexing if running
    await cancelFaceIndex();
    
    await switchLibrary(libraryId);

    // Reload library state in-place (no page reload)
    await libConfig.reload();
    appConfig.value = await getAppConfig();
    libraryVersion.value++;
    // Settle the corruption/empty state before notifying, so `library-switched` listeners see a
    // resolved databaseCorrupted (matches onManageLibrariesOk's ordering).
    await checkLibraryEmpty();
    await emit('library-switched');
  } catch (error) {
    libConfig._initialized = true;
    console.error('Failed to switch library:', error);
    // Still settle state after a failed switch so the UI reflects the current library.
    await checkLibraryEmpty();
  } finally {
    isSwitchingLibrary.value = false;
  }
};

const onManageLibrariesOk = async () => {
  const oldLibId = appConfig.value?.current_library_id;
  appConfig.value = await getAppConfig();
  showManageLibraries.value = false;

  if (oldLibId && appConfig.value?.current_library_id !== oldLibId) {
    isSwitchingLibrary.value = true;
    databaseCorrupted.value = null;
    try {
      // The backend has already switched; reload in-place.
      await libConfig.reload();
      libraryVersion.value++;
      await checkLibraryEmpty();
      await emit('library-switched');
    } finally {
      isSwitchingLibrary.value = false;
    }
  }
};

const onManageLibrariesUpdated = async () => {
  appConfig.value = await getAppConfig();
};

// click sidebar
function clickSidebar(index: number) {
  // While the library is corrupt the panel <component> is unmounted; ignore navigation so we don't
  // silently mutate the persisted sidebarIndex and dead-end in a blank pane.
  if (databaseCorrupted.value) return;
  activateMainPanel();
  if (libraryEmpty.value && index !== SIDEBAR.ALBUM) return;
  if (config.main.sidebarIndex === index) {
    showLeftPane.value = !showLeftPane.value;
  } else {
    showLeftPane.value = true;
    config.main.sidebarIndex = index;
  }
}

function activateMainPanel() {
  libConfig.activePane = 'main';
}

// Dragging the splitter
function startDraggingSplitter(event: MouseEvent) {
  if(!leftPanelLayoutExpanded.value || !showPanel.value) return; // no expanded left pane

  isDraggingSplitter.value = true;
  document.addEventListener('mousemove', handleMouseMove);
  document.addEventListener('mouseup', stopDraggingSplitter);
}

// Stop dragging the splitter
function stopDraggingSplitter(event: MouseEvent) {
  isDraggingSplitter.value = false;
  document.removeEventListener('mousemove', handleMouseMove);
  document.removeEventListener('mouseup', stopDraggingSplitter);
}

// Handle mouse move event
function handleMouseMove(event: MouseEvent) {
  if (isDraggingSplitter.value) {
    const pointerX = event.clientX;
    const maxLeftPaneWidth = window.innerWidth / 2;
    const scale = Number(config.settings.scale || 1);
    config.leftPanel.width = Math.round(Math.max(160, Math.min(pointerX, maxLeftPaneWidth)) / scale) - 5;
  }
}

const collectionTrayStyle = computed(() => {
  if (!config.collectionTray.expanded) return {};
  return { height: `${config.collectionTray.height}px` };
});

const showBottomCollectionTray = computed(() =>
  showLeftPane.value &&
  config.libraryPanel.collections !== false &&
  !libraryEmpty.value
);

function toggleCollectionTray() {
  config.collectionTray.expanded = !config.collectionTray.expanded;
}

function startDraggingCollectionSplitter(event: MouseEvent) {
  if (!config.collectionTray.expanded) return;
  event.preventDefault();
  isDraggingCollectionSplitter.value = true;
  document.addEventListener('mousemove', handleCollectionMouseMove);
  document.addEventListener('mouseup', stopDraggingCollectionSplitter);
}

function stopDraggingCollectionSplitter() {
  isDraggingCollectionSplitter.value = false;
  document.removeEventListener('mousemove', handleCollectionMouseMove);
  document.removeEventListener('mouseup', stopDraggingCollectionSplitter);
}

function handleCollectionMouseMove(event: MouseEvent) {
  if (!isDraggingCollectionSplitter.value || !leftPanelRootRef.value) return;
  const rect = leftPanelRootRef.value.getBoundingClientRect();
  const headerHeight = 52;
  const minMainPanelHeight = 160;
  const minTrayHeight = 120;
  const maxTrayHeight = Math.max(minTrayHeight, rect.height - headerHeight - minMainPanelHeight);
  const nextHeight = rect.bottom - event.clientY - 2;
  config.collectionTray.height = Math.max(minTrayHeight, Math.min(nextHeight, maxTrayHeight));
}

/// click settings icon
async function clickSettings(tabIndex?: number) {
  if (typeof tabIndex === 'number') {
    config.settings.tabIndex = tabIndex;
    await emit('settings-settingsTabIndex-changed', tabIndex);
  }

  // Reuse an existing settings window if it can be shown; otherwise destroy it
  // and create a fresh one. Re-showing a closed transparent window can fail
  // silently on Windows, so never swallow the failure.
  let settingsWindow: WebviewWindow | null = null;
  try {
    settingsWindow = await WebviewWindow.getByLabel('settings');
  } catch (error) {
    console.error('Failed to look up settings window:', error);
  }

  if (settingsWindow) {
    try {
      if (isWin && await settingsWindow.isMinimized()) {
        await settingsWindow.unminimize();
      }
      await settingsWindow.show();
      if (isWin) {
        await settingsWindow.setFocus();
      }
      return;
    } catch (error) {
      console.error('Failed to show existing settings window, recreating:', error);
      try {
        await settingsWindow.destroy();
      } catch (destroyError) {
        console.error('Failed to destroy stale settings window:', destroyError);
      }
    }
  }

  const options: any = {
    url: '/settings',
    title: 'Settings',
    width: Math.round(SETTINGS_BASE_WIDTH * getSettingsWindowScale()),
    height: Math.round(SETTINGS_BASE_HEIGHT * getSettingsWindowScale()),
    minWidth: Math.round(SETTINGS_BASE_WIDTH * getSettingsWindowScale()),
    minHeight: Math.round(SETTINGS_BASE_HEIGHT * getSettingsWindowScale()),
    resizable: true,
    maximizable: false,
    visible: false, // Start hidden, will show after mount
    transparent: true, // Prevent white flash on show (Tauri 2.x workaround)
    decorations: isMac, // true for macOS, false for Windows
    ...(isMac && {
      titleBarStyle: 'Overlay',
      hiddenTitle: true,
      minimizable: false,
    }),
  };

  // create a new settings window
  const newSettingsWindow = new WebviewWindow('settings', options);
  
  newSettingsWindow.once('tauri://created', () => {
    console.log('settings window created');
  });
}

function getSettingsWindowScale() {
  return SCALE_VALUES.find((item) => item === Number(config.settings.scale)) ?? 1;
}

</script>
