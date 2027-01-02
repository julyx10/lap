<template>
  <div v-if="!isReady || (isMainWindow && !uiStore.startupReady)" class="fixed inset-0 z-[1000] flex items-center justify-center bg-base-300" role="status" aria-label="Loading" data-tauri-drag-region>
    <span class="loading loading-spinner loading-lg text-primary" aria-hidden="true"></span>
  </div>
  <template v-if="isReady">
    <router-view />
    <ToastContainer />
  </template>
</template>
 
<script setup>
import { ref, watch, onMounted, onUnmounted, nextTick } from 'vue';
import { emit } from '@tauri-apps/api/event';
import { invoke } from '@tauri-apps/api/core';
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';
import { getStandaloneLaunchPath } from '@/common/api';
import { useConfigStore } from '@/stores/configStore';
import { useLibraryStore } from '@/stores/libraryStore';
import { useUIStore } from '@/stores/uiStore';
import { isMac, SCALE_VALUES } from '@/common/utils';
import { useAppTheme } from '@/composables/useAppearance';
import { flushLastSelectedItemIndex } from '@/common/api';
import { matchesShortcut } from '@/common/shortcuts';
import ToastContainer from '@/components/ToastContainer.vue';

const libConfig = useLibraryStore();
const isReady = ref(false);
const config = useConfigStore();
useAppTheme();
const uiStore = useUIStore();
const isMainWindow = getCurrentWebviewWindow().label === 'main';
let unlistenMainCloseRequested = null;
let isHandlingMainClose = false;

// Auto-save library state when any config changes (main window only —
// secondary windows hold a point-in-time snapshot and must not overwrite
// newer state persisted by the main window).
let libConfigSaveTimer = null;
const cancelPendingLibConfigSave = () => {
  if (libConfigSaveTimer) {
    clearTimeout(libConfigSaveTimer);
    libConfigSaveTimer = null;
  }
};
const flushLibConfigSave = async () => {
  cancelPendingLibConfigSave();
  if (libConfig._initialized) {
    await libConfig.save();
  }
};

if (isMainWindow) {
  watch(() => libConfig._libraryId, () => {
    cancelPendingLibConfigSave();
  });
  watch(() => libConfig.$state, () => {
    if (!libConfig._initialized || libConfigSaveTimer) return;
    const scheduledLibraryId = libConfig._libraryId;
    libConfigSaveTimer = setTimeout(() => {
      libConfigSaveTimer = null;
      if (libConfig._initialized && libConfig._libraryId === scheduledLibraryId) {
        libConfig.save();
      }
    }, 300);
  }, { deep: true });
}

watch(
  () => Number(config.settings.scale || 1),
  (newScale) => {
    const win = getCurrentWebviewWindow();
    if (win.label === 'main') {
      applyMainWindowScale(newScale);
    }
  }
);

watch(
  () => config.settings.importXmpSidecars,
  (importXmp) => {
    void invoke('set_xmp_import_settings', {
      importXmpSidecars: Boolean(importXmp ?? true),
    }).catch(console.error);
  },
  { immediate: true }
);

const handleBeforeUnload = () => {
  void flushLastSelectedItemIndex();
  void flushLibConfigSave();
};

onMounted(async () => {
  const win = getCurrentWebviewWindow();
  if (win.label === 'main') {
    window.addEventListener('keydown', handleKeyDown, { capture: true });
    window.addEventListener('beforeunload', handleBeforeUnload);
    applyMainWindowScale(Number(config.settings.scale || 1));
    if (import.meta.env.PROD) {
      window.addEventListener('contextmenu', handleContextMenu);
    }
    if (typeof win.onCloseRequested === 'function') {
      unlistenMainCloseRequested = await win.onCloseRequested(async (event) => {
        if (isHandlingMainClose) return;
        isHandlingMainClose = true;

        try {
          event.preventDefault();

          if (isMac) {
            // macOS convention: close hides the window; the app stays alive and
            // can be reopened from the Dock. Flush pending throttled state first
            // so a subsequent Cmd+Q never loses recent selection/navigation.
            try {
              await flushLastSelectedItemIndex();
              await flushLibConfigSave();
            } finally {
              await win.hide();
            }
            return;
          }

          try {
            await flushLastSelectedItemIndex();
            await flushLibConfigSave();
          } finally {
            await win.close();
          }
        } finally {
          isHandlingMainClose = false;
        }
      });
    } else {
      unlistenMainCloseRequested = await win.listen('tauri://close-requested', async () => {
        await flushLastSelectedItemIndex();
        await flushLibConfigSave();
        if (isMac) {
          await win.hide();
        }
      });
    }
  }

  // Show the themed loading screen while library and first-content loading run.
  // Skip showing the main window when launched directly into standalone viewer mode.
  if (isMainWindow) {
    const standalonePath = await getStandaloneLaunchPath();
    if (!standalonePath) {
      await nextTick();
      await win.show();
      performance.mark('startup-window-shown');
      void invoke('record_startup_stage', { stage: 'window-shown' }).catch(console.error);
    }
  }

  // Initialize library state from backend
  try {
    await libConfig.init();
  } catch (error) {
    console.error('[App] Library initialization failed:', error);
    // Continue anyway - user can retry from UI
  } finally {
    isReady.value = true;
    if (win.label === 'main') {
      performance.mark('startup-library-state-ready');
      void invoke('record_startup_stage', { stage: 'library-state-ready' }).catch(console.error);
    }
  }
});

onUnmounted(async () => {
  cancelPendingLibConfigSave();
  const win = getCurrentWebviewWindow();
  if (win.label === 'main') {
    window.removeEventListener('keydown', handleKeyDown, { capture: true });
    window.removeEventListener('beforeunload', handleBeforeUnload);
    document.documentElement.style.fontSize = '';
    if (import.meta.env.PROD) {
      window.removeEventListener('contextmenu', handleContextMenu);
    }
  }
  unlistenMainCloseRequested?.();
  unlistenMainCloseRequested = null;
});

const handleKeyDown = (event) => {
  if (handleMainWindowScaleShortcut(event)) {
    return;
  }

  if (!isMac && matchesShortcut('app.preferences', event)) {
    event.preventDefault();
    event.stopPropagation();
    emit('app-open-preferences');
    return;
  }

  // Inputs that handle their own keys must not trigger global shortcuts (Enter is file.rename on
  // macOS). SearchBox/MoveTo/ImportOrganize are deliberately excluded — they rely on this channel.
  const uiStore = useUIStore();
  // MoveTo buttons activate locally; forwarding Enter would also confirm the move.
  if (
    event.key === 'Enter' && uiStore.isInputActive('MoveTo') &&
    event.target instanceof Element && event.target.closest('button, [role="button"]')
  ) return;
  if (
    uiStore.isInputActive('MessageBox') ||
    uiStore.isInputActive('FileInfo-rename') ||
    uiStore.isInputActive('FileInfo-metadata') ||
    uiStore.isInputActive('AlbumFolder-new') ||
    uiStore.isInputActive('AlbumFolder-rename')
  ) return;

  emit('global-keydown', {
    key: event.key,
    code: event.code,
    repeat: event.repeat,
    altKey: event.altKey,
    ctrlKey: event.ctrlKey,
    metaKey: event.metaKey,
    shiftKey: event.shiftKey,
  });
};

function normalizeScale(value) {
  return SCALE_VALUES.find((item) => item === Number(value)) ?? 1;
}

function applyMainWindowScale(scale) {
  const normalizedScale = normalizeScale(scale);
  document.documentElement.style.fontSize = `${normalizedScale * 16}px`;
}

function handleMainWindowScaleShortcut(event) {
  const win = getCurrentWebviewWindow();
  if (win.label !== 'main') return false;

  const isScaleUp = matchesShortcut('app.scale.increase', event);
  const isScaleDown = matchesShortcut('app.scale.decrease', event);
  const isScaleReset = matchesShortcut('app.scale.reset', event);

  if (!isScaleUp && !isScaleDown && !isScaleReset) return false;

  event.preventDefault();
  event.stopPropagation();

  const currentScale = normalizeScale(config.settings.scale || 1);
  const currentIndex = SCALE_VALUES.indexOf(currentScale);
  let nextScale = currentScale;

  if (isScaleReset) {
    nextScale = 1;
  } else if (isScaleUp) {
    nextScale = SCALE_VALUES[Math.min(currentIndex + 1, SCALE_VALUES.length - 1)];
  } else if (isScaleDown) {
    nextScale = SCALE_VALUES[Math.max(currentIndex - 1, 0)];
  }

  if (nextScale !== currentScale) {
    config.setScale(nextScale);
  }
  applyMainWindowScale(nextScale);
  return true;
}

const handleContextMenu = (e) => {
  e.preventDefault();
};

</script>
