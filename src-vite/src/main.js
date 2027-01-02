import { createApp, watch } from 'vue'
import { i18n, initializeLanguage, resolveSystemLanguage } from '@/common/i18n'
import { locale as getSystemLanguage } from '@tauri-apps/plugin-os'
import { createPinia } from 'pinia'
import piniaPersistedState from 'pinia-plugin-persistedstate'
import { emit, listen } from '@tauri-apps/api/event'
import { invoke } from '@tauri-apps/api/core'
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow'
import { message } from '@tauri-apps/plugin-dialog'
import { initializeOriginalMedia } from '@/common/utils'
import { getSystemRegionLocale, seedExternalApps } from '@/common/api'
import router from '@/common/router'
import App from '@/App.vue'
import { normalizeStatusBarFields } from '@/common/statusBarFields'
import { useConfigStore } from '@/stores/configStore'
import '@/assets/app.css'

performance.mark('startup-frontend-started')

// Create the app instance
const app = createApp(App)

// Create Pinia store and use the persisted state plugin
const pinia = createPinia()
pinia.use(piniaPersistedState)
app.use(pinia) // Use Pinia
const config = useConfigStore() // Use the config store
void seedExternalApps(['image', 'video'].flatMap(kind => config.externalAppsFor(kind).map(app => app.path)))
const currentWindowLabel = getCurrentWebviewWindow().label
const isMainWindow = currentWindowLabel === 'main'
const isSettingsWindow = currentWindowLabel === 'settings'

function reportFrontendError(source, err, info = '') {
  const message = err instanceof Error
    ? (err.message || String(err))
    : typeof err === 'string'
      ? err
      : String(err ?? 'Unknown error')
  const stack = err instanceof Error && err.stack
    ? (info ? `${info}\n${err.stack}` : err.stack)
    : (info || null)
  invoke('log_frontend_error', {
    window: currentWindowLabel,
    source,
    message,
    stack,
  }).catch(() => {})
}

app.config.errorHandler = (err, _instance, info) => {
  console.error('[Vue error]', info, err)
  reportFrontendError('vue', err, info || '')
}

window.addEventListener('error', (event) => {
  const err = event.error ?? event.message ?? 'Uncaught error'
  const loc = event.filename ? `${event.filename}:${event.lineno}:${event.colno}` : ''
  reportFrontendError('window.error', err, loc)
})

window.addEventListener('unhandledrejection', (event) => {
  reportFrontendError('unhandledrejection', event.reason)
})
let settingsSyncRequest = 0
const originalMediaReady = initializeOriginalMedia().then(() => true, error => {
  console.error(error)
  return false
})

listen('status-bar-fields-changed', ({ payload }) => {
  const fields = normalizeStatusBarFields(payload)
  if (JSON.stringify(config.settings.statusBarFields) !== JSON.stringify(fields)) {
    config.settings.statusBarFields = fields
  }
})

listen('montage-config-changed', (event) => {
  // Keep other windows current so their later writes preserve collage preferences.
  if (currentWindowLabel !== 'montage') {
    Object.assign(config.montage, event.payload)
  }
})

listen('image-editor-config-changed', (event) => {
  // Keep other windows current so their later writes preserve editor preferences.
  if (currentWindowLabel !== 'imageeditor') {
    Object.assign(config.imageEditor, event.payload)
  }
})

listen('dedup-config-changed', (event) => {
  // Keep other windows current so their later writes preserve dedup keep rules.
  if (currentWindowLabel !== 'main') {
    Object.assign(config.dedup, event.payload)
  }
})

listen('af-area-display-changed', (event) => {
  // All open windows keep the same preference so later store writes preserve it.
  if (typeof event.payload === 'boolean' && config.mediaViewer.showAfAreas !== event.payload) {
    config.mediaViewer.showAfAreas = event.payload
  }
})

listen('face-display-changed', (event) => {
  if (typeof event.payload === 'boolean' && config.mediaViewer.showFaces !== event.payload) {
    config.mediaViewer.showFaces = event.payload
  }
})

// Resolve Regional Format before components first render dates.
await getSystemRegionLocale().then((loc) => config.setSystemLocale(loc)).catch(() => {})

if (isMainWindow) {
  config.$subscribe((_mutation, state) => {
    void emit('config-settings-synced', JSON.parse(JSON.stringify(state.settings)))
  })
  watch(() => [config.dedup.keepRules, config.dedup.ignoreJpegMetadata], () => {
    void emit('dedup-config-changed', JSON.parse(JSON.stringify(config.dedup)))
  }, { deep: true })
} else {
  listen('config-settings-synced', async (event) => {
    const request = ++settingsSyncRequest
    if (isSettingsWindow) {
      // Keep shared preferences in sync while preserving other edits in Settings.
      if (event.payload.fileDeleteBehavior === 'trash' || event.payload.fileDeleteBehavior === 'permanent') {
        config.settings.fileDeleteBehavior = event.payload.fileDeleteBehavior
      }
      config.setLanguage(event.payload.language)
    } else {
      const { language, ...settings } = event.payload
      await config.setLanguage(language)
      if (request !== settingsSyncRequest) return
      Object.assign(config.settings, settings)
    }
  })
}

// Load only the active language and English before components read messages.
if (!config.settings.languageInitialized) {
  const systemLanguage = await getSystemLanguage().catch(() => null)
  if (!config.settings.languageInitialized) config.settings.language = resolveSystemLanguage(systemLanguage)
}
const initialLanguage = config.settings.language
const loadedLanguage = await initializeLanguage(initialLanguage)
if (config.settings.language === initialLanguage) {
  config.settings.language = loadedLanguage
  config.settings.languageInitialized = true
}
else i18n.global.locale.value = config.settings.language
performance.mark('startup-language-ready')
if (isMainWindow) void invoke('record_startup_stage', { stage: 'language-ready' }).catch(console.error)

// Set up global properties
app.config.globalProperties.$invoke = invoke

// Use the router and i18n
app.use(router)
app.use(i18n)

// Mount the app
const originalMediaAvailable = await originalMediaReady
app.mount('#app')
if (!originalMediaAvailable && isMainWindow) {
  void message(i18n.global.t('image_viewer.media_server_unavailable'), { title: 'Lap', kind: 'error' }).catch(console.error)
}
performance.mark('startup-app-mounted')
if (isMainWindow) void invoke('record_startup_stage', { stage: 'app-mounted' }).catch(console.error)

// Listen for events
if (isMainWindow) {
  listen('settings-scale-changed', (event) => {
    config.setScale(event.payload)
  })
  listen('settings-externalApps-changed', (event) => {
    config.setExternalApps(event.payload)
  })
  listen('settings-language-changed', (event) => {
    config.setLanguage(event.payload, { fromUser: true })
  })
  listen('settings-fileDeleteBehavior-changed', (event) => {
    if (event.payload === 'trash' || event.payload === 'permanent') {
      config.settings.fileDeleteBehavior = event.payload
    }
  })
  listen('settings-metadata-defaults-changed', ({ payload }) => {
    if (typeof payload?.defaultCreator === 'string' && typeof payload?.defaultCopyright === 'string') {
      config.settings.defaultCreator = payload.defaultCreator
      config.settings.defaultCopyright = payload.defaultCopyright
    }
  })
  listen('settings-importXmpSidecars-changed', (event) => {
    config.settings.importXmpSidecars = Boolean(event.payload)
  })
  listen('settings-showToolTip-changed', (event) => {
    config.setShowToolTip(event.payload)
  })
  listen('settings-showStatusBar-changed', (event) => {
    config.setShowStatusBar(event.payload)
  })
  listen('settings-autoCheckUpdates-changed', (event) => {
    config.setAutoCheckUpdates(event.payload)
  })
  listen('settings-debugMode-changed', (event) => {
    config.setDebugMode(event.payload)
  })
  listen('settings-settingsTabIndex-changed', (event) => {
    config.setSettingsTabIndex(event.payload)
  })
  listen('settings-folderSort-changed', (event) => {
    config.setFolderSort(event.payload)
  })
  listen('settings-dateTimeFormat-changed', (event) => {
    config.setDateTimeFormat(event.payload)
  })
  listen('settings-showSubfolderFiles-changed', (event) => {
    config.setShowSubfolderFiles(event.payload)
  })
  listen('settings-thumbnailSize-changed', (event) => {
    config.setThumbnailSize(event.payload)
  })
  listen('settings-rawPairDisplaySource-changed', (event) => {
    config.setRawPairDisplaySource(event.payload)
  })
  listen('settings-rawPreviewSource-changed', (event) => {
    config.setRawPreviewSource(event.payload)
  })
  listen('settings-mapProvider-changed', (event) => {
    config.setMapProvider(event.payload)
  })
  listen('settings-tiandituToken-changed', (event) => {
    config.setTiandituToken(event.payload)
  })
  listen('settings-mapMarkerSize-changed', (event) => {
    config.setMapMarkerSize(event.payload)
  })
  listen('settings-gridStyle-changed', (event) => {
    config.setGridStyle(event.payload)
  })
  listen('settings-gridCardLayout-changed', (event) => {
    config.setGridCardLayout(event.payload)
  })
  listen('settings-gridScaling-changed', (event) => {
    config.setGridScaling(event.payload)
  })
  listen('settings-gridThumbnailCorners-changed', (event) => {
    config.setGridThumbnailCorners(event.payload)
  })
  listen('settings-gridSpacing-changed', (event) => {
    config.setGridSpacing(event.payload)
  })
  listen('settings-gridLabelPrimary-changed', (event) => {
    config.setGridLabelPrimary(event.payload)
  })
  listen('settings-gridLabelSecondary-changed', (event) => {
    config.setGridLabelSecondary(event.payload)
  })
  listen('settings-gridThumbnailBadge-changed', (event) => {
    config.setGridThumbnailBadge(event.payload)
  })
  listen('settings-gridHoverInfoTooltip-changed', (event) => {
    config.setGridHoverInfoTooltip(event.payload)
  })
  listen('settings-filmStripViewPreviewPosition-changed', (event) => {
    config.setFilmStripViewPreviewPosition(event.payload)
  })
  listen('settings-mouseWheelMode-changed', (event) => {
    config.setMouseWheelMode(event.payload)
  })
  listen('settings-slideShowInterval-changed', (event) => {
    config.setSlideShowInterval(event.payload)
  })
  listen('settings-autoPlayVideo-changed', (event) => {
    config.setAutoPlayVideo(event.payload)
  })
  listen('settings-loopVideo-changed', (event) => {
    config.settings.loopVideo = event.payload
  })
  listen('settings-groupRawJpegPairs-changed', (event) => {
    config.settings.groupRawJpegPairs = event.payload
  })
  listen('settings-navigatorViewMode-changed', (event) => {
    config.setNavigatorViewMode(event.payload)
  })
  listen('settings-navigatorViewSize-changed', (event) => {
    config.setNavigatorViewSize(event.payload)
  })
  listen('settings-navigatorSharpnessGrid-changed', (event) => {
    config.settings.navigatorSharpnessGrid = event.payload
  })
  listen('settings-viewBackground-changed', (event) => {
    config.setViewBackground(event.payload)
  })
  listen('settings-imageSearchThresholdIndex-changed', (event) => {
    config.setImageSearchThresholdIndex(event.payload)
  })
  listen('settings-imageSearchModel-changed', (event) => {
    config.setImageSearchModel(event.payload)
  })
  listen('settings-similarPhotoGroupingThresholdIndex-changed', (event) => {
    config.setSimilarPhotoGroupingThresholdIndex(event.payload)
  })
  listen('settings-faceClusterThresholdIndex-changed', (event) => {
    config.setFaceClusterThresholdIndex(event.payload)
  })
  listen('libraries-changed', () => {
    config.notifyLibrariesChanged()
  })
}

// Open viewers need updated fit mode and slideshow settings as soon as Settings changes them.
if (currentWindowLabel !== 'settings') {
  listen('settings-imageFitMode-changed', ({ payload }) => {
    config.settings.imageFitMode = payload
  })
  listen('settings-slideShowTransition-changed', (event) => {
    config.setSlideShowTransition(event.payload)
  })
  listen('settings-slideShowTransitionSpeed-changed', (event) => {
    config.setSlideShowTransitionSpeed(event.payload)
  })
}

// Theme state must reach every webview except the Settings window that emits it.
// Listening there would echo the new array back into its own watcher and cause
// repeated theme application/flicker.
if (currentWindowLabel !== 'settings') {
  listen('settings-theme-changed', (event) => {
    const payload = event.payload || {}
    config.setAppearance(payload.appearance)
    config.setLightThemeId(payload.lightThemeId)
    config.setDarkThemeId(payload.darkThemeId)
    config.setCustomThemes(payload.customThemes)
  })
}

// Secondary windows still receive macOS Edit -> Select All (Cmd+A) from the native menu;
// forward it to the focused text input instead of letting it select photos in the main window.
if (!isMainWindow) {
  getCurrentWebviewWindow().listen('menu-select-all', () => {
    const active = document.activeElement
    if (active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement) {
      active.select()
    } else if (active instanceof HTMLElement && active.isContentEditable) {
      document.execCommand('selectAll')
    }
  })
}
