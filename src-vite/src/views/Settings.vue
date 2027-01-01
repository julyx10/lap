<template>
  <div class="w-screen h-screen flex flex-col bg-base-300 text-base-content/70 overflow-hidden">
    <!-- Title Bar -->
    <TitleBar :titlebar="$t('sidebar.settings')" :resizable="false" viewName="Settings" class="shrink-0 z-50" />

    <div class="flex flex-1 overflow-hidden relative">
      <!-- Sidebar -->
      <div class="w-40 m-1 p-2 bg-base-200/30 flex flex-col rounded-box overflow-y-auto shrink-0 select-none">
        <div
          v-for="tab in settingsTabs"
          :key="tab.id"
          :class="[
            'px-3 py-2 rounded-box cursor-pointer transition-colors duration-200 flex items-center text-base',
            config.settings.tabIndex === tab.id
              ? 'bg-base-100 text-primary' 
              : 'hover:text-base-content hover:bg-base-100/30'
          ]"
          @click="config.settings.tabIndex = tab.id"
        >
          {{ $t(tab.label) }}
        </div>
      </div>

      <!-- Main Content -->
      <div class="px-4 flex-1 overflow-y-auto scrollbar-hide bg-base-300 cursor-default select-none">
          
        <!-- General Tab -->
        <div v-if="config.settings.tabIndex === SETTINGS_TAB.GENERAL" class="flex flex-col space-y-2">
          
          <!-- languange -->
          <div class="ui-section">
            <div class="ui-section-header">
              <span >{{ $t('settings.general.section_language') }}</span>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.general.select_language') }}</div>
                <div v-if="config.settings.language !== 'en'" class="ui-section-label-desp">Select language</div>
              </div>
              <select class="select  select-bordered select-sm min-w-32" :value="config.settings.language" @change="changeLanguage(($event.target as HTMLSelectElement).value)">
                <option v-for="(lang, index) in languages" :key="index" :value="lang.value">{{ lang.label }}</option>
              </select>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.general.date_time_format') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-40" v-model="config.settings.dateTimeFormat">
                <option v-for="option in dateTimeFormatOptions" :key="option.value" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
          </div>

          <!-- appearance -->
          <div class="ui-section">
            <div class="ui-section-header">
              <span >{{ $t('settings.general.section_appearance') }}</span>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.general.appearance') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.appearance">
                <option v-for="(item, index) in appearanceOptions" :key="index" :value="item.value">{{ item.label }}</option>
              </select>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.general.theme') }}</div>
              </div>
              <div class="flex items-center gap-1">
                <select class="select select-bordered select-sm min-w-32" v-model="currentTheme">
                  <option v-for="option in themeOptions" :key="option.value" :value="option.value">{{ option.label }}</option>
                </select>
                <TButton
                  :icon="IconEdit"
                  buttonSize="small"
                  :tooltip="$t('settings.general.theme_edit')"
                  @click="openThemeEditor"
                />
              </div>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.general.font_size') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.scale">
                <option v-for="(option, index) in scaleOptions" :key="index" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
          </div>

          <!-- display -->
          <div class="ui-section">
            <div class="ui-section-header">
              <span >{{ $t('settings.general.section_interface') }}</span>
            </div>
            <div class="ui-section-row py-1">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.general.show_tool_tip') }}</div>
              </div>
              <input type="checkbox" class="toggle toggle-primary toggle-sm" v-model="config.settings.showToolTip" />
            </div>
            <div class="ui-section-row py-1">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.general.show_status_bar') }}</div>
              </div>
              <div class="flex shrink-0 items-center gap-2">
                <button
                  :disabled="!config.settings.showStatusBar"
                  class="btn btn-sm btn-ghost rounded-box bg-base-100 border border-base-content/30 text-base-content/70 hover:text-base-content"
                  @click="showStatusBarFieldsDialog = true"
                >
                  {{ $t('statusbar.customize') }}
                </button>
                <input
                  v-model="config.settings.showStatusBar"
                  type="checkbox"
                  class="toggle toggle-primary toggle-sm"
                  :aria-label="$t('settings.general.show_status_bar')"
                />
              </div>
            </div>
          </div>

          <section class="ui-section" aria-labelledby="file-delete-settings">
            <div class="ui-section-header">
              <h2 id="file-delete-settings" >{{ $t('settings.advanced.file_delete_section') }}</h2>
            </div>
            <label class="ui-section-row gap-4">
              <span class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <span>{{ $t('settings.advanced.file_delete_behavior') }}</span>
                <span class="ui-section-label-desp">{{ $t(config.settings.fileDeleteBehavior === 'permanent' ? 'settings.advanced.file_delete_permanent_hint' : 'settings.advanced.file_delete_trash_hint') }}</span>
              </span>
              <select v-model="config.settings.fileDeleteBehavior" class="select select-bordered select-sm w-auto min-w-36 shrink-0">
                <option value="trash">{{ $t('msgbox.move_to_trash.title') }}</option>
                <option value="permanent">{{ $t('msgbox.permanent_delete.title') }}</option>
              </select>
            </label>
            <div class="ui-section-row gap-4">
              <label for="general-watch-albums" class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <span>{{ $t('settings.general.watch_albums') }}</span>
                <span id="general-watch-albums-hint" class="ui-section-label-desp">{{ $t('settings.general.watch_albums_hint') }}</span>
              </label>
              <input
                id="general-watch-albums"
                type="checkbox"
                class="toggle toggle-primary toggle-sm shrink-0"
                :checked="watchAlbums ?? true"
                :disabled="watchAlbums === null || watchAlbumsBusy"
                aria-describedby="general-watch-albums-hint"
                @change="setWatchAlbumsFromInput"
              />
            </div>
          </section>

        </div>

        <!-- Grid Tab -->
        <div v-else-if="config.settings.tabIndex === SETTINGS_TAB.GRID" class="flex flex-col space-y-2">

          <!-- thumbnails -->
          <div class="ui-section">
            <div class="ui-section-header">
              <span >{{ $t('settings.grid.section_grid') }}</span>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.grid.scaling') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.grid.scaling">
                <option v-for="(option, index) in gridScalingOptions" :key="index" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.grid.spacing') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.grid.spacing">
                <option v-for="(label, value) in localeMsg.settings.grid.spacing_options" :key="value" :value="value">{{ label }}</option>
              </select>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.grid.thumbnail_corners') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.grid.thumbnailCorners">
                <option v-for="option in thumbnailCornerOptions" :key="option.value" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.grid.show_thumbnail_badges') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.grid.thumbnailBadge">
                <option v-for="option in thumbnailBadgeOptions" :key="option.value" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.grid.label_primary') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.grid.labelPrimary">
                  <option v-for="(option, index) in gridLabelOptions" :key="index" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.grid.label_secondary') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.grid.labelSecondary">
                  <option v-for="(option, index) in gridLabelOptions" :key="index" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
            <div class="ui-section-row gap-4">
              <div class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.grid.group_sequences') }}</div>
                <div class="ui-section-label-desp">{{ $t('settings.grid.group_sequences_hint') }}</div>
              </div>
              <input type="checkbox" class="toggle toggle-primary toggle-sm shrink-0" v-model="config.settings.groupSequences" />
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.grid.hover_info_tooltip') }}</div>
              </div>
              <input type="checkbox" class="toggle toggle-primary toggle-sm" v-model="config.settings.grid.hoverInfoTooltip" />
            </div>
          </div>

          <div class="ui-section">
            <div class="ui-section-header">
              <span>{{ $t('settings.grid.section_map') }}</span>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.grid.map_marker_size') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.mapMarkerSize">
                <option v-for="(option, index) in mapMarkerSizeOptions" :key="index" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
          </div>

        </div>

        <!-- Viewer Tab -->
        <div v-else-if="config.settings.tabIndex === SETTINGS_TAB.IMAGE_VIEW" class="flex flex-col space-y-2">

          <!-- view -->
          <div class="ui-section">
            <div class="ui-section-header">
              <span >{{ $t('settings.image_view.section_view') }}</span>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.image_view.mouse_wheel') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.mouseWheelMode">
                <option v-for="(item, index) in wheelOptions" :key="index" :value="item.value">
                  {{ item.label }}
                </option>
              </select>
            </div>
            <div class="ui-section-row">
              <label for="image-fit-mode" class="flex flex-col gap-0.5 ui-section-label">
                <span>{{ $t('settings.image_view.fit_mode') }}</span>
                <span class="ui-section-label-desp">{{ $t('settings.image_view.fit_mode_hint') }}</span>
              </label>
              <select id="image-fit-mode" class="select select-bordered select-sm min-w-32" v-model="config.settings.imageFitMode">
                <option value="fit">{{ $t('image_viewer.toolbar.zoom_fit') }}</option>
                <option value="shrink">{{ $t('settings.image_view.fit_mode_shrink') }}</option>
              </select>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.image_view.view_background') }}</div>
                <div class="ui-section-label-desp">
                  {{ $t('settings.image_view.view_background_hint') }}
                </div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.viewBackground">
                <option v-for="option in viewBackgroundOptions" :key="option.value" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.image_view.slide_show_transition') }}</div>
              </div>
                <select class="select select-bordered select-sm min-w-32" v-model="config.settings.slideShowTransition">
                  <option v-for="(option, index) in slideShowTransitionOptions" :key="index" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.image_view.slide_show_transition_duration') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.slideShowTransitionDuration"
                :disabled="config.settings.slideShowTransition === SLIDE_SHOW_TRANSITION.NONE">
                <option v-for="duration in SLIDE_SHOW_TRANSITION_DURATIONS" :key="duration" :value="duration">{{ formatTransitionDuration(duration) }}</option>
              </select>
            </div>
          </div>

          <!-- navigator -->
          <div class="ui-section">
            <div class="ui-section-header">
              <span >{{ $t('settings.image_view.navigator_view') }}</span>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.image_view.show_navigator') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.navigatorViewMode">
                  <option v-for="(option, index) in navigatorViewModeOptions" :key="index" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
            <div v-if="config.settings.navigatorViewMode !== 2" class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.image_view.navigator_view__size') }}</div>
              </div>
                <select class="select select-bordered select-sm min-w-32" v-model="config.settings.navigatorViewSize">
                  <option v-for="(option, index) in navigatorViewSizeOptions" :key="index" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
            <label v-if="config.settings.navigatorViewMode !== 2" class="ui-section-row">
              <span class="flex flex-col gap-0.5 ui-section-label">
                <span>{{ $t('image_viewer.sharpness_grid') }}</span>
                <span class="ui-section-label-desp">{{ $t('image_viewer.sharpness_grid_hint') }}</span>
              </span>
              <input type="checkbox" class="toggle toggle-primary toggle-sm" v-model="config.settings.navigatorSharpnessGrid" />
            </label>
          </div>

          <!-- video -->
          <div class="ui-section">
            <div class="ui-section-header">
              <span >{{ $t('settings.image_view.section_video') }}</span>
            </div>
            <div class="ui-section-row h-8">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.image_view.auto_play_video') }}</div>
              </div>
              <input type="checkbox" class="toggle toggle-primary toggle-sm" v-model="config.settings.autoPlayVideo" />
            </div>
            <div class="ui-section-row h-8">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.image_view.loop_video') }}</div>
              </div>
              <input type="checkbox" class="toggle toggle-primary toggle-sm" v-model="config.settings.loopVideo" />
            </div>
          </div>

        </div>

        <!-- RAW Tab -->
        <div v-else-if="config.settings.tabIndex === SETTINGS_TAB.RAW" class="flex flex-col space-y-2">
          <div class="ui-section">
            <div class="ui-section-header">
              <span >{{ $t('settings.raw.section_pairs') }}</span>
            </div>
            <div class="ui-section-row gap-3">
              <label for="raw-group-pairs" class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <span>{{ $t('settings.browse.group_raw_jpeg_pairs') }}</span>
                <span class="ui-section-label-desp">{{ $t('settings.browse.group_raw_jpeg_pairs_hint') }}</span>
              </label>
              <input id="raw-group-pairs" type="checkbox" class="toggle toggle-primary toggle-sm shrink-0" v-model="config.settings.groupRawJpegPairs" />
            </div>
            <div v-if="config.settings.groupRawJpegPairs" class="ui-section-row gap-3">
              <label for="raw-pair-source" class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <span>{{ $t('settings.raw.pair_source') }}</span>
                <span class="ui-section-label-desp">{{ $t('settings.raw.pair_source_hint') }}</span>
              </label>
              <select id="raw-pair-source" class="select select-bordered select-sm w-40 shrink-0 max-w-full" v-model="config.settings.rawPairDisplaySource">
                <option value="jpeg">{{ $t('settings.raw.pair_jpeg') }}</option>
                <option value="raw">RAW</option>
              </select>
            </div>
          </div>
          <div class="ui-section">
            <div class="ui-section-header">
              <span id="raw-preview-heading" >{{ $t('settings.raw.preview_mode') }}</span>
            </div>
            <div v-for="field in rawPreviewFields" :key="field.key" class="ui-section-row gap-3">
              <label :for="field.key" class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <span>{{ $t('settings.raw.' + field.key) }}</span>
                <span v-if="field.hint" class="ui-section-label-desp">{{ $t('settings.raw.' + field.hint) }}</span>
              </label>
              <select :id="field.key" class="select select-bordered select-sm w-48 shrink-0 max-w-full" v-model="config.settings[field.key]">
                <option v-for="option in field.options" :key="option" :value="option">{{ $t('settings.raw.option_' + option) }}</option>
              </select>
            </div>
          </div>
        </div>

        <!-- Metadata Tab -->
        <div v-else-if="config.settings.tabIndex === SETTINGS_TAB.METADATA" class="flex flex-col space-y-2">
          <section aria-labelledby="metadata-xmp-heading" class="ui-section">
            <div class="ui-section-header">
              <span id="metadata-xmp-heading" role="heading" aria-level="2">{{ $t('settings.metadata.section_xmp') }}</span>
            </div>
            <div class="ui-section-row gap-4">
              <label for="metadata-import" class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <span>{{ $t('settings.metadata.import') }}</span>
                <span id="metadata-import-hint" class="ui-section-label-desp">{{ $t('settings.metadata.import_hint') }}</span>
              </label>
              <input id="metadata-import" type="checkbox" class="toggle toggle-primary toggle-sm shrink-0" v-model="config.settings.importXmpSidecars" aria-describedby="metadata-import-hint" />
            </div>
            <div class="ui-section-row gap-4">
              <label for="metadata-auto-write" class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <span>{{ $t('settings.metadata.auto_write') }}</span>
                <span id="metadata-auto-write-hint" class="ui-section-label-desp">{{ $t('settings.metadata.auto_write_hint') }}</span>
              </label>
              <input id="metadata-auto-write" type="checkbox" class="toggle toggle-primary toggle-sm shrink-0"
                :checked="autoWriteXmp ?? false" :disabled="autoWriteXmp === null || xmpBusy"
                aria-describedby="metadata-auto-write-hint" @change="setXmpAutoWrite" />
            </div>
            <div class="ui-section-row gap-4">
              <label for="metadata-group-mapping" class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <span>{{ $t('settings.metadata.group_mapping') }}</span>
                <span id="metadata-group-mapping-hint" class="ui-section-label-desp">{{ $t('settings.metadata.group_mapping_hint') }}</span>
              </label>
              <input id="metadata-group-mapping" type="checkbox" class="toggle toggle-primary toggle-sm shrink-0"
                :checked="xmpPersonGroupMapping ?? false" :disabled="xmpPersonGroupMapping === null || xmpGroupMappingBusy"
                aria-describedby="metadata-group-mapping-hint" @change="setXmpGroupMappingFromInput" />
            </div>
            <div class="ui-section-row gap-4">
              <label for="metadata-sidecar-naming" class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <span>{{ $t('settings.metadata.sidecar_naming') }}</span>
                <span id="metadata-sidecar-naming-hint" class="ui-section-label-desp">{{ $t('settings.metadata.sidecar_naming_hint') }}</span>
              </label>
              <select id="metadata-sidecar-naming" class="select select-bordered select-sm shrink-0 max-w-60"
                :value="xmpSidecarNaming ?? 'extension'" :disabled="xmpSidecarNaming === null || xmpSidecarNamingBusy"
                aria-describedby="metadata-sidecar-naming-hint" @change="setXmpSidecarNamingFromSelect">
                <option value="extension">{{ $t('settings.metadata.sidecar_naming_extension') }}</option>
                <option value="basename">{{ $t('settings.metadata.sidecar_naming_basename') }}</option>
              </select>
            </div>
            <div v-if="(xmpStatus && xmpStatus.pending > 0) || xmpError" class="flex flex-col gap-2 pt-2 border-t border-base-content/10">
              <p v-if="xmpStatus" role="status" class="text-xs text-base-content/70">{{ xmpStatus.pending
                ? $t('settings.metadata.write_status', { pending: xmpWaiting, failed: xmpStatus.failed })
                : $t('settings.metadata.saved') }}</p>
              <p v-if="xmpError" role="alert" class="text-xs break-words text-error">{{ xmpError }}</p>
              <p v-if="xmpStatus?.failures.some(failure => failure.conflict)" class="text-xs text-base-content/50">{{ $t('settings.metadata.conflict_hint') }}</p>
              <ul v-if="xmpStatus?.failures.length" class="max-h-52 overflow-y-auto rounded-box border border-base-content/10 bg-base-100/30 divide-y divide-base-content/10">
                <li v-for="failure in xmpStatus.failures" :key="failure.fileId" class="flex flex-col gap-2 p-2.5">
                  <p class="text-xs break-words text-error">{{ failure.error }}</p>
                  <div class="flex flex-wrap gap-2">
                    <button type="button" class="btn btn-xs" :disabled="xmpBusy" @click="resolveXmp(failure.fileId, 'retry')">{{ $t('settings.metadata.retry') }}</button>
                    <template v-if="failure.conflict">
                      <button type="button" class="btn btn-xs" :disabled="xmpBusy" @click="resolveXmp(failure.fileId, 'read')">{{ $t('settings.metadata.read_external') }}</button>
                      <button type="button" class="btn btn-xs" :disabled="xmpBusy" @click="resolveXmp(failure.fileId, 'overwrite')">{{ $t('settings.metadata.overwrite') }}</button>
                    </template>
                  </div>
                </li>
              </ul>
              <p v-if="xmpStatus && xmpStatus.failed > xmpStatus.failures.length" class="text-xs text-base-content/50">{{ $t('settings.metadata.more_failures', { count: xmpStatus.failures.length }) }}</p>
            </div>
          </section>
          <section aria-labelledby="metadata-google-takeout-heading" class="ui-section">
            <div class="ui-section-header">
              <span id="metadata-google-takeout-heading" role="heading" aria-level="2">Google Photos</span>
            </div>
            <div class="ui-section-row gap-4">
              <label for="metadata-google-takeout" class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <span>{{ $t('settings.metadata.google_takeout') }}</span>
                <span id="metadata-google-takeout-hint" class="ui-section-label-desp">{{ $t('settings.metadata.google_takeout_hint') }}</span>
              </label>
              <input id="metadata-google-takeout" type="checkbox" class="toggle toggle-primary toggle-sm shrink-0"
                :checked="googleTakeoutImport ?? false" :disabled="googleTakeoutImport === null || googleTakeoutBusy"
                aria-describedby="metadata-google-takeout-hint" @change="setGoogleTakeoutImportFromInput" />
            </div>
          </section>
          <section aria-labelledby="metadata-defaults-heading" class="ui-section">
            <div class="ui-section-header">
              <span id="metadata-defaults-heading" role="heading" aria-level="2">{{ $t('settings.metadata.section_defaults') }}</span>
            </div>
            <p class="pb-1 ui-section-label-desp">{{ $t('settings.metadata.defaults_hint') }}</p>

            <div class="ui-section-row gap-4 items-start">
              <label for="metadata-default-creator" class="ui-section-label">{{ $t('settings.metadata.default_creator') }}</label>
              <textarea id="metadata-default-creator" v-model="config.settings.defaultCreator"
                class="textarea textarea-sm w-1/2 min-w-0 min-h-14 max-h-32 text-sm"
                :placeholder="$t('file_info.metadata_placeholders.e_artist')" />
            </div>
            <div class="ui-section-row gap-4">
              <label for="metadata-default-copyright" class="ui-section-label">{{ $t('settings.metadata.default_copyright') }}</label>
              <input id="metadata-default-copyright" v-model="config.settings.defaultCopyright" type="text"
                class="input input-sm w-1/2 min-w-0 text-sm" />
            </div>
          </section>
        </div>

        <!-- Search Tab -->
        <div v-else-if="config.settings.tabIndex === SETTINGS_TAB.IMAGE_SEARCH" class="flex flex-col overflow-hidden space-y-2">

          <!-- image search -->
          <div class="ui-section">
            <div class="ui-section-header">
              <span >{{ $t('settings.image_search.search_image') }}</span>
            </div>
            <div class="ui-section-row gap-4">
              <div class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.image_search.search_model') }}</div>
                <div class="ui-section-label-desp">
                  {{ imageSearchModelHint }}
                </div>
              </div>
              <select
                class="select select-bordered select-sm min-w-36 shrink-0"
                :value="config.settings.imageSearch.model"
                :disabled="isDownloadingMultilingualModel"
                @change="onImageSearchModelChange"
              >
                <option
                  v-for="option in imageSearchModelOptions"
                  :key="option.value"
                  :value="option.value"
                >
                  {{ option.label }}
                </option>
              </select>
            </div>
            <div v-if="isDownloadingMultilingualModel" class="px-2 pt-1 space-y-1">
              <div class="flex items-center justify-between ui-section-label-desp">
                <span>{{ $t('settings.image_search.downloading_multilingual_model') }}</span>
                <span>{{ multilingualModelDownloadSizeText }}</span>
              </div>
              <div class="flex items-center gap-2">
                <progress
                  class="progress progress-primary h-1.5 flex-1"
                  :value="multilingualModelDownloadProgress"
                  max="100"
                ></progress>
                <button
                  class="btn btn-ghost btn-xs h-6 min-h-0 w-6 p-0 text-base-content/30 hover:text-base-content"
                  :title="$t('image_viewer.toolbar.pause')"
                  :aria-label="$t('image_viewer.toolbar.pause')"
                  @click="cancelMultilingualModelDownload"
                >
                  <IconClose class="w-3.5 h-3.5" />
                </button>
              </div>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.image_search.similarity') }}</div>
                <div class="ui-section-label-desp">{{ $t('settings.image_search.similarity_hint') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.imageSearch.thresholdIndex">
                <option v-for="(option, index) in similarityOptions" :key="index" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
          </div>

          <!-- similar photos -->
          <div class="ui-section">
            <div class="ui-section-header">
              <span >{{ $t('settings.similar_photos.title') }}</span>
            </div>
            <div class="ui-section-row gap-4">
              <div class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.similar_photos.grouping_strictness') }}</div>
                <div class="ui-section-label-desp">{{ $t('settings.similar_photos.grouping_strictness_hint') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32 shrink-0" v-model="similarPhotoGroupingThresholdIndex">
                <option v-for="(option, index) in similarPhotoGroupingOptions" :key="index" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
          </div>

          <!-- face recognition -->
          <div class="ui-section">
            <div class="ui-section-header">
              <span>{{ $t('settings.face_recognition.title') }}</span>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.face_recognition.similarity') }}</div>
                <div class="ui-section-label-desp">{{ $t('settings.face_recognition.cluster_threshold_hint') }}</div>
              </div>
              <select class="select select-bordered select-sm w-auto min-w-32 shrink-0" v-model="config.settings.face.clusterThresholdIndex">
                <option v-for="(option, index) in faceClusterOptions" :key="index" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
          </div>

        </div>

        <!-- Advanced Tab -->
        <div v-else-if="config.settings.tabIndex === SETTINGS_TAB.ADVANCED" class="flex flex-col space-y-2">
          <!-- thumbnail cache -->
          <div class="ui-section">
            <div class="ui-section-header justify-between gap-2">
              <span>{{ $t('settings.advanced.thumbnail_cache.section_thumbnail_cache') }}</span>
              <span class="text-xs text-base-content/50 tabular-nums" role="status">{{ thumbnailCacheSizeText }}</span>
            </div>

            <!-- cache location -->
            <div class="ui-section-row gap-4">
              <div class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.advanced.thumbnail_cache.current_location') }}</div>
                <div class="ui-section-label-desp truncate" :title="thumbnailCacheDir">
                  {{ hasCustomThumbnailCache ? thumbnailCacheDir : $t('settings.database.system_default') }}
                </div>
                <div v-if="!thumbnailCacheAvailable" class="text-xs text-warning" role="status">
                  {{ $t('settings.advanced.thumbnail_cache.unavailable') }}
                </div>
              </div>
              <div class="shrink-0 flex items-center gap-2">
                <button
                  class="btn btn-sm btn-ghost rounded-box bg-base-100 border border-base-content/30 text-base-content/70 hover:text-base-content"
                  :disabled="isChangingThumbnailCache || isChangingDbStorage"
                  @click="prepareThumbnailMigration()"
                >
                  {{ isChangingThumbnailCache ? $t('tooltip.loading') : $t('settings.database.change_location') }}
                </button>
                <TButton
                  v-if="hasCustomThumbnailCache"
                  :icon="IconRestore"
                  :buttonSize="'small'"
                  :disabled="isChangingThumbnailCache || isChangingDbStorage"
                  :tooltip="$t('settings.database.restore_default_location')"
                  @click="prepareThumbnailMigration(null)"
                />
              </div>
            </div>

            <!-- cache quality -->
            <div class="ui-section-row gap-4">
              <div class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.advanced.thumbnail_cache.thumbnail_quality') }}</div>
                <div class="ui-section-label-desp">{{ $t('settings.advanced.thumbnail_cache.thumbnail_quality_hint') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-40 shrink-0" :value="config.settings.thumbnailSize" @change="onThumbnailSizeChange">
                <option v-for="option in thumbnailQualityOptions" :key="option.value" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
            <div class="ui-section-row gap-4">
              <div class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t(cleanupKey + '.title') }}</div>
                <div class="ui-section-label-desp">{{ $t(cleanupKey + '.hint') }}</div>
              </div>
              <button
                class="btn btn-sm btn-ghost rounded-box bg-base-100 border border-base-content/30 text-base-content/70 hover:text-base-content"
                :disabled="!cleanupLibraryCount || cleanupOpen || isChangingThumbnailCache || isChangingDbStorage"
                @click="cleanThumbnailCache"
              >
                {{ $t(cleanupKey + '.button') }}
              </button>
            </div>
          </div>

          <!-- data -->
          <div class="ui-section">
            <div class="ui-section-header justify-between gap-2">
              <span>{{ $t('settings.database.section_storage') }}</span>
              <span class="text-xs text-base-content/50 tabular-nums" role="status">{{ dbStorageSizeText }}</span>
            </div>

            <div class="ui-section-row gap-4">
              <div class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.database.current_location') }}</div>
                <div class="ui-section-label-desp truncate" :title="dbStorageDir || ''">
                  {{ hasCustomDbStorage ? (dbStorageDir || '-') : $t('settings.database.system_default') }}
                </div>
              </div>
              <div class="shrink-0 flex items-center gap-2">
                <button
                  class="btn btn-sm btn-ghost rounded-box bg-base-100 border border-base-content/30 text-base-content/70 hover:text-base-content"
                  :disabled="isChangingDbStorage || isChangingThumbnailCache"
                  @click="selectDbStorageDir"
                >
                  {{ isChangingDbStorage ? $t('tooltip.loading') : $t('settings.database.change_location') }}
                </button>
                <TButton
                  v-if="hasCustomDbStorage"
                  :icon="IconRestore"
                  :buttonSize="'small'"
                  :disabled="isChangingDbStorage || isChangingThumbnailCache"
                  :tooltip="$t('settings.database.restore_default_location')"
                  @click="restoreDefaultDbStorageDir"
                />
              </div>
            </div>

            <div class="ui-section-row gap-4">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.database.backup_title') }}</div>
                <div class="ui-section-label-desp">{{ $t('settings.database.backup_hint') }}</div>
              </div>
              <button
                class="btn btn-sm btn-ghost rounded-box bg-base-100 border border-base-content/30 text-base-content/70 hover:text-base-content"
                @click="showBackupDialog = true"
              >
                {{ $t('settings.database.backup') }}
              </button>
            </div>

            <div class="ui-section-row gap-4">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.database.restore_title') }}</div>
                <div class="ui-section-label-desp">{{ $t('settings.database.restore_hint') }}</div>
              </div>
              <button
                class="btn btn-sm btn-ghost rounded-box bg-base-100 border border-base-content/30 text-base-content/70 hover:text-base-content"
                @click="showRestoreDialog = true"
              >
                {{ $t('settings.database.restore') }}
              </button>
            </div>
          </div>

          <!-- map -->
          <div class="ui-section">
            <div class="ui-section-header">
              <span >{{ $t('settings.advanced.map.section_map') }}</span>
            </div>
            <div class="ui-section-row gap-4">
              <div class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.advanced.map.map_provider') }}</div>
                <div class="ui-section-label-desp">{{ $t('settings.advanced.map.map_provider_hint') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-40 shrink-0" v-model="config.settings.mapProvider">
                <option v-for="option in mapProviderOptions" :key="option.value" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
            <div v-if="config.settings.mapProvider === 'tianditu'" class="ui-section-row gap-4">
              <div class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.advanced.map.tianditu_token') }}</div>
                <div class="ui-section-label-desp">{{ $t('settings.advanced.map.tianditu_token_hint') }}</div>
              </div>
              <div class="flex shrink-0 items-center gap-2">
                <div class="relative">
                  <input
                    v-model="tiandituTokenInput"
                    class="input input-bordered input-sm min-w-40 w-48"
                    type="text"
                    spellcheck="false"
                    autocomplete="off"
                    :placeholder="$t('settings.advanced.map.tianditu_token_placeholder')"
                    @input="onTiandituTokenInput"
                    @keydown.enter.prevent="commitTiandituToken"
                    @blur="commitTiandituToken"
                  >
                </div>
                <span
                  v-if="tiandituTokenStatus !== 'idle'"
                  class="min-w-20 text-xs whitespace-nowrap"
                  :class="tiandituTokenStatusClass"
                >
                  {{ tiandituTokenStatusLabel }}
                </span>
              </div>
            </div>
          </div>

          <!-- diagnostics -->
          <!-- <div class="ui-section">
            <div class="ui-section-header">
              <span >{{ $t('settings.advanced.section_diagnostics') }}</span>
            </div>
            <div class="ui-section-row py-1">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.advanced.debug_mode') }}</div>
              </div>
              <input type="checkbox" class="toggle toggle-primary toggle-sm" v-model="config.settings.debugMode" />
            </div>
          </div> -->
        </div>

        <!-- Shortcuts Tab -->
        <div v-else-if="config.settings.tabIndex === SETTINGS_TAB.SHORTCUTS" class="@container flex flex-col space-y-2">
          <div
            v-for="section in shortcutSections"
            :key="section.key"
            class="ui-section"
          >
            <div class="ui-section-header">
              <span >{{ section.title }}</span>
            </div>
            <div class="sr-only" role="list">
              <div v-for="item in section.items" :key="item.actionId" role="listitem">
                <div v-for="(row, rowIndex) in item.rows" :key="rowIndex">
                  {{ row.label }}: {{ row.keys.join(' ') }}
                </div>
              </div>
            </div>
            <div class="flex flex-col @[36rem]:flex-row @[36rem]:gap-4" aria-hidden="true">
              <div
                v-for="(column, columnIndex) in section.columns"
                :key="columnIndex"
                class="contents @[36rem]:block @[36rem]:flex-1 @[36rem]:min-w-0"
              >
                <div
                  v-for="item in column"
                  :key="item.actionId"
                  :style="{ order: item.order }"
                  class="mb-1"
                >
                  <div
                    v-for="(row, rowIndex) in item.rows"
                    :key="rowIndex"
                    class="ui-section-row min-h-9 gap-4 py-1"
                  >
                    <div class="min-w-0 ui-section-label">{{ row.label }}</div>
                    <div class="shrink-0 flex items-center gap-1">
                      <kbd
                        v-for="(key, keyIndex) in row.keys"
                        :key="keyIndex"
                        class="kbd text-base-content/70"
                      >
                        {{ key }}
                      </kbd>
                    </div>
                  </div>
                </div>
              </div>
            </div>
          </div>
        </div>
        <!-- About Tab -->
        <div v-else-if="config.settings.tabIndex === SETTINGS_TAB.ABOUT" class="py-2">
            <SettingsAbout />
        </div>

      </div>
    </div>

    <StatusBarFieldsDialog v-if="showStatusBarFieldsDialog" @cancel="showStatusBarFieldsDialog = false" />
    <ThemeEditorDialog
      v-if="showThemeEditor"
      :title="$t('settings.general.theme_edit_title', { theme: editingThemeTitle })"
      :defaults="editingThemeDefaults"
      :overrides="themeOverrides[editingThemeId] || null"
      @update="updateThemeOverrides"
      @close="showThemeEditor = false"
    />
    <ModalDialog class="w-110" v-if="cleanupOpen" :title="$t(cleanupKey + '.title')" hide-close>
      <div class="p-1 space-y-2 text-sm" role="status">
        <template v-if="cleanupRunning">
          <p class="wrap-break-word">{{ cleanupTotal
            ? $t(cleanupKey + '.progress', { current: cleanupCompleted + 1, total: cleanupTotal, name: cleanupLibraryName })
            : $t('tooltip.loading') }}</p>
          <progress class="progress progress-primary w-full" :value="cleanupCompleted" :max="Math.max(cleanupTotal, 1)" :aria-label="$t(cleanupKey + '.title')"></progress>
        </template>
        <template v-else>
          <p v-if="cleanupListError" class="text-error">{{ $t(cleanupKey + '.list_error') }}</p>
          <p v-else-if="cleanupFiles">{{ $t(cleanupKey + '.freed', { size: formatFileSize(cleanupBytes) }) }}</p>
          <p v-else-if="!cleanupFailures.length">{{ $t(cleanupKey + '.empty') }}</p>
          <template v-if="cleanupFailures.length">
            <p class="text-error">{{ $t(cleanupKey + '.failed') }}</p>
            <ul class="max-h-32 overflow-y-auto list-disc pl-5 wrap-break-word">
              <li v-for="failure in cleanupFailures" :key="failure.id">{{ failure.name }} — {{ failure.error }}</li>
            </ul>
          </template>
        </template>
      </div>
      <div v-if="!cleanupRunning" class="mt-4 flex justify-end">
        <button class="t-button-default" @click="cleanupOpen = false">{{ $t('msgbox.close') }}</button>
      </div>
    </ModalDialog>

    <ChangeLocationDialog v-if="showThumbnailMigrationDialog"
      :title="$t('settings.advanced.thumbnail_cache.current_location')"
      :description="$t('settings.advanced.thumbnail_cache.migration_hint')"
      :current-location="thumbnailCacheDir"
      :new-location="pendingThumbnailCacheDir === undefined ? '' : pendingThumbnailCacheDir === null ? $t('settings.database.system_default') : `${pendingThumbnailCacheDir}/lap-thumbnail-cache`"
      :fixed-location="pendingThumbnailCacheDir === null"
      :busy="isChangingThumbnailCache"
      :confirm-disabled="thumbnailMigrationPreview === 'counting' || thumbnailMigrationPreview === 'error'"
      :cancel-disabled="thumbnailMigrationCancelling"
      :confirm-text="$t('settings.advanced.thumbnail_cache.start')"
      :cancel-text="$t(thumbnailMigrationCancelled ? 'msgbox.close' : 'msgbox.cancel')"
      @selected="prepareThumbnailMigration"
      @confirm="pendingThumbnailCacheDir !== undefined && moveThumbnailCache(pendingThumbnailCacheDir)"
      @cancel="cancelThumbnailMigration"
      @error="toast.error(String($event))">
      <div v-if="pendingThumbnailCacheDir !== undefined" class="space-y-2 text-sm" role="status" aria-live="polite">
        <div class="flex items-center justify-between gap-2 text-base-content/70">
          <span>{{ thumbnailMigrationStatusText }}</span>
          <span v-if="thumbnailMigrationPreview === 'ready' && thumbnailCacheProgress.phase !== 'rolling_back'" class="tabular-nums shrink-0">{{ formatMigrationCount(thumbnailCacheProgress.completed) }} / {{ formatMigrationCount(thumbnailCacheProgress.total) }}</span>
        </div>
        <progress class="progress progress-primary w-full" :value="thumbnailCacheProgress.completed" :max="Math.max(thumbnailCacheProgress.total, 1)" :aria-label="$t('settings.advanced.thumbnail_cache.migration_progress')"></progress>
        <p v-if="thumbnailMigrationError" class="text-error/70 wrap-break-word" role="alert">{{ thumbnailMigrationError }}</p>
      </div>
    </ChangeLocationDialog>

    <ChangeLocationDialog v-if="showChangeDbStorageDialog"
      :title="$t('settings.database.prechange_title')"
      :description="$t('settings.database.prechange_message')"
      :current-location="dbStorageDir"
      :new-location="pendingDbStorageDir"
      :busy="isChangingDbStorage"
      :confirm-disabled="isChangingThumbnailCache"
      :cancel-disabled="isChangingDbStorage"
      :confirm-text="isChangingDbStorage ? $t('tooltip.loading') : stripTrailingEllipsis($t('settings.database.change_location'))"
      @selected="pendingDbStorageDir = $event"
      @confirm="moveDbStorage"
      @cancel="showChangeDbStorageDialog = false"
      @error="toast.error(String($event))"
    />

    <MessageBox
      v-if="showResetDbStorageDialog"
      :title="$t('settings.database.restore_default_confirm_title')"
      :message="$t('settings.database.restore_default_confirm_message')"
      :OkText="$t('settings.database.restore_default_confirm_ok')"
      :cancelText="$t('msgbox.cancel')"
      @ok="confirmResetDbStorageDir"
      @cancel="showResetDbStorageDialog = false"
    />

    <BackupDialog
      v-if="showBackupDialog"
      @done="showBackupDialog = false"
      @cancel="showBackupDialog = false"
    />

    <RestoreDialog
      v-if="showRestoreDialog"
      @done="onRestoreDone"
      @cancel="showRestoreDialog = false"
    />
  </div>
</template>

<script setup lang="ts">

import { ref, watch, computed, onMounted, onUnmounted } from 'vue';
import { LogicalSize } from '@tauri-apps/api/dpi';
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';
import { invoke } from '@tauri-apps/api/core';
import { emit, listen } from '@tauri-apps/api/event';
import { ask } from '@tauri-apps/plugin-dialog';
import { useI18n } from 'vue-i18n';
import { config, libConfig } from '@/common/config';
import { normalizeThumbnailSize } from '@/common/thumbnailProfiles';
import { THUMBNAIL_BADGE, GRID_LABEL_ORDER, MAP_MARKER_SIZES, SETTINGS_TAB, SETTINGS_BASE_WIDTH, SETTINGS_BASE_HEIGHT, SLIDE_SHOW_TRANSITION, SLIDE_SHOW_TRANSITION_ORDER, SLIDE_SHOW_TRANSITION_DURATIONS } from '@/common/constants';
import {
  getAppConfig,
  getXmpPersonGroupMapping,
  setXmpPersonGroupMapping,
  getXmpSidecarNaming,
  setXmpSidecarNaming,
  getGoogleTakeoutImport,
  setGoogleTakeoutImport,
  getWatchAlbums,
  setWatchAlbums,
  cleanUnusedThumbnailCache,
  getThumbnailCacheLocation,
  getThumbnailCacheSize,
  getThumbnailCacheMigrationCount,
  changeThumbnailCacheLocation,
  cancelThumbnailCacheMigration,
  getDbStorageDir,
  getDbStorageInfo,
  changeDbStorageDir,
  resetDbStorageDir,
  isFaceIndexing,
  isUsingCustomDbStorage,
  getImageSearchModelStatus,
  setImageSearchModel,
  downloadMultilingualImageSearchModel,
  cancelMultilingualImageSearchModelDownload,
  listenImageSearchModelDownloadProgress,
} from '@/common/api';
import { formatFileSize, isLinux, isMac, SCALE_VALUES, stripTrailingEllipsis } from '@/common/utils';
import { useAppearance } from '@/composables/useAppearance';
import { BUILTIN_THEMES, findTheme, readBuiltinThemeColors, sanitizeThemeOverrides, themeLabel, type ThemeAppearance, type ThemeColors } from '@/common/themes';
import { getShortcutLabels, ShortcutActionId, ShortcutPlatform } from '@/common/shortcuts';
import { useToast } from '@/common/toast';
import { IconClose, IconEdit, IconRestore } from '@/common/icons';

import TitleBar from '@/components/TitleBar.vue';
import SettingsAbout from '@/components/SettingsAbout.vue';
import MessageBox from '@/components/MessageBox.vue';
import StatusBarFieldsDialog from '@/components/StatusBarFieldsDialog.vue';
import ThemeEditorDialog from '@/components/ThemeEditorDialog.vue';
import ModalDialog from '@/components/ModalDialog.vue';
import ChangeLocationDialog from '@/components/ChangeLocationDialog.vue';
import BackupDialog from '@/components/BackupDialog.vue';
import RestoreDialog from '@/components/RestoreDialog.vue';
import TButton from '@/components/TButton.vue';

/// i18n
const { locale, messages, t } = useI18n();
const localeMsg = computed(() => messages.value[config.settings.language] as any);
const toast = useToast();
const shortcutPlatform: ShortcutPlatform = isMac ? 'mac' : (isLinux ? 'linux' : 'windows');
const settingsTabs = [
  { id: SETTINGS_TAB.GENERAL, label: 'settings.general.title' },
  { id: SETTINGS_TAB.GRID, label: 'settings.grid.title' },
  { id: SETTINGS_TAB.IMAGE_VIEW, label: 'settings.image_view.title' },
  { id: SETTINGS_TAB.IMAGE_SEARCH, label: 'settings.image_search.title' },
  { id: SETTINGS_TAB.RAW, label: 'settings.raw.title' },
  { id: SETTINGS_TAB.METADATA, label: 'settings.metadata.title' },
  { id: SETTINGS_TAB.ADVANCED, label: 'settings.advanced.title' },
  { id: SETTINGS_TAB.SHORTCUTS, label: 'settings.shortcuts.title' },
  { id: SETTINGS_TAB.ABOUT, label: 'settings.about.title' },
];
const rawPreviewFields = [
  { key: 'rawPreviewSource', hint: 'preview_source_hint', options: ['embedded', 'rendered', 'brightened'] },
];

const appWindow = getCurrentWebviewWindow()
let unlistenCloseRequested: (() => void) | null = null;

const autoWriteXmp = ref<boolean | null>(null);
const xmpPersonGroupMapping = ref<boolean | null>(null);
const googleTakeoutImport = ref<boolean | null>(null);
const googleTakeoutBusy = ref(false);
const watchAlbums = ref<boolean | null>(null);
const watchAlbumsBusy = ref(false);
const xmpSidecarNaming = ref<'extension' | 'basename' | null>(null);
const xmpSidecarNamingBusy = ref(false);
const xmpGroupMappingBusy = ref(false);
const xmpBusy = ref(false);
type XmpFailure = { fileId: number; error: string; conflict: boolean };
type XmpStatus = { libraryId: string; pending: number; failed: number; failures: XmpFailure[] };
const xmpStatus = ref<XmpStatus | null>(null);
const xmpError = ref('');
const xmpWaiting = computed(() => Math.max(0, (xmpStatus.value?.pending ?? 0) - (xmpStatus.value?.failed ?? 0)));
let unlistenXmpWriteback: (() => void) | null = null;
let xmpStatusRequest = 0;

async function refreshXmpStatus() {
  const request = ++xmpStatusRequest;
  try {
    const status = await invoke<XmpStatus>('get_xmp_writeback_status');
    if (request !== xmpStatusRequest || (libConfig._libraryId && status.libraryId !== libConfig._libraryId)) return;
    xmpStatus.value = status;
    xmpError.value = '';
  } catch (error) {
    if (request === xmpStatusRequest) xmpError.value = String(error);
  }
}

async function resolveXmp(fileId: number, action: 'retry' | 'read' | 'overwrite') {
  const libraryId = xmpStatus.value?.libraryId;
  if (!libraryId || xmpBusy.value) return;
  xmpBusy.value = true;
  ++xmpStatusRequest;
  try {
    const changes = await invoke<Record<string, unknown> | null>('resolve_xmp_writeback', { libraryId, fileId, action });
    if (changes && (!libConfig._libraryId || libraryId === libConfig._libraryId)) {
      const payload = { message: 'update-file-meta', libraryId, fileId, changes };
      await Promise.all([emit('message-from-image-viewer', payload), emit('message-from-content', payload), emit('tags-changed')]);
    }
  } catch (error) {
    toast.error(String(error));
  } finally {
    await refreshXmpStatus();
    xmpBusy.value = false;
  }
}
async function setXmpAutoWrite(event: Event) {
  const input = event.target as HTMLInputElement;
  xmpBusy.value = true;
  try {
    await invoke('set_xmp_auto_write', { enabled: input.checked });
    autoWriteXmp.value = input.checked;
  } catch (error) {
    toast.error(String(error));
    try {
      const config = await getAppConfig();
      if (config) autoWriteXmp.value = Boolean(config.auto_write_xmp);
    } catch (error) {
      toast.error(String(error));
    }
  } finally {
    input.checked = autoWriteXmp.value ?? false;
    xmpBusy.value = false;
  }
}

async function setGoogleTakeoutImportFromInput(event: Event) {
  const input = event.target as HTMLInputElement;
  if (googleTakeoutBusy.value) return;
  googleTakeoutBusy.value = true;
  try {
    const ok = await setGoogleTakeoutImport(input.checked);
    if (ok) {
      googleTakeoutImport.value = input.checked;
    } else {
      input.checked = googleTakeoutImport.value ?? false;
    }
  } finally {
    googleTakeoutBusy.value = false;
  }
}

async function setWatchAlbumsFromInput(event: Event) {
  const input = event.target as HTMLInputElement;
  if (watchAlbumsBusy.value) return;
  watchAlbumsBusy.value = true;
  try {
    const ok = await setWatchAlbums(input.checked);
    if (ok) {
      watchAlbums.value = input.checked;
    } else {
      input.checked = watchAlbums.value ?? true;
    }
  } finally {
    watchAlbumsBusy.value = false;
  }
}

async function setXmpGroupMappingFromInput(event: Event) {
  const input = event.target as HTMLInputElement;
  xmpGroupMappingBusy.value = true;
  try {
    const ok = await setXmpPersonGroupMapping(input.checked);
    if (!ok) {
      toast.error(t('settings.metadata.group_mapping_failed'));
      return;
    }
    xmpPersonGroupMapping.value = input.checked;
    toast.success(t('settings.metadata.group_mapping_saved'));
  } finally {
    input.checked = xmpPersonGroupMapping.value ?? false;
    xmpGroupMappingBusy.value = false;
  }
}

async function setXmpSidecarNamingFromSelect(event: Event) {
  const select = event.target as HTMLSelectElement;
  const nextValue = select.value === 'basename' ? 'basename' : 'extension';
  xmpSidecarNamingBusy.value = true;
  try {
    const ok = await setXmpSidecarNaming(nextValue);
    if (ok) {
      xmpSidecarNaming.value = nextValue;
    }
  } finally {
    select.value = xmpSidecarNaming.value ?? 'extension';
    xmpSidecarNamingBusy.value = false;
  }
}

const cleanupKey = 'settings.advanced.thumbnail_cache.cleanup';
const cleanupLibraryCount = ref(0);
const cleanupOpen = ref(false);
const cleanupRunning = ref(false);
const cleanupTotal = ref(0);
const cleanupCompleted = ref(0);
const cleanupLibraryName = ref('');
const cleanupBytes = ref(0);
const cleanupFiles = ref(0);
const cleanupListError = ref(false);
const cleanupFailures = ref<{ id: string; name: string; error: string }[]>([]);
const thumbnailCacheBytes = ref<number | null>(null);
const thumbnailCacheSizeFailed = ref(false);
let thumbnailCacheSizeRequest = 0;
const thumbnailCacheSizeText = computed(() =>
  thumbnailCacheSizeFailed.value
    ? t('msgbox.manage_libraries.unable_to_load')
    : thumbnailCacheBytes.value === null
      ? t('tooltip.loading')
      : formatFileSize(thumbnailCacheBytes.value),
);

async function refreshThumbnailCacheSize(force = false) {
  if (!force && thumbnailCacheBytes.value !== null && !thumbnailCacheSizeFailed.value) return;
  const request = ++thumbnailCacheSizeRequest;
  thumbnailCacheBytes.value = null;
  thumbnailCacheSizeFailed.value = false;
  try {
    const size = await getThumbnailCacheSize();
    if (request === thumbnailCacheSizeRequest) thumbnailCacheBytes.value = Number(size);
  } catch {
    if (request === thumbnailCacheSizeRequest) thumbnailCacheSizeFailed.value = true;
  }
}

const dbStorageBytes = ref<number | null>(null);
const dbStorageSizeFailed = ref(false);
let dbStorageSizeRequest = 0;
const dbStorageSizeText = computed(() =>
  dbStorageSizeFailed.value
    ? t('msgbox.manage_libraries.unable_to_load')
    : dbStorageBytes.value === null
      ? t('tooltip.loading')
      : formatFileSize(dbStorageBytes.value),
);

async function refreshDbStorageSize(force = false) {
  if (!force && dbStorageBytes.value !== null && !dbStorageSizeFailed.value) return;
  const request = ++dbStorageSizeRequest;
  dbStorageBytes.value = null;
  dbStorageSizeFailed.value = false;
  try {
    const info = await getDbStorageInfo();
    if (!Array.isArray(info)) {
      if (request === dbStorageSizeRequest) dbStorageSizeFailed.value = true;
      return;
    }
    const total = info.reduce((sum: number, item: { dbFileSize?: number }) => sum + Number(item?.dbFileSize || 0), 0);
    if (request === dbStorageSizeRequest) dbStorageBytes.value = total;
  } catch {
    if (request === dbStorageSizeRequest) dbStorageSizeFailed.value = true;
  }
}

watch(
  () => config.settings.tabIndex,
  (tab) => {
    if (tab === SETTINGS_TAB.ADVANCED) {
      void refreshThumbnailCacheSize();
      void refreshDbStorageSize();
    }
  },
  { immediate: true },
);
async function cleanThumbnailCache() {
  if (cleanupOpen.value || !cleanupLibraryCount.value) return;
  cleanupOpen.value = true;
  cleanupRunning.value = true;
  cleanupTotal.value = 0;
  cleanupCompleted.value = 0;
  cleanupBytes.value = 0;
  cleanupFiles.value = 0;
  cleanupFailures.value = [];
  cleanupListError.value = false;
  try {
    const appConfig = await getAppConfig();
    if (!appConfig) {
      cleanupListError.value = true;
      return;
    }
    const libraries = (appConfig.libraries ?? []).filter((library: { id: string }) => library.id);
    cleanupLibraryCount.value = libraries.length;
    cleanupTotal.value = libraries.length;
    for (const { id, name } of libraries) {
      cleanupLibraryName.value = name;
      try {
        const result = await cleanUnusedThumbnailCache(id) as { filesRemoved: number; bytesFreed: number };
        cleanupFiles.value += result.filesRemoved;
        cleanupBytes.value += result.bytesFreed;
      } catch (error) {
        cleanupFailures.value.push({ id, name, error: String(error) });
      }
      cleanupCompleted.value++;
    }
  } finally {
    cleanupRunning.value = false;
    void refreshThumbnailCacheSize(true);
  }
}

const thumbnailCacheDir = ref('');
const thumbnailCacheAvailable = ref(true);
const hasCustomThumbnailCache = ref(false);
const isChangingThumbnailCache = ref(false);
const showThumbnailMigrationDialog = ref(false);
const pendingThumbnailCacheDir = ref<string | null | undefined>(undefined);
const thumbnailMigrationCancelling = ref(false);
const thumbnailMigrationCancelled = ref(false);
const thumbnailMigrationError = ref('');
const thumbnailMigrationPreview = ref<'counting' | 'ready' | 'unavailable' | 'error'>('counting');
let thumbnailMigrationPreviewRequest = 0;
let thumbnailMigrationOperationId = '';
const thumbnailCacheProgress = ref({ phase: 'counting', completed: 0, total: 0 });
const migrationCountFormatter = computed(() => new Intl.NumberFormat(locale.value));
const formatMigrationCount = (count: number) => migrationCountFormatter.value.format(count);
const thumbnailMigrationStatusText = computed(() => {
  if (thumbnailMigrationCancelled.value) return t('settings.advanced.thumbnail_cache.cancelled');
  if (thumbnailCacheProgress.value.phase === 'rolling_back') return t('settings.advanced.thumbnail_cache.rolling_back');
  if (thumbnailMigrationCancelling.value) return t('settings.advanced.thumbnail_cache.cancelling');
  if (isChangingThumbnailCache.value) {
    const phase = thumbnailCacheProgress.value.phase;
    return t(`settings.advanced.thumbnail_cache.${phase === 'copying' ? 'migrating' : phase === 'finishing' ? 'finishing' : 'counting'}`);
  }
  if (thumbnailMigrationPreview.value === 'counting') return t('settings.advanced.thumbnail_cache.counting');
  if (thumbnailMigrationPreview.value === 'unavailable') return t('settings.advanced.thumbnail_cache.unavailable');
  if (thumbnailMigrationPreview.value === 'error') return '';
  return t('settings.advanced.thumbnail_cache.ready');
});
const dbStorageDir = ref('');
const isChangingDbStorage = ref(false);
const hasCustomDbStorage = ref(false);
const showChangeDbStorageDialog = ref(false);
const pendingDbStorageDir = ref('');
const showResetDbStorageDialog = ref(false);
const showBackupDialog = ref(false);
const showStatusBarFieldsDialog = ref(false);
const showRestoreDialog = ref(false);
const isDownloadingMultilingualModel = ref(false);
const isCancelingMultilingualModelDownload = ref(false);
const multilingualModelDownloadProgress = ref(0);
const multilingualModelDownloadedBytes = ref(0);
const multilingualModelTotalBytes = ref(0);
const isMultilingualModelAvailable = ref(false);
const tiandituTokenInput = ref(String(config.settings.tiandituToken || ''));
const tiandituTokenStatus = ref<'idle' | 'saved' | 'empty'>('idle');
let unlistenImageSearchModelDownloadProgress: (() => void) | null = null;
let unlistenGridHoverInfoTooltip: (() => void) | null = null;

const onRestoreDone = () => {
  showRestoreDialog.value = false;
  emit('libraries-changed');
  void refreshDbStorageSize(true);
};

const languages = [
  { label: 'English', value: 'en' },
  { label: 'Česky', value: 'cs' },
  { label: 'Deutsch', value: 'de' },
  { label: 'Español', value: 'es' },
  { label: 'Français', value: 'fr' },
  { label: 'Italiano', value: 'it' },
  { label: 'Magyar', value: 'hu' },
  { label: 'Nederlands', value: 'nl' },
  { label: 'Polski', value: 'pl' },
  { label: 'Português', value: 'pt' },
  { label: 'Türkçe', value: 'tr' },
  { label: 'Русский', value: 'ru' },
  { label: 'Українська', value: 'uk' },
  { label: 'Tiếng Việt', value: 'vi' },
  { label: '中文简体', value: 'zh' },
  { label: '中文繁體', value: 'zh-TW' },
  { label: '日本語', value: 'ja' },
  { label: '한국어', value: 'ko' },
  { label: 'العربية', value: 'ar' },
];

const appearanceOptions = computed(() => {
  const options = localeMsg.value.settings.general.appearance_options;
  return Array.from({ length: options.length }, (_, i) => ({
    label: options[i],
    value: i,
  }));
});

const appearance = useAppearance();

// Show and edit the theme for the currently displayed appearance.
const themeAppearance = computed<ThemeAppearance>(() => appearance.value === 0 ? 'light' : 'dark');
const themeOverrides = computed(() => sanitizeThemeOverrides(config.settings.customThemes));
const themeOptions = computed(() =>
  BUILTIN_THEMES
    .filter(theme => theme.appearance === themeAppearance.value)
    .map(theme => ({
      label: themeLabel(theme, (key, fallback) => t(key, fallback)),
      value: theme.id,
    }))
);
const currentTheme = computed({
  get() {
    const value = themeAppearance.value === 'light'
      ? config.settings.lightThemeId
      : config.settings.darkThemeId;
    return findTheme(value, themeAppearance.value).id;
  },
  set(value: string) {
    if (themeAppearance.value === 'light') config.settings.lightThemeId = value;
    else config.settings.darkThemeId = value;
  },
});
const showThemeEditor = ref(false);
const editingThemeId = ref('');
const editingThemeTitle = ref('');
const editingThemeDefaults = ref<ThemeColors>({});
function openThemeEditor() {
  const theme = findTheme(currentTheme.value, themeAppearance.value);
  editingThemeId.value = theme.id;
  editingThemeTitle.value = themeLabel(theme, (key, fallback) => t(key, fallback));
  editingThemeDefaults.value = readBuiltinThemeColors();
  showThemeEditor.value = true;
}
function updateThemeOverrides(colors: ThemeColors | null) {
  const next = { ...themeOverrides.value };
  if (colors) next[editingThemeId.value] = colors;
  else delete next[editingThemeId.value];
  config.settings.customThemes = next;
}
watch(themeAppearance, () => {
  showThemeEditor.value = false;
});

const scaleOptions = computed(() => {
  const options = localeMsg.value.settings.general.font_size_options;
  const values = [0.8, 0.9, 1, 1.1, 1.2];
  return values.map((value, index) => ({
    value,
    label: options[index] ?? String(value),
  }));
});

const dateTimeFormatOptions = computed(() => {
  const options = localeMsg.value.settings.general.date_time_format_options || [];
  return options.map((label: string, value: number) => ({ label, value }));
});

// Define the wheel options using computed to react to language changes
const wheelOptions = computed(() => {
  const options = localeMsg.value.settings.image_view.mouse_wheel_options; // returns an array
  return [
    { label: options[0], value: 0 },  // 0: previous / next
    { label: options[1], value: 1 },  // 1: zoom in / out
  ];
});

const thumbnailQualityOptions = computed(() => {
  const labels = localeMsg.value.settings.advanced.thumbnail_cache.thumbnail_quality_options || [
    'Low(256px)',
    'Standard(512px)',
    'High(1024px)',
  ];
  return [
    { value: 256, label: labels[0] },
    { value: 512, label: labels[1] },
    { value: 1024, label: labels[2] },
  ];
});

const mapProviderOptions = computed(() => {
  const labels = localeMsg.value.settings.advanced.map.map_provider_options || [
    'Global (default)',
    'China (Tianditu)',
  ];
  return [
    { value: 'global', label: labels[0] },
    { value: 'tianditu', label: labels[1] },
  ];
});

const tiandituTokenStatusLabel = computed(() => {
  const labels: Record<string, string> = {
    saved: t('settings.advanced.map.tianditu_token_status_saved'),
    empty: t('settings.advanced.map.tianditu_token_status_empty'),
  };
  return labels[tiandituTokenStatus.value] || '';
});

const tiandituTokenStatusClass = computed(() => {
  if (tiandituTokenStatus.value === 'saved') return 'text-success';
  return 'text-base-content/50';
});

function onTiandituTokenInput() {
  tiandituTokenStatus.value = 'idle';
}

function normalizeTiandituToken(value: string) {
  const token = value.trim();
  const queryToken = token.match(/[?&]tk=([^&#\s]+)/i)?.[1];
  const normalizedToken = queryToken || token.replace(/^tk=/i, '');
  try {
    return decodeURIComponent(normalizedToken);
  } catch {
    return normalizedToken;
  }
}

function commitTiandituToken() {
  const token = normalizeTiandituToken(tiandituTokenInput.value);
  tiandituTokenInput.value = token;
  config.settings.tiandituToken = token;
  tiandituTokenStatus.value = token ? 'saved' : 'empty';
}

function onThumbnailSizeChange(event: Event) {
  const next = normalizeThumbnailSize((event.target as HTMLSelectElement).value);
  if (normalizeThumbnailSize(config.settings.thumbnailSize) === next) return;
  config.settings.thumbnailSize = next;
}

// Define the grid scaling options
const gridScalingOptions = computed(() => {
  const options = localeMsg.value.settings.grid.scaling_options;
  const result = [];

  for (let i = 0; i < options.length; i++) {
    result.push({ label: options[i], value: i });
  }

  return result;
});

const thumbnailCornerOptions = computed(() => {
  const options = localeMsg.value.settings.grid.thumbnail_corner_options;
  return options.map((label: string, index: number) => ({ label, value: index }));
});

const mapMarkerSizeOptions = computed(() => {
  const labels = localeMsg.value.settings.grid.map_marker_size_options;
  return MAP_MARKER_SIZES.map((size, index) => ({ label: labels[index], value: size }));
});

// Define the grid label options
const gridLabelOptions = computed(() => {
  const options = localeMsg.value.settings.grid.label_options;
  return GRID_LABEL_ORDER.map(value => ({ label: options[value], value }));
});

const thumbnailBadgeOptions = computed(() => {
  const options = localeMsg.value.settings.grid.thumbnail_badge_options;
  const values = [
    THUMBNAIL_BADGE.EMPTY,
    THUMBNAIL_BADGE.FILE_FORMAT,
    THUMBNAIL_BADGE.ISO,
    THUMBNAIL_BADGE.SHUTTER_SPEED,
    THUMBNAIL_BADGE.APERTURE,
    THUMBNAIL_BADGE.FOCAL_LENGTH,
    THUMBNAIL_BADGE.EXPOSURE,
  ];
  return options.map((label: string, index: number) => ({
    label,
    value: values[index],
  }));
});

// Define the navigator view mode options
const navigatorViewModeOptions = computed(() => {
  const options = localeMsg.value.settings.image_view.navigator_view_options;
  const result = [];

  for (let i = 0; i < options.length; i++) {
    result.push({ label: options[i], value: i });
  }

  return result;
});

// Define the navigator view size options
const navigatorViewSizeOptions = computed(() => {
  const options = localeMsg.value.settings.image_view.navigator_view_size_options;
  const result = [];

  for (let i = 0; i < options.length; i++) {
    result.push({ label: options[i], value: parseInt(options[i].split('(')[1].split('px')[0]) });
  }

  return result;
});

const viewBackgroundOptions = computed(() => {
  const options = localeMsg.value.settings.image_view.view_background_options;
  return options.map((label: string, value: number) => ({ label, value }));
});
const slideShowTransitionOptions = computed(() => {
  const options = localeMsg.value.settings.image_view.slide_show_transition_options;
  return SLIDE_SHOW_TRANSITION_ORDER
    .filter(value => options[value])
    .map(value => ({ label: options[value], value }));
});
const formatTransitionDuration = (ms: number) =>
  `${(ms / 1000).toLocaleString(String(locale.value), { maximumFractionDigits: 1 })} s`;

// Define the similarity options
const similarityOptions = computed(() => {
  const options = localeMsg.value.settings.image_search.similarity_options;
  // Use getter to retrieve thresholds
  const values = config.imageSearchThresholds ?? [0.32, 0.29, 0.26, 0.255];
  // Map index dummy as the value since v-model is thresholdIndex
  return values.map((val, i) => ({ label: options[i], value: i }));
});

const similarPhotoGroupingThresholdIndex = computed({
  get: () => config.settings.similarPhotos?.groupingThresholdIndex ?? 1,
  set: (value) => {
    if (!config.settings.similarPhotos) config.settings.similarPhotos = { groupingThresholdIndex: 1 };
    config.settings.similarPhotos.groupingThresholdIndex = Number(value);
  },
});

const similarPhotoGroupingOptions = computed(() => {
  const options = localeMsg.value.settings.similar_photos.grouping_strictness_options;
  const values = config.similarPhotoGroupingThresholds ?? [0.97, 0.93, 0.9, 0.85];
  return values.map((value, index) => ({ label: options[index], value: index }));
});

const imageSearchModelOptions = computed(() => {
  const options = localeMsg.value.settings.image_search.search_model_options || ['Default', 'Multilingual model'];
  return options.map((label: string, i: number) => ({ label, value: i }));
});

const imageSearchModelHint = computed(() => {
  return Number(config.settings.imageSearch.model || 0) === 1
    ? localeMsg.value.settings.image_search.multilingual_model_hint
    : localeMsg.value.settings.image_search.default_model_hint;
});

const multilingualModelDownloadSizeText = computed(() => {
  const downloaded = multilingualModelDownloadedBytes.value;
  const total = multilingualModelTotalBytes.value;
  if (total > 0) {
    return `${formatFileSize(downloaded)} / ${formatFileSize(total)}`;
  }
  return formatFileSize(downloaded);
});

const syncImageSearchModelStatus = async () => {
  const status = await getImageSearchModelStatus();
  if (!status) return;

  isMultilingualModelAvailable.value = Boolean(status.multilingualAvailable);
  if (Number(config.settings.imageSearch.model || 0) === 1 && !isMultilingualModelAvailable.value) {
    return;
  }

  try {
    await setImageSearchModel(config.settings.imageSearch.model || 0);
  } catch (error) {
    console.error('Failed to activate image search model:', error);
  }
};

// Define the face cluster threshold options
const faceClusterOptions = computed(() => {
  const options = localeMsg.value.settings.face_recognition?.cluster_threshold_options || 
    ['Very High', 'High', 'Medium', 'Low'];
  // Map index as value since v-model is clusterThresholdIndex
  return options.map((label: string, i: number) => ({ label, value: i }));
});

type ShortcutDisplayItem = {
  actionId: ShortcutActionId;
  labelKey: string;
  advanceLabelKey?: string;
  keys?: string[];
  backgroundValue?: number;
};

const shortcutDisplaySections: Array<{ key: string; items: ShortcutDisplayItem[] }> = [
  {
    key: 'global',
    items: [
      { actionId: 'app.sidebar.toggle', labelKey: 'toggle_sidebar' },
      { actionId: 'app.preferences', labelKey: 'open_settings' },
      { actionId: 'app.scale.increase', labelKey: 'font_increase' },
      { actionId: 'app.scale.decrease', labelKey: 'font_decrease' },
      { actionId: 'app.scale.reset', labelKey: 'font_reset' },
      { actionId: 'app.search', labelKey: 'search' },
    ],
  },
  {
    key: 'image_browsing',
    items: [
      { actionId: 'view.zoomIn', labelKey: 'thumbnail_increase' },
      { actionId: 'view.zoomOut', labelKey: 'thumbnail_decrease' },
      { actionId: 'view.previous', labelKey: 'previous_image' },
      { actionId: 'view.next', labelKey: 'next_image' },
      { actionId: 'view.first', labelKey: 'first_image' },
      { actionId: 'view.last', labelKey: 'last_image' },
      { actionId: 'view.pageUp', labelKey: 'page_up' },
      { actionId: 'view.pageDown', labelKey: 'page_down' },
      { actionId: 'view.quickPreview', labelKey: 'quick_preview' },
      { actionId: 'view.close', labelKey: 'close_viewer' },
      { actionId: 'file.openNewWindow', labelKey: 'open_new_window' },
      { actionId: 'file.openExternalApp', labelKey: 'open_external_app' },
      { actionId: 'file.editImage', labelKey: 'edit_image' },
      { actionId: 'file.searchSimilar', labelKey: 'search_similar' },
      { actionId: 'meta.info', labelKey: 'show_info' },
    ],
  },
  {
    key: 'viewing',
    items: [
      { actionId: 'view.zoomIn', labelKey: 'zoom_in' },
      { actionId: 'view.zoomOut', labelKey: 'zoom_out' },
      { actionId: 'view.zoomFit', labelKey: 'zoom_fit' },
      { actionId: 'meta.rotate', labelKey: 'rotate' },
      { actionId: 'meta.rotateCounterclockwise', labelKey: 'rotate_counterclockwise' },
      { actionId: 'view.toggleAfAreas', labelKey: 'toggle_af_areas' },
      { actionId: 'view.toggleFaces', labelKey: 'toggle_faces' },
      { actionId: 'view.togglePlayback', labelKey: 'toggle_playback' },
      { actionId: 'view.seekBackward', labelKey: 'seek_backward' },
      { actionId: 'view.seekForward', labelKey: 'seek_forward' },
      { actionId: 'view.cycleBackground', labelKey: 'cycle_background' },
      { actionId: 'view.cycleRawPreview', labelKey: 'cycle_raw_preview' },
      { actionId: 'view.toggleFullscreen', labelKey: 'fullscreen' },
    ],
  },
  {
    key: 'file_actions',
    items: [

      { actionId: 'file.rename', labelKey: 'rename_file' },
      { actionId: 'file.moveTo', labelKey: 'move_within_library' },
      { actionId: 'file.copy', labelKey: 'copy_file' },
      { actionId: 'file.copyPath', labelKey: 'copy_file_path' },
      { actionId: 'file.paste', labelKey: 'paste_file' },
      { actionId: 'file.reveal', labelKey: 'reveal_in_file_manager' },
      { actionId: 'file.refreshInfo', labelKey: 'refresh_file_info' },
      { actionId: 'file.trash', labelKey: 'move_to_trash' },
      { actionId: 'file.deletePermanently', labelKey: 'delete_permanently' },
    ],
  },
  {
    key: 'selection',
    items: [
      { actionId: 'file.selectAll', labelKey: 'select_all' },
      { actionId: 'file.selectNone', labelKey: 'select_none' },
      { actionId: 'file.invertSelection', labelKey: 'invert_selection' },
    ],
  },
  {
    key: 'metadata',
    items: [
      { actionId: 'meta.favorite', labelKey: 'toggle_favorite', advanceLabelKey: 'toggle_favorite_and_next' },
      { actionId: 'meta.rating.clear', labelKey: 'set_clear_rating', advanceLabelKey: 'set_clear_rating_and_next', keys: ['0 ~ 5'] },
      { actionId: 'meta.culling.pick', labelKey: 'mark_pick', advanceLabelKey: 'mark_pick_and_next' },
      { actionId: 'meta.culling.reject', labelKey: 'mark_rejected', advanceLabelKey: 'mark_rejected_and_next' },
      { actionId: 'meta.culling.unreviewed', labelKey: 'mark_unreviewed', advanceLabelKey: 'mark_unreviewed_and_next' },
      { actionId: 'meta.tag', labelKey: 'edit_tags' },
      { actionId: 'meta.collection', labelKey: 'edit_collections' },
      { actionId: 'meta.quickCollection', labelKey: 'quick_collection' },
      { actionId: 'meta.edit', labelKey: 'edit_metadata' },
    ],
  },
];

const shortcutSections = computed(() => {
  const shortcutMessages = localeMsg.value.settings.shortcuts;
  const translatedActionLabels: Partial<Record<ShortcutActionId, string>> = {
    'meta.edit': localeMsg.value.file_info.edit_metadata,
    'view.seekForward': t('video.controls.seek_forward'),
    'view.seekBackward': t('video.controls.seek_backward'),
    'view.toggleFullscreen': localeMsg.value.image_viewer.toolbar.fullscreen,
  };
  return shortcutDisplaySections.map((section) => {
    const items = section.items
      .map((item, order) => {
        const keys = item.keys ?? getDisplayShortcutKeys(item.actionId);
        const label = item.backgroundValue === undefined
          ? translatedActionLabels[item.actionId] ?? shortcutMessages.actions[getShortcutActionLabelKey(item)]
          : `${localeMsg.value.settings.image_view.view_background}: ${localeMsg.value.settings.image_view.view_background_options[item.backgroundValue]}`;
        const rows = [{ label, keys }];
        if (item.advanceLabelKey) {
          rows.push({
            label: shortcutMessages.actions[item.advanceLabelKey],
            keys: [shortcutPlatform === 'mac' ? '⇧' : 'Shift', ...keys],
          });
        }
        return { actionId: item.actionId, rows, order };
      })
      .filter((item) => item.rows[0].keys.length > 0);
    return {
      key: section.key,
      title: shortcutMessages.sections[section.key],
      items,
      columns: [
        items.filter((_, index) => index % 2 === 0),
        items.filter((_, index) => index % 2 === 1),
      ],
    };
  });
});

function getShortcutActionLabelKey(item: ShortcutDisplayItem): string {
  if (item.actionId === 'file.reveal' && shortcutPlatform === 'mac') {
    return 'reveal_in_finder';
  }
  return item.labelKey;
}

function getDisplayShortcutKeys(actionId: ShortcutActionId): string[] {
  const labels = getShortcutLabels(actionId, shortcutPlatform);
  const label = getPreferredShortcutLabel(actionId, labels);
  return splitShortcutLabel(label);
}

function getPreferredShortcutLabel(actionId: ShortcutActionId, labels: string[]): string {
  if (actionId === 'app.scale.increase') {
    return labels.find((label) => label.includes('+')) || labels[0] || '';
  }
  return labels[0] || '';
}

function splitShortcutLabel(label: string): string[] {
  if (!label) return [];
  if (shortcutPlatform === 'mac') {
    return splitMacShortcutLabel(label);
  }

  let normalized = label
    .replace(/←/g, 'Left')
    .replace(/→/g, 'Right')
    .replace(/↑/g, 'Up')
    .replace(/↓/g, 'Down');

  normalized = normalized
    .replace(/\+\+$/, '+Plus')
    .replace(/\+=$/, '+=')
    .replace(/\+-$/, '+Minus')
    .replace(/\+0$/, '+0')
    .replace(/\+,/g, '+Comma');

  return normalized
    .split('+')
    .filter(Boolean)
    .map((key) => {
      key = key.trim();
      if (key === 'Plus') return '+';
      if (key === 'Minus') return '-';
      if (key === 'Comma') return ',';
      if (key === 'Del') return 'Delete';
      return key;
    });
}

function splitMacShortcutLabel(label: string): string[] {
  const modifierKeys = new Set(['⌘', '⌥', '⇧', '⌃']);
  const keys: string[] = [];
  let remaining = label;

  while (remaining.length > 0 && modifierKeys.has(remaining[0])) {
    keys.push(remaining[0]);
    remaining = remaining.slice(1);
  }

  if (remaining.startsWith('Fn')) {
    keys.push('Fn');
    remaining = remaining.slice(2);
  }

  if (remaining.length > 0) {
    keys.push(remaining);
  }

  return keys;
}

const onImageSearchModelChange = async (event: Event) => {
  const select = event.target as HTMLSelectElement;
  const nextModel = Number(select.value || 0);
  const previousModel = Number(config.settings.imageSearch.model || 0);

  if (nextModel !== 1) {
    try {
      await setImageSearchModel(nextModel);
      config.settings.imageSearch.model = nextModel;
    } catch (error) {
      select.value = String(previousModel);
      toast.error(error?.message || String(error));
    }
    return;
  }

  if (isMultilingualModelAvailable.value) {
    try {
      await setImageSearchModel(nextModel);
      config.settings.imageSearch.model = nextModel;
    } catch (error) {
      select.value = String(previousModel);
      toast.error(error?.message || String(error));
    }
    return;
  }

  select.value = String(previousModel);
  const shouldDownload = await ask(
    localeMsg.value.settings.image_search.multilingual_model_download_message,
    {
      title: localeMsg.value.settings.image_search.multilingual_model_download_title,
      kind: 'info',
      okLabel: localeMsg.value.settings.image_search.download,
      cancelLabel: localeMsg.value.msgbox?.cancel || 'Cancel',
    },
  );

  if (!shouldDownload) {
    return;
  }

  await startMultilingualModelDownload(previousModel);
};

const startMultilingualModelDownload = async (previousModel: number) => {
  if (isDownloadingMultilingualModel.value) return;

  isDownloadingMultilingualModel.value = true;
  isCancelingMultilingualModelDownload.value = false;
  multilingualModelDownloadProgress.value = 0;
  multilingualModelDownloadedBytes.value = 0;
  multilingualModelTotalBytes.value = 0;

  try {
    await downloadMultilingualImageSearchModel();
    isDownloadingMultilingualModel.value = false;
    isMultilingualModelAvailable.value = true;
    await setImageSearchModel(1);
    config.settings.imageSearch.model = 1;
    multilingualModelDownloadProgress.value = 100;
    if (multilingualModelTotalBytes.value > 0) {
      multilingualModelDownloadedBytes.value = multilingualModelTotalBytes.value;
    }
  } catch (error) {
    if (isCancelingMultilingualModelDownload.value || String(error).includes('Download canceled')) {
      isCancelingMultilingualModelDownload.value = false;
      isDownloadingMultilingualModel.value = false;
      config.settings.imageSearch.model = previousModel;
      multilingualModelDownloadProgress.value = 0;
      multilingualModelDownloadedBytes.value = 0;
      multilingualModelTotalBytes.value = 0;
      return;
    }
    isDownloadingMultilingualModel.value = false;
    config.settings.imageSearch.model = previousModel;
    const errorMessage = typeof error === 'string' ? error : error?.message;
    toast.error(errorMessage || localeMsg.value.settings.image_search.multilingual_model_download_failed);
  }
};

const cancelMultilingualModelDownload = async () => {
  if (!isDownloadingMultilingualModel.value) return;

  isCancelingMultilingualModelDownload.value = true;
  isDownloadingMultilingualModel.value = false;
  multilingualModelDownloadProgress.value = 0;
  multilingualModelDownloadedBytes.value = 0;
  multilingualModelTotalBytes.value = 0;
  await cancelMultilingualImageSearchModelDownload();
};

onMounted(async () => {
  window.addEventListener('keydown', handleKeyDown);
  if (!settingsTabs.some(tab => tab.id === config.settings.tabIndex)) {
    config.settings.tabIndex = SETTINGS_TAB.GENERAL;
  }
  if (typeof config.settings.imageSearch.model !== 'number') {
    config.settings.imageSearch.model = 0;
  }
  unlistenImageSearchModelDownloadProgress = await listenImageSearchModelDownloadProgress((event: any) => {
    const progress = Number(event?.payload?.progress ?? 0);
    multilingualModelDownloadProgress.value = Math.max(0, Math.min(100, progress));
    multilingualModelDownloadedBytes.value = Math.max(0, Number(event?.payload?.downloadedBytes ?? 0));
    multilingualModelTotalBytes.value = Math.max(0, Number(event?.payload?.totalBytes ?? 0));
  });
  unlistenGridHoverInfoTooltip = await listen('settings-gridHoverInfoTooltip-changed', (event) => {
    config.settings.grid.hoverInfoTooltip = Boolean(event.payload);
  });
  await syncImageSearchModelStatus();
  applyWindowScale(Number(config.settings.scale || 1));
  dbStorageDir.value = (await getDbStorageDir()) || '';
  hasCustomDbStorage.value = await isUsingCustomDbStorage();
  try {
    const cacheLocation = await getThumbnailCacheLocation() as any;
    thumbnailCacheDir.value = cacheLocation.path;
    hasCustomThumbnailCache.value = cacheLocation.custom;
    thumbnailCacheAvailable.value = cacheLocation.available !== false;
  } catch (error) {
    toast.error(String(error));
  }

  
  const appConfig = await getAppConfig();
  cleanupLibraryCount.value = appConfig?.libraries?.length ?? 0;
  autoWriteXmp.value = appConfig ? Boolean(appConfig.auto_write_xmp) : null;
  const groupMapping = await getXmpPersonGroupMapping();
  xmpPersonGroupMapping.value = typeof groupMapping === 'boolean' ? groupMapping : null;
  const sidecarNaming = await getXmpSidecarNaming();
  xmpSidecarNaming.value = sidecarNaming === 'basename' ? 'basename' : 'extension';
  const takeoutImport = await getGoogleTakeoutImport();
  googleTakeoutImport.value = typeof takeoutImport === 'boolean' ? takeoutImport : false;
  const watchAlbumsSetting = await getWatchAlbums();
  watchAlbums.value = typeof watchAlbumsSetting === 'boolean' ? watchAlbumsSetting : true;
  void refreshXmpStatus();
  unlistenXmpWriteback = await listen<{ libraryId: string }>('xmp-writeback-changed', ({ payload }) => {
    if (!xmpBusy.value && (!libConfig._libraryId || payload.libraryId === libConfig._libraryId)) {
      void refreshXmpStatus();
    }
  });

  // Show window after mount
  await appWindow.show();

  // Destroy the window on close (rather than merely `close()`, which leaves the
  // label registered) so reopening always creates a fresh window. Re-showing a
  // closed transparent window can fail silently on Windows.
  unlistenCloseRequested = await appWindow.onCloseRequested(async (event) => {
    event.preventDefault();
    if (cleanupRunning.value) return;
    if (isChangingThumbnailCache.value) {
      toast.error(t('settings.advanced.thumbnail_cache.busy'));
      return;
    }
    await appWindow.destroy();
  });
});

onUnmounted(() => {
  if (unlistenCloseRequested) {
    unlistenCloseRequested();
    unlistenCloseRequested = null;
  }
  if (isDownloadingMultilingualModel.value) {
    void cancelMultilingualImageSearchModelDownload();
  }
  if (unlistenImageSearchModelDownloadProgress) {
    unlistenImageSearchModelDownloadProgress();
    unlistenImageSearchModelDownloadProgress = null;
  }
  if (unlistenGridHoverInfoTooltip) {
    unlistenGridHoverInfoTooltip();
    unlistenGridHoverInfoTooltip = null;
  }
  if (unlistenXmpWriteback) {
    unlistenXmpWriteback();
    unlistenXmpWriteback = null;
  }
  document.documentElement.style.fontSize = '';
  window.removeEventListener('keydown', handleKeyDown);
});

// general settings
watch(() => config.settings.tabIndex, (newValue) => {
  emit('settings-settingsTabIndex-changed', newValue);
});
// Emit one coalesced theme payload so a save that changes the custom theme and
// its selected ID does not apply two different themes across windows.
watch(
  () => [
    config.settings.appearance,
    config.settings.lightThemeId,
    config.settings.darkThemeId,
    config.settings.customThemes,
  ],
  () => {
    emit('settings-theme-changed', {
      appearance: config.settings.appearance,
      lightThemeId: config.settings.lightThemeId,
      darkThemeId: config.settings.darkThemeId,
      customThemes: config.settings.customThemes,
    });
  },
  { deep: true },
);
watch(() => config.settings.scale, (newValue) => {
  applyWindowScale(Number(newValue || 1));
  updateSettingsWindowSize(Number(newValue || 1));
  emit('settings-scale-changed', newValue);
});
function changeLanguage(language: string) {
  // Notify main immediately; waiting for the locale bundle would lose startup races.
  void emit('settings-language-changed', language);
  void config.setLanguage(language, { fromUser: true });
}
watch(() => config.settings.fileDeleteBehavior, (behavior) => {
  void emit('settings-fileDeleteBehavior-changed', behavior);
});
watch(() => config.settings.showToolTip, (newValue) => {
  emit('settings-showToolTip-changed', newValue);
});
watch(() => config.settings.showStatusBar, (newValue) => {
  emit('settings-showStatusBar-changed', newValue);
});
watch(() => config.settings.autoCheckUpdates, (newValue) => {
  emit('settings-autoCheckUpdates-changed', newValue);
});
// watch(() => config.settings.showComment, (newValue) => {
//   emit('settings-showComment-changed', newValue);
// });
watch(() => config.settings.debugMode, (newValue) => {
  emit('settings-debugMode-changed', newValue);
});
watch(() => config.settings.dateTimeFormat, (newValue) => {
  emit('settings-dateTimeFormat-changed', newValue);
});
watch(() => config.settings.groupRawJpegPairs, (newValue) => {
  emit('settings-groupRawJpegPairs-changed', newValue);
});


watch(() => config.settings.rawPairDisplaySource, (newValue) => {
  emit('settings-rawPairDisplaySource-changed', newValue);
});
watch(() => config.settings.rawPreviewSource, (newValue) => {
  emit('settings-rawPreviewSource-changed', newValue);
});

// grid view settings
watch(() => config.settings.thumbnailSize, (newValue) => {
  emit('settings-thumbnailSize-changed', newValue);
});

watch(() => [config.settings.defaultCreator, config.settings.defaultCopyright], ([defaultCreator, defaultCopyright]) => {
  emit('settings-metadata-defaults-changed', { defaultCreator, defaultCopyright });
});
watch(() => config.settings.importXmpSidecars, (newValue) => {
  emit('settings-importXmpSidecars-changed', Boolean(newValue));
});

watch(() => config.settings.mapProvider, (newValue) => {
  emit('settings-mapProvider-changed', newValue);
});
watch(() => config.settings.tiandituToken, (newValue) => {
  emit('settings-tiandituToken-changed', newValue);
});
watch(() => config.settings.grid.scaling, (newValue) => {
  emit('settings-gridScaling-changed', newValue);
});
watch(() => config.settings.grid.thumbnailCorners, (newValue) => {
  emit('settings-gridThumbnailCorners-changed', newValue);
});
watch(() => config.settings.grid.spacing, (newValue) => {
  emit('settings-gridSpacing-changed', newValue);
});
watch(() => config.settings.grid.labelPrimary, (newValue) => {
  emit('settings-gridLabelPrimary-changed', newValue);
});
watch(() => config.settings.grid.labelSecondary, (newValue) => {
  emit('settings-gridLabelSecondary-changed', newValue);
});
watch(() => config.settings.grid.thumbnailBadge, (newValue) => {
  emit('settings-gridThumbnailBadge-changed', newValue);
});
watch(() => config.settings.grid.hoverInfoTooltip, (newValue) => {
  emit('settings-gridHoverInfoTooltip-changed', newValue);
});
watch(() => config.settings.mapMarkerSize, (newValue) => {
  emit('settings-mapMarkerSize-changed', newValue);
});
// image viewer settings
watch(() => config.settings.imageFitMode, (newValue) => {
  emit('settings-imageFitMode-changed', newValue);
});
watch(() => config.settings.mouseWheelMode, (newValue) => {
  emit('settings-mouseWheelMode-changed', newValue);
});
watch(() => config.settings.navigatorViewMode, (newValue) => {
  emit('settings-navigatorViewMode-changed', newValue);
});
watch(() => config.settings.navigatorViewSize, (newValue) => {
  emit('settings-navigatorViewSize-changed', newValue);
});
watch(() => config.settings.navigatorSharpnessGrid, (newValue) => {
  emit('settings-navigatorSharpnessGrid-changed', newValue);
});
watch(() => config.settings.viewBackground, (newValue) => {
  emit('settings-viewBackground-changed', newValue);
});
watch(() => config.settings.slideShowTransition, (newValue) => {
  emit('settings-slideShowTransition-changed', newValue);
});
watch(() => config.settings.slideShowTransitionDuration, (newValue) => {
  emit('settings-slideShowTransitionDuration-changed', newValue);
});
watch(() => config.settings.autoPlayVideo, (newValue) => {
  emit('settings-autoPlayVideo-changed', newValue);
});
watch(() => config.settings.loopVideo, (newValue) => {
  emit('settings-loopVideo-changed', newValue);
});

// image search settings
watch(() => config.settings.imageSearch.model, (newValue) => {
  emit('settings-imageSearchModel-changed', newValue);
});
watch(() => config.settings.imageSearch.thresholdIndex, (newValue) => {
  emit('settings-imageSearchThresholdIndex-changed', newValue);
});
watch(similarPhotoGroupingThresholdIndex, (newValue) => {
  emit('settings-similarPhotoGroupingThresholdIndex-changed', newValue);
});

// face settings
watch(() => config.settings.face.clusterThresholdIndex, (newValue) => {
  emit('settings-faceClusterThresholdIndex-changed', newValue);
});

// Handle keyboard shortcuts
function handleKeyDown(event: KeyboardEvent) {
  if (showStatusBarFieldsDialog.value) return;
  if (showThemeEditor.value) {
    if (event.key === 'Escape') {
      event.preventDefault();
      showThemeEditor.value = false;
    }
    return;
  }
  if (cleanupOpen.value) {
    if (event.key === 'Escape') {
      event.preventDefault();
      if (!cleanupRunning.value) cleanupOpen.value = false;
    }
    if (event.key === 'Tab' && cleanupRunning.value) event.preventDefault();
    return;
  }
  const navigationKeys = ['Tab', 'Escape'];

  // Disable default behavior for certain keys
  if (navigationKeys.includes(event.key)) {
    event.preventDefault();
  }

  switch (event.key) {
    case 'Tab': {
      const current = settingsTabs.findIndex(tab => tab.id === config.settings.tabIndex);
      config.settings.tabIndex = settingsTabs[(current + 1) % settingsTabs.length].id;
      break;
    }
    case 'Escape':
      if (showThumbnailMigrationDialog.value) { void cancelThumbnailMigration(); return; }
      if (isChangingThumbnailCache.value) return;
      // Close the topmost dialog first
      if (showBackupDialog.value) { showBackupDialog.value = false; return; }
      if (showRestoreDialog.value) { showRestoreDialog.value = false; return; }
      if (showChangeDbStorageDialog.value) { if (!isChangingDbStorage.value) showChangeDbStorageDialog.value = false; return; }
      if (showResetDbStorageDialog.value) { showResetDbStorageDialog.value = false; return; }
      appWindow.close(); // Close the window
      break;
  }
}

async function prepareThumbnailMigration(newDir?: string | null) {
  const request = ++thumbnailMigrationPreviewRequest;
  pendingThumbnailCacheDir.value = newDir;
  thumbnailCacheProgress.value = { phase: 'counting', completed: 0, total: 0 };
  thumbnailMigrationError.value = '';
  thumbnailMigrationCancelling.value = false;
  thumbnailMigrationCancelled.value = false;
  thumbnailMigrationPreview.value = 'counting';
  showThumbnailMigrationDialog.value = true;
  if (newDir === undefined) return;
  try {
    const total = await getThumbnailCacheMigrationCount();
    if (request !== thumbnailMigrationPreviewRequest || !showThumbnailMigrationDialog.value) return;
    thumbnailCacheProgress.value = { phase: 'counting', completed: 0, total };
    thumbnailMigrationPreview.value = 'ready';
  } catch (error: any) {
    if (request !== thumbnailMigrationPreviewRequest || !showThumbnailMigrationDialog.value) return;
    thumbnailMigrationPreview.value = error?.code === 'SOURCE_UNAVAILABLE' ? 'unavailable' : 'error';
    if (thumbnailMigrationPreview.value === 'error') thumbnailMigrationError.value = error?.message || String(error);
  }
}

async function cancelThumbnailMigration() {
  if (!isChangingThumbnailCache.value) {
    showThumbnailMigrationDialog.value = false;
    return;
  }
  if (thumbnailMigrationCancelling.value) return;
  thumbnailMigrationCancelling.value = true;
  const operationId = thumbnailMigrationOperationId;
  try {
    // A click can arrive before the start command is registered in the backend.
    // Retry only this operation; a late cancellation must never affect a retry.
    while (isChangingThumbnailCache.value && thumbnailMigrationOperationId === operationId) {
      if (await cancelThumbnailCacheMigration(operationId)) return;
      await new Promise(resolve => setTimeout(resolve, 100));
    }
  } catch (error: any) {
    if (thumbnailMigrationOperationId === operationId) {
      thumbnailMigrationCancelling.value = false;
      thumbnailMigrationError.value = error?.message || String(error);
    }
  }
}

async function moveThumbnailCache(newDir: string | null) {
  if (isChangingThumbnailCache.value || isChangingDbStorage.value || thumbnailMigrationPreview.value === 'counting' || thumbnailMigrationPreview.value === 'error') return;
  isChangingThumbnailCache.value = true;
  thumbnailMigrationOperationId = crypto.randomUUID();
  thumbnailMigrationCancelling.value = false;
  thumbnailMigrationCancelled.value = false;
  thumbnailMigrationError.value = '';
  thumbnailCacheProgress.value = { phase: 'counting', completed: 0, total: thumbnailCacheProgress.value.total };
  try {
    const onProgress = (progress: any) => {
      // Keep the preview total visible while the backend verifies the current files.
      thumbnailCacheProgress.value = progress.phase === 'counting'
        ? { ...progress, total: thumbnailCacheProgress.value.total }
        : progress;
      if (progress.phase !== 'counting') thumbnailMigrationPreview.value = 'ready';
    };
    const move = (allowMissingSource = false) =>
      changeThumbnailCacheLocation(newDir, onProgress, allowMissingSource, thumbnailMigrationOperationId);
    let result: any;
    try {
      result = await move();
    } catch (error: any) {
      if (error?.code !== 'SOURCE_UNAVAILABLE') throw error;
      if (thumbnailMigrationCancelling.value) { showThumbnailMigrationDialog.value = false; return; }
      thumbnailCacheAvailable.value = false;
      const confirmed = await ask(t('settings.advanced.thumbnail_cache.rebuild_message'), {
        title: t('settings.advanced.thumbnail_cache.current_location'),
        kind: 'warning',
        okLabel: t('settings.advanced.thumbnail_cache.rebuild_confirm'),
        cancelLabel: t('msgbox.cancel'),
      });
      if (!confirmed || thumbnailMigrationCancelling.value) return;
      result = await move(true);
    }
    thumbnailCacheDir.value = result.path;
    thumbnailCacheAvailable.value = true;
    hasCustomThumbnailCache.value = result.custom;
    showThumbnailMigrationDialog.value = false;
    if (result.cleanupWarnings?.length) {
      toast.warning(`${t('settings.advanced.thumbnail_cache.cleanup_warning')}\n${result.cleanupWarnings.join('\n')}`, { duration: 10000 });
    } else {
      toast.success(t('settings.advanced.thumbnail_cache.success'));
    }
  } catch (error: any) {
    if (error?.code === 'CANCELLED') {
      thumbnailMigrationCancelled.value = true;
      thumbnailCacheProgress.value = { ...thumbnailCacheProgress.value, completed: 0 };
    } else {
      thumbnailMigrationError.value = error?.message || String(error);
    }
  } finally {
    isChangingThumbnailCache.value = false;
    thumbnailMigrationCancelling.value = false;
    thumbnailMigrationOperationId = '';
    void refreshThumbnailCacheSize(true);
  }
}

async function selectDbStorageDir() {
  if (Number(libConfig.index.status || 0) === 1) {
    toast.error(localeMsg.value.settings?.database?.busy_library_indexing || 'Cannot change the data location while library indexing is running.');
    return;
  }

  const faceIndexState = await isFaceIndexing();
  if (Array.isArray(faceIndexState) && faceIndexState[0] === true) {
    toast.error(localeMsg.value.settings?.database?.busy_face_indexing || 'Cannot change the data location while face indexing is running.');
    return;
  }

  pendingDbStorageDir.value = '';
  showChangeDbStorageDialog.value = true;
}

async function moveDbStorage() {
  const target = pendingDbStorageDir.value;
  if (!target || isChangingDbStorage.value || isChangingThumbnailCache.value) return;
  try {
    isChangingDbStorage.value = true;
    const newPath = await changeDbStorageDir(target);
    dbStorageDir.value = String(newPath.path || target);
    hasCustomDbStorage.value = true;
    showChangeDbStorageDialog.value = false;
    if (newPath.cleanupWarnings?.length) {
      toast.warning(`${localeMsg.value.settings?.database?.cleanup_warning || 'Library data was moved, but some old files could not be removed:'}\n${newPath.cleanupWarnings.join('\n')}`, { duration: 10000 });
    } else {
      toast.success(localeMsg.value.settings?.database?.change_success || 'Library data has been moved successfully');
    }
  } catch (error: any) {
    toast.error(error?.message || String(error));
  } finally {
    isChangingDbStorage.value = false;
    void refreshDbStorageSize(true);
  }
}

async function restoreDefaultDbStorageDir() {
  if (Number(libConfig.index.status || 0) === 1) {
    toast.error(localeMsg.value.settings?.database?.busy_library_indexing || 'Cannot change the data location while library indexing is running.');
    return;
  }

  const faceIndexState = await isFaceIndexing();
  if (Array.isArray(faceIndexState) && faceIndexState[0] === true) {
    toast.error(localeMsg.value.settings?.database?.busy_face_indexing || 'Cannot change the data location while face indexing is running.');
    return;
  }

  showResetDbStorageDialog.value = true;
}

async function confirmResetDbStorageDir() {
  showResetDbStorageDialog.value = false;

  try {
    isChangingDbStorage.value = true;
    const newPath = await resetDbStorageDir();
    dbStorageDir.value = String(newPath.path || '');
    hasCustomDbStorage.value = false;
    if (newPath.cleanupWarnings?.length) {
      toast.warning(`${localeMsg.value.settings?.database?.cleanup_warning || 'Library data was moved, but some old files could not be removed:'}\n${newPath.cleanupWarnings.join('\n')}`, { duration: 10000 });
    } else {
      toast.success(localeMsg.value.settings?.database?.restore_default_success || 'Library data has been moved back to the default location');
    }
  } catch (error: any) {
    toast.error(error?.message || String(error));
  } finally {
    isChangingDbStorage.value = false;
    void refreshDbStorageSize(true);
  }
}

function normalizeScale(value: number) {
  return SCALE_VALUES.find((item) => item === Number(value)) ?? 1;
}

function applyWindowScale(scale: number) {
  const normalizedScale = normalizeScale(scale);
  document.documentElement.style.fontSize = `${normalizedScale * 16}px`;
}

async function updateSettingsWindowSize(scale: number) {
  const normalizedScale = normalizeScale(scale);
  const width = Math.round(SETTINGS_BASE_WIDTH * normalizedScale);
  const height = Math.round(SETTINGS_BASE_HEIGHT * normalizedScale);
  const size = new LogicalSize(width, height);

  await appWindow.setMinSize(size);
  await appWindow.setSize(size);
}

</script>
