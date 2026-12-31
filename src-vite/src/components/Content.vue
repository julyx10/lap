<template>

  <div
    ref="contentRootRef"
    tabindex="-1"
    class="relative min-w-0 flex-1 flex flex-col select-none outline-none"
    :class="{ 'opacity-50 pointer-events-none': uiStore.isInputActive('ManageLibraries') }"
    @focus="activateContentPane"
    @mousedown.capture="activateContentPane"
    @mouseenter="isContentHovered = true"
    @mouseleave="isContentHovered = false"
    @wheel.capture="handleContentWheel"
    @keydown="handleLocalKeyDown"
    @dragover.prevent
  >

    <!-- Loading overlay -->
    <transition name="fade">
      <div v-if="isProcessing || isUpdatingRawGrouping" class="absolute inset-0 bg-base-100/50 flex items-center justify-center z-50 rounded-box">
        <span class="loading loading-dots text-primary"></span>
      </div>
    </transition>

    <!-- title bar -->
    <div
      v-if="!showWelcomeContent || (!config.leftPanel.show && !uiStore.isFullScreen)"
      :style="{ paddingLeft: isMac && !config.leftPanel.show && !uiStore.isFullScreen ? '72px' : undefined }"
      class="absolute top-0 left-0 right-0 px-2 h-12 flex flex-row flex-nowrap items-center justify-between bg-base-300 z-30 overflow-hidden"
      data-tauri-drag-region
    >
      <!-- title -->
      <div class="mr-1 flex flex-row items-center gap-1 min-w-0 flex-1 overflow-hidden" data-tauri-drag-region>
        <slot name="title-leading" />
        <TButton v-if="tempViewMode !== 'none'"
          :icon="IconPrev"
          :buttonSize="'medium'"
          :tooltip="$t('toolbar.tooltip.back')"
          :selected="true"
          @click="exitTempViewMode"
        />
        <component v-if="currentTitleIcon" 
          :is="currentTitleIcon" 
          class="t-icon-size-sm shrink-0"
          :class="{ 'cursor-pointer text-primary': tempViewMode !== 'none' }" 
          @click="handleTitleClick"
        />
        <Breadcrumb
          v-if="contentTitle"
          :items="titleBreadcrumbItems"
          :highlight="tempViewMode !== 'none'"
          size="large"
          class="min-w-0 overflow-hidden"
          @navigate="handleTitleBreadcrumbNavigate"
        />
      </div>

      <!-- toolbar -->
      <div class="flex items-center shrink-0">

        <ToolbarSearch ref="toolbarSearchRef" v-model="libConfig.search.searchText" :scope="contentTitle || $t('library.all_files')" :disabled="isScanStreamingMode" />
        <FilterPanel :type="activeFileTypeMask" :types="fileTypeOptions" :disabled="isBrowserFilterDisabled"
          :result-count="browserFilterMatched" :baseline="browserFilterBaseline"
          @type="setBrowserFileType" @open="browserFilterOpen = $event" />

        <ContextMenu :iconMenu="toolbarSortOrder === 0 ? IconSortingAsc : IconSortingDesc"
          :tooltip="sortGroupTooltip" :menuItems="sortGroupMenuItems" :disabled="isSortControlDisabled" />

        <!-- select and layout section -->
        <div class="flex flex-row items-center">
          <IconSeparator class="t-icon-size text-base-content/15" />
          
          <!-- grid size slider -->
          <div class="flex flex-row items-center gap-2 px-2 shrink-0 group">
            <TButton :tooltip="$t('settings.grid.size')">
              <SliderInput v-model="gridSizePosition"
                :min="0" :max="100" :step="1" label="" :slider_width="80"
                :disabled="isMapView"
              />
            </TButton>
          </div>

          <!-- grid layout view & style selector -->
          <ContextMenu :menuItems="gridStyleMenuItems" :disabled="tempViewMode === 'map'">
            <template #trigger="{ toggle }">
              <TButton
                :icon="[IconCard, IconTile, IconJustified, IconJustified][config.settings.grid.style]"
                :iconStyle="{
                  transform: `rotate(${config.settings.grid.style === 3 ? 90 : 0}deg)`,
                }"
                :tooltip="localeMsg.settings.grid.style_options[config.settings.grid.style]"
                :selected="isGridLayoutView"
                :hasDropdown="true"
                :disabled="tempViewMode === 'map'"
                @click="handleGridButtonClick(toggle, $event)"
              />
            </template>
          </ContextMenu>

          <!-- filmstrip view & placement selector -->
          <ContextMenu :menuItems="filmstripPositionMenuItems" :disabled="tempViewMode === 'map'">
            <template #trigger="{ toggle }">
              <TButton
                :icon="IconFilmstrip"
                :iconStyle="{
                  transform: `rotate(${config.settings.grid.previewPosition === 0 ? 180 : (config.settings.grid.previewPosition === 2 ? 90 : (config.settings.grid.previewPosition === 3 ? 270 : 0))}deg)`,
                  transition: 'transform 0.3s ease-in-out'
                }"
                :tooltip="localeMsg.settings.grid.filmstrip_view.title"
                :selected="isFilmstripView"
                :hasDropdown="true"
                :disabled="tempViewMode === 'map'"
                @click="handleFilmstripButtonClick(toggle, $event)"
              />
            </template>
          </ContextMenu>

          <TButton
            :icon="IconMapDefault"
            :tooltip="$t('sidebar.map')"
            :selected="isMapView"
            @click="toggleMapView"
          />

          <IconSeparator class="t-icon-size text-base-content/15" />
          <!-- toggle select mode -->
          <TButton
            :icon="IconMultiSelect"
            :tooltip="$t('info_panel.bulk_actions')"
            :selected="selectionPanelOpen"
            :disabled="isScanStreamingMode || isMapVisible"
            @click="toggleSelectMode"
          />

          <!-- toggle dedup panel -->
          <TButton
            :icon="IconSimilar"
            :tooltip="$t('info_panel.dedup.title')"
            :selected="isDedupPanelOpen"
            :disabled="isScanStreamingMode"
            @click="toggleDedupPanel"
          />

          <!-- toggle info panel -->
          <TButton
            :icon="IconInformation"
            :tooltip="$t('toolbar.tooltip.info')"
            :shortcut="shortcut('meta.info')"
            :selected="isInfoPanelOpen"
            @click="toggleInfoPanel"
          />
        </div>
      </div>
    </div>

    <!-- progress bar -->
    <div v-if="showTopProgressBar" class="absolute top-11 left-0 right-0 z-50">
      <ProgressBar :key="scanProgressSession" :percent="topProgressPercent" />
    </div>

    <!-- content view -->
    <div ref="contentViewDiv" class="relative flex-1 flex flex-row overflow-hidden">
      <div class="relative flex-1 flex flex-row overflow-hidden">
        <PhotoMapView
          v-if="mapViewMounted"
          v-show="isMapContentVisible"
          class="mt-12 flex-1 min-w-0"
          :class="config.settings.showStatusBar ? 'mb-8' : 'mb-1'"
          :active="isMapContentVisible"
          :query-params="mapQueryParams"
          :query-source="currentQuerySource"
          :collection-id="currentCollectionId ?? undefined"
          :gpx-folders="mapGpxFolders"
          :file-ids="currentSearchFileIds"
          :restore-view="mapTempViewState ?? undefined"
          :selected-file="activeSelectedFile"
          @open-cluster="openMapClusterTempView"
          @select-file="selectMapFile"
          @preview-file="openMapPreviewFile"
          @restored="mapTempViewState = null"
        />
        <div v-if="!isMapContentVisible" ref="gridViewDiv"
          :class="[
            'flex-1 flex',
            gridViewLayoutClass,
            showFilmstripLayout ? (config.settings.showStatusBar ? 'mt-12 mb-8' : 'mt-12 mb-1') : ''
          ]"
        >
          <Transition name="selection-bar" appear>
          <div v-if="selectMode && !selectionPanelOpen" class="absolute top-16 right-4 z-20 flex items-center gap-1 rounded-box border border-base-content/10 bg-base-200/80 backdrop-blur-md px-2 py-1 shadow-sm"
            :class="{ 'pointer-events-none': uiStore.inputStack.length > 0 }"
            @pointerdown.stop @click.stop
          >
            <button class="flex items-center gap-1 rounded-box px-1 text-primary cursor-pointer"
              :aria-label="$t('toolbar.filter.show_selection_panel')"
              :title="$t('toolbar.filter.show_selection_panel')" @click="openSelectionPanel"
            >
              {{ selectedCount > 0 ? $t('toolbar.filter.select_count', { count: selectedCount.toLocaleString() }) : $t('info_panel.select_hint') }}
              <IconChevronsRight class="size-4" />
            </button>
            <!-- <button class="btn btn-ghost btn-xs btn-square" :aria-label="$t('toolbar.filter.exit_selection_mode')"
              :title="`${$t('toolbar.filter.exit_selection_mode')} (Esc)`" @click="handleSelectMode(false)"
            ><IconClose class="size-4" /></button> -->
          </div>
          </Transition>
          <div class="relative" 
            :class="{ 'flex-1': !showFilmstripLayout }"
            :style="{ 
              height: (showFilmstripLayout && !isFilmstripVertical) ? (itemSize + 2 * filmstripPadding) + 'px' : '',
              width: (showFilmstripLayout && isFilmstripVertical) ? (itemWidth + 2 * filmstripPadding) + 'px' : ''
            }"
          >
            <!-- grid view -->
            <div ref="gridScrollContainerRef" class="absolute w-full h-full">
              <Welcome v-if="showWelcomeContent" />
              <GridView v-else ref="gridViewRef"
                :layout-suspended="previewWindowLayoutSuspended || (showQuickView && !!activeSelectedFile)"
                :selected-item-index="selectedItemIndex"
                :fileList="gridRows"
                @open-sequence="openSequenceTempView"
                :timeline-data="timelineData"
                :sort-type="currentQueryParams.sortType"
                :selectMode="selectMode"
                :content-ready="contentReady && (totalFileCount > 0 || pendingFolderSyncRequest === null)"
                :empty-message="emptyFilesMessage"
                :empty-hint="emptyFilesHint"
                :layout-version="layoutVersion"
                :group-by="effectiveGroupBy"
                :group-selected-counts="groupSelectedCounts"
                :group-selection-loading="groupSelectionLoading"
                :folder-group-roots="folderGroupRoots"
                :query-source="currentQuerySource"
                :in-collection="currentCollectionId !== null"
                :dedup-statuses="dedupStatuses"
                :dragged-file-ids="draggedFileIds"
                :grid-size="gridSize"
                :selection-scroll-suppressed="dragMoveSelectionScrollSuppressed || viewFocusSelectionScrollSuppressed"
                @item-clicked="handleItemClicked"
                @item-dblclicked="handleItemDblClicked"
                @item-preview="handleItemPreview"
                @item-select-toggled="handleItemSelectToggled"
                @item-action="handleItemAction"
                @selection-context-menu="handleSelectionContextMenu"
                @date-group-select="handleDateGroupSelect"
                @group-select-toggled="handleGroupSelectToggled"
                @visible-range-update="handleVisibleRangeUpdate"
                @scroll="handleGridScroll"
                @layout-update="handleLayoutUpdate"
                @grid-size-change="setGridSize"
                @item-drag-start="markContentInternalDrag"
                @item-drag="updateContentDragPosition"
                @item-drag-end="clearContentInternalDrag"
              />
              <!-- Navigation buttons -->
              <div v-if="showFilmstripLayout"
                class="absolute z-10 inset-1 flex items-center justify-between pointer-events-none"
                :class="{ 'flex-col': isFilmstripVertical }"
              >
                <button 
                  :class="[
                    'preview-press-button p-2 rounded-full pointer-events-auto bg-base-100/30',
                    selectedItemIndex > 0 ? 'text-base-content/70 hover:text-base-content hover:bg-base-100/70 cursor-pointer' : 'text-base-content/30'
                  ]"
                  :disabled="selectedItemIndex <= 0"
                  @click="requestNavigate('prev')"
                  @dblclick.stop
                >
                  <span class="preview-press-icon flex pointer-events-none"><component :is="isFilmstripVertical ? IconArrowUp : IconLeft" class="w-8 h-8" /></span>
                </button>
                <button 
                  :class="[
                    'preview-press-button p-2 rounded-full pointer-events-auto bg-base-100/30',
                    selectedItemIndex < fileList.length - 1 ? 'text-base-content/70 hover:text-base-content hover:bg-base-100/70 cursor-pointer' : 'text-base-content/30'
                  ]"
                  :disabled="selectedItemIndex >= fileList.length - 1"
                  @click="requestNavigate('next')" 
                  @dblclick.stop
                >
                  <span class="preview-press-icon flex pointer-events-none"><component :is="isFilmstripVertical ? IconArrowDown : IconRight" class="w-8 h-8" /></span>
                </button> 
              </div>
            </div>
          </div>

          <div v-if="showFilmstripLayout"
            :class="isFilmstripVertical ? 'w-1 shrink-0' : 'h-1 shrink-0'"
          ></div>

          <!-- film strip preview -->
          <div v-if="showFilmstripLayout" ref="previewDiv"
            class="isolate flex-1 bg-base-200 overflow-hidden"
          >
            <div v-if="selectedItemIndex >= 0 && selectedItemIndex < fileList.length"
              class="w-full h-full flex items-center justify-center"
            >
              <MediaViewer
                :in-collection="currentCollectionId !== null"
                ref="filmStripMediaRef"
                :suppress-auto-navigator="infoNavigatorVisible"
                @viewport-change="previewViewports.filmstrip = $event"
                @close="closeFilmstripFullScreen"
                :mode="1"
                :isFullScreen="false"
                :file="activeSelectedFile"
                :nextFilePath="getNextImagePath(selectedItemIndex)"
                :hasPrevious="selectedItemIndex > 0"
                :hasNext="selectedItemIndex < activeFileList.length - 1"
                :fileIndex="selectedItemIndex"
                :fileCount="activeFileList.length"
                :isSlideShow="isSlideShow"
                :canSlideShow="true"
                :imageScale="imageScale"
                :imageMinScale="imageMinScale"
                :imageMaxScale="imageMaxScale"
                v-model:isZoomFit="filmStripZoomFit"
                @prev="performNavigate('prev')"
                @next="performNavigate('next')"
                @toggle-slide-show="toggleSlideShow"
                @scale="onScale"
                @item-action="handleItemAction"
                @view-background-change="setPreviewViewBackground"
                @slideshow-next="handleSlideshowNext"
              />
            </div>
          </div> <!-- film strip preview -->
        </div> <!-- grid view -->

        <!-- custom scrollbar -->
        <div v-if="!isMapVisible && !showWelcomeContent && !showFilmstripLayout && fileList.length > 0"
          ref="galleryScrollbarRef"
          class="mt-12 shrink-0"
          :class="[ config.settings.showStatusBar ? 'mb-8' : 'mb-1' ]"
        >
          <ScrollBar
            :total="scrollbarTotal"
            :pageSize="scrollbarPageSize"
            :modelValue="scrollPosition"
            :markers="scrollbarMarkers"
            :selectedIndex="scrollbarSelectedIndex"
            :scroll-activity="timelineScrollActivity"
            @update:modelValue="handleScrollUpdate"
            @select-item="handleTimelineSelectItem"
          ></ScrollBar>
        </div>

        <!-- Quick View Overlay -->
        <div v-if="showQuickView && activeSelectedFile"
          class="absolute inset-0 z-60 flex items-center justify-center bg-base-200/95 backdrop-blur-lg overflow-hidden"
          :class="[ config.settings.showStatusBar ? 'mt-12 mb-8': 'mt-12' ]"
        >
          <div
            class="relative w-full h-full flex items-center justify-center"
            @mousemove="handleQuickViewMouseMove"
            @mouseleave="handleQuickViewMouseLeave"
          >
            <MediaViewer
              ref="quickViewMediaRef"
              :in-collection="currentCollectionId !== null"
              :suppress-auto-navigator="infoNavigatorVisible"
              @viewport-change="previewViewports.quick = $event"
              :mode="0"
              :isFullScreen="false"
              :file="activeSelectedFile"
              :nextFilePath="getNextImagePath(selectedItemIndex)"
              :hasPrevious="selectedItemIndex > 0"
              :hasNext="selectedItemIndex < activeFileList.length - 1"
              :fileIndex="selectedItemIndex"
              :fileCount="activeFileList.length"
              :isSlideShow="isSlideShow"
              :canSlideShow="true"
              :imageScale="imageScale"
              :imageMinScale="imageMinScale"
              :imageMaxScale="imageMaxScale"
              :showOverlayNav="false"
              v-model:isZoomFit="quickViewZoomFit"
              @prev="performNavigate('prev')"
              @next="performNavigate('next')"
              @toggle-slide-show="toggleSlideShow"
              @scale="onScale"
              @item-action="handleItemAction"
              @view-background-change="setPreviewViewBackground"
              @close="closeQuickPreview()"
              @slideshow-next="handleSlideshowNext"
            />
            <div class="absolute inset-1 z-90 flex items-center justify-between pointer-events-none">
              <button
                :class="[
                  'preview-press-button p-2 rounded-full bg-base-100/30 transition-opacity duration-200',
                  quickViewHoverLeft
                    ? (selectedItemIndex > 0
                      ? 'opacity-100 pointer-events-auto text-base-content/70 hover:text-base-content hover:bg-base-100/70 cursor-pointer'
                      : 'opacity-30 pointer-events-none cursor-default text-base-content/30')
                    : 'opacity-0 pointer-events-none'
                ]"
                :disabled="selectedItemIndex <= 0"
                @pointerdown.stop
                @click.stop="requestNavigate('prev')"
                @dblclick.stop
              >
                <span class="preview-press-icon flex pointer-events-none"><IconLeft class="w-8 h-8" /></span>
              </button>
              <button
                :class="[
                  'preview-press-button p-2 rounded-full bg-base-100/30 transition-opacity duration-200',
                  quickViewHoverRight
                    ? (selectedItemIndex < fileList.length - 1
                      ? 'opacity-100 pointer-events-auto text-base-content/70 hover:text-base-content hover:bg-base-100/70 cursor-pointer'
                      : 'opacity-30 pointer-events-none cursor-default text-base-content/30')
                    : 'opacity-0 pointer-events-none'
                ]"
                :disabled="selectedItemIndex >= fileList.length - 1"
                @pointerdown.stop
                @click.stop="requestNavigate('next')"
                @dblclick.stop
              >
                <span class="preview-press-icon flex pointer-events-none"><IconRight class="w-8 h-8" /></span>
              </button>
            </div>
          </div>
        </div>
      </div>

      <!-- info panel splitter -->
      <div v-if="rightPanelLayoutVisible"
        class="w-1 shrink-0 mt-12 cursor-col-resize splitter-indicator splitter-vertical"
        :class="{
          'mb-8': config.settings.showStatusBar,
          'mb-1': !config.settings.showStatusBar,
          'splitter-dragging': isDraggingInfoPanel,
        }" 
        @mousedown="startDraggingInfoPanelSplitter"
      ></div>

      <!-- info panel -->
      <div
        v-if="rightPanelMounted"
        class="relative shrink-0 max-w-[calc(100%_-_0.25rem)]"
        :style="{ width: rightPanelLayoutVisible ? activeRightPanelWidth + 'px' : '0px' }"
      >
        <div
          :class="[
            'absolute right-0 w-full z-40 pr-1 transition-transform duration-200 ease-in-out',
            rightPanelVisualVisible ? 'translate-x-0' : 'translate-x-full pointer-events-none',
          ]"
          :style="{ top: '3rem', bottom: config.settings.showStatusBar ? '2rem' : '0.25rem' }"
        >
          <DedupPane
            v-if="renderedRightPanelContent === 'dedup'"
            ref="dedupPaneRef"
            :selected-file-id="activeSelectedFile?.id"
            :dedup-scan-key="dedupScanKey"
            :similar-scan-key="similarScanKey"
            :panel-open="rightPanelContent === 'dedup'"
            :view-loading="isLoading"
            :view-has-files="totalFileCount > 0"
            :source-version="dedupSourceVersion"
            :similarity-threshold="similarPhotoGroupingThreshold"
            :dedup-query-params="dedupQueryParams"
            :dedup-collection-id="dedupCollectionId"
            :dedup-file-ids="dedupFileIds"
            @close="config.rightPanel.show = false"
            @select-file="handleDedupSelectFile"
            @preview-file="handleDedupPreviewFile"
            @trash-selected-duplicates="handleDedupTrashSelectedDuplicates"
            @trash-all-duplicates="handleDedupTrashAllDuplicates"
            @trash-selected-similar="handleDedupTrashSelectedSimilar"
            @compare-selected-photos="handleDedupCompareSelectedPhotos"
            @culling-status-updated="handleDedupCullingStatusUpdated"
            @dedup-status-updated="dedupStatuses = $event"
          />
          <SelectionPanel
            v-else-if="renderedRightPanelContent === 'selection'"
            :file-count="fileList.length"
            :selected-files="selectionPreviewFiles"
            :active-file-id="selectionPreviewActiveFileId"
            @preview-capacity="selectionPreviewCapacity = $event"
            :selected-count="selectedCount"
            :originals-unavailable="selectionHasUnavailable"
            :clipboard-unavailable="selectionStorageUnavailable"
            :selected-size="selectedSize"
            :query-source="currentCollectionId ? 'collection' : currentQuerySource"
            :more-actions="selectionMenuItems"
            @close="handleSelectMode(false); config.rightPanel.show = false"
            @select-all="selectAllInCurrentList"
            @select-none="selectNoneInCurrentList"
            @select-invert="invertSelectionInCurrentList"
            @move-within-library="!currentOriginalsUnavailable() && (showMoveTo = true)"
            @move-to-folder="onMoveToFolder"
            @copy-to-folder="onCopyToFolder"
            @copy-to-clipboard="clickCopyImages()"
            @remove-from-collection="removeSelectedFromCollection"
            @trash="openFileDeletion()"
            @rename="clickRename"
            @favorite-all="selectModeSetFavorites(true)"
            @unfavorite-all="selectModeSetFavorites(false)"
            @set-rating-all="selectModeSetRatings"
            @set-culling-all="selectModeSetCullingFlags"
            @tag-all="clickTag"
            @add-to-collection="clickAddToCollection"
            @edit-taken-date="openCaptureMetadataEditor('date')"
            @edit-location="openCaptureMetadataEditor('gps')"
            @unselect-file="unselectFileFromSelection"
            @focus-file="focusSelectionPreview"
            @more-action="action => action()"
            @more-action-menu="handleMoreActionMenu"
          />
          <FileInfo
            v-else-if="renderedRightPanelContent === 'info'"
            ref="fileInfoRef"
            :fileInfo="activeSelectedFile"
            :empty="hasConfirmedEmptyContent"
            :refresh-file="refreshFileInfoFromPanel"
            :change-thumbnail="changeVideoThumbnailFromPanel"
            :navigator-viewport="infoNavigatorViewport"
            :can-reveal-selection="!isMapContentVisible && !showQuickView"
            @navigator-visible="infoNavigatorVisible = $event"
            @navigator-navigate="navigateInfoPreview"
            @navigator-zoom="getActivePreviewMediaRef()?.zoomNavigator?.($event)"
            @navigator-toggle-fit="getActivePreviewMediaRef()?.toggleZoomFit?.()"
            @reveal-selection="revealInfoSelection"
            @close="checkUnsavedChanges(() => config.rightPanel.show = false)" 
            @success="onFileSaved(true, $event)"
            @failed="onFileSaved(false)"
            @toggleFavorite="toggleFavorite"
            @setRating="setSelectedFileRating"
            @setCulling="setSelectedFileCullingFlag"
            @rotate="rotateSelected(90, true)"
            @tag-states-changed="handleInlineTagsChanged"
            @edit-tags="clickTag(true)"
            @quick-edit-collection="clickAddToCollection(true)"
            @edit-location="(focusField) => openCaptureMetadataEditor('gps', true, focusField)"
            @metadata-saved="onMetadataSaved"
            @navigate-folder="handleInfoNavigateFolder"
            @navigate-metadata="handleNavigateMetadata"
            @navigate-person="handleNavigatePerson"
          />
        </div>
      </div>

    </div>

    <StatusBar
      v-if="config.settings.showStatusBar"
      :file-list="activeFileList"
      :selected-item-index="selectedItemIndex"
      :selection-count="selectMode ? selectedCount : 0"
      :selection-size="selectedSize"
      :total-file-count="displayTotalFileCount"
      :total-file-size="totalFileSize"
      :empty-message="statusBarEmptyMessage"
    />
  </div>

  <!-- rename -->
  <BatchRenameDialog
    v-if="batchRenameSelection"
    :files="batchRenameSelection.files"
    :library-id="batchRenameSelection.libraryId"
    @cancel="batchRenameSelection = null"
    @done="onBatchRenameDone"
  />
  <RenameFileDialog
    v-if="showRenameMsgbox"
    :name="renamingFileName.name"
    :extension="renamingFileName.ext"
    :error-message="errorMessage"
    @ok="onRenameFile"
    @cancel="showRenameMsgbox = false"
    @reset="errorMessage = ''"
  />

  <RefreshFileInfoDialog
    v-if="fileRefreshSelection"
    :file-ids="fileRefreshSelection.ids"
    :file-name="fileRefreshSelection.fileName"
    :file-names="fileRefreshSelection.fileNames"
    :library-id="fileRefreshSelection.libraryId"
    :finish-refresh="finishSelectedFileRefresh"
    @close="fileRefreshSelection = null"
  />

  <!-- move to -->
  <MoveTo
    v-if="showMoveTo"
    :is-loading="isFileActionBusy"
    :title="moveToDialogHeader.title"
    :subtitle="moveToDialogHeader.subtitle"
    :message="$t('msgbox.move_to.content')"
    :OkText="$t('msgbox.move_to.ok')" 
    :cancelText="$t('msgbox.cancel')"
    @ok="onMoveTo"
    @cancel="showMoveTo = false"
  />

  <FileConflictDialog
    v-if="fileConflictDialog.show"
    :name="fileConflictDialog.name"
    :destination="fileConflictDialog.destination"
    :showApplyAll="fileConflictDialog.showApplyAll"
    :allowReplace="fileConflictDialog.allowReplace"
    @resolve="resolveFileConflict"
  />

  <FileDeleteDialog
    v-if="showTrashMsgbox"
    :plan="fileDeletePlan"
    :permanently="deletePermanently"
    :confirmation-count="deleteConfirmationCount"
    :subtitle="fileDeleteSubtitle"
    :trash-message="trashMsgboxMessage"
    :preview-files="deletePreviewFiles"
    :preview-item-count="deletePreviewItemCount"
    :preview-limit="fileDeletePreviewLimit"
    :thumbnails="fileDeleteThumbnails"
    :raw-pair-delete-count="rawPairDeleteCount"
    :single-delete-count="singleDeleteCount"
    :raw-pair-delete-choices="rawPairDeleteChoices"
    :raw-pair-scope="rawPairDeleteScope"
    :is-deleting="isTrashDeleting"
    @update:rawPairScope="rawPairDeleteScope = $event"
    @ok="handleTrashMsgboxOk"
    @cancel="closeTrashMsgbox"
  />

  <!-- opening many files in an external app -->
  <MessageBox
    v-if="showExternalOpenWarningMsgbox"
    :title="$t('msgbox.open_external_many.title', { count: pendingExternalOpen?.paths.length ?? 0 })"
    :message="$t('msgbox.open_external_many.message', { count: pendingExternalOpen?.paths.length ?? 0 })"
    :OkText="$t('msgbox.open_external_many.ok')"
    :cancelText="$t('msgbox.cancel')"
    :warningOk="true"
    @ok="confirmExternalOpen"
    @cancel="cancelExternalOpen"
  />

  <!-- read metadata from XMP confirmation -->
  <MessageBox
    v-if="pendingReadXmpIds"
    :title="$t('menu.file.xmp_read_confirm_title')"
    :message="$t('menu.file.xmp_read_confirm', { count: pendingReadXmpIds.length.toLocaleString() })"
    :OkText="$t('menu.file.read_xmp')"
    :cancelText="$t('msgbox.cancel')"
    :warningOk="true"
    @ok="confirmReadXmp"
    @cancel="pendingReadXmpIds = null"
  />

  <ExternalAppsDialog
    v-if="showExternalAppsDialog"
    @cancel="showExternalAppsDialog = false"
  />

  <!-- tag -->
  <TaggingDialog 
    v-if="showTaggingDialog"
    :fileIds="fileIdsToTag"
    :photo="[1, 3].includes(Number(fileList.find(file => file?.id === fileIdsToTag[0])?.file_type))"
    :file-name="fileList.find(file => file?.id === fileIdsToTag[0])?.name || ''"
    position-key="edit-tag"
    @ok="updateFileHasTags"
    @states-changed="syncTagStates"
    @deleted="handleTagsDeleted"
    @cancel="showTaggingDialog = false"
  />

  <!-- add to collection -->
  <AddToCollectionDialog
    v-if="showAddToCollectionDialog"
    :fileIds="fileIdsToAddToCollection"
    :file-name="fileList.find(file => file?.id === fileIdsToAddToCollection[0])?.name || ''"
    position-key="edit-collection"
    @applied="handleCollectionsAdded"
    @deleted="handleCollectionDeleted"
    @cancel="showAddToCollectionDialog = false"
  />

  <!-- comment -->
  <EditMetadataDialog v-if="showCommentMsgbox && metadataFiles.length" :files="metadataFiles" :focus-field="metadataFocus"
    @saved="onMetadataSaved" @cancel="showCommentMsgbox = false" />
  <EditCaptureMetadataDialog
    v-if="captureEditDialog"
    :files="captureEditDialog.files"
    :mode="captureEditDialog.mode"
    :focus-field="captureEditDialog.focusField"
    @saved="onCaptureMetadataSaved"
    @cancel="captureEditDialog = null"
  />

  <!-- Unsaved Changes Confirmation -->
  <MessageBox
    v-if="showUnsavedChangesMsgbox"
    :title="$t('msgbox.unsaved_changes.title') || 'Unsaved Changes'"
    :message="$t('msgbox.unsaved_changes.message') || 'You have unsaved changes. Do you want to save them?'"
    :OkText="$t('msgbox.image_editor.save') || 'Save'"
    :cancelText="$t('msgbox.cancel')"
    :thirdText="$t('msgbox.discard') || 'Discard'"
    :warningThird="true"
    @ok="confirmSave"
    @cancel="cancelDiscard"
    @third="confirmDiscard"
  />

  <!-- Drag-drop warning -->
  <MessageBox
    v-if="showDropWarning"
    :title="$t('msgbox.drop_import.title')"
    :message="$t('msgbox.drop_import.message')"
    :cancelText="''"
    @ok="showDropWarning = false"
    @cancel="showDropWarning = false"
  />

  <ModalDialog v-if="fileTransferProgress.visible" :hidden="fileConflictDialog.show" class="w-120" :scrollable="false" :hide-close="true"
    :title="$t(fileTransferProgress.copy ? 'file_transfer.copying' : 'file_transfer.moving')">
    <div class="text-sm break-all mb-3">{{ fileTransferProgress.target }}</div>
    <div role="status" aria-live="polite" class="text-sm">
      {{ $t('file_transfer.progress', { processed: fileTransferProgress.processed, total: fileTransferProgress.total }) }}
      <progress class="progress w-full mt-2" :value="fileTransferProgress.processed" :max="fileTransferProgress.total"></progress>
    </div>
  </ModalDialog>

  <ModalDialog class="w-120" v-if="fileImportVisible" :title="$t('import_files.title')"
    @cancel="fileImportVisible = false">
    <div class="text-sm break-all mb-3">{{ fileImportTarget }}</div>
    <div v-if="isImportingFiles" role="status" aria-live="polite" class="text-sm">
      {{ $t('import_files.progress', { processed: fileImportProcessed, total: fileImportTotal }) }}
      <progress class="progress w-full mt-2" :value="fileImportProcessed" :max="fileImportTotal"></progress>
    </div>
    <div v-else class="text-sm mb-2">{{ $t('import_files.summary', { imported: fileImportSuccess, failed: fileImportErrors.length }) }}</div>
    <div v-if="fileImportErrors.length" class="max-h-64 overflow-y-auto text-xs text-error whitespace-pre-wrap break-all select-text">
      <div v-for="(error, index) in fileImportErrors" :key="index" class="mb-2">{{ error }}</div>
    </div>
  </ModalDialog>

  <!-- Drop overlay -->
  <div v-if="isDragOver && acceptDrops" class="drop-overlay">
    <div class="drop-overlay-content">
      <IconDownload class="w-16 h-16"/>
      <span>{{ $t('msgbox.drop_import.overlay') }}</span>
    </div>
  </div>

  <PrintImage ref="printImageView" />

  <!-- Pops a More-actions submenu parent's children (e.g. "Open in external
       app...") at the clicked toolbar button, reusing ContextMenu's submenu
       rendering and the same multi-select menu actions. The trigger is empty;
       it's opened at button coordinates by handleMoreActionMenu, and its popup
       teleports to <body>. -->
  <div class="hidden">
    <ContextMenu
      ref="moreActionMenuRef"
      :iconMenu="null"
      :menuItems="moreActionMenuItems"
    >
      <template #trigger><span></span></template>
    </ContextMenu>
  </div>
</template>

<script lang="ts">
import { createViewFocusHistory, buildViewFocusKey } from '@/common/viewFocusHistory';

// Shared across component remounts and persisted in localStorage across restarts.
const viewFocusHistory = createViewFocusHistory();
</script>

<script setup lang="ts">
import ToolbarSearch from '@/components/ToolbarSearch.vue';
import FilterPanel from '@/components/FilterPanel.vue';
import { thumbnailSpacing, cardItemMetrics } from '@/common/thumbnailSpacing';
import { browserFilters, passesBrowserFilters } from '@/common/browserFilters';
import { getVisibleEditableMetadataFields } from '@/common/fileInfoFields';
import EditMetadataDialog from "@/components/EditMetadataDialog.vue";
import EditCaptureMetadataDialog from "@/components/EditCaptureMetadataDialog.vue";
import { externalDragKind, updateExternalDrag, resetExternalDrag, finishExternalDrag } from '@/common/externalDrag';
import { getExternalDropUris, getExternalHttpDropUrls, getExternalFileDropPaths, fileUrlToPath, hasExternalDropIntent } from '@/common/externalDrop';

import PrintImage from '@/components/PrintImage.vue';
import { defineAsyncComponent, ref, shallowRef, watch, computed, createVNode, onMounted, onBeforeUnmount, nextTick, render, markRaw } from 'vue';
import { emit as tauriEmit, listen } from '@tauri-apps/api/event';
import { ask, open as openDialog } from '@tauri-apps/plugin-dialog';
import { WebviewWindow, getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';
import { PREVIEW_WINDOW_FOCUS_RESTORED, previewWindowLayoutSuspended } from '@/common/previewWindow';
import { useI18n } from 'vue-i18n';
import { useToast } from '@/common/toast';
import { refreshQuickCollectionFileIds, toggleFilesInQuickCollection } from '@/common/quickCollection';
import { collapseSequences, formatSequenceDuration, type SequenceGroupMeta } from '@/common/sequences';
import { useUIStore } from '@/stores/uiStore';
import { useActivityStore } from '@/stores/activityStore';
import { createDelayedWaveReporter } from '@/common/activityCenter';
import { getAlbum, getAllAlbums, recountAlbum, getQueryCountAndSum as apiGetQueryCountAndSum, getQueryTimeLine as apiGetQueryTimeLine, getQueryFiles as apiGetQueryFiles, getFilesByIds, getGroupedQueryRows as apiGetGroupedQueryRows, getGroupedFilePosition as apiGetGroupedFilePosition, getGroupFileIds as apiGetGroupFileIds, getQueryFileIds as apiGetQueryFileIds, syncAlbumFolderMtimes, reconcileRawJpegPairs,
         getSmartQueryCountAndSum as apiGetSmartQueryCountAndSum, getSmartQueryTimeLine as apiGetSmartQueryTimeLine, getSmartQueryFiles as apiGetSmartQueryFiles, getSmartGroupedQueryRows as apiGetSmartGroupedQueryRows, getSmartGroupFileIds as apiGetSmartGroupFileIds, getSmartQueryFileIds as apiGetSmartQueryFileIds, getSmartQueryFilePosition as apiGetSmartQueryFilePosition,
         moveFile, moveFileOutsideLibrary, copyFile, withFileTransferBatch, batchDeleteFiles, getFileThumb, getFileThumbById, getFileThumbs, getFileInfo,
         setFileRotate, setFileFavorite, setFileRating, setFileCullingFlag, batchUpdateFileMetadata, getTagsForFile, searchSimilarImages, generateEmbedding,
         getAllTags, getTagName, indexAlbum, listenIndexProgress, listenIndexFinished, setAlbumCover, setDesktopWallpaper,
         updateFileInfo, refreshFileInfo, changeVideoThumbnail, getSupportedFormatExtensions, importFiles, importUrl, importFileBytes, getDragPayload, importClipboard, addFileToDb, checkFileExists, checkFileAccessibility, isCloudOnlyFile, selectFolder, getFacesForFile, listenFaceIndexProgress, listenFaceIndexFinished, listenClusterProgress, listenEmbeddingProgress, listenThumbnailGenerationProgress, listenThumbCatchupProgress, startBackgroundThumbCatchup, setBackgroundThumbCatchupPaused, getBackgroundThumbCatchupStatus, listenDedupScanProgress, listenSimilarScanProgress, listenImportOrganizeProgress, listenImportOrganizeFinished, listenImageSearchModelDownloadProgress,
         openFilesWithApp, getAppConfig, setLastSelectedItemIndex,
         dedupDelete, getQueryFilePosition as apiGetQueryFilePosition, getFolderSearchExcluded,
         listCollections, createCollection, addFilesToCollection, removeFilesFromCollection, getFileCollections, getCollectionCountAndSum as apiGetCollectionCountAndSum, getCollectionFiles as apiGetCollectionFiles, getCollectionGroupedQueryRows as apiGetCollectionGroupedQueryRows, getCollectionGroupFileIds as apiGetCollectionGroupFileIds, getCollectionQueryFileIds as apiGetCollectionQueryFileIds, isDirectoryAccessible, checkAlbumAccessibility, addTagToFile, saveXmpMetadata, readXmpMetadata } from '@/common/api';
import { matchesTagFilter, sameTagFilter, tagFilterTitle } from '@/common/tagFilter';
import { subtreeIds, tagBreadcrumbChain, tagBreadcrumbSegments, formatTagBreadcrumb } from '@/common/tagTree';
import { config, libConfig } from '@/common/config';
import { createThumbnailScheduler } from '@/common/thumbnailScheduler';
import {
  gridSizeFromPosition,
  gridSizePositionFromGridSize,
  normalizeGridSizePosition,
  thumbnailProfile,
} from '@/common/thumbnailProfiles';
import { getShortcutLabel, matchesShortcut, ShortcutActionId, ShortcutPlatform, VIEW_BACKGROUND_SHORTCUTS } from '@/common/shortcuts';
import { getSmartTagById } from '@/common/smartTags';
import { handleVideoPlaybackShortcut, handleVideoEscapeShortcut, handleVideoSeekShortcut } from '@/common/video';
import { clearFolderFileCounts, setFolderFileCount, getCountedFolderPaths } from '@/composables/useAlbumSelection';
import { createEmptyLibraryCounts } from '@/stores/libraryStore';
import { CULLING, DATE_SORT, GROUP, LIB_ITEM, RATE, SIDEBAR, RIGHT_PANEL_MIN_WIDTH, PANEL_ANIMATION_MS, MONTAGE_MAX_PHOTOS, LARGE_BATCH_CONFIRM_THRESHOLD, EXTERNAL_OPEN_WARNING_THRESHOLD, SORT_MENU_MORE, SORT_MENU_PRIMARY, SORT_TYPE } from '@/common/constants';
import { isWin, isMac, isLinux, separator,
         formatFileSize, formatDate, getCalendarDateRange, formatFolderBreadcrumb, buildLocationBreadcrumbs, formatLocationBreadcrumb, getThumbnailDataUrl, getAssetSrc, getPreviewUrl,
         getCachedThumbnailDataUrl,
         clearCachedThumbnailDataUrl,
         extractFileName, getFolderPath, getFolderName, getSelectOptions,
         getCountryName, getMediaItemSize, formatSelectionDialogHeader, getSlideShowInterval, getFullPath, normalizePathForCompare, isWithinRootPath, shouldUseBackendPreview, isPreviewOnlyDocument, getActiveEditVersion, getThumbUrl, getDisplayGeometry } from '@/common/utils';
import { getLocalizedAdmin1, getLocalizedCity } from '@/common/geoI18n';

import ProgressBar from '@/components/ProgressBar.vue';
import GridView  from '@/components/GridView.vue';
import BatchRenameDialog from '@/components/BatchRenameDialog.vue';
import RenameFileDialog from '@/components/RenameFileDialog.vue';
// Browser predicates belong to this view, not shared API callers (sidebar totals,
// album covers and other windows). Explicit predicates can opt out below.
function browserQuery(params: any) {
  // Smart Albums own their rule set; the toolbar filter panel is disabled there,
  // so do not inject browser predicates into their queries.
  const suppressFilters = config.main.sidebarIndex === SIDEBAR.SMART_ALBUM
    || isScanStreamingMode.value;
  const activeFilters = suppressFilters ? {} : { ...browserFilters };
  return { ...params, browserFilters: params?.browserFilters ?? activeFilters };
}
const getSmartQueryCountAndSum = (params: any, ...args: any[]) => (apiGetSmartQueryCountAndSum as any)(browserQuery(params), ...args);
const getSmartQueryTimeLine = (params: any, ...args: any[]) => (apiGetSmartQueryTimeLine as any)(browserQuery(params), ...args);
const getSmartQueryFiles = (params: any, ...args: any[]) => (apiGetSmartQueryFiles as any)(browserQuery(params), ...args);
const getSmartGroupedQueryRows = (params: any, ...args: any[]) => (apiGetSmartGroupedQueryRows as any)(browserQuery(params), ...args);
const getSmartGroupFileIds = (params: any, ...args: any[]) => (apiGetSmartGroupFileIds as any)(browserQuery(params), ...args);
const getSmartQueryFileIds = (params: any, ...args: any[]) => (apiGetSmartQueryFileIds as any)(browserQuery(params), ...args);
const getSmartQueryFilePosition = (params: any, ...args: any[]) => (apiGetSmartQueryFilePosition as any)(browserQuery(params), ...args);
const getQueryCountAndSum = (params: any, ...args: any[]) => (apiGetQueryCountAndSum as any)(browserQuery(params), ...args);
const getQueryTimeLine = (params: any, ...args: any[]) => (apiGetQueryTimeLine as any)(browserQuery(params), ...args);
const getQueryFiles = (params: any, ...args: any[]) => (apiGetQueryFiles as any)(browserQuery(params), ...args);
const getGroupedQueryRows = (params: any, ...args: any[]) => (apiGetGroupedQueryRows as any)(browserQuery(params), ...args);
const getGroupedFilePosition = (params: any, ...args: any[]) => (apiGetGroupedFilePosition as any)(browserQuery(params), ...args);
const getGroupFileIds = (params: any, ...args: any[]) => (apiGetGroupFileIds as any)(browserQuery(params), ...args);
const getQueryFileIds = (params: any, ...args: any[]) => (apiGetQueryFileIds as any)(browserQuery(params), ...args);
const getQueryFilePosition = (params: any, ...args: any[]) => (apiGetQueryFilePosition as any)(browserQuery(params), ...args);
const getCollectionCountAndSum = (id: number, params: any, ...args: any[]) => (apiGetCollectionCountAndSum as any)(id, browserQuery(params), ...args);
const getCollectionFiles = (id: number, params: any, ...args: any[]) => (apiGetCollectionFiles as any)(id, browserQuery(params), ...args);
const getCollectionGroupedQueryRows = (id: number, params: any, ...args: any[]) => (apiGetCollectionGroupedQueryRows as any)(id, browserQuery(params), ...args);
const getCollectionGroupFileIds = (id: number, params: any, ...args: any[]) => (apiGetCollectionGroupFileIds as any)(id, browserQuery(params), ...args);
const getCollectionQueryFileIds = (id: number, params: any, ...args: any[]) => (apiGetCollectionQueryFileIds as any)(id, browserQuery(params), ...args);

const PhotoMapView = defineAsyncComponent(() => import('@/components/PhotoMapView.vue'));
import ContextMenu from '@/components/ContextMenu.vue';
import { MAX_NATIVE_DRAG_FILES, createDragPreview, isWindowDragEdge, isNativeFileDragActive, isReturningNativeFileDrag, startNativeFileDrag } from '@/common/nativeDrag';
import { isOriginalStorageUnavailable, isOriginalUnavailable, setFileAccessibility, setFolderAccessibility, setAlbumAccessibility, resetFileAccessibility, requiresOriginalAction } from '@/common/availability';
import { useFileMenuItems } from '@/common/fileMenu';
import {
  getDeleteFailureMessage, buildFileDeleteTargets, copyFilesToClipboard, countDeleteTargets, countRawPairTargets, countSingleTargets,
  copyFilePathsForFiles, dispatchFileAction, getMediaKind, revealFile,
  rawPairCompanionFormat as getRawPairCompanionFormat, renameSingleFile,
  resolveExternalAppTarget, shouldConfirmDelete,
  type FileDeletePlan, type FileDeleteTarget,
} from '@/common/fileActions';
import Welcome from '@/components/Welcome.vue';
import MediaViewer from '@/components/MediaViewer.vue';
import MessageBox from '@/components/MessageBox.vue';
import ModalDialog from '@/components/ModalDialog.vue';
import RefreshFileInfoDialog from '@/components/RefreshFileInfoDialog.vue';
import { fileInfoRevision } from '@/common/fileInfoRefresh';
import MoveTo from '@/components/MoveTo.vue';
import TButton from '@/components/TButton.vue';
import TaggingDialog from '@/components/TaggingDialog.vue';
import AddToCollectionDialog from '@/components/AddToCollectionDialog.vue';
import ExternalAppsDialog from '@/components/ExternalAppsDialog.vue';
import FileInfo from '@/components/FileInfo.vue';
import Breadcrumb from '@/components/Breadcrumb.vue';
import DedupPane from '@/components/DedupPane.vue';
import { getAspectRatio } from '@/common/layout';
import { createMetadataSyncTracker } from '@/common/metadataSync';
import SelectionPanel from '@/components/SelectionPanel.vue';
import FileConflictDialog from '@/components/FileConflictDialog.vue';
import FileDeleteDialog from '@/components/FileDeleteDialog.vue';
import ScrollBar from '@/components/ScrollBar.vue';
import SliderInput from '@/components/SliderInput.vue';
import StatusBar from '@/components/StatusBar.vue';

import {
  IconFolders,
  IconFiles,
  IconFolder,
  IconFolderCog,
  IconTag,
  getSubjectIcon,
  IconLocation,
  IconCameraAperture,
  IconLeft,
  IconRight,
  IconSeparator,
  IconCard,
  IconTile,
  IconJustified,
  IconFilmstrip,
  IconMapDefault,
  IconMultiSelect,
  IconClose,
  IconInformation,
  IconSearch,
  IconPhotoSearch,
  IconPersonSearch,
  IconFolderSearch,
  IconCalendar,
  IconCalendarMonth,
  IconCalendarDay,
  IconArrowUp,
  IconArrowDown,
  IconDownload,
  IconPrev,
  IconAdd,
  IconFlag,
  IconFlagFilled,
  IconFlagOff,
  IconStar,
  IconStarFilled,
  IconSimilar,
  IconCamera,
  IconHeartFilled,
  IconDot,
  IconHistory,
  IconCollection,
  IconStack,
  IconFileSearch,
  IconPerson,
  IconSortingAsc,
  IconSortingDesc,
  IconFilter,
  IconChevronsRight,
} from '@/common/icons';

const thumbnailPlaceholder = new URL('@/assets/images/image-file.png', import.meta.url).href;

const props = defineProps({
  titlebar: String,
  libraryEmpty: Boolean
});

/// i18n
const { locale, messages, t } = useI18n();
const localeMsg = computed(() => messages.value[locale.value] as any);
const uiStore = useUIStore();

const contentTitle = ref("");
const activeTagBreadcrumbs = ref<Array<{ id: number; name: string }>>([]);

const titleSegments = computed(() => {
  if (!contentTitle.value) return [];
  const parts = contentTitle.value.split(' > ');
  return parts.length > 1 ? parts : [contentTitle.value];
});

const titleBreadcrumbItems = computed(() =>
  titleSegments.value.map((label, index) => ({
    label,
    path: String(index),
  }))
);

function handleTitleBreadcrumbNavigate(path: string) {
  const segmentIndex = Number(path);
  if (!Number.isInteger(segmentIndex)) return;

  if (segmentIndex === titleSegments.value.length - 1) {
    handleTitleClick();
    return;
  }

  handleBreadcrumbClick(segmentIndex);
}

function handleBreadcrumbClick(segmentIndex: number) {
  const reloadTempView = (title: string, params: Record<string, any>) => {
    contentTitle.value = title;
    const requestId = ++currentContentRequestId;
    clearContentRows();
    totalFileCount.value = 0;
    totalFileSize.value = 0;
    scrollPosition.value = 0;
    selectedItemIndex.value = 0;
    gridViewRef.value?.scrollToPosition(0);
    getFileList(params, requestId);
  };

  if (tempViewMode.value === 'album') {
    const segments = titleSegments.value;
    if (segmentIndex < 0 || segmentIndex >= segments.length - 1) return;

    const currentPath = currentQueryParams.value.searchFolder || '';
    if (!currentPath) return;

    const pathParts = currentPath.split(separator);
    const levelsToGoUp = segments.length - 1 - segmentIndex;
    const targetPath = pathParts.slice(0, Math.max(0, pathParts.length - levelsToGoUp)).join(separator);

    if (!targetPath || targetPath === currentPath) return;

    reloadTempView(segments.slice(0, segmentIndex + 1).join(' > '), { searchFolder: targetPath });
    return;
  }

  if (tempViewMode.value === 'location') {
    const segments = titleSegments.value;
    if (segmentIndex < 0 || segmentIndex >= segments.length - 1) return;

    const currentCc = currentQueryParams.value.locationCc ?? null;
    const currentAdmin1 = String(currentQueryParams.value.locationAdmin1 || '');
    const currentName = String(currentQueryParams.value.locationName || '');
    const levels = buildLocationBreadcrumbs(
      { geo_cc: currentCc, geo_admin1: currentAdmin1, geo_name: currentName },
      locale.value,
    );
    const level = levels[segmentIndex];
    if (!level) return;

    reloadTempView(segments.slice(0, segmentIndex + 1).join(' > '), {
      locationDepth: level.target.depth,
      locationCc: level.target.cc,
      locationAdmin1: level.target.admin1,
      locationName: level.target.name,
      searchFileType: 0,
    });
    return;
  }

  if (tempViewMode.value === 'tag') {
    const target = activeTagBreadcrumbs.value[segmentIndex];
    if (!target || segmentIndex < 0 || segmentIndex >= activeTagBreadcrumbs.value.length - 1) return;

    activeTagBreadcrumbs.value = activeTagBreadcrumbs.value.slice(0, segmentIndex + 1);
    reloadTempView(activeTagBreadcrumbs.value.map(tag => tag.name).join(' > '), {
      tagId: target.id,
      searchFileType: 0,
    });
    return;
  }

  const sidebarIndex = config.main.sidebarIndex;

  // Tag: segments navigate to ancestor tags
  if (sidebarIndex === SIDEBAR.TAG && !libConfig.tag.multi) {
    const target = activeTagBreadcrumbs.value[segmentIndex];
    if (target && target.id !== Number(libConfig.tag.id)) {
      libConfig.tag.id = target.id;
    }
    return;
  }

  // Location: segments navigate the country > region > place path
  if (sidebarIndex === SIDEBAR.LOCATION) {
    if (segmentIndex === 1) {
      libConfig.location.name = null;
    } else if (segmentIndex === 0) {
      // A null country code means a pre-hierarchy selection, where the first
      // segment is the region itself, so only the place can be dropped.
      if (libConfig.location.cc !== null) libConfig.location.admin1 = null;
      libConfig.location.name = null;
    }
    return;
  }

  // Camera: clicking parent segment navigates to make only
  if (sidebarIndex === SIDEBAR.CAMERA) {
    if (segmentIndex === 0) {
      if (!config.camera.isCamera) {
        (libConfig.camera as any).lensModel = null;
      } else {
        libConfig.camera.model = null;
      }
    }
    return;
  }

  // Album folders: navigate to parent folder
  if (sidebarIndex === SIDEBAR.ALBUM) {
    const segments = titleSegments.value;
    // The first segment is the album/folder root name.
    // Remaining segments are relative path components.
    // To navigate to segmentIndex, we rebuild the folder path.
    const currentPath = libConfig.album.folderPath || '';

    if (!currentPath) return;

    // Split the current path to reconstruct the target path
    const pathParts = currentPath.split(separator);
    // segments[0] = root folder name, segments[1..] = path parts after root
    // segmentIndex=0 means navigate to root, so we go up (segments.length - 1 - segmentIndex) levels
    const levelsToGoUp = segments.length - 1 - segmentIndex;
    const targetPath = pathParts.slice(0, pathParts.length - levelsToGoUp).join(separator);

    // Update title immediately for responsive UI, defer folderPath update to
    // the expand-album-folder event handler so folderId stays consistent.
    contentTitle.value = segments.slice(0, segmentIndex + 1).join(' > ');
    tauriEmit('expand-album-folder', { albumId: libConfig.album.id, folderPath: targetPath });
  }
}

// album's folder mode
const isCurrentFolderExcluded = ref(false);
const isCurrentFolderMissing = ref(false);

const showFolderFiles = computed(() =>
  Boolean(config.main.sidebarIndex === SIDEBAR.ALBUM && libConfig.album.id && libConfig.album.id > 0 && !libConfig.album.selected)
);

const scanProgressSession = ref(0);

// div elements
const contentRootRef = ref<HTMLElement | null>(null);
const contentViewDiv = ref<HTMLDivElement | null>(null);
const gridViewDiv = ref<HTMLDivElement | null>(null);
const isContentHovered = ref(false);

// file list
const fileList = ref<any[]>([]);
const contentReady = ref(false);  // true after current view's content has loaded (empty or not), reset on navigation
const groupedRows = ref<any[]>([]);
const totalFileCount = ref(0);    // total files' count
const totalRowCount = ref(0);     // total render rows' count (group headers + files)
const totalFileSize = ref(0);     // total files' size

const selectedItemIndex = ref(-1);
let pendingInitialSelectedIndex = -1;
let hasRestoredInitialSelection = false;

// mutil select mode
const selectMode = ref(false);
const selectionPanelOpen = ref(false);
watch(selectMode, (active) => { if (!active) selectionPanelOpen.value = false; }, { flush: 'sync' });
const selectedCount = ref(0);
const selectedSize = ref(0);  // selected files size
const selectionChunkSize = computed(() => Number(config.main?.selectionChunkSize) || 200);
const isRealFileItem = (item: any) => !!item && !item.isPlaceholder && typeof item.id === 'number';
const isPendingFileItem = (item: any) => !item || item.isPlaceholder;

function createVirtualFileSlots(count: number) {
  return new Array(Math.max(0, Number(count || 0))).fill(null);
}
const isGroupRow = (item: any) => item?.type === 'group';
const isItemRow = (item: any) => item?.type === 'item';
const selectedFileIds = markRaw(new Set<number>());
const selectionVersion = ref(0);
const selectedFilesVersion = ref(0);
const selectionPreviewFiles = ref<any[]>([]);
const selectionPreviewActiveFileId = computed(() =>
  Number(activeSelectedFile.value?.id || 0),
);
const selectionPreviewCapacity = ref(4);

let selectionPreviewRequestId = 0;
type SelectionRestoreState = {
  selectedIds: Set<number>;
  selectedSizes: Map<number, number>;
  selectedSize: number;
  viewportFileId: number;
  fallbackFileId: number;
};
let pendingSelectionRestore: SelectionRestoreState | null = null;
let isRestoringSelection = false;
let pendingFocusedFileId: number | null = null;
let isRestoringFocusedFile = false;
const setItemSelected = (index: number, selected: boolean) => {
  const list = activeFileList.value;
  if (index < 0 || index >= list.length) return;
  if (!isSequenceCollapsedView.value && !fileList.value[index] && !ensureGroupedFileAtIndex(index)) return;
  const item = list[index];
  if (!item) return;
  const fileId = Number(item?.id || 0);
  const backingItem = isSequenceCollapsedView.value && fileId > 0
    ? fileList.value.find(file => Number(file?.id) === fileId)
    : item;
  const previous = fileId > 0 ? selectedFileIds.has(fileId) : Boolean(item?.isSelected);
  if (previous === selected) {
    item.isSelected = selected;
    if (backingItem) backingItem.isSelected = selected;
    return;
  }
  item.isSelected = selected;
  if (backingItem) backingItem.isSelected = selected;
  if (fileId > 0) {
    if (selected) selectedFileIds.add(fileId);
    else selectedFileIds.delete(fileId);
  }
  applySelectionDelta(backingItem || item, selected ? 1 : -1);
};
const getActionableSelectedItems = () =>
  fileList.value.filter(item => isRealFileItem(item) && (item.isSelected || selectedFileIds.has(Number(item.id))));
const selectedFiles = computed(() => {
  selectedFilesVersion.value;
  return selectMode.value ? getActionableSelectedItems() : [];
});

async function refreshSelectionPanelPreviews() {
  const requestId = ++selectionPreviewRequestId;
  if (!selectMode.value || selectedFileIds.size === 0) {
    selectionPreviewFiles.value = [];
    return;
  }

  const previewIds = Array.from(selectedFileIds).slice(0, selectionPreviewCapacity.value);
  const filesById = new Map(getActionableSelectedItems().map(file => [Number(file.id), file]));
  const missingIds = previewIds.filter(id => !filesById.has(id));
  if (missingIds.length > 0) {
    const fetchedFiles = await getFilesByIds(missingIds);
    if (requestId !== selectionPreviewRequestId) return;
    for (const file of fetchedFiles || []) {
      const fileId = Number(file?.id || 0);
      if (fileId > 0) filesById.set(fileId, file);
    }
  }

  const previews = previewIds.map(id => filesById.get(id)).filter(Boolean);
  if (requestId !== selectionPreviewRequestId) return;
  selectionPreviewFiles.value = previews;
  await getFileListThumb(previews, { viewportBound: false });
}

watch([selectMode, selectedFilesVersion, selectionPreviewCapacity], () => {
  void refreshSelectionPanelPreviews();
});
const selectionMediaKind = computed(() => getMediaKind(selectedFiles.value));
type ImageViewerSession =
  | { mode: 'normal' }
  | { mode: 'compare'; files: any[] };

// A comparison window owns a snapshot of the selected files. Background content
// refreshes must not replace that source with the live file list.
const imageViewerSession = ref<ImageViewerSession>({ mode: 'normal' });
// True while the separate image viewer window exists, so selection changes can
// push updates without an async window lookup when no viewer is open.
const isImageViewerWindowOpen = ref(false);

function removeDeletedFilesFromImageViewerSession(
  fileIds: number[],
  promotedByDeletedId?: Map<number, any>,
) {
  const session = imageViewerSession.value;
  if (session.mode !== 'compare') return undefined;
  const deletedIds = new Set(fileIds);
  let changed = false;
  const files: any[] = [];
  for (const file of session.files) {
    const id = Number(file.id);
    if (!deletedIds.has(id)) {
      files.push(file);
      continue;
    }
    changed = true;
    const promoted = promotedByDeletedId?.get(id);
    if (promoted) files.push(promoted);
  }
  if (!changed) return undefined;
  imageViewerSession.value = {
    ...session,
    files,
  };
  return files.length;
}

const fileRefreshSelection = ref<{ ids: number[]; fileName?: string; fileNames: Record<number, string>; libraryId: string; requestId: number; groupSizes: Map<string, number> } | null>(null);
function startSelectedFileRefresh() {
  if (fileRefreshSelection.value || selectedFileIds.size === 0) return;
  const ids = Array.from(selectedFileIds);
  const fileNames: Record<number, string> = {};
  for (const file of fileList.value) {
    const id = Number(file?.id);
    if (selectedFileIds.has(id) && file?.name) fileNames[id] = String(file.name);
  }
  const fileName = ids.length === 1 ? fileNames[ids[0]] : undefined;
  fileRefreshSelection.value = {
    ids, fileName, fileNames, libraryId: libConfig._libraryId, requestId: currentContentRequestId,
    groupSizes: new Map(Array.from(groupMetaMap, ([id, meta]) => [id, meta.size])),
  };
}
async function finishSelectedFileRefresh(results: Array<{ file: any; size_delta: number; skipped: boolean }>) {
  const selection = fileRefreshSelection.value;
  if (!selection || selection.libraryId !== libConfig._libraryId || results.length === 0) return;
  // A cloud-only original can stay unread while its local XMP was imported.
  // Apply those metadata values without regenerating/downloading thumbnails.
  if (selection.requestId === currentContentRequestId) {
    const skipped = new Map(results.filter(result => result.skipped).map(result => [Number(result.file.id), result.file]));
    for (const file of fileList.value) {
      const updated = skipped.get(Number(file?.id));
      if (updated) Object.assign(file, updated);
    }
    refreshFileGeometryLayout();
  }
  fileInfoRevision.value++;
  void tauriEmit('tags-changed');
  results = results.filter(result => !result.skipped);
  if (!results.length) return;
  for (const { file } of results) clearCachedThumbnailDataUrl(file.id, config.settings.thumbnailSize);
  if (selection.requestId !== currentContentRequestId) return;
  const scrollTop = gridViewRef.value?.getScrollTop();
  const loadedFiles = new Map(fileList.value.filter(isRealFileItem).map(file => [Number(file.id), file]));
  const refreshedFiles: any[] = [];
  const groupDeltas = new Map<string, number>();
  for (const { file: updated, size_delta } of results) {
    totalFileSize.value += size_delta;
    selectedSize.value += size_delta;
    const groupId = fileIdToGroupId.get(Number(updated.id));
    if (groupId) {
      groupDeltas.set(groupId, (groupDeltas.get(groupId) || 0) + size_delta);
    }
    const file = loadedFiles.get(Number(updated.id));
    if (!file) continue;
    Object.assign(file, updated, { rawThumbnailStale: true });
    refreshedFiles.push(file);
  }
  refreshFileGeometryLayout();
  for (const [groupId, delta] of groupDeltas) {
    const meta = groupMetaMap.get(groupId);
    if (meta) meta.size = (selection.groupSizes.get(groupId) ?? meta.size) + delta;
  }
  for (const group of [...groupedTimelineGroups.value, ...groupedRows.value.filter(isGroupRow)]) {
    const id = String(group.groupId || group.group_id);
    if (groupDeltas.has(id)) group.size = groupMetaMap.get(id)?.size ?? group.size;
  }
  if (groupDeltas.size > 0) {
    const sizes = { ...groupSelectedSizeMap.value };
    for (const [id, delta] of groupDeltas) sizes[id] = Math.max(0, Number(sizes[id] || 0) + delta);
    groupSelectedSizeMap.value = sizes;
  }
  syncSelectionVersions();
  await nextTick();
  if (selection.libraryId !== libConfig._libraryId || selection.requestId !== currentContentRequestId) return;
  if (scrollTop !== undefined) gridViewRef.value?.scrollToPosition(scrollTop);
  await getFileListThumb(refreshedFiles, { bustCache: true, viewportBound: false });
}

const selectionAccessFiles = ref<any[]>([]);
const selectionAccessPending = ref(false);
const selectionHasUnavailable = computed(() => selectionAccessPending.value
  || selectionAccessFiles.value.some(isOriginalUnavailable)
  || getActionableSelectedItems().some(isOriginalUnavailable));
const selectionHasCloudOnly = computed(() => selectionAccessPending.value
  || selectionAccessFiles.value.some(file => file.cloud_only)
  || getActionableSelectedItems().some(file => file.cloud_only));
const CLIPBOARD_SELECTION_LIMIT = 10;
const clipboardSelection = computed(() => {
  const files = selectedFiles.value.slice(0, CLIPBOARD_SELECTION_LIMIT);
  const loadedIds = new Set(files.map(file => Number(file.id)));
  const missingIds: number[] = [];
  for (const id of selectedFileIds) {
    if (files.length + missingIds.length >= CLIPBOARD_SELECTION_LIMIT) break;
    if (!loadedIds.has(id)) missingIds.push(id);
  }
  return { files, missingIds };
});
const selectionStorageUnavailable = computed(() =>
  clipboardSelection.value.files.some(isOriginalStorageUnavailable));
let selectionAccessRequest = 0;
let selectionAccessTimer: ReturnType<typeof setTimeout> | null = null;
watch([selectMode, selectedFilesVersion, () => libConfig._libraryId], () => {
  const request = ++selectionAccessRequest;
  if (selectionAccessTimer) clearTimeout(selectionAccessTimer);
  selectionAccessFiles.value = [];
  const ids = Array.from(selectedFileIds);
  selectionAccessPending.value = selectMode.value && ids.length > getActionableSelectedItems().length;
  if (!selectionAccessPending.value) return;
  const libraryId = libConfig._libraryId;
  selectionAccessTimer = setTimeout(async () => {
    const states: any[] = [];
    for (let i = 0; i < ids.length; i += 500) {
      const files = await getFilesByIds(ids.slice(i, i + 500));
      if (request !== selectionAccessRequest || libraryId !== libConfig._libraryId) return;
      if (!files || files.length !== Math.min(500, ids.length - i)) {
        selectionAccessPending.value = false;
        return;
      }
      for (const file of files) states.push({ album_id: file.album_id, album_accessible: file.album_accessible, file_path: file.file_path, cloud_only: file.cloud_only });
    }
    selectionAccessFiles.value = states;
    selectionAccessPending.value = false;
  }, 100);
});

const selectionMenuItems = useFileMenuItems(
  ref<any>(null),
  localeMsg,
  isMac,
  t,
  // Selection-menu actions act on the whole selection, never a single index.
  (action: string) => handleItemAction({ action, index: -1 }),
  {
    selectMode: ref(true),
    selectionMediaKind,
    selectionCount: selectedCount,
    selectionHasUnavailable,
    selectionStorageUnavailable,
    selectionHasCloudOnly,
    selectionInCollection: computed(() => currentCollectionId.value !== null),
  },
);

const moreActionMenuRef = ref<InstanceType<typeof ContextMenu> | null>(null);
const moreActionMenuItems = ref<any[] | (() => Promise<any[]>)>([]);

function handleSelectionContextMenu(index: number, event: MouseEvent) {
  if (!selectMode.value || uiStore.inputStack.length > 0) return;
  const openMenu = () => {
    if (!selectMode.value) return;
    const file = fileList.value[index];
    if (!isRealFileItem(file)) return;
    if (!selectedFileIds.has(Number(file.id))) {
      selectNoneInCurrentList();
      setItemSelected(index, true);
    }
    selectedItemIndex.value = index;
    moreActionMenuItems.value = async () => {
      const libraryId = libConfig._libraryId;
      const selectionVersion = selectedFilesVersion.value;
      const files = await getSelectedItemsForClipboard(false);
      if (!selectMode.value || libraryId !== libConfig._libraryId
        || selectionVersion !== selectedFilesVersion.value) return [];

      const clipboardUnavailable = !files || files.some(isOriginalStorageUnavailable);
      return selectionMenuItems.value.map(item => item.action?.actionName === 'copy'
        ? { ...item, disabled: item.disabled || clipboardUnavailable }
        : item);
    };
    void nextTick(() => moreActionMenuRef.value?.open?.(event.clientX, event.clientY, event));
  };
  if (index === selectedItemIndex.value) openMenu();
  else checkUnsavedChanges(openMenu);
}
// Opens a More-actions submenu parent's children (e.g. "Open in external
// app...") at the clicked toolbar button, reusing ContextMenu's submenu
// rendering and the same multi-select menu actions.
function handleMoreActionMenu(item: any, event: MouseEvent) {
  const children = item?.children;
  if (!Array.isArray(children) || children.length === 0) return;
  moreActionMenuItems.value = children;
  const rect = (event.currentTarget as HTMLElement | null)?.getBoundingClientRect();
  const x = rect ? rect.left : event.clientX;
  const y = rect ? rect.bottom : event.clientY;
  // Let the bound menuItems prop flush to the child before it measures/opens.
  void nextTick(() => moreActionMenuRef.value?.open?.(x, y));
}

const groupedModeActive = ref(false);
let sequenceTempViewOriginalIds: Set<number> | null = null;
function openSequenceTempView(meta: SequenceGroupMeta) {
  if (!meta?.files?.length) return;
  if (tempViewMode.value === 'none') {
    backupState.value = createViewBackup();
  }
  sequenceTempViewOriginalIds = new Set(meta.fileIds.map(Number));
  invalidateThumbnailRequests();
  clearSelectionForFileListUpdate();
  tempViewMode.value = 'sequence';
  showQuickView.value = false;
  groupedModeActive.value = false;
  groupedRows.value = [];
  contentTitle.value = `${t('sequence.title')} (${t('sequence.frames', { count: meta.count })} · ${formatSequenceDuration(meta.durationSec)})`;
  fileList.value = meta.files.map((item) => ({ ...item, _sequence: undefined, isSelected: false }));
  totalFileCount.value = meta.files.length;
  totalFileSize.value = meta.files.reduce((sum, item) => sum + getMediaItemSize(item), 0);
  selectedItemIndex.value = 0;
  void nextTick(() => {
    if (gridViewDiv.value) gridViewDiv.value.scrollTop = 0;
  });
}

const gridRows = computed(() => {
  if (groupedModeActive.value && !isFilmstripView.value) return groupedRows.value;
  return config.settings.groupSequences && tempViewMode.value !== 'sequence'
    ? collapseSequences(fileList.value)
    : fileList.value;
});
const isSequenceCollapsedView = computed(() =>
  !groupedModeActive.value && Boolean(config.settings.groupSequences) && tempViewMode.value !== 'sequence'
);
const activeFileList = computed(() =>
  isSequenceCollapsedView.value ? gridRows.value : fileList.value
);
const activeSelectedFile = computed(() =>
  activeFileList.value[selectedItemIndex.value]
);
watch(() => config.settings.groupSequences, (_next, prev) => {
  const prevList = (!groupedModeActive.value && Boolean(prev) && tempViewMode.value !== 'sequence')
    ? collapseSequences(fileList.value)
    : fileList.value;
  const prevItem = prevList[selectedItemIndex.value];
  const nextList = activeFileList.value;
  if (!nextList.length) {
    selectedItemIndex.value = -1;
    return;
  }
  if (prevItem?.id != null) {
    const matchedIndex = nextList.findIndex((item: any) =>
      item?.id === prevItem.id || item?._sequence?.fileIds?.includes(prevItem.id)
    );
    if (matchedIndex >= 0) {
      selectedItemIndex.value = matchedIndex;
      return;
    }
  }
  selectedItemIndex.value = Math.max(0, Math.min(selectedItemIndex.value, nextList.length - 1));
});
const displayTotalFileCount = computed(() =>
  isSequenceCollapsedView.value ? gridRows.value.length : totalFileCount.value
);
const groupFileIdsCache = new Map<string, number[]>();
const groupedTimelineGroups = ref<any[]>([]);
const folderGroupRoots = ref<Array<{ path: string; name?: string }>>([]);
const groupSelectedCountMap = ref<Record<string, number>>({});
const groupSelectedSizeMap = ref<Record<string, number>>({});
const groupSelectedCounts = computed(() => groupSelectedCountMap.value);
const groupSelectionLoading = ref<Record<string, boolean>>({});
const fileIdToGroupId = new Map<number, string>();
const groupMetaMap = new Map<string, { count: number; size: number }>();

const FILE_OPERATION_CONCURRENCY = 8;

function clearSelectionForFileListUpdate() {
  if (pendingSelectionRestore) {
    clearLoadedSelectionFlags();
    lastSelectedIndex.value = -1;
    keyboardSelectionAnchorIndex.value = -1;
    groupSelectedCountMap.value = {};
    groupSelectedSizeMap.value = {};
    return;
  }
  selectMode.value = false;
  resetSelectionSummary();
  lastSelectedIndex.value = -1;
  keyboardSelectionAnchorIndex.value = -1;
  groupSelectedCountMap.value = {};
  groupSelectedSizeMap.value = {};
}

function captureSelectionForFileListRefresh() {
  if (!selectMode.value) return;

  const selectedSizes = new Map<number, number>();
  for (const file of fileList.value) {
    const fileId = Number(file?.id || 0);
    if (fileId > 0 && selectedFileIds.has(fileId)) {
      selectedSizes.set(fileId, getMediaItemSize(file));
    }
  }
  const activeFileId = Number(activeSelectedFile.value?.id || 0);
  pendingSelectionRestore = {
    selectedIds: new Set(selectedFileIds),
    selectedSizes,
    selectedSize: selectedSize.value,
    viewportFileId: activeFileId,
    fallbackFileId: Number(selectedFileIds.values().next().value || 0),
  };
}

async function restoreSelectionAfterFileListRefresh() {
  const restoreState = pendingSelectionRestore;
  if (!restoreState || isRestoringSelection || !contentReady.value) return;
  if (fileList.value.length === 0) {
    pendingSelectionRestore = null;
    resetSelectionSummary();
    return;
  }

  isRestoringSelection = true;
  const requestId = currentContentRequestId;
  let retryForNewerRefresh = false;
  try {
    const currentIds = await getCurrentQueryFileIds();
    if (requestId !== currentContentRequestId || pendingSelectionRestore !== restoreState) {
      retryForNewerRefresh = true;
      return;
    }

    // A failed ID query must not look like an empty query: doing so clears a
    // valid selection during a transient backend error.
    if (!Array.isArray(currentIds)) return;
    const currentFileIds = currentIds;
    const availableIds = new Set(
      currentFileIds
        .map(Number)
        .filter(id => Number.isFinite(id) && id > 0),
    );
    const nextSelectedIds = new Set(
      Array.from(restoreState.selectedIds).filter(id => availableIds.has(id)),
    );

    const viewportFileId = availableIds.has(restoreState.viewportFileId)
      ? restoreState.viewportFileId
      : (nextSelectedIds.has(restoreState.fallbackFileId)
        ? restoreState.fallbackFileId
        : Number(nextSelectedIds.values().next().value || 0));
    const fallbackIndex = viewportFileId <= 0
      ? -1
      : (groupedModeActive.value
        ? await resolveGroupedFileIndex(viewportFileId)
        : currentFileIds.findIndex(
            (fileId: number) => Number(fileId) === viewportFileId,
          ));
    if (requestId !== currentContentRequestId || pendingSelectionRestore !== restoreState) {
      retryForNewerRefresh = true;
      return;
    }
    if (fallbackIndex === null) return;
    const targetIndex = fallbackIndex >= 0 ? fallbackIndex : 0;
    if (targetIndex >= 0) {
      selectedItemIndex.value = targetIndex;
      await nextTick();
      if (requestId !== currentContentRequestId || pendingSelectionRestore !== restoreState) {
        retryForNewerRefresh = true;
        return;
      }
      if (groupedModeActive.value) {
        await scrollToGroupedFile(targetIndex);
      } else {
        gridViewRef.value?.scrollToItem(targetIndex);
      }
    }
    if (requestId !== currentContentRequestId || pendingSelectionRestore !== restoreState) {
      retryForNewerRefresh = true;
      return;
    }
    pendingFocusedFileId = null;

    selectedFileIds.clear();
    for (const fileId of nextSelectedIds) selectedFileIds.add(fileId);
    for (const file of fileList.value) {
      if (isRealFileItem(file)) file.isSelected = selectedFileIds.has(Number(file.id));
    }
    selectedCount.value = selectedFileIds.size;
    selectedSize.value = nextSelectedIds.size === restoreState.selectedIds.size
      ? restoreState.selectedSize
      : Array.from(selectedFileIds).reduce(
          (total, fileId) => total + Number(restoreState.selectedSizes.get(fileId) || 0),
          0,
        );
    selectMode.value = true;
    syncSelectionVersions();
    pendingSelectionRestore = null;
  } catch (error) {
    console.error('restoreSelectionAfterFileListRefresh error:', error);
  } finally {
    isRestoringSelection = false;
    if (retryForNewerRefresh && pendingSelectionRestore && fileList.value.length > 0) {
      void restoreSelectionAfterFileListRefresh();
    }
  }
}

// View focus memory shared across view switches and persisted across restarts.
// Album titles and their root folders share a key.
let displayedViewFocusKey: string | null = null;
// Key of the view last shown; a forced reload of the same view keeps its own
// selection/scroll restoration instead of jumping to the remembered anchor.
let lastShownViewFocusKey: string | null = null;
// Remembered entry armed by a view switch; restores pixel-exact scrollTop when
// the layout is unchanged, otherwise falls back to aligning the anchor row at top.
let viewFocusRestoreEntry: ReturnType<typeof viewFocusHistory.get> = null;
const viewFocusSelectionScrollSuppressed = ref(false);
let explicitGridSelectionVersion = 0;
// Index assigned by a view-focus restore; its selection change is not user input.
let restoringSelectionIndex: number | null = null;
const galleryScrollbarRef = ref<HTMLElement | null>(null);
let galleryTimelineRequest: { requestId: number; ready: Promise<void> } | null = null;
let deferredVisibleRange: { startIndex: number; endIndex: number } | null = null;
let rememberViewFocusTimer: ReturnType<typeof setTimeout> | null = null;

function flushDeferredVisibleRange() {
  if (pendingRestoreScrollTop.value !== null || (viewFocusRestoreEntry && pendingFocusedFileId)) return;
  const range = deferredVisibleRange;
  if (!range) return;
  deferredVisibleRange = null;
  handleVisibleRangeUpdate(range);
}

function handleVisibilityChange() {
  if (document.visibilityState === 'hidden') rememberViewFocus();
}

function clearRememberViewFocusTimer() {
  if (rememberViewFocusTimer) {
    clearTimeout(rememberViewFocusTimer);
    rememberViewFocusTimer = null;
  }
}

function getCurrentViewLayoutKey(viewMode = config.settings.grid.viewMode): string | null {
  if (viewMode !== 'grid') return null;
  const width = Math.round(gridViewRef.value?.getContainerWidth?.() ?? 0);
  if (width <= 0) return null;
  return [
    viewMode,
    config.settings.grid.style,
    config.settings.grid.size,
    config.settings.grid.spacing,
    Number(config.settings.scale || 1),
    effectiveGroupBy.value,
    config.search.sortType,
    config.search.sortOrder,
    width,
    galleryScrollbarRef.value?.offsetWidth ?? 0,
    totalFileCount.value,
  ].join('|');
}

function rememberViewFocus() {
  clearRememberViewFocusTimer();
  if (
    !displayedViewFocusKey ||
    !gridViewRef.value ||
    !contentReady.value ||
    isLoading.value ||
    pendingFocusedFileId ||
    pendingSelectionRestore ||
    tempViewMode.value !== 'none' ||
    isRandomSort.value
  ) return;

  const selectedFile = activeSelectedFile.value;
  const selectedFileId = isRealFileItem(selectedFile) ? selectedFile.id : undefined;
  // In map mode the grid is hidden under the map: its scroll viewport is not
  // what the user sees, so remember the selected file instead.
  const anchorId = config.settings.grid.viewMode === 'map'
    ? selectedFileId
    : (gridViewRef.value?.getVisibleAnchorFileId(selectedItemIndex.value) ?? selectedFileId);
  if (!anchorId || anchorId <= 0) return;
  const layoutKey = getCurrentViewLayoutKey();
  // Filmstrip/map visits record no pixel offset; keep the grid's saved offset
  // for this scope instead of overwriting it (it is validated on restore).
  const previous = layoutKey ? null : viewFocusHistory.peek(displayedViewFocusKey);
  const scrollTop = layoutKey
    ? (gridViewRef.value?.getScrollTop() ?? null)
    : (previous?.scrollTop ?? null);
  const savedLayoutKey = layoutKey ?? previous?.layoutKey ?? null;
  viewFocusHistory.remember(displayedViewFocusKey, anchorId, scrollTop, savedLayoutKey, selectedFileId);
}

function scheduleRememberViewFocus() {
  if (
    !displayedViewFocusKey ||
    !contentReady.value ||
    isLoading.value ||
    pendingFocusedFileId ||
    pendingSelectionRestore ||
    tempViewMode.value !== 'none' ||
    isRandomSort.value
  ) return;
  clearRememberViewFocusTimer();
  rememberViewFocusTimer = setTimeout(() => {
    rememberViewFocusTimer = null;
    rememberViewFocus();
  }, 500);
}

function isToolbarSearchActive() {
  return Boolean(String(libConfig.search.searchText || '').trim());
}

function restoreViewFocus(parts: Array<string | number> | null) {
  // Scoped toolbar search shows search results under the view's key; never
  // record or restore them, and restore the pre-search position once cleared.
  const key = parts && !isToolbarSearchActive()
    ? buildViewFocusKey(libConfig._libraryId, parts)
    : null;
  const sameView = key !== null && key === lastShownViewFocusKey;
  displayedViewFocusKey = key;
  lastShownViewFocusKey = key;
  if (!key || sameView || isRandomSort.value) return;
  const entry = viewFocusHistory.get(key);
  if (!entry) return;
  if (!selectMode.value && !pendingSelectionRestore && !pendingFocusedFileId) {
    pendingFocusedFileId = entry.fileId;
    viewFocusRestoreEntry = entry;
  }
}

function restoreFolderFocus(album: any) {
  const root = libConfig.album.selected
    || normalizePathForCompare(libConfig.album.folderPath || '') === normalizePathForCompare(album.path);
  const id = Number(root ? album.id : libConfig.album.folderId);
  if (!Number.isFinite(id) || id <= 0) return;
  restoreViewFocus([root ? 'album' : 'folder', id]);
}

function rememberFocusedFileForPresentationRefresh() {
  const fileId = Number(activeSelectedFile.value?.id || 0);
  pendingFocusedFileId = fileId > 0 ? fileId : null;
}

function resolveRefreshedFileIndex(fileId: number) {
  return groupedModeActive.value ? resolveGroupedFileIndex(fileId) : getCurrentQueryFilePosition(fileId);
}

async function restoreRefreshedFileSelection(
  index: number,
  stillCurrent: () => boolean,
  scrollTop: number | null = null,
  alignTop = false,
  viewportIndex = index,
) {
  if (!stillCurrent()) return;
  const sameIndex = selectedItemIndex.value === index;
  restoringSelectionIndex = index;
  selectedItemIndex.value = index;
  await nextTick();
  if (restoringSelectionIndex === index) restoringSelectionIndex = null;
  if (!stillCurrent()) return;
  if (sameIndex && selectedItemIndex.value === index) {
    void updateSelectedImage(index);
    if (!suppressImageViewerSync) void syncSelectionToImageViewer(index);
  }
  if (groupedModeActive.value) {
    await scrollToGroupedFile(viewportIndex, alignTop ? scrollTop : null, stillCurrent);
  } else if (alignTop && scrollTop !== null && gridViewRef.value?.isItemVisibleAtScrollTop(viewportIndex, scrollTop)) {
    if (Math.abs((gridViewRef.value?.getScrollTop() ?? 0) - scrollTop) > 1) {
      gridViewRef.value?.scrollToPosition(scrollTop);
    }
  } else if (alignTop) {
    gridViewRef.value?.scrollItemToTop(viewportIndex);
  } else {
    if (scrollTop !== null) gridViewRef.value?.scrollToPosition(scrollTop);
    gridViewRef.value?.scrollToItem(index);
  }
}

async function restoreFocusedFileAfterListRefresh() {
  const fileId = pendingFocusedFileId;
  if (!fileId || isRestoringFocusedFile || fileList.value.length === 0) return;

  isRestoringFocusedFile = true;
  const requestId = currentContentRequestId;
  const selectionVersion = explicitGridSelectionVersion;
  let retryForNewerRefresh = false;
  let scrolled = false;
  try {
    const fileIndex = await resolveRefreshedFileIndex(fileId).catch((error) => {
      console.error('resolveRefreshedFileIndex error:', error);
      return null;
    });
    const savedSelection = viewFocusRestoreEntry?.fileId === fileId
      ? viewFocusRestoreEntry.selectedFileId : undefined;
    const selectedIndex = savedSelection && savedSelection !== fileId
      && requestId === currentContentRequestId && pendingFocusedFileId === fileId
      ? await resolveRefreshedFileIndex(savedSelection).catch(() => null)
      : fileIndex;
    if (selectedIndex != null && selectedIndex >= 0 && savedSelection !== fileId && savedSelection
      && requestId === currentContentRequestId && pendingFocusedFileId === fileId
      && !isRealFileItem(fileList.value[selectedIndex])) {
      const row = groupedModeActive.value ? getGroupedRowIndexForFileIndex(selectedIndex) : selectedIndex;
      if (row >= 0) await fetchDataRange(row, row + 1);
    }
    if (fileIndex != null && fileIndex >= 0 && viewFocusRestoreEntry?.fileId === fileId
      && requestId === currentContentRequestId && !pendingScopeSelectionChange) {
      if (galleryTimelineRequest?.requestId === requestId) await galleryTimelineRequest.ready;
      if (requestId === currentContentRequestId && !pendingScopeSelectionChange
        && pendingFocusedFileId === fileId) {
        if (isGeometryGridStyle.value && !groupedModeActive.value
          && viewFocusRestoreEntry?.scrollTop != null) {
          // Placeholder aspect ratios can put the anchor on the wrong row.
          // Load only the nearby files before validating the saved offset.
          const viewportSize = Math.max(1, visibleItemCount.value);
          await fetchDataRange(fileIndex - viewportSize, fileIndex + viewportSize + 1);
        }
        await waitForGroupedGridLayout();
      }
    }
    if (requestId !== currentContentRequestId || pendingFocusedFileId !== fileId) {
      retryForNewerRefresh = true;
      return;
    }
    const restoreEntry = viewFocusRestoreEntry?.fileId === fileId ? viewFocusRestoreEntry : null;
    const isViewFocusRestore = Boolean(restoreEntry);
    // Ordinary refreshes can retry a failed lookup. View restoration must
    // release the deferred viewport even when its lookup fails.
    if (fileIndex == null && !isViewFocusRestore) return;
    pendingFocusedFileId = null;
    viewFocusRestoreEntry = null;
    const initialIndex = pendingInitialSelectedIndex;
    if (isViewFocusRestore) pendingInitialSelectedIndex = -1;
    const selectionIndex = selectedIndex != null && selectedIndex >= 0 ? selectedIndex : fileIndex;
    if (selectionIndex == null || selectionIndex < 0) {
      // The refreshed filter no longer contains the focused file. Fall back to
      // the startup selection when a remembered view anchor is gone, otherwise
      // to the first item rather than retaining a stale index.
      selectedItemIndex.value = totalFileCount.value <= 0
        ? -1
        : isViewFocusRestore && initialIndex >= 0
          ? Math.min(initialIndex, fileList.value.length - 1)
          : 0;
      return;
    }
    const currentLayoutKey = isViewFocusRestore ? getCurrentViewLayoutKey() : null;
    const exactScrollTop = restoreEntry
      && typeof restoreEntry.scrollTop === 'number'
      && restoreEntry.layoutKey
      && currentLayoutKey === restoreEntry.layoutKey
      ? restoreEntry.scrollTop
      : null;
    const scrollTopBefore = gridViewRef.value?.getScrollTop() ?? 0;
    viewFocusSelectionScrollSuppressed.value = isViewFocusRestore;
    await restoreRefreshedFileSelection(selectionIndex,
      () => requestId === currentContentRequestId && !pendingScopeSelectionChange
        && (!isViewFocusRestore || selectionVersion === explicitGridSelectionVersion),
      exactScrollTop,
      isViewFocusRestore,
      fileIndex != null && fileIndex >= 0 ? fileIndex : selectionIndex);
    scrolled = Math.abs((gridViewRef.value?.getScrollTop() ?? 0) - scrollTopBefore) > 1;
  } catch (error) {
    console.error('restoreFocusedFileAfterListRefresh error:', error);
  } finally {
    viewFocusSelectionScrollSuppressed.value = false;
    isRestoringFocusedFile = false;
    if (retryForNewerRefresh && pendingFocusedFileId && fileList.value.length > 0) {
      void restoreFocusedFileAfterListRefresh();
    } else if (!pendingFocusedFileId) {
      if (scrolled) {
        deferredVisibleRange = null;
      } else {
        flushDeferredVisibleRange();
      }
    }
  }
}

async function waitForGroupedGridLayout() {
  await nextTick();
  await new Promise<void>(resolve => requestAnimationFrame(() => resolve()));
  gridViewRef.value?.refreshLayout();
  await nextTick();
}

async function scrollToGroupedFile(
  fileIndex: number,
  exactScrollTop: number | null = null,
  stillCurrent = () => true,
) {
  const requestId = currentContentRequestId;
  const rowIndex = getGroupedRowIndexForFileIndex(fileIndex);
  if (rowIndex < 0) return;

  await waitForGroupedGridLayout();
  if (requestId !== currentContentRequestId || pendingScopeSelectionChange || !stillCurrent()) return;
  if (exactScrollTop !== null && gridViewRef.value?.isItemVisibleAtScrollTop(fileIndex, exactScrollTop)) {
    gridViewRef.value?.scrollToPosition(exactScrollTop);
  } else {
    gridViewRef.value?.scrollToRowIndex(rowIndex);
  }

  if (isGeometryGridStyle.value) {
    await fetchGroupedRowsRange(
      Math.max(0, rowIndex - selectionChunkSize.value),
      rowIndex + selectionChunkSize.value,
    );
    await waitForGroupedGridLayout();
    if (requestId !== currentContentRequestId || pendingScopeSelectionChange || !stillCurrent()) return;
    if (exactScrollTop !== null && gridViewRef.value?.isItemVisibleAtScrollTop(fileIndex, exactScrollTop)) {
      gridViewRef.value?.scrollToPosition(exactScrollTop);
    } else {
      gridViewRef.value?.scrollToRowIndex(rowIndex);
    }
  }
}

let tagRemovalRestoreVersion = 0;
let pendingTagRemovalAnchor: {
  library: string;
  tagId: number;
  request: number;
  index: number;
  ids: number[];
  scrollTop: number | null;
} | null = null;

async function restoreTagRemovalAnchor() {
  const anchor = pendingTagRemovalAnchor;
  if (!anchor || anchor.request === currentContentRequestId || !contentCountIsAuthoritative.value) return;
  pendingTagRemovalAnchor = null;
  const version = tagRemovalRestoreVersion;
  const request = currentContentRequestId;
  const stillCurrent = () => request === currentContentRequestId && version === tagRemovalRestoreVersion
    && !contentQueryRefreshPending && anchor.library === libConfig._libraryId && config.main.sidebarIndex === SIDEBAR.TAG
    && Number(libConfig.tag.id) === anchor.tagId && Number(currentQueryParams.value.tagId) === anchor.tagId
    && !pendingScopeSelectionChange;
  if (!stillCurrent() || !fileList.value.length) return;
  let index = Math.min(anchor.index, fileList.value.length - 1);
  for (const id of anchor.ids) {
    const position = await resolveRefreshedFileIndex(id);
    if (!stillCurrent()) return;
    if (typeof position === 'number' && position >= 0 && position < fileList.value.length) {
      index = position;
      break;
    }
  }
  await restoreRefreshedFileSelection(index, stillCurrent, anchor.scrollTop);
  if (stillCurrent() && !groupedModeActive.value) void fetchDataRange(index, index + 1);
}

watch([fileList, contentReady], () => {
  if (!contentReady.value) return;
  void restoreTagRemovalAnchor();
  selectedItemIndex.value = fileList.value.length > 0
    ? Math.min(Math.max(selectedItemIndex.value, 0), fileList.value.length - 1)
    : -1;
  if (fileList.value.length === 0) {
    pendingFocusedFileId = null;
    viewFocusRestoreEntry = null;
    deferredVisibleRange = null;
    showQuickView.value = false;
  }
  if (pendingSelectionRestore) {
    void restoreSelectionAfterFileListRefresh();
  } else if (pendingFocusedFileId && fileList.value.length > 0) {
    void restoreFocusedFileAfterListRefresh();
  }
});

function clearLoadedSelectionFlags() {
  for (const file of fileList.value) {
    if (file) file.isSelected = false;
  }
}

function resetGroupingState() {
  groupedModeActive.value = false;
  groupedRows.value = [];
  totalRowCount.value = 0;
  groupFileIdsCache.clear();
  groupedTimelineGroups.value = [];
  groupSelectedCountMap.value = {};
  groupSelectedSizeMap.value = {};
  groupSelectionLoading.value = {};
  fileIdToGroupId.clear();
  groupMetaMap.clear();
}

function clearContentRows() {
  resetGroupingState();
  fileList.value = [];
}

function createViewBackup() {
  rememberViewFocus();
  return {
    fileList: [...fileList.value],
    groupedModeActive: groupedModeActive.value,
    groupedRows: [...groupedRows.value],
    totalRowCount: totalRowCount.value,
    groupedTimelineGroups: [...groupedTimelineGroups.value],
    folderGroupRoots: [...folderGroupRoots.value],
    groupMetaEntries: Array.from(groupMetaMap.entries()),
    fileIdToGroupIdEntries: Array.from(fileIdToGroupId.entries()),
    totalFileCount: totalFileCount.value,
    totalFileSize: totalFileSize.value,
    contentCountIsAuthoritative: contentCountIsAuthoritative.value,
    contentTitle: contentTitle.value,
    activeTagBreadcrumbs: activeTagBreadcrumbs.value.map(tag => ({ ...tag })),
    selectedItemIndex: selectedItemIndex.value,
    scrollPosition: scrollPosition.value,
    timelineData: [...timelineData.value],
    currentQueryParams: { ...currentQueryParams.value },
    currentQuerySource: currentQuerySource.value,
    currentSmartQueryParams: currentSmartQueryParams.value ? { ...currentSmartQueryParams.value } : null,
    currentCollectionId: currentCollectionId.value,
    currentSearchFileIds: [...currentSearchFileIds.value],
    scrollTop: gridViewRef.value ? gridViewRef.value.getScrollTop() : 0,
  };
}

const toolbarSearchRef = ref<InstanceType<typeof ToolbarSearch>>();
function focusToolbarSearch() { toolbarSearchRef.value?.focus(); }
onMounted(() => window.addEventListener('focus-toolbar-search', focusToolbarSearch));
onBeforeUnmount(() => window.removeEventListener('focus-toolbar-search', focusToolbarSearch));

const isCollectionPane = computed(() => libConfig.activePane === 'collection');

const RANDOM_SEED_MODULUS = 2_147_483_647;

function createRandomSeed() {
  const values = new Uint32Array(1);
  crypto.getRandomValues(values);
  return values[0] % RANDOM_SEED_MODULUS;
}

const isRandomSort = computed(() =>
  Number(config.search.sortType) === SORT_TYPE.RANDOM,
);

const effectiveGroupBy = computed(() =>
  isRandomSort.value
    ? GROUP.NONE
    : Number(config.search.groupBy ?? GROUP.NONE),
);

const isSearchGroupingView = computed(() =>
  !!libConfig.search.searchText.trim() || config.main.sidebarIndex === SIDEBAR.SEARCH
);

const isSubjectGroupingView = computed(() =>
  config.main.sidebarIndex === SIDEBAR.LIBRARY &&
  libConfig.library.item === LIB_ITEM.SUBJECTS
);

const isGroupingControlAvailable = computed(() =>
  !isFilmstripView.value &&
  !isScanStreamingMode.value &&
  tempViewMode.value === 'none' &&
  (libConfig.activePane === 'collection' || (
    !isSearchGroupingView.value &&
    !isSubjectGroupingView.value
  ))
);

function isGroupingSupportedForCurrentView() {
  return (
    effectiveGroupBy.value > 0 &&
    !isFilmstripView.value &&
    !isScanStreamingMode.value &&
    tempViewMode.value === 'none' &&
    currentQuerySource.value !== 'search'
  );
}

function formatFolderGroupLabel(label: string) {
  const folderPath = String(label || '').trim();
  if (!folderPath || folderPath === 'Unknown folder') return folderPath;

  const root = [...folderGroupRoots.value]
    .filter(root => root.path && isWithinRootPath(folderPath, root.path))
    .sort((a, b) => b.path.length - a.path.length)[0];
  if (!root) return folderPath;

  return formatFolderBreadcrumb(folderPath, root.path, root.name || '');
}

function formatDateGroupLabel(groupBy: number, label: string) {
  const rawLabel = String(label || '').trim();

  const timestamp = Number(rawLabel);
  // Local day buckets around the Unix epoch can be negative (for example,
  // 1970-01-01 in a positive-offset timezone), but are still valid dates.
  if (!Number.isFinite(timestamp)) return rawLabel;

  const value = new Date(timestamp * 1000);
  const year = value.getFullYear();
  const month = value.getMonth() + 1;
  const date = value.getDate();
  if (!year || !month || !date) return rawLabel;

  switch (groupBy) {
    case GROUP.DAY:
      return formatDate(year, month, date, 'date_long');
    case GROUP.MONTH:
      return formatDate(year, month, 1, 'month');
    case GROUP.YEAR: {
      if (config.main.sidebarIndex === SIDEBAR.LIBRARY && libConfig.library.item === LIB_ITEM.TODAY) {
        const today = new Date();
        return formatDate(year, today.getMonth() + 1, today.getDate(), 'date_long');
      }
      return formatDate(year, 1, 1, 'year');
    }
    default:
      return rawLabel;
  }
}

function ratingLabelKey(rating: number) {
  const keyMap: Record<number, string> = {
    5: 'five_stars',
    4: 'four_stars',
    3: 'three_stars',
    2: 'two_stars',
    1: 'one_star',
  };
  return keyMap[rating] || '';
}

function formatRatingGroupLabel(label: string) {
  const rating = Number(label || 0);
  if (rating === RATE.UNRATED) return localeMsg.value.rating.unrated;
  const key = ratingLabelKey(rating);
  return key ? localeMsg.value.rating[key] : label || '';
}

function formatCullingGroupLabel(label: string) {
  switch (Number(label || 0)) {
    case 1:
      return localeMsg.value.culling.picks;
    case 2:
      return localeMsg.value.culling.rejected;
    default:
      return localeMsg.value.culling.unreviewed;
  }
}

function formatGroupLabel(label: string) {
  const unknownGroupLabels: Record<string, string> = {
    'unknown-location': localeMsg.value.search?.unknown_location || 'Unknown location',
    'unknown-camera': localeMsg.value.search?.unknown_camera || 'Unknown camera',
    'unknown-lens': localeMsg.value.search?.unknown_lens || 'Unknown lens',
  };
  if (unknownGroupLabels[label]) return unknownGroupLabels[label];

  const groupBy = Number(effectiveGroupBy.value || 0);
  if (groupBy === GROUP.DAY || groupBy === GROUP.MONTH || groupBy === GROUP.YEAR) return formatDateGroupLabel(groupBy, label);
  if (groupBy === GROUP.FOLDER) return formatFolderGroupLabel(label);
  if (groupBy === GROUP.RATING) return formatRatingGroupLabel(label);
  if (groupBy === GROUP.CULLING) return formatCullingGroupLabel(label);
  if (groupBy === GROUP.FILE_TYPE) {
    const labels = localeMsg.value.toolbar.filter?.file_type_options || [];
    const fileTypeLabels: Record<string, string> = {
      image: labels[1] || 'Images',
      raw: labels[2] || 'RAW Files',
      video: labels[3] || 'Videos',
      other: localeMsg.value.toolbar.filter?.file_type_other || 'Other',
    };
    return fileTypeLabels[label] || label || '';
  }
  return label || '';
}

// Resolve which per-view category sort applies to a given content grouping.
// Only location/camera/lens grouping uses category_sort on the backend; the
// lens list shares the Camera view's sort. Tag/person sorts drive their own
// sidebars and never reach the content query.
function categorySortForGroup(groupBy: number) {
  switch (Number(groupBy)) {
    case GROUP.LOCATION: return Number(config.settings.locationSort || 0);
    case GROUP.CAMERA:
    case GROUP.LENS: return Number(config.settings.cameraSort || 0);
    default: return 0;
  }
}

function getGroupingQueryParams() {
  const baseParams = currentQuerySource.value === 'smart' && currentSmartQueryParams.value
    ? currentSmartQueryParams.value
    : currentQueryParams.value;
  const calendarSort = config.main.sidebarIndex === SIDEBAR.LIBRARY && libConfig.library.item === LIB_ITEM.TODAY
    ? DATE_SORT.TAKEN_DESC
    : Number(config.settings.calendarSort || 0);
  return {
    ...baseParams,
    groupBy: effectiveGroupBy.value,
    folderSort: Number(config.settings.folderSort || 0),
    calendarSort,
    categorySort: categorySortForGroup(effectiveGroupBy.value),
  };
}

async function ensureFolderGroupRoots() {
  if (folderGroupRoots.value.length > 0) return;
  try {
    const albums = await getAllAlbums();
    folderGroupRoots.value = Array.isArray(albums)
      ? albums
          .map((album: any) => ({
            path: String(album?.path || ''),
            name: String(album?.name || ''),
          }))
          .filter(album => album.path)
      : [];
  } catch (error) {
    console.error('ensureFolderGroupRoots error:', error);
    folderGroupRoots.value = [];
  }
}

function updateGroupSelectedCount(groupId: string, count: number) {
  groupSelectedCountMap.value = {
    ...groupSelectedCountMap.value,
    [groupId]: Math.max(0, count),
  };
}

function updateGroupSelectedSize(groupId: string, size: number) {
  groupSelectedSizeMap.value = {
    ...groupSelectedSizeMap.value,
    [groupId]: Math.max(0, size),
  };
}

function syncSelectionVersions() {
  selectionVersion.value++;
  selectedFilesVersion.value++;
}

function applySelectionDelta(file: any, delta: number) {
  if (!isRealFileItem(file) || delta === 0) return;
  selectedCount.value = Math.max(0, selectedCount.value + delta);
  selectedSize.value = Math.max(0, selectedSize.value + delta * getMediaItemSize(file));
  updateGroupSelectedCountForFile(file, delta);
  syncSelectionVersions();
}

function updateGroupSelectedCountForFile(file: any, delta: number) {
  const fileId = Number(file?.id || 0);
  if (!fileId) return;
  const groupId = fileIdToGroupId.get(fileId);
  if (!groupId) return;
  const meta = groupMetaMap.get(groupId);
  const current = Number(groupSelectedCountMap.value[groupId] || 0);
  const maxCount = Number(meta?.count || Number.MAX_SAFE_INTEGER);
  updateGroupSelectedCount(groupId, Math.min(maxCount, Math.max(0, current + delta)));

  const currentSize = Number(groupSelectedSizeMap.value[groupId] || 0);
  const fileSize = getMediaItemSize(file);
  const maxSize = Number(meta?.size || Number.MAX_SAFE_INTEGER);
  updateGroupSelectedSize(groupId, Math.min(maxSize, Math.max(0, currentSize + delta * fileSize)));
}

function resetSelectionSummary() {
  selectedCount.value = 0;
  selectedSize.value = 0;
  selectedFileIds.clear();
  syncSelectionVersions();
}

function recomputeLoadedGroupSelectedCounts() {
  const next: Record<string, number> = {};
  const nextSize: Record<string, number> = {};
  for (const groupId of groupMetaMap.keys()) {
    next[groupId] = 0;
    nextSize[groupId] = 0;
  }

  for (const file of fileList.value) {
    if (!isRealFileItem(file)) continue;
    const fileId = Number(file.id || 0);
    const groupId = fileIdToGroupId.get(fileId);
    if (!groupId) continue;
    if (file.isSelected || selectedFileIds.has(fileId)) {
      const maxCount = Number(groupMetaMap.get(groupId)?.count || Number.MAX_SAFE_INTEGER);
      next[groupId] = Math.min(maxCount, Number(next[groupId] || 0) + 1);
      const maxSize = Number(groupMetaMap.get(groupId)?.size || Number.MAX_SAFE_INTEGER);
      nextSize[groupId] = Math.min(maxSize, Number(nextSize[groupId] || 0) + getMediaItemSize(file));
    }
  }

  groupSelectedCountMap.value = next;
  groupSelectedSizeMap.value = nextSize;
}

function normalizeGroupedRowsResult(result: any) {
  const rows = Array.isArray(result) ? result : (Array.isArray(result?.rows) ? result.rows : []);
  const groups = Array.isArray(result?.groups)
    ? result.groups.map((group: any) => ({
        groupId: String(group.group_id ?? group.groupId ?? ''),
        label: formatGroupLabel(group.label ?? ''),
        count: Number(group.count || 0),
        size: Number(group.size || 0),
        rowIndex: Number(group.row_index ?? group.rowIndex ?? 0),
      }))
    : [];
  return {
    rows,
    groups,
    totalItemCount: Number(result?.totalItemCount ?? result?.total_item_count ?? result?.totalFileCount ?? result?.total_count ?? totalFileCount.value ?? 0),
    totalRowCount: Number(result?.total_row_count ?? result?.totalRowCount ?? rows.length),
    totalSize: Number(result?.total_size ?? result?.totalSize ?? totalFileSize.value ?? 0),
  };
}

function ensureGroupedFileAtIndex(index: number) {
  if (!groupedModeActive.value || isRealFileItem(fileList.value[index])) return true;
  const row = groupedRows.value.find((item: any) =>
    isItemRow(item) && Number(item.file_index) === Number(index)
  );
  const file = row?.file;
  if (!file) return false;

  const fileId = Number(file?.id || 0);
  const existingItem = fileList.value[index];
  fileList.value[index] = {
    ...file,
    isSelected: Boolean(existingItem?.isSelected) || (fileId > 0 && selectedFileIds.has(fileId)),
    rotate: existingItem?.rotate || file.rotate || 0,
    thumbnail: existingItem?.thumbnail || file.thumbnail,
  };
  const groupId = String(row.group_id || '');
  if (groupId && fileId) fileIdToGroupId.set(fileId, groupId);
  if (fileList.value[index]?.isSelected && fileId > 0 && !selectedFileIds.has(fileId)) {
    selectedFileIds.add(fileId);
    applySelectionDelta(fileList.value[index], 1);
  }
  return true;
}

function createGroupHeaderRow(group: any) {
  const groupId = String(group.groupId || '');
  return {
    type: 'group',
    id: `group-row-${groupId}`,
    group_id: groupId,
    label: formatGroupLabel(group.label || ''),
    count: Number(group.count || 0),
    size: Number(group.size || 0),
  };
}

function getGroupedRowIndexForFileIndex(fileIndex: number) {
  if (!groupedModeActive.value || fileIndex < 0) return fileIndex;
  let fileCursor = 0;
  for (const group of groupedTimelineGroups.value) {
    const count = Number(group.count || 0);
    if (fileIndex < fileCursor + count) {
      return Number(group.rowIndex || 0) + 1 + (fileIndex - fileCursor);
    }
    fileCursor += count;
  }
  const row = groupedRows.value.findIndex((item: any) =>
    isItemRow(item) && Number(item.file_index) === Number(fileIndex)
  );
  return row >= 0 ? row : -1;
}

function getGroupedFileIndexForRowIndex(rowIndex: number) {
  if (!groupedModeActive.value || rowIndex < 0) return rowIndex;
  let fileCursor = 0;
  for (const group of groupedTimelineGroups.value) {
    const count = Number(group.count || 0);
    const groupRowIndex = Number(group.rowIndex || 0);
    const firstItemRowIndex = groupRowIndex + 1;
    const nextGroupRowIndex = firstItemRowIndex + count;
    if (rowIndex >= groupRowIndex && rowIndex < nextGroupRowIndex) {
      return count > 0
        ? fileCursor + Math.max(0, rowIndex - firstItemRowIndex)
        : -1;
    }
    fileCursor += count;
  }

  const row = groupedRows.value[rowIndex];
  if (isItemRow(row)) return Number(row.file_index);
  if (isGroupRow(row)) {
    const nextRow = groupedRows.value[rowIndex + 1];
    return isItemRow(nextRow) ? Number(nextRow.file_index) : -1;
  }
  return -1;
}

class CopyIndexError extends Error {}

const showPairUpdateWarning = () => {
  toast.warning(t('file_transfer.pair_update_failed'));
};

const pendingReadXmpIds = ref<number[] | null>(null);
const confirmReadXmp = async () => {
  const ids = pendingReadXmpIds.value;
  pendingReadXmpIds.value = null;
  if (!ids?.length) return;
  const libraryId = libConfig._libraryId;
  try {
    const result = await readXmpMetadata(ids, libraryId);
    if (result.savedIds.length) {
      toast.success(t('menu.file.xmp_read_success', { count: result.savedIds.length }));
      if (libraryId === libConfig._libraryId) {
        const savedIdSet = new Set(result.savedIds.map(Number));
        const loadedById = new Map<number, any>();
        for (const item of fileList.value) {
          if (isRealFileItem(item) && savedIdSet.has(Number(item.id))) {
            loadedById.set(Number(item.id), item);
          }
        }
        const hasImageViewer = Boolean(await WebviewWindow.getByLabel('imageviewer'));
        const viewerSyncIdSet = new Set(hasImageViewer ? getImageViewerSyncIds(result.savedIds).map(Number) : []);
        const fetchIds = Array.from(new Set([...loadedById.keys(), ...viewerSyncIdSet]));
        const refreshedById = new Map<number, any>();
        for (let i = 0; i < fetchIds.length; i += 500) {
          const batch = await getFilesByIds(fetchIds.slice(i, i + 500)).catch(() => null);
          if (Array.isArray(batch)) {
            for (const item of batch) refreshedById.set(Number(item.id), item);
          }
        }
        if (libraryId === libConfig._libraryId) {
          for (const [id, updated] of refreshedById) {
            const loaded = loadedById.get(id);
            if (loaded) Object.assign(loaded, updated);
          }
          const session = imageViewerSession.value;
          if (session.mode === 'compare') {
            for (const sessionFile of session.files) {
              const updated = refreshedById.get(Number(sessionFile?.id));
              if (updated) Object.assign(sessionFile, updated);
            }
          }
          fileInfoRevision.value++;
          libConfig.clearLazySidebarCounts();
          void refreshLibraryTotalCount();
          refreshFileGeometryLayout();
          await tauriEmit('tags-changed');
          for (const id of viewerSyncIdSet) {
            const refreshed = refreshedById.get(id);
            if (refreshed) void syncFileMetaToImageViewer(id, refreshed);
          }
        }
      }
    }
    if (result.failures.length) {
      toast.error(t('menu.file.xmp_read_failed', { count: result.failures.length }) + ': ' + result.failures[0].error);
    } else if (!result.savedIds.length) {
      toast.info(t('menu.file.xmp_read_not_found'));
    }
  } catch (error) {
    toast.error(String(error));
  }
};

const showPairingWarning = (result: any) => {
  if (result && typeof result === 'object' && result.pairingWarning) {
    showPairUpdateWarning();
  }
};

const createBatchPairWarningReporter = () => {
  let warned = false;
  const warnOnce = () => {
    if (warned) return;
    warned = true;
    showPairUpdateWarning();
  };
  return {
    onError: warnOnce,
    onResult: (result: any) => {
      if (result && typeof result === 'object' && result.pairingWarning) {
        warnOnce();
      }
    },
  };
};

async function confirmLargeBatch(count: number) {
  if (count <= LARGE_BATCH_CONFIRM_THRESHOLD) return true;
  return ask(
    t('info_panel.large_batch.content', { count: count.toLocaleString() }),
    {
      title: t('info_panel.large_batch.title'),
      kind: 'warning',
      okLabel: t('info_panel.large_batch.ok'),
      cancelLabel: t('msgbox.cancel'),
    },
  );
}

async function runWithConcurrency<T, R>(
  items: T[],
  worker: (item: T) => Promise<R>,
  concurrency = FILE_OPERATION_CONCURRENCY,
): Promise<PromiseSettledResult<R>[]> {
  const results: PromiseSettledResult<R>[] = new Array(items.length);
  let nextIndex = 0;
  const workerCount = Math.min(Math.max(1, concurrency), items.length);

  await Promise.all(Array.from({ length: workerCount }, async () => {
    while (nextIndex < items.length) {
      const index = nextIndex++;
      try {
        results[index] = { status: 'fulfilled', value: await worker(items[index]) };
      } catch (reason) {
        results[index] = { status: 'rejected', reason };
      }
    }
  }));
  return results;
}

async function runWithKeyedConcurrency<T, R>(
  items: T[],
  getKey: (item: T) => string,
  worker: (item: T) => Promise<R>,
  concurrency = FILE_OPERATION_CONCURRENCY,
  onSettled?: () => void,
): Promise<PromiseSettledResult<R>[]> {
  const groups = new Map<string, Array<{ item: T; index: number }>>();
  items.forEach((item, index) => {
    const key = getKey(item);
    const group = groups.get(key);
    if (group) {
      group.push({ item, index });
    } else {
      groups.set(key, [{ item, index }]);
    }
  });

  const results: PromiseSettledResult<R>[] = new Array(items.length);
  await runWithConcurrency(Array.from(groups.values()), async group => {
    for (const { item, index } of group) {
      try {
        results[index] = { status: 'fulfilled', value: await worker(item) };
      } catch (reason) {
        results[index] = { status: 'rejected', reason };
      } finally {
        onSettled?.();
      }
    }
  }, concurrency);
  return results;
}

// quick view
const showQuickView = ref(false);
const quickViewMediaRef = ref<any>(null);
const previewViewports = ref<{ quick: any; filmstrip: any }>({ quick: null, filmstrip: null });
const infoNavigatorVisible = ref(false);
const infoNavigatorViewport = computed(() => {
  const viewport = showQuickView.value ? previewViewports.value.quick
    : showFilmstripLayout.value ? previewViewports.value.filmstrip : null;
  return viewport && viewport.fileId === activeSelectedFile.value?.id
    && viewport.sourceWidth > 0 && viewport.sourceHeight > 0 ? viewport : null;
});
function navigateInfoPreview(point: { normX: number; normY: number }) {
  getActivePreviewMediaRef()?.navigateImage?.(point);
}

function revealInfoSelection() {
  const index = selectedItemIndex.value;
  if (!isRealFileItem(fileList.value[index]) || !gridViewRef.value) return;
  if (groupedModeActive.value) {
    void scrollToGroupedFile(index);
  } else {
    gridViewRef.value.scrollToItem(index);
  }
}

const quickViewZoomFit = ref(true);
const quickViewHoverLeft = ref(false);
const quickViewHoverRight = ref(false);

function handleQuickViewMouseMove(event: MouseEvent) {
  const target = event.currentTarget as HTMLElement | null;
  if (!target) return;
  const rect = target.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) return;
  const x = event.clientX - rect.left;
  quickViewHoverLeft.value = x >= 0 && x < rect.width * 0.1;
  quickViewHoverRight.value = x <= rect.width && x > rect.width * 0.9;
}

function handleQuickViewMouseLeave() {
  quickViewHoverLeft.value = false;
  quickViewHoverRight.value = false;
}

function getActivePreviewMode(): 'quick-view' | 'filmstrip' | 'none' {
  if (showQuickView.value) return 'quick-view';
  if (isFilmstripView.value) return 'filmstrip';
  return 'none';
}

function getActivePreviewMediaRef() {
  if (showQuickView.value) return quickViewMediaRef.value;
  if (isFilmstripView.value) return filmStripMediaRef.value;
  return null;
}

function getCurrentPreviewImageSrc() {
  const viewer = getActivePreviewMediaRef();
  return viewer?.getCurrentImageSrc?.() || '';
}

function clearPreviewPreloadCache(filePath?: string) {
  const viewer = getActivePreviewMediaRef();
  viewer?.clearPreloadCache?.(filePath);
}

// film strip view
const filmStripMediaRef = ref<any>(null);
const filmStripZoomFit = ref(true);

function closeQuickPreview() {
  showQuickView.value = false;
  stopSlideShow();
}

function closeFilmstripFullScreen() {
  stopSlideShow();
  void filmStripMediaRef.value?.exitPreviewFullScreen();
}

function setPreviewViewBackground(value: number) {
  config.setViewBackground(value);
  void tauriEmit('settings-viewBackground-changed', config.settings.viewBackground);
}

// toolbar state for MediaViewer
const imageScale = ref(1);
const imageMinScale = ref(0);
const imageMaxScale = ref(10);
const isSlideShow = ref(false);

function getNextImagePath(index: number): string {
  const target = activeFileList.value[index + 1];
  return target && !target.isPlaceholder && target.file_type === 1 ? target.file_path : '';
}

// Request ID tracking to prevent race conditions during async content updates
let currentContentRequestId = 0;

const onScale = (event: any) => {
  imageScale.value = event.scale;
  imageMinScale.value = event.minScale;
  imageMaxScale.value = event.maxScale;
};

const videoRef = ref<HTMLVideoElement | null>(null);             // preview video reference

// info panel splitter
const isDraggingInfoPanel = ref(false);
const rightPanelDragStartX = ref(0);
const rightPanelDragStartWidth = ref(0);

// message box
const showRenameMsgbox = ref(false);  // show rename message box
const renamingFileName = ref<{name?: string, ext?: string}>({}); // extract the file name to {name, ext}

const showMoveTo = ref(false);
const moveToDialogHeader = computed(() =>
  formatSelectionDialogHeader(
    t('menu.file.move_to'),
    t,
    selectMode.value ? selectedCount.value : (activeSelectedFile.value ? 1 : 0),
    activeSelectedFile.value?.name,
  ),
);
type FileConflictPolicy = 'skip' | 'keep_both' | 'replace';
const fileConflictDialog = ref({
  show: false,
  name: '',
  destination: '',
  showApplyAll: false,
  allowReplace: true,
});
let fileConflictResolver: ((result: { policy: FileConflictPolicy; applyAll: boolean }) => void) | null = null;
const showTrashMsgbox = ref(false);
type RawPairDeleteScope = 'both' | 'raw' | 'companion';
const rawPairDeleteScope = ref<RawPairDeleteScope>('both');
const fileDeletePlan = shallowRef<FileDeletePlan | null>(null);
const fileDeleteThumbnails = ref<Record<number, string>>({});
const fileDeletePreviewLimit = 5;
const rawPairDeleteCount = computed(() => countRawPairTargets(fileDeletePlan.value));
const singleDeleteCount = computed(() => countSingleTargets(fileDeletePlan.value));
const fileDeleteCount = computed(() => countDeleteTargets(fileDeletePlan.value, rawPairDeleteScope.value));
const fileDeleteSubtitle = computed(() => t(deletePermanently.value
  ? 'msgbox.file_delete.permanent_summary' : 'msgbox.file_delete.trash_summary', fileDeleteCount.value));
const rawPairCompanionFormat = computed(() => getRawPairCompanionFormat(fileDeletePlan.value));
const rawPairDeleteChoices = computed(() => {
  const format = rawPairCompanionFormat.value;
  return [
    { value: 'both', label: t('msgbox.raw_pair_delete.both') },
    { value: 'raw', label: t('msgbox.raw_pair_delete.raw') },
    { value: 'companion', label: format
      ? t('msgbox.raw_pair_delete.format', { format })
      : t('msgbox.raw_pair_delete.companion') },
  ];
});
const isTrashDeleting = ref(false);
const showExternalOpenWarningMsgbox = ref(false);
const showExternalAppsDialog = ref(false);
const pendingExternalOpen = ref<{ paths: string[]; appPath: string } | null>(null);
const deletePermanently = ref(false);
const dedupTrashGroupKey = ref('');
const dedupDeleteFileIds = ref<number[]>([]);
const dedupBulkFileCount = ref(0);
type DedupDeletePreview = { token: string; itemCount: number; fileCount: number; previewFileIds: number[]; bytes: number };
const dedupDeleteSamples = shallowRef<FileDeleteTarget[]>([]);
const dedupDeletePreview = ref<DedupDeletePreview | null>(null);
const deleteConfirmationCount = computed(() => fileDeletePlan.value
  ? fileDeleteCount.value : dedupDeletePreview.value?.fileCount ?? 0);
const deletePreviewFiles = computed(() => fileDeletePlan.value
  ? fileDeletePlan.value.files.slice(0, fileDeletePreviewLimit) : dedupDeleteSamples.value);
const deletePreviewItemCount = computed(() => fileDeletePlan.value?.files.length ?? dedupDeletePreview.value?.itemCount ?? 0);

let dedupDeletePreviewContext: { libraryId: string; scanKey: string } | null = null;
let dedupDeletePreviewRequest = 0;
const dedupPaneRef = ref<InstanceType<typeof DedupPane> | null>(null);
const dedupStatuses = ref<Record<number, 'keep' | 'dup'>>({});
const showCommentMsgbox = ref(false);
const captureEditDialog = ref<{ mode: 'date' | 'gps'; files: any[] } | null>(null);
const metadataFiles = ref<any[]>([]);
const metadataFocus = ref('comments');
const errorMessage = ref('');

// Unsaved changes confirmation
const showUnsavedChangesMsgbox = ref(false);
const pendingAction = ref<(() => void) | null>(null);
const fileInfoRef = ref<any>(null);
const isDedupPanelOpen = computed(() => !selectionPanelOpen.value && config.rightPanel.show && config.rightPanel.mode === 'dedup');
const isInfoPanelOpen = computed(() => !selectionPanelOpen.value && config.rightPanel.show && config.rightPanel.mode === 'info');
const rightPanelContent = computed<'selection' | 'dedup' | 'info' | null>(() => {
  if (selectMode.value && selectionPanelOpen.value) return 'selection';
  if (!config.rightPanel.show) return null;
  return config.rightPanel.mode === 'dedup' ? 'dedup' : 'info';
});
const renderedRightPanelContent = ref(rightPanelContent.value);
watch(rightPanelContent, (content) => {
  if (content) renderedRightPanelContent.value = content;
});

const activeRightPanelWidth = computed(() => Number(config.rightPanel.width || 360));
const shouldShowRightPanel = computed(() => config.rightPanel.show || (selectMode.value && selectionPanelOpen.value));
const rightPanelMounted = ref(shouldShowRightPanel.value);
const rightPanelVisualVisible = ref(shouldShowRightPanel.value);
const rightPanelLayoutVisible = ref(shouldShowRightPanel.value);
let rightPanelAnimationTimer: ReturnType<typeof setTimeout> | null = null;
let rightPanelAnimationVersion = 0;

async function refreshGridLayoutPreservingScroll() {
  const scrollTop = gridViewRef.value?.getScrollTop();
  gridViewRef.value?.refreshLayout?.();
  await nextTick();
  if (scrollTop !== undefined) gridViewRef.value?.scrollToPosition?.(scrollTop);
}

async function commitRightPanelLayout(visible: boolean) {
  rightPanelLayoutVisible.value = visible;
  await nextTick();
  await refreshGridLayoutPreservingScroll();
}

function clearRightPanelAnimationTimer() {
  if (rightPanelAnimationTimer) {
    clearTimeout(rightPanelAnimationTimer);
    rightPanelAnimationTimer = null;
  }
}

watch(shouldShowRightPanel, async (visible) => {
  clearRightPanelAnimationTimer();
  const animationVersion = ++rightPanelAnimationVersion;

  if (visible) {
    rightPanelMounted.value = true;
    rightPanelLayoutVisible.value = true;
    await nextTick();
    if (animationVersion !== rightPanelAnimationVersion) return;
    rightPanelVisualVisible.value = true;
    requestAnimationFrame(() => {
      requestAnimationFrame(() => {
        if (animationVersion === rightPanelAnimationVersion) {
          void refreshGridLayoutPreservingScroll();
        }
      });
    });
    return;
  }

  rightPanelVisualVisible.value = false;
  rightPanelAnimationTimer = setTimeout(() => {
    if (animationVersion !== rightPanelAnimationVersion) return;
    rightPanelAnimationTimer = null;
    void commitRightPanelLayout(false).then(() => {
      if (animationVersion !== rightPanelAnimationVersion) return;
      rightPanelMounted.value = false;
    });
  }, PANEL_ANIMATION_MS);
});

function getRightPanelMaxWidth() {
  const mainWindowWidth = window.innerWidth;
  return Math.max(RIGHT_PANEL_MIN_WIDTH, Math.floor(mainWindowWidth / 3));
}

function clampRightPanelWidth(width: number) {
  return Math.round(Math.min(Math.max(width, RIGHT_PANEL_MIN_WIDTH), getRightPanelMaxWidth()));
}

function migrateRightPanelWidthToPixels() {
  if (!contentViewDiv.value) return;
  const layoutWidth = contentViewDiv.value.clientWidth;
  if (layoutWidth <= 0) return;

  const rawWidth = Number(config.rightPanel.width || 0);
  if (rawWidth <= 0) {
    config.rightPanel.width = clampRightPanelWidth(layoutWidth * 0.3);
    return;
  }

  // Backward compatibility: old config persisted width in percent (20-80).
  if (rawWidth <= 100) {
    config.rightPanel.width = clampRightPanelWidth((rawWidth / 100) * layoutWidth);
    return;
  }

  config.rightPanel.width = clampRightPanelWidth(rawWidth);
}

function handleWindowResize() {
  config.rightPanel.width = clampRightPanelWidth(Number(config.rightPanel.width || 360));
}

const confirmSave = async () => {
  showUnsavedChangesMsgbox.value = false;
  if (fileInfoRef.value) {
    const success = await fileInfoRef.value.quickSave();
    if (success && pendingAction.value) {
      pendingAction.value();
      pendingAction.value = null;
    }
  }
};

const confirmDiscard = () => {
  showUnsavedChangesMsgbox.value = false;
  // Clear active adjustments in store to "discard" the changes
  uiStore.clearActiveAdjustments();
  if (pendingAction.value) {
    pendingAction.value();
    pendingAction.value = null;
  }
};

const cancelDiscard = () => {
  showUnsavedChangesMsgbox.value = false;
  pendingAction.value = null;
};

// Check if current file has unsaved changes
const hasUnsavedChanges = computed(() => {
  if (!isInfoPanelOpen.value) return false;
  const currentFile = activeSelectedFile.value;
  return uiStore.hasActiveChanges(currentFile);
});

const checkUnsavedChanges = (action: () => void) => {
  if (hasUnsavedChanges.value) {
    pendingAction.value = action;
    showUnsavedChangesMsgbox.value = true;
  } else {
    action();
  }
};

// Open a temporary view filtered by the clicked metadata (camera/lens/location).
// Like "find related photos", the back button returns to the previous view.
function enterMetadataTempView(
  mode: 'camera' | 'lens' | 'location' | 'tag',
  title: string,
  params: Record<string, any>,
) {
  if (tempViewMode.value === 'none') {
    backupState.value = createViewBackup();
  }
  invalidateThumbnailRequests();
  tempViewMode.value = mode;
  showQuickView.value = false;
  contentTitle.value = title;
  const requestId = ++currentContentRequestId;
  showLoadingContent(requestId);
  scrollPosition.value = 0;
  selectedItemIndex.value = 0;
  if (gridViewRef.value) {
    gridViewRef.value.scrollToPosition(0);
  }
  getFileList(params, requestId);
}

function handleNavigateMetadata(payload: { type: string; [key: string]: any }) {
  switch (payload?.type) {
    case 'tag': {
      const tagId = Number(payload.tagId);
      if (tagId > 0) {
        activeTagBreadcrumbs.value = [];
        enterMetadataTempView('tag', formatTagBreadcrumb(payload.name || ''), { tagId, searchFileType: 0 });
        const requestId = currentContentRequestId;
        void getAllTags(0).then(allTags => {
          if (requestId !== currentContentRequestId || tempViewMode.value !== 'tag' || !Array.isArray(allTags)) return;
          const chain = tagBreadcrumbChain(allTags, tagId);
          if (!chain.length) return;
          activeTagBreadcrumbs.value = chain.map(tag => ({ id: tag.id, name: tag.name }));
          contentTitle.value = chain.map(tag => tag.name).join(' > ');
        });
      }
      break;
    }
    case 'camera': {
      const make = payload.make || '';
      const model = payload.model || '';
      enterMetadataTempView('camera', [make, model].filter(Boolean).join(' '), {
        make, model, searchFileType: 0,
      });
      break;
    }
    case 'lens': {
      enterMetadataTempView('lens', payload.lensModel || payload.lensMake || '', {
        lensMake: payload.lensMake || '', lensModel: payload.lensModel || '', searchFileType: 0,
      });
      break;
    }
    case 'location': {
      const cc = payload.cc ? String(payload.cc).trim().toUpperCase() : null;
      const admin1 = String(payload.admin1 || '').trim();
      const name = String(payload.name || '').trim();
      const depth = Number(payload.depth || (name ? 3 : admin1 ? 2 : 1));
      const target = {
        geo_cc: cc,
        geo_admin1: depth >= 2 ? admin1 : '',
        geo_name: depth >= 3 ? name : '',
      };
      const title = formatLocationBreadcrumb(target, locale.value) || localeMsg.value.search.unknown_location;
      if (
        tempViewMode.value === 'location'
        && currentQueryParams.value.locationDepth === depth
        && (currentQueryParams.value.locationCc ?? null) === cc
        && (currentQueryParams.value.locationAdmin1 || '') === target.geo_admin1
        && (currentQueryParams.value.locationName || '') === target.geo_name
      ) {
        return;
      }
      enterMetadataTempView('location', title, {
        locationDepth: depth,
        locationCc: cc,
        locationAdmin1: target.geo_admin1,
        locationName: target.geo_name,
        searchFileType: 0,
      });
      break;
    }
  }
}

async function removeFileFromCurrentCollection(index: number) {
  const file = fileList.value[index];
  if (!file || !currentCollectionId.value) return;
  await removeFilesFromCollection(currentCollectionId.value, [file.id]);
  if (groupedModeActive.value || currentQuerySource.value === 'search') {
    await updateContent(true);
  } else {
    fileList.value.splice(index, 1);
    totalFileCount.value = fileList.value.length;
    totalFileSize.value -= getMediaItemSize(file);
    if (selectedItemIndex.value >= fileList.value.length) {
      selectedItemIndex.value = fileList.value.length - 1;
    }
  }
  void tauriEmit('collection-files-dropped', { collectionId: currentCollectionId.value });
  toast.success(t('collection.removed_toast', { count: 1 }));
}

async function removeSelectedFromCollection() {
  if (!selectMode.value || selectedCount.value === 0 || !currentCollectionId.value) return;
  const libraryId = libConfig._libraryId;
  const collectionId = currentCollectionId.value;
  const selectedItems = await getActionableSelectedItemsForAction();
  if (!selectedItems || libConfig._libraryId !== libraryId || currentCollectionId.value !== collectionId) return;
  const fileIds = selectedItems.map((item: any) => Number(item.id)).filter((id: number) => id > 0);
  if (fileIds.length === 0) return;
  await removeFilesFromCollection(collectionId, fileIds);
  if (libConfig._libraryId !== libraryId || currentCollectionId.value !== collectionId) return;
  const removedIdSet = new Set(fileIds);
  for (const id of removedIdSet) selectedFileIds.delete(id);
  if (groupedModeActive.value || currentQuerySource.value === 'search' || !removeDeletedRows(removedIdSet)) {
    await updateContent(true);
  }
  void tauriEmit('collection-files-dropped', { collectionId });
  toast.success(t('collection.removed_toast', { count: fileIds.length }));
}

const openFileDeletion = async (action: 'preference' | 'trash' | 'permanent' = 'preference') => {
  if (showTrashMsgbox.value || isTrashDeleting.value || currentOriginalsUnavailable()) return;
  const preview = ++dedupDeletePreviewRequest;
  const libraryId = libConfig._libraryId;
  const requestId = currentContentRequestId;
  const multiple = selectMode.value;
  const files = multiple
    ? await getActionableSelectedItemsForAction()
    : [activeSelectedFile.value].filter(isRealFileItem);
  if (!files?.length || preview !== dedupDeletePreviewRequest || libraryId !== libConfig._libraryId
    || requestId !== currentContentRequestId || pendingScopeSelectionChange || contentQueryRefreshPending
    || multiple !== selectMode.value || (multiple && selectedFileIds.size > 0
      && (files.length !== selectedFileIds.size || files.some(file => !selectedFileIds.has(Number(file.id)))))) {
    if (preview === dedupDeletePreviewRequest && libraryId === libConfig._libraryId) {
      toast.warning(t('info_panel.selection_load_failed'));
    }
    return;
  }
  const plan = {
    libraryId,
    requestId,
    files: buildFileDeleteTargets(files, Boolean(config.settings.groupRawJpegPairs)),
  };
  rawPairDeleteScope.value = 'both';
  deletePermanently.value = action === 'permanent' || (action === 'preference' && config.settings.fileDeleteBehavior === 'permanent');
  const proceed = () => {
    if (shouldConfirmDelete(plan, deletePermanently.value)) {
      showFileDeleteConfirmation(plan);
      return;
    }
    isTrashDeleting.value = true;
    void executeFileDeletion(plan).finally(() => { isTrashDeleting.value = false; });
  };
  if (hasUnsavedChanges.value) {
    pendingAction.value = proceed;
    showUnsavedChangesMsgbox.value = true;
    return;
  }
  proceed();
};

function showFileDeleteConfirmation(plan: NonNullable<typeof fileDeletePlan.value>) {
  fileDeletePlan.value = plan;
  fileDeleteThumbnails.value = {};
  showTrashMsgbox.value = true;
  loadDeleteThumbnails(plan.files.slice(0, fileDeletePreviewLimit),
    () => fileDeletePlan.value === plan && plan.libraryId === libConfig._libraryId);
}

function loadDeleteThumbnails(files: FileDeleteTarget[], isCurrent: () => boolean) {
  for (const file of files) {
    if (file.thumbnail && file.thumbnail !== thumbnailPlaceholder) continue;
    void getFileThumbById(file.id, config.settings.thumbnailSize).then(thumb => {
      if (!isCurrent() || !thumb) return;
      const thumbnail = getThumbnailDataUrl(thumb, thumbnailPlaceholder, false, config.settings.thumbnailSize);
      fileDeleteThumbnails.value[file.id] = thumbnail;
    });
  }
}

const openDedupTrashMsgbox = async (groupKey: string, fileIds: number[] = []) => {
  if (showTrashMsgbox.value || isTrashDeleting.value) return;
  const requestId = ++dedupDeletePreviewRequest;
  const libraryId = libConfig._libraryId;
  const scanKey = similarScanKey.value;
  const deleteAll = groupKey === 'all';
  const similarGroupId = groupKey.startsWith('similar:') ? Number(groupKey.slice('similar:'.length)) : null;
  const isCurrent = () => requestId === dedupDeletePreviewRequest
    && libraryId === libConfig._libraryId
    && scanKey === similarScanKey.value
    && isDedupPanelOpen.value;
  try {
    const result = await dedupDelete({
      fileIds: deleteAll ? null : fileIds, deleteAll, similarGroupId, preview: true,
    });
    if (!isCurrent()) return;
    const preview = result?.preview;
    if (!preview?.itemCount) {
      toast.warning(localeMsg.value.info_panel.dedup.no_removable_files);
      return;
    }
    dedupDeletePreviewContext = { libraryId, scanKey };
    dedupDeletePreview.value = preview;
    dedupBulkFileCount.value = deleteAll ? preview.itemCount : 0;
    dedupTrashGroupKey.value = groupKey;
    dedupDeleteFileIds.value = fileIds;
    deletePermanently.value = config.settings.fileDeleteBehavior === 'permanent';
    if (!deletePermanently.value && !deleteAll && preview.fileCount === 1) {
      await handleTrashMsgboxOk();
      return;
    }
    showTrashMsgbox.value = true;
    fileDeleteThumbnails.value = {};
    const samples = await getFilesByIds(preview.previewFileIds);
    if (!isCurrent() || !showTrashMsgbox.value || !Array.isArray(samples)) return;
    const byId = new Map(samples.map(file => [Number(file.id), file]));
    dedupDeleteSamples.value = preview.previewFileIds.flatMap((id: number) => {
      const file = byId.get(id);
      if (!file) return [];
      return [{ id, name: file.name, file_path: file.file_path, thumbnail: file.thumbnail,
        rawPair: Boolean(config.settings.groupRawJpegPairs && file.media_subtype === 'raw_jpeg_pair') }];
    });
    loadDeleteThumbnails(dedupDeleteSamples.value, () => isCurrent() && showTrashMsgbox.value);
  } catch (error) {
    if (!isCurrent()) return;
    console.error('Failed to preview dedup deletion:', error);
    toast.error(t('info_panel.selection_load_failed'));
  }
};

const closeTrashMsgbox = () => {
  dedupDeletePreviewRequest++;
  dedupDeletePreviewContext = null;
  dedupDeletePreview.value = null;
  dedupDeleteSamples.value = [];
  showTrashMsgbox.value = false;
  fileDeletePlan.value = null;
  dedupTrashGroupKey.value = '';
  dedupDeleteFileIds.value = [];
  dedupBulkFileCount.value = 0;
};

const isDedupBulkTrash = computed(() => dedupBulkFileCount.value > 0);
const isDedupTrash = computed(() => dedupDeleteFileIds.value.length > 0 || isDedupBulkTrash.value);

const trashMsgboxMessage = computed(() => {
  const preview = dedupDeletePreview.value;
  if (!preview) return '';
  const action = deletePermanently.value ? 'permanent_delete' : 'move_to_trash';
  const message = t(`msgbox.${action}.${isDedupBulkTrash.value ? 'removable_files_content' : 'files_content'}`,
    { count: preview.itemCount.toLocaleString() });
  return preview.bytes > 0
    ? `${message}\n${t('info_panel.dedup.reclaimable_size')}: ${formatFileSize(preview.bytes)}`
    : message;
});

// tagging dialog
const showTaggingDialog = ref(false);
const fileIdsToTag = ref<number[]>([]);
const showAddToCollectionDialog = ref(false);
const fileIdsToAddToCollection = ref<number[]>([]);

// grid view
const gridScrollContainerRef = ref<HTMLElement | null>(null);
const gridViewRef = ref<any>(null);

const scrollPosition = ref(0);    // scrollbar position (item index)
const timelineScrollActivity = ref(0);

const containerHeight = ref(0);   // container height
const containerWidth = ref(0);    // container width
const layoutContentHeight = ref(0); // reported content height from GridView
const layoutVersion = ref(0);     // version to force layout update
let layoutRefreshTimer: ReturnType<typeof setTimeout> | null = null;
const isGeometryGridStyle = computed(() => config.settings.grid.style === 2 || config.settings.grid.style === 3);
const usesGeometryNavigation = computed(() =>
  (groupedModeActive.value && !isFilmstripView.value) ||
  config.settings.grid.style === 2 ||
  (!isFilmstripView.value && config.settings.grid.style === 3)
);

function refreshFileGeometryLayout() {
  if (isGeometryGridStyle.value) layoutVersion.value++;
}
function scheduleLayoutRefresh() {
  if (!isGeometryGridStyle.value) return;
  if (layoutRefreshTimer) return;
  layoutRefreshTimer = setTimeout(() => {
    layoutVersion.value++;
    layoutRefreshTimer = null;
  }, 120);
}
const gap = 8;                    // Gap between items (must match GridView)
const gridSpacingPixels = computed(() => isFilmstripView.value ? 0
  : thumbnailSpacing(config.settings.grid.spacing, config.settings.scale).pixels);
const filmstripPadding = computed(() => thumbnailSpacing(config.settings.grid.spacing, config.settings.scale).pixels);
const cardMetrics = computed(() => cardItemMetrics(config.settings.scale,
  config.settings.grid.labelPrimary > 0, config.settings.grid.labelSecondary > 0, config.settings.grid.spacing));
const gridSizeProfile = computed(() => thumbnailProfile(config.settings.thumbnailSize));
const gridSize = computed(() =>
  gridSizeFromPosition(config.settings.grid.sizePosition, config.settings.thumbnailSize),
);
const gridSizePosition = computed({
  get: () => Math.round(normalizeGridSizePosition(config.settings.grid.sizePosition) * 100),
  set: (value) => {
    config.settings.grid.sizePosition = normalizeGridSizePosition(Number(value) / 100);
  },
});

function setGridSize(value: unknown) {
  const profile = gridSizeProfile.value;
  const size = Math.min(profile.maxGridSize, Math.max(profile.minGridSize, Number(value) || profile.minGridSize));
  config.settings.grid.sizePosition = gridSizePositionFromGridSize(size, config.settings.thumbnailSize);
}

const itemWidth = computed(() => {
  if (config.settings.grid.style === 0) {
    return gridSize.value + cardMetrics.value.frame + gridSpacingPixels.value;
  } else if (config.settings.grid.style === 1) {
    return gridSize.value + gridSpacingPixels.value;
  } else if (isGeometryGridStyle.value) {
    return gridSize.value; // Approximation for geometry layouts
  }
  return 0;
});

const itemSize = computed(() => {
  if (config.settings.grid.style === 0) {
    return gridSize.value + cardMetrics.value.frame + cardMetrics.value.labelHeight + gridSpacingPixels.value;
  } else if (config.settings.grid.style === 1) {
    return itemWidth.value + gap / 2;
  } else if (isGeometryGridStyle.value) {
    return gridSize.value;
  }
  return 0;
});

const columnCount = computed(() => {
  if (containerWidth.value <= 0 || itemWidth.value <= 0) return 4;
  return Math.max(1, Math.floor((containerWidth.value - 2 * gridSpacingPixels.value) / itemWidth.value));
});

const visibleItemCount = computed(() => {
  // The scroller is inset from the outer container by GridView's padding, so
  // prefer its rendered client height (falls back before the grid mounts).
  const height = gridViewRef.value?.getScrollMetrics?.()?.clientHeight || containerHeight.value;
  if (height <= 0 || itemSize.value <= 0) return 20;
  const rows = Math.floor(height / itemSize.value);
  return rows * columnCount.value;
});

const timelineData = ref<any[]>([]);  // timeline markers for scrollbar
const groupTimelineData = computed(() => {
  if (!groupedModeActive.value) return [];
  if (groupedTimelineGroups.value.length > 0) {
    return groupedTimelineGroups.value.map((group: any) => ({
      label: group.label || '',
      position: Number(group.rowIndex || 0),
    }));
  }
  return groupedRows.value
    .map((row: any, index: number) => isGroupRow(row) && !row.isPlaceholder
      ? {
          label: row.label || '',
          position: index,
        }
      : null)
    .filter(Boolean);
});
const scrollbarTotal = computed(() => groupedModeActive.value ? totalRowCount.value : totalFileCount.value);
const scrollbarPageSize = computed(() => Math.max(1, Math.min(visibleItemCount.value, scrollbarTotal.value || visibleItemCount.value)));
const scrollbarMarkers = computed(() => {
  if (groupedModeActive.value) return groupTimelineData.value;
  if (isSearchLikeView.value) return [];
  return timelineData.value;
});
const scrollbarSelectedIndex = computed(() => (
  groupedModeActive.value
    ? getGroupedRowIndexForFileIndex(selectedItemIndex.value)
    : selectedItemIndex.value
));

const toast = useToast();
const shortcutPlatform: ShortcutPlatform = isMac ? 'mac' : (isLinux ? 'linux' : 'windows');
const pendingFolderSyncs = new Map<string, { result: Promise<any>; firstBatch: Promise<boolean> }>();
type FolderScanProgress = { libraryId: string; albumId: number; path: string; current: number; total: number; running: boolean };
const folderScans = ref(new Map<string, FolderScanProgress>());
const activityStore = useActivityStore();
let unlistenFolderScanProgress: (() => void) | undefined;
const pendingFolderSyncRequest = ref<number | null>(null);
let lastSyncedAlbumFolder = '';
const shortcut = (actionId: ShortcutActionId) => getShortcutLabel(actionId, shortcutPlatform);
const ratingActions: Array<{ actionId: ShortcutActionId; rating: number }> = [
  { actionId: 'meta.rating.clear', rating: 0 },
  { actionId: 'meta.rating.one', rating: 1 },
  { actionId: 'meta.rating.two', rating: 2 },
  { actionId: 'meta.rating.three', rating: 3 },
  { actionId: 'meta.rating.four', rating: 4 },
  { actionId: 'meta.rating.five', rating: 5 },
];
const cullingActions: Array<{ actionId: ShortcutActionId; cullingFlag: number }> = [
  { actionId: 'meta.culling.pick', cullingFlag: 1 },
  { actionId: 'meta.culling.reject', cullingFlag: 2 },
  { actionId: 'meta.culling.unreviewed', cullingFlag: 0 },
];

function getMatchedRating(event: KeyboardEvent) {
  const match = ratingActions.find(({ actionId }) => matchesShortcut(actionId, event, shortcutPlatform));
  return match ? match.rating : null;
}

function getMatchedCulling(event: KeyboardEvent) {
  const match = cullingActions.find(({ actionId }) => matchesShortcut(actionId, event, shortcutPlatform));
  return match ? match.cullingFlag : null;
}

function getMatchedViewBackground(event: KeyboardEvent): number | null {
  const match = VIEW_BACKGROUND_SHORTCUTS.find(({ actionId }) => matchesShortcut(actionId, event, shortcutPlatform));
  return match?.value ?? null;
}

// Drag-drop file import
const isDragOver = ref(false);
const dragOverCount = ref(0);
const showDropWarning = ref(false);
const isContentInternalDrag = ref(false);
const draggedFileIds = ref(new Set<number>());
const isPastingClipboard = ref(false);
const acceptDrops = computed(() =>
  tempViewMode.value === 'none'
  && config.main.sidebarIndex === SIDEBAR.ALBUM
  && libConfig.album.id > 0
);

// DOM drop handler references (Windows/Linux — for cleanup in onBeforeUnmount)
let domDragEnter: ((e: DragEvent) => void) | null = null;
let domDragLeave: ((e: DragEvent) => void) | null = null;
let domDragOver: ((e: DragEvent) => void) | null = null;
let domDragEnd: ((e: DragEvent) => void) | null = null;
let domDrop: ((e: DragEvent) => void) | null = null;
let dragGhost: HTMLElement | null = null;
let dragGhostAction: HTMLElement | null = null;
let pointerDropTarget: HTMLElement | null = null;
let nativeDragFiles: Promise<any[] | null> | null = null;
let nativeDragPreview: number[] = [];
let pointerDragUsesSelection = false;
let pointerDragFiles: Array<{
  id: number;
  file_path: string;
  folder_id: number;
  album_id: number;
  size?: number;
}> | null = null;
let dragGhostHotspotX = 0;
let dragGhostHotspotY = 0;

function hasExternalDomDrop(event: DragEvent) {
  if (isNativeFileDragActive()) return false;
  return hasExternalDragIntent(event)
    || getExternalDropUris(event.dataTransfer).some(uri => fileUrlToPath(uri) || /^https?:\/\//.test(uri));
}

function hasExternalDragIntent(event: DragEvent) {
  if (isContentInternalDrag.value || isNativeFileDragActive()) return false;
  return hasExternalDropIntent(event.dataTransfer);
}

watch(externalDragKind, kind => {
  if (kind !== 'files') clearDropOverlay();
});

function clearDropOverlay() {
  dragOverCount.value = 0;
  isDragOver.value = false;
}

function isInternalReorderActive() {
  return uiStore.isInputActive('ManageLibraries')
    || uiStore.isInputActive('AlbumListDrag')
    || uiStore.isInputActive('CollectionTrayDrag');
}

async function resolveAlbumImportDestination(albumId: number, folderPath?: string) {
  if (albumId <= 0) return null;
  const album = await getAlbum(albumId);
  const destinationPath = folderPath || album?.path;
  if (!destinationPath) return null;

  const folder = await selectFolder(albumId, destinationPath);
  return folder?.id
    ? { albumId, folderId: Number(folder.id), folderPath: String(folder.path) }
    : null;
}

async function resolveCurrentAlbumImportDestination() {
  const albumId = Number(libConfig.album.id || 0);
  if (config.main.sidebarIndex !== SIDEBAR.ALBUM || albumId <= 0) return null;

  const folderPath = !libConfig.album.selected && libConfig.album.folderPath
    ? libConfig.album.folderPath
    : undefined;
  return resolveAlbumImportDestination(albumId, folderPath);
}

async function importDroppedFiles(filePaths: string[], folderId: number, folderPath: string) {
  const paths = [...new Set(filePaths)];
  if (!paths.length) return 0;
  try {
    const errors = await importFiles(paths, folderId, folderPath, libConfig._libraryId);
    return Math.max(0, paths.length - errors.length);
  } catch (error) {
    console.error('Failed to import dropped files:', error);
    return 0;
  }
}

async function refreshImportedFiles(albumId: number, folderPath: string) {
  await refreshFolderSidebarCounts([folderPath]);
  await refreshAffectedAlbums([albumId]);
  await refreshLibraryTotalCount();
  await updateContent();
}

let fileImportDisposed = false;
const isImportingFiles = ref(false);
const fileImportVisible = ref(false);
const isFileActionBusy = ref(false);
const fileTransferProgress = ref({ copy: false, target: '', processed: 0, total: 0, visible: false });
let fileTransferTimer: ReturnType<typeof setTimeout> | undefined;
watch(() => isFileActionBusy.value && !fileConflictDialog.value.show, active => {
  if (active) uiStore.pushInputHandler('FileTransferProgress');
  else uiStore.removeInputHandler('FileTransferProgress');
}, { flush: 'sync' });
onBeforeUnmount(() => {
  clearTimeout(fileTransferTimer);
  uiStore.removeInputHandler('FileTransferProgress');
});

async function withFileTransferAction(action: () => Promise<void>) {
  if (isFileActionBusy.value) return;
  isFileActionBusy.value = true;
  try {
    await action();
  } finally {
    isFileActionBusy.value = false;
  }
}

async function withFileTransferProgress<T>(
  copy: boolean, target: string, total: number, action: (advance: () => void) => Promise<T>,
): Promise<T> {
  fileTransferProgress.value = { copy, target, processed: 0, total, visible: false };
  // Use the reactive proxy when updating progress after asynchronous work.
  const state = fileTransferProgress.value;
  const timer = fileTransferTimer = setTimeout(() => { state.visible = total > 0; }, 700);
  try {
    return await action(() => { state.processed++; });
  } finally {
    clearTimeout(timer);
    if (fileTransferTimer === timer) fileTransferTimer = undefined;
    state.visible = false;
    state.total = 0;
  }
}

const fileImportTarget = ref('');
const fileImportProcessed = ref(0);
const fileImportTotal = ref(0);
const fileImportSuccess = ref(0);
const fileImportErrors = ref<string[]>([]);

async function importFilesToFolder(target: { albumId: number; folderPath: string }) {
  if (isImportingFiles.value) return;
  const libraryId = libConfig._libraryId;
  const isCurrent = () => !fileImportDisposed && libConfig._libraryId === libraryId;
  isImportingFiles.value = true;
  let progressTimer: ReturnType<typeof setTimeout> | undefined;
  try {
    const formats = await getSupportedFormatExtensions();
    const extensions = [...formats.image, ...formats.raw, ...formats.video];
    if (!extensions.length) throw new Error(t('import_files.formats_failed'));
    const selected = await openDialog({
      title: t('import_files.title'),
      multiple: true,
      directory: false,
      filters: [{ name: t('import_files.media'), extensions }],
    });
    if (!isCurrent() || !selected || (Array.isArray(selected) && !selected.length)) return;
    const paths = [...new Set(Array.isArray(selected) ? selected : [selected])];
    if (!await isDirectoryAccessible(target.folderPath)) throw new Error(t('import_files.destination_unavailable'));
    const destination = await resolveAlbumImportDestination(target.albumId, target.folderPath);
    if (!isCurrent()) return;
    if (!destination) throw new Error(t('import_files.destination_unavailable'));
    fileImportTarget.value = destination.folderPath;
    fileImportProcessed.value = 0;
    fileImportTotal.value = paths.length;
    fileImportSuccess.value = 0;
    fileImportErrors.value = [];
    fileImportVisible.value = false;
    progressTimer = setTimeout(() => { fileImportVisible.value = true; }, 700);
    const errors = await importFiles(paths, destination.folderId, destination.folderPath, libraryId, (processed: number) => {
      if (isCurrent()) fileImportProcessed.value = processed;
    });
    clearTimeout(progressTimer);
    if (!isCurrent()) return;
    fileImportProcessed.value = paths.length;
    fileImportErrors.value = errors.map(([path, error]: [string, string]) => `${path}\n${error}`);
    fileImportSuccess.value = paths.length - errors.length;
    if (fileImportSuccess.value > 0) {
      await refreshFolderSidebarCounts([destination.folderPath]);
      if (!isCurrent()) return;
      await refreshAffectedAlbums([destination.albumId], true);
      if (!isCurrent()) return;
      await refreshLibraryTotalCount();
      if (!isCurrent()) return;
      await refreshImportedAlbumContent(destination.albumId);
    }
    if (!isCurrent()) return;
    fileImportVisible.value = fileImportErrors.value.length > 0;
    if (fileImportErrors.value.length) {
      toast.warning(t('import_files.summary', { imported: fileImportSuccess.value, failed: fileImportErrors.value.length }));
    } else {
      toast.success(t('msgbox.drop_import.success', { count: fileImportSuccess.value }));
    }
  } catch (error) {
    if (isCurrent()) {
      fileImportVisible.value = false;
      toast.error(String(error));
    }
  } finally {
    clearTimeout(progressTimer);
    isImportingFiles.value = false;
  }
}

async function pasteClipboardImage(target?: { albumId: number; folderPath?: string }) {
  if (isPastingClipboard.value) return;
  if (!target && !acceptDrops.value) {
    showDropWarning.value = true;
    return;
  }

  isPastingClipboard.value = true;
  let destination: Awaited<ReturnType<typeof resolveAlbumImportDestination>> = null;
  try {
    destination = target
      ? await resolveAlbumImportDestination(Number(target.albumId || 0), target.folderPath)
      : await resolveCurrentAlbumImportDestination();
    if (!destination || !await isDirectoryAccessible(destination.folderPath)) {
      toast.warning(t('import_files.destination_unavailable'));
      return;
    }

    const files = await importClipboard(destination.folderId, destination.folderPath);
    if (files.length === 0) {
      toast.warning(t('msgbox.drop_import.no_clipboard_image'));
      return;
    }
    await refreshImportedFiles(destination.albumId, destination.folderPath);
    toast.success(t('msgbox.drop_import.success', { count: files.length }));
  } catch (error) {
    console.error('Failed to import clipboard image:', error);
    if (!destination || !await isDirectoryAccessible(destination.folderPath)) {
      toast.warning(t('import_files.destination_unavailable'));
    } else {
      if (String(error).startsWith('clipboard_pair_failed:')) {
        await refreshImportedFiles(destination.albumId, destination.folderPath)
          .catch(refreshError => console.error('Failed to refresh pasted files:', refreshError));
      }
      toast.error(t('import_files.copy_failed'));
    }
  } finally {
    isPastingClipboard.value = false;
  }
}

function removeDragGhost() {
  if (dragGhostAction?.firstElementChild) {
    render(null, dragGhostAction.firstElementChild as HTMLElement);
  }
  dragGhost?.remove();
  dragGhost = null;
  dragGhostAction = null;
  setPointerDropTarget(null);
  document.removeEventListener('pointermove', updateContentDragPosition);
  document.documentElement.removeEventListener('mouseleave', onContentWindowLeave);
  document.removeEventListener('keydown', updateDragGhostModifier);
  document.removeEventListener('keyup', updateDragGhostModifier);
}

function setPointerDropTarget(target: HTMLElement | null) {
  if (pointerDropTarget === target) return;
  pointerDropTarget?.classList.remove('!bg-primary/10', '!border-primary/60');
  pointerDropTarget = target;
  pointerDropTarget?.classList.add('!bg-primary/10', '!border-primary/60');
}

function isCopyDragModifier(event: Pick<MouseEvent, 'altKey' | 'ctrlKey'>) {
  return isMac ? event.altKey : event.ctrlKey;
}

function updateDragGhostAction(event: Pick<MouseEvent, 'altKey' | 'ctrlKey'>) {
  if (!dragGhostAction) return;
  const copy = isCopyDragModifier(event);
  const showLabel = !!pointerDropTarget;
  const isCollectionDropTarget = !!pointerDropTarget?.dataset.collectionDropId || pointerDropTarget?.dataset.collectionDropNew === 'true';
  const icon = dragGhostAction.firstElementChild as HTMLElement | null;
  const label = dragGhostAction.lastElementChild as HTMLElement | null;
  if (icon) {
    render(createVNode(isCollectionDropTarget || (showLabel && copy) ? IconAdd : IconPrev, {
      class: 'w-4 h-4',
    }), icon);
  }
  if (label) {
    label.textContent = showLabel
      ? (isCollectionDropTarget
        ? t('collection.drop_action')
        : copy
        ? t('info_panel.drag_action.copy')
        : t('info_panel.drag_action.move'))
      : '';
    label.style.display = showLabel ? 'inline' : 'none';
  }
  dragGhostAction.style.padding = showLabel ? '0 9px 0 6px' : '0 5px';
  dragGhostAction.style.gap = showLabel ? '5px' : '0';
  dragGhostAction.style.background = showLabel && (copy || isCollectionDropTarget)
    ? 'var(--color-success)'
    : 'color-mix(in oklab, var(--color-base-300) 94%, transparent)';
  dragGhostAction.style.color = showLabel && (copy || isCollectionDropTarget)
    ? 'var(--color-success-content)'
    : 'var(--color-base-content)';
}

function updateDragGhostModifier(event: KeyboardEvent) {
  updateDragGhostAction(event);
}

function sanitizeDragGhostClone(element: HTMLElement) {
  const clone = element.cloneNode(true) as HTMLElement;
  clone.removeAttribute('id');
  clone.querySelectorAll('[id]').forEach(child => child.removeAttribute('id'));
  clone.querySelectorAll('button, input, [role="button"]').forEach(child => child.remove());
  clone.querySelectorAll('video').forEach(video => {
    video.muted = true;
    video.defaultMuted = true;
    video.volume = 0;
    video.pause();
    video.removeAttribute('autoplay');
  });
  clone.style.pointerEvents = 'none';
  clone.style.margin = '0';
  clone.style.width = `${element.getBoundingClientRect().width}px`;
  clone.style.height = `${element.getBoundingClientRect().height}px`;
  return clone;
}

function createDragGhost(
  draggedElement: HTMLElement,
  draggedFile: any,
  files: any[],
  fileCount = files.length,
  hotspot = { xRatio: 0.5, yRatio: 0.5 },
) {
  removeDragGhost();

  const firstFile = files[0] || draggedFile;
  const firstIndex = fileList.value.findIndex(file => Number(file?.id) === Number(firstFile?.id));
  const renderedFirst = firstIndex >= 0
    ? document.getElementById(`item-${firstIndex}`)
    : null;
  const sourceElement = renderedFirst || draggedElement;
  const front = sanitizeDragGhostClone(sourceElement);

  if (!renderedFirst && firstFile?.thumbnail) {
    const image = front.querySelector('img');
    if (image) image.src = firstFile.thumbnail;
  }

  const sourceRect = sourceElement.getBoundingClientRect();
  const scale = Math.min(1, 200 / Math.max(sourceRect.width, sourceRect.height, 1));
  const width = Math.max(1, Math.round(sourceRect.width * scale));
  const height = Math.max(1, Math.round(sourceRect.height * scale));
  dragGhostHotspotX = width * hotspot.xRatio;
  dragGhostHotspotY = height * hotspot.yRatio;
  const thumbnailElement = sourceElement.querySelector('[data-thumbnail-container]') as HTMLElement | null;
  const computedRadius = Number.parseFloat(
    getComputedStyle(thumbnailElement || sourceElement).borderTopLeftRadius,
  );
  const radius = Math.round((Number.isFinite(computedRadius) ? computedRadius : 8) * scale);
  const clipPath = `inset(0 round ${radius}px)`;
  front.style.width = `${sourceRect.width}px`;
  front.style.height = `${sourceRect.height}px`;
  front.style.transform = `scale(${scale})`;
  front.style.transformOrigin = 'top left';
  front.style.borderRadius = `${radius / scale}px`;
  front.style.overflow = 'hidden';
  front.querySelectorAll('img, video').forEach(media => {
    (media as HTMLElement).style.borderRadius = `${radius / scale}px`;
  });

  const ghost = document.createElement('div');
  ghost.style.position = 'fixed';
  ghost.style.left = '0';
  ghost.style.top = '0';
  ghost.style.width = `${width + (fileCount > 1 ? 12 : 0)}px`;
  ghost.style.height = `${height + (fileCount > 1 ? 12 : 0)}px`;
  ghost.style.pointerEvents = 'none';
  ghost.style.opacity = '0.5';
  ghost.style.zIndex = '2147483647';
  ghost.style.willChange = 'transform';

  if (fileCount > 1) {
    for (const offset of [12, 6]) {
      const layer = document.createElement('div');
      layer.style.position = 'absolute';
      layer.style.inset = `${offset}px 0 0 ${offset}px`;
      layer.style.width = `${width}px`;
      layer.style.height = `${height}px`;
      layer.style.borderRadius = `${radius}px`;
      layer.style.clipPath = clipPath;
      layer.style.background = 'color-mix(in oklab, var(--color-base-200) 92%, transparent)';
      layer.style.border = '1px solid color-mix(in oklab, var(--color-base-content) 25%, transparent)';
      layer.style.boxShadow = '0 4px 12px rgb(0 0 0 / 0.2)';
      ghost.appendChild(layer);
    }
  }

  const frontWrapper = document.createElement('div');
  frontWrapper.style.position = 'absolute';
  frontWrapper.style.left = '0';
  frontWrapper.style.top = '0';
  frontWrapper.style.width = `${width}px`;
  frontWrapper.style.height = `${height}px`;
  frontWrapper.style.overflow = 'hidden';
  frontWrapper.style.borderRadius = `${radius}px`;
  frontWrapper.style.clipPath = clipPath;
  frontWrapper.style.boxShadow = '0 8px 20px rgb(0 0 0 / 0.3)';
  frontWrapper.appendChild(front);
  ghost.appendChild(frontWrapper);

  if (fileCount > 1) {
    const badge = document.createElement('div');
    badge.textContent = fileCount.toLocaleString();
    badge.style.position = 'absolute';
    badge.style.right = '0';
    badge.style.bottom = '0';
    badge.style.minWidth = '24px';
    badge.style.height = '24px';
    badge.style.padding = '0 7px';
    badge.style.display = 'flex';
    badge.style.alignItems = 'center';
    badge.style.justifyContent = 'center';
    badge.style.borderRadius = '9999px';
    badge.style.background = 'var(--color-primary)';
    badge.style.color = 'var(--color-primary-content)';
    badge.style.border = '2px solid var(--color-base-100)';
    badge.style.fontSize = '12px';
    badge.style.fontWeight = '700';
    badge.style.lineHeight = '1';
    badge.style.boxShadow = '0 3px 10px rgb(0 0 0 / 0.35)';
    ghost.appendChild(badge);
  }

  const action = document.createElement('div');
  action.style.position = 'absolute';
  action.style.left = `${width / 2}px`;
  action.style.top = `${height / 2}px`;
  action.style.transform = 'translate(-50%, -50%)';
  action.style.height = '24px';
  action.style.padding = '0 9px 0 6px';
  action.style.display = 'inline-flex';
  action.style.alignItems = 'center';
  action.style.gap = '5px';
  action.style.borderRadius = '9999px';
  action.style.border = '1px solid color-mix(in oklab, var(--color-base-content) 18%, transparent)';
  action.style.fontSize = '12px';
  action.style.fontWeight = '650';
  action.style.lineHeight = '1';
  action.style.whiteSpace = 'nowrap';
  action.style.boxShadow = '0 3px 12px rgb(0 0 0 / 0.3)';
  action.style.backdropFilter = 'blur(8px)';

  const actionIcon = document.createElement('span');
  actionIcon.style.width = '14px';
  actionIcon.style.height = '14px';
  actionIcon.style.display = 'inline-flex';
  actionIcon.style.alignItems = 'center';
  actionIcon.style.justifyContent = 'center';
  actionIcon.style.fontSize = '15px';
  actionIcon.style.fontWeight = '800';

  const actionLabel = document.createElement('span');
  action.append(actionIcon, actionLabel);
  ghost.appendChild(action);

  document.body.appendChild(ghost);
  dragGhost = ghost;
  dragGhostAction = action;
}

function onContentWindowLeave(event: MouseEvent) {
  if (isContentInternalDrag.value && (event.buttons & 1)) void handOffNativeDrag();
}

async function handOffNativeDrag() {
  const exceedsLimit = pointerDragUsesSelection && selectedCount.value > MAX_NATIVE_DRAG_FILES;
  const filesPromise = nativeDragFiles;
  const preview = nativeDragPreview;
  let released = false;
  const onRelease = () => { released = true; };
  window.addEventListener('pointerup', onRelease, true);
  window.addEventListener('pointercancel', onRelease, true);
  gridViewRef.value?.cancelPointerDrag();
  // No PointerEvent means cleanup only: never execute an internal drop.
  await clearContentInternalDrag();
  try {
    if (exceedsLimit) {
      toast.warning(t('tooltip.drag_out.too_many', { count: MAX_NATIVE_DRAG_FILES }));
      return;
    }
    const files = await filesPromise;
    if (released || !files?.length) return;
    if (files.some(isOriginalUnavailable)) {
      toast.warning(t('offline.requires_original'));
      return;
    }
    const paths = [...new Set(files.flatMap(file =>
      (file.media_subtype === 'raw_jpeg_pair' || file.media_subtype === 'live_photo') && file.live_photo_video_path
        ? [file.file_path, file.live_photo_video_path]
        : [file.file_path],
    ))];
    if (paths.length > MAX_NATIVE_DRAG_FILES) {
      toast.warning(t('tooltip.drag_out.too_many', { count: MAX_NATIVE_DRAG_FILES }));
      return;
    }
    await startNativeFileDrag(paths, preview);
  } catch (error) {
    console.error('Native file drag failed:', error);
    toast.error(t('tooltip.drag_out.failed'));
  } finally {
    window.removeEventListener('pointerup', onRelease, true);
    window.removeEventListener('pointercancel', onRelease, true);
  }
}

function updateContentDragPosition(event: PointerEvent) {
  if (isContentInternalDrag.value && (event.buttons & 1) && isWindowDragEdge(event)) {
    void handOffNativeDrag();
    return;
  }
  if (!dragGhost || (event.clientX === 0 && event.clientY === 0)) return;
  dragGhost.style.transform = `translate3d(${Math.round(event.clientX - dragGhostHotspotX)}px, ${Math.round(event.clientY - dragGhostHotspotY)}px, 0)`;
  const elementAtPointer = document.elementFromPoint(event.clientX, event.clientY);
  if (elementAtPointer?.closest('[data-collection-tray-root]') && !config.collectionTray.expanded) {
    config.collectionTray.expanded = true;
    requestAnimationFrame(() => {
      if (dragGhost) {
        setPointerDropTarget(null);
        updateContentDragPosition(event);
      }
    });
  }
  const target = elementAtPointer
    ?.closest('[data-file-drop-path][data-file-drop-album-id], [data-collection-drop-id], [data-collection-drop-new]') as HTMLElement | null;
  setPointerDropTarget(target);
  updateDragGhostAction(event);
}

function markContentInternalDrag({
  event,
  index,
  hotspotXRatio,
  hotspotYRatio,
}: {
  event: PointerEvent;
  index: number;
  hotspotXRatio: number;
  hotspotYRatio: number;
}) {
  const draggedFile = fileList.value[index];
  const fileItem = document.getElementById(`item-${index}`);
  if (!fileItem || !isRealFileItem(draggedFile)) return;
  isContentInternalDrag.value = true;
  const selected = getActionableSelectedItems();
  pointerDragUsesSelection = Boolean(draggedFile.isSelected && selectedCount.value > 0);
  const files = pointerDragUsesSelection && selected.length > 0 ? selected : [draggedFile];
  draggedFileIds.value = new Set(files.map((file: any) => Number(file.id)).filter(id => id > 0));

  const canDragOut = !pointerDragUsesSelection || selectedCount.value <= MAX_NATIVE_DRAG_FILES;
  nativeDragPreview = canDragOut ? createDragPreview(fileItem.querySelector('img')) : [];
  nativeDragFiles = canDragOut
    ? (pointerDragUsesSelection ? getActionableSelectedItemsForAction() : Promise.resolve([draggedFile]))
    : null;
  pointerDragFiles = files.map((f: any) => ({
    id: f.id,
    file_path: f.file_path,
    folder_id: f.folder_id,
    album_id: f.album_id,
    size: f.size,
    companion_size: f.companion_size,
  }));
  createDragGhost(
    fileItem,
    draggedFile,
    files,
    pointerDragUsesSelection ? selectedCount.value : files.length,
    { xRatio: hotspotXRatio, yRatio: hotspotYRatio },
  );
  void tauriEmit('content-items-drag-state', { dragging: true });
  document.addEventListener('pointermove', updateContentDragPosition);
  document.documentElement.addEventListener('mouseleave', onContentWindowLeave);
  document.addEventListener('keydown', updateDragGhostModifier);
  document.addEventListener('keyup', updateDragGhostModifier);
  updateContentDragPosition(event);
}

async function clearContentInternalDrag(event?: PointerEvent) {
  const dragViewRequestId = currentContentRequestId;
  const dragLibraryId = libConfig._libraryId;
  const target = pointerDropTarget;
  let files = pointerDragFiles;
  const usesSelection = pointerDragUsesSelection;
  const copy = event ? isCopyDragModifier(event) : false;
  const shouldDrop = event?.type !== 'pointercancel';
  isContentInternalDrag.value = false;
  draggedFileIds.value = new Set();
  pointerDragUsesSelection = false;
  pointerDragFiles = null;
  nativeDragFiles = null;
  nativeDragPreview = [];
  removeDragGhost();
  void tauriEmit('content-items-drag-state', { dragging: false });

  if (shouldDrop && event && target && files?.length && !isFileActionBusy.value) {
    if (usesSelection) {
      const selectedItems = await getActionableSelectedItemsForAction();
      if (!selectedItems) return;
      files = selectedItems.map((file: any) => ({
        id: file.id,
        file_path: file.file_path,
        folder_id: file.folder_id,
        album_id: file.album_id,
        size: file.size,
        companion_size: file.companion_size,
      }));
    }

    const collectionId = target.dataset.collectionDropId;
    const collectionDropNew = target.dataset.collectionDropNew === 'true';
    if (collectionId || collectionDropNew) {
      let targetCollectionId = Number(collectionId || 0);
      if (collectionDropNew) {
        const collection = await createCollection(t('collection.default_name', { index: 1 }));
        targetCollectionId = Number(collection?.id || 0);
      }
      if (targetCollectionId <= 0) return;
      const result = await addFilesToCollection(targetCollectionId, files.map((file: any) => Number(file.id)).filter((id: number) => id > 0));
      if (result) {
        void refreshQuickCollectionFileIds();
        const added = Number(result.added || 0);
        const skipped = Number(result.skipped || 0);
        if (added > 0) {
          toast.success(t('collection.added_toast', { count: added }));
        }
        if (skipped > 0) {
          toast.info(t('collection.already_exists_toast', { count: skipped }));
        }
        const addedFileIds = new Set(files.map((file: any) => Number(file.id)).filter((id: number) => id > 0));
        for (const file of fileList.value) {
          if (addedFileIds.has(Number(file?.id))) {
            file.has_collections = true;
            file.collectionVersion = Number(file.collectionVersion || 0) + 1;
          }
        }
      }
      await tauriEmit('collection-files-dropped', {
        collectionId: targetCollectionId,
        count: Number(result?.added || 0),
        fileIds: files.map((file: any) => file.id),
      });
      if (libConfig.activePane === 'collection' && Number(libConfig.collection.selectedId || 0) === targetCollectionId) {
        await updateContent(true);
      }
      return;
    }

    await withFileTransferAction(async () => {
      // Collection drops only change the catalog; filesystem drops need every original.
      if (!await requireOriginalFiles(files)) return;
      if (!await confirmLargeBatch(files.length)) return;

      const destPath = String(target.dataset.fileDropPath || '');
      const albumId = Number(target.dataset.fileDropAlbumId || 0);
      const selected = destPath && albumId > 0 ? await selectFolder(albumId, destPath) : null;
      if (selected?.id) {
        let done = 0;
        let indexFailureCount = 0;
        let metadataFailed = 0;
        let transferFailureCount = 0;
        let applyAllPolicy: FileConflictPolicy | null = null;
        const claimedKeys = new Set<string>();
        const affectedAlbumIds = new Set<number>([albumId]);
        const affectedFolderPaths = new Set<string>([destPath]);
        const movedFiles: Array<{ id: number; path: string }> = [];
        const pairWarning = createBatchPairWarningReporter();
        await withFileTransferProgress(copy, destPath, files.length, advance => withFileTransferBatch(async (batchId: number) => {
          for (const file of files) {
            try {
              if (!copy && file.folder_id === selected.id) continue;
              const conflict = await resolveConflictPolicy(
                file.file_path,
                getFolderName(file.file_path),
                destPath,
                applyAllPolicy,
                files.length > 1,
                !copy,
                claimedKeys,
              );
              if (conflict.applyAll) applyAllPolicy = conflict.policy;
              if (conflict.policy === 'skip') continue;
              if (copy) {
                const copied = await copyFile(file.file_path, destPath, conflict.policy, batchId, selected.id);
                if (copied) {
                  pairWarning.onResult(copied);
                  metadataFailed += copied.metadataFailed;
                  if (!copied.indexError) {
                    done++;
                  } else {
                    indexFailureCount++;
                  }
                } else {
                  transferFailureCount++;
                }
              } else {
                const moved = await moveFile(file.id, file.file_path, selected.id, destPath, conflict.policy, batchId);
                if (moved) {
                  pairWarning.onResult(moved);
                  done++;
                  movedFiles.push({ id: Number(file.id), path: moved.path });
                  affectedFolderPaths.add(getFolderPath(file.file_path));
                  affectedAlbumIds.add(Number(file.album_id || 0));
                } else {
                  transferFailureCount++;
                }
              }
            } finally {
              advance();
            }
          }
        }, pairWarning.onError));
        if (done > 0 || indexFailureCount > 0) {
          if (!copy && dragLibraryId === libConfig._libraryId
            && !contentQueryRefreshPending && movedFiles.length > 0) {
            try {
              await reconcileDraggedFileMoves(
                movedFiles,
                files,
                { path: destPath, folderId: Number(selected.id), albumId },
                currentContentRequestId,
                dragViewRequestId !== currentContentRequestId,
              );
            } catch (error) {
              console.error('Failed to reconcile moved files:', error);
            }
          }
          await refreshFolderSidebarCounts([...affectedFolderPaths]);
          await refreshAffectedAlbums(Array.from(affectedAlbumIds));
          await refreshLibraryTotalCount();
          if (copy) {
            await tauriEmit('refresh-content');
            await tauriEmit('tags-changed');
          }
        }
        if (metadataFailed > 0) {
          toast.warning(t('msgbox.file_refresh.metadata_failed', { count: metadataFailed.toLocaleString() }));
        }
        if (indexFailureCount > 0) {
          toast.error(t('msgbox.copy_to_folder.index_error', {
            count: indexFailureCount.toLocaleString(),
          }));
        }
        if (transferFailureCount > 0) {
          toast.error(t(copy ? 'msgbox.copy_to_folder.error' : 'msgbox.move_to_folder.error', {
            source: files.length === 1
              ? getFolderName(files[0].file_path)
              : t('toolbar.filter.select_count', { count: files.length.toLocaleString() }),
            dest: getFolderName(destPath) || destPath,
          }));
        }
      }
    });
  }
}

// Drag-move reconciliation (issue #483): apply completed moves to the current
// view in place — drop entries that left the query, refresh paths of entries
// that stayed — without a full content refresh, so the scroll position and
// already-loaded thumbnails survive the drop.
// While reconcileDraggedFileMoves rewrites the list and focus, GridView must
// not scroll the viewport to the new selection (issue #483).
const dragMoveSelectionScrollSuppressed = ref(false);

async function reconcileDraggedFileMoves(
  movedFiles: Array<{ id: number; path: string }>,
  dragFiles: Array<{ id: number; size?: number }>,
  dest: { path: string; folderId: number; albumId: number },
  dragViewRequestId: number,
  preserveFocus = false,
) {
  if (dragViewRequestId !== currentContentRequestId || movedFiles.length === 0) return;

  invalidateThumbnailRequests();
  dragViewRequestId = ++currentContentRequestId;
  pendingRequests.clear();
  visibleRangeSeqId++;
  dragMoveSelectionScrollSuppressed.value = true;
  try {
    await reconcileDraggedFileMovesInner(movedFiles, dragFiles, dest, dragViewRequestId, preserveFocus);
  } catch (error) {
    if (dragViewRequestId === currentContentRequestId) {
      pendingRestoreScrollTop.value = gridViewRef.value?.getScrollTop() ?? null;
      await updateContent(true);
    }
    throw error;
  } finally {
    // Release after the pending watcher flush so the suppressed assignments
    // have already passed through GridView's selection watcher.
    void nextTick(() => {
      dragMoveSelectionScrollSuppressed.value = false;
    });
  }
}

async function reconcileDraggedFileMovesInner(
  movedFiles: Array<{ id: number; path: string }>,
  dragFiles: Array<{ id: number; size?: number }>,
  dest: { path: string; folderId: number; albumId: number },
  dragViewRequestId: number,
  preserveFocus: boolean,
) {
  if (dragViewRequestId !== currentContentRequestId || movedFiles.length === 0) return;

  // Query every membership rather than inferring the whole batch from one
  // file: renaming on conflict can affect name filters and sort order.
  const orderedIds = await getCurrentQueryFileIds();
  if (dragViewRequestId !== currentContentRequestId) return;
  if (!Array.isArray(orderedIds)) throw new Error('Failed to query moved file membership');
  // A view opened during the transfer may already include some completed
  // moves. Its size cannot be corrected by subtracting the whole batch again.
  const currentTotals = preserveFocus ? await getCurrentQueryCountAndSum() : null;
  if (dragViewRequestId !== currentContentRequestId) return;
  if (preserveFocus && !Array.isArray(currentTotals)) throw new Error('Failed to query moved file totals');
  const availableIds = new Set<number>(orderedIds.map(Number));
  const movedIds = new Set(movedFiles.map(entry => Number(entry.id)));
  const removedIds = new Set(Array.from(movedIds).filter(id => !availableIds.has(id)));
  const scrollTop = gridViewRef.value?.getScrollTop() ?? 0;
  const firstMovedIndex = fileList.value.findIndex(file => movedIds.has(Number(file?.id)));
  const focusedFileId = Number(activeSelectedFile.value?.id || 0);
  const focusFileId = preserveFocus ? focusedFileId : movedFiles[0].id;
  const selectedIds = new Set(Array.from(selectedFileIds).filter(id => availableIds.has(id)));
  const remainingSelectedSize = Math.max(0, selectedSize.value - dragFiles.reduce(
    (size, file) => size + (removedIds.has(Number(file.id)) && selectedFileIds.has(Number(file.id))
      ? getMediaItemSize(file) : 0), 0,
  ));
  const retainedFiles = new Map<number, any>();
  for (const file of fileList.value) {
    if (isRealFileItem(file) && availableIds.has(Number(file.id))) retainedFiles.set(Number(file.id), file);
  }
  const pairedRetainedIds: number[] = [];
  for (const entry of movedFiles) {
    const file = retainedFiles.get(entry.id);
    if (file) {
      Object.assign(file, {
        file_path: entry.path, name: getFolderName(entry.path),
        folder_id: dest.folderId, album_id: dest.albumId,
      });
      if (file.live_photo_video_id) pairedRetainedIds.push(entry.id);
    }
  }
  if (pairedRetainedIds.length > 0) {
    for (let i = 0; i < pairedRetainedIds.length; i += 500) {
      const batch = await getFilesByIds(pairedRetainedIds.slice(i, i + 500)).catch(() => null);
      if (dragViewRequestId !== currentContentRequestId) return;
      if (!Array.isArray(batch)) continue;
      for (const info of batch) {
        const file = retainedFiles.get(Number(info?.id));
        if (file) Object.assign(file, info);
      }
    }
  }

  let focusIndex = !preserveFocus && firstMovedIndex >= 0 ? firstMovedIndex : selectedItemIndex.value;
  if (groupedModeActive.value && isGroupingSupportedForCurrentView()) {
    pendingRestoreScrollTop.value = scrollTop;
    if (!await initializeGroupedFileList(dragViewRequestId, retainedFiles)) {
      throw new Error('Failed to rebuild moved file groups');
    }
    if (dragViewRequestId !== currentContentRequestId) return;
    if (availableIds.has(focusFileId)) {
      const position = await resolveGroupedFileIndex(focusFileId);
      if (dragViewRequestId !== currentContentRequestId) return;
      if (position !== null && position >= 0) focusIndex = position;
    }
    focusIndex = Math.max(0, Math.min(focusIndex, fileList.value.length - 1));
    if (fileList.value.length > 0 && !isRealFileItem(fileList.value[focusIndex])) {
      const rowIndex = getGroupedRowIndexForFileIndex(focusIndex);
      if (rowIndex < 0) throw new Error('Failed to locate moved file focus');
      await fetchGroupedRowsRange(rowIndex, rowIndex + 1);
      if (dragViewRequestId !== currentContentRequestId) return;
      if (!isRealFileItem(fileList.value[focusIndex])) throw new Error('Failed to load moved file focus');
    }
  } else {
    // Reuse loaded objects in authoritative query order; unloaded slots remain
    // virtual, so this never reads originals or reloads existing thumbnails.
    fileList.value = orderedIds.map(id => retainedFiles.get(Number(id)) ?? null);
    totalFileCount.value = orderedIds.length;
    totalFileSize.value = currentTotals ? Number(currentTotals[1] || 0) : Math.max(0, totalFileSize.value - dragFiles.reduce(
      (size, file) => size + (removedIds.has(Number(file.id)) ? getMediaItemSize(file) : 0), 0,
    ));
    const position = orderedIds.findIndex(id => Number(id) === focusFileId);
    if (position >= 0) focusIndex = position;
    lastVisibleRange = { start: -1, end: -1 };
    if (!isSearchLikeView.value) {
      void getCurrentQueryTimeLine().then(data => {
        if (dragViewRequestId === currentContentRequestId) timelineData.value = data;
      }).catch(error => console.error('Failed to refresh moved file timeline:', error));
    }
  }
  selectedFileIds.clear();
  for (const id of selectedIds) selectedFileIds.add(id);
  for (const file of fileList.value) {
    if (isRealFileItem(file)) file.isSelected = selectedIds.has(Number(file.id));
  }
  selectedCount.value = selectedIds.size;
  selectedSize.value = remainingSelectedSize;
  selectMode.value = selectedIds.size > 0;
  lastSelectedIndex.value = -1;
  keyboardSelectionAnchorIndex.value = -1;
  recomputeLoadedGroupSelectedCounts();
  syncSelectionVersions();
  const previousIndex = selectedItemIndex.value;
  selectedItemIndex.value = fileList.value.length > 0
    ? Math.max(0, Math.min(focusIndex, fileList.value.length - 1)) : -1;
  countedFolderRequestId.value = dragViewRequestId;
  markDedupSourceUpdated(dragViewRequestId);
  await nextTick();
  if (dragViewRequestId !== currentContentRequestId) return;
  // Replacing the file at the same index does not trigger the index watcher.
  if (selectedItemIndex.value === previousIndex && isRealFileItem(fileList.value[previousIndex])) {
    void updateSelectedImage(previousIndex);
    void syncSelectionToImageViewer(previousIndex);
  }
  gridViewRef.value?.refreshLayout?.();
  gridViewRef.value?.scrollToPosition(scrollTop);
  notifyViewerFilesLeftView(Array.from(removedIds));
}

// Files that left the current view after a drag move must also leave an open
// image viewer session; the viewer window updates its list from this event.
function notifyViewerFilesLeftView(fileIds: number[]) {
  if (fileIds.length === 0) return;
  const compareFileCount = removeDeletedFilesFromImageViewerSession(fileIds);
  void tauriEmit('files-deleted', {
    source: 'content',
    fileIds,
    fileCount: fileList.value.length,
    compareFileCount,
    selectedIndex: selectedItemIndex.value,
  });
}

const isProcessing = ref(false);  // show processing status
const isUpdatingRawGrouping = ref(false);
const isLoading = ref(false);     // show loading status in GridView (for empty file list)
const imageSearchError = ref(false);
const imageSearchLanguageUnsupported = ref(false);
const hasLoadedInitialResult = ref(false); // avoid showing "No files found" before first real result returns
const contentCountIsAuthoritative = ref(false);
const dedupSourceVersion = ref(0);

// Store current query params for virtual scrolling
const currentQueryParams = ref({
  searchFileType: 0,
  sortType: 0,
  sortOrder: 0,
  randomSeed: 0,
  searchFileName: "",
  searchAllSubfolders: "",
  searchFolder: "",
  startDate: 0,
  endDate: 0,
  calendarSort: 0,
  folderSort: 0,
  categorySort: 0,
  make: "",
  model: "",
  lensMake: "",
  lensModel: "",
  locationCc: null,
  locationDepth: 0,
  locationAdmin1: "",
  locationName: "",
  isFavorite: false,
  rating: -1,
  cullingFlag: -1,
  tagId: 0,
  tagFilter: null as { ids: number[]; any: boolean; exclude?: number[] } | null,
  personId: 0,
  personGroupId: 0,
});
const currentQuerySource = ref<'query' | 'smart' | 'collection' | 'search'>('query');
const isMapView = computed(() => config.settings.grid.viewMode === 'map');
const isGridLayoutView = computed(() => config.settings.grid.viewMode === 'grid');
const isFilmstripView = computed(() => config.settings.grid.viewMode === 'filmstrip');
const isMapVisible = computed(() => isMapView.value && !showQuickView.value && tempViewMode.value !== 'map');
const mapViewMounted = ref(isMapView.value);
const mapTempViewState = ref<{ lat: number; lon: number; zoom: number } | null>(null);
const currentSmartQueryParams = ref<any | null>(null);
const currentCollectionId = ref<number | null>(null);
const currentSearchFileIds = ref<number[]>([]);
let searchScopeCountAndSum: (() => Promise<any>) | null = null;
const mapQueryParams = computed(() => (
  currentQuerySource.value === 'smart' && currentSmartQueryParams.value
    ? currentSmartQueryParams.value
    : currentQueryParams.value
));
const mapGpxFolders = computed(() => {
  const folder = libConfig.album?.folderPath;
  if (folder) return [folder];
  const dirs = new Set<string>();
  for (const item of fileList.value) {
    const fp = String(item?.file_path || '');
    const slash = Math.max(fp.lastIndexOf('/'), fp.lastIndexOf('\\'));
    if (slash > 0) {
      dirs.add(fp.slice(0, slash));
      if (dirs.size >= 20) break;
    }
  }
  return Array.from(dirs);
});
const dedupSmartFileIds = ref<number[] | null>(null);
watch(isMapView, (active) => {
  if (active) mapViewMounted.value = true;
});

function passesAlbumFilters(file: any) {
  // Direct ID lookups also carry visibility computed from the owning album.
  return file?.album_visible !== false;
}

type SaveAsContext = {
  folderId?: number;
  collectionId?: number;
  tagId?: number;
};

// Capture this when opening the editor: the user can navigate elsewhere before saving.
// The editor window is reused, so contexts must remain tied to their source file.
const imageEditorSaveAsContexts = new Map<number, SaveAsContext | null>();

const getCurrentSaveAsContext = (file: any): SaveAsContext | null => {
  const folderId = Number(file?.folder_id || 0);
  const context: SaveAsContext = folderId > 0 ? { folderId } : {};
  const collectionId = Number(currentCollectionId.value || 0);
  if (collectionId > 0) {
    return { ...context, collectionId };
  }

  const tagId = Number(currentQueryParams.value.tagId || 0);
  if (currentQuerySource.value === 'query' && tagId > 0) {
    return { ...context, tagId };
  }

  return Object.keys(context).length > 0 ? context : null;
};

const scanStreamRequestInFlight = ref(false);
const scanStreamPullPending = ref(false);
const scanStreamAlbumId = ref<number | null>(null);
let scanStreamFlushTimer: ReturnType<typeof setTimeout> | null = null;
const scanStreamQueuedAlbumId = ref<number | null>(null);
const scanStreamQueuedIndexed = ref(0);
let scanVisiblePrefetchTimer: ReturnType<typeof setTimeout> | null = null;
const scanVisiblePrefetchStart = ref(0);
const scanVisiblePrefetchEnd = ref(0);
const pendingRestoreScrollTop = ref<number | null>(null);

const isFilmstripVertical = computed(() => isFilmstripView.value && config.settings.grid.previewPosition >= 2);

const libraryChecked = ref(false);

watch(() => props.libraryEmpty, () => {
  libraryChecked.value = true;
}, { immediate: true });

watch(contentReady, async (ready) => {
  if (!ready) return;
  contentQueryRefreshPending = false;
  if (!contentCountIsAuthoritative.value || tempViewMode.value !== 'none') return;
  await refreshRequestedSidebarCount();
});

function updateCount(owner: any, itemId: string | number, count: number) {
  owner.counts = {
    ...(owner.counts || {}),
    [String(itemId)]: Math.max(0, Number(count || 0)),
  };
}

async function refreshFolderSidebarCount(path: string) {
  const libraryId = libConfig._libraryId;
  const showSubfolderFiles = config.settings.showSubfolderFiles;
  try {
    const result = await getQueryCountAndSum({
      searchFileName: '', searchFileType: 0, browserFilters: {},
      sortType: 0, sortOrder: 0, searchAllSubfolders: showSubfolderFiles ? path : '',
      searchFolder: showSubfolderFiles ? '' : path,
      startDate: 0, endDate: 0, calendarSort: 0, make: '', model: '', lensMake: '', lensModel: '',
      locationCc: null, locationDepth: 0, locationAdmin1: '', locationName: '', isFavorite: false, rating: -1, cullingFlag: -1, tagId: 0, personId: 0,
    });
    if (result && libConfig._libraryId === libraryId
      && config.settings.showSubfolderFiles === showSubfolderFiles) {
      setFolderFileCount(path, Number(result[0] || 0));
    }
  } catch (error) {
    console.error('Failed to refresh folder count:', error);
  }
}

async function refreshFolderSidebarCounts(changedPaths: string[], rootPath = '') {
  const libraryId = libConfig._libraryId;
  const paths = new Map(changedPaths.filter(Boolean).map(path => [normalizePathForCompare(path), path]));
  if (config.settings.showSubfolderFiles) {
    if (rootPath && changedPaths.some(path => isWithinRootPath(path, rootPath))) {
      paths.set(normalizePathForCompare(rootPath), rootPath);
    }
    for (const path of changedPaths) {
      let parent = getFolderPath(path);
      while (rootPath && parent && isWithinRootPath(parent, rootPath)) {
        paths.set(normalizePathForCompare(parent), parent);
        const next = getFolderPath(parent);
        if (next === parent) break;
        parent = next;
      }
    }
    for (const parent of getCountedFolderPaths()) {
      if (changedPaths.some(path => path && isWithinRootPath(path, parent))) {
        paths.set(normalizePathForCompare(parent), parent);
      }
    }
  }
  for (const path of paths.values()) {
    if (libConfig._libraryId !== libraryId) return;
    await refreshFolderSidebarCount(path);
  }
}

// Do not publish a previous query's total after switching folders.
const countedFolderRequestId = ref(-1);

watch(
  [totalFileCount, contentReady, isLoading, countedFolderRequestId],
  () => {
    const path = currentQueryParams.value.searchAllSubfolders || currentQueryParams.value.searchFolder;
    if (countedFolderRequestId.value !== currentContentRequestId || currentQuerySource.value !== 'query' || !path
      || !contentReady.value || isLoading.value || contentQueryRefreshPending
      || !contentCountIsAuthoritative.value || tempViewMode.value !== 'none'
      || config.search.favoritesOnly || Number(currentQueryParams.value.searchFileType || 0) !== 0
      || !matchesRequestedSidebarCount({ source: 'album-folder', path })) return;
    setFolderFileCount(path, Math.max(0, Number(totalFileCount.value || 0)));
  },
);

function matchesRequestedSidebarCount(request: any) {
  switch (request?.source) {
    case 'library':
      return config.main.sidebarIndex === SIDEBAR.LIBRARY
        && libConfig.activePane === 'main'
        && libConfig.library.item === request.item
        && (request.item !== LIB_ITEM.RATINGS || Number(libConfig.rating.item) === Number(request.rating))
        && (request.item !== LIB_ITEM.CULLING || libConfig.culling.item === request.cullingItem)
        && (request.item !== LIB_ITEM.SUBJECTS || libConfig.library.smartId === request.smartId);
    case 'album':
      return config.main.sidebarIndex === SIDEBAR.ALBUM
        && libConfig.activePane === 'main'
        && libConfig.album.selected
        && Number(libConfig.album.id) === Number(request.id);
    case 'album-folder':
      return config.main.sidebarIndex === SIDEBAR.ALBUM
        && libConfig.activePane === 'main'
        && !libConfig.album.selected
        && libConfig.album.folderPath === request.path;
    case 'collection':
      return libConfig.activePane === 'collection'
        && Number(libConfig.collection.selectedId) === Number(request.id);
    case 'tag':
      return config.main.sidebarIndex === SIDEBAR.TAG && !libConfig.tag.multi && Number(libConfig.tag.id) === Number(request.id);
    case 'smart-album':
      return config.main.sidebarIndex === SIDEBAR.SMART_ALBUM
        && libConfig.smartAlbum.type === 'custom'
        && String(libConfig.smartAlbum.id) === String(request.id);
    case 'search':
      return config.main.sidebarIndex === SIDEBAR.SEARCH && libConfig.search.searchText === request.text;
    default:
      return false;
  }
}

function commitRequestedSidebarCount(count: number, request = uiStore.countUpdateRequest) {
  if (!request || uiStore.countUpdateRequest !== request) return;
  if (config.search.favoritesOnly) {
    uiStore.clearCountUpdateRequest();
    return;
  }
  if (!matchesRequestedSidebarCount(request)) {
    uiStore.clearCountUpdateRequest();
    return;
  }

  switch (request.source) {
    case 'library': {
      const library = libConfig.library as any;
      if (request.item === LIB_ITEM.SUBJECTS) {
        library.subjectCounts = {
          ...(library.subjectCounts || {}),
          [String(request.smartId)]: Math.max(0, Number(count || 0)),
        };
      } else {
        const cachedValues = library.counts || {};
        const defaults = createEmptyLibraryCounts();
        const values = {
          ...defaults,
          ...cachedValues,
          ratings: { ...defaults.ratings, ...(cachedValues.ratings || {}) },
          culling: { ...defaults.culling, ...(cachedValues.culling || {}) },
        };
        if (request.item === LIB_ITEM.ALL) values.all = count;
        else if (request.item === LIB_ITEM.FAV) values.favorite = count;
        else if (request.item === LIB_ITEM.TODAY) values.today = count;
        else if (request.item === LIB_ITEM.RECENT) values.recentlyAdded = count;
        else if (request.item === LIB_ITEM.RATINGS) {
          if (Number(request.rating) === RATE.ALL) values.rated = count;
          else if (Number(request.rating) === RATE.UNRATED) values.unrated = count;
          else values.ratings = { ...(values.ratings || {}), [Number(request.rating)]: count };
        } else if (request.item === LIB_ITEM.CULLING) {
          values.culling = { ...(values.culling || {}), [String(request.cullingItem)]: count };
        }
        library.counts = values;
      }
      break;
    }
    case 'album':
      updateCount(libConfig.album, request.id, count);
      break;
    case 'album-folder':
      setFolderFileCount(request.path, Math.max(0, Number(count || 0)));
      break;
    case 'collection':
      updateCount(libConfig.collection, request.id, count);
      break;
    case 'tag':
      updateCount(libConfig.tag, request.id, count);
      break;
    case 'smart-album': {
      const albums = [...(libConfig.smartAlbums || [])];
      const index = albums.findIndex((album: any) => String(album.id) === String(request.id));
      if (index >= 0) {
        albums[index] = {
          ...albums[index],
          count: Math.max(0, Number(count || 0)),
        };
        libConfig.smartAlbums = albums;
      }
      break;
    }
    case 'search': {
      const history = [...(libConfig.search.searchHistory || [])] as any[];
      const index = history.findIndex((item: any) => (typeof item === 'string' ? item : item?.text) === request.text);
      if (index >= 0) {
        const item = history[index];
        history[index] = {
          ...(typeof item === 'string' ? { text: item } : item),
          count: Math.max(0, Number(count || 0)),
        };
        libConfig.search.searchHistory = history;
      }
      break;
    }
  }
  uiStore.clearCountUpdateRequest();
}

const showWelcomeContent = computed(() => props.libraryEmpty && libraryChecked.value);
const hasConfirmedEmptyContent = computed(() => (
  contentReady.value
  && !isLoading.value
  && totalFileCount.value === 0
));
const showFilmstripLayout = computed(() => (
  isFilmstripView.value
  && !showWelcomeContent.value
  && !hasConfirmedEmptyContent.value
));
const isMapContentVisible = computed(() => isMapVisible.value && !showWelcomeContent.value);

let gridPositionBeforeMap: {
  requestId: number;
  scrollTop: number;
  layoutKey: string | null;
  anchorId: number | null;
} | null = null;

watch(() => config.settings.grid.viewMode, async (mode, previousMode) => {
  if (mode === 'map') {
    const grid = gridViewRef.value;
    gridPositionBeforeMap = previousMode === 'grid' && grid && contentReady.value && !isLoading.value
      ? {
          requestId: currentContentRequestId,
          scrollTop: grid.getScrollTop(),
          layoutKey: getCurrentViewLayoutKey(previousMode),
          anchorId: grid.getVisibleAnchorFileId(selectedItemIndex.value),
        }
      : null;
    // Persist the grid position now, so leaving while in map (or restarting)
    // keeps the remembered grid scroll.
    if (gridPositionBeforeMap && displayedViewFocusKey) {
      const selectedFile = activeSelectedFile.value;
      const selectedFileId = isRealFileItem(selectedFile) ? selectedFile.id : undefined;
      const anchorId = gridPositionBeforeMap.anchorId ?? selectedFileId;
      if (anchorId) {
        viewFocusHistory.remember(
          displayedViewFocusKey,
          anchorId,
          gridPositionBeforeMap.scrollTop,
          gridPositionBeforeMap.layoutKey,
          selectedFileId,
        );
      }
    }
    clearRememberViewFocusTimer();
    return;
  }
  const position = gridPositionBeforeMap;
  gridPositionBeforeMap = null;
  if (previousMode !== 'map' || mode !== 'grid' || !position) return;

  await waitForGroupedGridLayout();
  const stillCurrent = () => isGridLayoutView.value
    && gridPositionBeforeMap === null
    && currentContentRequestId === position.requestId
    && !pendingScopeSelectionChange;
  if (!stillCurrent()) return;
  if (position.layoutKey && position.layoutKey === getCurrentViewLayoutKey()) {
    gridViewRef.value?.scrollToPosition(position.scrollTop);
  } else if (position.anchorId) {
    const index = await resolveRefreshedFileIndex(position.anchorId);
    if (index == null || index < 0 || !stillCurrent()) return;
    if (groupedModeActive.value) await scrollToGroupedFile(index);
    else gridViewRef.value?.scrollItemToTop(index);
  }
}, { flush: 'sync' });

const gridViewLayoutClass = computed(() => {
  const pos = config.settings.grid.previewPosition || 0;
  if (pos === 0) return 'flex-col';
  if (pos === 1) return 'flex-col-reverse';
  if (pos === 2) return 'flex-row';
  if (pos === 3) return 'flex-row-reverse';
  return 'flex-col';
});

// ai image search params
const currentImageSearchParams = ref({
  searchText: "",
  fileId: 0,
  threshold: 0,
});

function showEmptyContent(requestId: number) {
  if (requestId !== currentContentRequestId) return;
  clearSelectionForFileListUpdate();
  clearContentRows();
  totalFileCount.value = 0;
  totalFileSize.value = 0;
  contentCountIsAuthoritative.value = true;
  timelineData.value = [];
  lastVisibleRange = { start: -1, end: -1 };
  visibleRangeSeqId++;
  markDedupSourceUpdated(requestId);
  openImageViewer(0, false, true);
  isLoading.value = false;
  hasLoadedInitialResult.value = true;
  contentReady.value = true;
}

function showLoadingContent(requestId: number) {
  if (requestId !== currentContentRequestId) return;
  clearSelectionForFileListUpdate();
  clearContentRows();
  totalFileCount.value = 0;
  totalFileSize.value = 0;
  contentCountIsAuthoritative.value = false;
  timelineData.value = [];
  isLoading.value = true;
  contentReady.value = false;
}

// Similar Search Mode State
const tempViewMode = ref<'none' | 'similar' | 'album' | 'person' | 'camera' | 'lens' | 'location' | 'tag' | 'map' | 'sequence'>('none');
let suppressPersonContextRefresh = false;
const dedupQueryParams = computed(() => {
  return browserQuery(currentQueryParams.value);
});
const dedupCollectionId = computed(() =>
  currentQuerySource.value === 'collection' ? currentCollectionId.value : null
);
const dedupFileIds = computed(() =>
  currentQuerySource.value === 'search'
    ? [...currentSearchFileIds.value]
    : currentQuerySource.value === 'smart'
      ? dedupSmartFileIds.value
      : null
);

const dedupScanKey = computed(() => {
  if (dedupSourceVersion.value <= 0) return '';
  if (currentQuerySource.value === 'smart' && dedupFileIds.value === null) return '';
  return `lib:${libConfig._libraryId}|query:${JSON.stringify(dedupQueryParams.value)}|collection:${dedupCollectionId.value ?? ''}|files:${JSON.stringify(dedupFileIds.value)}|raw-pairs:${Boolean(config.settings.groupRawJpegPairs)}`;
});
const similarPhotoGroupingThreshold = computed(() => {
  const index = config.settings.similarPhotos?.groupingThresholdIndex ?? 1;
  return config.similarPhotoGroupingThresholds[index] ?? 0.93;
});
const similarViewVersion = ref(0);
const similarScanKey = ref('');
watch([dedupScanKey, similarPhotoGroupingThreshold], ([key, threshold]) => {
  similarScanKey.value = key
    ? `${key}|pair-scope:1|threshold:${threshold}|similar-view:${++similarViewVersion.value}`
    : '';
}, { immediate: true });

const currentTitleIcon = computed(() => {
  if (tempViewMode.value === 'sequence') return IconStack;
  if (libConfig.activePane === 'collection') return IconCollection;
  switch (tempViewMode.value) {
    case 'none':
      if (contentTitle.value) {
        switch (config.main.sidebarIndex) {
          case SIDEBAR.LIBRARY:
            switch (libConfig.library.item) {
              case LIB_ITEM.ALL: return IconFiles;
              case LIB_ITEM.FAV: return IconHeartFilled;
              case LIB_ITEM.RATINGS: return libConfig.rating.item > 0 || libConfig.rating.item === RATE.ALL ? IconStarFilled : IconStar;
              case LIB_ITEM.CULLING:
                return libConfig.culling.item === CULLING.PICK
                  ? IconFlagFilled
                  : libConfig.culling.item === CULLING.REJECT
                    ? IconFlagOff
                    : IconFlag;
              case LIB_ITEM.SUBJECTS: return getSubjectIcon(libConfig.library.smartId);
              case LIB_ITEM.TODAY: return IconCalendarDay;
              case LIB_ITEM.RECENT: return IconHistory;
              default: return IconFiles;
            }
          case SIDEBAR.ALBUM:
              return libConfig.album.selected || config.settings.showSubfolderFiles ? IconFolders : IconFolder;
          case SIDEBAR.SMART_ALBUM: return IconFolderCog;
          case SIDEBAR.SEARCH: return IconSearch;
          case SIDEBAR.CALENDAR:
            return config.calendar.view === 'months'
              ? IconCalendarMonth
              : config.calendar.view === 'days'
                ? IconCalendarDay
                : IconCalendar;
          case SIDEBAR.TAG: return IconTag;
          case SIDEBAR.PERSON: return IconPerson;
          case SIDEBAR.LOCATION: return IconLocation;
          case SIDEBAR.CAMERA: return config.camera.isCamera ? IconCamera : IconCameraAperture;
          default: return IconFiles;
        }
      }
      return null;
    case 'similar': return IconPhotoSearch;
    case 'album': return IconFolderSearch;
    case 'person': return IconPersonSearch;
    case 'camera': return IconCamera;
    case 'lens': return IconCameraAperture;
    case 'location': return IconLocation;
    case 'tag': return IconTag;
    default: return null;
  }
});

const backupState = ref<any>(null);

let unlistenAlbumAccessChanged: (() => void) | undefined;
let unlistenKeydown: () => void;
let unlistenImageViewer: () => void;
let unlistenImageEditor: (() => void) | null = null;
let unlistenMontage: (() => void) | null = null;
let unlistenFaceIndexProgress: (() => void) | null = null;
let unlistenFaceIndexFinished: (() => void) | null = null;
let unlistenClusterProgress: (() => void) | null = null;
let unlistenEmbeddingProgress: (() => void) | null = null;
let unlistenThumbGenProgress: (() => void) | null = null;
let unlistenThumbCatchupProgress: (() => void) | null = null;
let unlistenDedupScanProgress: (() => void) | null = null;
let unlistenSimilarScanProgress: (() => void) | null = null;
let unlistenImportOrganizeProgress: (() => void) | null = null;
let unlistenImportOrganizeFinished: (() => void) | null = null;
let unlistenModelDownloadProgress: (() => void) | null = null;
let unlistenThumbnailProgress: (() => void) | null = null;
const bgThumbGen = ref({ active: false, done: 0, total: 0 });
const bgThumbCatchup = ref({ active: false, paused: false, yielding: false, done: 0, total: 0 });
const fgThumbWave = ref({ active: false, done: 0, total: 0 });
function syncThumbnailActivity() {
  if (bgThumbGen.value.active) {
    activityStore.upsertTask({
      id: 'thumbnails',
      title: t('statusbar.activity.rendering_thumbnails'),
      current: bgThumbGen.value.done,
      total: bgThumbGen.value.total,
      status: 'running',
      priority: 30,
    });
    return;
  }
  if (fgThumbWave.value.active) {
    activityStore.upsertTask({
      id: 'thumbnails',
      title: t('statusbar.activity.rendering_thumbnails'),
      current: fgThumbWave.value.done,
      total: fgThumbWave.value.total,
      status: 'running',
      priority: 30,
    });
    return;
  }
  activityStore.removeTask('thumbnails');
}
function syncThumbCatchupActivity() {
  const s = bgThumbCatchup.value;
  if (!s.active) {
    activityStore.removeTask('thumb-catchup');
    return;
  }
  const paused = Boolean(s.paused);
  const yielding = !paused && Boolean(s.yielding);
  activityStore.upsertTask(
    {
      id: 'thumb-catchup',
      title: t('statusbar.activity.catching_up_thumbnails'),
      detail: paused
        ? t('statusbar.activity.paused')
        : yielding
          ? t('statusbar.activity.waiting_for_priority')
          : undefined,
      current: s.done,
      total: s.total,
      status: paused ? 'paused' : yielding ? 'queued' : 'running',
      priority: 55,
      actionLabel: paused ? t('statusbar.activity.resume') : t('statusbar.activity.pause'),
    },
    () => {
      void setBackgroundThumbCatchupPaused(!paused);
    },
  );
}
async function syncThumbCatchupStatus() {
  const status = await getBackgroundThumbCatchupStatus();
  if (status && status.active && (!libConfig._libraryId || !status.library_id || status.library_id === libConfig._libraryId)) {
    bgThumbCatchup.value = {
      active: true,
      paused: Boolean(status.paused),
      yielding: Boolean(status.yielding),
      done: Number(status.done || 0),
      total: Number(status.total || 0),
    };
  } else {
    bgThumbCatchup.value = { active: false, paused: false, yielding: false, done: 0, total: 0 };
  }
  syncThumbCatchupActivity();
}
const thumbnailWaveReporter = createDelayedWaveReporter({
  showDelayMs: 250,
  onChange: (state) => {
    fgThumbWave.value = state;
    syncThumbnailActivity();
  },
});
const bgEmbedding = ref({ active: false, done: 0, total: 0 });
watch(() => libConfig._libraryId, (newLibId) => {
  bgEmbedding.value = { active: false, done: 0, total: 0 };
  bgThumbGen.value = { active: false, done: 0, total: 0 };
  bgThumbCatchup.value = { active: false, paused: false, yielding: false, done: 0, total: 0 };
  fgThumbWave.value = { active: false, done: 0, total: 0 };
  thumbnailWaveReporter.update({ active: false, done: 0, total: 0 });
  activityStore.removeTask('album-scan');
  activityStore.removeTask('embedding');
  activityStore.removeTask('thumbnails');
  activityStore.removeTask('thumb-catchup');
  activityStore.removeTask('face-index');
  activityStore.removeTask('dedup-scan');
  activityStore.removeTask('similar-scan');
  activityStore.clearByPrefix('folder-scan:');
  if (newLibId) {
    void startBackgroundThumbCatchup(config.settings.thumbnailSize || 512);
  }
});
let unlistenLibraryTotalRefreshed: (() => void) | null = null;
let unlistenImportFilesAdded: (() => void) | null = null;
let unlistenImportFilesToFolder: (() => void) | null = null;
let unlistenPasteClipboard: (() => void) | null = null;

let resizeObserver: ResizeObserver | null = null;
let contentUpdateTimer: ReturnType<typeof setTimeout> | null = null;
let contentQueryRefreshPending = false;
let pendingScopeSelectionChange = false;
let sidebarCountRequestId = 0;

function scheduleContentRefresh(task: () => void) {
  if (contentUpdateTimer) {
    clearTimeout(contentUpdateTimer);
  }
  contentUpdateTimer = setTimeout(() => {
    contentUpdateTimer = null;
    task();
  }, 0);
}

function waitForContentLoadingPaint() {
  return new Promise<void>(resolve => {
    requestAnimationFrame(() => setTimeout(resolve, 0));
  });
}

function refreshContentFromSelectionChange() {
  // Filters/sorting/grouping retain the file by ID; a new scope starts at zero.
  if (!pendingScopeSelectionChange && !selectMode.value && selectedItemIndex.value >= 0) {
    rememberFocusedFileForPresentationRefresh();
  }

  if (!selectMode.value || selectedCount.value === 0) {
    scrollPosition.value = 0;
    gridViewRef.value?.scrollToPosition(0);
  }
  updateContent();
  // Reset ImageViewer context if open (without focusing/showing it)
  openImageViewer(selectedItemIndex.value, false, true);
}

onMounted(() => {
  if (gridScrollContainerRef.value) {
    resizeObserver = new ResizeObserver((entries) => {
      for (const entry of entries) {
        containerHeight.value = entry.contentRect.height;
        containerWidth.value = entry.contentRect.width;
      }
    });
    resizeObserver.observe(gridScrollContainerRef.value);

    // Initial values
    containerHeight.value = gridScrollContainerRef.value.clientHeight;
    containerWidth.value = gridScrollContainerRef.value.clientWidth;
  }

  migrateRightPanelWidthToPixels();
  window.addEventListener('resize', handleWindowResize);
  window.addEventListener('beforeunload', rememberViewFocus);
  window.addEventListener('pagehide', rememberViewFocus);
  document.addEventListener('visibilitychange', handleVisibilityChange);
});

onBeforeUnmount(() => {
  rememberViewFocus();
  clearRememberViewFocusTimer();
  fileImportDisposed = true;
  selectionAccessRequest++;
  if (selectionAccessTimer) clearTimeout(selectionAccessTimer);
  stopSlideShow();
  clearRightPanelAnimationTimer();
  if (contentUpdateTimer) {
    clearTimeout(contentUpdateTimer);
    contentUpdateTimer = null;
  }
  window.removeEventListener('resize', handleWindowResize);
  window.removeEventListener('beforeunload', rememberViewFocus);
  window.removeEventListener('pagehide', rememberViewFocus);
  document.removeEventListener('visibilitychange', handleVisibilityChange);
  if (resizeObserver) {
    resizeObserver.disconnect();
  }
  if (unlistenKeydown) unlistenKeydown();
  if (unlistenImageViewer) unlistenImageViewer();
  if (unlistenImageEditor) unlistenImageEditor();
  if (unlistenLibraryTotalRefreshed) unlistenLibraryTotalRefreshed();
  if (unlistenImportFilesAdded) unlistenImportFilesAdded();
});

async function refreshImportedAlbumContent(albumId: number) {
  if (
    config.main.sidebarIndex !== SIDEBAR.ALBUM
    || Number(libConfig.album.id || 0) !== albumId
  ) return;

  const requestId = ++currentContentRequestId;
  if (libConfig.album.selected) {
    await getFileList({ searchAllSubfolders: libConfig.album.folderPath }, requestId);
    return;
  }

  const folderPath = libConfig.album.folderPath || '';
  if (!folderPath) return;
  await getFileList(
    config.settings.showSubfolderFiles
      ? { searchAllSubfolders: folderPath }
      : { searchFolder: folderPath },
    requestId,
  );
}

async function handleImportFilesAdded(event: any) {
  const albumId = Number(event.payload?.albumId || 0);
  const libraryId = libConfig._libraryId;
  if (config.settings.groupRawJpegPairs && libraryId) {
    try {
      await reconcileRawJpegPairs(libraryId, true);
    } catch (error) {
      console.error('Failed to reconcile RAW pairs after import:', error);
    }
    if (libraryId !== libConfig._libraryId) return;
  }
  await refreshImportedAlbumContent(albumId);
}

// New event handlers for GridView
function handleItemClicked(
  index: number,
  modifiers: { shiftKey?: boolean; metaKey?: boolean; ctrlKey?: boolean } = {}
) {
  if (!ensureGroupedFileAtIndex(index)) return;
  explicitGridSelectionVersion++;
  if (viewFocusRestoreEntry) {
    if (pendingFocusedFileId === viewFocusRestoreEntry.fileId) pendingFocusedFileId = null;
    viewFocusRestoreEntry = null;
    flushDeferredVisibleRange();
  }
  const shiftKey = !!modifiers.shiftKey;
  const toggleSelection = !!(modifiers.metaKey || modifiers.ctrlKey);

  if (!selectMode.value && shiftKey && selectedItemIndex.value >= 0 && selectedItemIndex.value !== index) {
    checkUnsavedChanges(() => {
      void selectRangeFromSingleSelection(selectedItemIndex.value, index);
    });
    return;
  }

  if (!selectMode.value && toggleSelection && selectedItemIndex.value >= 0) {
    checkUnsavedChanges(() => {
      const anchorIndex = selectedItemIndex.value;
      handleSelectMode(true);
      setItemSelected(anchorIndex, true);

      selectedItemIndex.value = index;
      if (index !== anchorIndex) {
        void handleItemSelectToggled(index);
      }
    });
    return;
  }

  if (index === selectedItemIndex.value) {
    if (selectMode.value) {
      void handleItemSelectToggled(index, shiftKey);
    }
    return;
  }
  
  checkUnsavedChanges(() => {
    selectedItemIndex.value = index;
    if (selectMode.value) {
      void handleItemSelectToggled(index, shiftKey);
    } else {
      lastSelectedIndex.value = index;
    }
  });
}

// Quick-preview click from the thumbnail overlay in multi-select mode.
function handleItemPreview(index: number) {
  handleItemDblClicked(index);
}

// Double click grid view item
function handleItemDblClicked(
  index: number,
  modifiers: { shiftKey?: boolean; metaKey?: boolean; ctrlKey?: boolean } = {}
) {
  if (!ensureGroupedFileAtIndex(index)) return;
  const openInNewWindow = !!(
    modifiers.shiftKey || modifiers.metaKey || modifiers.ctrlKey
  );
  if (openInNewWindow) {
    checkUnsavedChanges(() => {
      selectedItemIndex.value = index;
      openImageViewer(index, true);
    });
    return;
  }

  if (index === selectedItemIndex.value) {
    if (!isFilmstripView.value) {
      // quick view
      showQuickView.value = true;
      quickViewZoomFit.value = true;
    }
    return;
  }
  
  checkUnsavedChanges(() => {
    selectedItemIndex.value = index;

    if (!isFilmstripView.value) {
      // quick view
      showQuickView.value = true;
      quickViewZoomFit.value = true;
    }
  });
}

// Track last selected index for shift-click range selection
const lastSelectedIndex = ref(-1);
const keyboardSelectionAnchorIndex = ref(-1);

async function hydrateSelectionRange(startIndex: number, endIndex: number) {
  const start = Math.max(0, Math.min(startIndex, endIndex));
  const end = Math.min(fileList.value.length - 1, Math.max(startIndex, endIndex));
  if (start > end) return false;

  if (groupedModeActive.value) {
    const rowStart = getGroupedRowIndexForFileIndex(start);
    const rowEnd = getGroupedRowIndexForFileIndex(end);
    if (rowStart < 0 || rowEnd < 0) return false;
    await fetchGroupedRowsRange(Math.min(rowStart, rowEnd), Math.max(rowStart, rowEnd) + 1);
    for (let i = start; i <= end; i++) {
      if (!isRealFileItem(fileList.value[i]) && !ensureGroupedFileAtIndex(i)) {
        return false;
      }
    }
    return true;
  }

  const hasPlaceholders = fileList.value
    .slice(start, end + 1)
    .some(isPendingFileItem);
  return !hasPlaceholders || await hydrateRangeForSelection(start, end + 1);
}

async function selectRangeFromSingleSelection(anchorIndex: number, targetIndex: number) {
  const start = Math.min(anchorIndex, targetIndex);
  const end = Math.max(anchorIndex, targetIndex);
  if (!await hydrateSelectionRange(start, end)) {
    toast.error(t('info_panel.selection_load_failed'));
    return;
  }

  clearLoadedSelectionFlags();
  resetSelectionSummary();
  groupSelectedCountMap.value = {};
  groupSelectedSizeMap.value = {};
  selectMode.value = true;
  showQuickView.value = false;
  stopSlideShow();

  for (let i = start; i <= end; i++) {
    if (isRealFileItem(fileList.value[i])) {
      setItemSelected(i, true);
    }
  }

  selectedItemIndex.value = targetIndex;
  lastSelectedIndex.value = targetIndex;
}

async function handleItemSelectToggled(index: number, shiftKey: boolean = false) {
  if (!isSequenceCollapsedView.value && !ensureGroupedFileAtIndex(index)) return;
  const list = activeFileList.value;
  const targetItem = list[index];
  if (!targetItem) return;

  if (shiftKey && lastSelectedIndex.value !== -1 && lastSelectedIndex.value !== index) {
    // Range selection: select all items between lastSelectedIndex and index
    const start = Math.min(lastSelectedIndex.value, index);
    const end = Math.max(lastSelectedIndex.value, index);
    
    // Set all items in range to the same selection state as the target item
    const targetState = !targetItem.isSelected;
    if (!isSequenceCollapsedView.value && !await hydrateSelectionRange(start, end)) {
      toast.error(t('info_panel.selection_load_failed'));
      return;
    }
    for (let i = start; i <= end; i++) {
      if (isRealFileItem(list[i])) {
        setItemSelected(i, targetState);
      }
    }
  } else {
    // Single toggle
    setItemSelected(index, !targetItem.isSelected);
  }

  // Checkbox clicks do not bubble to handleItemClicked. Keep the operated
  // thumbnail as the current item even when this click unchecks it.
  selectedItemIndex.value = index;
  
  // Update last selected index
  lastSelectedIndex.value = index;
}

function toggleKeyboardSelection(direction: 'prev' | 'next' | 'up' | 'down') {
  if (getActivePreviewMode() !== 'none') return false;

  const currentIndex = selectedItemIndex.value;
  const listLength = activeFileList.value.length;
  const vertical = direction === 'up' || direction === 'down';
  const nextIndex = vertical
    ? usesGeometryNavigation.value
      ? gridViewRef.value?.getNextItemIndex(currentIndex, direction) ?? -1
      : Math.max(0, Math.min(listLength - 1,
        currentIndex + (direction === 'down' ? 1 : -1) * (gridViewRef.value?.getColumnCount() || 1)))
    : direction === 'next' ? currentIndex + 1 : currentIndex - 1;
  if (currentIndex < 0 || nextIndex < 0 || nextIndex >= listLength || nextIndex === currentIndex) return false;
  const requestId = currentContentRequestId;

  checkUnsavedChanges(() => {
    void (async () => {
      if (keyboardSelectionAnchorIndex.value < 0) {
        keyboardSelectionAnchorIndex.value = currentIndex;
      }

      if (!selectMode.value) {
        handleSelectMode(true);
      }

      const start = Math.min(keyboardSelectionAnchorIndex.value, nextIndex);
      const end = Math.max(keyboardSelectionAnchorIndex.value, nextIndex);
      if (!await hydrateSelectionRange(start, end)) {
        if (requestId !== currentContentRequestId) return;
        toast.error(t('info_panel.selection_load_failed'));
        return;
      }
      if (requestId !== currentContentRequestId || !selectMode.value) return;
      for (let i = start; i <= end; i++) {
        if (isRealFileItem(fileList.value[i])) {
          setItemSelected(i, true);
        }
      }

      selectedItemIndex.value = nextIndex;
      lastSelectedIndex.value = nextIndex;
    })();
  });
  return true;
}

async function handleDateGroupSelect({ startIndex, endIndex, selected }: { startIndex: number; endIndex: number; selected: boolean }) {
  if (!selectMode.value) return;
  const start = Math.max(0, Math.min(Number(startIndex || 0), fileList.value.length));
  const end = Math.max(start, Math.min(Number(endIndex || start), fileList.value.length));
  if (start >= end) return;

  const needsLoad = fileList.value.slice(start, end).some(isPendingFileItem);
  if (needsLoad) {
    await fetchDataRange(start, end);
  }

  for (let i = start; i < end; i++) {
    if (isRealFileItem(fileList.value[i])) {
      setItemSelected(i, selected);
    }
  }

  lastSelectedIndex.value = selected ? start : -1;
}

async function handleGroupSelectToggled(groupRow: any, selected: boolean) {
  const groupId = String(groupRow?.group_id || '');
  if (!groupId || groupSelectionLoading.value[groupId]) return;

  groupSelectionLoading.value = {
    ...groupSelectionLoading.value,
    [groupId]: true,
  };

  try {
    const ids = await getCachedGroupFileIds(groupId);
    if (!ids || ids.length === 0) return;

    selectMode.value = true;
    const idSet = new Set(ids.map(id => Number(id)).filter(id => Number.isFinite(id) && id > 0));
    const loadedById = new Map<number, number>();
    fileList.value.forEach((file, index) => {
      const fileId = Number(file?.id || 0);
      if (fileId) loadedById.set(fileId, index);
    });

    for (const fileId of idSet) {
      if (selected) selectedFileIds.add(fileId);
      else selectedFileIds.delete(fileId);

      const index = loadedById.get(fileId);
      if (index === undefined) continue;
      const file = fileList.value[index];
      if (isRealFileItem(file)) {
        file.isSelected = selected;
      }
    }

    const currentGroupCount = Number(groupSelectedCountMap.value[groupId] || 0);
    const currentGroupSize = Number(groupSelectedSizeMap.value[groupId] || 0);
    const nextGroupCount = selected ? Number(groupRow.count || idSet.size) : 0;
    const nextGroupSize = selected ? Number(groupRow.size || groupMetaMap.get(groupId)?.size || 0) : 0;
    updateGroupSelectedCount(groupId, nextGroupCount);
    updateGroupSelectedSize(groupId, nextGroupSize);
    selectedCount.value = Math.max(0, selectedCount.value + (nextGroupCount - currentGroupCount));
    selectedSize.value = Math.max(0, selectedSize.value + (nextGroupSize - currentGroupSize));

    if (selected) {
      let firstFileIndex = 0;
      for (const group of groupedTimelineGroups.value) {
        if (String(group.groupId) === groupId) {
          selectedItemIndex.value = firstFileIndex;
          lastSelectedIndex.value = firstFileIndex;
          break;
        }
        firstFileIndex += Number(group.count || 0);
      }
    }

    syncSelectionVersions();
  } catch (error) {
    console.error('handleGroupSelectToggled error:', error);
    toast.error(t('info_panel.selection_load_failed'));
  } finally {
    groupSelectionLoading.value = {
      ...groupSelectionLoading.value,
      [groupId]: false,
    };
  }
}

async function getCachedGroupFileIds(groupId: string) {
  const cached = groupFileIdsCache.get(groupId);
  if (cached) return cached;

  const result = currentQuerySource.value === 'collection' && currentCollectionId.value
    ? await getCollectionGroupFileIds(currentCollectionId.value, getGroupingQueryParams(), groupId)
    : currentQuerySource.value === 'smart' && currentSmartQueryParams.value
      ? await getSmartGroupFileIds(getGroupingQueryParams(), groupId)
      : await getGroupFileIds(getGroupingQueryParams(), groupId);
  const ids = Array.isArray(result)
    ? result
    : Array.isArray(result?.file_ids)
      ? result.file_ids
      : Array.isArray(result?.fileIds)
        ? result.fileIds
        : [];
  const normalized = ids.map((id: any) => Number(id)).filter((id: number) => Number.isFinite(id) && id > 0);
  groupFileIdsCache.set(groupId, normalized);
  for (const id of normalized) fileIdToGroupId.set(id, groupId);
  return normalized;
}

let selectionFocusRequest = 0;
async function focusSelectionPreview(fileId: number) {
  const request = ++selectionFocusRequest;
  const contentRequest = currentContentRequestId;
  const stillCurrent = () => request === selectionFocusRequest
    && contentRequest === currentContentRequestId && selectMode.value;
  const index = await resolveFileIndexForDedup(Number(fileId));
  if (!stillCurrent() || index < 0) return;
  await restoreRefreshedFileSelection(index, stillCurrent);
}

function unselectFileFromSelection(fileId: number) {
  const targetId = Number(fileId);
  const file = fileList.value.find(item => Number(item?.id || 0) === targetId);
  if (!file) return;
  const index = fileList.value.indexOf(file);
  setItemSelected(index, false);
}

async function handleTimelineSelectItem(index: number) {
  if (groupedModeActive.value) {
    if (index < 0 || index >= totalRowCount.value) return;
    const fileIndex = getGroupedFileIndexForRowIndex(index);
    if (fileIndex < 0 || fileIndex >= fileList.value.length) return;
    const rowIndex = getGroupedRowIndexForFileIndex(fileIndex);
    if (rowIndex >= 0) {
      await fetchGroupedRowsRange(rowIndex, rowIndex + 1);
    }
    if (!ensureGroupedFileAtIndex(fileIndex)) return;
    if (fileIndex === selectedItemIndex.value) return;

    checkUnsavedChanges(() => {
      selectedItemIndex.value = fileIndex;
      if (!selectMode.value) {
        lastSelectedIndex.value = fileIndex;
      }
    });
    return;
  }

  if (index < 0 || index >= fileList.value.length) return;
  if (index === selectedItemIndex.value) return;

  checkUnsavedChanges(() => {
    selectedItemIndex.value = index;
  });
}

function currentOriginalsUnavailable() {
  if (selectMode.value && selectionHasUnavailable.value) return true;
  const files = selectMode.value ? getActionableSelectedItems() : [activeSelectedFile.value];
  return files.some(isOriginalUnavailable);
}
async function requireOriginalFiles(files: any[]) {
  if (files.some(isOriginalUnavailable)) {
    toast.warning(t('offline.requires_original'));
    return false;
  }
  const libraryId = libConfig._libraryId;
  for (let i = 0; i < files.length; i += 8) {
    const results = await Promise.all(files.slice(i, i + 8).map(async file => {
      if (!file?.file_path) return false;
      try {
        const available = await checkFileAccessibility(file.file_path);
        if (libraryId === libConfig._libraryId) setFileAccessibility(file.file_path, available);
        return available;
      } catch { return false; }
    }));
    if (libraryId !== libConfig._libraryId) return false;
    if (results.some(available => !available)) {
      toast.warning(t('offline.requires_original'));
      return false;
    }
  }
  return true;
}
async function requireCurrentOriginals() {
  const files = selectMode.value ? await getActionableSelectedItemsForAction() : [activeSelectedFile.value].filter(Boolean);
  return !!files?.length && await requireOriginalFiles(files);
}

const batchRenameSelection = ref<{ files: any[]; libraryId: string } | null>(null);
let batchRenameOpening = false;
async function openBatchRename() {
  if (batchRenameSelection.value || batchRenameOpening || selectedCount.value === 0) return;
  batchRenameOpening = true;
  const libraryId = libConfig._libraryId;
  const requestId = currentContentRequestId;
  const selectedIds = new Set(selectedFileIds);
  try {
    const byId = new Map(getActionableSelectedItems()
      .filter(file => selectedIds.has(Number(file.id)))
      .map(file => [Number(file.id), file]));
    const orderedIds = byId.size === selectedIds.size
      ? Array.from(byId.keys())
      : await getCurrentQueryFileIds();
    if (!Array.isArray(orderedIds) || libraryId !== libConfig._libraryId || requestId !== currentContentRequestId || !selectMode.value) return;
    if (selectedIds.size !== selectedFileIds.size || Array.from(selectedIds).some(id => !selectedFileIds.has(id))) return;
    const files = orderedIds.filter(id => selectedIds.has(Number(id)))
      .map(id => byId.get(Number(id)) || { id: Number(id) });
    if (files.length !== selectedIds.size) { toast.error(t('info_panel.selection_load_failed')); return; }
    batchRenameSelection.value = { files, libraryId };
  } catch (error) {
    toast.error(String(error));
  } finally { batchRenameOpening = false; }
}
function onBatchRenameDone(result: any) {
  const selection = batchRenameSelection.value;
  batchRenameSelection.value = null;
  if (!selection || selection.libraryId !== libConfig._libraryId) return;
  fileInfoRevision.value++;
  toast.success(t('msgbox.batch_rename.success', { count: result.items.length }));
  refreshContentFromSelectionChange();
}

function clickRename() {
  if (currentOriginalsUnavailable()) return;
  // Skip while an inline input is active (e.g. FileInfo rename, where Enter confirms the edit).
  if (uiStore.inputStack.length > 0) return;
  if (selectMode.value) { void openBatchRename(); return; }
  renamingFileName.value = extractFileName(activeSelectedFile.value.name);
  showRenameMsgbox.value = true;
}

async function clickSetAlbumCover() {
  const file = activeSelectedFile.value;
  const albumId = libConfig.album.id || file?.album_id;
  
  if (file && albumId) {
    try {
      const result = await setAlbumCover(albumId, file.id);
      if (result === null) throw new Error('Failed to update album cover');
      await tauriEmit('album-cover-changed', { albumId: albumId, fileId: file.id });
      toast.success(localeMsg.value.tooltip.set_album_cover.success);
    } catch (error) {
      toast.error(localeMsg.value.tooltip.set_album_cover.failed);
    }
  }
}

async function clickSetDesktopWallpaper() {
  const file = activeSelectedFile.value;
  if (!file?.file_path || !await requireOriginalFiles([file])) return;
  const companionPath = file.media_subtype === 'raw_jpeg_pair'
    ? String(file.live_photo_video_path || '')
    : null;
  try {
    await setDesktopWallpaper(file.file_path, companionPath || null);
    toast.success(localeMsg.value.tooltip.set_desktop_wallpaper.success);
  } catch (error) {
    console.error('Failed to set desktop wallpaper:', error);
    toast.error(localeMsg.value.tooltip.set_desktop_wallpaper.failed);
  }
}

function handleItemAction(payload: { action: string, index: number }) {
  if (isSlideShow.value || isUpdatingRawGrouping.value) return;

  const { action, index } = payload;
  if (index >= 0) selectedItemIndex.value = index; // Panel actions have no thumbnail index.
  if (currentOriginalsUnavailable() && requiresOriginalAction(action)) return;

  const actionMap = {
    'open': () => openImageViewer(selectedItemIndex.value, true),
    'print': () => void printImage(selectedItemIndex.value),
    'edit': () => void openImageEditor(selectedItemIndex.value),
    'open-external-app': () => {
      void openInExternalApp();
    },
    'compare-selected-images': () => {
      const files = getActionableSelectedItems().filter(item => item.file_type === 1 || item.file_type === 3);
      if (files.length < 2) return;
      void openImageViewer(0, true, false, {
        files,
        forceSplitCount: files.length === 2 ? 2 : 4,
      });
    },
    'create-montage': () => void openMontage(),
    'copy': () => void clickCopyImages(activeSelectedFile.value),
    'rename': clickRename,
    'move-within-library': () => showMoveTo.value = true,
    'move-to-folder': () => void onMoveToFolder(),
    'copy-to-folder': () => void onCopyToFolder(),
    'trash': () => openFileDeletion(),
    'delete-permanently': () => openFileDeletion('permanent'),
    'remove-from-collection': () => {
      if (currentCollectionId.value) {
        void removeFileFromCurrentCollection(selectedItemIndex.value);
      }
    },
    'reveal': () => revealFile(activeSelectedFile.value),
    'refresh-file-info': () => selectMode.value ? startSelectedFileRefresh() : void updateFile(activeSelectedFile.value, true),
    'save-xmp': async () => {
      const ids = selectMode.value
        ? Array.from(selectedFileIds)
        : [activeSelectedFile.value?.id].filter(Boolean);
      if (!ids.length) return;
      try {
        const result = await saveXmpMetadata(ids, libConfig._libraryId);
        if (result.savedIds.length) toast.success(t('menu.file.xmp_save_success', { count: result.savedIds.length }));
        if (result.failures.length) {
          toast.error(t('menu.file.xmp_save_failed', { count: result.failures.length }) + ': ' + result.failures[0].error);
        }
      } catch (error) { toast.error(String(error)); }
    },
    'read-xmp': () => {
      const ids = selectMode.value
        ? Array.from(selectedFileIds)
        : [activeSelectedFile.value?.id].filter(Boolean);
      if (!ids.length) return;
      pendingReadXmpIds.value = ids.map(Number);
    },
    'favorite-all': () => void selectModeSetFavorites(true),
    'unfavorite-all': () => void selectModeSetFavorites(false),
    'remove-selected-from-collection': () => void removeSelectedFromCollection(),
    'favorite': toggleFavorite,
    'rotate': clickRotate,
    'info': toggleInfoPanel,
    'tag': clickTag,
    'add-to-collection': clickAddToCollection,
    'comment': () => openCommentEditor(),
    'search-similar': () => enterSimilarSearchMode(activeSelectedFile.value),
    'explore-same-folder': () => enterAlbumPreviewMode(activeSelectedFile.value),
    'find-person': () => {
      enterPersonSearchMode(activeSelectedFile.value);
    },
    'set-album-cover': clickSetAlbumCover,
    'set-desktop-wallpaper': () => void clickSetDesktopWallpaper(),
  };

  const run = (handler: () => void | Promise<void>) => {
    if (index !== selectedItemIndex.value) {
      checkUnsavedChanges(() => { void handler(); });
    } else {
      void handler();
    }
  };
  dispatchFileAction(action, actionMap as Record<string, () => void | Promise<void>>, {
    run,
    onRating: (rating) => {
      void (selectMode.value ? selectModeSetRatings(rating) : setSelectedFileRating(rating));
    },
    onCulling: (cullingFlag) => {
      if (selectMode.value) {
        void selectModeSetCullingFlags(cullingFlag);
      } else {
        void setSelectedFileCullingFlag(cullingFlag);
      }
    },
    onExternalApp: (appId) => { void openInExternalApp(appId); },
    onManageExternalApps: () => { showExternalAppsDialog.value = true; },
  });
}

function requestNavigate(direction: 'prev' | 'next') {
  checkUnsavedChanges(() => {
    const viewer = showQuickView.value ? quickViewMediaRef.value : (isFilmstripView.value ? filmStripMediaRef.value : null);
    
    if (direction === 'next') {
      if (viewer) {
        viewer.triggerNext();
      } else {
        performNavigate('next');
      }
    } else {
      if (viewer) {
        viewer.triggerPrev();
      } else {
        performNavigate('prev');
      }
    }
  });
}

function performNavigate(direction: 'prev' | 'next') {
  checkUnsavedChanges(() => {
    if (direction === 'next') {
      if (selectedItemIndex.value < activeFileList.value.length - 1) {
        selectedItemIndex.value += 1;
      }
    } else {
      if (selectedItemIndex.value > 0) {
        selectedItemIndex.value -= 1;
      }
    }
  });
}

// The custom scrollbar maps item offsets onto the grid's real scroll range.
// Both directions must use the same rendered total/viewport height; otherwise
// dragging the thumb jumps because the scroll event maps it back differently.
function gridScrollPadding() {
  const scale = Number(config.settings.scale || 1);
  return { top: 48 * scale, bottom: (config.settings.showStatusBar ? 32 : 4) * scale };
}

function getGridScrollMetrics(): { scrollHeight: number; clientHeight: number } | null {
  const metrics = gridViewRef.value?.getScrollMetrics?.();
  return metrics && metrics.scrollHeight > 0 && metrics.clientHeight > 0 ? metrics : null;
}

function updateScrollPosition(currentScrollTop: number, currentScrollHeight: number) {
    if (!isFilmstripView.value) {
      const metrics = getGridScrollMetrics();
      // Determine effective scroll height: the rendered scroller wins over the
      // estimated layout height so drag and scroll agree on the total height.
      let scrollHeight = currentScrollHeight || metrics?.scrollHeight || 0;
      if (!scrollHeight) {
         const totalRows = Math.ceil(scrollbarTotal.value / columnCount.value);
         const padding = gridScrollPadding();
         const contentHeight = layoutContentHeight.value > 0
            ? layoutContentHeight.value 
            : (totalRows * itemSize.value);
         scrollHeight = contentHeight + padding.top + padding.bottom;
      }

      const viewportHeight = metrics?.clientHeight || containerHeight.value;
      const maxScrollTop = Math.max(0, scrollHeight - viewportHeight);
      
      if (maxScrollTop <= 0) {
        scrollPosition.value = 0;
      } else {
        const ratio = Math.min(1, Math.max(0, currentScrollTop / maxScrollTop));
        const maxIndex = Math.max(1, scrollbarTotal.value - scrollbarPageSize.value);
        scrollPosition.value = Math.round(ratio * maxIndex);
      }
    } else if (isFilmstripView.value) {
      // Fallback for filmstrip or other layouts (horizontal)
      const rowIndex = Math.floor(currentScrollTop / itemSize.value);
      scrollPosition.value = rowIndex * columnCount.value;
    }
}

function handleGridScroll(event: any) {
  if (event && event.target) {
    timelineScrollActivity.value++;
    updateScrollPosition(
        event.target.scrollTop, 
        event.target.scrollHeight
    );
    scheduleRememberViewFocus();
  }
}

function handleLayoutUpdate({ height }: { height: number }) {
  layoutContentHeight.value = height;
  if (gridViewRef.value) {
    updateScrollPosition(gridViewRef.value.getScrollTop(), 0);
  }
}

function markDedupSourceUpdated(requestId?: number) {
  if (requestId !== undefined && requestId !== currentContentRequestId) {
    return;
  }
  dedupSourceVersion.value += 1;
}

function handleScrollUpdate(newIndex: number) {
  scrollPosition.value = newIndex;
  
  if (!isFilmstripView.value && gridViewRef.value) {
    // Calculate ratio (0 to 1)
    const maxIndex = Math.max(1, scrollbarTotal.value - scrollbarPageSize.value);
    const ratio = Math.min(1, Math.max(0, newIndex / maxIndex));
    
    // Use the rendered scroller's total/viewport height, exactly as
    // updateScrollPosition reads it back, so the thumb does not jump while dragging.
    const metrics = getGridScrollMetrics();
    let maxScrollTop = 0;
    if (metrics) {
      maxScrollTop = Math.max(0, metrics.scrollHeight - metrics.clientHeight);
    } else {
      // Use reported layout height when available; date headers also affect normal grid height.
      const totalRows = Math.ceil(scrollbarTotal.value / columnCount.value);
      const padding = gridScrollPadding();
      const contentHeight = layoutContentHeight.value > 0
        ? layoutContentHeight.value
        : (totalRows * itemSize.value);
      const totalHeight = contentHeight + padding.top + padding.bottom;
      maxScrollTop = Math.max(0, totalHeight - containerHeight.value);
    }
    
    const newScrollTop = ratio * maxScrollTop;
    
    gridViewRef.value.scrollToPosition(newScrollTop);
  } else if (gridScrollContainerRef.value) {
    // For filmstrip or other layouts, fallback to simple calculation or existing logic
    // But filmstrip uses horizontal scroll, handled differently.
    // This block might be for fallback.
    const rowIndex = Math.floor(newIndex / columnCount.value);
    const newScrollTop = rowIndex * itemSize.value;
    gridScrollContainerRef.value.scrollTop = newScrollTop;
  }
}

// Keyboard navigation actions
const keyActions = {
  ArrowDown: () => {
    if (getActivePreviewMode() !== 'none') return;
    checkUnsavedChanges(() => {
      if (gridViewRef.value) {
        if (usesGeometryNavigation.value) {
          // Use geometry-aware navigation for variable-sized layouts.
          const nextIndex = gridViewRef.value.getNextItemIndex(selectedItemIndex.value, 'down');
          selectedItemIndex.value = nextIndex !== -1 ? nextIndex : selectedItemIndex.value;
        } else {
          selectedItemIndex.value = Math.min(selectedItemIndex.value + gridViewRef.value.getColumnCount(), fileList.value.length - 1);
        }
      }
    });
  },
  ArrowUp: () => {
    if (getActivePreviewMode() !== 'none') return;
    checkUnsavedChanges(() => {
      if (gridViewRef.value) {
        if (usesGeometryNavigation.value) {
          // Use geometry-aware navigation for variable-sized layouts.
          const nextIndex = gridViewRef.value.getNextItemIndex(selectedItemIndex.value, 'up');
          selectedItemIndex.value = nextIndex !== -1 ? nextIndex : selectedItemIndex.value;
        } else {
          selectedItemIndex.value = Math.max(selectedItemIndex.value - gridViewRef.value.getColumnCount(), 0);
        }
      }
    });
  },
  Home: () => {
    checkUnsavedChanges(() => {
      selectedItemIndex.value = 0;
    });
  },
  End: () => {
    checkUnsavedChanges(() => {
      selectedItemIndex.value = fileList.value.length - 1;
    });
  },
};

// Local keydown handler for navigation (prevents default browser behavior)
function handleLocalKeyDown(event: KeyboardEvent) {
  if (event.defaultPrevented || isUpdatingRawGrouping.value) return;

  // Do not intercept editing shortcuts while typing.
  const target = event.target as HTMLElement;
  if (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable) {
    return;
  }

  // Check if there are modal dialogs
  if (uiStore.inputStack.length > 0) {
    return;
  }

  if (matchesShortcut('file.paste', event, shortcutPlatform)) {
    event.preventDefault();
    void pasteClipboardImage();
    return;
  }

  if (uiStore.activePane === 'left-sidebar') {
    return;
  }

  if (isMapVisible.value && (event.key === 'Space' || event.key === ' ')) {
    event.preventDefault();
    return;
  }

  if (event.key === 'Shift') {
    if (selectedItemIndex.value >= 0) {
      keyboardSelectionAnchorIndex.value = selectedItemIndex.value;
    }
    return;
  }

  if (selectMode.value && matchesShortcut('file.selectNone', event, shortcutPlatform)) {
    event.preventDefault();
    selectNoneInCurrentList();
    return;
  }

  if (selectMode.value && matchesShortcut('file.invertSelection', event, shortcutPlatform)) {
    event.preventDefault();
    void invertSelectionInCurrentList();
    return;
  }

  if (matchesShortcut('meta.info', event, shortcutPlatform)) {
    event.preventDefault();
    toggleInfoPanel();
    return;
  }

  if (showQuickView.value && activeSelectedFile.value?.file_type !== 2 && (event.key === ' ' || event.key === 'Space') && matchesShortcut('view.quickPreview', event, shortcutPlatform)) {
    event.preventDefault();
    // macOS dispatches this shortcut through the capture/global channel.
    if (!isMac && !event.repeat) closeQuickPreview();
    return;
  }

  if (matchesShortcut('view.close', event, shortcutPlatform)) {
    // Close Quick Preview in one step, even in fullscreen. Unmount restores
    // the native window while preserving the saved fullscreen preference.
    if (showQuickView.value) {
      event.preventDefault();
      closeQuickPreview();
      return;
    }
    // Filmstrip is an embedded layout, so Escape returns to that layout.
    const preview = getActivePreviewMediaRef();
    if (preview?.isFullScreen) {
      event.preventDefault();
      void preview.exitPreviewFullScreen();
      return;
    }
    if (selectMode.value) {
      if (selectionPanelOpen.value) config.rightPanel.show = false;
      handleSelectMode(false);
      event.preventDefault();
      return;
    }
    if (tempViewMode.value !== 'none') {
      exitTempViewMode();
      event.preventDefault();
      return;
    } else if (config.rightPanel.show) {
      config.rightPanel.show = false;
      event.preventDefault();
      return;
    }
  }

  if (matchesShortcut('file.selectAll', event, shortcutPlatform)) {
    event.preventDefault();
    void selectAllInCurrentList();
    return;
  }

  if (selectedItemIndex.value < 0 || fileList.value.length === 0) {
    return;
  }

  // Keep only close and background shortcuts available during slideshow.
  if (
    isSlideShow.value &&
    !matchesShortcut('view.close', event, shortcutPlatform) &&
    !matchesShortcut('view.cycleBackground', event, shortcutPlatform) &&
    getMatchedViewBackground(event) === null
  ) {
    return;
  }

  const ratingShortcut = getMatchedRating(event);
  if (ratingShortcut !== null) {
    event.preventDefault();
    if (selectMode.value && selectedCount.value === 0) return;
    if (selectMode.value) {
      void selectModeSetRatings(ratingShortcut);
    } else {
      if (!event.repeat) void setSelectedFileRating(ratingShortcut, event.shiftKey);
    }
    return;
  }

  const cullingShortcut = getMatchedCulling(event);
  if (cullingShortcut !== null) {
    event.preventDefault();
    if (selectMode.value && selectedCount.value === 0) return;
    if (selectMode.value) {
      void selectModeSetCullingFlags(cullingShortcut);
    } else {
      if (!event.repeat) void setSelectedFileCullingFlag(cullingShortcut, event.shiftKey);
    }
    return;
  }

  if (matchesShortcut('file.searchSimilar', event, shortcutPlatform)) {
    event.preventDefault();
    if (selectMode.value && selectedCount.value === 0) return;
    enterSimilarSearchMode(activeSelectedFile.value);
    return;
  }

  if (matchesShortcut('file.openExternalApp', event, shortcutPlatform)) {
    event.preventDefault();
    if (selectMode.value && selectedCount.value === 0) return;
    void openInExternalApp();
    return;
  }

  if (matchesShortcut('file.reveal', event, shortcutPlatform)) {
    event.preventDefault();
    if (selectMode.value && selectedCount.value === 0) return;
    if (!currentOriginalsUnavailable()) revealFile(activeSelectedFile.value);
    return;
  }

  if (matchesShortcut('file.refreshInfo', event, shortcutPlatform)) {
    event.preventDefault();
    if (event.repeat || currentOriginalsUnavailable()) return;
    if (selectMode.value) {
      if (selectedCount.value > 0) startSelectedFileRefresh();
    } else {
      const file = activeSelectedFile.value;
      if (file) void updateFile(file, true);
    }
    return;
  }

  if (getActivePreviewMode() !== 'none' && matchesShortcut('view.cycleBackground', event, shortcutPlatform)) {
    event.preventDefault();
    config.cycleViewBackground();
    void tauriEmit('settings-viewBackground-changed', config.settings.viewBackground);
    return;
  }

  const viewBackground = getMatchedViewBackground(event);
  if (getActivePreviewMode() !== 'none' && viewBackground !== null) {
    event.preventDefault();
    setPreviewViewBackground(viewBackground);
    return;
  }

  if (target.tagName !== 'SELECT' && matchesShortcut('view.cycleRawPreview', event, shortcutPlatform)) {
    if (!event.repeat && getActivePreviewMediaRef()?.cycleRawPreview?.()) event.preventDefault();
    return;
  }
  if (getActivePreviewMode() !== 'none' && matchesShortcut('view.toggleFullscreen', event, shortcutPlatform)) {
    if (target.tagName === 'SELECT') return;
    event.preventDefault();
    if (!event.repeat) void getActivePreviewMediaRef()?.toggleFullScreen?.();
    return;
  }
  if (getActivePreviewMode() !== 'none' && matchesShortcut('view.toggleAfAreas', event, shortcutPlatform)) {
    if (target.tagName === 'SELECT') return;
    event.preventDefault();
    if (!event.repeat) getActivePreviewMediaRef()?.toggleAfAreas?.();
    return;
  }
  if (getActivePreviewMode() !== 'none' && matchesShortcut('view.toggleFaces', event, shortcutPlatform)) {
    if (target.tagName === 'SELECT') return;
    event.preventDefault();
    if (!event.repeat) getActivePreviewMediaRef()?.toggleFaces?.();
    return;
  }

  if (getActivePreviewMode() !== 'none' && matchesShortcut('view.zoomFit', event, shortcutPlatform)) {
    event.preventDefault();
    if (!event.repeat) {
      getActivePreviewMediaRef()?.toggleZoomFit?.();
    }
    return;
  }

  if (getActivePreviewMode() !== 'none' && matchesShortcut('view.zoomIn', event, shortcutPlatform) && event.key === '=') {
    event.preventDefault();
    getActivePreviewMediaRef()?.zoomIn?.();
    return;
  }

  if (getActivePreviewMode() !== 'none' && matchesShortcut('view.zoomOut', event, shortcutPlatform) && event.key === '-') {
    event.preventDefault();
    getActivePreviewMediaRef()?.zoomOut?.();
    return;
  }

  if (getActivePreviewMode() === 'none' && matchesShortcut('view.zoomIn', event, shortcutPlatform) && event.key === '=') {
    if (!isContentInteractionActive()) return;
    event.preventDefault();
    setGridSize(gridSize.value + 10);
    return;
  }

  if (getActivePreviewMode() === 'none' && matchesShortcut('view.zoomOut', event, shortcutPlatform) && event.key === '-') {
    if (!isContentInteractionActive()) return;
    event.preventDefault();
    setGridSize(gridSize.value - 10);
    return;
  }

  if (matchesShortcut('meta.favorite', event, shortcutPlatform)) {
    event.preventDefault();
    if (selectMode.value) {
      void toggleSelectModeFavorite();
    } else {
      if (!event.repeat) void toggleFavorite(event.shiftKey);
    }
    return;
  }

  if (matchesShortcut('meta.tag', event, shortcutPlatform)) {
    event.preventDefault();
    if (selectMode.value && selectedCount.value === 0) return;
    void clickTag();
    return;
  }

  if (matchesShortcut('meta.edit', event, shortcutPlatform)) {
    event.preventDefault();
    if (!event.repeat) void openCommentEditor();
    return;
  }

  if (matchesShortcut('meta.collection', event, shortcutPlatform)) {
    event.preventDefault();
    if (selectMode.value && selectedCount.value === 0) return;
    void clickAddToCollection();
    return;
  }

  if (matchesShortcut('meta.quickCollection', event, shortcutPlatform)) {
    event.preventDefault();
    if (event.repeat) return;
    if (selectMode.value && selectedCount.value === 0) return;
    void clickToggleQuickCollection();
    return;
  }

  if (matchesShortcut('meta.rotate', event, shortcutPlatform)
    || matchesShortcut('meta.rotateCounterclockwise', event, shortcutPlatform)) {
    event.preventDefault();
    if (selectMode.value && selectedCount.value === 0) return;
    void rotateSelected(event.shiftKey ? -90 : 90);
    return;
  }

  if (matchesShortcut('file.moveTo', event, shortcutPlatform)) {
    event.preventDefault();
    if (selectMode.value && selectedCount.value === 0) return;
    if (!currentOriginalsUnavailable()) showMoveTo.value = true;
    return;
  }

  if (matchesShortcut('file.rename', event, shortcutPlatform)) {
    event.preventDefault();
    event.stopPropagation();
    clickRename();
    return;
  }

  if (!isMac && matchesShortcut('view.first', event, shortcutPlatform)) {
    event.preventDefault();
    checkUnsavedChanges(() => {
      selectedItemIndex.value = 0;
    });
    return;
  }

  if (!isMac && matchesShortcut('view.last', event, shortcutPlatform)) {
    event.preventDefault();
    checkUnsavedChanges(() => {
      selectedItemIndex.value = fileList.value.length - 1;
    });
    return;
  }

  if (matchesShortcut('view.pageUp', event, shortcutPlatform) || matchesShortcut('view.pageDown', event, shortcutPlatform)) {
    if (getActivePreviewMode() === 'none') event.preventDefault();
    return; // Navigation is dispatched once through global-keydown below.
  }

  const handledKeys = ['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'Home', 'End', 'Enter', 'Space', ' '];

  if (!isMac) {
    handleQuickPreviewShortcut(event);
  }

  if (handledKeys.includes(event.key)) {
    event.preventDefault();
  }

  const isFilmstrip = isFilmstripView.value;
  const selectionDirection =
    event.key === 'ArrowRight' || (isFilmstrip && event.key === 'ArrowDown')
      ? 'next'
      : event.key === 'ArrowLeft' || (isFilmstrip && event.key === 'ArrowUp')
        ? 'prev'
        : null;

  if (event.shiftKey && selectionDirection && toggleKeyboardSelection(selectionDirection)) {
    return;
  }

  if (event.key === 'ArrowRight' || (isFilmstrip && event.key === 'ArrowDown')) {
    requestNavigate('next');
  } else if (event.key === 'ArrowLeft' || (isFilmstrip && event.key === 'ArrowUp')) {
    requestNavigate('prev');
  }
}

function handlePreviewSpaceKeyDown(event: KeyboardEvent) {
  const mode = getActivePreviewMode();
  const togglesSelection = selectMode.value && mode === 'filmstrip' && !isSlideShow.value;
  if (mode === 'none' || (!togglesSelection && activeSelectedFile.value?.file_type !== 2)
    || uiStore.inputStack.length > 0 || uiStore.activePane === 'left-sidebar') return;
  handleVideoEscapeShortcut(event, shortcutPlatform, () => handleLocalKeyDown(event));
  if (event.defaultPrevented) return;
  if (!togglesSelection && activeSelectedFile.value?.file_type === 2) {
    handleVideoSeekShortcut(event, shortcutPlatform, direction => getActivePreviewMediaRef()?.seekByStep?.(direction));
    if (event.defaultPrevented) return;
  }
  // Consume Space before video.js controls. macOS performs selection through
  // the App capture/global channel; other platforms dispatch it here once.
  handleVideoPlaybackShortcut(event, shortcutPlatform, () => {
    if (togglesSelection) {
      if (!isMac) handleQuickPreviewShortcut(event);
    } else {
      getActivePreviewMediaRef()?.togglePlay?.();
    }
  });
}

function handleQuickPreviewShortcut(event: { key: string; code?: string; repeat?: boolean }): boolean {
  if (!matchesShortcut('view.quickPreview', event, shortcutPlatform)) {
    return false;
  }
  if (event.repeat) return true;

  if (event.key === 'Enter') {
    if (!showQuickView.value && !isFilmstripView.value) {
      showQuickView.value = true;
      quickViewZoomFit.value = true;
    }
    return true;
  }

  if (event.key !== 'Space' && event.key !== ' ') {
    return false;
  }

  if (selectMode.value && getActivePreviewMode() !== 'quick-view') {
    checkUnsavedChanges(() => { void handleItemSelectToggled(selectedItemIndex.value); });
    return true;
  }

  // Video Space is dispatched once by the capture handler above.
  if (getActivePreviewMode() !== 'none' && activeSelectedFile.value?.file_type === 2) return true;

  if (getActivePreviewMode() === 'quick-view') {
    closeQuickPreview();
  } else if (!isFilmstripView.value) {
    showQuickView.value = true;
    quickViewZoomFit.value = true;
  }

  return true;
}

function handleLocalKeyUp(event: KeyboardEvent) {
  if (event.key === 'Shift') {
    keyboardSelectionAnchorIndex.value = -1;
  }
}

function isContentInteractionActive() {
  return isContentHovered.value && !uiStore.mapActive;
}

function activateContentPane(event?: Event) {
  uiStore.setActivePane('content');
  // Don't steal focus from an editable field: this mousedown.capture runs before the field's own
  // handlers, so focusing contentRoot would blur it (e.g. abort FileInfo's rename on a mere click).
  const target = event?.target as HTMLElement | null;
  if (target?.closest?.('input, textarea, [contenteditable="true"]')) return;
  contentRootRef.value?.focus({ preventScroll: true });
}

function restoreOpenPreviewFocus() {
  if (uiStore.inputStack.length > 0) return;
  activateContentPane();
}

function handleContentWheel(event: WheelEvent) {
  if (!event.ctrlKey) return;
  if (getActivePreviewMode() !== 'none') return;
  if (!isContentInteractionActive()) return;

  event.preventDefault();
  event.stopPropagation();

  const currentSize = gridSize.value;
  const delta = event.deltaY < 0 ? 10 : -10;
  setGridSize(currentSize + delta);
}

function isTextInputFocused() {
  const active = document.activeElement as HTMLElement | null;
  if (!active) return false;
  return active.tagName === 'INPUT' || active.tagName === 'TEXTAREA' || active.isContentEditable;
}

// Global keydown handler (from Tauri)
const handleKeyDown = (e: any) => {
  if (isUpdatingRawGrouping.value) return;
  if (uiStore.activePane === 'left-sidebar') {
    return;
  }

  if (isTextInputFocused()) {
    return;
  }

  if (uiStore.inputStack.length > 0) {
    return;
  }

  const event = e.payload;
  const { key } = event;

  if (matchesShortcut('view.pageUp', event, shortcutPlatform) || matchesShortcut('view.pageDown', event, shortcutPlatform)) {
    if (getActivePreviewMode() !== 'none' || isSlideShow.value || selectedItemIndex.value < 0) return;
    checkUnsavedChanges(() => {
      const direction = matchesShortcut('view.pageUp', event, shortcutPlatform) ? 'up' : 'down';
      const nextIndex = gridViewRef.value?.getNextItemIndex(selectedItemIndex.value, direction, true);
      if (nextIndex !== undefined && nextIndex >= 0) selectedItemIndex.value = nextIndex;
    });
    return;
  }

  if (isMapVisible.value && (key === 'Space' || key === ' ')) {
    return;
  }

  // Disable global shortcuts during slideshow except close for safety.
  if (isSlideShow.value && !matchesShortcut('view.close', event, shortcutPlatform) &&
    !(showQuickView.value && (key === ' ' || key === 'Space') && matchesShortcut('view.quickPreview', event, shortcutPlatform))) {
    return;
  }

  // GridView prevents Space's default behavior before Content's window listener on macOS,
  // so Quick Preview uses the App capture/global channel there.
  if (isMac && handleQuickPreviewShortcut(event)) {
    return;
  }

  if (matchesShortcut('file.openNewWindow', event, shortcutPlatform)) {
    if (selectMode.value && selectedCount.value === 0) return;
    openImageViewer(selectedItemIndex.value, true);
  } else if (
    isMac &&
    selectedItemIndex.value >= 0 &&
    selectedItemIndex.value < fileList.value.length &&
    fileList.value.length > 0 &&
    matchesShortcut('file.rename', event, shortcutPlatform)
  ) {
    // GridView may consume Enter before Content's DOM keydown handler on macOS.
    // Handle the shortcut in the capture/global channel as a fallback.
    clickRename();
  } else if (matchesShortcut('file.copyPath', event, shortcutPlatform)) {
    event.preventDefault?.();
    if (!event.repeat) void clickCopyFilePaths();
  } else if (matchesShortcut('file.copy', event, shortcutPlatform)) {
    if (selectMode.value && selectedCount.value === 0) return;
    event.preventDefault?.();
    if (!event.repeat) void clickCopyImages(activeSelectedFile.value);
  // macOS handles Cmd+Arrow in App's capture listener before the content DOM handler.
  } else if (isMac && matchesShortcut('view.first', event, shortcutPlatform)) {
    keyActions.Home();
  } else if (isMac && matchesShortcut('view.last', event, shortcutPlatform)) {
    keyActions.End();
  } else if (matchesShortcut('file.editImage', event, shortcutPlatform)) {
    if (selectMode.value && selectedCount.value === 0) return;
    const file = activeSelectedFile.value;
    if (file && (file.file_type === 1 || file.file_type === 3)) {
      void openImageEditor(selectedItemIndex.value);
    }
  } else if (matchesShortcut('file.deletePermanently', event, shortcutPlatform)) {
    event.preventDefault?.();
    if (!event.repeat) void openFileDeletion('permanent');
  } else if (matchesShortcut('file.trash', event, shortcutPlatform)) {
    event.preventDefault?.();
    if (!event.repeat) void openFileDeletion('trash');
  } else if (key === 'ArrowUp' || key === 'ArrowDown') {
    if (event.shiftKey && !event.ctrlKey && !event.metaKey && !event.altKey && !isFilmstripView.value
      && toggleKeyboardSelection(key === 'ArrowDown' ? 'down' : 'up')) return;
    (keyActions as any)[key]();
  }
};

// --- Indexing Logic ---
let unlistenIndexProgress: (() => void) | undefined;
let unlistenIndexFinished: (() => void) | undefined;
let unlistenThumbnailReady: (() => void) | undefined;
let unlistenTriggerNextAlbum: (() => void) | undefined;
let unlistenRefreshContent: (() => void) | undefined;
let unlistenFilesDeleted: (() => void) | undefined;
let unlistenAlbumUpdated: (() => void) | undefined;
async function processNextAlbum() {
  if (libConfig.index.albumQueue.length > 0) {
    const albumId = libConfig.index.albumQueue[0];
    const libraryId = libConfig._libraryId;
    // Hide the previous scan's completed progress before awaiting album lookup.
    scanProgressSession.value++;
    libConfig.index.phase = 'complete';
    const album = await getAlbum(albumId);
    if (libraryId !== libConfig._libraryId || libConfig.index.albumQueue[0] !== albumId) return;
    if (album) {
      libConfig.index.status = 1;
      libConfig.index.pausedAlbumIds = (libConfig.index.pausedAlbumIds as any[]).filter(
        id => Number(id) !== Number(albumId)
      );
      libConfig.index.albumName = album.name;
      libConfig.index.phase = 'discovering';
      libConfig.index.discovered = 0;
      libConfig.index.processed = 0;
      libConfig.index.searchReady = 0;
      libConfig.index.indexed = 0;
      libConfig.index.total = 0;
      libConfig.index.searchTotal = 0;
      libConfig.index.failed = 0;
      const skipFilePath = libConfig.index.skipFiles[albumId] || null;
      delete libConfig.index.skipFiles[albumId];
      await indexAlbum(albumId, skipFilePath);
    } else {
      // album not found (maybe deleted), remove from queue and process next
      libConfig.index.albumQueue.shift();
      processNextAlbum();
    }
  } else {
    if (libConfig.index.status !== 2) {
      libConfig.index.status = 0;
    }
  }
}

// Check if current album is being indexed
const isIndexing = computed(() => {
  return config.main.sidebarIndex === SIDEBAR.ALBUM &&
         libConfig.activePane !== 'collection' &&
         !!libConfig.album.id && libConfig.album.id > 0 && // Valid album
         Number(libConfig.index.albumQueue[0] || 0) === Number(libConfig.album.id) &&
         Number(libConfig.index.status || 0) !== 2;
});

const isAnyIndexing = computed(() =>
  libConfig.index.albumQueue.length > 0 && Number(libConfig.index.status || 0) !== 2
);

const isScanStreamingMode = computed(() =>
  isIndexing.value &&
  config.main.sidebarIndex === SIDEBAR.ALBUM &&
  Boolean(libConfig.album.selected)
);

// Toolbar search is disabled while the selected album streams. Keep the query
// text so it can be reapplied after the scan settles.
const hasActiveToolbarSearch = computed(() =>
  Boolean(libConfig.search.searchText.trim()) && !isScanStreamingMode.value
);

// When scanning starts, close panels and multi-select which rely on a stable file list.
watch(isScanStreamingMode, (streaming, wasStreaming) => {
  if (streaming) {
    config.rightPanel.show = false;
    if (selectMode.value) selectMode.value = false;
  }
  if (groupedModeActive.value || effectiveGroupBy.value > 0) {
    updateContent();
    return;
  }
  // Browser filters are bypassed while the selected album streams. Re-query
  // once the scan settles so active filter chips are applied to the full list.
  const hasActiveBrowserFilters = [browserFilters.favorite, browserFilters.rating,
    browserFilters.culling, browserFilters.tags].some(value => Number(value) !== -1);
  if (!streaming && wasStreaming && (hasActiveBrowserFilters || hasActiveToolbarSearch.value)) {
    scheduleContentRefresh(() => refreshContentFromSelectionChange());
  }
});

const syncIndexStatus = () => {
  if ((libConfig.index.albumQueue as any[]).length > 0) {
    libConfig.index.status = 1;
  } else if ((libConfig.index.pausedAlbumIds as any[]).length > 0) {
    libConfig.index.status = 2;
  } else {
    libConfig.index.status = 0;
  }
};

const activeScanningAlbumId = computed(() => Number(libConfig.index.albumQueue[0] || 0));
const suppressNextIndexingIdleRefresh = ref(false);

function syncAlbumScanActivity() {
  const queueLen = (libConfig.index.albumQueue as any[]).length;
  const pausedCount = (libConfig.index.pausedAlbumIds as any[]).length;
  const status = Number(libConfig.index.status || 0);
  const phase = String(libConfig.index.phase || 'discovering');
  const isPaused = status === 2 || (queueLen === 0 && pausedCount > 0);
  const isActive = status === 1 || queueLen > 0 || isPaused;

  if (!isActive || (phase === 'complete' && queueLen === 0 && !isPaused)) {
    activityStore.removeTask('album-scan');
    return;
  }

  const albumName = String(libConfig.index.albumName || '').trim();
  const extraQueued = queueLen > 1 ? t('statusbar.activity.queued_more', { count: queueLen - 1 }) : '';
  const detail = [albumName, extraQueued].filter(Boolean).join(' · ') || undefined;

  if (isPaused) {
    activityStore.upsertTask({
      id: 'album-scan',
      title: t('statusbar.activity.scan_paused'),
      detail,
      status: 'paused',
      priority: 10,
    });
    return;
  }

  if (phase === 'preparing_previews') {
    activityStore.upsertTask({
      id: 'album-scan',
      title: t('statusbar.activity.generating_previews'),
      detail,
      current: Number(libConfig.index.processed || libConfig.index.indexed || 0),
      total: Number(libConfig.index.total || 0),
      status: 'running',
      priority: 10,
    });
    return;
  }

  if (phase === 'preparing_search') {
    activityStore.upsertTask({
      id: 'album-scan',
      title: t('statusbar.activity.preparing_search'),
      detail,
      current: Number(libConfig.index.searchReady || 0),
      total: Number(libConfig.index.searchTotal || 0),
      status: 'running',
      priority: 10,
    });
    return;
  }

  activityStore.upsertTask({
    id: 'album-scan',
    title: t('statusbar.activity.scanning_album'),
    detail,
    current: Number(libConfig.index.discovered || 0),
    total: Number(libConfig.index.total || 0),
    status: 'running',
    priority: 10,
  });
}

function syncEmbeddingActivity() {
  const albumInSearchPhase = Number(libConfig.index.status || 0) === 1
    && (libConfig.index.albumQueue as any[]).length > 0
    && String(libConfig.index.phase || '') === 'preparing_search';
  if (!bgEmbedding.value.active || albumInSearchPhase) {
    activityStore.removeTask('embedding');
    return;
  }
  activityStore.upsertTask({
    id: 'embedding',
    title: t('statusbar.activity.preparing_search'),
    current: Number(bgEmbedding.value.done || 0),
    total: Number(bgEmbedding.value.total || 0),
    status: 'running',
    priority: 40,
  });
}

function syncFolderScanActivities() {
  const activeIds = new Set<string>();
  for (const [key, scan] of folderScans.value.entries()) {
    if (!scan || scan.running === false) continue;
    const id = `folder-scan:${key}`;
    activeIds.add(id);
    const folderName = scan.path.split(/[\\/]/).filter(Boolean).pop() || scan.path;
    activityStore.upsertTask({
      id,
      title: t('statusbar.activity.scanning_folder'),
      detail: folderName,
      current: Number(scan.current || 0),
      total: Number(scan.total || 0),
      status: 'running',
      priority: 20,
      tooltip: scan.path,
    });
  }
  for (const id of Object.keys(activityStore.tasks)) {
    if (id.startsWith('folder-scan:') && !activeIds.has(id)) {
      activityStore.removeTask(id);
    }
  }
}

watch(
  () => [
    libConfig.index.status,
    libConfig.index.phase,
    libConfig.index.albumName,
    libConfig.index.discovered,
    libConfig.index.processed,
    libConfig.index.indexed,
    libConfig.index.total,
    libConfig.index.searchReady,
    libConfig.index.searchTotal,
    (libConfig.index.albumQueue as any[]).length,
    (libConfig.index.pausedAlbumIds as any[]).length,
    locale.value,
  ],
  () => {
    syncAlbumScanActivity();
    syncEmbeddingActivity();
  },
  { immediate: true },
);

watch(
  () => [bgEmbedding.value.active, bgEmbedding.value.done, bgEmbedding.value.total, locale.value],
  () => syncEmbeddingActivity(),
  { immediate: true },
);

watch(() => locale.value, () => {
  syncThumbnailActivity();
  syncThumbCatchupActivity();
});

watch(
  () => [folderScans.value, locale.value],
  () => syncFolderScanActivities(),
  { deep: true, immediate: true },
);

watch(
  () => [isImportingFiles.value, locale.value],
  ([importing]) => {
    if (importing) {
      activityStore.upsertTask({
        id: 'file-import',
        title: t('statusbar.activity.importing_files'),
        status: 'running',
        priority: 16,
      });
    } else {
      activityStore.removeTask('file-import');
    }
  },
  { immediate: true },
);

const topProgressPercent = computed(() => {
  const phase = String(libConfig.index.phase || 'discovering');
  const total = Number(libConfig.index.total || 0);
  const discovered = Number(libConfig.index.discovered || 0);
  const processed = Number(libConfig.index.processed || 0);
  const ratio = (current: number, max: number) => max > 0
    ? Math.min(1, Math.max(0, current / max))
    : 0;

  if (phase === 'preparing_previews') {
    return 51 + Math.round(ratio(processed, total) * 48);
  }
  return Math.max(1, Math.round(ratio(discovered, total) * 50));
});

const showTopProgressBar = computed(() =>
  Number(libConfig.index.status) === 1 &&
  (libConfig.index.albumQueue as any[]).length > 0 &&
  String(libConfig.index.phase || '') !== 'complete'
);

function buildScanStreamQueryParams() {
  return {
    searchFileType: 0,
    sortType: 9, // internal sort: by id asc (insert/scan order)
    sortOrder: 0,
    searchFileName: "",
    searchAllSubfolders: libConfig.album.folderPath || "",
    searchFolder: "",
    startDate: 0,
    endDate: 0,
    calendarSort: 0,
    folderSort: 0,
    categorySort: 0,
    make: "",
    model: "",
    lensMake: "",
    lensModel: "",
    locationCc: null,
    locationDepth: 0,
    locationAdmin1: "",
    locationName: "",
    isFavorite: false,
    rating: -1,
    tagId: 0,
    tagFilter: null,
    personId: 0,
  };
}

async function syncScanStreamingTitle(albumId: number) {
  const album = await getAlbum(albumId);
  if (
    isScanStreamingMode.value &&
    Number(libConfig.album.id) === Number(albumId) &&
    album
  ) {
    contentTitle.value = album.name;
  }
}

function enterScanStreamingMode(albumId: number) {
  // Scan order is a new query snapshot: pages from the previous sort or album
  // must not hydrate its placeholders or enqueue thumbnails after this reset.
  currentContentRequestId++;
  invalidateThumbnailRequests();
  scanStreamAlbumId.value = albumId;
  void syncScanStreamingTitle(albumId);
  clearSelectionForFileListUpdate();
  clearContentRows();
  totalFileCount.value = 0;
  totalFileSize.value = 0;
  selectedItemIndex.value = -1;
  isLoading.value = false;
  hasLoadedInitialResult.value = true;
  contentReady.value = true;
  currentQuerySource.value = 'query';
  currentSmartQueryParams.value = null;
  currentCollectionId.value = null;
  currentSearchFileIds.value = [];
  currentQueryParams.value = buildScanStreamQueryParams();
  timelineData.value = [];
  lastVisibleRange = { start: -1, end: -1 };
  visibleRangeSeqId++;
  markDedupSourceUpdated();
}

async function pullScanStreamingDelta(albumId: number, current: number) {
  if (!isScanStreamingMode.value || Number(libConfig.album.id) !== Number(albumId)) {
    return;
  }

  if (scanStreamAlbumId.value !== albumId) {
    enterScanStreamingMode(albumId);
  }

  const targetCount = Math.max(0, Number(current || 0));
  const offset = fileList.value.length;
  const gap = targetCount - offset;
  if (gap <= 0) return;

  for (let i = 0; i < gap; i++) {
    const idx = offset + i;
    fileList.value.push({
      id: `scan-ph-${albumId}-${idx}`,
      isPlaceholder: true,
      name: '',
      size: 0,
      isSelected: false,
      rotate: 0,
    });
  }

  totalFileCount.value = fileList.value.length;
  const startIndex = lastVisibleRange.start >= 0 ? lastVisibleRange.start : 0;
  const endIndex =
    lastVisibleRange.end > startIndex
      ? lastVisibleRange.end
      : Math.min(fileList.value.length, selectionChunkSize.value);
  queueScanVisiblePrefetch(startIndex, endIndex);
  markDedupSourceUpdated();
}

function queueScanVisiblePrefetch(startIndex: number, endIndex: number) {
  const buffer = 200;
  scanVisiblePrefetchStart.value = startIndex - buffer;
  scanVisiblePrefetchEnd.value = endIndex + buffer;

  if (scanVisiblePrefetchTimer) return;
  scanVisiblePrefetchTimer = setTimeout(() => {
    scanVisiblePrefetchTimer = null;
    fetchDataRange(scanVisiblePrefetchStart.value, scanVisiblePrefetchEnd.value);
  }, 80);
}

async function scheduleScanStreamingPull(albumId: number, current: number) {
  if (scanStreamRequestInFlight.value) {
    scanStreamPullPending.value = true;
    return;
  }

  scanStreamRequestInFlight.value = true;
  try {
    await pullScanStreamingDelta(albumId, current);
  } finally {
    scanStreamRequestInFlight.value = false;
    if (scanStreamPullPending.value) {
      scanStreamPullPending.value = false;
      await scheduleScanStreamingPull(albumId, libConfig.index.discovered);
    }
  }
}

function queueScanStreamingPull(albumId: number, current: number) {
  scanStreamQueuedAlbumId.value = albumId;
  scanStreamQueuedIndexed.value = Math.max(scanStreamQueuedIndexed.value, Number(current || 0));

  if (scanStreamFlushTimer) return;
  scanStreamFlushTimer = setTimeout(async () => {
    scanStreamFlushTimer = null;
    const queuedAlbumId = scanStreamQueuedAlbumId.value;
    const queuedIndexed = scanStreamQueuedIndexed.value;
    scanStreamQueuedAlbumId.value = null;
    scanStreamQueuedIndexed.value = 0;

    if (!queuedAlbumId || queuedIndexed < 0) return;
    await scheduleScanStreamingPull(queuedAlbumId, queuedIndexed);

    const currentAlbumId = Number(libConfig.album.id || 0);
    if (
      isScanStreamingMode.value &&
      currentAlbumId > 0 &&
      Number(libConfig.index.albumQueue[0] || 0) === currentAlbumId &&
      Number(libConfig.index.discovered || 0) > fileList.value.length
    ) {
      queueScanStreamingPull(currentAlbumId, Number(libConfig.index.discovered || 0));
    }
  }, 300);
}

function restoreScrollAfterRefresh() {
  const scrollTop = pendingRestoreScrollTop.value;
  if (scrollTop === null) return;
  nextTick(() => {
    const before = gridViewRef.value?.getScrollTop() ?? 0;
    if (gridViewRef.value) {
      gridViewRef.value.scrollToPosition(scrollTop);
    }
    const after = gridViewRef.value?.getScrollTop() ?? 0;
    pendingRestoreScrollTop.value = null;
    if (Math.abs(after - before) <= 1) {
      flushDeferredVisibleRange();
    }
  });
}

watch(isIndexing, (val) => {
  if (!val) {
    if (suppressNextIndexingIdleRefresh.value) {
      suppressNextIndexingIdleRefresh.value = false;
      return;
    }
    updateContent();
  }
});

watch(
  () => [config.main.sidebarIndex, libConfig.activePane, libConfig.album.id, isAnyIndexing.value],
  () => {
    if (!isScanStreamingMode.value) {
      scanStreamAlbumId.value = null;
      scanStreamPullPending.value = false;
      scanStreamQueuedAlbumId.value = null;
      scanStreamQueuedIndexed.value = 0;
      if (scanStreamFlushTimer) {
        clearTimeout(scanStreamFlushTimer);
        scanStreamFlushTimer = null;
      }
      if (scanVisiblePrefetchTimer) {
        clearTimeout(scanVisiblePrefetchTimer);
        scanVisiblePrefetchTimer = null;
      }
    }
  }
);

watch(
  () => [config.main.sidebarIndex, libConfig.activePane, libConfig.album.id, activeScanningAlbumId.value],
  ([sidebarIndex, activePane, albumId, activeId]) => {
    const targetAlbumId = Number(activeId || 0);
    if (
      sidebarIndex === SIDEBAR.ALBUM &&
      activePane !== 'collection' &&
      Number(albumId || 0) > 0 &&
      Number(albumId || 0) === targetAlbumId &&
      targetAlbumId > 0
    ) {
      // Re-entering album tab should immediately sync placeholder length
      // to current indexed count, instead of waiting for next progress tick.
      if (scanStreamAlbumId.value !== targetAlbumId) {
        enterScanStreamingMode(targetAlbumId);
      }
      queueScanStreamingPull(targetAlbumId, Number(libConfig.index.discovered || 0));
    }
  }
);

watch(
  () => [libConfig.index.discovered, libConfig.album.id, config.main.sidebarIndex, libConfig.activePane, libConfig.album.selected],
  ([discovered, albumId, sidebarIndex, activePane, selected]) => {
    if (
      sidebarIndex === SIDEBAR.ALBUM &&
      activePane !== 'collection' &&
      Number(albumId) > 0 &&
      Number(libConfig.index.albumQueue[0] || 0) === Number(albumId) &&
      Number(discovered || 0) >= 0
    ) {
      queueScanStreamingPull(Number(albumId), Number(discovered || 0));
    }
  },
  { immediate: true }
);

onMounted( async() => {
  const appConfig = await getAppConfig();
  if (!hasRestoredInitialSelection) {
    pendingInitialSelectedIndex = Number(appConfig?.last_selected_item_index ?? -1);
  }

  window.addEventListener('keydown', handleLocalKeyDown);
  window.addEventListener('keydown', handlePreviewSpaceKeyDown, true);
  window.addEventListener(PREVIEW_WINDOW_FOCUS_RESTORED, restoreOpenPreviewFocus);
  window.addEventListener('keyup', handleLocalKeyUp);
  unlistenFolderScanProgress = await listen<FolderScanProgress>('folder-scan-progress', ({ payload }) => {
    if (payload.libraryId !== libConfig._libraryId) return;
    const key = `${payload.albumId}:${payload.path}`;
    if (payload.running) folderScans.value.set(key, payload);
    else folderScans.value.delete(key);
  });
  unlistenAlbumAccessChanged = await listen('album-accessibility-changed', (event: any) => {
    if (event.payload?.libraryId !== libConfig._libraryId || event.payload?.selectionChanged) return;
    if (config.main.sidebarIndex === SIDEBAR.ALBUM && Number(libConfig.album.id) > 0
      && Number(event.payload?.albumId || libConfig.album.id) !== Number(libConfig.album.id)) return;
    pendingInitialSelectedIndex = selectedItemIndex.value;
    hasRestoredInitialSelection = false;
    pendingRestoreScrollTop.value = gridViewRef.value?.getScrollTop() ?? null;
    updateContent(true);
  });
  unlistenKeydown = await listen('global-keydown', handleKeyDown);

  unlistenLibraryTotalRefreshed = await listen('library-total-refreshed', (event: any) => {
    if (event?.payload?.source === 'content') return;
    if (isScanStreamingMode.value) return;
    if (config.main.sidebarIndex === SIDEBAR.ALBUM) {
      pendingInitialSelectedIndex = selectedItemIndex.value;
      hasRestoredInitialSelection = false;
      updateContent(true);
    }
  });
  unlistenImportFilesAdded = await listen('import-files-added', (event: any) => {
    void handleImportFilesAdded(event);
  });
  unlistenImportFilesToFolder = await listen('import-files-to-folder', (event: any) => {
    const albumId = Number(event.payload?.albumId || 0);
    const folderPath = String(event.payload?.folderPath || '');
    if (albumId > 0 && folderPath) void importFilesToFolder({ albumId, folderPath });
  });
  unlistenPasteClipboard = await listen('paste-clipboard-to-folder', (event: any) => {
    const albumId = Number(event.payload?.albumId || 0);
    const folderPath = String(event.payload?.folderPath || '');
    if (albumId > 0 && folderPath) {
      void pasteClipboardImage({ albumId, folderPath });
    }
  });

  // Drag-drop file import. Tauri native drag/drop is disabled so internal
  // HTML5 drag interactions (e.g. sortable lists) keep their drop events.
  domDragEnter = (e: DragEvent) => {
    if (isReturningNativeFileDrag(e)) {
      e.preventDefault();
      clearDropOverlay();
      return;
    }
    if (isInternalReorderActive()) {
      clearDropOverlay();
      return;
    }
    if (!hasExternalDragIntent(e)) return;
    updateExternalDrag(e);
    if (externalDragKind.value !== 'files') {
      clearDropOverlay();
      return;
    }
    e.preventDefault();
    if (acceptDrops.value) {
      dragOverCount.value++;
      isDragOver.value = true;
    }
  };
  domDragLeave = (e: DragEvent) => {
    if (isReturningNativeFileDrag(e)) {
      e.preventDefault();
      clearDropOverlay();
      return;
    }
    if (isInternalReorderActive()) {
      clearDropOverlay();
      return;
    }
    if (!hasExternalDragIntent(e)) return;
    e.preventDefault();
    dragOverCount.value = Math.max(0, dragOverCount.value - 1);
    if (dragOverCount.value === 0) isDragOver.value = false;
  };
  domDragOver = (e: DragEvent) => {
    if (isReturningNativeFileDrag(e)) {
      e.preventDefault();
      clearDropOverlay();
      return;
    }
    if (isInternalReorderActive()) {
      clearDropOverlay();
      return;
    }
    if (!hasExternalDragIntent(e)) return;
    updateExternalDrag(e);
    if (externalDragKind.value !== 'files') {
      clearDropOverlay();
      return;
    }
    if (acceptDrops.value) isDragOver.value = true;
    e.preventDefault();
  };
  domDrop = async (e: DragEvent) => {
    finishExternalDrag();
    if (isReturningNativeFileDrag(e)) {
      e.preventDefault();
      clearDropOverlay();
      return;
    }
    if (isInternalReorderActive() || isContentInternalDrag.value) {
      clearDropOverlay();
      clearContentInternalDrag();
      return;
    }
    if (!hasExternalDomDrop(e)) {
      clearDropOverlay();
      return;
    }
    e.preventDefault();
    clearDropOverlay();
    updateExternalDrag(e);
    if (externalDragKind.value === 'folders' || externalDragKind.value === 'mixed') return;
    if (!acceptDrops.value) {
      showDropWarning.value = true;
      return;
    }
    const dt = e.dataTransfer;
    if (!dt) return;
    const droppedFiles = Array.from(dt.files);
    const droppedUris = getExternalDropUris(dt);
    const nativeDragPayloadPromise = isMac
      ? getDragPayload() as Promise<{ filePaths?: string[]; url?: string | null }>
      : Promise.resolve(null);
    const destination = await resolveCurrentAlbumImportDestination();
    if (!destination) return;
    const nativeDragPayload = await nativeDragPayloadPromise;
    const { albumId, folderId, folderPath } = destination;

    let imported = await importDroppedFiles([
      ...getExternalFileDropPaths(droppedUris),
      ...(nativeDragPayload?.filePaths || []),
    ], folderId, folderPath);
    if (imported > 0) {
      await refreshImportedFiles(albumId, folderPath);
      toast.success(t('msgbox.drop_import.success', { count: imported }));
      return;
    }

    if (droppedFiles.length > 0) {
      const MAX_FILE_SIZE = 200 * 1024 * 1024; // 200 MB
      const extRE = /\.(\w+)$/i;
      imported = 0;
      for (const file of droppedFiles) {
        if (!extRE.test(file.name) || file.size <= 0 || file.size > MAX_FILE_SIZE) continue;
        try {
          const buf = await file.arrayBuffer();
          if (buf.byteLength === 0) continue;
          const bytes = Array.from(new Uint8Array(buf));
          const result = await importFileBytes(bytes, file.name, folderId, folderPath);
          if (result) imported++;
        } catch (err) {
          console.error('Failed to import file via bytes:', file.name, err);
        }
      }
      if (imported > 0) {
        await refreshImportedFiles(albumId, folderPath);
        toast.success(t('msgbox.drop_import.success', { count: imported }));
        return;
      }
      // Fall through to URL handling — some browsers provide both
      // file-like items and text/uri-list.
    }

    const urls = [
      ...getExternalHttpDropUrls(droppedUris),
      ...(nativeDragPayload?.url ? [nativeDragPayload.url] : []),
    ];
    if (urls.length > 0) {
      void handleDropUrls([...new Set(urls)], destination);
      return;
    }
    toast.warning(t('msgbox.drop_import.no_files'));
  };
  domDragEnd = () => { clearDropOverlay(); resetExternalDrag(); };
  document.addEventListener('dragenter', domDragEnter);
  document.addEventListener('dragleave', domDragLeave);
  document.addEventListener('dragover', domDragOver);
  document.addEventListener('dragend', domDragEnd);
  document.addEventListener('drop', domDrop);

  unlistenImageViewer = await listen('message-from-image-viewer', async (event) => {
    if ((event.payload as any)?.libraryId && (event.payload as any).libraryId !== libConfig._libraryId) return;
    const { message } = event.payload as any;
    switch (message) {
      case 'request-file-at-index':
        const requestIndex = (event.payload as any).index;
        const requestedPane = String((event.payload as any).pane || 'left');
        const pane = ['left', 'right', 'bottomLeft', 'bottomRight'].includes(requestedPane)
          ? requestedPane
          : 'left';
        const session = imageViewerSession.value;
        if (session.mode === 'normal') {
          if (!isRealFileItem(fileList.value[requestIndex])) {
            ensureGroupedFileAtIndex(requestIndex);
          }
          if (!isRealFileItem(fileList.value[requestIndex])) {
            await fetchDataRange(requestIndex, requestIndex + 2);
          }
          // Reflect the viewer's navigation in the main-window selection so the
          // grid highlight/scroll follows the image being viewed.
          if (pane === 'left' && selectedItemIndex.value !== requestIndex) {
            suppressImageViewerSync = true;
            selectedItemIndex.value = requestIndex;
            void nextTick(() => { suppressImageViewerSync = false; });
          }
        }
        const viewerFiles = session.mode === 'compare' ? session.files : fileList.value;
        const file = viewerFiles[requestIndex];
        if (isRealFileItem(file)) {
           const imageWindow = await WebviewWindow.getByLabel('imageviewer');
           if (imageWindow) {
             imageWindow.emit('update-img', {
               fileId: file.id,
               fileIndex: requestIndex,
               fileCount: viewerFiles.length,
               nextFilePath: (() => {
                 const next = viewerFiles[requestIndex + 1];
                 return next && !next.isPlaceholder && next.file_type === 1 ? next.file_path : '';
               })(),
               pane,
             });
           }
        }
        break;
      case 'run-file-action': {
        const action = String((event.payload as any).action || '');
        const fileId = Number((event.payload as any).fileId);
        const index = fileList.value.findIndex(file => isRealFileItem(file) && Number(file?.id) === fileId);
        if (!action) break;
        if (index < 0) {
          toast.warning(t('info_panel.file_action_unavailable'));
          break;
        }
        void getCurrentWebviewWindow().setFocus();
        // Viewer actions target one image even if the main grid still has a
        // multi-selection active.
        if (selectMode.value) selectMode.value = false;
        selectedItemIndex.value = index;
        handleItemAction({ action, index });
        break;
      }
      case 'navigate-person': {
        const personId = Number((event.payload as any).personId);
        if (!personId) break;
        void getCurrentWebviewWindow().setFocus();
        void enterPersonTempView(personId, String((event.payload as any).personName || ''));
        break;
      }
      case 'register-image-editor-context': {
        const editorFileId = Number((event.payload as any).fileId);
        if (editorFileId > 0) {
          const file = fileList.value.find(item => isRealFileItem(item) && Number(item?.id) === editorFileId);
          if (file) imageEditorSaveAsContexts.set(editorFileId, getCurrentSaveAsContext(file));
        }
        break;
      }
      case 'file-refreshed': {
        const refreshedId = Number((event.payload as any).fileId);
        const refreshedFile = (event.payload as any).file;
        if (refreshedId > 0 && refreshedFile) {
          const file = fileList.value.find(item => isRealFileItem(item) && Number(item.id) === refreshedId);
          if (file) Object.assign(file, refreshedFile);
          const session = imageViewerSession.value;
          if (session.mode === 'compare') {
            for (const sessionFile of session.files) {
              if (Number(sessionFile?.id) === refreshedId) Object.assign(sessionFile, refreshedFile);
            }
          }
          fileInfoRevision.value++;
          libConfig.clearLazySidebarCounts();
          void refreshLibraryTotalCount();
          refreshFileGeometryLayout();
        }
        break;
      }
      case 'album-relinked': {
        const { albumId, oldPath, newPath } = event.payload as any;
        if (!oldPath || !newPath) break;
        setAlbumAccessibility(Number(albumId), true);
        resetFileAccessibility(newPath);
        const session = imageViewerSession.value;
        const files = session.mode === 'compare' ? [...fileList.value, ...session.files] : fileList.value;
        for (const file of new Set(files)) {
          if (Number(file?.album_id) !== albumId || !isWithinRootPath(file?.file_path || '', oldPath)) continue;
          file.file_path = newPath + (/[\\/]$/.test(newPath) ? '' : oldPath.match(/[\\/]$/)?.[0] || '') + file.file_path.slice(oldPath.length);
          const companionPath = file.live_photo_video_path;
          if (companionPath && isWithinRootPath(companionPath, oldPath)) {
            file.live_photo_video_path = newPath + (/[\\/]$/.test(newPath) ? '' : oldPath.match(/[\\/]$/)?.[0] || '') + companionPath.slice(oldPath.length);
          }
          file.album_accessible = true;
        }
        // A root-path change does not request a filesystem refresh of the selected folder.
        const prefix = lastSyncedAlbumFolder.split(':').slice(0, 2).join(':') + ':';
        const syncedPath = lastSyncedAlbumFolder.slice(prefix.length);
        if (isWithinRootPath(syncedPath, oldPath)) lastSyncedAlbumFolder = prefix + newPath + syncedPath.slice(oldPath.length);
        fileInfoRevision.value++;
        break;
      }
      case 'file-moved': {
        const movedId = Number((event.payload as any).fileId);
        const movedPath = String((event.payload as any).path || '');
        if (movedId > 0 && movedPath) {
          const movedFile = (event.payload as any).file;
          const file = fileList.value.find(item => isRealFileItem(item) && Number(item?.id) === movedId);
          const sourceAlbumId = Number(file?.album_id || 0);
          if (file) {
            if (movedFile) Object.assign(file, movedFile);
            else file.file_path = movedPath;
          }
          const destinationAlbumId = Number((event.payload as any).albumId || 0);
          if (destinationAlbumId > 0 || sourceAlbumId > 0) {
            void refreshAffectedAlbums([sourceAlbumId, destinationAlbumId].filter(id => id > 0));
          }
          const session = imageViewerSession.value;
          if (session.mode === 'compare') {
            for (const sessionFile of session.files) {
              if (Number(sessionFile?.id) === movedId) {
                if (movedFile) Object.assign(sessionFile, movedFile);
                else sessionFile.file_path = movedPath;
              }
            }
          }
          updateContent(true);
        }
        break;
      }
      case 'file-copied': {
        const destinationAlbumId = Number((event.payload as any).albumId || 0);
        if (destinationAlbumId > 0) void refreshAffectedAlbums([destinationAlbumId]);
        void tauriEmit('tags-changed');
        updateContent(true);
        break;
      }
      case 'file-renamed': {
        const renamedId = Number((event.payload as any).fileId);
        const renamedName = String((event.payload as any).name || '');
        const renamedPath = String((event.payload as any).filePath || '');
        const renamedFile = (event.payload as any).file;
        if (renamedId > 0 && renamedPath) {
          const file = fileList.value.find(item => Number(item?.id) === renamedId);
          if (file) {
            if (renamedFile) Object.assign(file, renamedFile);
            else {
              file.name = renamedName;
              file.file_path = renamedPath;
            }
          }
          const session = imageViewerSession.value;
          if (session.mode === 'compare') {
            for (const sessionFile of session.files) {
              if (Number(sessionFile?.id) === renamedId) {
                if (renamedFile) Object.assign(sessionFile, renamedFile);
                else {
                  sessionFile.name = renamedName;
                  sessionFile.file_path = renamedPath;
                }
              }
            }
          }
        }
        break;
      }
      case 'update-file-meta': {
        const targetLibraryId = (event.payload as any).libraryId;
        if (targetLibraryId && targetLibraryId !== libConfig._libraryId) break;
        const targetFileId = Number((event.payload as any).fileId);
        const changes = (event.payload as any).changes || {};
        if (targetFileId > 0) {
          const file = fileList.value.find(file => Number(file?.id) === targetFileId);
          if (file) {
            const previousAspectRatio = getAspectRatio(getDisplayGeometry(file));
            Object.assign(file, changes);
            if (!Object.is(previousAspectRatio, getAspectRatio(getDisplayGeometry(file)))) refreshFileGeometryLayout();
          }
          if (changes.culling_flag !== undefined || changes.cullingFlag !== undefined) {
            void tauriEmit('culling-status-updated', { fileIds: [targetFileId], cullingFlag: changes.culling_flag ?? changes.cullingFlag });
          }
          const dateChanged = 'taken_date' in changes || 'e_date_time' in changes;
          const gpsChanged = 'gps_latitude' in changes || 'gps_longitude' in changes;
          if (dateChanged || gpsChanged) {
            fileInfoRevision.value++;
            refreshCaptureViewPresentation(dateChanged, gpsChanged);
          }
        }
        break;
      }
      default:
        break;
    }
  });

  unlistenMontage = await listen('message-from-montage', async (event: any) => {
    const { type, filePath } = event.payload as any;
    if (type !== 'success') return;
    try {
      await (await WebviewWindow.getByLabel('montage'))?.destroy();
    } catch (error) {
      console.error('Failed to destroy Montage window from parent:', error);
    }
    // ponytail: saved elsewhere, the file is not indexed now; it appears when its folder is scanned
    if (normalizePathForCompare(getFolderPath(filePath)) === normalizePathForCompare(montageSourceFolder)) {
      await onFileSaved(true, { saveAsNew: true, filePath, saveAsContext: montageSaveAsContext });
    } else {
      toast.success(localeMsg.value.tooltip.save_image.save_as_success || localeMsg.value.tooltip.save_image.success);
    }
  });

  unlistenImageEditor = await listen('message-from-image-editor', async (event: any) => {
    const { type, saveAsNew, filePath, sourceFileId, libraryId, nonDestructive, warning } = event.payload as any;
    const sourceId = Number(sourceFileId || 0);
    if (libraryId && libraryId !== libConfig._libraryId) return;
    if (type === 'success') {
      const saveAsContext = sourceId > 0 ? imageEditorSaveAsContexts.get(sourceId) || null : null;
      if (sourceId > 0) imageEditorSaveAsContexts.delete(sourceId);
      try {
        const editorWindow = await WebviewWindow.getByLabel('imageeditor');
        if (editorWindow) {
          try {
            await editorWindow.destroy();
          } catch (error) {
            console.error('Failed to destroy ImageEditor window from parent:', error);
          }
        }

        if (!saveAsNew && filePath) {
          uiStore.updateFileVersion(filePath);
        }
        await onFileSaved(true, { saveAsNew, filePath, saveAsContext, sourceFileId: sourceId, nonDestructive });
        if (warning) toast.warning(warning);
      } catch (error) {
        console.error('Failed handling ImageEditor save success:', error);
      }
    } else if (type === 'failed') {
      if (sourceId > 0) imageEditorSaveAsContexts.delete(sourceId);
      await onFileSaved(false);
    }
  });

  // Indexing listeners
  unlistenIndexProgress = await listenIndexProgress(async (event: any) => {
    const { album_id, phase, current, discovered, processed, search_ready, total, search_total, current_size, failed } = event.payload;
    if (libConfig.index.albumQueue.length > 0 && libConfig.index.albumQueue[0] === album_id) {
        libConfig.index.phase = String(phase || libConfig.index.phase || 'discovering');
        libConfig.index.discovered = Number(discovered || 0);
        libConfig.index.processed = Number(processed || current || 0);
        libConfig.index.searchReady = Number(search_ready || 0);
        libConfig.index.indexed = Number(processed || current || 0);
        libConfig.index.total = Number(total || 0);
        libConfig.index.searchTotal = Number(search_total || 0);
        libConfig.index.failed = Number(failed || 0);
        if (
          config.main.sidebarIndex === SIDEBAR.ALBUM &&
          Number(libConfig.album.id || 0) === Number(album_id || 0)
        ) {
          totalFileSize.value = Number(current_size || 0);
        }
    }
  });

  unlistenIndexFinished = await listenIndexFinished(async (event: any) => {
    if (event.payload.library_id && event.payload.library_id !== libConfig._libraryId) return;
    const metadataFailed = Number(event.payload.metadata_failed || 0);
    if (metadataFailed > 0) toast.warning(t('msgbox.file_refresh.metadata_failed', { count: metadataFailed.toLocaleString() }));
    const { album_id, phase, indexed, processed, search_ready, total, search_total, failed } = event.payload;
    // notify album list to update cover
    await tauriEmit('album-cover-changed', { albumId: album_id, fileId: null });
    const shouldRefreshCurrentView =
      config.main.sidebarIndex === SIDEBAR.ALBUM &&
      Number(libConfig.album.id) > 0 &&
      Number(libConfig.album.id) === Number(album_id);

    if (libConfig.index.albumQueue.length > 0 && libConfig.index.albumQueue[0] === album_id) {
      libConfig.index.phase = String(phase || 'complete');
      libConfig.index.discovered = Number(total || 0);
      libConfig.index.processed = Number(processed || indexed || 0);
      libConfig.index.searchReady = Number(search_ready || 0);
      libConfig.index.indexed = Number(processed || indexed || 0);
      libConfig.index.total = Number(total || 0);
      libConfig.index.searchTotal = Number(search_total || 0);
      libConfig.index.failed = Number(failed || 0);
      libConfig.index.albumQueue.shift();
      if (libConfig.index.albumQueue.length > 0) {
        processNextAlbum();
      } else {
        syncIndexStatus();
      }
    }

    if (shouldRefreshCurrentView) {
      scanStreamAlbumId.value = null;
      scanStreamPullPending.value = false;
      scanStreamQueuedAlbumId.value = null;
      scanStreamQueuedIndexed.value = 0;
      if (scanStreamFlushTimer) {
        clearTimeout(scanStreamFlushTimer);
        scanStreamFlushTimer = null;
      }
      if (scanVisiblePrefetchTimer) {
        clearTimeout(scanVisiblePrefetchTimer);
        scanVisiblePrefetchTimer = null;
      }
      if (gridViewRef.value) {
        pendingRestoreScrollTop.value = gridViewRef.value.getScrollTop();
      }
      // Avoid duplicated refresh: this explicit refresh replaces the
      // watch(isIndexing) idle refresh for this finish cycle.
      suppressNextIndexingIdleRefresh.value = true;
      selectedItemIndex.value = 0;
      setTimeout(() => {
        updateContent(true);
      }, 200);
    }

    refreshLibraryTotalCount();
  });

  unlistenThumbnailReady = await listen('thumbnail_ready', async (event: any) => {
    const { file_ids, invalidate = true, library_id, metadata_changed = true } = event.payload || {};
    const eventLibrary = libConfig._libraryId;
    if (library_id && library_id !== eventLibrary) return;
    if (!Array.isArray(file_ids) || file_ids.length === 0) return;

    const readyIds = new Set(
      file_ids.map((id: any) => Number(id)).filter((id: number) => Number.isFinite(id) && id > 0)
    );
    if (readyIds.size === 0) return;
    // A companion edit changes the grouped RAW display even though its own
    // modified_at timestamp and logical selection ID remain unchanged.
    for (const file of fileList.value) {
      if (file?.media_subtype === 'raw_jpeg_pair' && readyIds.has(Number(file.live_photo_video_id))) {
        readyIds.add(Number(file.id));
      }
    }

    // A normal scan emits this event when the thumbnail first becomes ready.
    // The streaming list is already fetching that image, so clearing it here
    // would turn a successful first paint into a second, visible load. Only
    // invalidation events represent an existing thumbnail being replaced.
    if (!invalidate) {
      if (fileList.value.length === 0) return;
      const missingFiles = fileList.value.filter(
        (file: any) => file && !file.isPlaceholder && (!file.thumbnail || file.rawThumbnailStale) && readyIds.has(Number(file.id || 0))
      );
      // A ready event may overtake an in-flight cache miss. Read independently
      // so deduplication cannot reuse that miss after generation has completed.
      if (missingFiles.length > 0) getFileListThumb(missingFiles, { bustCache: true });
      return;
    }

    // The backend has just replaced these thumbnails after detecting a changed
    // file. Drop their data-URL entries even when this view is empty, so a
    // later list render cannot reuse an outdated image from memory.
    for (const fileId of readyIds) {
      clearCachedThumbnailDataUrl(fileId, config.settings.thumbnailSize);
    }
    if (fileList.value.length === 0) return;

    const loadedFiles = fileList.value.filter(
      (file: any) => file && !file.isPlaceholder && readyIds.has(Number(file.id || 0))
    );
    if (loadedFiles.length === 0) return;

    if (metadata_changed) {
      // Pick up the new modified_at value before rebuilding URLs; it is the
      // persistent cache version for this file's contents.
      let sizeDelta = 0;
      await Promise.all(loadedFiles.map(async (file: any) => {
        const refreshed = await getFileInfo(Number(file.id));
        if (refreshed && eventLibrary === libConfig._libraryId && fileList.value.includes(file)) {
          sizeDelta += getMediaItemSize(refreshed) - getMediaItemSize(file);
          Object.assign(file, refreshed);
        }
      }));

      if (eventLibrary !== libConfig._libraryId) return;
      refreshFileGeometryLayout();
      totalFileSize.value += sizeDelta;
      fileInfoRevision.value++;
    }
    if (eventLibrary !== libConfig._libraryId) return;
    // Keep the current thumbnail until its replacement is ready.
    for (const file of loadedFiles) {
      file.rawThumbnailStale = true;
    }

    // Match Refresh file info: changing filePath makes Image.vue reload the
    // currently displayed file after its on-disk contents have changed.
    const activeFile = activeSelectedFile.value;
    if (metadata_changed && activeFile && readyIds.has(Number(activeFile.id || 0)) && activeFile.file_path) {
      const activePath = activeFile.file_path;
      activeFile.file_path = '';
      await nextTick();
      activeFile.file_path = activePath;
    }

    getFileListThumb(loadedFiles, { bustCache: true });
  });

  // listen for external refresh requests (e.g. from folder context menu)
  unlistenRefreshContent = await listen<{ libraryId: string; albumId: number; folderPath: string; treeChanged: boolean }>('refresh-content', ({ payload }) => {
    if (payload?.folderPath) {
      if (payload.libraryId !== libConfig._libraryId) return;
      const affectedPaths = payload.treeChanged
        ? [payload.folderPath, ...getCountedFolderPaths().filter(path => isWithinRootPath(path, payload.folderPath))]
        : [payload.folderPath];
      void refreshFolderSidebarCounts(affectedPaths);
      void refreshAffectedAlbums([payload.albumId]);
      void refreshLibraryTotalCount();
      if (config.main.sidebarIndex !== SIDEBAR.ALBUM || libConfig.activePane === 'collection'
        || tempViewMode.value !== 'none') return;
      const { id, selected, folderPath } = libConfig.album;
      if (id === 0 || (id === payload.albumId && (selected
        || normalizePathForCompare(folderPath || '') === normalizePathForCompare(payload.folderPath)
        || (folderPath && config.settings.showSubfolderFiles && isWithinRootPath(payload.folderPath, folderPath))
        || (folderPath && payload.treeChanged && isWithinRootPath(folderPath, payload.folderPath))))) {
        void updateContent();
      }
      return;
    }
    // A manual folder refresh must bypass the mtime-sync debounce; otherwise
    // revisiting an already selected folder only reloads stale DB rows.
    lastSyncedAlbumFolder = '';
    updateContent();
  });

  unlistenTriggerNextAlbum = await listen('trigger-next-album', () => {
    processNextAlbum();
  });

  unlistenFilesDeleted = await listen('files-deleted', async (event: any) => {
    if (event?.payload?.source === 'content') return;
    const deletedIds = Array.isArray(event?.payload?.fileIds)
      ? event.payload.fileIds.map((id: any) => Number(id)).filter((id: number) => id > 0)
      : [];
    if (deletedIds.length === 0) return;
    const deletedIdSet = new Set(deletedIds);
    // A comparison window owns a snapshot that can outlive the main list when
    // the user navigates to another album. Pair repair must use both sources.
    const knownFiles = new Map<number, any>();
    for (const file of fileList.value) {
      if (isRealFileItem(file)) knownFiles.set(Number(file.id), file);
    }
    if (imageViewerSession.value.mode === 'compare') {
      for (const file of imageViewerSession.value.files) {
        if (file?.id) knownFiles.set(Number(file.id), file);
      }
    }
    const surviveCompanionByDeletedPrimary = new Map<number, number>();
    for (const file of knownFiles.values()) {
      const companionId = Number(file.live_photo_video_id || 0);
      if (deletedIdSet.has(Number(file.id)) && companionId > 0 && !deletedIdSet.has(companionId)) {
        surviveCompanionByDeletedPrimary.set(Number(file.id), companionId);
      }
    }

    const deletedIndices: number[] = [];
    if (tempViewMode.value === 'none' && surviveCompanionByDeletedPrimary.size === 0) {
      for (let index = 0; index < fileList.value.length; index++) {
        if (deletedIdSet.has(Number(fileList.value[index]?.id))) deletedIndices.push(index);
      }
    }

    let compareFileCount: number | undefined;
    if (imageViewerSession.value.mode === 'compare') {
      const session = imageViewerSession.value;
      const nextFiles: any[] = [];
      let changed = false;
      for (const sessionFile of session.files) {
        const sessionFileId = Number(sessionFile?.id || 0);
        if (!deletedIdSet.has(sessionFileId)) {
          nextFiles.push(sessionFile);
          continue;
        }
        changed = true;
        const companionId = surviveCompanionByDeletedPrimary.get(sessionFileId);
        if (companionId) {
          const companion = await getFileInfo(companionId);
          if (companion) nextFiles.push(companion);
        }
      }
      if (changed) {
        imageViewerSession.value = { ...session, files: nextFiles };
        compareFileCount = nextFiles.length;
      }
    }

    const deletedAlbumId = Number(event?.payload?.albumId || 0);
    if (deletedAlbumId > 0) void refreshAffectedAlbums([deletedAlbumId]);
    const survivorIds = new Set<number>();
    for (const file of knownFiles.values()) {
      if (file.live_photo_video_id && !deletedIdSet.has(Number(file.id)) && deletedIdSet.has(Number(file.live_photo_video_id))) {
        survivorIds.add(Number(file.id));
      }
    }

    let viewerFileCount = fileList.value.length;
    if (tempViewMode.value !== 'none' || surviveCompanionByDeletedPrimary.size > 0) {
      const focusedId = Number(activeSelectedFile.value?.id || 0);
      if (surviveCompanionByDeletedPrimary.has(focusedId)) {
        pendingFocusedFileId = surviveCompanionByDeletedPrimary.get(focusedId) ?? null;
      }
      await updateContent(true);
      viewerFileCount = fileList.value.length;
    } else {
      const deleteSet = new Set(deletedIds);
      let removedAny = false;
      for (let i = fileList.value.length - 1; i >= 0; i--) {
        if (deleteSet.has(fileList.value[i].id)) {
          fileList.value.splice(i, 1);
          removedAny = true;
        }
      }
      if (removedAny) {
        totalFileCount.value = fileList.value.length;
        totalFileSize.value = fileList.value.reduce((total, file) => total + getMediaItemSize(file), 0);
        if (fileList.value.length === 0) {
          selectedItemIndex.value = -1;
        } else {
          selectedItemIndex.value = Math.min(selectedItemIndex.value, fileList.value.length - 1);
          if (selectedItemIndex.value < 0) selectedItemIndex.value = 0;
        }
        viewerFileCount = fileList.value.length;
        await updateSelectedImage(selectedItemIndex.value);
      } else {
        const payloadCount = Number(event?.payload?.fileCount);
        if (Number.isFinite(payloadCount) && payloadCount >= 0) viewerFileCount = payloadCount;
      }
    }

    const updatedFiles: any[] = [];
    for (const survivorId of survivorIds) {
      const updated = await getFileInfo(survivorId);
      if (!updated) continue;
      clearCachedThumbnailDataUrl(survivorId, config.settings.thumbnailSize);
      const survivor = fileList.value.find(file => isRealFileItem(file) && Number(file.id) === survivorId);
      if (survivor) Object.assign(survivor, updated);
      const session = imageViewerSession.value;
      if (session.mode === 'compare') {
        for (const sessionFile of session.files) {
          if (Number(sessionFile?.id) === survivorId) Object.assign(sessionFile, updated);
        }
      }
      updatedFiles.push(updated);
    }
    if (updatedFiles.length > 0) {
      fileInfoRevision.value++;
      totalFileSize.value = fileList.value.reduce((total, file) => total + getMediaItemSize(file), 0);
      void refreshLibraryTotalCount();
    }

    // Always rebroadcast after the main list has settled. This is the single
    // authoritative navigation update for normal viewers as well as compare.
    await tauriEmit('files-deleted', {
      source: 'content',
      fileIds: deletedIds,
      fileCount: viewerFileCount,
      compareFileCount,
      selectedIndex: selectedItemIndex.value,
      deletedIndices,
      updatedFiles,
    });
  });

  unlistenAlbumUpdated = await listen('album-updated', (event: any) => {
    const { albumId, name, filtersChanged } = event.payload || {};
    if (filtersChanged) {
      clearFolderFileCounts();
      uiStore.clearCountUpdateRequest();
      libConfig.clearLazySidebarCounts();
      scheduleContentRefresh(() => refreshContentFromSelectionChange());
    }
    const targetId = Number(albumId || 0);
    if (targetId <= 0 || !name) return;
    for (const file of fileList.value) {
      if (Number(file.album_id) === targetId) {
        file.album_name = name;
      }
    }
  });

  if (libConfig.index.albumQueue.length > 0 && libConfig.index.status === 1) {
    processNextAlbum();
  }

  // Face Indexing listeners
  unlistenFaceIndexProgress = await listenFaceIndexProgress((event: any) => {
    const payload = event?.payload;
    if (payload) {
      const current = Number(payload.current || 0);
      const total = Number(payload.total || 0);
      const facesFound = Number(payload.faces_found || 0);
      const phase = String(payload.phase || 'indexing');
      if (total > 0 || phase === 'clustering') {
        activityStore.upsertTask({
          id: 'face-index',
          title: phase === 'clustering'
            ? t('statusbar.activity.clustering_faces')
            : t('statusbar.activity.indexing_faces'),
          detail: facesFound > 0
            ? t('statusbar.activity.faces_found', { count: facesFound.toLocaleString() })
            : undefined,
          current,
          total,
          status: 'running',
          priority: 50,
        });
      }
    }
    if (config.main.sidebarIndex === SIDEBAR.PERSON && fileList.value.length > 0) {
      clearContentRows();
      totalFileCount.value = 0;
      totalFileSize.value = 0;
      scrollPosition.value = 0;
      selectedItemIndex.value = -1;
    }
  });

  unlistenClusterProgress = await listenClusterProgress((event: any) => {
    const payload = event?.payload;
    if (!payload) return;
    const phase = String(payload.phase || '');
    const current = Number(payload.current || 0);
    const total = Number(payload.total || 0);
    activityStore.upsertTask({
      id: 'face-index',
      title: t('statusbar.activity.clustering_faces'),
      current: phase === 'graph' ? undefined : current,
      total: phase === 'graph' ? undefined : total,
      percent: phase === 'graph' ? current : null,
      status: 'running',
      priority: 50,
    });
  });

  unlistenFaceIndexFinished = await listenFaceIndexFinished(() => {
    activityStore.removeTask('face-index');
  });

  // Background AI Embedding progress listener
  unlistenEmbeddingProgress = await listenEmbeddingProgress((event: any) => {
    const payload = event?.payload;
    if (!payload) return;
    if (payload.library_id && libConfig._libraryId && payload.library_id !== libConfig._libraryId) {
      return;
    }
    bgEmbedding.value = {
      active: Boolean(payload.active),
      done: Number(payload.done || 0),
      total: Number(payload.total || 0),
    };
  });

  // Backend on-demand RAW/media thumbnail generation progress listener
  unlistenThumbGenProgress = await listenThumbnailGenerationProgress((event: any) => {
    const payload = event?.payload;
    if (!payload) return;
    if (payload.library_id && libConfig._libraryId && payload.library_id !== libConfig._libraryId) {
      return;
    }
    bgThumbGen.value = {
      active: Boolean(payload.active),
      done: Number(payload.done || 0),
      total: Number(payload.total || 0),
    };
    syncThumbnailActivity();
  });

  // Low-priority background thumbnail catch-up listener
  unlistenThumbCatchupProgress = await listenThumbCatchupProgress((event: any) => {
    const payload = event?.payload;
    if (!payload) return;
    if (payload.library_id && libConfig._libraryId && payload.library_id !== libConfig._libraryId) {
      return;
    }
    bgThumbCatchup.value = {
      active: Boolean(payload.active),
      paused: Boolean(payload.paused),
      yielding: Boolean(payload.yielding),
      done: Number(payload.done || 0),
      total: Number(payload.total || 0),
    };
    syncThumbCatchupActivity();
  });
  void syncThumbCatchupStatus();
  if (libConfig._libraryId) {
    void startBackgroundThumbCatchup(config.settings.thumbnailSize || 512);
  }

  unlistenDedupScanProgress = await listenDedupScanProgress((event: any) => {
    const payload = event?.payload;
    if (!payload) return;
    if (payload.state === 'running') {
      activityStore.upsertTask({
        id: 'dedup-scan',
        title: t('statusbar.activity.scanning_duplicates'),
        current: Number(payload.processed || 0),
        total: Number(payload.total || 0),
        status: 'running',
        priority: 60,
      });
    } else {
      activityStore.removeTask('dedup-scan');
    }
  });

  unlistenSimilarScanProgress = await listenSimilarScanProgress((event: any) => {
    const payload = event?.payload;
    if (!payload) return;
    if (payload.state === 'running') {
      activityStore.upsertTask({
        id: 'similar-scan',
        title: t('statusbar.activity.scanning_similar'),
        current: Number(payload.processed || 0),
        total: Number(payload.total || 0),
        status: 'running',
        priority: 61,
      });
    } else {
      activityStore.removeTask('similar-scan');
    }
  });

  unlistenImportOrganizeProgress = await listenImportOrganizeProgress((event: any) => {
    const payload = event?.payload;
    if (!payload) return;
    activityStore.upsertTask({
      id: 'import-organize',
      title: t('statusbar.activity.importing_files'),
      current: Number(payload.processed || 0),
      total: Number(payload.total || 0),
      status: 'running',
      priority: 15,
    });
  });

  unlistenImportOrganizeFinished = await listenImportOrganizeFinished(() => {
    activityStore.removeTask('import-organize');
  });

  unlistenModelDownloadProgress = await listenImageSearchModelDownloadProgress((event: any) => {
    const payload = event?.payload;
    if (!payload) return;
    const progress = Number(payload.progress ?? 0);
    if (progress > 0 && progress < 100) {
      const downloaded = Math.max(0, Number(payload.downloadedBytes ?? 0));
      const totalBytes = Math.max(0, Number(payload.totalBytes ?? 0));
      const progressText = totalBytes > 0
        ? `${formatFileSize(downloaded)} / ${formatFileSize(totalBytes)} (${Math.round(progress)}%)`
        : undefined;
      activityStore.upsertTask({
        id: 'model-download',
        title: t('statusbar.activity.downloading_search_model'),
        percent: progress,
        progressText,
        status: 'running',
        priority: 70,
      });
    } else {
      activityStore.removeTask('model-download');
    }
  });

  unlistenThumbnailProgress = thumbnailScheduler.subscribeProgress((state: any) => {
    thumbnailWaveReporter.update(state);
  });
});

function restoreInitialSelectionIfNeeded() {
  if (viewFocusRestoreEntry && viewFocusRestoreEntry.fileId === pendingFocusedFileId) {
    // The remembered view anchor wins; the startup index stays as its fallback.
    hasRestoredInitialSelection = true;
    return;
  }
  if (hasRestoredInitialSelection || pendingInitialSelectedIndex < 0 || fileList.value.length === 0) {
    return;
  }

  selectedItemIndex.value = Math.min(pendingInitialSelectedIndex, fileList.value.length - 1);
  hasRestoredInitialSelection = true;
  void updateSelectedImage(selectedItemIndex.value);
}

onBeforeUnmount(() => {
  if (scanStreamFlushTimer) {
    clearTimeout(scanStreamFlushTimer);
    scanStreamFlushTimer = null;
  }
  if (scanVisiblePrefetchTimer) {
    clearTimeout(scanVisiblePrefetchTimer);
    scanVisiblePrefetchTimer = null;
  }
  if (layoutRefreshTimer) {
    clearTimeout(layoutRefreshTimer);
    layoutRefreshTimer = null;
  }
  unlistenFolderScanProgress?.();
  unlistenAlbumAccessChanged?.();
  window.removeEventListener('keydown', handleLocalKeyDown);
  window.removeEventListener('keydown', handlePreviewSpaceKeyDown, true);
  window.removeEventListener(PREVIEW_WINDOW_FOCUS_RESTORED, restoreOpenPreviewFocus);
  window.removeEventListener('keyup', handleLocalKeyUp);
  // unlisten
  unlistenImageViewer();
  if (unlistenImageEditor) unlistenImageEditor();
  if (unlistenMontage) unlistenMontage();
  if (unlistenKeydown) unlistenKeydown();
  if (unlistenTriggerNextAlbum) unlistenTriggerNextAlbum();
  if (unlistenIndexProgress) unlistenIndexProgress();
  if (unlistenIndexFinished) unlistenIndexFinished();
  if (unlistenThumbnailReady) unlistenThumbnailReady();
  if (unlistenRefreshContent) unlistenRefreshContent();
  if (unlistenFilesDeleted) unlistenFilesDeleted();
  if (unlistenAlbumUpdated) unlistenAlbumUpdated();
  if (unlistenFaceIndexProgress) unlistenFaceIndexProgress();
  if (unlistenFaceIndexFinished) unlistenFaceIndexFinished();
  if (unlistenClusterProgress) unlistenClusterProgress();
  if (unlistenEmbeddingProgress) unlistenEmbeddingProgress();
  if (unlistenThumbGenProgress) unlistenThumbGenProgress();
  if (unlistenThumbCatchupProgress) unlistenThumbCatchupProgress();
  if (unlistenDedupScanProgress) unlistenDedupScanProgress();
  if (unlistenSimilarScanProgress) unlistenSimilarScanProgress();
  if (unlistenImportOrganizeProgress) unlistenImportOrganizeProgress();
  if (unlistenImportOrganizeFinished) unlistenImportOrganizeFinished();
  if (unlistenModelDownloadProgress) unlistenModelDownloadProgress();
  if (unlistenThumbnailProgress) unlistenThumbnailProgress();
  thumbnailWaveReporter.dispose();
  if (unlistenImportFilesToFolder) unlistenImportFilesToFolder();
  if (unlistenPasteClipboard) unlistenPasteClipboard();
  if (domDragEnter) document.removeEventListener('dragenter', domDragEnter);
  if (domDragLeave) document.removeEventListener('dragleave', domDragLeave);
  if (domDragOver) document.removeEventListener('dragover', domDragOver);
  if (domDragEnd) document.removeEventListener('dragend', domDragEnd);
  if (domDrop) document.removeEventListener('drop', domDrop);
  removeDragGhost();
});

let rawGroupingUpdate = Promise.resolve();
let rawGroupingRequest = 0;
watch(() => [config.settings.groupRawJpegPairs, libConfig._libraryId] as const, ([enabled, libraryId]) => {
  const request = ++rawGroupingRequest;
  if (!libraryId) {
    isUpdatingRawGrouping.value = false;
    return;
  }
  isUpdatingRawGrouping.value = true;
  const isCurrent = () => request === rawGroupingRequest && libraryId === libConfig._libraryId;
  rawGroupingUpdate = rawGroupingUpdate.then(async () => {
    try {
      if (!isCurrent()) return;
      await reconcileRawJpegPairs(libraryId, Boolean(enabled));
      if (!isCurrent()) return;
      await updateContent(true, false);
      if (isCurrent()) {
        clearFolderFileCounts();
        libConfig.clearLazySidebarCounts();
        await refreshLibraryTotalCount();
      }
    } catch (error) {
      if (isCurrent()) {
        console.error('Failed to update RAW grouping:', error);
        toast.error(t('info_panel.selection_load_failed'));
      }
    } finally {
      if (request === rawGroupingRequest) isUpdatingRawGrouping.value = false;
    }
  });
}, { flush: 'sync' });

/// watch appearance
watch(
  () => [config.settings.rawPreviewSource, config.settings.rawPairDisplaySource, config.settings.groupRawJpegPairs],
  () => {
    invalidateRawThumbnailPolicy();
    for (const file of fileList.value) {
      if (Number(file.file_type) === 3) {
        clearCachedThumbnailDataUrl(file.id, config.settings.thumbnailSize);
        file.rawThumbnailStale = true;
      }
    }
    const start = Math.max(0, lastVisibleRange.start);
    void fetchMissingVisibleThumbnails(start, Math.max(start + 40, lastVisibleRange.end));
  },
);

/// watch language
watch(() => config.settings.language, (newLanguage) => {
    locale.value = newLanguage; // update locale based on config.settings.language
    updateContent();
});

// Load tags when info panel is opened
watch(() => isInfoPanelOpen.value, async (newShow) => {
  const index = selectedItemIndex.value;
  if (newShow && index >= 0 && index < fileList.value.length) {
    const file = fileList.value[index];
    if (isRealFileItem(file) && file.has_tags && !file.tags) {
      // Load tags if has_tags is true but tags not yet loaded
      const tags = await getTagsForFile(file.id);
      if (fileList.value[index] === file) {
        file.tags = tags;
      }
    }
  }
});

watch(() => libConfig.index.status, (newStatus) => {
  if (newStatus === 1 && libConfig.index.albumQueue.length > 0) {
    processNextAlbum();
  }
});

watch(() => libConfig.index.albumQueue.length, (newLength) => {
   if (newLength > 0 && libConfig.index.status === 0) {
       libConfig.index.status = 1; 
   }
});

watch(
  () => [config.settings.showSubfolderFiles, libConfig._libraryId],
  ([showSubfolders, libraryId], [previousShowSubfolders, previousLibraryId]) => {
    clearFolderFileCounts();
    const path = libConfig.album.folderPath;
    if (showSubfolders !== previousShowSubfolders && libraryId === previousLibraryId
      && path && matchesRequestedSidebarCount({ source: 'album-folder', path })) {
      void refreshFolderSidebarCount(path);
    }
  },
);

watch(() => libConfig._libraryId, () => {
  folderScans.value.clear();
  uiStore.clearCountUpdateRequest();
});

/// watch for file list changes
watch(
  () => JSON.stringify({
    libraryId: libConfig._libraryId,
    sidebar: config.main.sidebarIndex,
    pane: libConfig.activePane,
    collectionId: libConfig.activePane === 'collection' ? libConfig.collection.selectedId : null,
    libraryItem: libConfig.library.item,
    smartId: libConfig.library.smartId,
    searchText: libConfig.search.searchText,
    rating: libConfig.rating.item,
    culling: libConfig.culling.item,
    album: [libConfig.album.id, libConfig.album.folderId, libConfig.album.folderPath, libConfig.album.selected],
    smartAlbum: [libConfig.smartAlbum.type, libConfig.smartAlbum.id],
    personId: libConfig.person.id,
    personGroupId: libConfig.person.groupId,
    personGroupName: libConfig.person.groupName,
    calendar: [config.calendar.view, libConfig.calendar.year, libConfig.calendar.month, libConfig.calendar.date],
    tagId: libConfig.tag.id,
    tagFilter: [libConfig.tag.multi, libConfig.tag.matchAny, libConfig.tag.selectedIds, libConfig.tag.excludedIds],
    location: [libConfig.location.cc, libConfig.location.admin1, libConfig.location.name],
    camera: [config.camera.isCamera, libConfig.camera.make, libConfig.camera.model, (libConfig.camera as any).lensMake, (libConfig.camera as any).lensModel],
  }),
  (nextView, previousView) => {
    if (previousView !== undefined && nextView !== previousView) {
      rememberViewFocus();
      displayedViewFocusKey = null;
      lastShownViewFocusKey = null;
      viewFocusRestoreEntry = null;
      pendingScopeSelectionChange = true;
      pendingFocusedFileId = null;
      pendingTagRemovalAnchor = null;
      pendingSelectionRestore = null;
      pendingInitialSelectedIndex = -1;
      hasRestoredInitialSelection = true;
      clearSelectionForFileListUpdate();
      selectedItemIndex.value = 0;
    }
  },
);

watch(
  () => [
    config.main.sidebarIndex,      // toolbar index
    libConfig.activePane,          // main content or collection tray
    libConfig.activePane === 'collection' ? libConfig.collection.selectedId : null, // collection
    (libConfig.library as any).item, // library
    libConfig.library.smartId,
    libConfig.album.id, libConfig.album.folderId, libConfig.album.folderPath, libConfig.album.selected, // album
    libConfig.smartAlbum.type, libConfig.smartAlbum.id,
    // Count and cover updates are query outputs, not refresh triggers.
    JSON.stringify((libConfig.smartAlbums || []).map(({ count, coverFileId, ...rest }: any) => rest)), // smart album
    libConfig.search.searchText,
    libConfig.rating.item, // rating
    libConfig.culling.item, // culling
    JSON.stringify(browserFilters), config.search.fileType, config.search.favoritesOnly, config.search.sortType, config.search.sortOrder, // search and sort
    config.settings.showSubfolderFiles,                                            // album folder view
    config.settings.folderSort, config.settings.calendarSort, config.settings.locationSort, config.settings.cameraSort, config.search.groupBy, // group sorting and filtering (tag/person sorts only affect their sidebars, not content grouping)
    libConfig.person.id,                                                              // person
    libConfig.person.groupId,                                                         // person group
    libConfig.person.groupName,                                                       // person group title
    config.calendar.view, libConfig.calendar.year, libConfig.calendar.month, libConfig.calendar.date, // calendar
    libConfig.tag.id, libConfig.tag.activateTick, libConfig.tag.multi, libConfig.tag.matchAny, JSON.stringify(libConfig.tag.selectedIds || []), JSON.stringify(libConfig.tag.excludedIds || []), // tag
    libConfig.location.cc, libConfig.location.admin1, libConfig.location.name,                               // location
    libConfig.camera.make, libConfig.camera.model,                                    // camera 
    config.camera.isCamera, (libConfig.camera as any).lensMake, (libConfig.camera as any).lensModel, // lens
  ], 
  (values, previousValues) => {
    // Replacing smartAlbums creates a new outer array even if these values match.
    if (previousValues && values.every((value, index) => value === previousValues[index])) return;
    contentQueryRefreshPending = true;
    // Clear active adjustments when the file list changes to avoid unnecessary confirmation dialogs
    uiStore.clearActiveAdjustments();

    // Entering the temporary person result updates person.id so face overlays
    // can identify the matched person. Ignore only that internal sync; later
    // query-context changes exit this temporary view like similar-image search.
    if (tempViewMode.value === 'person' && suppressPersonContextRefresh) {
      contentQueryRefreshPending = false;
      return;
    }

    // A changed query context invalidates other temporary result lists. Return
    // to the normal view instead of refreshing or retaining the temporary list.
    if (tempViewMode.value !== 'none') {
      updateContent();
      return;
    }
    
    scheduleContentRefresh(() => {
      // Double check in case tempViewMode changed during setTimeout
      if (tempViewMode.value !== 'none') {
        contentQueryRefreshPending = false;
        return;
      }

      refreshContentFromSelectionChange();
    });
  }, 
  { immediate: true }
);

watch(
  () => uiStore.countUpdateTick,
  async () => {
    const request = uiStore.countUpdateRequest;
    if (
      !request
      || contentQueryRefreshPending
      || !contentReady.value
      || !contentCountIsAuthoritative.value
      || tempViewMode.value !== 'none'
    ) return;

    const requestId = ++sidebarCountRequestId;
    try {
      const result = await getSidebarQueryCountAndSum();
      if (requestId !== sidebarCountRequestId || uiStore.countUpdateRequest !== request) return;
      if (result) {
        commitRequestedSidebarCount(Number(result[0] || 0), request);
      } else {
        uiStore.clearCountUpdateRequest();
      }
    } catch (error) {
      console.error('Failed to refresh sidebar count:', error);
      if (requestId === sidebarCountRequestId && uiStore.countUpdateRequest === request) {
        uiStore.clearCountUpdateRequest();
      }
    }
  },
);

watch(
  () => Number(libConfig.album.activateTick || 0),
  () => {
    if (!showQuickView.value) return;
    showQuickView.value = false;
    stopSlideShow();
  }
);

// watch for selected item (not in select mode)
// Set while applying an index change that originated from the image viewer, so
// the push below does not echo the same index back to the viewer.
let suppressImageViewerSync = false;
watch(() => selectedItemIndex.value, (newIndex, oldIndex) => {
  if (restoringSelectionIndex === newIndex) {
    restoringSelectionIndex = null;
  } else {
    // Any selection change not made by a view-focus restore cancels a pending one.
    explicitGridSelectionVersion++;
  }
  if(oldIndex >= 0 && oldIndex !== newIndex && fileList.value[oldIndex]?.rotate >= 360) {
    fileList.value[oldIndex].rotate %= 360;
  }
  void setLastSelectedItemIndex(Number(newIndex ?? -1));
  updateSelectedImage(newIndex);
  // Keep an open image viewer in sync with the main-window selection.
  if (!suppressImageViewerSync) {
    void syncSelectionToImageViewer(newIndex);
  }
});

// watch for show preview or layout change
watch(() => config.settings.grid.style, () => {
  updateSelectedImage(selectedItemIndex.value);
  stopSlideShow();
});

watch(
  () => Boolean(isFilmstripView.value),
  (isFilmstrip) => {
    if (!isFilmstrip) stopSlideShow();
    // Filmstrip uses flat file order; grid needs the grouped query rows again.
    // Reload both directions so placeholders and the focused file use the
    // correct ordering, including when switching during an in-flight load.
    if (
      effectiveGroupBy.value > GROUP.NONE &&
      !isScanStreamingMode.value &&
      tempViewMode.value === 'none' &&
      currentQuerySource.value !== 'search'
    ) {
      refreshContentFromSelectionChange();
      return;
    }
    resetGroupingState();
    void nextTick(() => gridViewRef.value?.refreshLayout?.());
  },
);

function disablePreviewModes() {
  showQuickView.value = false;
  stopSlideShow();
}

watch(gridSize, (newSize, oldSize) => {
  if (newSize === oldSize) return;
  if (showQuickView.value || isSlideShow.value) {
    disablePreviewModes();
  }
});

const gridStyleMenuItems = computed(() =>
  (localeMsg.value.settings.grid.style_options || []).map((label: string, index: number) => ({
    label,
    icon: config.settings.grid.style === index ? markRaw(IconDot) : undefined,
    action: () => selectGridStyle(index),
  }))
);

const filmstripPositionMenuItems = computed(() =>
  (localeMsg.value.settings.grid.filmstrip_view?.preview_position_options || []).map((label: string, index: number) => ({
    label,
    icon: config.settings.grid.previewPosition === index ? markRaw(IconDot) : undefined,
    action: () => selectFilmstripPosition(index),
  }))
);

function handleFilmstripButtonClick(toggle: (event?: Event) => void, event?: Event) {
  if (showQuickView.value) {
    showQuickView.value = false;
    config.settings.grid.viewMode = 'filmstrip';
    filmStripZoomFit.value = true;
    return;
  }
  if (!isFilmstripView.value) {
    config.settings.grid.viewMode = 'filmstrip';
    filmStripZoomFit.value = true;
    return;
  }
  toggle(event);
}

function selectFilmstripPosition(position: number) {
  showQuickView.value = false;
  config.settings.grid.viewMode = 'filmstrip';
  if (config.settings.grid.previewPosition !== position) {
    config.settings.grid.previewPosition = position;
    void tauriEmit('settings-filmStripViewPreviewPosition-changed', position);
  }
  filmStripZoomFit.value = true;
}

function toggleMapView() {
  if (showQuickView.value) {
    closeQuickPreview();
    return;
  }
  if (tempViewMode.value === 'map') {
    exitTempViewMode();
    return;
  }
  // Map is a select-only view: clicking it when already active is a no-op.
  if (isMapView.value) return;
  if (selectMode.value) handleSelectMode(false);
  config.settings.grid.viewMode = 'map';
}

function openMapClusterTempView(payload: { fileIds?: number[]; minLat: number; maxLat: number; minLon: number; maxLon: number; count: number; view: { lat: number; lon: number; zoom: number } }) {
  const selectionRequestId = ++mapSelectionRequestId;
  checkUnsavedChanges(async () => {
    if (payload.fileIds?.length) {
      const index = await resolveFileIndexForDedup(payload.fileIds[0]);
      if (selectionRequestId !== mapSelectionRequestId || !isMapContentVisible.value) return;
      if (index >= 0) selectedItemIndex.value = index;
    }
    enterMapClusterTempView(payload);
  });
}

function enterMapClusterTempView(payload: { fileIds?: number[]; minLat: number; maxLat: number; minLon: number; maxLon: number; count: number; view: { lat: number; lon: number; zoom: number } }) {
  if (tempViewMode.value === 'none') backupState.value = createViewBackup();
  mapTempViewState.value = payload.view;
  invalidateThumbnailRequests();
  tempViewMode.value = 'map';
  showQuickView.value = false;
  contentTitle.value = t('map.photos_in_view', { count: payload.count.toLocaleString() });
  const requestId = ++currentContentRequestId;
  showLoadingContent(requestId);
  scrollPosition.value = 0;
  selectedItemIndex.value = 0;
  const gpsParams = {
    ...currentQueryParams.value,
    gpsMinLat: payload.minLat,
    gpsMaxLat: payload.maxLat,
    gpsMinLon: payload.minLon,
    gpsMaxLon: payload.maxLon,
  };

  if (payload.fileIds) {
    void getMapSearchClusterFileList(payload.fileIds, gpsParams, requestId, true);
    return;
  }

  if (currentQuerySource.value === 'search') {
    void getMapSearchClusterFileList(currentSearchFileIds.value, gpsParams, requestId);
    return;
  }

  if (currentQuerySource.value === 'smart' && currentSmartQueryParams.value) {
    void getFileList(gpsParams, requestId, {
      source: 'smart',
      smartParams: {
        ...currentSmartQueryParams.value,
        gpsMinLat: payload.minLat,
        gpsMaxLat: payload.maxLat,
        gpsMinLon: payload.minLon,
        gpsMaxLon: payload.maxLon,
      },
    });
    return;
  }

  void getFileList(gpsParams, requestId, currentQuerySource.value === 'collection'
    ? { source: 'collection', collectionId: currentCollectionId.value }
    : null);
}

let mapPreviewRequestId = 0;
let mapSelectionRequestId = 0;
async function selectMapFile(fileId: number) {
  const requestId = ++mapSelectionRequestId;
  const index = await resolveFileIndexForDedup(fileId);
  if (requestId !== mapSelectionRequestId || index < 0) return;
  // Map selections are independent of the grid viewport used by thumbnail scheduling.
  void getFileListThumb([fileList.value[index]], { viewportBound: false });
  handleItemClicked(index);
}

async function openMapPreviewFile(fileId: number) {
  const requestId = ++mapPreviewRequestId;
  const index = await resolveFileIndexForDedup(fileId);
  if (requestId !== mapPreviewRequestId || index < 0) return;
  void getFileListThumb([fileList.value[index]], { viewportBound: false });
  handleItemDblClicked(index);
}

function handleGridButtonClick(toggle: (event?: Event) => void, event?: Event) {
  if (showQuickView.value) {
    showQuickView.value = false;
    config.settings.grid.viewMode = 'grid';
    return;
  }
  if (config.settings.grid.viewMode !== 'grid') {
    config.settings.grid.viewMode = 'grid';
    return;
  }
  toggle(event);
}

function selectGridStyle(style: number) {
  showQuickView.value = false;
  config.settings.grid.viewMode = 'grid';
  if (config.settings.grid.style === style) return;
  config.settings.grid.style = style;
  void tauriEmit('settings-gridStyle-changed', style);
}

// Track pending requests to avoid duplicates
const pendingRequests = new Set();

// Sidebar totals describe the category, independently of the browser media filter.
const getSidebarQueryCountAndSum = () => {
  if (currentQuerySource.value === 'smart' && currentSmartQueryParams.value) {
    return getSmartQueryCountAndSum({ ...currentSmartQueryParams.value, fileType: 0, browserFilters: {} });
  }
  if (currentQuerySource.value === 'search') {
    return getSearchSidebarCountAndSum();
  }
  const params = { ...currentQueryParams.value, searchFileType: 0, browserFilters: {} };
  if (currentQuerySource.value === 'collection' && currentCollectionId.value) {
    return getCollectionCountAndSum(currentCollectionId.value, params);
  }
  return getQueryCountAndSum(params);
};

async function getSearchSidebarCountAndSum() {
  if (searchScopeCountAndSum) return searchScopeCountAndSum();
  const textParams = { ...currentQueryParams.value, searchFileType: 0, browserFilters: {} };
  const imageParams = { ...currentImageSearchParams.value, fileType: 0 };
  const visualDisabled = imageSearchLanguageUnsupported.value;
  const subjectsOnly = config.main.sidebarIndex === SIDEBAR.LIBRARY
    && libConfig.library.item === LIB_ITEM.SUBJECTS;
  const [textResult, visualResult] = await Promise.all([
    subjectsOnly ? Promise.resolve([]) : getQueryFiles(textParams, 0, 0),
    visualDisabled ? Promise.resolve([]) : searchSimilarImages(imageParams),
  ]);
  // A failed query must not overwrite the previous authoritative history count.
  if (!Array.isArray(textResult) || !Array.isArray(visualResult)) return null;
  const files = new Map<number, any>();
  for (const file of textResult) files.set(Number(file.id), file);
  for (const file of visualResult) {
    if (passesAlbumFilters(file)) files.set(Number(file.id), file);
  }
  return [files.size, [...files.values()].reduce((sum, file) => sum + getMediaItemSize(file), 0)];
}

async function refreshRequestedSidebarCount() {
  const request = uiStore.countUpdateRequest;
  if (!request) return;
  const requestId = ++sidebarCountRequestId;
  const contentRequestId = currentContentRequestId;
  try {
    const result = await getSidebarQueryCountAndSum();
    if (requestId !== sidebarCountRequestId || contentRequestId !== currentContentRequestId) return;
    if (result) commitRequestedSidebarCount(Number(result[0] || 0), request);
  } catch (error) {
    console.error('Failed to refresh sidebar count:', error);
  }
}

const getCurrentQueryCountAndSum = () => {
  if (currentQuerySource.value === 'search') {
    return Promise.resolve([
      currentSearchFileIds.value.length,
      fileList.value.reduce((total, file) => total + getMediaItemSize(file), 0),
    ]);
  }
  if (currentQuerySource.value === 'collection' && currentCollectionId.value) {
    return getCollectionCountAndSum(currentCollectionId.value, currentQueryParams.value);
  }
  if (currentQuerySource.value === 'smart' && currentSmartQueryParams.value) {
    return getSmartQueryCountAndSum(currentSmartQueryParams.value);
  }
  return getQueryCountAndSum(currentQueryParams.value);
};

const getCurrentQueryTimeLine = () => {
  if (currentQuerySource.value === 'collection' || currentQuerySource.value === 'search') {
    return Promise.resolve([]);
  }
  if (currentQuerySource.value === 'smart' && currentSmartQueryParams.value) {
    return getSmartQueryTimeLine(currentSmartQueryParams.value);
  }
  return getQueryTimeLine(currentQueryParams.value);
};

function loadGalleryTimeline(requestId: number) {
  const ready = getCurrentQueryTimeLine().then(data => {
    if (requestId === currentContentRequestId) timelineData.value = data;
  }).catch(error => {
    console.error('loadGalleryTimeline error:', error);
  });
  galleryTimelineRequest = { requestId, ready };
}

const getCurrentQueryFiles = (offset: number, limit: number) => {
  if (currentQuerySource.value === 'search') {
    return Promise.resolve(fileList.value.slice(offset, offset + limit));
  }
  if (currentQuerySource.value === 'collection' && currentCollectionId.value) {
    return getCollectionFiles(currentCollectionId.value, currentQueryParams.value, offset, limit);
  }
  if (currentQuerySource.value === 'smart' && currentSmartQueryParams.value) {
    return getSmartQueryFiles(currentSmartQueryParams.value, offset, limit);
  }
  return getQueryFiles(currentQueryParams.value, offset, limit);
};

const getCurrentGroupedQueryRows = (offset: number, limit: number) => {
  if (currentQuerySource.value === 'collection' && currentCollectionId.value) {
    return getCollectionGroupedQueryRows(currentCollectionId.value, getGroupingQueryParams(), offset, limit);
  }
  if (currentQuerySource.value === 'smart' && currentSmartQueryParams.value) {
    return getSmartGroupedQueryRows(getGroupingQueryParams(), offset, limit);
  }
  return getGroupedQueryRows(getGroupingQueryParams(), offset, limit);
};

const getCurrentQueryFileIds = () => {
  if (currentQuerySource.value === 'search') {
    return Promise.resolve([...currentSearchFileIds.value]);
  }
  if (currentQuerySource.value === 'collection' && currentCollectionId.value) {
    return getCollectionQueryFileIds(currentCollectionId.value, getGroupingQueryParams());
  }
  if (currentQuerySource.value === 'smart' && currentSmartQueryParams.value) {
    return getSmartQueryFileIds(getGroupingQueryParams());
  }
  return getQueryFileIds(getGroupingQueryParams());
};

async function refreshDedupSmartFileIds(requestId: number, params: any) {
  try {
    const fileIds = await getSmartQueryFileIds(params);
    if (requestId !== currentContentRequestId || currentQuerySource.value !== 'smart') return;
    dedupSmartFileIds.value = (Array.isArray(fileIds) ? fileIds : [])
      .map((id: any) => Number(id))
      .filter((id: number) => Number.isFinite(id) && id > 0);
  } catch (error) {
    console.error('refreshDedupSmartFileIds error:', error);
    if (requestId === currentContentRequestId && currentQuerySource.value === 'smart') {
      dedupSmartFileIds.value = [];
    }
  }
}

const getCurrentQueryFilePosition = async (fileId: number) => {
  if (currentQuerySource.value === 'search') {
    return currentSearchFileIds.value.findIndex(id => Number(id) === Number(fileId));
  }
  if (currentQuerySource.value === 'collection' && currentCollectionId.value) {
    const ids = await getCollectionQueryFileIds(currentCollectionId.value, currentQueryParams.value);
    return Array.isArray(ids) ? ids.findIndex((id: number) => Number(id) === Number(fileId)) : null;
  }
  if (currentQuerySource.value === 'smart' && currentSmartQueryParams.value) {
    return getSmartQueryFilePosition(currentSmartQueryParams.value, fileId);
  }
  return getQueryFilePosition(currentQueryParams.value, fileId);
};

async function fetchDataRange(start: number, end: number, reverse = false, awaitThumbs = true) {
  if (groupedModeActive.value) {
    return fetchGroupedRowsRange(start, end, reverse, awaitThumbs);
  }

  const requestId = currentContentRequestId;

  // Clamp range
  start = Math.max(0, start);
  end = Math.min(totalFileCount.value, end);
  
  if (start >= end || requestId !== currentContentRequestId) return;

  // Fetch in chunks
  // Keep normal browsing requests close to the actual viewport size. Large
  // fixed chunks make the initial "all files" view decode metadata and fetch
  // thumbnails for many items that are not yet visible.
  const chunkSize = Math.max(
    1,
    Math.min(selectionChunkSize.value, Math.max(32, visibleItemCount.value)),
  );
  const startChunk = Math.floor(start / chunkSize);
  const endChunk = Math.floor((end - 1) / chunkSize);
  const chunkPromises: Promise<void>[] = [];

  const chunkStartIdx = reverse ? endChunk : startChunk;
  const chunkEndIdx = reverse ? startChunk : endChunk;
  for (let i = chunkStartIdx; reverse ? i >= chunkEndIdx : i <= chunkEndIdx; reverse ? i-- : i++) {
    const chunkStart = i * chunkSize;
    const chunkEnd = Math.min(totalFileCount.value, chunkStart + chunkSize);
    
    // Check if this chunk still contains any placeholders.
    let chunkNeedsLoad = false;
    for (let idx = chunkStart; idx < chunkEnd; idx++) {
      if (isPendingFileItem(fileList.value[idx])) {
        chunkNeedsLoad = true;
        break;
      }
    }

    if (chunkNeedsLoad) {
      const key = `${requestId}:${chunkStart}-${chunkSize}`;
      if (pendingRequests.has(key)) {
        continue;
      }
      
      pendingRequests.add(key);
      
      const promise = getCurrentQueryFiles(chunkStart, chunkSize)
        .then(async (newFiles) => {
          if (requestId !== currentContentRequestId) return;
          if (newFiles) {
            // Update fileList and collect reactive references
            const filesToFetch = [];
            for (let j = 0; j < newFiles.length; j++) {
              if (requestId !== currentContentRequestId) return;
              if (chunkStart + j >= fileList.value.length) continue;

              const existingItem = fileList.value[chunkStart + j];
              // Avoid replacing already-loaded items; this prevents thumbnail flicker.
              if (existingItem && !existingItem.isPlaceholder) {
                continue;
              }

              // Preserve client-side state when upgrading placeholder -> real item.
              const fileId = Number(newFiles[j]?.id || 0);
              const isSelected = Boolean(existingItem?.isSelected) || (fileId > 0 && selectedFileIds.has(fileId));
              const rotate = existingItem ? (existingItem.rotate || 0) : 0;
              const thumbnail = existingItem?.thumbnail;

              fileList.value[chunkStart + j] = {
                ...newFiles[j],
                isSelected,
                rotate: rotate || newFiles[j].rotate || 0,
                thumbnail,
              };
              if (isSelected && fileId > 0 && !selectedFileIds.has(fileId)) {
                selectedFileIds.add(fileId);
                applySelectionDelta(fileList.value[chunkStart + j], 1);
              }

              // In scan streaming mode, total size starts at 0 and should grow
              // as placeholders are upgraded to real files.
              if (isScanStreamingMode.value) {
                totalFileSize.value += getMediaItemSize(newFiles[j]);
              }
              filesToFetch.push(fileList.value[chunkStart + j]);

              // Update ImageViewer if the selected file is loaded
              if (chunkStart + j === selectedItemIndex.value) {
                if (selectedItemIndex.value === 0) {
                  openImageViewer(selectedItemIndex.value, false, true);
                } else {
                  openImageViewer(selectedItemIndex.value, false);
                }
                updateSelectedImage(selectedItemIndex.value);
              }
            }
            // Trigger layout update as soon as metadata is available
            scheduleLayoutRefresh();
            // Fetch thumbnails for these files; optionally await for prefetch phase ordering
            if (filesToFetch.length > 0) {
              if (reverse) filesToFetch.reverse();
              const thumbPromise = getFileListThumb(filesToFetch);
              if (awaitThumbs) {
                await thumbPromise;
              } else {
                void thumbPromise;
              }
            }
          }
        })
        .catch(err => {
            console.error(`Error fetching chunk ${key}:`, err);
        })
        .finally(() => {
          pendingRequests.delete(key);
        });

      chunkPromises.push(promise);
    } else {
        // console.log(`Chunk already loaded or invalid: ${chunkStart}`);
    }
  }

  if (chunkPromises.length > 0) {
    await Promise.all(chunkPromises);
  }
}

async function fetchGroupedRowsRange(start: number, end: number, reverse = false, awaitThumbs = true) {
  const requestId = currentContentRequestId;

  start = Math.max(0, start);
  end = Math.min(totalRowCount.value, end);
  if (start >= end || requestId !== currentContentRequestId) return;

  const chunkSize = selectionChunkSize.value;
  const startChunk = Math.floor(start / chunkSize);
  const endChunk = Math.floor((end - 1) / chunkSize);
  const chunkPromises: Promise<void>[] = [];

  const chunkStartIdx = reverse ? endChunk : startChunk;
  const chunkEndIdx = reverse ? startChunk : endChunk;
  for (let i = chunkStartIdx; reverse ? i >= chunkEndIdx : i <= chunkEndIdx; reverse ? i-- : i++) {
    const chunkStart = i * chunkSize;
    const chunkEnd = Math.min(totalRowCount.value, chunkStart + chunkSize);
    let chunkNeedsLoad = false;
    for (let idx = chunkStart; idx < chunkEnd; idx++) {
      if (groupedRows.value[idx]?.isPlaceholder) {
        chunkNeedsLoad = true;
        break;
      }
    }
    if (!chunkNeedsLoad) continue;

    const key = `${requestId}:grouped:${chunkStart}-${chunkSize}`;
    if (pendingRequests.has(key)) continue;
    pendingRequests.add(key);

    const promise = getCurrentGroupedQueryRows(chunkStart, chunkEnd - chunkStart)
      .then(async (result) => {
        if (requestId !== currentContentRequestId) return;
        const normalized = normalizeGroupedRowsResult(result);
        const filesToFetch = applyGroupedRows(normalized.rows, chunkStart);

        scheduleLayoutRefresh();
        if (filesToFetch.length > 0) {
          if (reverse) filesToFetch.reverse();
          const thumbPromise = getFileListThumb(filesToFetch);
          if (awaitThumbs) {
            await thumbPromise;
          } else {
            void thumbPromise;
          }
        }
      })
      .catch(err => {
        console.error(`Error fetching grouped chunk ${key}:`, err);
      })
      .finally(() => {
        pendingRequests.delete(key);
      });

    chunkPromises.push(promise);
  }

  if (chunkPromises.length > 0) {
    await Promise.all(chunkPromises);
  }
}

function normalizeGridRow(row: any, rowIndex: number) {
  if (!row) {
    return {
      id: `grouped-missing-${rowIndex}`,
      isPlaceholder: true,
    };
  }
  if (row?.type === 'group') {
    const groupId = String(row.group_id ?? row.groupId ?? row.id ?? `group-${rowIndex}`);
    return {
      ...row,
      type: 'group',
      id: row.row_id ?? row.rowId ?? `group-row-${groupId}`,
      group_id: groupId,
      label: formatGroupLabel(row.label ?? ''),
      count: Number(row.count || 0),
    };
  }

  const file = row?.file ?? row;
  const fileIndex = Number(row?.file_index ?? row?.fileIndex ?? rowIndex);
  const groupId = row?.group_id ?? row?.groupId;
  return {
    ...row,
    type: 'item',
    id: row?.row_id ?? row?.rowId ?? `item-row-${file?.id ?? rowIndex}`,
    group_id: groupId ? String(groupId) : '',
    file_index: fileIndex,
    file,
  };
}

function applyGroupedRows(rows: any[], rowOffset: number) {
  const filesToFetch: any[] = [];
  for (let j = 0; j < rows.length; j++) {
    const rowIndex = rowOffset + j;
    if (rowIndex >= groupedRows.value.length) continue;
    const row = normalizeGridRow(rows[j], rowIndex);

    if (isGroupRow(row)) {
      groupedRows.value[rowIndex] = row;
      const groupId = String(row.group_id || '');
      if (groupId) {
        groupMetaMap.set(groupId, {
          count: Number(row.count || 0),
          size: Number(row.size || 0),
        });
        if (groupSelectedCountMap.value[groupId] === undefined) {
          updateGroupSelectedCount(groupId, 0);
        }
        if (groupSelectedSizeMap.value[groupId] === undefined) {
          updateGroupSelectedSize(groupId, 0);
        }
      }
      continue;
    }

    if (isItemRow(row)) {
      const fileIndex = Number(row.file_index);
      const file = row.file;
      if (!Number.isFinite(fileIndex) || fileIndex < 0 || fileIndex >= fileList.value.length || !file) {
        groupedRows.value[rowIndex] = row;
        continue;
      }

      const existingItem = fileList.value[fileIndex];
      const fileId = Number(file?.id || 0);
      const isSelected = Boolean(existingItem?.isSelected) || (fileId > 0 && selectedFileIds.has(fileId));
      const rotate = existingItem ? (existingItem.rotate || 0) : 0;
      // Keep a thumbnail carried by the row itself (retained after a drag
      // move); a fresh placeholder slot has none to preserve.
      const thumbnail = existingItem?.thumbnail || file.thumbnail;
      const nextFile = {
        ...file,
        isSelected,
        rotate: rotate || file.rotate || 0,
        thumbnail,
      };
      fileList.value[fileIndex] = nextFile;
      row.file = fileList.value[fileIndex];
      groupedRows.value[rowIndex] = row;
      if (isSelected && fileId > 0 && !selectedFileIds.has(fileId)) {
        selectedFileIds.add(fileId);
        applySelectionDelta(fileList.value[fileIndex], 1);
      }

      const groupId = String(row.group_id || '');
      if (groupId && fileId) fileIdToGroupId.set(fileId, groupId);
      filesToFetch.push(fileList.value[fileIndex]);

      if (fileIndex === selectedItemIndex.value) {
        openImageViewer(selectedItemIndex.value, false, selectedItemIndex.value === 0);
        updateSelectedImage(selectedItemIndex.value);
      }
    }
  }
  return filesToFetch;
}

async function initializeGroupedFileList(requestId: number, retainedFiles?: Map<number, any>) {
  if (!isGroupingSupportedForCurrentView()) {
    resetGroupingState();
    return false;
  }

  if (effectiveGroupBy.value === GROUP.FOLDER) {
    await ensureFolderGroupRoots();
  }

  let rowOffset = retainedFiles ? Math.max(0, lastVisibleRange.start) : 0;
  const rowLimit = Math.max(selectionChunkSize.value, retainedFiles ? lastVisibleRange.end - rowOffset + 1 : 0);
  let groupedResult = await getCurrentGroupedQueryRows(rowOffset, rowLimit);
  if (requestId !== currentContentRequestId) return true;
  if (!groupedResult) {
    resetGroupingState();
    return false;
  }

  const normalized = normalizeGroupedRowsResult(groupedResult);
  if (rowOffset >= normalized.totalRowCount && normalized.totalRowCount > 0) {
    rowOffset = Math.max(0, normalized.totalRowCount - rowLimit);
    groupedResult = await getCurrentGroupedQueryRows(rowOffset, rowLimit);
    if (requestId !== currentContentRequestId || !groupedResult) return true;
    Object.assign(normalized, normalizeGroupedRowsResult(groupedResult));
  }
  // Invalidate the old viewport before replacing rows, so an unchanged range
  // still hydrates the new placeholders when the virtual scroller updates.
  lastVisibleRange = { start: -1, end: -1 };
  visibleRangeSeqId++;
  if (retainedFiles) resetGroupingState();
  clearSelectionForFileListUpdate();
  groupedModeActive.value = true;
  groupedTimelineGroups.value = normalized.groups;
  totalFileCount.value = normalized.totalItemCount;
  countedFolderRequestId.value = requestId;
  totalRowCount.value = normalized.totalRowCount;
  totalFileSize.value = normalized.totalSize;
  contentCountIsAuthoritative.value = true;
  if (!retainedFiles) scrollPosition.value = 0;
  timelineData.value = [];
  groupedRows.value = Array.from({ length: totalRowCount.value }).map((_, i) => ({
    id: `grouped-ph-${i}`,
    isPlaceholder: true,
  }));

  for (const group of normalized.groups) {
    const rowIndex = Number(group.rowIndex || 0);
    if (rowIndex < 0 || rowIndex >= groupedRows.value.length) continue;
    groupedRows.value[rowIndex] = createGroupHeaderRow(group);
    if (group.groupId) {
      groupMetaMap.set(group.groupId, {
        count: Number(group.count || 0),
        size: Number(group.size || 0),
      });
      updateGroupSelectedCount(group.groupId, 0);
      updateGroupSelectedSize(group.groupId, 0);
    }
  }

  fileList.value = Array.from({ length: totalFileCount.value }).map((_, i) => ({
    id: `ph-${i}`,
    isPlaceholder: true,
    name: '',
    size: 0,
  }));

  if (retainedFiles) {
    for (const row of normalized.rows) {
      if (isItemRow(row) && row.file) {
        const retained = retainedFiles.get(Number(row.file.id));
        if (retained) row.file = { ...retained, ...row.file, thumbnail: retained.thumbnail };
      }
    }
  }
  const initialFiles = applyGroupedRows(normalized.rows, rowOffset);
  if (initialFiles.length > 0) {
    await getFileListThumb(initialFiles);
  }
  await nextTick();
  if (requestId !== currentContentRequestId) return true;
  gridViewRef.value?.refreshLayout?.();
  markDedupSourceUpdated(requestId);
  if (!retainedFiles) restoreInitialSelectionIfNeeded();
  restoreScrollAfterRefresh();
  if (totalFileCount.value === 0) {
    openImageViewer(0, false, true);
  }
  return true;
}

async function hydrateRangeForSelection(startIndex: number, endIndex: number) {
  if (fileList.value.length === 0 || endIndex <= startIndex) return true;
  const requestId = currentContentRequestId;
  const chunkSize = selectionChunkSize.value;
  const cappedStart = Math.max(0, Math.min(startIndex, fileList.value.length));
  const cappedEnd = Math.max(cappedStart, Math.min(endIndex, fileList.value.length));
  let hydratedPlaceholders = false;
  isProcessing.value = true;

  try {
    const firstChunkStart = Math.floor(cappedStart / chunkSize) * chunkSize;
    for (let chunkStart = firstChunkStart; chunkStart < cappedEnd; chunkStart += chunkSize) {
      if (requestId !== currentContentRequestId) return false;
      const chunkEnd = Math.min(cappedEnd, chunkStart + chunkSize);
      const selectionStart = Math.max(cappedStart, chunkStart);
      const needsLoad = fileList.value
        .slice(selectionStart, chunkEnd)
        .some(isPendingFileItem);
      if (!needsLoad) continue;

      const loadedFiles = await getCurrentQueryFiles(chunkStart, chunkSize);
      if (!loadedFiles || loadedFiles.length === 0) return false;
      hydratedPlaceholders = true;

      for (let i = 0; i < loadedFiles.length; i++) {
        const targetIndex = chunkStart + i;
        if (targetIndex >= fileList.value.length || targetIndex >= cappedEnd) break;
        if (targetIndex < cappedStart) continue;
        const existingItem = fileList.value[targetIndex];
        const fileId = Number(loadedFiles[i]?.id || 0);
        const isSelected = Boolean(existingItem?.isSelected) || (fileId > 0 && selectedFileIds.has(fileId));
        fileList.value[targetIndex] = {
          ...loadedFiles[i],
          isSelected,
          rotate: existingItem?.rotate || loadedFiles[i].rotate || 0,
        };
        if (isSelected && fileId > 0 && !selectedFileIds.has(fileId)) {
          selectedFileIds.add(fileId);
          applySelectionDelta(fileList.value[targetIndex], 1);
        }
      }
      if (fileList.value.slice(selectionStart, chunkEnd).some(isPendingFileItem)) {
        return false;
      }
    }
    return requestId === currentContentRequestId;
  } catch (err) {
    console.error('hydrateRangeForSelection error:', err);
    return false;
  } finally {
    isProcessing.value = false;
    if (hydratedPlaceholders) {
      scheduleLayoutRefresh();
    }
  }
}

async function hydrateSelectedFilesByIds() {
  if (selectedFileIds.size === 0) return getActionableSelectedItems();

  const loadedSelectedItems = getActionableSelectedItems();
  const loadedIds = new Set(
    loadedSelectedItems
      .map(item => Number(item.id || 0))
      .filter(id => id > 0),
  );
  const missingIds = Array.from(selectedFileIds).filter(id => !loadedIds.has(id));
  if (missingIds.length === 0) return loadedSelectedItems;

  const hydratedItems: any[] = [...loadedSelectedItems];
  const missingIdSet = new Set(missingIds);
  const chunkSize = Math.max(1, selectionChunkSize.value);
  isProcessing.value = true;
  try {
    for (let start = 0; start < totalFileCount.value && missingIdSet.size > 0; start += chunkSize) {
      const files = await getCurrentQueryFiles(start, chunkSize);
      if (!Array.isArray(files)) return null;

      for (const file of files) {
        const fileId = Number(file?.id || 0);
        if (fileId <= 0 || !missingIdSet.has(fileId)) continue;
        hydratedItems.push({
          ...file,
          isSelected: true,
          rotate: file.rotate || 0,
        });
        missingIdSet.delete(fileId);
      }
    }
    return missingIdSet.size === 0 ? hydratedItems : null;
  } catch (err) {
    console.error('hydrateSelectedFilesByIds error:', err);
    return null;
  } finally {
    isProcessing.value = false;
  }
}

async function getActionableSelectedItemsForAction() {
  if (selectedFileIds.size > getActionableSelectedItems().length) {
    const hydratedItems = await hydrateSelectedFilesByIds();
    if (!hydratedItems) {
      toast.error(t('info_panel.selection_load_failed'));
      return null;
    }
    return hydratedItems;
  }

  const hasSelectedPlaceholders = fileList.value.some(
    item => item?.isSelected && item?.isPlaceholder,
  );
  if (hasSelectedPlaceholders && !await hydrateRangeForSelection(0, fileList.value.length)) {
    toast.error(t('info_panel.selection_load_failed'));
    return null;
  }
  return getActionableSelectedItems();
}

async function getSelectedItemsForClipboard(showError = true) {
  const { files, missingIds } = clipboardSelection.value;
  if (!missingIds.length) return files;

  const libraryId = libConfig._libraryId;
  const hydrated = await getFilesByIds(missingIds);
  if (libraryId !== libConfig._libraryId) return null;
  const byId = new Map((hydrated || []).map(file => [Number(file.id), file]));
  if (missingIds.some(id => !byId.has(id))) {
    if (showError) toast.error(t('info_panel.selection_load_failed'));
    return null;
  }
  return [...files, ...missingIds.map(id => byId.get(id))];
}

// Track last visible range to avoid redundant fetches
let lastVisibleRange = { start: -1, end: -1 };
let visibleRangeSeqId = 0;
let viewportMetadataInFlight = false;
let queuedVisibleRange: { startIndex: number; endIndex: number; requestId: number; seqId: number } | null = null;
let scrollSettleTimer: ReturnType<typeof setTimeout> | null = null;

function dispatchVisibleRangeFetch(startIndex: number, endIndex: number, requestId: number, seqId: number) {
  if (requestId !== currentContentRequestId || seqId !== visibleRangeSeqId) return;
  if (viewportMetadataInFlight) {
    queuedVisibleRange = { startIndex, endIndex, requestId, seqId };
    return;
  }

  const buffer = Math.max(40, Math.min(visibleItemCount.value, 120));
  viewportMetadataInFlight = true;

  // Phase 1: populate visible metadata immediately without waiting for thumbnail IPC,
  // so fast scrollbar jumps never pile up behind intermediate pages.
  fetchDataRange(startIndex, endIndex + 1, false, false)
    .finally(() => {
      viewportMetadataInFlight = false;
      const next = queuedVisibleRange;
      queuedVisibleRange = null;
      if (next && next.requestId === currentContentRequestId && next.seqId === visibleRangeSeqId) {
        dispatchVisibleRangeFetch(next.startIndex, next.endIndex, next.requestId, next.seqId);
      }
    })
    .then(() => {
      if (requestId !== currentContentRequestId || seqId !== visibleRangeSeqId) return;
      fetchMissingVisibleThumbnails(startIndex, endIndex).then(() => {
        if (requestId !== currentContentRequestId || seqId !== visibleRangeSeqId) return;

        // Phase 2: below viewport (most likely scroll direction)
        fetchDataRange(endIndex + 1, endIndex + 1 + buffer).then(() => {
          if (requestId !== currentContentRequestId || seqId !== visibleRangeSeqId) return;

          // Phase 3: above viewport (least likely, reverse: load closest to viewport first)
          fetchDataRange(Math.max(0, startIndex - buffer), startIndex, true);
        });
      });
    });
}

async function fetchMissingVisibleThumbnails(startIndex: number, endIndex: number) {
  const rows = groupedModeActive.value || isSequenceCollapsedView.value
    ? gridRows.value.slice(startIndex, endIndex + 1)
    : fileList.value.slice(startIndex, endIndex + 1);
  const seen = new Set<number>();
  const files = rows
    .map((row: any) => isItemRow(row) ? row.file : row)
    .filter((file: any) => {
      if (!isRealFileItem(file) || (file.thumbnail && !file.rawThumbnailStale && checkedThumbnailFiles.has(Number(file.id)))) return false;
      const fileId = Number(file.id || 0);
      if (fileId <= 0 || seen.has(fileId)) return false;
      seen.add(fileId);
      return true;
    });

  if (files.length > 0) {
    await getFileListThumb(files);
  }
}

function handleVisibleRangeUpdate({ startIndex, endIndex }: { startIndex: number, endIndex: number }) {
  if (pendingRestoreScrollTop.value !== null || (viewFocusRestoreEntry && pendingFocusedFileId)) {
    deferredVisibleRange = { startIndex, endIndex };
    return;
  }
  deferredVisibleRange = null;
  const prevStart = lastVisibleRange.start;
  const unchanged = prevStart === startIndex && lastVisibleRange.end === endIndex;
  lastVisibleRange = { start: startIndex, end: endIndex };
  refreshThumbnailViewport();
  // Skip if the range hasn't changed significantly
  if (unchanged) {
    void fetchMissingVisibleThumbnails(startIndex, endIndex);
    return;
  }

  const requestId = currentContentRequestId;
  const seqId = ++visibleRangeSeqId;
  if (scrollSettleTimer) {
    clearTimeout(scrollSettleTimer);
    scrollSettleTimer = null;
  }

  const jumpDistance = prevStart >= 0 ? Math.abs(startIndex - prevStart) : 0;
  const fastJumpThreshold = Math.max(48, Math.round(visibleItemCount.value * 1.5));
  if (jumpDistance > fastJumpThreshold) {
    // Coalesce rapid multi-page scrollbar drags so we only fetch the landing viewport.
    queuedVisibleRange = { startIndex, endIndex, requestId, seqId };
    scrollSettleTimer = setTimeout(() => {
      scrollSettleTimer = null;
      const pending = queuedVisibleRange;
      if (pending && pending.seqId === visibleRangeSeqId && !viewportMetadataInFlight) {
        queuedVisibleRange = null;
        dispatchVisibleRangeFetch(pending.startIndex, pending.endIndex, pending.requestId, pending.seqId);
      }
    }, 24);
    return;
  }

  dispatchVisibleRangeFetch(startIndex, endIndex, requestId, seqId);
}

onBeforeUnmount(() => {
  queuedVisibleRange = null;
  if (scrollSettleTimer) {
    clearTimeout(scrollSettleTimer);
    scrollSettleTimer = null;
  }
});

// get file list 
async function getFileList(
  {
    searchFileType = config.search.fileType,
    sortType = config.search.sortType, 
    sortOrder = config.search.sortOrder, 
    searchFileName = '', 
    searchAllSubfolders = '',
    searchFolder = '', 
    addedSince = 0,
    startDate = 0,
    endDate = 0,
    calendarSort = config.settings.calendarSort,
    folderSort = config.settings.folderSort,
    categorySort = categorySortForGroup(effectiveGroupBy.value),
    make = '',
    model = '', 
    lensMake = '',
    lensModel = '',
    locationCc = null,
    locationDepth = 0,
    locationAdmin1 = '', 
    locationName = '', 
    isFavorite = activeFavoritesOnly.value,
    rating = -1,
    cullingFlag = -1,
    tagId = 0,
    tagFilter = null as { ids: number[]; any: boolean; exclude?: number[] } | null,
    personId = 0,
    personGroupId = 0,
    gpsMinLat = null,
    gpsMaxLat = null,
    gpsMinLon = null,
    gpsMaxLon = null
  } = {},
  requestId: number,
  sourceContext: { source: 'collection' | 'smart'; collectionId?: number | null; smartParams?: any } | null = null,
) { 
  const randomSeed = createRandomSeed();
  currentQuerySource.value = sourceContext?.source || 'query';
  currentSmartQueryParams.value = sourceContext?.source === 'smart'
    ? { ...sourceContext.smartParams, randomSeed }
    : null;
  currentCollectionId.value = sourceContext?.source === 'collection' ? sourceContext.collectionId || null : null;
  currentSearchFileIds.value = [];

  // Update current query params with all fields
  currentQueryParams.value = {
    searchFileType,
    sortType,
    sortOrder,
    randomSeed,
    searchFileName,
    searchAllSubfolders,
    searchFolder,
    addedSince,
    startDate,
    endDate,
    calendarSort,
    folderSort,
    categorySort,
    make,
    model,
    lensMake,
    lensModel,
    locationCc,
    locationDepth,
    locationAdmin1,
    locationName,
    isFavorite,
    rating,
    cullingFlag,
    tagId,
    tagFilter,
    personId,
    personGroupId,
    gpsMinLat,
    gpsMaxLat,
    gpsMinLon,
    gpsMaxLon,
  };

  if (sourceContext?.source === 'smart') {
    void refreshDedupSmartFileIds(requestId, currentSmartQueryParams.value);
  }

  // Set loading state
  if (hasActiveToolbarSearch.value) {
    await searchWithinScope(getQueryFileIds({ ...currentQueryParams.value, searchFileType: 0, browserFilters: {} }), requestId);
    return;
  }

  isLoading.value = true;

  try {
    if (await initializeGroupedFileList(requestId)) return;

    // Get count and sum first
    const result = await getCurrentQueryCountAndSum();
    
    // Check if the request is still valid. 
    if (requestId !== currentContentRequestId) {
      return;
    }

    if (result) {
      clearSelectionForFileListUpdate();
      totalFileCount.value = result[0];
      countedFolderRequestId.value = requestId;
      totalFileSize.value = result[1];
      contentCountIsAuthoritative.value = true;
      
      // Get timeline data for date-based sorts
      loadGalleryTimeline(requestId);
      
      // Initialize fileList with placeholders
      fileList.value = createVirtualFileSlots(totalFileCount.value);
      markDedupSourceUpdated(requestId);
      restoreInitialSelectionIfNeeded();
      restoreScrollAfterRefresh();
      if (totalFileCount.value === 0) {
        openImageViewer(0, false, true);
      }
      
      // Reset visible range tracking when changing views
      lastVisibleRange = { start: -1, end: -1 };
      visibleRangeSeqId++;
    } else {
      clearSelectionForFileListUpdate();
      clearContentRows();
      markDedupSourceUpdated(requestId);
      openImageViewer(0, false, true);
    }
  } catch (err) {
    console.error('getFileList error:', err);
    if (requestId === currentContentRequestId) {
      clearSelectionForFileListUpdate();
      clearContentRows();
      markDedupSourceUpdated(requestId);
      openImageViewer(0, false, true);
    }
  } finally {
    // Only clear loading state if this is still the active request
    if (requestId === currentContentRequestId) {
      isLoading.value = false;
      hasLoadedInitialResult.value = true;
      contentReady.value = true;
    }
  }
}

async function getMapSearchClusterFileList(fileIds: number[], gpsParams: Record<string, any>, requestId: number, exactMembers = false) {
  searchScopeCountAndSum = null;
  currentQuerySource.value = 'search';
  currentSmartQueryParams.value = null;
  currentCollectionId.value = null;
  currentQueryParams.value = gpsParams;
  isLoading.value = true;

  try {
    const files = await getFilesByIds(fileIds);
    if (requestId !== currentContentRequestId) return;

    const orderedIds = new Map(fileIds.map((id, index) => [Number(id), index]));
    const inCluster = (files || []).sort((a, b) => (orderedIds.get(Number(a.id)) ?? Infinity) - (orderedIds.get(Number(b.id)) ?? Infinity)).filter((file: any) => {
      if (!passesAlbumFilters(file)) return false;
      if (exactMembers) return true;
      if (file.gps_latitude == null || file.gps_longitude == null || file.gps_latitude === '' || file.gps_longitude === '') return false;
      const lat = Number(file.gps_latitude);
      const lon = Number(file.gps_longitude);
      if (!Number.isFinite(lat) || !Number.isFinite(lon)) return false;
      const lonMatches = gpsParams.gpsMinLon <= gpsParams.gpsMaxLon
        ? lon >= gpsParams.gpsMinLon && lon <= gpsParams.gpsMaxLon
        : lon >= gpsParams.gpsMinLon || lon <= gpsParams.gpsMaxLon;
      return lat >= gpsParams.gpsMinLat && lat <= gpsParams.gpsMaxLat && lonMatches;
    });

    clearSelectionForFileListUpdate();
    resetGroupingState();
    fileList.value = preserveLoadedThumbnails(inCluster);
    selectedItemIndex.value = inCluster.length > 0 ? 0 : -1;
    if (inCluster.length > 0) {
      void getFileListThumb([fileList.value[0]], { viewportBound: false });
    }
    currentSearchFileIds.value = inCluster
      .map((file: any) => Number(file.id))
      .filter((id: number) => Number.isFinite(id) && id > 0);
    totalFileCount.value = inCluster.length;
    totalFileSize.value = inCluster.reduce((total: number, file: any) => total + getMediaItemSize(file), 0);
    timelineData.value = [];
    markDedupSourceUpdated(requestId);
    restoreInitialSelectionIfNeeded();
    openImageViewer(0, false, true);
    lastVisibleRange = { start: -1, end: -1 };
    visibleRangeSeqId++;
  } catch (error) {
    console.error('getMapSearchClusterFileList error:', error);
    if (requestId === currentContentRequestId) showEmptyContent(requestId);
  } finally {
    if (requestId === currentContentRequestId) {
      isLoading.value = false;
      hasLoadedInitialResult.value = true;
      contentReady.value = true;
    }
  }
}

async function getCollectionFileList(collectionId: number, requestId: number) {
  currentQuerySource.value = 'collection';
  currentCollectionId.value = collectionId;
  currentSmartQueryParams.value = null;
  currentSearchFileIds.value = [];
  currentQueryParams.value = {
    ...currentQueryParams.value,
    searchFileType: config.search.fileType,
    sortType: config.search.sortType,
    sortOrder: config.search.sortOrder,
    randomSeed: createRandomSeed(),
    searchFileName: '',
    searchAllSubfolders: '',
    searchFolder: '',
    startDate: 0,
    endDate: 0,
    calendarSort: config.settings.calendarSort,
    folderSort: config.settings.folderSort,
    categorySort: categorySortForGroup(effectiveGroupBy.value),
    make: '',
    model: '',
    lensMake: '',
    lensModel: '',
    locationCc: null, locationDepth: 0, locationAdmin1: '',
    locationName: '',
    isFavorite: Boolean(config.search.favoritesOnly),
    rating: -1,
    tagId: 0,
    personId: 0,
    personGroupId: 0,
  };

  if (hasActiveToolbarSearch.value) {
    await searchWithinScope(getCollectionQueryFileIds(collectionId, { ...currentQueryParams.value, searchFileType: 0, browserFilters: {} }), requestId);
    return;
  }

  isLoading.value = true;

  try {
    if (await initializeGroupedFileList(requestId)) return;

    const result = await getCurrentQueryCountAndSum();
    if (requestId !== currentContentRequestId) return;

    if (result) {
      clearSelectionForFileListUpdate();
      resetGroupingState();
      totalFileCount.value = result[0];
      totalFileSize.value = result[1];
      contentCountIsAuthoritative.value = true;
      timelineData.value = [];

      fileList.value = createVirtualFileSlots(totalFileCount.value);
      markDedupSourceUpdated(requestId);
      restoreInitialSelectionIfNeeded();
      restoreScrollAfterRefresh();
      if (totalFileCount.value === 0) {
        openImageViewer(0, false, true);
      }

      lastVisibleRange = { start: -1, end: -1 };
      visibleRangeSeqId++;
    } else {
      clearSelectionForFileListUpdate();
      clearContentRows();
      markDedupSourceUpdated(requestId);
      openImageViewer(0, false, true);
    }
  } catch (err) {
    console.error('getCollectionFileList error:', err);
    if (requestId === currentContentRequestId) {
      clearSelectionForFileListUpdate();
      clearContentRows();
      markDedupSourceUpdated(requestId);
      openImageViewer(0, false, true);
    }
  } finally {
    if (requestId === currentContentRequestId) {
      isLoading.value = false;
      hasLoadedInitialResult.value = true;
      contentReady.value = true;
    }
  }
}

async function getSmartFileList(smartAlbum: any, requestId: number) {
  const query = smartAlbum?.query;
  const rules = Array.isArray(query?.rules) ? query.rules : [];
  if (!query || rules.length === 0) {
    showEmptyContent(requestId);
    return;
  }

  currentQuerySource.value = 'smart';
  currentCollectionId.value = null;
  currentSearchFileIds.value = [];
  dedupSmartFileIds.value = null;
  currentSmartQueryParams.value = {
    version: Number(query.version || 1),
    match: query.match === 'any' ? 'any' : 'all',
    rules,
    favoritesOnly: Boolean(config.search.favoritesOnly),
    // Smart Albums own their rule set; toolbar filters are disabled here.
    fileType: 0,
    sortType: Number(config.search.sortType ?? 0),
    sortOrder: Number(config.search.sortOrder ?? 1),
    randomSeed: createRandomSeed(),
    folderSort: Number(config.settings.folderSort || 0),
    calendarSort: Number(config.settings.calendarSort || 0),
    categorySort: categorySortForGroup(effectiveGroupBy.value),
    groupBy: effectiveGroupBy.value,
  };
  void refreshDedupSmartFileIds(requestId, currentSmartQueryParams.value);
  void updateSmartAlbumCover(smartAlbum, requestId);

  if (hasActiveToolbarSearch.value) {
    await searchWithinScope(getSmartQueryFileIds({ ...currentSmartQueryParams.value, fileType: 0, browserFilters: {} }), requestId);
    return;
  }

  isLoading.value = true;

  try {
    if (await initializeGroupedFileList(requestId)) return;

    const result = await getCurrentQueryCountAndSum();
    if (requestId !== currentContentRequestId) return;

    if (result) {
      clearSelectionForFileListUpdate();
      totalFileCount.value = result[0];
      totalFileSize.value = result[1];
      contentCountIsAuthoritative.value = true;

      loadGalleryTimeline(requestId);
      fileList.value = createVirtualFileSlots(totalFileCount.value);
      markDedupSourceUpdated(requestId);
      restoreInitialSelectionIfNeeded();
      restoreScrollAfterRefresh();
      if (totalFileCount.value === 0) {
        openImageViewer(0, false, true);
      }

      lastVisibleRange = { start: -1, end: -1 };
      visibleRangeSeqId++;
    } else {
      clearSelectionForFileListUpdate();
      clearContentRows();
      markDedupSourceUpdated(requestId);
      openImageViewer(0, false, true);
    }
  } catch (err) {
    console.error('getSmartFileList error:', err);
    if (requestId === currentContentRequestId) {
      clearSelectionForFileListUpdate();
      clearContentRows();
      markDedupSourceUpdated(requestId);
      openImageViewer(0, false, true);
    }
  } finally {
    if (requestId === currentContentRequestId) {
      isLoading.value = false;
      hasLoadedInitialResult.value = true;
      contentReady.value = true;
    }
  }
}

async function updateSmartAlbumCover(smartAlbum: any, requestId: number) {
  const result = await getSmartQueryFiles({ ...currentSmartQueryParams.value, favoritesOnly: false, fileType: 0, browserFilters: {} }, 0, 1);
  if (
    requestId !== currentContentRequestId ||
    libConfig.smartAlbum.type !== 'custom' ||
    String(libConfig.smartAlbum.id) !== String(smartAlbum?.id)
  ) return;

  const firstFile = Array.isArray(result) ? result[0] : result?.files?.[0];
  const coverFileId = Number(firstFile?.id || 0) || null;
  const albums = [...(libConfig.smartAlbums || [])];
  const albumIndex = albums.findIndex((album: any) => String(album.id) === String(smartAlbum?.id));
  if (albumIndex < 0 || Number(albums[albumIndex].coverFileId || 0) === Number(coverFileId || 0)) return;

  albums[albumIndex] = {
    ...albums[albumIndex],
    coverFileId,
  };
  libConfig.smartAlbums = albums;
}

async function getImageSearchFileList(
  searchText: string,
  fileId: number,
  requestId: number,
  thresholdOverride?: number,
) {
  searchScopeCountAndSum = null;
  const thresholdIndex = config.settings.imageSearch.thresholdIndex;
  const threshold = thresholdOverride
    ?? (fileId > 0
      ? config.similarImageSearchThreshold
      : config.imageSearchThresholds[thresholdIndex]);
  currentQuerySource.value = 'search';
  currentSmartQueryParams.value = null;
  currentImageSearchParams.value = {
    searchText,
    fileId,
    threshold,
    fileType: Number(config.search.fileType || 0),
  };
  currentCollectionId.value = null;
  currentSearchFileIds.value = [];
  imageSearchError.value = false;
  imageSearchLanguageUnsupported.value = false;

  // set loading state
  isLoading.value = true;
  timelineData.value = []; // reset timeline data

  try {
    // Check if the request is still valid. 
    if (requestId !== currentContentRequestId) {
      return;
    }

    const result = await searchSimilarImages(currentImageSearchParams.value);
    if (requestId !== currentContentRequestId) return;

    if (result && !fileId && hasActiveToolbarSearch.value) {
      await getUnifiedSearchFileList(libConfig.search.searchText, requestId, result.map((file: any) => Number(file.id)));
      return;
    }
    if (result) {
      clearSelectionForFileListUpdate();
      resetGroupingState();
      const searchMatches = result.filter(passesAlbumFilters);
      // Semantic search does not go through browserQuery(); give the Filter
      // panel a denominator even when no toolbar search is active.
      searchBrowserFilterBaseline.value = searchMatches.length;
      fileList.value = preserveLoadedThumbnails(searchMatches
        .filter((file: any) => !activeFavoritesOnly.value || file.is_favorite));
      contentCountIsAuthoritative.value = true;
      currentSearchFileIds.value = fileList.value
        .map(file => Number(file.id))
        .filter(id => Number.isFinite(id) && id > 0);
      totalFileCount.value = fileList.value.length;
      totalFileSize.value = fileList.value.reduce((total, file) => total + getMediaItemSize(file), 0);
      markDedupSourceUpdated(requestId);
      restoreInitialSelectionIfNeeded();
      openImageViewer(0, false, true);

      // Reset visible range tracking when changing views
      lastVisibleRange = { start: -1, end: -1 };
      visibleRangeSeqId++;

      // Thumbnail loading is driven by visible-range updates. Avoid requesting
      // every semantic-search result before the user scrolls to it.
    } else {
      clearSelectionForFileListUpdate();
      clearContentRows();
      totalFileCount.value = 0;
      totalFileSize.value = 0;
      markDedupSourceUpdated(requestId);
    }
  } catch (err) {
    console.error('getImageSearchFileList error:', err);
    if (requestId === currentContentRequestId) {
      imageSearchError.value = true;
      clearSelectionForFileListUpdate();
      clearContentRows();
      totalFileCount.value = 0;
      totalFileSize.value = 0;
      markDedupSourceUpdated(requestId);
    }
  } finally {
    // Only clear loading state if this is still the active request
    if (requestId === currentContentRequestId) {
      isLoading.value = false;
      hasLoadedInitialResult.value = true;
      contentReady.value = true;
    }
  }
}

async function searchWithinScope(idsPromise: Promise<any>, requestId: number) {
  isLoading.value = true;
  try {
    const ids = await idsPromise;
    if (requestId !== currentContentRequestId) return;
    if (!Array.isArray(ids)) { showEmptyContent(requestId); return; }
    await getUnifiedSearchFileList(libConfig.search.searchText, requestId, ids.map(Number));
  } catch (error) {
    console.error('Failed to resolve search scope:', error);
    if (requestId === currentContentRequestId) showEmptyContent(requestId);
  } finally {
    if (requestId === currentContentRequestId) {
      isLoading.value = false;
      hasLoadedInitialResult.value = true;
      contentReady.value = true;
    }
  }
}

async function getUnifiedSearchFileList(searchText: string, requestId: number, scopeFileIds?: number[]) {
  const searchCollectionId = currentQuerySource.value === 'collection' ? currentCollectionId.value : null;
  // Keep sidebar totals tied to the original category, not the keyword results.
  searchScopeCountAndSum = null;
  if (scopeFileIds) {
    const source = currentQuerySource.value;
    const collectionId = currentCollectionId.value;
    const params = { ...(source === 'smart' ? currentSmartQueryParams.value : currentQueryParams.value),
      searchFileType: 0, fileType: 0, browserFilters: {} };
    if (source === 'search') {
      const imageParams = { ...currentImageSearchParams.value, fileType: 0 };
      searchScopeCountAndSum = async () => {
        const result = await searchSimilarImages(imageParams);
        if (!Array.isArray(result)) return null;
        const files = result.filter(passesAlbumFilters);
        return [files.length, files.reduce((sum, file) => sum + getMediaItemSize(file), 0)];
      };
    } else {
      searchScopeCountAndSum = () => source === 'smart' ? getSmartQueryCountAndSum(params)
        : source === 'collection' && collectionId ? getCollectionCountAndSum(collectionId, params)
        : getQueryCountAndSum(params);
    }
  }
  const textParams = {
    searchFileType: 0,
    sortType: 3,
    sortOrder: 0,
    searchFileName: searchText,
    searchAllSubfolders: '',
    searchFolder: '',
    startDate: 0,
    endDate: 0,
    calendarSort: config.settings.calendarSort,
    folderSort: config.settings.folderSort,
    categorySort: categorySortForGroup(effectiveGroupBy.value),
    make: '',
    model: '',
    lensMake: '',
    lensModel: '',
    locationCc: null, locationDepth: 0, locationAdmin1: '',
    locationName: '',
    isFavorite: Boolean(config.search.favoritesOnly),
    rating: -1,
    tagId: 0,
    personId: 0,
    personGroupId: 0,
    groupBy: 0,
    browserFilters: {},
  };
  currentQueryParams.value = textParams;
  currentQuerySource.value = 'search';
  currentSmartQueryParams.value = null;
  currentCollectionId.value = searchCollectionId;
  currentSearchFileIds.value = [];
  searchBrowserFilterBaseline.value = null;
  currentImageSearchParams.value = {
    searchText,
    fileId: 0,
    scopeFileIds,
    threshold: config.imageSearchThresholds[config.settings.imageSearch.thresholdIndex],
    fileType: 0,
  };
  imageSearchError.value = false;
  const isDefaultModelUnsupportedLanguage =
    Number(config.settings.imageSearch.model || 0) === 0
    && hasNonLatinLetters(searchText);
  imageSearchLanguageUnsupported.value = isDefaultModelUnsupportedLanguage;
  isLoading.value = true;
  timelineData.value = [];
  let visualSearchFailed = false;

  try {
    const [textResult, visualResult] = await Promise.all([
      getQueryFiles(textParams, 0, 0).catch(error => {
        console.error('Text search failed:', error);
        return [];
      }),
      (isDefaultModelUnsupportedLanguage
        ? Promise.resolve([])
        : searchSimilarImages(currentImageSearchParams.value)
      ).catch(error => {
        console.error('Visual search failed:', error);
        visualSearchFailed = true;
        return [];
      }),
    ]);
    if (requestId !== currentContentRequestId) return;
    imageSearchError.value = visualSearchFailed;

    const scope = scopeFileIds ? new Set(scopeFileIds) : null;
    const allTextMatches = (Array.isArray(textResult) ? textResult : []).filter(file => !scope || scope.has(Number(file.id)));
    const textIds = new Set(allTextMatches.map((file: any) => Number(file.id)));
    const allVisualMatches = (Array.isArray(visualResult) ? visualResult : [])
      .filter((file: any) => !textIds.has(Number(file.id)))
      .filter(passesAlbumFilters);
    const allMatches = [...allTextMatches, ...allVisualMatches];
    searchBrowserFilterBaseline.value = allMatches.length;
    const matchesFilters = (file: any) => {
      if (isBrowserFilterDisabled.value) return true;
      const mask = Number(config.search.fileType || 0);
      const bit = Number(file.file_type) === 3 ? 4 : Number(file.file_type) === 2 ? 2 : 1;
      return (!mask || (mask & bit) !== 0) && passesBrowserFilters(file);
    };
    const textMatches = allTextMatches.filter(matchesFilters);
    const visualMatches = allVisualMatches.filter(matchesFilters);
    const files = preserveLoadedThumbnails([...textMatches, ...visualMatches]);
    contentCountIsAuthoritative.value = true;

    clearSelectionForFileListUpdate();
    resetGroupingState();
    fileList.value = files;
    currentSearchFileIds.value = fileList.value
      .map(file => Number(file.id))
      .filter(id => Number.isFinite(id) && id > 0);
    totalFileCount.value = fileList.value.length;
    totalFileSize.value = fileList.value.reduce((total, file) => total + getMediaItemSize(file), 0);

    const groups = isFilmstripView.value ? [] : [
      textMatches.length > 0
        ? {
            id: 'search-text',
            label: localeMsg.value.search.text_matches,
            icon: IconFileSearch,
            files: textMatches,
            countLabel: String(textMatches.length),
          }
        : null,
      visualMatches.length > 0
        ? {
            id: 'search-visual',
            label: localeMsg.value.search.semantic_matches,
            icon: IconPhotoSearch,
            files: visualMatches,
            countLabel: String(visualMatches.length),
          }
        : null,
    ].filter(Boolean) as Array<{ id: string; label: string; icon: any; files: any[]; countLabel: string }>;

    let fileIndex = 0;
    for (const group of groups) {
      const rowIndex = groupedRows.value.length;
      const size = group.files.reduce((total, file) => total + getMediaItemSize(file), 0);
      groupedRows.value.push({
        type: 'group',
        id: `group-row-${group.id}`,
        group_id: group.id,
        label: group.label,
        icon: group.icon,
        count: group.files.length,
        countLabel: group.countLabel,
        size,
      });
      groupedTimelineGroups.value.push({
        groupId: group.id,
        label: group.label,
        icon: group.icon,
        count: group.files.length,
        size,
        rowIndex,
      });
      groupMetaMap.set(group.id, { count: group.files.length, size });
      groupFileIdsCache.set(group.id, group.files.map(file => Number(file.id)));

      for (let groupFileIndex = 0; groupFileIndex < group.files.length; groupFileIndex++) {
        // Always reference the reactive object stored in fileList. Thumbnail
        // updates made through the raw search result do not trigger a rerender.
        const loadedFile = fileList.value[fileIndex];
        const id = Number(loadedFile?.id || 0);
        if (id > 0) fileIdToGroupId.set(id, group.id);
        groupedRows.value.push({
          type: 'item',
          id: `search-item-${group.id}-${id}`,
          group_id: group.id,
          file_index: fileIndex,
          file: loadedFile,
        });
        fileIndex++;
      }
    }

    groupedModeActive.value = groups.length > 0;
    totalRowCount.value = groupedRows.value.length;
    selectedItemIndex.value = fileList.value.length > 0 ? 0 : -1;
    scrollPosition.value = 0;
    markDedupSourceUpdated(requestId);
    openImageViewer(0, false, true);

    if (fileList.value.length > 0) {
      getFileListThumb(fileList.value);
    }
  } finally {
    if (requestId === currentContentRequestId) {
      isLoading.value = false;
      hasLoadedInitialResult.value = true;
      contentReady.value = true;
    }
  }
}

let contentUpdateSeq = 0;

async function updateContent(force = false, preserveMultiSelection = selectMode.value, preserveQuickView = false) {
  rememberViewFocus();
  displayedViewFocusKey = null;
  deferredVisibleRange = null;
  pendingScopeSelectionChange = false;
  const updateSeq = ++contentUpdateSeq;
  const newIndex = config.main.sidebarIndex;
  const nextAlbumId = newIndex === SIDEBAR.ALBUM ? Number(libConfig.album.id || 0) : 0;
  const isCurrentAlbumIndexing =
    newIndex === SIDEBAR.ALBUM &&
    libConfig.activePane !== 'collection' &&
    !!libConfig.album.id &&
    libConfig.album.id > 0 &&
    Number(libConfig.index.albumQueue[0] || 0) === Number(libConfig.album.id);

  if (
    !force &&
    isScanStreamingMode.value &&
    isCurrentAlbumIndexing &&
    nextAlbumId > 0
  ) {
    enterScanStreamingMode(nextAlbumId);
    queueScanStreamingPull(nextAlbumId, Number(libConfig.index.discovered || 0));
    return;
  }

  // Reset temp view mode on any content update
  tempViewMode.value = 'none';
  activeTagBreadcrumbs.value = [];
  if (!preserveQuickView) showQuickView.value = false;
  isSlideShow.value = false;
  stopSlideShow();

  backupState.value = null;
  
  // Increment request ID to cancel any previous thumbnail generation and reset queue
  invalidateThumbnailRequests();
  const requestId = ++currentContentRequestId;
  pendingFolderSyncRequest.value = null;
  // Leaving the folder view re-arms its sync, so coming back picks up changes that
  // leave the folder mtime untouched (e.g. OneDrive "Free up space").
  if (newIndex !== SIDEBAR.ALBUM || !libConfig.album.id || libConfig.album.selected) {
    lastSyncedAlbumFolder = '';
  }

  contentReady.value = false;
  contentCountIsAuthoritative.value = false;
  imageSearchError.value = false;
  imageSearchLanguageUnsupported.value = false;
  isCurrentFolderExcluded.value = false;
  isCurrentFolderMissing.value = false;

  if (preserveMultiSelection) {
    captureSelectionForFileListRefresh();
  } else {
    pendingSelectionRestore = null;
  }

  // Reset file list immediately to reflect UI change
  clearSelectionForFileListUpdate();
  clearContentRows();
  isLoading.value = true;

  await nextTick();
  if (updateSeq !== contentUpdateSeq) return; // superseded by a later updateContent call
  await waitForContentLoadingPaint();
  if (requestId !== currentContentRequestId) return;

  if (libConfig.activePane === 'collection') {
    const collectionId = Number(libConfig.collection.selectedId || 0);
    const libraryId = libConfig._libraryId;
    if (collectionId <= 0) {
      contentTitle.value = localeMsg.value.collection.title;
      showEmptyContent(requestId);
      return;
    }

    const collections = await listCollections();
    if (requestId !== currentContentRequestId || pendingScopeSelectionChange
      || libConfig._libraryId !== libraryId || libConfig.activePane !== 'collection'
      || Number(libConfig.collection.selectedId) !== collectionId) return;
    const collection = Array.isArray(collections)
      ? collections.find((item: any) => Number(item.id) === collectionId)
      : null;
    if (!collection) {
      libConfig.collection.selectedId = null;
      contentTitle.value = localeMsg.value.collection.title;
      showEmptyContent(requestId);
      return;
    }

    contentTitle.value = collection.name || localeMsg.value.collection.title;
    restoreViewFocus(['collection', collectionId]);
    getCollectionFileList(collectionId, requestId);
    return;
  }

  if(newIndex === SIDEBAR.LIBRARY) {
    switch ((libConfig.library as any).item) {
      case LIB_ITEM.FAV:
        contentTitle.value = localeMsg.value.favorite.files;
        restoreViewFocus(['library', 'fav']);
        getFileList({ isFavorite: true }, requestId);
        break;
      case LIB_ITEM.TODAY:
        contentTitle.value = localeMsg.value.library.on_this_day;
        restoreViewFocus(['library', 'today']);
        getFileList({ startDate: -1, endDate: -1, calendarSort: DATE_SORT.TAKEN_DESC }, requestId);
        break;
      case LIB_ITEM.RECENT:
        contentTitle.value = localeMsg.value.library.recently_added;
        restoreViewFocus(['library', 'recent']);
        getFileList({ addedSince: Math.floor(Date.now() / 1000) - 30 * 24 * 60 * 60 }, requestId);
        break;
      case LIB_ITEM.RATINGS:
        if (libConfig.rating.item === RATE.ALL) {
          contentTitle.value = `${localeMsg.value.rating.title} > ${localeMsg.value.rating.rated}`;
          restoreViewFocus(['library', 'rating', RATE.ALL]);
          getFileList({ rating: RATE.ALL }, requestId);
        } else if (libConfig.rating.item === RATE.UNRATED) {
          contentTitle.value = `${localeMsg.value.rating.title} > ${localeMsg.value.rating.unrated}`;
          restoreViewFocus(['library', 'rating', RATE.UNRATED]);
          getFileList({ rating: RATE.UNRATED }, requestId);
        } else if ((libConfig.rating.item || 0) > 0) {
          const rating = Number(libConfig.rating.item || 0);
          const key = ratingLabelKey(rating);
          contentTitle.value = `${localeMsg.value.rating.title} > ${key ? localeMsg.value.rating[key] : `${rating}★`}`;
          restoreViewFocus(['library', 'rating', rating]);
          getFileList({ rating }, requestId);
        } else {
          contentTitle.value = localeMsg.value.rating.title;
          showEmptyContent(requestId);
        }
        break;
      case LIB_ITEM.CULLING: {
        const cullingItem = libConfig.culling.item;
        const label = cullingItem === CULLING.PICK
          ? localeMsg.value.culling.picks
          : cullingItem === CULLING.REJECT
            ? localeMsg.value.culling.rejected
            : localeMsg.value.culling.unreviewed;
        contentTitle.value = `${localeMsg.value.culling.title} > ${label}`;
        const cullingFlag = cullingItem === CULLING.PICK
          ? 1
          : cullingItem === CULLING.REJECT
            ? 2
            : 0;
        restoreViewFocus(['library', 'culling', cullingFlag]);
        getFileList({ cullingFlag }, requestId);
        break;
      }
      case LIB_ITEM.SUBJECTS: {
        const smartId = libConfig.library.smartId;
        if (!smartId) {
          contentTitle.value = localeMsg.value.subject.title;
          showEmptyContent(requestId);
          break;
        }
        const smartTag = getSmartTagById(smartId);
        if (!smartTag) {
          contentTitle.value = localeMsg.value.subject.title;
          showEmptyContent(requestId);
          break;
        }
        // Reloads (including catalog changes) refresh counts through the same
        // unfiltered query and guarded commit path as explicit sidebar clicks.
        uiStore.requestCountUpdate({ source: 'library', item: LIB_ITEM.SUBJECTS, smartId });
        const smartTagLabel = localeMsg.value.subject.items?.[smartTag.id] || smartTag.id;
        contentTitle.value = `${localeMsg.value.subject.title} > ${smartTagLabel}`;
        restoreViewFocus(['library', 'subject', String(smartTag.id)]);
        getImageSearchFileList(
          smartTag.prompt,
          0,
          requestId,
          smartTag.threshold ?? config.smartTagSearchThreshold,
        );
        break;
      }
      default:
        contentTitle.value = localeMsg.value.library.all_files;
        restoreViewFocus(['library', 'all']);
        getFileList({}, requestId);
        break;
    }
  }
  else if(newIndex === SIDEBAR.ALBUM) {
    if(libConfig.album.id === null) {
      contentTitle.value = "";
    } else if(libConfig.album.id === 0) {   // all files
      contentTitle.value = localeMsg.value.library.all_files;
      restoreViewFocus(['library', 'all']);
      getFileList({}, requestId);
    } else {
      getAlbum(libConfig.album.id).then(async album => {
        if (requestId !== currentContentRequestId) return;
        if(album) {
          album.is_accessible = await checkAlbumAccessibility(album.id);
          if (requestId !== currentContentRequestId) return;
          restoreFolderFocus(album);
          if(libConfig.album.selected) {     
            // album is selected, show all files including subfolders
            contentTitle.value = album.name;
            if (album.is_accessible === false) {
              if (requestId !== currentContentRequestId) return;
              isCurrentFolderMissing.value = true;
            }
            getFileList({ searchAllSubfolders: album.path }, requestId);
          } else {                        
            // folder is selected, show files in the folder
            const folderPath = libConfig.album.folderPath || "";
            const folderId = Number(libConfig.album.folderId || 0);
            const folderAccessible = album.is_accessible !== false && !!folderPath && await isDirectoryAccessible(folderPath);
            if (requestId !== currentContentRequestId) return;
            setFolderAccessibility(folderPath, folderAccessible);
            if (!folderAccessible) {
              if (requestId !== currentContentRequestId) return;
              isCurrentFolderMissing.value = true;
              contentTitle.value = formatFolderBreadcrumb(folderPath, album.path);
              getFileList(config.settings.showSubfolderFiles
                ? { searchAllSubfolders: folderPath }
                : { searchFolder: folderPath }, requestId);
              return;
            }
            getFolderSearchExcluded(folderPath).then(excluded => {
              if (requestId === currentContentRequestId) isCurrentFolderExcluded.value = !!excluded;
            });
            contentTitle.value = formatFolderBreadcrumb(folderPath, album.path);
            const folderQueryParams = () => config.settings.showSubfolderFiles
              ? { searchAllSubfolders: folderPath }
              : { searchFolder: folderPath };
            const initialList = getFileList(folderQueryParams(), requestId);
            const syncLibraryId = libConfig._libraryId;
            const syncKey = `${syncLibraryId}:${album.id}:${folderId}:${folderPath}`;
            if (folderId > 0 && folderPath && (lastSyncedAlbumFolder !== syncKey || pendingFolderSyncs.has(syncKey))) {
              pendingFolderSyncRequest.value = requestId;
              lastSyncedAlbumFolder = syncKey;
              let sync = pendingFolderSyncs.get(syncKey);
              if (!sync) {
                let signalFirstBatch!: (ready: boolean) => void;
                const firstBatch = new Promise<boolean>(resolve => { signalFirstBatch = resolve; });
                const result = syncAlbumFolderMtimes(album.id, folderId, folderPath,
                  () => signalFirstBatch(true), Math.max(1, visibleItemCount.value + columnCount.value))
                  .finally(() => signalFirstBatch(false));
                sync = { result, firstBatch };
                pendingFolderSyncs.set(syncKey, sync);
              }
              const activeSync = sync;
              let folderRequestId = requestId;
              const isCurrentFolder = () => folderRequestId === currentContentRequestId
                && syncLibraryId === libConfig._libraryId
                && config.main.sidebarIndex === SIDEBAR.ALBUM
                && libConfig.activePane !== 'collection' && !libConfig.album.selected
                && Number(libConfig.album.id) === Number(album.id)
                && Number(libConfig.album.folderId) === folderId
                && libConfig.album.folderPath === folderPath;
              const refreshFolderList = async () => {
                if (!isCurrentFolder()) return;
                const visibleRange = { ...lastVisibleRange };
                captureSelectionForFileListRefresh();
                if (!selectMode.value && isRealFileItem(activeSelectedFile.value)) {
                  rememberFocusedFileForPresentationRefresh();
                }
                pendingRestoreScrollTop.value = gridViewRef.value?.getScrollTop() ?? null;
                folderRequestId = ++currentContentRequestId;
                await getFileList(folderQueryParams(), folderRequestId);
                if (isCurrentFolder()) {
                  const start = Math.max(0, visibleRange.start);
                  const end = visibleRange.end >= start ? visibleRange.end + 1 : start + visibleItemCount.value + columnCount.value;
                  await fetchDataRange(start, end);
                }
              };
              // One early refresh, then the final result. Serialize them with the initial query.
              const firstBatchRefresh = Promise.all([initialList, activeSync.firstBatch])
                .then(([, ready]) => { if (ready) return refreshFolderList(); })
                .catch(error => console.error('folder first batch refresh failed:', error));
              activeSync.result.then(async syncResult => {
                if (pendingFolderSyncs.get(syncKey) === activeSync) pendingFolderSyncs.delete(syncKey);
                if (syncResult?.current_folder_synced && syncLibraryId === libConfig._libraryId) {
                  void refreshFolderSidebarCounts([folderPath], album.path);
                }
                await firstBatchRefresh;
                if (syncResult?.current_folder_synced) await refreshFolderList();
              }).catch(error => {
                if (pendingFolderSyncs.get(syncKey) === activeSync) pendingFolderSyncs.delete(syncKey);
                console.error('folder sync failed:', error);
              }).finally(() => {
                if (pendingFolderSyncRequest.value === requestId) pendingFolderSyncRequest.value = null;
              });
            }
          }
        } else {
          contentTitle.value = "";
        }
      });
    }
  }
  else if(newIndex === SIDEBAR.SMART_ALBUM) {
    const smartAlbumType = libConfig.smartAlbum.type;
    const smartAlbumId = libConfig.smartAlbum.id;
    if (smartAlbumType === 'custom' && smartAlbumId) {
      const smartAlbum = (libConfig.smartAlbums || []).find((item: any) => item.id === smartAlbumId);
      if (smartAlbum) {
        contentTitle.value = smartAlbum.name || '';
        restoreViewFocus(['smart', String(smartAlbum.id)]);
        getSmartFileList(smartAlbum, requestId);
      } else {
        contentTitle.value = "";
        showEmptyContent(requestId);
      }
    } else {
      contentTitle.value = "";
      showEmptyContent(requestId);
    }
  }
  else if(newIndex === SIDEBAR.SEARCH) {
    if (libConfig.search.searchText) {
      contentTitle.value = localeMsg.value.search.title + ' - ' + libConfig.search.searchText;
      getUnifiedSearchFileList(libConfig.search.searchText, requestId);
    } else {
      contentTitle.value = localeMsg.value.search.title;
      showEmptyContent(requestId);
    }
  }
  else if(newIndex === SIDEBAR.CALENDAR) {
    if(libConfig.calendar.year === null) {
      contentTitle.value = "";
      showEmptyContent(requestId);
    } else {
      if (libConfig.calendar.month === -1) {          // yearly
        contentTitle.value = formatDate(libConfig.calendar.year!, 1, 1, 'year');
      } else if (libConfig.calendar.date === -1) {    // monthly
        contentTitle.value = formatDate(libConfig.calendar.year!, libConfig.calendar.month!, 1, 'month');
      } else {                                    // daily
        contentTitle.value = formatDate(libConfig.calendar.year!, libConfig.calendar.month!, libConfig.calendar.date!, 'date_long');
      }
      const [startDate, endDate] = getCalendarDateRange(libConfig.calendar.year!, libConfig.calendar.month!, libConfig.calendar.date!);
      restoreViewFocus(['calendar', Number(libConfig.calendar.year), Number(libConfig.calendar.month ?? -1), Number(libConfig.calendar.date ?? -1)]);
      getFileList({ startDate, endDate }, requestId);
    }
  } 
  else if(newIndex === SIDEBAR.TAG) {
    const multi = !!libConfig.tag.multi;
    const ids = multi ? [...(libConfig.tag.selectedIds || [])] : (libConfig.tag.id ? [libConfig.tag.id] : []);
    const any = !!libConfig.tag.matchAny;
    const exclude = multi ? [...(libConfig.tag.excludedIds || [])] : [];
    if (!ids.length && !exclude.length) {
      activeTagBreadcrumbs.value = [];
      contentTitle.value = multi ? localeMsg.value.tag.title : '';
      if (multi) {
        restoreViewFocus(['tags', any ? 'any' : 'all']);
        getFileList({ tagFilter: { ids: [], any, exclude } }, requestId);
      }
      else showEmptyContent(requestId);
    } else if (multi) {
      const label = (list: number[]) => Promise.all(list.map(id => getTagName(id))).then(names => names
        .filter(Boolean)
        .map(name => tagBreadcrumbSegments({ path: String(name) }).join(' / ')));
      Promise.all([label(ids), label(exclude)]).then(([included, excluded]) => {
        if (requestId !== currentContentRequestId) return;
        activeTagBreadcrumbs.value = [];
        contentTitle.value = tagFilterTitle(included, excluded, any);
        const sortedIds = [...ids].map(Number).sort((a, b) => a - b);
        const excludedKey = exclude.length ? ['not', ...[...exclude].map(Number).sort((a, b) => a - b)] : [];
        restoreViewFocus(['tags', any ? 'any' : 'all', ...sortedIds, ...excludedKey]);
        getFileList({ tagFilter: { ids, any, exclude } }, requestId);
      });
    } else {
      getAllTags(0).then(async allTags => {
        if (requestId !== currentContentRequestId) return;
        const chain = Array.isArray(allTags) ? tagBreadcrumbChain(allTags, ids[0]) : [];
        if (chain.length > 0) {
          activeTagBreadcrumbs.value = chain.map(tag => ({ id: tag.id, name: tag.name }));
          contentTitle.value = chain.map(tag => tag.name).join(' > ');
        } else {
          const name = await getTagName(ids[0]);
          if (requestId !== currentContentRequestId) return;
          activeTagBreadcrumbs.value = [];
          contentTitle.value = formatTagBreadcrumb(name || '');
        }
        restoreViewFocus(['tag', Number(ids[0])]);
        getFileList({ tagId: ids[0] }, requestId);
      });
    }
  }
  else if(newIndex === SIDEBAR.PERSON) {
    if (libConfig.person.groupId !== null && libConfig.person.groupId !== undefined) {
      contentTitle.value = libConfig.person.groupName || `${localeMsg.value.sidebar.people}`;
      restoreViewFocus(['person-group', Number(libConfig.person.groupId)]);
      getFileList({ personId: 0, personGroupId: libConfig.person.groupId }, requestId);
    } else if (libConfig.person.id === null) {
      contentTitle.value = "";
      showEmptyContent(requestId);
    } else {
      contentTitle.value = libConfig.person.name || `${localeMsg.value.sidebar.people}`;
      restoreViewFocus(['person', Number(libConfig.person.id)]);
      getFileList({ personId: libConfig.person.id }, requestId);
    }
  }
  else if(newIndex === SIDEBAR.LOCATION) {
    if(libConfig.location.cc === null && libConfig.location.admin1 === null) {
      contentTitle.value = "";
      showEmptyContent(requestId);
    } else {
      const unknownLocation = localeMsg.value.search.unknown_location;
      const locationPath = [getCountryName(libConfig.location.cc, locale.value) || unknownLocation];
      if (libConfig.location.admin1) locationPath.push(getLocalizedAdmin1(libConfig.location.cc, libConfig.location.admin1, locale.value));
      if (libConfig.location.name) locationPath.push(getLocalizedCity(libConfig.location.cc, libConfig.location.name, locale.value));
      contentTitle.value = locationPath.join(' > ');
      restoreViewFocus([
        'location',
        libConfig.location.cc ?? '',
        libConfig.location.admin1 ?? '',
        libConfig.location.name ?? '',
      ]);
      getFileList({ locationDepth: libConfig.location.name !== null ? 3 : libConfig.location.admin1 !== null ? 2 : 1, locationCc: libConfig.location.cc, locationAdmin1: libConfig.location.admin1 || '', locationName: libConfig.location.name || '' }, requestId);
    }
  }
  else if(newIndex === SIDEBAR.CAMERA) {
    if (!config.camera.isCamera) {
      const lensMake = (libConfig.camera as any).lensMake;
      const lensModel = (libConfig.camera as any).lensModel;
      if (lensMake === null) {
        contentTitle.value = "";
        showEmptyContent(requestId);
      } else if (lensModel) {
        contentTitle.value = `${lensMake} > ${lensModel}`;
        restoreViewFocus(['lens', String(lensMake), String(lensModel)]);
        getFileList({ lensMake, lensModel }, requestId);
      } else {
        contentTitle.value = `${lensMake}`;
        restoreViewFocus(['lens', String(lensMake)]);
        getFileList({ lensMake }, requestId);
      }
    } else if(libConfig.camera.make === null) {
      contentTitle.value = "";
      showEmptyContent(requestId);
    } else {
      if(libConfig.camera.model) {
        contentTitle.value = `${libConfig.camera.make} > ${libConfig.camera.model}`;
        restoreViewFocus(['camera', String(libConfig.camera.make), String(libConfig.camera.model)]);
        getFileList({ make: libConfig.camera.make, model: libConfig.camera.model }, requestId);
      } else {
        contentTitle.value = `${libConfig.camera.make}`;
        restoreViewFocus(['camera', String(libConfig.camera.make)]);
        getFileList({ make: libConfig.camera.make }, requestId);
      } 
    }
  } 

  if(fileList.value.length === 0) {
    isLoading.value = false;
  }
}

// --- Similar Search Mode Logic ---
function enterSimilarSearchMode(file: any) {
  if (file.file_type !== 1 && file.file_type !== 3) {
    return;
  }

  // Increment request ID to cancel any previous thumbnail generation and reset queue
  invalidateThumbnailRequests();
  // 1. Backup current state
  if (tempViewMode.value === 'none') {
    backupState.value = createViewBackup();
  }

  // 2. Set mode
  tempViewMode.value = 'similar';
  showQuickView.value = false;
  
  // 3. Update Title to indicate context
  contentTitle.value = localeMsg.value.search.similar_images + ' - ' + file.name;

  // 4. Perform Search (reusing existing API call logic)
  const requestId = ++currentContentRequestId;
  showLoadingContent(requestId);
  
  // Reset scroll and selection
  scrollPosition.value = 0;
  selectedItemIndex.value = 0;
  if (gridViewRef.value) {
    gridViewRef.value.scrollToPosition(0);
  }
  
  getImageSearchFileList("", file.id, requestId);
}

// --- Person Search Mode Logic ---
async function enterPersonSearchMode(file: any) {
  if (!file || !file.id) {
    return;
  }

  // fetch faces
  const faces = await getFacesForFile(file.id);
  if (!faces || faces.length === 0) {
     toast.info(localeMsg.value.tooltip.not_found.recognized_person || "No recognized person found");
     return;
  }

  // Find first face with person_id
  const face = faces.find((f: any) => f.person_id && f.person_id > 0);
  if (!face) {
     toast.info(localeMsg.value.tooltip.not_found.recognized_person || "No recognized person found");
     return;
  }

  await enterPersonTempView(Number(face.person_id), face.person_name || '');
}

// Open a temporary view of all photos of a specific person. Used by both
// "find this person" and clicking a person name in the file info panel.
async function enterPersonTempView(personId: number, personName: string) {
  if (!personId || personId <= 0) return;

  // Increment request ID to cancel any previous thumbnail generation and reset queue
  invalidateThumbnailRequests();
  // 1. Backup current state
  if (tempViewMode.value === 'none') {
    backupState.value = createViewBackup();
  }

  // 2. Set mode
  tempViewMode.value = 'person';
  showQuickView.value = false;

  // 3. Update libConfig.person to reflect the selected person
  suppressPersonContextRefresh = true;
  libConfig.person.id = personId;
  libConfig.person.name = personName || null;
  libConfig.person.groupId = null;
  libConfig.person.groupName = null;
  await nextTick();
  suppressPersonContextRefresh = false;

  // 4. Update Title to indicate context
  contentTitle.value = personName || localeMsg.value.sidebar.people;

  // 5. Perform Search
  const requestId = ++currentContentRequestId;
  showLoadingContent(requestId);

  // Reset scroll and selection
  scrollPosition.value = 0;
  selectedItemIndex.value = 0;
  if (gridViewRef.value) {
    gridViewRef.value.scrollToPosition(0);
  }

  getFileList({ personId, searchFileType: config.search.fileType }, requestId);
}

// Click a person name in the file info panel → "find this person".
function handleNavigatePerson(payload: { personId: number; personName: string }) {
  void enterPersonTempView(Number(payload?.personId || 0), payload?.personName || '');
}

function enterAlbumPreviewMode(file: any, targetFolderPath?: string) {
  if (!file?.album_id || !file.file_path) return;
  const folderPath = targetFolderPath || getFolderPath(file.file_path);
  if (!folderPath) return;
  if (tempViewMode.value === 'album' && currentQueryParams.value.searchFolder === folderPath) return;

  // 1. Backup current state
  if (tempViewMode.value === 'none') {
    backupState.value = createViewBackup();
  }
  
  // Increment request ID to cancel any previous thumbnail generation and reset queue
  invalidateThumbnailRequests();
  // 2. Set mode
  tempViewMode.value = 'album';
  showQuickView.value = false;
  const requestId = ++currentContentRequestId;
  
  // 3. Update Title and Fetch Files
  getAlbum(file.album_id).then((album: any) => {
    if (requestId !== currentContentRequestId) return;
    if (album) {
      if(folderPath === album.path) { // current folder is root
        contentTitle.value = album.name;
      } else {
        contentTitle.value = formatFolderBreadcrumb(folderPath || "", album.path);
      };
    }
  });

  // 4. Fetch Files
  showLoadingContent(requestId);
  
  // Reset scroll and selection
  scrollPosition.value = 0;
  selectedItemIndex.value = 0;
  if (gridViewRef.value) {
    gridViewRef.value.scrollToPosition(0);
  }
  
  pendingFocusedFileId = folderPath === getFolderPath(file.file_path) ? Number(file.id) : null;
  getFileList({ searchFolder: folderPath, searchAllSubfolders: '' }, requestId);
}

function exitTempViewMode() {
  if (!backupState.value) return;

  const state = backupState.value;
  ++currentContentRequestId;
  pendingFocusedFileId = null;
  
  // 1. Restore State (sync back metadata changes & removals made in temp view)
  clearSelectionForFileListUpdate();
  const tempMetaById = new Map<number, any>();
  for (const item of fileList.value) {
    if (isRealFileItem(item)) tempMetaById.set(Number(item.id), item);
  }
  const removedSequenceIds = new Set<number>();
  if (tempViewMode.value === 'sequence' && sequenceTempViewOriginalIds) {
    for (const id of sequenceTempViewOriginalIds) {
      if (!tempMetaById.has(id)) removedSequenceIds.add(id);
    }
  }
  sequenceTempViewOriginalIds = null;

  let removedCount = 0;
  let removedSize = 0;
  const restoredList = removedSequenceIds.size > 0
    ? state.fileList.filter((file: any) => {
        if (isRealFileItem(file) && removedSequenceIds.has(Number(file.id))) {
          removedCount += 1;
          removedSize += getMediaItemSize(file);
          return false;
        }
        return true;
      })
    : state.fileList;

  for (const file of restoredList) {
    if (!file) continue;
    file.isSelected = false;
    const updated = isRealFileItem(file) ? tempMetaById.get(Number(file.id)) : null;
    if (updated) {
      file.rating = updated.rating;
      file.is_favorite = updated.is_favorite;
      file.culling_flag = updated.culling_flag;
      file.rotate = updated.rotate;
    }
  }
  // Keep thumbnails loaded in the temporary view when restoring its source list.
  fileList.value = preserveLoadedThumbnails(restoredList);
  if (removedCount > 0) {
    state.totalFileCount = Math.max(0, state.totalFileCount - removedCount);
    state.totalFileSize = Math.max(0, state.totalFileSize - removedSize);
  }
  groupedModeActive.value = Boolean(state.groupedModeActive);
  groupedRows.value = state.groupedRows || [];
  totalRowCount.value = Number(state.totalRowCount || 0);
  groupedTimelineGroups.value = state.groupedTimelineGroups || [];
  folderGroupRoots.value = state.folderGroupRoots || [];
  groupMetaMap.clear();
  for (const [groupId, meta] of state.groupMetaEntries || []) {
    groupMetaMap.set(groupId, meta);
  }
  fileIdToGroupId.clear();
  for (const [fileId, groupId] of state.fileIdToGroupIdEntries || []) {
    fileIdToGroupId.set(fileId, groupId);
  }
  groupSelectedCountMap.value = {};
  groupSelectedSizeMap.value = {};
  totalFileCount.value = state.totalFileCount;
  totalFileSize.value = state.totalFileSize;
  contentCountIsAuthoritative.value = state.contentCountIsAuthoritative;
  countedFolderRequestId.value = currentContentRequestId;
  isLoading.value = false;
  contentReady.value = true;
  contentTitle.value = state.contentTitle;
  activeTagBreadcrumbs.value = Array.isArray(state.activeTagBreadcrumbs)
    ? state.activeTagBreadcrumbs.map((tag: { id: number; name: string }) => ({ ...tag }))
    : [];
  selectedItemIndex.value = state.selectedItemIndex;
  scrollPosition.value = state.scrollPosition;
  timelineData.value = state.timelineData;
  currentQueryParams.value = state.currentQueryParams;
  currentQuerySource.value = state.currentQuerySource || 'query';
  currentSmartQueryParams.value = state.currentSmartQueryParams || null;
  currentCollectionId.value = state.currentCollectionId || null;
  currentSearchFileIds.value = [...(state.currentSearchFileIds || [])];
  // Increment request ID to cancel any previous thumbnail generation (from temp view)
  invalidateThumbnailRequests();
  if (tempViewMode.value === 'map' && isRealFileItem(activeSelectedFile.value)) {
    // The restored selection can be outside the grid viewport; the old request
    // was cancelled on entering or leaving the temporary view.
    void getFileListThumb([activeSelectedFile.value], { viewportBound: false });
  }

  // 2. Reset Mode
  tempViewMode.value = 'none';
  showQuickView.value = false;
  backupState.value = null;

  // 3. Restore Scroll Position (need to wait for Vue to re-render the list)
  // Using nextTick or a small timeout
  setTimeout(() => {
    if (gridViewRef.value) {
      gridViewRef.value.scrollToPosition(state.scrollTop);
    }
  }, 0);
  
  // 4. Ensure the originally selected item is highlighted/visible logic is handled by the restored index
  updateSelectedImage(selectedItemIndex.value);
}

function handleTitleClick() {
  switch (tempViewMode.value) {
    case 'similar':
    case 'camera':
    case 'lens':
    case 'location':
    case 'tag':
      exitTempViewMode();
      break;
    case 'person':
      config.main.sidebarIndex = SIDEBAR.PERSON;
      break;
    case 'album':
      config.main.sidebarIndex = SIDEBAR.ALBUM;

      // Get first file to extract album info
      const file = fileList.value[0];
      if (!file || !file.album_id || !file.folder_id) return;
      
      const folderPath = getFolderPath(file.file_path);
      
      // Set libConfig.album to select this folder in Album tab
      libConfig.album.id = file.album_id;
      libConfig.album.folderId = file.folder_id;
      libConfig.album.folderPath = folderPath;
      libConfig.album.selected = false;
      
      // Emit event to trigger album expansion in AlbumList
      tauriEmit('expand-album-folder', { albumId: file.album_id, folderPath: folderPath });
      break;
    default:
      break;
  }

  exitTempViewMode();
}

// update file state after a save from either FileInfo or EditImage
const onFileSaved = async (success: boolean, payload: SavedFilePayload = {}) => {
  if (success) {
    if (payload.saveAsNew && payload.filePath) {
      uiStore.updateFileVersion(payload.filePath);
      clearPreviewPreloadCache(payload.filePath);
      const inserted = await indexAndInsertSavedFile(payload.filePath, payload.saveAsContext || null);
      if (!inserted) {
        await updateContent();
      } else {
        getCurrentQueryTimeLine().then(data => {
          timelineData.value = data;
        });
      }
      toast.success(localeMsg.value.tooltip.save_image.save_as_success || localeMsg.value.tooltip.save_image.success);
    } else {
      const sourceId = Number(payload.sourceFileId || 0);
      const savedIndex = sourceId > 0
        ? fileList.value.findIndex(file => Number(file?.id) === sourceId)
        : selectedItemIndex.value;
      const savedFile = savedIndex >= 0
        ? fileList.value[savedIndex]
        : (sourceId > 0 ? await getFileInfo(sourceId) : null);
      if (savedFile?.file_path) {
        uiStore.updateFileVersion(savedFile.file_path);
        clearPreviewPreloadCache(savedFile.file_path);
      }
      if (savedFile && payload.nonDestructive) {
        const updated = await getFileInfo(savedFile.id);
        if (updated) {
          Object.assign(savedFile, updated);
          clearCachedThumbnailDataUrl(savedFile.id, config.settings.thumbnailSize);
          await getFileListThumb([savedFile], { bustCache: true, viewportBound: false });
          refreshFileGeometryLayout();
          await updateSelectedImage(selectedItemIndex.value);
          const savedPath = savedFile.file_path;
          savedFile.file_path = '';
          await nextTick();
          savedFile.file_path = savedPath;
          fileInfoRevision.value++;
        }
      } else if (savedFile && Number(savedFile.rotate || 0) !== 0) {
        savedFile.rotate = 0;
        refreshFileGeometryLayout();
        await setFileRotate(savedFile.id, 0);
        await syncFileMetaToImageViewer(savedFile.id, { rotate: 0 });
      }
      if (savedFile && !payload.nonDestructive) await updateFile(savedFile);
      if (savedFile) {
        await tauriEmit('message-from-content', {
          message: 'file-saved',
          fileId: savedFile.id,
          file: savedFile,
        });
      }
      toast.success(localeMsg.value.tooltip.save_image.success);
    }
  } else {
    toast.error(localeMsg.value.tooltip.save_image.failed);
  }
}

async function clickCopyFilePaths() {
  try {
    const files = selectMode.value
      ? await getActionableSelectedItemsForAction()
      : [activeSelectedFile.value];
    if (!files) return;
    const count = await copyFilePathsForFiles(files, config.settings.groupRawJpegPairs);
    if (count > 0) {
      toast.success(t('file_info.paths_copied', { count }));
    }
  } catch (error) {
    console.error('Failed to copy file paths:', error);
    toast.error(t('file_info.copy_path_failed'));
  }
}

const clickCopyImages = async (fallbackFile?: any) => {
  if (isProcessing.value) return;
  isProcessing.value = true;
  try {
    let files: any[] = [];
    let limit = 10;
    if (selectMode.value && selectedCount.value > 0) {
      const selectedItems = await getSelectedItemsForClipboard();
      if (!selectedItems) return;
      files = selectedItems;
      limit = CLIPBOARD_SELECTION_LIMIT * 2;
    } else if (fallbackFile) {
      files = [fallbackFile];
    }
    const result = await copyFilesToClipboard(files, {
      groupRawJpegPairs: config.settings.groupRawJpegPairs,
      limit,
    });
    if (result.offline) {
      toast.warning(t('offline.requires_original'));
      return;
    }
    if (result.cancelled) return;
    if (result.copiedCount > 0) {
      toast.success(t('tooltip.copy_image.success', { count: result.copiedCount.toLocaleString() }));
      const totalSelected = selectMode.value && selectedCount.value > 0 ? selectedCount.value : result.requestedCount;
      if (totalSelected > CLIPBOARD_SELECTION_LIMIT) {
        toast.warning(t('tooltip.copy_image.limit', { count: CLIPBOARD_SELECTION_LIMIT }));
      }
    } else {
      toast.error(localeMsg.value.tooltip.copy_image.failed);
    }
  } catch (error) {
    console.error('Failed to copy files to clipboard:', error);
  } finally {
    isProcessing.value = false;
  }
};

const launchInExternalApp = async (paths: string[], appPath: string) => {
  try {
    await openFilesWithApp(paths, appPath);
  } catch (error) {
    console.error('Failed to open external app:', error);
    toast.error(String(error).includes('File is online-only') ? t('offline.requires_original') : t('tooltip.open_external.failed'));
  }
};

const confirmExternalOpen = () => {
  const pending = pendingExternalOpen.value;
  showExternalOpenWarningMsgbox.value = false;
  pendingExternalOpen.value = null;
  if (pending) void launchInExternalApp(pending.paths, pending.appPath);
};

const cancelExternalOpen = () => {
  showExternalOpenWarningMsgbox.value = false;
  pendingExternalOpen.value = null;
};

const openInExternalApp = async (appId?: string) => {
  const items = selectMode.value
    ? (selectedCount.value > 0 ? await getActionableSelectedItemsForAction() : [])
    : [activeSelectedFile.value].filter(Boolean);
  if (!items || items.length === 0 || !await requireOriginalFiles(items)) return;

  const target = resolveExternalAppTarget(items, appId, config);
  if (target.kind === 'empty' || target.kind === 'no-files') return;
  if (target.kind === 'mixed') {
    toast.warning(t('tooltip.open_external.mixed_selection'));
    return;
  }
  if (target.kind === 'no-app') {
    toast.warning(t('tooltip.open_external.no_app'));
    return;
  }

  if (target.paths.length > EXTERNAL_OPEN_WARNING_THRESHOLD) {
    pendingExternalOpen.value = { paths: target.paths, appPath: target.appPath };
    showExternalOpenWarningMsgbox.value = true;
    return;
  }

  await launchInExternalApp(target.paths, target.appPath);
}

const onRenameFile = async (newName: string) => {
  if (!await requireCurrentOriginals()) return;
  if (selectedItemIndex.value < 0) return;
  const file = activeSelectedFile.value;
  let result;
  try {
    result = await renameSingleFile(file, newName, renamingFileName.value.ext ?? '');
  } catch (error) {
    errorMessage.value = `${localeMsg.value.msgbox.rename_file.error}: ${String(error)}`;
    return;
  }
  if (!result) {
    errorMessage.value = localeMsg.value.msgbox.rename_file.error;
    return;
  }
  if (result.unchanged) {
    showRenameMsgbox.value = false;
    return;
  }
  file.name = result.fileName;
  file.file_path = result.filePath;
  if (file.live_photo_video_id) {
    const updated = await getFileInfo(file.id).catch(() => null);
    if (updated) Object.assign(file, updated);
  }
  showRenameMsgbox.value = false;
  errorMessage.value = '';
}

const refreshAffectedAlbums = async (albumIds: Array<number | null | undefined>, refreshCounts = false) => {
  const libraryId = libConfig._libraryId;
  const uniqueAlbumIds = Array.from(
    new Set(
      albumIds
        .map((id) => Number(id || 0))
        .filter((id) => id > 0),
    ),
  );

  if (uniqueAlbumIds.length === 0) return;

  const albums = (
    await Promise.all(uniqueAlbumIds.map((albumId) => recountAlbum(albumId)))
  ).filter(Boolean);

  if (albums.length > 0 && libConfig._libraryId === libraryId) {
    await tauriEmit('albums-refreshed', { albums, refreshFolders: false, refreshCounts });
  }
};

const refreshLibraryTotalCount = async () => {
  await tauriEmit('library-total-refreshed', { source: 'content' });
};

function rebuildSelectionAfterListMutation(selectedIds: Set<number>) {
  let remainingCount = 0;
  let remainingSize = 0;
  selectedFileIds.clear();
  for (const file of fileList.value) {
    // Rows that are not loaded yet are null slots.
    if (!file) continue;
    const selected = isRealFileItem(file) && selectedIds.has(Number(file.id));
    file.isSelected = selected;
    if (selected) {
      selectedFileIds.add(Number(file.id));
      remainingCount++;
      remainingSize += getMediaItemSize(file);
    }
  }
  recomputeLoadedGroupSelectedCounts();
  selectedCount.value = remainingCount;
  selectedSize.value = remainingCount === totalFileCount.value ? totalFileSize.value : remainingSize;
  syncSelectionVersions();

  if (remainingCount === 0) {
    selectMode.value = false;
    lastSelectedIndex.value = -1;
    keyboardSelectionAnchorIndex.value = -1;
  }
}

const onMoveTo = () => withFileTransferAction(async () => {
  if (!await requireCurrentOriginals()) return;
  const affectedAlbumIds = new Set<number>();
  const affectedFolderPaths = new Set<string>();
  const destPath = String(libConfig.destFolder.folderPath || '');
  const destAlbumId = Number(libConfig.destFolder.albumId || 0);
  const destLabel = getFolderName(destPath) || destPath;
  let successCount = 0;

  // Resolve destination folder ID: when the user selects an album root (not a
  // subfolder), destFolder.folderId is null. Ensure the root folder record
  // exists in afolders so that moved files keep a valid folder_id.
  let destFolderId = Number(libConfig.destFolder.folderId || 0);
  if (destFolderId <= 0 && destPath) {
    if (destAlbumId > 0) {
      const resolved = await selectFolder(destAlbumId, destPath);
      if (resolved?.id) {
        destFolderId = resolved.id;
      }
    }
  }

  if (selectMode.value && selectedCount.value > 0) {    // multi-select mode
    const sourceLabel = t('toolbar.filter.select_count', { count: selectedCount.value.toLocaleString() });
    const items = await getActionableSelectedItemsForAction();
    if (!items) return;
    if (!await confirmLargeBatch(items.length)) return;
    const pairWarning = createBatchPairWarningReporter();
    const moves = await withFileTransferProgress(false, destPath, items.length, advance => withFileTransferBatch(async (batchId: number) => runWithKeyedConcurrency(
      items,
      item => getTransferDestinationKey(item),
      async item => {
        const movedFile = await moveFile(item.id, item.file_path, destFolderId, destPath, 'keep_both', batchId);
        pairWarning.onResult(movedFile);
        return { item, movedFile };
      },
      FILE_OPERATION_CONCURRENCY, advance,
    ), pairWarning.onError));
    const successfulMoves = moves.flatMap(result =>
      result.status === 'fulfilled' && result.value.movedFile ? [result.value] : [],
    );
    const successIds = successfulMoves.map(({ item }) => item.id);
    successfulMoves.forEach(({ item, movedFile }) => {
      affectedFolderPaths.add(getFolderPath(item.file_path));
      console.log('onMoveTo:', movedFile);
      affectedAlbumIds.add(Number(item.album_id || 0));
    });
    const failedCount = moves.filter(
      result => result.status === 'rejected' || !result.value.movedFile,
    ).length;
    if (successIds.length > 0) {
      successCount = successIds.length;
      const successIdSet = new Set(successIds);
      const remainingSelectedIds = new Set(
        items
          .filter(item => !successIdSet.has(item.id))
          .map(item => Number(item.id)),
      );
      fileList.value = fileList.value.filter((f) => !successIdSet.has(Number(f?.id)));
      totalFileCount.value = fileList.value.length;
      totalFileSize.value = fileList.value.reduce((total, file) => total + getMediaItemSize(file), 0);
      selectedItemIndex.value = fileList.value.length > 0 ? Math.min(selectedItemIndex.value, fileList.value.length - 1) : -1;
      rebuildSelectionAfterListMutation(remainingSelectedIds);
      toast.success(t('msgbox.move_to.success', { source: sourceLabel, dest: destLabel }));
    }
    if (failedCount > 0 && successCount > 0) {
      toast.error(t('msgbox.move_to.error', { source: sourceLabel, dest: destLabel }));
    }
  } 
  else if(selectedItemIndex.value >= 0) {               // single select mode
    const file = activeSelectedFile.value;
    const sourceLabel = file.name;
    const movedFile = await withFileTransferProgress(false, destPath, 1, async advance => {
      try {
        return await moveFile(file.id, file.file_path, destFolderId, destPath);
      } finally {
        advance();
      }
    });
    if(movedFile) {
      showPairingWarning(movedFile);
      affectedFolderPaths.add(getFolderPath(file.file_path));
      console.log('onMoveTo:', movedFile);
      affectedAlbumIds.add(Number(file.album_id || 0));
      removeFromFileList(selectedItemIndex.value);
      successCount = 1;
      toast.success(t('msgbox.move_to.success', { source: sourceLabel, dest: destLabel }));
    }
  }

  if (destAlbumId > 0) affectedAlbumIds.add(destAlbumId);
  if (successCount > 0) await refreshFolderSidebarCounts([...affectedFolderPaths, destPath]);
  await refreshAffectedAlbums(Array.from(affectedAlbumIds));
  await refreshLibraryTotalCount();
  if (successCount > 0 && (groupedModeActive.value || effectiveGroupBy.value > 0)) {
    await updateContent(true);
  }

  if (successCount === 0) {
    const sourceLabel = selectMode.value
      ? t('toolbar.filter.select_count', { count: selectedCount.value.toLocaleString() })
      : (activeSelectedFile.value?.name || '');
    toast.error(t('msgbox.move_to.error', { source: sourceLabel, dest: destLabel }));
  }

  showMoveTo.value = false;
});

const selectSystemDestination = async (title: string) => {
  const destination = await openDialog({
    title,
    multiple: false,
    directory: true,
  });
  return !destination || Array.isArray(destination) ? null : String(destination);
}

const requestFileConflict = (
  name: string,
  destination: string,
  showApplyAll: boolean,
  allowReplace = true,
): Promise<{ policy: FileConflictPolicy; applyAll: boolean }> => {
  fileConflictDialog.value = { show: true, name, destination, showApplyAll, allowReplace };
  return new Promise(resolve => {
    fileConflictResolver = resolve;
  });
}

const resolveFileConflict = (result: { policy: FileConflictPolicy; applyAll: boolean }) => {
  fileConflictDialog.value.show = false;
  fileConflictResolver?.(result);
  fileConflictResolver = null;
}

const resolveConflictPolicy = async (
  sourcePath: string,
  name: string,
  destPath: string,
  applyAllPolicy: FileConflictPolicy | null,
  showApplyAll: boolean,
  sameDestinationMeansSkip: boolean,
  claimedKeys?: Set<string>,
) => {
  const destinationPath = getFullPath(destPath, name);
  const isSamePath =
    normalizePathForCompare(sourcePath) === normalizePathForCompare(destinationPath);
  if (isSamePath && sameDestinationMeansSkip) {
    toast.info(t('msgbox.file_conflict.same_folder'));
    return { policy: 'skip' as FileConflictPolicy, applyAll: false };
  }
  const key = String(name || '').normalize('NFC').toLowerCase();
  if (claimedKeys?.has(key)) {
    if (applyAllPolicy === 'skip') {
      return { policy: 'skip' as FileConflictPolicy, applyAll: true };
    }
    return { policy: 'keep_both' as FileConflictPolicy, applyAll: false };
  }
  if (!await checkFileExists(destinationPath)) {
    claimedKeys?.add(key);
    return { policy: 'keep_both' as FileConflictPolicy, applyAll: false };
  }
  const result = applyAllPolicy && !(isSamePath && applyAllPolicy === 'replace')
    ? { policy: applyAllPolicy, applyAll: true }
    : await requestFileConflict(name, destPath, showApplyAll, !isSamePath);
  if (result.policy !== 'skip') claimedKeys?.add(key);
  return result;
}

const getFilesForFolderAction = async () => {
  if (selectMode.value) {
    return selectedCount.value > 0 ? await getActionableSelectedItemsForAction() : [];
  }
  return selectedItemIndex.value >= 0 ? [activeSelectedFile.value] : [];
}

const getTransferDestinationKey = (file: any) =>
  String(file?.name || getFolderName(file?.file_path || '')).normalize('NFC').toLowerCase();

const resolveLibraryDestination = async (destPath: string) => {
  const albums = await getAllAlbums();
  const album = Array.isArray(albums)
    ? albums.find(item => isWithinRootPath(destPath, item.path))
    : null;
  if (!album) return null;

  const folder = await selectFolder(album.id, destPath);
  return folder?.id ? { albumId: Number(album.id), folderId: Number(folder.id) } : null;
}

const onMoveToFolder = () => withFileTransferAction(async () => {
  if (!await requireCurrentOriginals()) return;
  const files = await getFilesForFolderAction();
  if (!files || files.length === 0) return;

  const destPath = await selectSystemDestination(t('msgbox.move_to_folder.title'));
  if (!destPath) return;
  if (!await confirmLargeBatch(files.length)) return;

  const sourceLabel = selectMode.value
    ? t('toolbar.filter.select_count', { count: files.length.toLocaleString() })
    : (files[0]?.name || '');
  const libraryDestination = await resolveLibraryDestination(destPath);
  if (!libraryDestination) {
    const confirmed = await ask(
      t('msgbox.move_to_folder.warning', { source: sourceLabel, dest: destPath }),
      {
        title: t('msgbox.move_to_folder.confirm_title'),
        kind: 'warning',
        okLabel: t('msgbox.move_to_folder.ok'),
        cancelLabel: t('msgbox.cancel'),
      },
    );
    if (!confirmed) return;
  }

  const affectedAlbumIds = new Set<number>();
  let applyAllPolicy: FileConflictPolicy | null = null;
  const claimedKeys = new Set<string>();
  const operations: Array<{ file: any; policy: FileConflictPolicy }> = [];
  for (const file of files) {
    if (!file?.file_path) continue;
    const conflict = await resolveConflictPolicy(
      file.file_path,
      file.name,
      destPath,
      applyAllPolicy,
      files.length > 1,
      true,
      claimedKeys,
    );
    if (conflict.applyAll) applyAllPolicy = conflict.policy;
    if (conflict.policy === 'skip') continue;
    operations.push({ file, policy: conflict.policy });
  }
  const pairWarning = createBatchPairWarningReporter();
  const moveResults = await withFileTransferProgress(false, destPath, operations.length, advance => withFileTransferBatch(async (batchId: number) => runWithKeyedConcurrency(
    operations,
    ({ file }) => getTransferDestinationKey(file),
    async ({ file, policy }) => {
      const movedFile = libraryDestination
        ? await moveFile(file.id, file.file_path, libraryDestination.folderId, destPath, policy, batchId)
        : await moveFileOutsideLibrary(file.id, file.file_path, destPath, policy, batchId);
      if (!movedFile) throw new Error(`Failed to move ${file.file_path}`);
      pairWarning.onResult(movedFile);
      return { file, movedFile };
    },
    FILE_OPERATION_CONCURRENCY, advance,
  ), pairWarning.onError));
  const successfulMoves = moveResults.flatMap(result =>
    result.status === 'fulfilled' ? [result.value] : [],
  );
  const successIds = successfulMoves.map(({ file }) => file.id);
  successfulMoves.forEach(({ file }) => {
    affectedAlbumIds.add(Number(file.album_id || 0));
  });
  if (libraryDestination && successfulMoves.length > 0) {
    affectedAlbumIds.add(libraryDestination.albumId);
  }

  if (successIds.length > 0) {
    const successIdSet = new Set(successIds);
    const remainingSelectedIds = new Set(
      files
        .filter(file => !successIdSet.has(file.id))
        .map(file => Number(file.id)),
    );
    fileList.value = fileList.value.filter(file => !successIdSet.has(Number(file?.id)));
    totalFileCount.value = fileList.value.length;
    totalFileSize.value = fileList.value.reduce((total, file) => total + getMediaItemSize(file), 0);
    selectedItemIndex.value = fileList.value.length > 0
      ? Math.min(selectedItemIndex.value, fileList.value.length - 1)
      : -1;
    rebuildSelectionAfterListMutation(remainingSelectedIds);
    toast.success(t('msgbox.move_to_folder.success', { source: sourceLabel, dest: getFolderName(destPath) || destPath }));
    await refreshFolderSidebarCounts([
      ...successfulMoves.map(({ file }) => getFolderPath(file.file_path)),
      ...(libraryDestination ? [destPath] : []),
    ]);
    await refreshAffectedAlbums(Array.from(affectedAlbumIds));
    await refreshLibraryTotalCount();
    // Moving a file changes its grouping key (for example, folder grouping).
    // The flat list was updated optimistically above, but grouped rows and
    // group counts must be rebuilt from the current query result.
    if (groupedModeActive.value || effectiveGroupBy.value > 0) {
      await updateContent(true);
    }
  }
  if (moveResults.some(result => result.status === 'rejected')) {
    toast.error(t('msgbox.move_to_folder.error', { source: sourceLabel, dest: getFolderName(destPath) || destPath }));
  }
});

const onCopyToFolder = () => withFileTransferAction(async () => {
  if (!await requireCurrentOriginals()) return;
  const destPath = await selectSystemDestination(t('msgbox.copy_to_folder.title'));
  if (!destPath) return;

  const files = await getFilesForFolderAction();
  if (!files || files.length === 0) return;
  if (!await confirmLargeBatch(files.length)) return;

  const libraryDestination = await resolveLibraryDestination(destPath);
  const destLabel = getFolderName(destPath) || destPath;
  const sourceLabel = selectMode.value
    ? t('toolbar.filter.select_count', { count: files.length.toLocaleString() })
    : (files[0]?.name || '');
  let applyAllPolicy: FileConflictPolicy | null = null;
  const claimedKeys = new Set<string>();
  const operations: Array<{ file: any; policy: FileConflictPolicy }> = [];

  for (const file of files) {
    if (!file?.file_path) continue;
    const conflict = await resolveConflictPolicy(
      file.file_path,
      file.name,
      destPath,
      applyAllPolicy,
      files.length > 1,
      false,
      claimedKeys,
    );
    if (conflict.applyAll) applyAllPolicy = conflict.policy;
    if (conflict.policy === 'skip') continue;
    operations.push({ file, policy: conflict.policy });
  }
  let metadataFailed = 0;
  const pairWarning = createBatchPairWarningReporter();
  const copyResults = await withFileTransferProgress(true, destPath, operations.length, advance => withFileTransferBatch(async (batchId: number) => runWithKeyedConcurrency(
    operations,
    ({ file }) => getTransferDestinationKey(file),
    async ({ file, policy }) => {
      const copiedFile = await copyFile(file.file_path, destPath, policy, batchId, libraryDestination?.folderId);
      if (!copiedFile) throw new Error(`Failed to copy ${file.file_path}`);
      pairWarning.onResult(copiedFile);
      metadataFailed += copiedFile.metadataFailed;
      if (copiedFile.indexError) throw new CopyIndexError(copiedFile.indexError);
      return { file, copiedFile };
    },
    FILE_OPERATION_CONCURRENCY, advance,
  ), pairWarning.onError));
  const successCount = copyResults.filter(result => result.status === 'fulfilled').length;
  const indexFailureCount = copyResults.filter(
    result => result.status === 'rejected' && result.reason instanceof CopyIndexError,
  ).length;
  const copyFailureCount = copyResults.filter(
    result => result.status === 'rejected' && !(result.reason instanceof CopyIndexError),
  ).length;

  if (successCount > 0) {
    toast.success(t('msgbox.copy_to_folder.success', { source: sourceLabel, dest: destLabel }));
  }
  if (libraryDestination && (successCount > 0 || indexFailureCount > 0)) {
    await refreshFolderSidebarCounts([destPath]);
    await refreshAffectedAlbums([libraryDestination.albumId]);
    await refreshLibraryTotalCount();
    await tauriEmit('refresh-content');
    await tauriEmit('tags-changed');
  }
  if (copyFailureCount > 0) {
    toast.error(t('msgbox.copy_to_folder.error', { source: sourceLabel, dest: destLabel }));
  }
  if (metadataFailed > 0) {
    toast.warning(t('msgbox.file_refresh.metadata_failed', { count: metadataFailed.toLocaleString() }));
  }
  if (indexFailureCount > 0) {
    toast.error(t('msgbox.copy_to_folder.index_error', {
      count: indexFailureCount.toLocaleString(),
    }));
  }
});

async function handleDropUrls(
  urls: string[],
  resolvedDestination?: { albumId: number; folderId: number; folderPath: string },
) {
  const destination = resolvedDestination || await resolveCurrentAlbumImportDestination();
  if (!destination) return;
  const { albumId, folderId, folderPath } = destination;
  let imported = 0;
  for (const url of urls) {
    try {
      const file = await importUrl(url, folderId, folderPath);
      if (file) imported++;
    } catch (e) {
      console.error('Failed to import URL:', url, e);
    }
  }
  if (imported > 0) {
    await refreshImportedFiles(albumId, folderPath);
    toast.success(t('msgbox.drop_import.success', { count: imported }));
  } else {
    toast.warning(t('msgbox.drop_import.no_files'));
  }
}

const getDeleteFilesSuccessMessage = (count: number, permanently: boolean) =>
  permanently
    ? localeMsg.value.msgbox.permanent_delete.files_success.replace('{count}', count.toLocaleString())
    : localeMsg.value.msgbox.move_to_trash.files_success.replace('{count}', count.toLocaleString());
const getDeleteSuccessMessage = (count: number, permanently: boolean, fileName = '') =>
  count === 1
    ? t(permanently ? 'msgbox.permanent_delete.file_success' : 'msgbox.move_to_trash.file_success', { file: fileName })
    : getDeleteFilesSuccessMessage(count, permanently);

const getDeleteFilesErrorMessage = (permanently: boolean, count = 0) =>
  getDeleteFailureMessage(t, count, permanently, getShortcutLabel('file.deletePermanently', shortcutPlatform));

const onTrashAllDuplicates = async () => {
  const libraryId = libConfig._libraryId;
  try {
    const permanently = deletePermanently.value;
    const result = await dedupDelete({ deleteAll: true, permanently, planToken: dedupDeletePreview.value?.token });
    if (libConfig._libraryId !== libraryId) return;
    const deletedCount = Number(result?.deletedCount || 0);
    const failedCount = Number(result?.failedCount || 0);

    if (deletedCount > 0) {
      const deletedFileIds = (result?.deletedFileIds || []).map(Number).filter((id: number) => id > 0);
      const compareFileCount = removeDeletedFilesFromImageViewerSession(deletedFileIds);
      await refreshFolderSidebarCounts(result?.affectedFolderPaths || []);
      await updateContent(true);
      await refreshLibraryTotalCount();
      await dedupPaneRef.value?.refreshGroups();
      if (libConfig._libraryId !== libraryId) return;
      tauriEmit('files-deleted', {
        source: 'content',
        fileIds: deletedFileIds,
        fileCount: fileList.value.length,
        compareFileCount,
        selectedIndex: selectedItemIndex.value,
        updatedFiles: [],
      });
      toast.success(getDeleteFilesSuccessMessage(deletedCount, permanently));
    }
    if (failedCount > 0) {
      toast.error(getDeleteFilesErrorMessage(permanently, failedCount));
    }
    if (deletedCount === 0 && failedCount === 0) {
      toast.warning(localeMsg.value.info_panel.dedup.no_removable_files);
    }
  } catch (error) {
    console.error('Failed to delete all removable duplicates:', error);
    toast.error(getDeleteFilesErrorMessage(deletePermanently.value));
  } finally {
    closeTrashMsgbox();
  }
};

function removeDeletedRows(deleted: Set<number>) {
  if (groupedModeActive.value || isMapView.value || isLoading.value) return false;
  const oldIndex = selectedItemIndex.value;
  let index = oldIndex;
  let removedSize = 0;
  const remaining = fileList.value.filter((file, position) => {
    if (!deleted.has(file?.id)) return true;
    if (position < oldIndex) index--;
    removedSize += getMediaItemSize(file);
    return false;
  });
  // Unloaded positions have no file IDs and cannot be shifted safely.
  if (fileList.value.length - remaining.length !== deleted.size) return false;
  const selectedIds = new Set([...selectedFileIds].filter(id => !deleted.has(id)));
  if (selectMode.value && remaining.filter(file => selectedIds.has(file?.id)).length !== selectedIds.size) return false;
  invalidateThumbnailRequests();
  const request = ++currentContentRequestId;
  countedFolderRequestId.value = request;
  visibleRangeSeqId++;
  const range = lastVisibleRange;
  lastVisibleRange = { start: -1, end: -1 };
  fileList.value = remaining;
  totalFileCount.value = Math.max(0, totalFileCount.value - deleted.size);
  totalFileSize.value = Math.max(0, totalFileSize.value - removedSize);
  selectedItemIndex.value = Math.min(index, remaining.length - 1);
  if (selectMode.value) {
    rebuildSelectionAfterListMutation(selectedIds);
    lastSelectedIndex.value = -1;
    keyboardSelectionAnchorIndex.value = -1;
  }
  refreshFileGeometryLayout();
  if (selectedItemIndex.value === oldIndex && oldIndex >= 0) {
    void updateSelectedImage(oldIndex);
    if (!suppressImageViewerSync) void syncSelectionToImageViewer(oldIndex);
  }
  if (isPendingFileItem(remaining[selectedItemIndex.value])) {
    void fetchDataRange(selectedItemIndex.value, selectedItemIndex.value + 1);
  }
  if (range.start >= 0 && remaining.length) {
    handleVisibleRangeUpdate({
      startIndex: Math.min(range.start, remaining.length - 1),
      endIndex: Math.min(range.end, remaining.length - 1),
    });
  }
  markDedupSourceUpdated(request);
  if (!isSearchLikeView.value && tempViewMode.value === 'none') {
    void getCurrentQueryTimeLine().then(data => {
      if (request === currentContentRequestId) timelineData.value = data;
    }).catch(error => console.error('Failed to refresh timeline after deletion:', error));
  }
  return true;
}

async function executeFileDeletion(plan: NonNullable<typeof fileDeletePlan.value>) {
  const { files, libraryId, requestId } = plan;
  const permanently = deletePermanently.value;
  const isCurrent = () => libraryId === libConfig._libraryId && requestId === currentContentRequestId
    && !pendingScopeSelectionChange && !contentQueryRefreshPending;
  try {
    if (!isCurrent()) {
      toast.warning(t('info_panel.selection_load_failed'));
      return;
    }
    const index = selectedItemIndex.value;
    const focused = fileList.value[index];
    const nearby = [fileList.value[index + 1], fileList.value[index - 1]].filter(isRealFileItem);
    const result = await batchDeleteFiles(
      files.map(file => ({ fileId: file.id, filePath: file.file_path })),
      permanently,
      {
        libraryId,
        scope: rawPairDeleteScope.value,
        companions: files.map(file => file.companion
          ? { fileId: file.companion.id, filePath: file.companion.file_path } : null),
      },
    );
    if (libraryId !== libConfig._libraryId) return;
    const deleted = new Set<number>(result.deletedFileIds);
    const applyToCurrentView = isCurrent();
    if (deleted.size) {
      const survivorIds = new Set<number>();
      const promotedByDeletedId = new Map<number, any>();
      const compareSession = imageViewerSession.value.mode === 'compare' ? imageViewerSession.value : null;
      const compareFileIds = compareSession
        ? new Set(compareSession.files.map(file => Number(file.id)))
        : null;
      const promotedCompanionPairs: Array<{ deletedId: number; companionId: number }> = [];
      for (const file of files) {
        if (file.companion) {
          if (!deleted.has(file.id) && deleted.has(file.companion.id)) {
            survivorIds.add(file.id);
          } else if (compareFileIds?.has(file.id) && deleted.has(file.id) && !deleted.has(file.companion.id)) {
            promotedCompanionPairs.push({ deletedId: file.id, companionId: file.companion.id });
          }
        }
      }
      if (promotedCompanionPairs.length > 0) {
        const promotedList = await getFilesByIds(promotedCompanionPairs.map(pair => pair.companionId)).catch(() => null);
        if (Array.isArray(promotedList)) {
          const promotedById = new Map(promotedList.map(info => [Number(info?.id), info]));
          for (const pair of promotedCompanionPairs) {
            const info = promotedById.get(pair.companionId);
            if (info) promotedByDeletedId.set(pair.deletedId, info);
          }
        }
      }
      const compareFileCount = removeDeletedFilesFromImageViewerSession([...deleted], promotedByDeletedId);
      try {
        const updatedFiles = files.filter(file => deleted.has(file.id) || (file.companion && deleted.has(file.companion.id)));
        if (applyToCurrentView && !(updatedFiles.every(file => !file.companion) && removeDeletedRows(deleted))) {
          const focusedPair = updatedFiles.find(file => file.id === focused?.id);
          const survivor = focusedPair && (deleted.has(focusedPair.id) ? focusedPair.companion?.id : focusedPair.id);
          if (!selectMode.value) {
            pendingFocusedFileId = [survivor, focused?.id, ...nearby.map(file => file.id)]
              .find(id => id && !deleted.has(id)) ?? null;
          } else {
            for (const file of updatedFiles) {
              if (deleted.has(file.id) && selectedFileIds.delete(file.id)
                && file.companion && !deleted.has(file.companion.id)) {
                selectedFileIds.add(file.companion.id);
              }
            }
          }
          for (const file of updatedFiles) clearCachedThumbnailDataUrl(file.id, config.settings.thumbnailSize);
          fileInfoRevision.value++;
          const refresh = updateContent(true, selectMode.value, showQuickView.value);
          await refresh;
        }
        await refreshFolderSidebarCounts(updatedFiles.map(file => getFolderPath(file.file_path)));
        await refreshAffectedAlbums([...new Set(updatedFiles.map(file => Number(file.album_id || 0)))]);
        await refreshLibraryTotalCount();
        if (isDedupPanelOpen.value) await dedupPaneRef.value?.refreshGroups();
      } catch (error) {
        // The files are already deleted; a refresh failure must not turn the
        // operation into a misleading delete failure.
        console.error('Failed to refresh after file deletion:', error);
      }
      const viewerUpdatedFiles: any[] = [];
      if (isImageViewerWindowOpen.value && survivorIds.size > 0) {
        const ids = [...survivorIds];
        for (let i = 0; i < ids.length; i += 500) {
          const batch = await getFilesByIds(ids.slice(i, i + 500)).catch(() => null);
          if (!Array.isArray(batch)) continue;
          const session = imageViewerSession.value;
          for (const updated of batch) {
            const survivorId = Number(updated?.id);
            if (session.mode === 'compare') {
              for (const sessionFile of session.files) {
                if (Number(sessionFile?.id) === survivorId) Object.assign(sessionFile, updated);
              }
            }
            viewerUpdatedFiles.push(updated);
          }
        }
      }
      const deletedItem = files.find(file => deleted.has(file.id) || (file.companion && deleted.has(file.companion.id)));
      const deletedName = deletedItem && deleted.has(deletedItem.id)
        ? deletedItem.name
        : deletedItem?.companion?.file_path.split(/[/\\]/).pop() || '';
      toast.success(getDeleteSuccessMessage(deleted.size, permanently, deletedName));
      void tauriEmit('files-deleted', {
        source: 'content', fileIds: [...deleted], compareFileCount,
        fileCount: fileList.value.length, selectedIndex: selectedItemIndex.value,
        updatedFiles: viewerUpdatedFiles,
      });
    }
    const failedCount = Math.max(Number(result.failedCount || 0), result.trashFailedFileIds?.length || 0);
    if (failedCount > 0) toast.error(getDeleteFilesErrorMessage(permanently, failedCount));
  } catch (error) {
    console.error('Failed to delete files:', error);
    if (String(error).startsWith('original_unavailable:')) toast.warning(t('offline.requires_original'));
    else toast.error(getDeleteFilesErrorMessage(permanently));
  } finally {
    closeTrashMsgbox();
  }
}

const handleTrashMsgboxOk = async () => {
  if (isTrashDeleting.value) return;
  if (dedupDeletePreviewContext && (
    dedupDeletePreviewContext.libraryId !== libConfig._libraryId ||
    dedupDeletePreviewContext.scanKey !== similarScanKey.value
  )) {
    closeTrashMsgbox();
    return;
  }
  isTrashDeleting.value = true;
  try {
    if (fileDeletePlan.value) {
      await executeFileDeletion(fileDeletePlan.value);
    } else if (isDedupBulkTrash.value) {
      await onTrashAllDuplicates();
    } else {
      await onTrashDedupFiles();
    }
  } finally {
    isTrashDeleting.value = false;
  }
};

const onTrashDedupFiles = async () => {
  if (!dedupDeleteFileIds.value.length) return;
  const libraryId = libConfig._libraryId;
  const permanently = deletePermanently.value;
  const deletedFileIds: number[] = [];
  const affectedAlbumIds = new Set<number>();
  const affectedFolderPaths = new Set<string>();
  const recordDeletedFile = (file: any) => {
    affectedAlbumIds.add(Number(file.album_id || 0));
    affectedFolderPaths.add(getFolderPath(file.file_path));
    if (selectedFileIds.delete(Number(file.id))) {
      file.isSelected = false;
      applySelectionDelta(file, -1);
    }
  };
  let failedDeleteCount = 0;
  const shouldUpdateDedup =
    isDedupPanelOpen.value &&
    !!dedupTrashGroupKey.value;
  const isSimilarDedupTrash = dedupTrashGroupKey.value.startsWith('similar:');
  const currentDedupGroupId = Number(
    isSimilarDedupTrash
      ? dedupTrashGroupKey.value.slice('similar:'.length)
      : dedupTrashGroupKey.value,
  );
  try {
    if (dedupDeleteFileIds.value.length > 0) {
      const ids = [...dedupDeleteFileIds.value];
      // Selected IDs can include virtual rows whose file metadata is not
      // loaded. Capture only those missing records before deleting them.
      const deleteRequestId = currentContentRequestId;
      const candidateIds = new Set(ids.map(Number));
      const filesToRecord = new Map(fileList.value
        .filter(file => candidateIds.has(Number(file?.id)))
        .map(file => [Number(file.id), file]));
      const missingIds = ids.filter(id => !filesToRecord.has(Number(id)));
      for (let i = 0; i < missingIds.length; i += 500) {
        const files = await getFilesByIds(missingIds.slice(i, i + 500));
        if (libConfig._libraryId !== libraryId || deleteRequestId !== currentContentRequestId) return;
        if (!Array.isArray(files)) throw new Error('Failed to load selected files before deletion');
        for (const file of files) filesToRecord.set(Number(file.id), file);
      }
      const result = await dedupDelete({
        fileIds: ids,
        similarGroupId: isSimilarDedupTrash ? currentDedupGroupId : null,
        permanently,
        planToken: dedupDeletePreview.value?.token,
        libraryId,
      });
      if (libConfig._libraryId !== libraryId) return;
      if (result !== undefined) {
        for (const path of result?.affectedFolderPaths || []) affectedFolderPaths.add(path);
        const resultDeletedIds = Array.isArray(result?.deletedFileIds)
          ? result.deletedFileIds.map((id: any) => Number(id)).filter((id: number) => id > 0)
          : [];
        deletedFileIds.push(...resultDeletedIds);
        const deletedIdSet = new Set(deletedFileIds);
        for (const id of deletedIdSet) {
          const file = filesToRecord.get(id);
          if (file) recordDeletedFile(file);
        }
        failedDeleteCount = Math.max(Number(result?.failedCount || 0), result?.trashFailedFileIds?.length || 0);
      } else {
        throw new Error(`Failed to ${permanently ? 'permanently delete' : 'trash'} dedup files`);
      }

      if (deletedFileIds.length === 0) {
        toast.error(getDeleteFilesErrorMessage(permanently, failedDeleteCount));
        closeTrashMsgbox();
        return;
      }

      const deletedIdSet = new Set(deletedFileIds);
      const dedupSurvivorIds = new Set<number>();
      let needsCompanionPromotionReload = false;
      for (const f of fileList.value) {
        if (!isRealFileItem(f) || !f.live_photo_video_id) continue;
        const primaryDeleted = deletedIdSet.has(Number(f.id));
        const companionDeleted = deletedIdSet.has(Number(f.live_photo_video_id));
        if (!primaryDeleted && companionDeleted) dedupSurvivorIds.add(Number(f.id));
        else if (primaryDeleted && !companionDeleted) needsCompanionPromotionReload = true;
      }
      const dedupUpdatedFiles: any[] = [];
      if (needsCompanionPromotionReload || !removeDeletedRows(deletedIdSet)) {
        await updateContent(true);
      } else {
        if (dedupSurvivorIds.size > 0) {
          const survivorById = new Map<number, any>();
          for (const f of fileList.value) {
            if (isRealFileItem(f) && dedupSurvivorIds.has(Number(f.id))) {
              survivorById.set(Number(f.id), f);
            }
          }
          const ids = [...dedupSurvivorIds];
          for (let i = 0; i < ids.length; i += 500) {
            const batch = await getFilesByIds(ids.slice(i, i + 500)).catch(() => null);
            if (!Array.isArray(batch)) continue;
            for (const updated of batch) {
              const survivorId = Number(updated?.id);
              clearCachedThumbnailDataUrl(survivorId, config.settings.thumbnailSize);
              const survivor = survivorById.get(survivorId);
              if (survivor) Object.assign(survivor, updated);
              dedupUpdatedFiles.push(updated);
            }
          }
        }
        if (dedupUpdatedFiles.length > 0) fileInfoRevision.value++;
      }
      await refreshGroupedRowsAfterDelete(deletedFileIds);
      await refreshFolderSidebarCounts([...affectedFolderPaths]);
      await refreshAffectedAlbums(Array.from(affectedAlbumIds));
      await refreshLibraryTotalCount();

      // Search results keep their relevance order and never use date groups.
      if (isSearchLikeView.value || tempViewMode.value === 'similar') {
        timelineData.value = [];
      } else {
        getCurrentQueryTimeLine().then(data => {
          timelineData.value = data;
        });
      }

      if (deletedFileIds.length > 0) {
        const compareFileCount = removeDeletedFilesFromImageViewerSession(deletedFileIds);
        tauriEmit('files-deleted', {
          source: 'content',
          fileIds: deletedFileIds,
          fileCount: fileList.value.length,
          compareFileCount,
          selectedIndex: selectedItemIndex.value,
          updatedFiles: dedupUpdatedFiles,
        });
      }
    }

    if ((selectMode.value || isDedupTrash.value) && deletedFileIds.length > 0) {
      toast.success(
        getDeleteFilesSuccessMessage(deletedFileIds.length, permanently)
      );
    }

    if (failedDeleteCount > 0) {
      toast.error(getDeleteFilesErrorMessage(permanently, failedDeleteCount));
    }

    closeTrashMsgbox();
    updateSelectedImage(selectedItemIndex.value);

    if (shouldUpdateDedup && deletedFileIds.length > 0) {
      if (isSimilarDedupTrash) {
        dedupPaneRef.value?.applyDeletedSimilarFiles(currentDedupGroupId, deletedFileIds);
      } else {
        dedupPaneRef.value?.applyDeletedFiles(currentDedupGroupId, deletedFileIds);
      }
    }
  } catch (error) {
    console.error(`Failed to ${permanently ? 'permanently delete' : 'trash'} file(s):`, error);
    if (String(error).startsWith('dedup_plan_changed:')) {
      closeTrashMsgbox();
      toast.error(getDeleteFilesErrorMessage(permanently));
      return;
    }
    if (String(error).startsWith('original_unavailable:')) {
      closeTrashMsgbox();
      toast.warning(t('offline.requires_original'));
      return;
    }
    toast.error(getDeleteFilesErrorMessage(permanently));
    closeTrashMsgbox();
  }
};

// remove an file item from the list and update the selected item index
function removeFromFileList(index: number = 0) {
  // remove file from list
  fileList.value.splice(index, 1);
  
  // update total file count and size
  totalFileCount.value = fileList.value.length;
  totalFileSize.value = fileList.value.reduce((total, file) => total + getMediaItemSize(file), 0);
  
  // update selected item index (ensure it's always a valid number)
  if (fileList.value.length > 0) {
    selectedItemIndex.value = Math.min(index, fileList.value.length - 1);
  } else {
    selectedItemIndex.value = -1;
  }
}

async function refreshGroupedRowsAfterDelete(fileIds: number[]) {
  if (!groupedModeActive.value || fileIds.length === 0) return;

  // Search builds its filename and visual-match groups client-side. The generic
  // grouping query deliberately excludes Search, so rebuild the unified result
  // after a deletion instead of resetting those groups.
  if (currentQuerySource.value === 'search' && libConfig.search.searchText) {
    await updateContent(true);
    return;
  }

  pendingRestoreScrollTop.value = gridViewRef.value?.getScrollTop() ?? null;
  await initializeGroupedFileList(currentContentRequestId);
}

const changeVideoThumbnailFromPanel = async (file: any) => {
  if (!await requireOriginalFiles([file])) return;
  const libraryId = libConfig._libraryId;
  const thumb = await changeVideoThumbnail(libraryId, file.id, getNextVideoThumbnailRefreshPercent(file));
  if (libraryId !== libConfig._libraryId) return;
  if (!thumb || thumb.error_code !== 0) throw new Error('Thumbnail generation failed');
  clearCachedThumbnailDataUrl(file.id, config.settings.thumbnailSize);
  const target = fileList.value.find(item => item.id === file.id) || file;
  target.thumbnail = getThumbnailDataUrl(thumb, thumbnailPlaceholder, true, config.settings.thumbnailSize, Number(file.modified_at || 0));
};

// Refresh panel data without reloading whichever image is selected after the await.
const refreshFileInfoFromPanel = async (file: any) => {
  const libraryId = libConfig._libraryId;
  const fileId = Number(file.id);
  const result = await refreshFileInfo(libraryId, fileId);
  if (libraryId !== libConfig._libraryId || Number(file.id) !== fileId) return;
  if (!result?.file) throw new Error('File info refresh failed');
  Object.assign(file, result.file);
  refreshFileGeometryLayout();
  const message = [result.warning, result.error].filter(Boolean).join('; ');
  if (result.error) toast.error(message);
  else if (result.warning) toast.warning(message);
  fileInfoRevision.value++;
  void tauriEmit('tags-changed');
  if (!result.skipped) await getFileListThumb([file], { bustCache: true, viewportBound: false });
};

// update the file info from the file; isRefresh = "Refresh file info" menu action
const updateFile = async (file: any, isRefresh = false) => {
  if (!file || (!isRefresh && !await requireOriginalFiles([file]))) return;
  try {
    // The refresh command leaves an unchanged cloud-only file unread, so skip
    // the forced thumbnail and image reload that would download it.
    const refreshed = isRefresh ? await refreshFileInfo(libConfig._libraryId, file.id) : null;
    const refreshMessage = [refreshed?.warning, refreshed?.error].filter(Boolean).join('; ');
    if (refreshed?.skipped) {
      if (refreshed.file) Object.assign(file, refreshed.file);
      refreshFileGeometryLayout();
      fileInfoRevision.value++;
      void tauriEmit('tags-changed');
      if (refreshed?.error) toast.error(refreshMessage);
      else if (refreshed?.warning) toast.warning(refreshMessage);
      else toast.success(localeMsg.value.tooltip.update_image.success);
      return;
    }
    const updatedFile = isRefresh ? refreshed?.file : await updateFileInfo(file.id, file.file_path);
    if (updatedFile) {
      Object.assign(file, updatedFile);
      refreshFileGeometryLayout();
      if (isRefresh) { fileInfoRevision.value++; void tauriEmit('tags-changed'); }
      if (isRefresh) await getFileListThumb([file], { bustCache: true, viewportBound: false });
      else await updateThumbForFile(file);
      await updateSelectedImage(selectedItemIndex.value);

      // Force Image.vue to reload the saved image by briefly nullifying file_path
      // to trigger its filePath watcher (since the path itself hasn't changed, only the version)
      const savedPath = file.file_path;
      file.file_path = '';
      await nextTick();
      file.file_path = savedPath;

      // Clear CSS filter adjustments after image reload is triggered
      uiStore.clearActiveAdjustments();

      if (isRefresh) {
        if (refreshed?.error) toast.error(refreshMessage);
        else if (refreshed?.warning) toast.warning(refreshMessage);
        else toast.success(localeMsg.value.tooltip.update_image.success);
      }
    } else if (isRefresh) {
      toast.error(localeMsg.value.tooltip.update_image.failed);
    }
  } catch (err) {
    console.error('Failed to update file info:', err);
    if (isRefresh) {
      toast.error(localeMsg.value.tooltip.update_image.failed);
    }
  }
}

// force-update the thumbnail for the file
const VIDEO_THUMB_REFRESH_PERCENTS = [50, 90, 10];
const videoThumbRefreshIndex = new Map<number, number>();
const VIDEO_THUMB_REFRESH_MAP_MAX = 1000;

function getNextVideoThumbnailRefreshPercent(file: any) {
  if (file?.file_type !== 2 || !file?.id) return null;
  const fileId = Number(file.id);
  const currentIndex = videoThumbRefreshIndex.get(fileId) ?? 0;
  const percent = VIDEO_THUMB_REFRESH_PERCENTS[currentIndex % VIDEO_THUMB_REFRESH_PERCENTS.length];
  videoThumbRefreshIndex.set(fileId, (currentIndex + 1) % VIDEO_THUMB_REFRESH_PERCENTS.length);
  // Evict oldest entries when the map grows too large
  if (videoThumbRefreshIndex.size > VIDEO_THUMB_REFRESH_MAP_MAX) {
    const first = videoThumbRefreshIndex.keys().next().value;
    if (first !== undefined) videoThumbRefreshIndex.delete(first);
  }
  return percent;
}

const updateThumbForFile = async (file: any) => {
  file.rawThumbnailStale = true;
  clearCachedThumbnailDataUrl(file.id, config.settings.thumbnailSize);
  const editVersion = getActiveEditVersion(file);
  if (editVersion) {
    file.thumbnail = getThumbUrl(file.id, true, config.settings.thumbnailSize, Number(file.modified_at || 0), editVersion);
    file.rawThumbnailStale = false;
    return;
  }
  const thumb = await getFileThumb(
    file.id,
    file.file_path,
    file.file_type,
    file.e_orientation || 0,
    config.settings.thumbnailSize,
    true,
    getNextVideoThumbnailRefreshPercent(file),
    file.album_id || 0,
  );
  if (thumb) {
    if (thumb.error_code === 0) {
      file.thumbnail = getThumbnailDataUrl(thumb, thumbnailPlaceholder, true, config.settings.thumbnailSize, Number(file.modified_at || 0));
      file.rawThumbnailStale = false;
    } else if (thumb.error_code === 1) {
      file.rawThumbnailStale = false;
      file.thumbnail = thumbnailPlaceholder;
    }
  }
}

const syncFileMetaToImageViewer = async (fileId: number, changes: Record<string, any>) => {
  if (!fileId || !changes || Object.keys(changes).length === 0) return;
  tauriEmit('message-from-content', {
    message: 'update-file-meta',
    fileId,
    changes,
  });
};

function handleDedupCullingStatusUpdated(fileId: number, cullingFlag: number) {
  const file = fileList.value.find(item => Number(item.id) === Number(fileId));
  if (file) file.culling_flag = cullingFlag;
  void syncFileMetaToImageViewer(fileId, { culling_flag: cullingFlag });
  void tauriEmit('culling-status-updated', { fileIds: [fileId], cullingFlag });
}

type SavedFilePayload = {
  saveAsNew?: boolean;
  filePath?: string;
  saveAsContext?: SaveAsContext | null;
  sourceFileId?: number;
  nonDestructive?: boolean;
};

const insertIndexedFileIntoList = async (indexedFile: any) => {
  if (groupedModeActive.value) return false;
  const position = await getCurrentQueryFilePosition(indexedFile.id);
  if (position === null || position < 0) {
    return false;
  }

  const nextFile = {
    ...indexedFile,
    isSelected: false,
    rotate: indexedFile.rotate || 0,
  };

  const existingIndex = fileList.value.findIndex((file: any) => {
    const sameId = Number(file?.id || 0) === Number(indexedFile.id || 0);
    const samePath = file?.file_path && indexedFile.file_path && file.file_path === indexedFile.file_path;
    return sameId || samePath;
  });

  if (existingIndex >= 0) {
    const previousSize = getMediaItemSize(fileList.value[existingIndex]);
    fileList.value.splice(existingIndex, 1, nextFile);
    totalFileSize.value += getMediaItemSize(nextFile) - previousSize;
    selectedItemIndex.value = existingIndex;
    markDedupSourceUpdated(currentContentRequestId);

    await nextTick();
    const updatedFile = fileList.value[existingIndex];
    if (!updatedFile) {
      return false;
    }
    await updateThumbForFile(updatedFile);
    updateSelectedImage(existingIndex);
    openImageViewer(existingIndex, false, false);
    return true;
  }

  totalFileCount.value += 1;
  totalFileSize.value += getMediaItemSize(nextFile);
  fileList.value.splice(position, 0, nextFile);
  selectedItemIndex.value = position;
  markDedupSourceUpdated(currentContentRequestId);

  await nextTick();
  const insertedFile = fileList.value[position];
  if (!insertedFile) {
    return false;
  }
  await updateThumbForFile(insertedFile);
  updateSelectedImage(position);
  openImageViewer(position, false, false);
  return true;
};

const indexAndInsertSavedFile = async (filePath: string, saveAsContext: SaveAsContext | null = null) => {
  const currentFile = activeSelectedFile.value;
  const folderId = Number(saveAsContext?.folderId || currentFile?.folder_id || 0);
  if (folderId <= 0) return false;

  const indexedFile = await addFileToDb(folderId, filePath);
  if (!indexedFile) return false;

  const fileId = Number(indexedFile.id || 0);
  if (fileId > 0 && saveAsContext?.collectionId) {
    try {
      await addFilesToCollection(saveAsContext.collectionId, [fileId]);
    } catch (error) {
      console.error('Failed to add saved file to collection:', error);
    }
  } else if (fileId > 0 && saveAsContext?.tagId) {
    const result = await addTagToFile(fileId, saveAsContext.tagId);
    if (result === null) {
      console.error('Failed to add saved file tag:', saveAsContext.tagId);
    }
  }

  return insertIndexedFileIntoList(indexedFile);
};

function advanceAfterMetadataShortcut(fileId: number, requestId: number) {
  if (!selectMode.value && requestId === currentContentRequestId
      && activeSelectedFile.value?.id === fileId) {
    performNavigate('next');
  }
}

// toggle the selected file's favorite status (selectMode = false)
const metadataWriters = {
  culling_flag: { tracker: createMetadataSyncTracker(), persist: setFileCullingFlag },
  rating: { tracker: createMetadataSyncTracker('rating'), persist: setFileRating },
  is_favorite: { tracker: createMetadataSyncTracker('is_favorite'), persist: (id: number, value: number) => setFileFavorite(id, Boolean(value)) },
};
watch(() => libConfig._libraryId, () => {
  for (const field of Object.keys(metadataWriters) as (keyof typeof metadataWriters)[]) {
    metadataWriters[field].tracker = createMetadataSyncTracker(field);
  }
});
async function setSelectedMetadata(field: keyof typeof metadataWriters, value: number, advance: boolean) {
  const requestId = currentContentRequestId;
  const libraryId = libConfig._libraryId;
  const item = activeSelectedFile.value;
  if (!isRealFileItem(item)) return;
  const patch = (flag: number) => ({ [field]: field === 'is_favorite' ? Boolean(flag) : flag });
  const applyCurrent = (id: number, flag: number) => {
    if (libraryId !== libConfig._libraryId) return;
    const current = fileList.value.find(file => isRealFileItem(file) && Number(file.id) === Number(id));
    if (current) Object.assign(current, patch(flag));
  };
  await metadataWriters[field].tracker.enqueueMetadataUpdate({
    fileId: item.id, value, knownConfirmed: Number(item[field] ?? 0), pane: 'left', advance, requestId,
    applyOptimistic: applyCurrent,
    persist: (id, flag) => libraryId === libConfig._libraryId
      ? metadataWriters[field].persist(id, flag) : Promise.resolve(null),
    onCommit: (id, flag, settled, intent) => {
      if (libraryId !== libConfig._libraryId) return;
      if (settled) applyCurrent(id, flag);
      syncFileMetaToImageViewer(id, patch(flag));
      if (field === 'culling_flag') void tauriEmit('culling-status-updated', { fileIds: [id], cullingFlag: flag });
      if (intent?.advance && intent.requestId !== undefined) advanceAfterMetadataShortcut(id, intent.requestId);
    },
    onError: (id, confirmed) => {
      if (libraryId !== libConfig._libraryId) return;
      if (confirmed !== null) applyCurrent(id, confirmed);
      toast.error(t('file_info.metadata_save_failed'));
    },
  });
}
const toggleFavorite = (advance = false) => {
  const item = activeSelectedFile.value;
  if (isRealFileItem(item)) return setSelectedMetadata('is_favorite', Number(!item.is_favorite), advance);
};

// set selected files' favorite status (selectMode = true)
const selectModeSetFavorites = async (isFavorite: boolean) => {
  if (selectMode.value && selectedCount.value > 0) {
    const libraryId = libConfig._libraryId;
    const items = await getActionableSelectedItemsForAction();
    if (!items || libConfig._libraryId !== libraryId) return;
    if (!await confirmLargeBatch(items.length) || libConfig._libraryId !== libraryId) return;
    const result = await batchUpdateFileMetadata({
      fileIds: items.map(item => item.id),
      isFavorite,
    });
    if (result === null || libConfig._libraryId !== libraryId) return;
    items.forEach(item => {
      item.is_favorite = isFavorite;
    });
    const activeItem = activeSelectedFile.value;
    if (activeItem?.isSelected) {
      syncFileMetaToImageViewer(activeItem.id, { is_favorite: isFavorite });
    }
  }
}

const toggleSelectModeFavorite = async () => {
  if (!selectMode.value || selectedCount.value === 0) return;
  const libraryId = libConfig._libraryId;
  const selectedItems = await getActionableSelectedItemsForAction();
  if (!selectedItems || selectedItems.length === 0 || libConfig._libraryId !== libraryId) return;
  const shouldFavorite = !Boolean(selectedItems[0].is_favorite);
  await selectModeSetFavorites(shouldFavorite);
};

const setSelectedFileRating = (rating: number, advance = false) => setSelectedMetadata('rating', rating, advance);

const selectModeSetRatings = async (rating: number) => {
  if (selectMode.value && selectedCount.value > 0) {
    const libraryId = libConfig._libraryId;
    const normalized = Math.max(0, Math.min(5, rating));
    const items = await getActionableSelectedItemsForAction();
    if (!items || libConfig._libraryId !== libraryId) return;
    if (!await confirmLargeBatch(items.length) || libConfig._libraryId !== libraryId) return;
    const result = await batchUpdateFileMetadata({
      fileIds: items.map(item => item.id),
      rating: normalized,
    });
    if (result === null || libConfig._libraryId !== libraryId) return;
    items.forEach(item => {
      item.rating = normalized;
    });
    const activeItem = activeSelectedFile.value;
    if (activeItem?.isSelected) {
      syncFileMetaToImageViewer(activeItem.id, { rating: normalized });
    }
  }
}

const setSelectedFileCullingFlag = (flag: number, advance = false) => setSelectedMetadata('culling_flag', flag, advance);

const selectModeSetCullingFlags = async (cullingFlag: number) => {
  if (!selectMode.value || selectedCount.value === 0) return;
  const libraryId = libConfig._libraryId;
  const items = await getActionableSelectedItemsForAction();
  if (!items || libConfig._libraryId !== libraryId) return;
  if (!await confirmLargeBatch(items.length) || libConfig._libraryId !== libraryId) return;
  const normalized = Math.max(0, Math.min(2, cullingFlag));
  const result = await batchUpdateFileMetadata({
    fileIds: items.map(item => item.id),
    cullingFlag: normalized,
  });
  if (result === null || libConfig._libraryId !== libraryId) return;
  items.forEach(item => {
    item.culling_flag = normalized;
  });
  const activeItem = activeSelectedFile.value;
  if (activeItem?.isSelected) {
    syncFileMetaToImageViewer(activeItem.id, { culling_flag: normalized });
  }
  void tauriEmit('culling-status-updated', { fileIds: items.map(item => item.id), cullingFlag: normalized });
};

// slide show
let slideShowIntervalId: NodeJS.Timeout | null = null;

function toggleSlideShow() {
  isSlideShow.value = !isSlideShow.value;
  if (isSlideShow.value) {
    startSlideShow();
  } else {
    stopSlideShow();
  }
}

function clearSlideShowTimer() {
  if (slideShowIntervalId) {
    clearInterval(slideShowIntervalId);
    slideShowIntervalId = null;
  }
}

// Check if current file is a video
function isCurrentFileVideo() {
  const currentFile = activeSelectedFile.value;
  return currentFile?.file_type === 2;
}

// Advance to next slide (handles looping)
function advanceSlideShow() {
  if (fileList.value.length === 0) return;
  
  if (selectedItemIndex.value >= fileList.value.length - 1) {
    selectedItemIndex.value = 0; // Loop
  } else {
    selectedItemIndex.value++;
  }
  
  // Schedule next advance based on file type
  scheduleNextSlide();
}

// Schedule the next slide transition
function scheduleNextSlide() {
  clearSlideShowTimer();
  
  if (!isSlideShow.value) return;
  
  // If current file is video, don't set timer - video's ended event will trigger next
  if (isCurrentFileVideo() && !isOriginalUnavailable(activeSelectedFile.value)) {
    return;
  }
  
  // For images, use the configured interval
  const interval = getSlideShowInterval(config.settings.slideShowInterval) * 1000;
  slideShowIntervalId = setTimeout(() => {
    advanceSlideShow();
  }, interval);
}

watch(() => isOriginalUnavailable(activeSelectedFile.value), () => {
  if (isSlideShow.value) scheduleNextSlide();
});

function startSlideShow() {
  scheduleNextSlide();
}

function stopSlideShow() {
  isSlideShow.value = false;
  clearSlideShowTimer();
}

// Called when video ends in slideshow mode
function handleSlideshowNext() {
  if (isSlideShow.value) {
    advanceSlideShow();
  }
}

watch(() => config.settings.slideShowInterval, () => {
  if (isSlideShow.value && !isCurrentFileVideo()) {
    scheduleNextSlide();
  }
});

// set file rotate
const clickRotate = () => rotateSelected(90);

const rotateSelected = async (rotateDelta: number, singleFile = false) => {
  if (singleFile !== true && selectMode.value && selectedCount.value === 0) return;
  if (singleFile !== true && selectMode.value && selectedCount.value > 0) {
    const libraryId = libConfig._libraryId;
    const items = await getActionableSelectedItemsForAction();
    if (!items || libConfig._libraryId !== libraryId) return;
    if (!await confirmLargeBatch(items.length) || libConfig._libraryId !== libraryId) return;
    const result = await batchUpdateFileMetadata({
      fileIds: items.map(item => item.id),
      rotateDelta,
    });
    if (result === null || libConfig._libraryId !== libraryId) return;
    items.forEach(item => {
      item.rotate = (Number(item.rotate) || 0) + rotateDelta;
    });
    refreshFileGeometryLayout();
    const activeItem = activeSelectedFile.value;
    if (activeItem?.isSelected) {
      tauriEmit('message-from-content', { message: 'rotate', fileId: activeItem.id, rotateDelta });
      syncFileMetaToImageViewer(activeItem.id, { rotate: activeItem.rotate });
    }
    return;
  }

  if (selectedItemIndex.value >= 0) {
    activeSelectedFile.value.rotate = (Number(activeSelectedFile.value.rotate) || 0) + rotateDelta;
    refreshFileGeometryLayout();

    // notify the image viewer
    tauriEmit('message-from-content', { message: 'rotate', fileId: activeSelectedFile.value.id, rotateDelta });

    // update the rotate status in the database
    setFileRotate(activeSelectedFile.value.id, activeSelectedFile.value.rotate);
    syncFileMetaToImageViewer(activeSelectedFile.value.id, {
      rotate: activeSelectedFile.value.rotate,
    });
  }
};

// set file tag
const clickTag = async (singleFile = false) => {
  if (singleFile !== true && selectMode.value && selectedCount.value === 0) return;
  if (singleFile !== true && selectMode.value) {
    const items = await getActionableSelectedItemsForAction();
    if (!items) return;
    const fileIds = items.map(file => file.id);
    if (!await confirmLargeBatch(fileIds.length)) return;
    fileIdsToTag.value = fileIds;
  } else if (selectedItemIndex.value >= 0) {
    fileIdsToTag.value = [activeSelectedFile.value.id];
  } else {
    fileIdsToTag.value = [];
  }
  showTaggingDialog.value = fileIdsToTag.value.length > 0;
}

const clickToggleQuickCollection = async () => {
  if (selectMode.value && selectedCount.value === 0) return;
  let fileIds: number[] = [];
  if (selectMode.value) {
    const items = await getActionableSelectedItemsForAction();
    if (!items) return;
    if (!await confirmLargeBatch(items.length)) return;
    fileIds = items.map(file => Number(file.id)).filter(id => id > 0);
  } else if (selectedItemIndex.value >= 0) {
    fileIds = [Number(activeSelectedFile.value?.id || 0)].filter(id => id > 0);
  }
  if (!fileIds.length) return;
  const result = await toggleFilesInQuickCollection(fileIds, t, toast);
  if (result.action === 'unset') return;
  if (result.hasCollectionsById) {
    for (const item of fileList.value) {
      const id = Number(item?.id || 0);
      if (item && id in result.hasCollectionsById) {
        item.has_collections = result.hasCollectionsById[id];
      }
    }
  } else if (result.action === 'removed') {
    await emit('refresh-content');
  }
  if (currentCollectionId.value && result.collectionId === currentCollectionId.value) {
    await emit('refresh-content');
  }
};

const clickAddToCollection = async (singleFile = false) => {
  if (singleFile !== true && selectMode.value && selectedCount.value === 0) return;
  if (singleFile !== true && selectMode.value) {
    const items = await getActionableSelectedItemsForAction();
    if (!items) return;
    if (!await confirmLargeBatch(items.length)) return;
    fileIdsToAddToCollection.value = items.map(file => Number(file.id)).filter(id => id > 0);
  } else if (selectedItemIndex.value >= 0) {
    fileIdsToAddToCollection.value = [Number(activeSelectedFile.value?.id || 0)].filter(id => id > 0);
  } else {
    fileIdsToAddToCollection.value = [];
  }
  showAddToCollectionDialog.value = fileIdsToAddToCollection.value.length > 0;
};

function smartQueryHasRuleField(smartParams: any, fields: string[]) {
  const rules = Array.isArray(smartParams?.rules) ? smartParams.rules : [];
  return rules.some((rule: any) => fields.includes(String(rule?.field || '')));
}

function hasGpsBoundsQuery(params: any) {
  return params?.gpsMinLat != null
    || params?.gpsMaxLat != null
    || params?.gpsMinLon != null
    || params?.gpsMaxLon != null;
}

function refreshCurrentTempQueryView() {
  if (tempViewMode.value === 'similar') return;
  rememberFocusedFileForPresentationRefresh();
  if (selectMode.value) {
    captureSelectionForFileListRefresh();
  } else {
    pendingSelectionRestore = null;
  }
  invalidateThumbnailRequests();
  const requestId = ++currentContentRequestId;
  const params = { ...(currentQueryParams?.value || {}) };
  if (tempViewMode.value === 'map') {
    if (currentQuerySource?.value === 'search') {
      void getMapSearchClusterFileList(currentSearchFileIds.value, params, requestId);
      return;
    }
    if (currentQuerySource?.value === 'smart' && currentSmartQueryParams?.value) {
      void getFileList(params, requestId, { source: 'smart', smartParams: { ...currentSmartQueryParams.value } });
      return;
    }
    if (currentQuerySource?.value === 'collection') {
      void getFileList(params, requestId, { source: 'collection', collectionId: currentCollectionId.value });
      return;
    }
  }
  void getFileList(params, requestId);
}

function refreshCaptureViewPresentation(dateChanged: boolean, gpsChanged: boolean) {
  if (!dateChanged && !gpsChanged) return;

  const queryParams = currentQueryParams?.value || {};
  const querySource = currentQuerySource?.value || 'query';
  const smartParams = currentSmartQueryParams?.value;

  const needsDateScopeRefresh = dateChanged && (
    (tempViewMode.value === 'none' && (
      config.main.sidebarIndex === SIDEBAR.CALENDAR
      || (config.main.sidebarIndex === SIDEBAR.LIBRARY && libConfig?.library?.item === LIB_ITEM?.TODAY)
    ))
    || Number(queryParams.startDate || 0) !== 0
    || Number(queryParams.endDate || 0) !== 0
    || (querySource === 'smart' && smartQueryHasRuleField(smartParams, ['date_taken']))
  );

  const needsGpsScopeRefresh = gpsChanged && (
    (tempViewMode.value === 'none' && config.main.sidebarIndex === SIDEBAR.LOCATION)
    || tempViewMode.value === 'location'
    || tempViewMode.value === 'map'
    || Number(queryParams.locationDepth || 0) > 0
    || queryParams.locationCc != null
    || Boolean(queryParams.locationAdmin1 || queryParams.locationName)
    || hasGpsBoundsQuery(queryParams)
    || (querySource === 'smart' && smartQueryHasRuleField(smartParams, ['location', 'has_gps']))
  );

  if (dateChanged || gpsChanged) {
    libConfig.clearLazySidebarCounts();
    void refreshLibraryTotalCount();
  }

  const needsGroupRefresh = tempViewMode.value === 'none'
    && groupedModeActive.value
    && (
      (dateChanged && [GROUP.DAY, GROUP.MONTH, GROUP.YEAR].includes(effectiveGroupBy.value))
      || (gpsChanged && effectiveGroupBy.value === GROUP.LOCATION)
    );

  const needsSortRefresh = dateChanged
    && Number(config.search.sortType) === SORT_TYPE.TAKEN_DATE
    && (tempViewMode.value === 'none' || ['camera', 'lens', 'location', 'tag', 'map'].includes(tempViewMode.value));

  if (!needsDateScopeRefresh && !needsGpsScopeRefresh && !needsGroupRefresh && !needsSortRefresh) {
    return;
  }

  if (tempViewMode.value === 'none') {
    rememberFocusedFileForPresentationRefresh();
    void updateContent(true);
    return;
  }

  refreshCurrentTempQueryView();
}

function getImageViewerSyncIds(candidateIds: Iterable<number>): number[] {
  const idSet = candidateIds instanceof Set ? candidateIds : new Set(candidateIds);
  if (idSet.size <= 50) return Array.from(idSet).filter(id => id > 0);
  const session = imageViewerSession.value;
  const sessionFiles = session.mode === 'compare' ? session.files : [];
  const activeId = Number(activeSelectedFile.value?.id);
  const ids = new Set<number>();
  if (activeId > 0 && idSet.has(activeId)) ids.add(activeId);
  for (const file of sessionFiles) {
    const id = Number(file?.id);
    if (id > 0 && idSet.has(id)) ids.add(id);
  }
  return Array.from(ids);
}

function onMetadataSaved(files: any[], changes: Record<string, any>) {
  const realFiles = (files || []).filter(isRealFileItem);
  const byId = new Set(realFiles.map(file => Number(file.id)));
  for (const file of realFiles) Object.assign(file, changes);
  for (const file of fileList.value) if (isRealFileItem(file) && byId.has(Number(file.id))) Object.assign(file, changes);
  for (const id of getImageViewerSyncIds(byId)) {
    void syncFileMetaToImageViewer(id, changes);
  }
  const dateChanged = 'taken_date' in changes || 'e_date_time' in changes;
  const gpsChanged = 'gps_latitude' in changes || 'gps_longitude' in changes;
  if (dateChanged || gpsChanged) {
    fileInfoRevision.value++;
    refreshCaptureViewPresentation(dateChanged, gpsChanged);
  }
  showCommentMsgbox.value = false;
}

let openingCaptureEditDialog = false;
async function openCaptureMetadataEditor(mode: 'date' | 'gps', singleFile = false, focusField?: 'search' | 'coords') {
  if (captureEditDialog.value || openingCaptureEditDialog) return;
  const libraryId = libConfig._libraryId;
  openingCaptureEditDialog = true;
  try {
    const file = activeSelectedFile.value;
    const files = !singleFile && selectMode.value ? await getActionableSelectedItemsForAction() : isRealFileItem(file) ? [file] : [];
    if (libConfig._libraryId !== libraryId) return;
    if (!files?.length || (files.length > 1 && !await confirmLargeBatch(files.length))) return;
    if (libConfig._libraryId !== libraryId) return;
    captureEditDialog.value = { mode, files, focusField };
  } finally {
    openingCaptureEditDialog = false;
  }
}

function onCaptureMetadataSaved(files: any[], updatedItems: Array<Record<string, any>>) {
  const byId = new Map((updatedItems || []).filter(Boolean).map(item => [Number(item.id), item]));
  let dateChanged = false;
  let gpsChanged = false;
  const apply = (file: any) => {
    if (!isRealFileItem(file)) return;
    const updated = byId.get(Number(file.id));
    if (!updated) return;
    const { id: _ignored, ...fields } = updated;
    if (file.taken_date !== fields.taken_date || file.e_date_time !== fields.e_date_time) {
      dateChanged = true;
    }
    if (
      file.gps_latitude !== fields.gps_latitude
      || file.gps_longitude !== fields.gps_longitude
      || file.geo_cc !== fields.geo_cc
      || file.geo_admin1 !== fields.geo_admin1
      || file.geo_name !== fields.geo_name
    ) {
      gpsChanged = true;
    }
    Object.assign(file, fields);
  };
  for (const file of files || []) apply(file);
  for (const file of fileList.value) apply(file);
  for (const id of getImageViewerSyncIds(byId.keys())) {
    const updated = byId.get(id);
    if (updated) {
      const { id: _ignored, ...fields } = updated;
      void syncFileMetaToImageViewer(id, fields);
    }
  }
  captureEditDialog.value = null;
  fileInfoRevision.value++;
  refreshCaptureViewPresentation(dateChanged, gpsChanged);
}

async function openCommentEditor(singleFile = false, field = 'comments') {
  if (showCommentMsgbox.value || !getVisibleEditableMetadataFields(config.infoPanel.fields).length) return;
  const file = activeSelectedFile.value;
  const files = !singleFile && selectMode.value ? await getActionableSelectedItemsForAction() : file ? [file] : [];
  if (!files?.length || (files.length > 1 && !await confirmLargeBatch(files.length))) return;
  metadataFiles.value = files;
  metadataFocus.value = field;
  showCommentMsgbox.value = true;
}

const selectAllInCurrentList = async () => {
  if (groupedModeActive.value) {
    const nextCounts: Record<string, number> = {};
    const nextSizes: Record<string, number> = {};
    const ids = await getCurrentQueryFileIds();
    if (!Array.isArray(ids)) {
      toast.error(t('info_panel.selection_load_failed'));
      return;
    }

    selectedFileIds.clear();
    for (const id of Array.isArray(ids) ? ids : []) {
      const fileId = Number(id);
      if (Number.isFinite(fileId) && fileId > 0) selectedFileIds.add(fileId);
    }

    for (const groupId of groupMetaMap.keys()) {
      const meta = groupMetaMap.get(groupId);
      nextCounts[groupId] = Number(meta?.count || 0);
      nextSizes[groupId] = Number(meta?.size || 0);
    }

    for (const file of fileList.value) {
      if (isRealFileItem(file)) file.isSelected = true;
    }
    groupSelectedCountMap.value = nextCounts;
    groupSelectedSizeMap.value = nextSizes;
    selectedCount.value = selectedFileIds.size;
    selectedSize.value = selectedFileIds.size === totalFileCount.value ? totalFileSize.value : Object.values(nextSizes)
      .reduce((total, size) => total + Number(size || 0), 0);
    syncSelectionVersions();
    selectMode.value = true;
    return;
  }

  const hasPlaceholders = fileList.value.some(isPendingFileItem);
  selectedFileIds.clear();
  if (hasPlaceholders) {
    const ids = await getCurrentQueryFileIds();
    if (!Array.isArray(ids)) {
      toast.error(t('info_panel.selection_load_failed'));
      return;
    }
    for (const id of ids) {
      const fileId = Number(id);
      if (Number.isFinite(fileId) && fileId > 0) selectedFileIds.add(fileId);
    }
  }

  let nextSize = 0;
  for (const file of fileList.value) {
    if (!file) continue;
    if (isRealFileItem(file)) {
      file.isSelected = true;
      selectedFileIds.add(Number(file.id));
      nextSize += getMediaItemSize(file);
    } else {
      file.isSelected = false;
    }
  }
  recomputeLoadedGroupSelectedCounts();
  selectedCount.value = selectedFileIds.size;
  selectedSize.value = selectedFileIds.size === totalFileCount.value ? totalFileSize.value : nextSize;
  syncSelectionVersions();
  selectMode.value = true;
};

const selectNoneInCurrentList = () => {
  clearLoadedSelectionFlags();
  resetSelectionSummary();
  groupSelectedCountMap.value = {};
  groupSelectedSizeMap.value = {};
  selectMode.value = true;
};

const invertSelectionInCurrentList = async () => {
  const libraryId = libConfig._libraryId;
  const requestId = currentContentRequestId;
  const previousSelected = new Set(selectedFileIds);
  const hasPlaceholders = fileList.value.some(isPendingFileItem);
  let allIds: number[] | null = null;
  if (hasPlaceholders) {
    const ids = await getCurrentQueryFileIds();
    if (libConfig._libraryId !== libraryId || requestId !== currentContentRequestId) return;
    if (!Array.isArray(ids)) {
      toast.error(t('info_panel.selection_load_failed'));
      return;
    }
    allIds = ids.map(Number).filter(id => Number.isFinite(id) && id > 0);
  }

  selectedFileIds.clear();
  if (allIds) {
    for (const id of allIds) {
      if (!previousSelected.has(id)) selectedFileIds.add(id);
    }
  }
  let nextSize = 0;
  for (let i = 0; i < fileList.value.length; i++) {
    const file = fileList.value[i];
    if (!file) continue;
    if (!isRealFileItem(file)) {
      file.isSelected = false;
      continue;
    }
    const id = Number(file.id);
    const nextSelected = allIds ? selectedFileIds.has(id) : !previousSelected.has(id);
    file.isSelected = nextSelected;
    if (nextSelected) {
      selectedFileIds.add(id);
      nextSize += getMediaItemSize(file);
    }
  }
  recomputeLoadedGroupSelectedCounts();
  selectedCount.value = selectedFileIds.size;
  selectedSize.value = selectedFileIds.size === totalFileCount.value ? totalFileSize.value : nextSize;
  syncSelectionVersions();
  selectMode.value = true;
};

const handleSelectMode = (value: any) => {
  if (isScanStreamingMode.value) return;
  selectMode.value = value;
  if(!selectMode.value) {
    clearLoadedSelectionFlags();
    resetSelectionSummary();
    groupSelectedCountMap.value = {};
    groupSelectedSizeMap.value = {};
  } else {
    showQuickView.value = false;
    stopSlideShow();
  }
};

function toggleSelectMode() {
  if (isScanStreamingMode.value || isMapVisible.value) return;
  checkUnsavedChanges(() => {
    const open = !selectionPanelOpen.value;
    if (selectionPanelOpen.value) config.rightPanel.show = false;
    handleSelectMode(open);
    selectionPanelOpen.value = open;
  });
}

function openSelectionPanel() {
  if (isScanStreamingMode.value || isMapVisible.value) return;
  checkUnsavedChanges(() => {
    if (!selectMode.value) handleSelectMode(true);
    selectionPanelOpen.value = true;
  });
}

watch(isMapView, (active) => {
  if (!active) return;
  stopSlideShow();
  if (selectMode.value) handleSelectMode(false);
});

const handleInfoNavigateFolder = (folderPath: string) => {
  const targetFile = activeSelectedFile.value;
  if (!folderPath || !targetFile?.album_id) return;
  enterAlbumPreviewMode(targetFile, folderPath);
};

const FILE_TYPE_IMAGE = 1;
const FILE_TYPE_VIDEO = 2;
const FILE_TYPE_RAW = 4;
const FILE_TYPE_ALL_MASK = FILE_TYPE_IMAGE | FILE_TYPE_VIDEO | FILE_TYPE_RAW;

function hasNonLatinLetters(text: string): boolean {
  return Array.from(text).some(char => /\p{L}/u.test(char) && !/\p{Script=Latin}/u.test(char));
}

function normalizeFileTypeMask(mask: number): number {
  if (!Number.isFinite(mask) || mask <= 0) return 0;
  const normalized = mask & FILE_TYPE_ALL_MASK;
  return normalized === 0 || normalized === FILE_TYPE_ALL_MASK ? 0 : normalized;
}

const emptyFilesMessage = computed(() => {
  if (isCurrentFolderMissing.value) return localeMsg.value.album.folder_unavailable.title;
  if (imageSearchError.value) return localeMsg.value.tooltip.not_found.image_search_failed;
  if (imageSearchLanguageUnsupported.value) return localeMsg.value.tooltip.not_found.image_search_language_unsupported;
  // if (currentQuerySource.value === 'collection') {
  //   return `${localeMsg.value.collection.empty_content}`;
  // }
  // Empty-state copy represents the view, not the active media filter.
  return localeMsg.value.tooltip.not_found.files;
});

const emptyFilesHint = computed(() => {
  if (isCurrentFolderMissing.value) return localeMsg.value.album.folder_unavailable.description;
  if (imageSearchError.value) return localeMsg.value.tooltip.not_found.image_search_failed_hint;
  if (imageSearchLanguageUnsupported.value) return localeMsg.value.tooltip.not_found.image_search_language_unsupported_hint;
  if (!showFolderFiles.value) return '';
  const notFound = localeMsg.value.tooltip.not_found;
  if (isCurrentFolderExcluded.value) return notFound.folder_hidden_hint || '';
  return '';
});

const statusBarEmptyMessage = computed(() => (
  contentReady.value
  && !isLoading.value
  && !showWelcomeContent.value
  && fileList.value.length === 0
  && totalFileCount.value === 0
    ? localeMsg.value.tooltip.not_found.files
    : ''
));

const activeFileTypeMask = computed(() => Number(config.search.fileType || 0));

const isBrowserFilterDisabled = computed(() =>
  config.main.sidebarIndex === SIDEBAR.SMART_ALBUM || isScanStreamingMode.value
);

const isFavoritesFilterDisabled = computed(() => tempViewMode.value === 'person'
  || tempViewMode.value === 'similar' || tempViewMode.value === 'album'
  || config.main.sidebarIndex === SIDEBAR.SMART_ALBUM || isScanStreamingMode.value);
const activeFavoritesOnly = computed(() => Boolean(config.search.favoritesOnly) && !isFavoritesFilterDisabled.value);

// Migrate the former favorites-only toggle into the unified filter state.
watch(() => config.search.favoritesOnly, value => {
  if (value) {
    browserFilters.favorite = 1;
    config.search.favoritesOnly = false;
  }
}, { immediate: true });

const browserFilterBaseline = ref<number | null>(null);
const browserFilterMatched = ref<number | null>(null);
const searchBrowserFilterBaseline = ref<number | null>(null);
const browserFilterOpen = ref(false);
function setBrowserFileType(value: number) {
  rememberFocusedFileForPresentationRefresh();
  config.search.fileType = normalizeFileTypeMask(value);
}

const handleSortTypeSelect = (option: any, extendOption: any) => {
  if (isScanStreamingMode.value) return;
  rememberFocusedFileForPresentationRefresh();
  config.search.sortType = option;
  config.search.sortOrder = extendOption;
};

const handleGroupSelect = (optionIndex: any) => {
  if (isScanStreamingMode.value) return;
  rememberFocusedFileForPresentationRefresh();
  config.search.groupBy = Number(groupOptions.value[Number(optionIndex)]?.value ?? GROUP.NONE);
};

const toggleInfoPanel = () => {
  checkUnsavedChanges(async () => {
    const preview = getActivePreviewMediaRef();
    const wasPreviewFullScreen = !!preview?.isFullScreen;
    if (wasPreviewFullScreen) {
      await preview.exitPreviewFullScreen();
      // A pending transition or failed window restore must not open a hidden panel.
      if (preview.isFullScreen) return;
    }
    const wasInfoPanelOpen = isInfoPanelOpen.value;
    if (wasInfoPanelOpen && !wasPreviewFullScreen) {
      config.rightPanel.show = false;
      return;
    }
    selectionPanelOpen.value = false;
    config.rightPanel.mode = 'info';
    config.rightPanel.show = true;
  });
};

const toggleDedupPanel = () => {
  if (isScanStreamingMode.value) return;
  checkUnsavedChanges(() => {
    const wasDedupPanelOpen = isDedupPanelOpen.value;
    if (wasDedupPanelOpen) {
      config.rightPanel.show = false;
      return;
    }
    void openDedupPanel();
  });
};

async function openDedupPanel() {
  selectionPanelOpen.value = false;
  disablePreviewModes();
  config.rightPanel.mode = 'dedup';
  config.rightPanel.show = true;
}

let dedupNavigationRequestId = 0;

async function resolveGroupedFileIndex(fileId: number): Promise<number | null> {
  if (currentQuerySource.value === 'query') {
    const position = await getGroupedFilePosition(getGroupingQueryParams(), fileId);
    if (position === undefined) return null;
    return Number.isInteger(position) && Number(position) >= 0 ? Number(position) : -1;
  }

  let fileIndexCursor = 0;
  for (const group of groupedTimelineGroups.value) {
    const groupId = String(group.groupId || '');
    const groupCount = Number(group.count || 0);
    if (!groupId || groupCount <= 0) {
      fileIndexCursor += Math.max(0, groupCount);
      continue;
    }
    const ids = await getCachedGroupFileIds(groupId);
    if (!Array.isArray(ids)) return null;
    const groupFileIndex = ids.findIndex((id: number) => Number(id) === Number(fileId));
    if (groupFileIndex >= 0) return fileIndexCursor + groupFileIndex;
    fileIndexCursor += groupCount;
  }
  return -1;
}

function findActiveIndexByFileId(fileId: number): number {
  const targetId = Number(fileId);
  if (!isSequenceCollapsedView.value) {
    return fileList.value.findIndex(file => Number(file?.id) === targetId);
  }
  return activeFileList.value.findIndex(
    file => Number(file?.id) === targetId || Boolean(file?._sequence?.fileIds?.includes(targetId))
  );
}

async function resolveFileIndexForDedup(fileId: number, rawPrimaryId?: number): Promise<number> {
  const loadedIndex = findActiveIndexByFileId(fileId);
  if (loadedIndex !== -1) return loadedIndex;

  const position = groupedModeActive.value
    ? await resolveGroupedFileIndex(fileId)
    : await getCurrentQueryFilePosition(fileId);
  if (typeof position !== 'number' || position < 0 || position >= totalFileCount.value) {
    return config.settings.groupRawJpegPairs && rawPrimaryId && rawPrimaryId !== fileId
      ? resolveFileIndexForDedup(rawPrimaryId) : -1;
  }

  const buffer = 200;
  if (groupedModeActive.value) {
    const rowIndex = getGroupedRowIndexForFileIndex(position);
    if (rowIndex < 0) return -1;
    await fetchGroupedRowsRange(rowIndex - buffer, rowIndex + buffer);
    if (!ensureGroupedFileAtIndex(position)) return -1;
  } else {
    await fetchDataRange(position - buffer, position + buffer);
  }

  if (isSequenceCollapsedView.value) {
    return findActiveIndexByFileId(fileId);
  }
  return isRealFileItem(fileList.value[position]) ? position : -1;
}

const handleDedupSelectFile = (fileId: number, rawPrimaryId?: number) => {
  const requestId = ++dedupNavigationRequestId;
  checkUnsavedChanges(async () => {
    const index = await resolveFileIndexForDedup(fileId, rawPrimaryId);
    if (requestId !== dedupNavigationRequestId) return;
    if (index === -1) return;
    selectedItemIndex.value = index;
    updateSelectedImage(index);
  });
};

const handleDedupPreviewFile = (fileId: number, rawPrimaryId?: number) => {
  const requestId = ++dedupNavigationRequestId;
  checkUnsavedChanges(async () => {
    const index = await resolveFileIndexForDedup(fileId, rawPrimaryId);
    if (requestId !== dedupNavigationRequestId) return;
    if (index === -1) return;
    selectedItemIndex.value = index;
    handleItemDblClicked(index);
  });
};

const handleDedupTrashSelectedDuplicates = (groupKey: string, fileIds: number[]) => {
  if (!groupKey || !fileIds || fileIds.length === 0) return;
  void openDedupTrashMsgbox(groupKey, fileIds);
};

const handleDedupTrashAllDuplicates = () => {
  void openDedupTrashMsgbox('all');
};

const handleDedupTrashSelectedSimilar = (groupKey: string, fileIds: number[]) => {
  if (!groupKey || !fileIds || fileIds.length === 0) return;
  void openDedupTrashMsgbox(`similar:${groupKey}`, fileIds);
};

const handleDedupCompareSelectedPhotos = (files: any[]) => {
  const photos = files.filter(file => file?.file_type === 1 || file?.file_type === 3);
  if (photos.length < 2) return;
  void openImageViewer(0, true, false, {
    files: photos,
    forceSplitCount: photos.length === 2 ? 2 : 4,
  });
};

// file type options
const fileTypeOptions = computed(() => {
  const options = localeMsg.value.toolbar.filter?.file_type_options || [];
  return [
    { label: options[0] || 'All', value: 0 },
    { label: options[1] || 'Images', value: FILE_TYPE_IMAGE | FILE_TYPE_RAW },
    { label: options[2] || 'RAW only', value: FILE_TYPE_RAW },
    { label: options[3] || 'Video', value: FILE_TYPE_VIDEO },
  ];
});

// sort type options
const sortOptions = computed(() => {
  return getSelectOptions(localeMsg.value.toolbar.filter?.sort_type_options);
});

const fixedAiSortOptions = computed(() => [{
  label: localeMsg.value.toolbar.filter?.similarity || 'Similarity',
  value: 0,
}]);

const toolbarSortOptions = computed(() =>
  isSimilaritySortedResultView.value ? fixedAiSortOptions.value : sortOptions.value
);

// sort extend options
const sortExtendOptions = computed(() => {
  return getSelectOptions(localeMsg.value.toolbar.filter?.sort_order_options);
});

const groupTypeLabels = computed(() =>
  localeMsg.value.toolbar.filter?.group_type_options || []
);

const groupOptions = computed(() => {
  const options = [{
    label: groupTypeLabels.value[GROUP.NONE] || 'None',
    value: GROUP.NONE,
  }];

  return [
    ...options,
    ...[GROUP.FOLDER, GROUP.FILE_TYPE, GROUP.DAY, GROUP.MONTH, GROUP.YEAR, GROUP.RATING, GROUP.CULLING, GROUP.LOCATION, GROUP.CAMERA, GROUP.LENS]
      .map(value => ({ label: groupTypeLabels.value[value], value }))
      .filter(option => option.label),
  ];
});

const fixedAiGroupOptions = computed(() => [{
  label: isSubjectGroupingView.value || tempViewMode.value === 'similar' || tempViewMode.value === 'person'
    ? (groupTypeLabels.value[GROUP.NONE] || 'None')
    : (localeMsg.value.search.matches || 'Matches'),
  value: GROUP.NONE,
}]);

const toolbarGroupOptions = computed(() =>
  isFixedAiResultView.value ? fixedAiGroupOptions.value : groupOptions.value
);

const toolbarGroupIndex = computed(() => {
  if (isFixedAiResultView.value) return 0;
  const value = effectiveGroupBy.value;
  return Math.max(0, toolbarGroupOptions.value.findIndex(option => Number(option.value) === value));
});

const toolbarSortType = computed(() => (
  isSimilaritySortedResultView.value ? 0 : Number(config.search.sortType || 0)
));

const toolbarSortOrder = computed(() => Number(config.search.sortOrder || 0));

const sortGroupTooltip = computed(() => {
  const sort = toolbarSortOptions.value[toolbarSortType.value]?.label || '';
  const group = effectiveGroupBy.value === GROUP.NONE ? '' : toolbarGroupOptions.value[toolbarGroupIndex.value]?.label;
  return group ? `${sort} · ${group}` : sort;
});
const sortGroupMenuItems = computed(() => {
  const sortItem = (index: number) => ({
    label: sortOptions.value[index]?.label || '',
    icon: toolbarSortType.value === index ? markRaw(IconDot) : undefined,
    action: () => handleSortTypeSelect(index, toolbarSortOrder.value),
  });
  return [
    ...SORT_MENU_PRIMARY.map(sortItem),
    { label: t('menu.sort_more'), icon: SORT_MENU_MORE.some(type => type === toolbarSortType.value) ? markRaw(IconDot) : undefined, children: SORT_MENU_MORE.map(sortItem) },
    { label: '-', action: null },
    ...sortExtendOptions.value.map((option, index) => ({
      label: option.label,
      icon: toolbarSortOrder.value === index ? markRaw(IconDot) : undefined,
      disabled: isRandomSort.value,
      action: () => handleSortTypeSelect(toolbarSortType.value, index),
    })),
    { label: '-', action: null },
    { label: t('menu.group_by'), disabled: isGroupControlDisabled.value,
      children: toolbarGroupOptions.value.flatMap((option, index) => [
        ...(index === 1 ? [{ label: '-', action: null }] : []),
        { label: option.label, icon: toolbarGroupIndex.value === index ? markRaw(IconDot) : undefined,
          action: () => handleGroupSelect(groupOptions.value.findIndex(group => group.value === option.value)) },
      ]),
    },
  ];
});

const isSearchLikeView = computed(() => {
  return !isCollectionPane.value && (
    config.main.sidebarIndex === SIDEBAR.SMART_ALBUM ||
    config.main.sidebarIndex === SIDEBAR.SEARCH ||
    (config.main.sidebarIndex === SIDEBAR.LIBRARY && libConfig.library.item === LIB_ITEM.SUBJECTS)
  );
});

const isAiSearchMode = computed(() =>
  !!libConfig.search.searchText.trim() ||
  config.main.sidebarIndex === SIDEBAR.SEARCH ||
  (config.main.sidebarIndex === SIDEBAR.LIBRARY && libConfig.library.item === LIB_ITEM.SUBJECTS)
);

const isFixedAiResultView = computed(() =>
  tempViewMode.value === 'person' ||
  isSimilaritySortedResultView.value
);

const isSimilaritySortedResultView = computed(() =>
  tempViewMode.value === 'similar' ||
  (libConfig.activePane !== 'collection' && isAiSearchMode.value)
);

const isSortControlDisabled = computed(() =>
  isFixedAiResultView.value ||
  tempViewMode.value === 'album' ||
  isScanStreamingMode.value
);

const isGroupControlDisabled = computed(() =>
  isFixedAiResultView.value ||
  isRandomSort.value ||
  !isGroupingControlAvailable.value ||
  isScanStreamingMode.value
);

// update image when the select file is changed
async function updateSelectedImage(index: number) {
  if(index < 0 || index >= fileList.value.length) return;
  scheduleRememberViewFocus();

  const file = fileList.value[index];
  if (!isRealFileItem(file) || !isInfoPanelOpen.value || !file.has_tags) return;

  // Keep a stable reference because virtual-list slots can be replaced while
  // the tag query is in flight.
  const tags = await getTagsForFile(file.id);
  if (fileList.value[index] === file) {
    file.tags = tags;
  }
}

type TagFileState = { file_id: number; has_tags: boolean };
type TagRemovalContext = {
  library: string; tagId: number; branch: Set<number>;
  filter?: { ids: number[]; any: boolean; branches: number[][]; exclude?: number[]; excludeBranches?: number[][] };
};

function isTagRemovalView({ library, tagId, filter }: TagRemovalContext) {
  if (library !== libConfig._libraryId || config.main.sidebarIndex !== SIDEBAR.TAG
    || currentQuerySource.value !== 'query') return false;
  if (filter) return libConfig.tag.multi
    && sameTagFilter(filter, currentQueryParams.value.tagFilter)
    && sameTagFilter(filter, { ids: libConfig.tag.selectedIds, any: Boolean(libConfig.tag.matchAny), exclude: libConfig.tag.excludedIds });
  return !libConfig.tag.multi && Number(currentQueryParams.value.tagId) === tagId
    && Number(libConfig.tag.id) === tagId;
}

async function handleInlineTagsChanged(states: TagFileState[], context: TagRemovalContext & { source: string; add: boolean }) {
  if (context.library !== libConfig._libraryId) return;
  if (!context.add) {
    if (libConfig.tag.multi) {
      const filter = { ids: [...libConfig.tag.selectedIds].map(Number),
        any: Boolean(libConfig.tag.matchAny), branches: [] as number[][],
        exclude: [...(libConfig.tag.excludedIds || [])].map(Number), excludeBranches: [] as number[][] };
      const tags = await getAllTags();
      if (context.library !== libConfig._libraryId) return;
      if (Array.isArray(tags)) {
        filter.branches = filter.ids.map(id => [...subtreeIds(tags, id)]);
        filter.excludeBranches = filter.exclude.map(id => [...subtreeIds(tags, id)]);
        context = { ...context, filter };
      }
    }
    await updateFileHasTags(states, context, context.source);
    return;
  }
  await syncTagStates(states);
  if (context.library !== libConfig._libraryId) return;
  void tauriEmit('tags-changed', {
    source: context.source, library: context.library,
  });
}

async function updateFileHasTags(fileStates: TagFileState[], removal?: TagRemovalContext | null, source?: string) {
  const version = ++tagRemovalRestoreVersion;
  pendingTagRemovalAnchor = null;
  let patched = false;
  try {
    await syncTagStates(fileStates);
    if (removal && version === tagRemovalRestoreVersion) {
      patched = await patchTagRemoval(fileStates, removal, version);
      if (!patched && !removal.filter && version === tagRemovalRestoreVersion && isTagRemovalView(removal) && !pendingScopeSelectionChange
        && !contentQueryRefreshPending && selectedItemIndex.value >= 0) {
        const index = selectedItemIndex.value;
        const ids = [...fileList.value.slice(index, index + 8),
          ...fileList.value.slice(Math.max(0, index - 4), index).reverse()]
          .filter(isRealFileItem).map(file => Number(file.id));
        pendingTagRemovalAnchor = {
          library: removal.library, tagId: removal.tagId, request: currentContentRequestId,
          index, ids, scrollTop: gridViewRef.value?.getScrollTop() ?? null,
        };
      }
    }
  } finally {
    showTaggingDialog.value = false;
    void tauriEmit('tags-changed', patched && removal
      ? { ...(source ? { source } : {}), library: removal.library, ...(removal.filter
        ? { patchedTagFilter: { ids: removal.filter.ids, any: removal.filter.any, exclude: removal.filter.exclude } }
        : { patchedTagId: removal.tagId }) }
      : source ? { source } : undefined);
  }
}

async function patchTagRemoval(fileStates: TagFileState[], removal: TagRemovalContext, version: number) {
  const request = currentContentRequestId;
  const isCurrent = () => request === currentContentRequestId && version === tagRemovalRestoreVersion && isTagRemovalView(removal)
    && !groupedModeActive.value && !isMapView.value
    && !isLoading.value && !pendingScopeSelectionChange && !contentQueryRefreshPending
    && tempViewMode.value === 'none';
  if (!isCurrent()) return false;
  const states = new Map(fileStates.map(state => [Number(state.file_id), state]));
  const affected = fileList.value.filter(file => isRealFileItem(file) && states.has(file.id));
  // Unknown slots may contain an affected file. Let the query refresh those views.
  if (affected.length !== states.size) return false;
  // Bound the serial membership lookups for large selections.
  if (fileStates.filter(state => state.has_tags).length > 24) return false;
  const removed = new Set<number>();
  for (const file of affected) {
    const tags = states.get(file.id)?.has_tags ? await getTagsForFile(file.id) : [];
    if (!Array.isArray(tags) || !isCurrent()) return false;
    const matches = (branch: Set<number>) => tags.some(tag => branch.has(Number(tag.id)));
    const remains = removal.filter
      ? matchesTagFilter(tags.map(tag => Number(tag.id)), removal.filter)
      : matches(removal.branch);
    if (!remains) removed.add(file.id);
  }
  if (!removed.size) return true;
  const oldIndex = selectedItemIndex.value;
  let nextIndex = oldIndex;
  let removedSize = 0;
  const remaining = fileList.value.filter((file, index) => {
    if (!removed.has(file?.id)) return true;
    if (index < oldIndex) nextIndex--;
    removedSize += getMediaItemSize(file);
    return false;
  });

  // Offset-based requests started before the removal can no longer fill these slots.
  const nextRequest = ++currentContentRequestId;
  countedFolderRequestId.value = nextRequest;
  visibleRangeSeqId++;
  const range = lastVisibleRange;
  lastVisibleRange = { start: -1, end: -1 };
  fileList.value = remaining;
  totalFileCount.value = Math.max(0, totalFileCount.value - removed.size);
  totalFileSize.value = Math.max(0, totalFileSize.value - removedSize);
  selectedItemIndex.value = Math.min(nextIndex, remaining.length - 1);
  if (selectMode.value) {
    for (const file of affected) {
      if (removed.has(file.id) && selectedFileIds.delete(file.id)) applySelectionDelta(file, -1);
    }
    lastSelectedIndex.value = -1;
    keyboardSelectionAnchorIndex.value = -1;
    if (selectedCount.value === 0) selectMode.value = false;
  }
  refreshFileGeometryLayout();
  if (selectedItemIndex.value === oldIndex && oldIndex >= 0) {
    void updateSelectedImage(oldIndex);
    if (!suppressImageViewerSync) void syncSelectionToImageViewer(oldIndex);
  }
  if (isPendingFileItem(activeSelectedFile.value)) {
    void fetchDataRange(selectedItemIndex.value, selectedItemIndex.value + 1);
  }
  markDedupSourceUpdated(nextRequest);
  void getCurrentQueryTimeLine().then(data => {
    if (currentContentRequestId === nextRequest) timelineData.value = data;
  });
  if (range.start >= 0 && fileList.value.length) {
    handleVisibleRangeUpdate({ startIndex: Math.min(range.start, fileList.value.length - 1),
      endIndex: Math.min(range.end, fileList.value.length - 1) });
  }
  return true;
}

async function handleTagsDeleted({ library }: { library: string; deletedTagIds: number[] }) {
  const request = currentContentRequestId;
  if (library !== libConfig._libraryId) return;
  // A deleted last tag can remove tagged rows or introduce unseen untagged rows.
  if (browserFilters.tags === 0 || browserFilters.tags === 1) {
    void updateContent();
    return;
  }
  const candidates = fileList.value.filter(file => isRealFileItem(file) && file.has_tags);
  for (let offset = 0; offset < candidates.length; offset += 500) {
    const batch = candidates.slice(offset, offset + 500);
    const files = await getFilesByIds(batch.map(file => file.id));
    if (library !== libConfig._libraryId || request !== currentContentRequestId || !Array.isArray(files)) return;
    const byId = new Map(files.map(file => [Number(file.id), file]));
    for (const file of batch) {
      const updated = byId.get(Number(file.id));
      if (!updated) continue;
      file.has_tags = Boolean(updated.has_tags);
      file.tags = undefined;
    }
  }
  await updateSelectedImage(selectedItemIndex.value);
}

async function syncTagStates(fileStates: TagFileState[]) {
  const filesById = new Map(
    fileList.value
      .filter(file => isRealFileItem(file))
      .map(file => [Number(file.id), file]),
  );
  for (const state of fileStates) {
    const file = filesById.get(Number(state.file_id));
    if (!file) continue;
    file.has_tags = Boolean(state.has_tags);
    file.tags = undefined;
  }

  const activeFile = activeSelectedFile.value;
  const activeState = fileStates.find(state => Number(state.file_id) === Number(activeFile?.id));
  if (activeFile && activeState) {
    activeFile.tags = activeState.has_tags ? ((await getTagsForFile(activeFile.id)) || []) : [];
    syncFileMetaToImageViewer(activeFile.id, {
      has_tags: activeFile.has_tags,
      tags: activeFile.tags,
    });
  }
}

async function handleCollectionsAdded({ fileIds = [], results, removedCollectionIds = [], failed = 0 }: { fileIds?: number[]; results: any[]; removedCollectionIds?: number[]; failed?: number }) {
  showAddToCollectionDialog.value = false;
  void refreshQuickCollectionFileIds();
  const addedFileIds = new Set(results.flatMap(result => result?.addedFileIds || []).map(Number));
  const skippedFileIds = new Set(results.flatMap(result => result?.skippedFileIds || []).map(Number));
  addedFileIds.forEach(fileId => skippedFileIds.delete(fileId));
  if (addedFileIds.size > 0) toast.success(t('collection.added_toast', { count: addedFileIds.size }));
  if (skippedFileIds.size > 0) toast.info(t('collection.already_exists_toast', { count: skippedFileIds.size }));
  if (addedFileIds.size > 0) {
    fileList.value.forEach(file => {
      if (!addedFileIds.has(Number(file?.id))) return;
      file.has_collections = true;
      file.collectionVersion = Number(file.collectionVersion || 0) + 1;
    });
    void tauriEmit('collection-files-dropped', { fileIds: [...addedFileIds] });
  }
  if (removedCollectionIds.length > 0) {
    const removedFileIds = fileIds.map(Number).filter((id: number) => id > 0 && !addedFileIds.has(id));
    for (const fileId of removedFileIds) {
      const collections = await getFileCollections(fileId);
      const hasCollections = Array.isArray(collections) && collections.length > 0;
      const file = fileList.value.find(f => Number(f?.id) === fileId);
      if (!file) continue;
      file.has_collections = hasCollections;
      // Bump even when still in another collection so FileInfo re-fetches the
      // now-shrunk membership list, not just when the badge flips on/off.
      file.collectionVersion = Number(file.collectionVersion || 0) + 1;
    }
  }
  if (currentCollectionId.value && removedCollectionIds.includes(Number(currentCollectionId.value))) {
    const removedIds = new Set(fileIds.map(Number));
    if (groupedModeActive.value || currentQuerySource.value === 'search') {
      void updateContent(true);
    } else {
      fileList.value = fileList.value.filter(file => !removedIds.has(Number(file?.id)));
      totalFileCount.value = fileList.value.length;
      totalFileSize.value = fileList.value.reduce((total, file) => total + getMediaItemSize(file), 0);
      selectedItemIndex.value = fileList.value.length > 0 ? Math.min(selectedItemIndex.value, fileList.value.length - 1) : -1;
    }
    void tauriEmit('collection-files-dropped', { collectionId: currentCollectionId.value });
  }
  if (failed > 0) toast.error(t('collection.add_failed_toast', { count: failed }));
}

async function handleCollectionDeleted(collectionId: number) {
  if (Number(currentCollectionId.value) === Number(collectionId)) {
    libConfig.activePane = 'main';
    libConfig.collection.selectedId = null;
    config.main.sidebarIndex = SIDEBAR.LIBRARY;
    libConfig.library.item = LIB_ITEM.ALL;
    return; // The existing view watcher loads the new target.
  }

  // Refresh membership metadata without replacing rows, selection or scroll position.
  const library = libConfig._libraryId;
  const request = currentContentRequestId;
  const candidates = fileList.value.filter(file => isRealFileItem(file) && file.has_collections);
  for (let offset = 0; offset < candidates.length; offset += 500) {
    const files = await getFilesByIds(candidates.slice(offset, offset + 500).map(file => file.id));
    if (library !== libConfig._libraryId || request !== currentContentRequestId) return;
    if (!Array.isArray(files)) return;
    const byId = new Map(files.map(file => [Number(file.id), file]));
    for (const file of candidates.slice(offset, offset + 500)) {
      const updated = byId.get(Number(file.id));
      if (!updated) continue;
      file.has_collections = Boolean(updated.has_collections);
      file.collectionVersion = Number(file.collectionVersion || 0) + 1;
      syncFileMetaToImageViewer(file.id, {
        has_collections: file.has_collections, collectionVersion: file.collectionVersion,
      });
    }
  }
}

// Track current thumbnail request to enable cancellation when switching folders
let currentThumbRequestId = 0;
let thumbnailRefreshVersion = 0;
let thumbnailPriorities = new Map<number, number>();
const checkedThumbnailFiles = new Set<number>();
let rawThumbnailPolicyRevision = 0;
const appliedRawThumbnailPolicies = new Set<string>();

function invalidateRawThumbnailPolicy() {
  rawThumbnailPolicyRevision++;
  appliedRawThumbnailPolicies.clear();
  invalidateThumbnailRequests();
}
const thumbnailScheduler = createThumbnailScheduler({
  // Cache-read IPC has a separate budget from backend background generation.
  priority: (task: any) => task.requestId !== currentThumbRequestId ? null
    : thumbnailPriorities.get(Number(task.file.id)) ?? (task.viewportBound ? null : 2),
  loadBatch: (tasks: any[]) => getFileThumbs(tasks.map(({ file }) => ({ fileId: file.id })), tasks[0].thumbnailSize, tasks[0].forceRegenerate),
});

function invalidateThumbnailRequests() {
  currentThumbRequestId++;
  thumbnailPriorities.clear();
  checkedThumbnailFiles.clear();
  thumbnailScheduler.refresh();
}

function refreshThumbnailViewport() {
  const start = Math.max(0, lastVisibleRange.start);
  const end = lastVisibleRange.end >= start ? lastVisibleRange.end
    : start + Math.max(1, visibleItemCount.value) - 1;
  const buffer = Math.max(40, Math.min(visibleItemCount.value, 120));
  const rows = gridRows.value;
  const priorities = new Map<number, number>();
  for (let index = Math.max(0, start - buffer); index <= Math.min(rows.length - 1, end + buffer); index++) {
    const row = rows[index];
    const file = isItemRow(row) ? row.file : row;
    if (isRealFileItem(file)) priorities.set(Number(file.id), index >= start && index <= end ? 0 : 1);
  }
  for (const id of checkedThumbnailFiles) { if (!priorities.has(id)) checkedThumbnailFiles.delete(id); }
  thumbnailPriorities = priorities;
  thumbnailScheduler.refresh();
}

onBeforeUnmount(() => {
  currentThumbRequestId++;
  thumbnailScheduler.dispose();
});
function preserveLoadedThumbnails(files: any[]) {
  const thumbnailsById = new Map<number, string>();
  for (const file of fileList.value || []) {
    const fileId = Number(file?.id || 0);
    if (fileId > 0 && file?.thumbnail) {
      thumbnailsById.set(fileId, file.thumbnail);
    }
  }

  return (files || []).map((file: any) => {
    const fileId = Number(file?.id || 0);
    if (!file?.thumbnail && fileId > 0) {
      const thumbnail = thumbnailsById.get(fileId);
      if (thumbnail) return { ...file, thumbnail };
    }
    return file;
  });
}

// All grid loads share one queue with centrally capped batch size and concurrency.
async function getFileListThumb(files: any[], { bustCache = false, viewportBound = true } = {}) {
  const requestId = currentThumbRequestId;
  const thumbnailSize = config.settings.thumbnailSize;
  const refreshVersion = bustCache ? ++thumbnailRefreshVersion : 0;
  const group = `${requestId}:${thumbnailSize}:${refreshVersion}`;
  refreshThumbnailViewport();

  const candidates = files.filter((file: any) => isRealFileItem(file)
    && (bustCache || !file.thumbnail || file.rawThumbnailStale || !checkedThumbnailFiles.has(Number(file.id)))
    && (!viewportBound || thumbnailPriorities.has(Number(file.id))));
  const load = async (file: any) => {
    const editVersion = getActiveEditVersion(file);
    if (editVersion) {
      file.thumbnail = getThumbUrl(file.id, bustCache, thumbnailSize, Number(file.modified_at || 0), editVersion);
      file.rawThumbnailStale = false;
      checkedThumbnailFiles.add(Number(file.id));
      return;
    }
    // Explicit setting changes survive file-object replacement and album switches.
    const policyKey = Number(file.file_type) === 3 && rawThumbnailPolicyRevision > 0
      ? `${rawThumbnailPolicyRevision}:${libConfig._libraryId}:${file.id}` : '';
    const forceRegenerate = !!policyKey && !appliedRawThumbnailPolicies.has(policyKey);
    const cached = getCachedThumbnailDataUrl(file.id, thumbnailSize);
    if (!bustCache && !forceRegenerate && cached && checkedThumbnailFiles.has(Number(file.id))) {
      file.thumbnail = cached;
      file.rawThumbnailStale = false;
      return;
    }
    try {
      // group includes the refresh version, keeping forced refreshes independent.
      const batchGroup = forceRegenerate ? `${group}:raw-policy` : group;
      const key = `${batchGroup}:${file.id}:${file.modified_at || 0}`;
      checkedThumbnailFiles.add(Number(file.id));
      if (forceRegenerate) appliedRawThumbnailPolicies.add(policyKey);
      const thumb = await thumbnailScheduler.request(key, batchGroup, {
        file, requestId, thumbnailSize, viewportBound, forceRegenerate,
      });
      if (forceRegenerate && thumb === undefined) appliedRawThumbnailPolicies.delete(policyKey);
      if (!thumb || requestId !== currentThumbRequestId) return;
      if (thumb.error_code === 0) {
        file.thumbnail = getThumbnailDataUrl(thumb, thumbnailPlaceholder, bustCache, thumbnailSize, Number(file.modified_at || 0));
        file.rawThumbnailStale = false;
      } else if (thumb.error_code === 1) {
        file.rawThumbnailStale = false;
        file.thumbnail = thumbnailPlaceholder;
      }
    } catch (error) {
      if (forceRegenerate) appliedRawThumbnailPolicies.delete(policyKey);
      checkedThumbnailFiles.delete(Number(file.id));
      console.log('Error fetching thumbnail:', error);
    }
  };
  // Large explicit refreshes retain offscreen demand, but enqueue just one batch
  // at a time. Visible work can take priority before the next batch is submitted.
  const windowSize = viewportBound ? Math.max(1, candidates.length) : 4;
  for (let start = 0; start < candidates.length; start += windowSize) {
    if (requestId !== currentThumbRequestId) return;
    await Promise.all(candidates.slice(start, start + windowSize).map(load));
  }
}

// Open the image viewer window
async function openImageViewer(
  index: number,
  newViewer = false,
  syncFromFileListChange = false,
  options: { rightIndex?: number; forceSplitCount?: 2 | 4; files?: any[] } = {}
) {

  const webViewLabel = 'imageviewer';

  const isCompareRequest = Array.isArray(options.files);
  // Content refreshes are for the normal viewer only. Preserve an active
  // comparison session until the user explicitly opens a normal viewer again.
  if (!isCompareRequest && imageViewerSession.value.mode === 'compare' && !newViewer) return;

  if (isCompareRequest) {
    imageViewerSession.value = {
      mode: 'compare',
      files: options.files!,
    };
  } else {
    imageViewerSession.value = { mode: 'normal' };
  }

  const viewerFiles = isCompareRequest ? options.files! : activeFileList.value;
  const fileCount = viewerFiles.length;
  const isRealFile = (item: any) => !!item && !item.isPlaceholder && typeof item.id === 'number';
  const getRealFileAt = (targetIndex: number) => {
    if (targetIndex < 0 || targetIndex >= fileCount) return null;
    const file = viewerFiles[targetIndex];
    return isRealFile(file) ? file : null;
  };
  const getNextImageFilePath = (targetIndex: number) => {
    const file = getRealFileAt(targetIndex + 1);
    return file?.file_type === 1 ? file.file_path : '';
  };

  let leftIndex = index;
  let rightIndex = -1;

  if (syncFromFileListChange) {
    if (fileCount === 0) {
      leftIndex = -1;
      rightIndex = -1;
    } else if (fileCount === 1) {
      leftIndex = 0;
      rightIndex = 0;
    } else {
      leftIndex = 0;
      rightIndex = 1;
    }
  }
  if (typeof options.rightIndex === 'number') {
    rightIndex = options.rightIndex;
  }
  const compareSplitCount = options.forceSplitCount;
  const compareMode = typeof compareSplitCount === 'number';
  if (compareSplitCount) {
    if (rightIndex < 0 && fileCount > 0) {
      rightIndex = Math.min(leftIndex + 1, fileCount - 1);
    }
  }

  const leftFile = getRealFileAt(leftIndex);
  const rightFile = getRealFileAt(rightIndex);
  const leftFileId = leftFile ? leftFile.id : 0;
  const rightFileId = rightFile ? rightFile.id : 0;
  const leftNextFilePath = getNextImageFilePath(leftIndex);
  const rightNextFilePath = getNextImageFilePath(rightIndex);
  
  // create a new window if it doesn't exist
  let imageWindow = await WebviewWindow.getByLabel(webViewLabel);
  if (!imageWindow) {
    if (newViewer) {
      const forceSplitParam = compareSplitCount || 0;
      const compareModeParam = compareMode ? 1 : 0;
      imageWindow = new WebviewWindow(webViewLabel, {
        url: `/image-viewer?fileId=${leftFileId}&fileIndex=${leftIndex}&fileCount=${fileCount}&totalFileSize=${totalFileSize.value}&rightFileId=${rightFileId}&rightFileIndex=${rightIndex}&forceSplitCount=${forceSplitParam}&compareFileCount=${compareMode ? fileCount : 0}&compareMode=${compareModeParam}&nextFilePath=${encodeURIComponent(leftNextFilePath)}&rightNextFilePath=${encodeURIComponent(rightNextFilePath)}`,
        title: 'Image Viewer',
        width: 1200,
        height: 800,
        minWidth: 800,
        minHeight: 600,
        resizable: true,
        visible: false, // Start hidden, will show after mount
        transparent: true, // Prevent white flash on show (Tauri 2.x workaround)
        decorations: isMac,
        zoomHotkeysEnabled: true, // Windows WebView2: needed for touchpad pinch-to-zoom
        ...(isMac && {
          titleBarStyle: 'overlay',
          hiddenTitle: true,
          minimizable: true,
        }),
      });

      imageWindow.once('tauri://created', () => {
        isImageViewerWindowOpen.value = true;
        console.log('ImageViewer window created');
        videoRef.value?.pause();  // pause video playing in preview pane
      });

      imageWindow.once('tauri://destroyed', () => {
        isImageViewerWindowOpen.value = false;
      });

      imageWindow.once('tauri://error', (e) => {
        console.error('Error creating ImageViewer window:', e);
      });
    }
  } else {    // update the existing window
    isImageViewerWindowOpen.value = true;
    await imageWindow.emit('update-img', { 
      fileId: leftFileId, 
      fileIndex: leftIndex,   // selected file index
      fileCount: fileCount, // total files length
      nextFilePath: leftNextFilePath,
      pane: 'left',
      resetSplit: newViewer,
      compareMode: newViewer ? compareMode : undefined,
      compareFileCount: compareMode ? fileCount : undefined,
      forceSplitCount: compareSplitCount,
      // filePath: encodedFilePath, 
      // nextFilePath: nextEncodedFilePath,
    });

    if (syncFromFileListChange || rightIndex >= 0) {
      await imageWindow.emit('update-img', {
        fileId: rightFileId,
        fileIndex: rightIndex,
        fileCount: fileCount,
        nextFilePath: rightNextFilePath,
        pane: 'right',
      });
    }

    if (compareMode && compareSplitCount === 4) {
      const emitComparisonPane = async (pane: 'bottomLeft' | 'bottomRight', paneIndex: number) => {
        const paneFile = getRealFileAt(paneIndex);
        await imageWindow.emit('update-img', {
          fileId: paneFile?.id || 0,
          fileIndex: paneFile ? paneIndex : -1,
          fileCount,
          nextFilePath: paneFile ? getNextImageFilePath(paneIndex) : '',
          pane,
        });
      };
      await emitComparisonPane('bottomLeft', 2);
      // A three-image comparison intentionally leaves the fourth pane blank.
      await emitComparisonPane('bottomRight', 3);
    }

    if(newViewer) {
      imageWindow.show();
    }
    videoRef.value?.pause();  // pause video playing in preview pane
  }
}

// Push the main-window selection to an open (normal-mode) image viewer, reusing
// the existing update-img channel. Gated on isImageViewerWindowOpen so a
// selection change does no async window lookup when no viewer is open, and it
// re-checks the selection after the await so the latest index wins when the
// user navigates rapidly (out-of-order getByLabel resolutions cannot regress
// the viewer to a stale image).
async function syncSelectionToImageViewer(index: number) {
  if (!isImageViewerWindowOpen.value) return;
  if (imageViewerSession.value.mode !== 'normal') return;
  if (!isRealFileItem(fileList.value[index])) return;
  const imageWindow = await WebviewWindow.getByLabel('imageviewer');
  if (!imageWindow || selectedItemIndex.value !== index) return;
  const file = fileList.value[index];
  const next = fileList.value[index + 1];
  imageWindow.emit('update-img', {
    fileId: file.id,
    fileIndex: index,
    fileCount: fileList.value.length,
    nextFilePath: next && !next.isPlaceholder && next.file_type === 1 ? next.file_path : '',
    pane: 'left',
  });
}

let montageSaveAsContext: SaveAsContext | null = null;
let montageSourceFolder = '';

// selected images, including the ones not loaded in the view yet
async function getMontageImages() {
  return ((await getActionableSelectedItemsForAction()) || []).filter((item: any) => item.file_type !== 2);
}

let montageOpening = false;

async function openMontage() {
  if (!await requireCurrentOriginals()) return;
  // one montage at a time: bring the open one to the front
  if (montageOpening) return;
  const openWindow = await WebviewWindow.getByLabel('montage');
  if (openWindow) {
    await openWindow.unminimize();
    await openWindow.setFocus();
    return;
  }
  montageOpening = true;
  try {
    await createMontageWindow();
  } finally {
    montageOpening = false;
  }
}

async function createMontageWindow() {
  const images = await getMontageImages();
  const imageIds = images.map((item: any) => Number(item.id));
  if (imageIds.length < 2) {
    toast.warning(t('msgbox.montage.not_enough_photos'));
    return;
  }
  // the save dialog proposes the first photo's folder, like the image editor's "save as new"
  montageSaveAsContext = getCurrentSaveAsContext(images[0]);
  montageSourceFolder = getFolderPath(images[0].file_path);

  const parentWindow = getCurrentWebviewWindow();
  const [size, position, scaleFactor] = await Promise.all([
    parentWindow.innerSize(), parentWindow.outerPosition(), parentWindow.scaleFactor(),
  ]);
  const { width, height } = size.toLogical(scaleFactor);
  const { x, y } = position.toLogical(scaleFactor);

  const newWindow = new WebviewWindow('montage', {
    url: `/montage?fileIds=${imageIds.slice(0, MONTAGE_MAX_PHOTOS).join(',')}&libraryId=${encodeURIComponent(libConfig._libraryId)}&photoLimitExceeded=${imageIds.length > MONTAGE_MAX_PHOTOS ? 1 : 0}`,
    title: 'Montage',
    width,
    height,
    x,
    y,
    minWidth: 800,
    minHeight: 500,
    resizable: true,
    maximizable: false,
    visible: false,
    transparent: true,
    decorations: isMac,
    ...(isMac && {
      titleBarStyle: 'overlay',
      hiddenTitle: true,
      minimizable: false,
    }),
  });

  // wait until the window exists, so a second click finds it
  await new Promise<void>(resolve => {
    newWindow.once('tauri://created', () => {
      newWindow.show();
      resolve();
    });
    newWindow.once('tauri://error', () => resolve());
  });
}

async function openImageEditor(index: number) {
  const file = fileList.value[index];
  if (!file || ![1, 3].includes(Number(file.file_type)) || isPreviewOnlyDocument(file.file_path)) return;
  const fileId = Number(file.id || 0);
  if (fileId <= 0) return;
  const rawMode = Number(file.file_type) === 3
    ? getActivePreviewMediaRef()?.getRawPreviewMode?.(fileId)
    : undefined;
  if (rawMode !== 'pair' && !await requireOriginalFiles([file])) return;

  imageEditorSaveAsContexts.set(fileId, getCurrentSaveAsContext(file));

  const webViewLabel = 'imageeditor';
  const imageWindow = await WebviewWindow.getByLabel(webViewLabel);
  if (imageWindow) {
    await imageWindow.emit('update-file', { fileId, rawMode });
    imageWindow.show();
    imageWindow.setFocus();
    return;
  }

  const newWindow = new WebviewWindow(webViewLabel, {
    url: `/image-editor?fileId=${fileId}${rawMode ? `&rawMode=${rawMode}` : ''}`,
    title: 'Image Editor',
    width: 1100,
    height: 700,
    minWidth: 800,
    minHeight: 500,
    resizable: true,
    maximizable: false,
    visible: false,
    transparent: true,
    decorations: isMac,
    ...(isMac && {
      titleBarStyle: 'overlay',
      hiddenTitle: true,
      minimizable: false,
    }),
  });
}

const printImageView = ref<InstanceType<typeof PrintImage> | null>(null);

async function printImage(index: number) {
  const selectedFile = fileList.value[index];
  if (!selectedFile?.file_path || !await requireOriginalFiles([selectedFile])) return;

  if (await isCloudOnlyFile(selectedFile.file_path)) {
    toast.warning(t('offline.requires_original'));
    return;
  }

  const fileId = Number(selectedFile.id || 0);
  const fileType = Number(selectedFile.file_type || 1);

  try {
    const editVersion = getActiveEditVersion(selectedFile);
    const source = editVersion || shouldUseBackendPreview(selectedFile.file_path, fileType)
      ? getPreviewUrl(
        fileId,
        selectedFile.file_path,
        false,
        Number(selectedFile.modified_at || 0),
        false, undefined, editVersion,
      )
      : getAssetSrc(selectedFile.file_path, Number(selectedFile.modified_at || 0));
    await printImageView.value?.print(editVersion ? `${source}${source.includes('?') ? '&' : '?'}rawFullSize=true` : source);
  } catch (error) {
    console.error('Failed to prepare image for printing:', error);
  }
}

/// Dragging the film strip view splitter
// function startDraggingfilmStripView(event: MouseEvent) {
//   isDraggingFilmStripView.value = true;
//   document.addEventListener('mousemove', handleMouseMove);
//   document.addEventListener('mouseup', stopDragging);
// }

/// Dragging the info panel splitter
function startDraggingInfoPanelSplitter(event: MouseEvent) {
  isDraggingInfoPanel.value = true;
  rightPanelDragStartX.value = event.clientX;
  rightPanelDragStartWidth.value = Number(config.rightPanel.width || 360);
  document.addEventListener('mousemove', handleMouseMove);
  document.addEventListener('mouseup', stopDragging);
}

/// handle mouse move event
function handleMouseMove(event: MouseEvent) {
  if (isDraggingInfoPanel.value) {
    const deltaX = rightPanelDragStartX.value - event.clientX;
    const newWidth = rightPanelDragStartWidth.value + deltaX;
    config.rightPanel.width = clampRightPanelWidth(newWidth);
  }
}

function stopDragging() {
  // isDraggingFilmStripView.value = false;
  isDraggingInfoPanel.value = false;
  rightPanelDragStartX.value = 0;
  rightPanelDragStartWidth.value = 0;
  document.removeEventListener('mousemove', handleMouseMove);
  document.removeEventListener('mouseup', stopDragging);
}

const emit = defineEmits<{ startupReady: [] }>();
let startupReadyEmitted = false;
watch([contentReady, showWelcomeContent], ([ready, welcome]) => {
  if (startupReadyEmitted || (!ready && !welcome)) return;
  startupReadyEmitted = true;
  void nextTick(() => requestAnimationFrame(() => requestAnimationFrame(() => emit('startupReady'))));
}, { immediate: true });

defineExpose({
  focusContent: activateContentPane,
  refreshCenteredGridLayout: refreshGridLayoutPreservingScroll,
  selectAll: selectAllInCurrentList,
});

let browserBaselineRequest = 0;
watch(() => [browserFilterOpen.value, JSON.stringify(browserFilters), JSON.stringify(currentQueryParams.value), JSON.stringify(currentSmartQueryParams.value), currentCollectionId.value, currentQuerySource.value, isLoading.value, totalFileCount.value, searchBrowserFilterBaseline.value], async () => {
  const request = ++browserBaselineRequest;
  browserFilterBaseline.value = null;
  browserFilterMatched.value = null;
  if (!browserFilterOpen.value || isLoading.value) return;
  // Query both counts from the same scope, never use the grid's transient zero
  // or filtered count as the unfiltered denominator after a failed request.
  if (currentQuerySource.value === 'search') {
    browserFilterMatched.value = totalFileCount.value;
    // Unified search captures the merged text+visual count before applying
    // browser predicates, so it can provide a real denominator.
    browserFilterBaseline.value = searchBrowserFilterBaseline.value;
    return;
  }
  const source = currentQuerySource.value;
  const collectionId = currentCollectionId.value;
  const params = { ...(source === 'smart' ? currentSmartQueryParams.value : currentQueryParams.value),
    browserFilters: { ...browserFilters } };
  // Keep the original folder/query predicates, but explicitly remove every
  // Filter-panel predicate, including file type and selected tag IDs.
  const base = { ...params, searchFileType: 0, fileType: 0, favoritesOnly: false,
    browserFilters: { favorite: -1, rating: -1, culling: -1, tags: -1,
      ratingOp: 'gte' } };
  const count = (query: any) => source === 'smart' ? getSmartQueryCountAndSum(query)
    : source === 'collection' && collectionId ? getCollectionCountAndSum(collectionId, query)
    : getQueryCountAndSum(query);
  const [matched, total] = await Promise.all([count(params), count(base)]);
  if (request !== browserBaselineRequest || !matched || !total) return;
  browserFilterMatched.value = Number(matched[0]);
  browserFilterBaseline.value = Number(total[0]);
}, { immediate: true });
</script>

<style scoped>
.selection-bar-enter-active,
.selection-bar-leave-active {
  transition: opacity 0.2s ease-out, transform 0.2s ease-out;
}

.selection-bar-enter-from,
.selection-bar-leave-to {
  opacity: 0;
  transform: translateY(4px);
}

.selection-bar-leave-active {
  pointer-events: none;
}

@media (prefers-reduced-motion: reduce) {
  .selection-bar-enter-active,
  .selection-bar-leave-active { transition: none; }
}

.drop-overlay {
  position: absolute;
  inset: 0;
  z-index: 100;
  display: flex;
  align-items: center;
  justify-content: center;
  background: rgba(59, 130, 246, 0.12);
  border: 3px dashed rgba(59, 130, 246, 0.5);
  border-radius: 8px;
  pointer-events: none;
  backdrop-filter: blur(2px);
}

.drop-overlay-content {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 12px;
  color: rgba(59, 130, 246, 0.9);
  font-size: 1.1rem;
  font-weight: 500;
}
</style>
