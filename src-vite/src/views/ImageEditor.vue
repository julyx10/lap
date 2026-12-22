<template>

  <div class="w-screen h-screen flex flex-col overflow-hidden bg-base-300 text-base-content/70">
    <!-- Title Bar -->
    <TitleBar
      v-if="showDesktopTitleBar"
      :titlebar="editorTitle"
      :resizable="false"
      viewName="ImageEditor"
      class="shrink-0 z-50"
    />
    <div
      v-else
      class="h-10 shrink-0 flex items-center justify-center px-20 select-none"
      data-tauri-drag-region
    >
      <div class="min-w-0 max-w-full text-center text-sm font-medium text-base-content/70 truncate" data-tauri-drag-region>
        {{ editorTitle }}
      </div>
    </div>

    <!-- Main Content -->
    <div v-if="fileInfo" class="flex-1 flex gap-3 p-3 min-h-0 select-none">
      <!-- Left: Image Preview -->
      <div class="flex-1 min-w-0 flex flex-col items-center justify-center gap-2">
        <div
          ref="containerRef"
          class="relative w-full flex-1 rounded-box overflow-hidden border border-base-content/5 bg-base-300/30 cursor-default"
          @pointerdown="handlePreviewPointerDown"
          @pointerup="handlePreviewPointerUp"
          @pointerleave="handlePreviewPointerUp"
          @pointercancel="handlePreviewPointerUp"
        >
            <transition name="fade">
              <div v-if="isProcessing" class="absolute inset-0 z-50 flex items-center justify-center bg-base-100/55 backdrop-blur-sm">
                <span class="loading loading-dots text-primary"></span>
              </div>
            </transition>

            <p v-if="originalUnavailable" class="p-4 text-sm text-base-content/70">{{ t('offline.requires_original') }}</p>
            <template v-else-if="imageSrc">
              <figure
                v-if="imageReady && showDiffPreview && canShowDiffPreview"
                class="diff absolute inset-0 z-20 h-full w-full"
                tabindex="0"
              >
                <div class="diff-item-1 relative h-full w-full">
                  <img
                    :src="imageSrc"
                    :style="originalImageStyle"
                    class="block"
                    draggable="false"
                  />
                </div>
                <div class="diff-item-2 relative h-full w-full">
                  <img
                    :src="imageSrc"
                    :style="adjustedImageStyle"
                    class="block"
                    draggable="false"
                  />
                </div>
                <div class="diff-resizer"></div>
              </figure>

              <div
                v-for="badge in previewOverlayBadges"
                :key="badge.key"
                :class="['pointer-events-none absolute z-50 rounded-box bg-base-100/80 px-2 py-1 text-xs font-medium uppercase tracking-wide text-base-content/70', badge.pos]"
              >
                {{ badge.text }}
              </div>

              <img
                ref="imageRef"
                :src="imageSrc"
                :style="imageStyle"
                :class="['block', imageReady && !(showDiffPreview && canShowDiffPreview) ? 'opacity-100' : 'opacity-0 pointer-events-none']"
                draggable="false"
                @load="onImageLoad"
              />
            </template>

            <div v-if="imageReady && (cropStatus === 1 || cropApplied)"
              :class="[
                cropStatus === 1 ? 'crop-box-active' : 'crop-box-done',
                isResizing ? 'no-transition' : '',
                cropStatus === 1
                  ? (
                    cropBoxFixed
                      ? (isDragging ? 'cursor-grabbing no-transition' : 'cursor-grab')
                      : (isDragging ? 'cursor-move no-transition' : 'cursor-move')
                  )
                  : ''
              ]"
              :style="[
                cropBoxStyle,
                activeEditorTab === 'adjust' ? { pointerEvents: 'none', zIndex: 30 } : { zIndex: 40 }
              ]"
              @mousedown="cropStatus===1 ? startDrag('move', $event) : null"
              @dblclick="clickDoCrop"
            >
              <template v-if="cropStatus===1 && (isDragging || isRotating)">
                <div v-if="isDragging" class="crop-dimensions-display text-xs">
                  {{ crop.width }} x {{ crop.height }}
                </div>
                <div class="grid-lines">
                  <div class="grid-line-h grid-line-h-1"></div>
                  <div class="grid-line-h grid-line-h-2"></div>
                  <div class="grid-line-v grid-line-v-1"></div>
                  <div class="grid-line-v grid-line-v-2"></div>
                </div>
              </template>
              <template v-if="cropStatus===1 && !cropBoxFixed">
                <div class="drag-handle top-left" @mousedown.stop="startDrag('top-left', $event)"></div>
                <div class="drag-handle top" @mousedown.stop="startDrag('top', $event)"></div>
                <div class="drag-handle top-right" @mousedown.stop="startDrag('top-right', $event)"></div>
                <div class="drag-handle left" @mousedown.stop="startDrag('left', $event)"></div>
                <div class="drag-handle right" @mousedown.stop="startDrag('right', $event)"></div>
                <div class="drag-handle bottom-left" @mousedown.stop="startDrag('bottom-left', $event)"></div>
                <div class="drag-handle bottom" @mousedown.stop="startDrag('bottom', $event)"></div>
                <div class="drag-handle bottom-right" @mousedown.stop="startDrag('bottom-right', $event)"></div>
              </template>
            </div>
        </div>

        <!-- straighten angle + crop confirm/cancel -->
        <div
          v-if="cropStatus === 1"
          class="w-full max-w-xl shrink-0 flex items-center gap-3 px-4"
        >
          <div
            class="flex items-center gap-3 flex-1 min-w-0"
            @pointerdown="isRotating = true"
            @pointerup="isRotating = false"
            @pointercancel="isRotating = false"
          >
            <AngleSlider
              v-model="cropAngleModel"
              :min="-45"
              :max="45"
              :step="1"
              :aria-label="$t('msgbox.image_editor.angle')"
              class="flex-1 min-w-0"
            />
          </div>

          <div class="flex items-center gap-1 shrink-0 translate-y-2.5">
            <TButton
              buttonSize="small"
              :icon="IconClose"
              :tooltip="$t('msgbox.image_editor.cancel_crop')"
              @click="clickCancelCrop"
            />
            <TButton
              buttonSize="small"
              :icon="IconOk"
              :selected="true"
              :tooltip="$t('msgbox.image_editor.confirm_crop')"
              @click="clickDoCrop"
            />
          </div>
        </div>

      </div>

      <div
        class="w-[320px] flex flex-col gap-3 overflow-y-auto"
        :class="isProcessing ? 'pointer-events-none opacity-60' : ''"
      >
        <div class="sticky top-0 z-10 bg-base-300 pb-1">
          <div role="tablist" class="mx-2 flex gap-6 border-b border-base-content/10 select-none" :aria-label="$t('msgbox.image_editor.title')">
            <button
              v-for="tab in [
                { value: 'edit', label: $t('msgbox.image_editor.tab_edit') },
                { value: 'adjust', label: $t('msgbox.image_editor.tab_adjust') },
              ]"
              :key="tab.value"
              type="button"
              role="tab"
              class="-mb-px cursor-pointer border-b-2 pb-2 text-sm transition-colors"
              :class="[
                activeEditorTab === tab.value
                  ? 'border-primary text-base-content'
                  : 'border-transparent text-base-content/50 hover:text-base-content/70',
                cropStatus === 1 || isProcessing ? 'opacity-50 cursor-default' : '',
              ]"
              :aria-selected="activeEditorTab === tab.value"
              :disabled="cropStatus === 1 || isProcessing"
              @click="setActiveEditorTab(tab.value as 'edit' | 'adjust')"
            >{{ tab.label }}</button>
          </div>
        </div>

        <template v-if="activeEditorTab === 'edit'">
        <section class="ui-section">
          <div class="ui-section-header justify-between">
            <div >{{ $t('msgbox.image_editor.transform') }}</div>
            <TButton
              buttonSize="small"
              :icon="IconRestore"
              :disabled="cropStatus === 1 || !hasEditImageChanges || cropApplied"
              :tooltip="$t('msgbox.image_editor.reset')"
              @click="clickRestoreAll"
            />
          </div>

          <div class="flex gap-3">
            <TButton
              :icon="IconRotateLeft"
              :disabled="cropStatus === 1 || cropApplied"
              :tooltip="$t('msgbox.image_editor.rotate_left')"
              @click="clickRotate(-90)"
            />
            <TButton
              :icon="IconRotateRight"
              :disabled="cropStatus === 1 || cropApplied"
              :tooltip="$t('msgbox.image_editor.rotate_right')"
              @click="clickRotate(90)"
            />
            <TButton
              :icon="IconFlipHorizontal"
              :disabled="cropStatus === 1 || cropApplied"
              :tooltip="$t('msgbox.image_editor.flip_horizontal')"
              @click="clickFlipX"
            />
            <TButton
              :icon="IconFlipVertical"
              :disabled="cropStatus === 1 || cropApplied"
              :tooltip="$t('msgbox.image_editor.flip_vertical')"
              @click="clickFlipY"
            />
          </div>
        </section>

        <section class="ui-section">
          <div class="ui-section-header justify-between">
            <div >{{ $t('msgbox.image_editor.crop') }}</div>
            <TButton
              buttonSize="small"
              :icon="IconRestore"
              :disabled="cropStatus === 0 && !cropApplied"
              :tooltip="$t('msgbox.image_editor.reset')"
              @click="clearCrop"
            />
          </div>

          <div v-if="cropStatus === 0" class="flex items-center gap-2">
            <TButton
              :icon="IconCrop"
              :selected="cropApplied"
              :tooltip="cropApplied ? $t('msgbox.image_editor.restore') : $t('msgbox.image_editor.crop')"
              @click="toggleCropMode"
            />
            <div class="text-xs leading-5 text-base-content/50">
              {{ cropApplied ? $t('msgbox.image_editor.crop_applied_hint') : $t('msgbox.image_editor.crop_hint') }}
            </div>
          </div>

          <div v-else class="space-y-3">
            <div class="flex items-center gap-1">
              <select v-model="config.imageEditor.cropShape" class="select select-bordered select-sm flex-1 min-w-0" :disabled="cropBoxFixed" @change="onChangeCropShape">
                <option v-for="option in cropShapeOptions" :key="option.value" :value="option.value">{{ option.label }}</option>
              </select>

              <TButton
                buttonSize="small"
                :icon="IconCropLandscape"
                :disabled="cropBoxFixed"
                :tooltip="isPortrait ? $t('msgbox.image_editor.crop_shape_portrait') : $t('msgbox.image_editor.crop_shape_landscape')"
                :iconStyle="{ transform: `rotate(${isPortrait ? 90 : 0}deg)` }"
                @click="togglePortraitAndLandscape"
              />

              <TButton
                buttonSize="small"
                :icon="cropBoxFixed ? IconZoomOut : IconZoomIn"
                :tooltip="cropBoxFixed ? $t('msgbox.image_editor.zoom') : $t('msgbox.image_editor.zoom')"
                @click="toggleCropBoxFixed"
              />
            </div>
          </div>
        </section>

        <section class="ui-section">
          <div class="ui-section-header justify-between">
            <div >{{ $t('msgbox.image_editor.resize') }}</div>
            <TButton
              buttonSize="small"
              :icon="IconRestore"
              :disabled="cropStatus === 1 || !hasResizeChanges"
              :tooltip="$t('msgbox.image_editor.reset')"
              @click="resetResize"
            />
          </div>

          <div class="grid grid-cols-[1fr_auto_1fr] items-end gap-1">
            <div class="form-control w-full">
              <label class="label py-1">
                <span class="label-text text-xs font-medium text-base-content/70">{{ $t('msgbox.image_editor.width') }}</span>
              </label>
              <input
                v-model="resizeWidthInput"
                type="number"
                min="1"
                :max="maxResizeWidth"
                step="1"
                inputmode="numeric"
                class="input input-bordered input-sm w-full"
                :disabled="cropStatus === 1"
                @input="handleResizeWidthInput"
              />
            </div>

            <div class="pb-0.5">
              <TButton
                buttonSize="small"
                :icon="keepAspectRatio ? IconLink : IconLinkOff"
                :disabled="cropStatus === 1"
                :tooltip="$t('msgbox.image_editor.keep_aspect_ratio')"
                @click="keepAspectRatio = !keepAspectRatio"
              />
            </div>

            <div class="form-control w-full">
              <label class="label py-1">
                <span class="label-text text-xs font-medium text-base-content/70">{{ $t('msgbox.image_editor.height') }}</span>
              </label>
              <input
                v-model="resizeHeightInput"
                type="number"
                min="1"
                :max="maxResizeHeight"
                step="1"
                inputmode="numeric"
                class="input input-bordered input-sm w-full"
                :disabled="cropStatus === 1"
                @input="handleResizeHeightInput"
              />
            </div>
          </div>

          <div class="form-control w-28">
            <label class="label py-1">
              <span class="label-text text-xs font-medium text-base-content/70">{{ $t('msgbox.image_editor.percentage') }}</span>
            </label>
            <div class="relative">
              <input
                v-model="resizePercentageInput"
                type="number"
                min="1"
                max="100"
                step="0.1"
                inputmode="decimal"
                class="input input-bordered input-sm w-full pr-3"
                :disabled="cropStatus === 1"
                @input="handleResizePercentageInput"
              />
              <span class="pointer-events-none absolute inset-y-0 right-4 flex items-center text-base-content/50">%</span>
            </div>
          </div>
        </section>
        </template>

        <template v-else>
        <section class="ui-section">
          <div class="ui-section-header justify-between">
            <div >{{ $t('msgbox.image_editor.histogram') }}</div>
          </div>

          <ImageHistogram
            ref="histogramRef"
            :source="histogramSource"
            :adjustments="histogramAdjustments"
            :crop="histogramCrop"
            :rotate="rotate"
            :flip-horizontal="isFlippedX"
            :flip-vertical="isFlippedY"
            :apply-adjustments="true"
          />
        </section>

        <section class="ui-section">
          <div class="ui-section-header justify-between">
            <span >{{ $t('msgbox.image_editor.presets.title') }}</span>
            <div class="flex items-center gap-1">
              <TButton
                buttonSize="small"
                :icon="IconSplitOn"
                :selected="showDiffPreview && canShowDiffPreview"
                :disabled="!hasAdjustmentChanges"
                :tooltip="$t('msgbox.image_editor.compare_view')"
                @click="toggleDiffPreview"
              />
              <TButton
                buttonSize="small"
                :icon="IconRestore"
                :disabled="!hasAdjustmentChanges"
                :tooltip="$t('msgbox.image_editor.reset')"
                @click.stop="resetAdjustments"
              />
            </div>
          </div>

          <div class="grid grid-cols-4 gap-1">
            <div
              v-for="option in presetOptions"
              :key="option.value"
              class="group min-w-0 cursor-pointer"
              @click="selectedPreset = option.value"
            >
              <div
                :class="[
                  'aspect-4/3 rounded-box border-2 transition-all duration-200 flex items-center justify-center overflow-hidden relative',
                  selectedPreset === option.value ? 'border-primary ring-2 ring-primary/20' : 'border-base-content/5 hover:border-base-content/20',
                ]"
              >
                <div class="w-full h-full bg-base-300 flex items-center justify-center overflow-hidden rounded-[inherit]">
                  <img
                    v-if="fileInfo.thumbnail"
                    :src="fileInfo.thumbnail"
                    class="w-full h-full rounded-box object-cover pointer-events-none"
                    :style="{ filter: presetThumbnailFilter(option.value) }"
                  />
                  <IconPalette v-else class="w-4 h-4 text-base-content/30" />
                </div>
              </div>
              <div
                class="mt-1 text-xs text-center truncate font-medium transition-colors uppercase tracking-tight"
                :class="selectedPreset === option.value ? 'text-primary' : 'text-base-content/70 group-hover:text-base-content'"
              >
                {{ option.label }}
              </div>
            </div>
          </div>
        </section>

        <section class="ui-section">
          <div class="ui-section-header justify-between">
            <span >{{ $t('msgbox.image_editor.adjustments') }}</span>
            <TButton
              buttonSize="small"
              :icon="IconRestore"
              :disabled="!hasAdjustmentChanges"
              :tooltip="$t('msgbox.image_editor.reset')"
              @click.stop="resetAdjustments"
            />
          </div>

          <div class="space-y-4 overflow-hidden">
            <template v-for="(group, groupIndex) in adjustmentSliderGroups" :key="groupIndex">
              <div v-if="groupIndex > 0" class="h-px bg-base-content/5 mx-1"></div>
              <div class="space-y-3">
                <div v-for="adj in group" :key="adj.key" class="grid grid-cols-[80px_minmax(0,1fr)] gap-x-4 items-center">
                  <div class="font-medium text-base-content/70 tracking-wide text-xs">{{ adj.label }}</div>
                  <div class="flex items-center gap-2 pr-2 min-w-0">
                    <SliderInput v-model="adj.model.value" :min="adj.min" :max="adj.max" :step="adj.step" class="flex-1 min-w-0 w-full" />
                    <span class="text-xs font-mono text-base-content/70 w-8 text-right shrink-0">{{ adj.valueDisplay }}</span>
                  </div>
                </div>
              </div>
            </template>
          </div>
        </section>
        </template>
      </div>
    </div>

    <!-- Bottom Bar -->
    <div v-if="fileInfo" class="h-14 shrink-0 flex items-center justify-end px-4 gap-2">
      <button
        v-if="versionState?.state.activeVersionId"
        class="btn btn-ghost btn-sm mr-auto"
        :disabled="isProcessing || cropStatus === 1"
        @click="revertToOriginal"
      >{{ $t('msgbox.image_editor.revert_original') }}</button>
      <button
        class="px-4 py-1 rounded-box hover:bg-base-100 hover:text-base-content cursor-pointer text-sm mr-4"
        @click="clickCancel"
      >{{ $t('msgbox.image_editor.cancel') }}</button>

      <template v-if="effectiveSaveAsNew">
        <select v-model="combinedFormatKey" class="select select-bordered select-xs" :disabled="cropStatus===1">
          <option v-for="option in combinedFormatOptions" :key="option.value" :value="option.value">{{ option.label }}</option>
        </select>
      </template>

        <div class="join">
          <button
            class="btn btn-sm btn-primary join-item px-4"
            :disabled="cropStatus === 1 || isProcessing || (!effectiveSaveAsNew && !versionState)"
            @click="clickSave"
          >{{ effectiveSaveAsNew ? $t('msgbox.image_editor.save_as_new') : $t('msgbox.image_editor.save') }}</button>
          <div class="dropdown dropdown-top dropdown-end">
            <button
              tabindex="0"
              class="btn btn-sm btn-primary join-item border-l border-primary-content/20 px-1.5"
            :disabled="isProcessing || cropStatus === 1"
            >
              <IconArrowDown class="w-3 h-3" />
            </button>
            <ul tabindex="0" class="dropdown-content menu ui-popover mb-1 p-1 text-sm w-32">
              <li>
                <a :class="config.imageEditor.saveAs === 0 ? 'active' : ''"
                   @click="config.imageEditor.saveAs = 0; closeSaveDropdown()">
                  {{ $t('msgbox.image_editor.save') }}
                </a>
              </li>
              <li>
                <a :class="config.imageEditor.saveAs === 1 ? 'active' : ''"
                   @click="config.imageEditor.saveAs = 1; closeSaveDropdown()">
                  {{ $t('msgbox.image_editor.save_as_new') }}
                </a>
              </li>
            </ul>
          </div>
        </div>
    </div>
  </div>

  <MessageBox v-if="versionError"
    :title="$t('msgbox.image_editor.title')"
    :message="versionError"
    :OkText="$t('msgbox.ok')"
    @ok="versionError = ''"
    @cancel="versionError = ''"
  />
  <MessageBox v-if="pendingDiscard"
    :title="$t('msgbox.image_editor.discard_changes')"
    :message="$t('msgbox.image_editor.discard_changes_confirm')"
    :warningOk="true"
    :OkText="$t('msgbox.ok')"
    :cancelText="$t('msgbox.cancel')"
    @ok="confirmDiscard"
    @cancel="pendingDiscard = null"
  />

</template>

<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted, nextTick, watch, type CSSProperties } from 'vue';
import { useRouter } from 'vue-router';
import { useUIStore } from '@/stores/uiStore';
import { useI18n } from 'vue-i18n';
import { config, libConfig } from '@/common/config';
import { isWin, isLinux, SCALE_VALUES, getFolderPath, formatSelectionTitle, getFullPath, combineFileName, getSelectOptions, getAssetSrc, getPreviewUrl, getThumbUrl, shouldUseBackendPreview } from '@/common/utils';
import { getRawDisplayOptions, type RawDisplayOptions } from '@/common/rawDisplay';
import { editImage, checkFileExists, getFileInfo, isCloudOnlyFile } from '@/common/api';
import { getMaxInscribedRect, clampCenterInRotatedRect, maxResizeT } from '@/common/geometry';
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';
import { emit as tauriEmit, listen } from '@tauri-apps/api/event';
import { invoke } from '@tauri-apps/api/core';

watch(() => config.imageEditor, (preferences) => {
  void tauriEmit('image-editor-config-changed', JSON.parse(JSON.stringify(preferences)));
}, { deep: true });

import TitleBar from '@/components/TitleBar.vue';
import MessageBox from '@/components/MessageBox.vue';
import TButton from '@/components/TButton.vue';
import SliderInput from '@/components/SliderInput.vue';
import AngleSlider from '@/components/AngleSlider.vue';
import ImageHistogram from '@/components/ImageHistogram.vue';

import {
  IconCrop,
  IconCropLandscape,
  IconZoomIn,
  IconZoomOut,
  IconRotateLeft,
  IconRotateRight,
  IconFlipVertical,
  IconFlipHorizontal,
  IconClose,
  IconOk,
  IconRestore,
  IconLink,
  IconLinkOff,
  IconArrowDown,
  IconPalette,
  IconSplitOn,
} from '@/common/icons';

const router = useRouter();
const fileInfo = ref<any>(null);
const initialImageSrc = ref('');
type EditVersion = { id: string; number: number; createdAt: string; adjustments: ReturnType<typeof setEditParams> };
type VersionState = {
  state: { activeVersionId: string | null; versions: EditVersion[] };
  revision: string;
  sourceRevision: string;
  warning?: string;
};
const versionState = ref<VersionState | null>(null);
const versionError = ref('');
let pendingVersion: EditVersion | null | undefined;
const pendingDiscard = ref<(() => void) | null>(null);
let savedControlState = '';
let editingRawOptions: RawDisplayOptions | undefined;
const editorTargetId = ref(0);
let editorRawMode: unknown;
let editorFileRequest = 0;

const { locale, messages, t } = useI18n();
const localeMsg = computed(() => messages.value[locale.value] as any);

const uiStore = useUIStore();
const appWindow = getCurrentWebviewWindow();
const showDesktopTitleBar = isWin || isLinux;
const editorTitle = computed(() =>
  formatSelectionTitle(t('msgbox.image_editor.title'), t, fileInfo.value?.name ? 1 : 0, fileInfo.value?.name, 32),
);

function sendToParent(payload: Record<string, any>) {
  if (payload.type === 'success') allowClose = true;
  void tauriEmit('message-from-image-editor', payload).catch((error) => {
    console.error('Failed to notify parent from image editor:', error);
  });
}

let allowClose = false;
let unlistenCloseRequested: (() => void) | null = null;

async function closeEditorWindow() {
  allowClose = true;
  try {
    await appWindow.close();
  } catch (error) {
    try {
      await appWindow.destroy();
    } catch (destroyError) {
      console.error('Failed to close image editor window:', error, destroyError);
    }
    return;
  }

  await new Promise(resolve => window.setTimeout(resolve, 100));
  try {
    if (await appWindow.isVisible()) {
      await appWindow.destroy();
    }
  } catch {
    // The window is already closed.
  }
}

async function loadFileInfo(fileId: number, rawMode?: unknown) {
  const request = ++editorFileRequest;
  try {
    imageReady.value = false;
    const target = await getFileInfo(fileId);
    if (target) {
      const pairId = Number(target.live_photo_video_id || 0);
      const companion = rawMode === 'pair' && Number(target.file_type) === 3
        && target.media_subtype === 'raw_jpeg_pair' && pairId > 0
        ? await getFileInfo(pairId)
        : null;
      if (request !== editorFileRequest) return false;
      const file = companion?.file_path && Number(companion.file_type) === 1 ? companion : target;
      editorTargetId.value = fileId;
      editorRawMode = rawMode;
      file.thumbnail = getThumbUrl(file.id);
      editingRawOptions = Number(file.file_type) === 3
        ? { ...getRawDisplayOptions(), preferPair: false }
        : undefined;
      if (editingRawOptions && (rawMode === 'embedded' || rawMode === 'rendered' || rawMode === 'brightened')) {
        editingRawOptions.mode = rawMode === 'embedded' ? 'embedded' : 'rendered';
        editingRawOptions.autoBright = rawMode === 'brightened';
      }
      allowClose = false;
      versionState.value = null;
      pendingVersion = undefined;
      savedControlState = '';
      try {
        const versions = await invoke<VersionState>('load_image_versions', {
          libraryId: libConfig._libraryId, fileId: file.id,
        });
        if (request !== editorFileRequest) return false;
        versionState.value = versions;
        pendingVersion = versions.state.versions.find(version => version.id === versions.state.activeVersionId);
        if (pendingVersion?.adjustments.rawDisplayOptions) {
          editingRawOptions = { ...pendingVersion.adjustments.rawDisplayOptions };
        }
      } catch (error) {
        if (request !== editorFileRequest) return false;
        versionError.value = String(error);
      }
      newFileName.value = file.name?.substring(0, file.name.lastIndexOf('.')) || file.name || '';
      const src = getPreviewUrl(
        file.id,
        file.file_path,
        false,
        Number(file.modified_at || 0),
        true,
        editingRawOptions,
      );
      initialImageSrc.value = typeof src === 'string' ? src : '';
      fileInfo.value = file;
      return true;
    }
  } catch {
    if (request === editorFileRequest) await closeEditorWindow();
  }
  return false;
}

const isLoadingImage = ref(true);
const isSaving = ref(false);
const isProcessing = computed(() => isLoadingImage.value || isSaving.value);
const imageReady = ref(false);
const activeEditorTab = ref<'edit' | 'adjust'>('edit');

const containerRef = ref<HTMLElement | null>(null);
const containerRect = ref<DOMRect | null>(null);
const containerBounds = ref({ top: 0, left: 0, width: 0, height: 0 });
const containerPadding = 5;

const imageRef = ref<HTMLImageElement | null>(null);
const imageRect = ref<DOMRect | null>(null);
const imageRectOriginal = ref<DOMRect | null>(null);
const imageSrc = ref('');
const originalUnavailable = ref(false);
const imageWidth = ref(0);
const imageHeight = ref(0);
const isRawFile = computed(() => Number(fileInfo.value?.file_type || 0) === 3);
const normalizeRotate = (value: number) => {
  const normalized = Number(value || 0) % 360;
  return normalized < 0 ? normalized + 360 : normalized;
};
const initialDisplayRotate = computed(() => normalizeRotate(Number(fileInfo.value?.rotate || 0)));
const isPortraitForRotation = (width: number, height: number, rotation: number) => {
  const normalized = normalizeRotate(rotation);
  return normalized % 180 !== 0 ? width > height : height > width;
};
const usesBackendPreview = computed(() =>
  shouldUseBackendPreview(
    fileInfo.value?.name || fileInfo.value?.file_path || '',
    Number(fileInfo.value?.file_type || 0)
  )
);

const enableTransition = ref(false);
const position = ref({ left: 0, top: 0 });
const isFlippedX = ref(false);
const isFlippedY = ref(false);
const scale = ref(1);
const rotate = ref(0);
const showDiffPreview = ref(false);
const showOriginalWhilePressed = ref(false);
const brightness = ref(0);
const contrast = ref(0);
const saturation = ref(100);
const hue = ref(0);
const blur = ref(0);
const selectedFilter = ref('');
const selectedPreset = ref('natural');
const autoPresetValues = ref<AdjustmentValues | null>(null);
let isApplyingPreset = false;
let skipNextCustomPresetLoad = false;
let autoPresetRequestId = 0;

let containerResizeObserver: ResizeObserver | null = null;
let unlistenUpdateFile: (() => void) | null = null;
const isResizing = ref(false);
type AdjustmentValues = {
  brightness: number;
  contrast: number;
  saturation: number;
  hue: number;
  blur: number;
  filter: string;
};

const histogramRef = ref<InstanceType<typeof ImageHistogram> | null>(null);
const histogramSource = computed(() => imageSrc.value || '');
const histogramCrop = computed(() => (
  cropApplied.value && crop.value.width > 0 && crop.value.height > 0
    ? {
      x: crop.value.left,
      y: crop.value.top,
      width: crop.value.width,
      height: crop.value.height,
    }
    : null
));
const histogramAdjustments = computed<AdjustmentValues>(() => ({
  brightness: brightness.value,
  contrast: contrast.value,
  saturation: saturation.value,
  hue: hue.value,
  blur: blur.value,
  filter: selectedFilter.value,
}));

function buildAdjustmentFilter(values: AdjustmentValues) {
  return `
    brightness(${100 + values.brightness}%)
    contrast(${100 + values.contrast}%)
    blur(${values.blur}px)
    hue-rotate(${values.hue}deg)
    saturate(${values.saturation}%)
    ${values.filter === 'grayscale' ? 'grayscale(100%)' : ''}
    ${values.filter === 'sepia' ? 'sepia(100%)' : ''}
    ${values.filter === 'invert' ? 'invert(100%)' : ''}
  `;
}

const imageStyle = computed((): CSSProperties => ({
  display: 'block',
  width: `${imageWidth.value}px`,
  height: `${imageHeight.value}px`,
  maxWidth: 'none',
  maxHeight: 'none',
  position: 'absolute',
  filter: showOriginalWhilePressed.value ? 'none' : adjustmentFilter.value,
  transform: `
    translate(${position.value.left}px, ${position.value.top}px)
    rotate(${displayRotate.value}deg)
    scaleX(${isFlippedX.value ? -1 : 1})
    scaleY(${isFlippedY.value ? -1 : 1})
    scale(${scale.value})
  `,
  transition: enableTransition.value ? 'transform 0.3s ease' : 'none',
  backfaceVisibility: 'hidden',
  willChange: 'transform, filter',
}));
const originalImageStyle = computed((): CSSProperties => ({
  ...imageStyle.value,
  filter: 'none',
}));
const adjustedImageStyle = computed((): CSSProperties => ({
  ...imageStyle.value,
  filter: adjustmentFilter.value,
}));
const canShowDiffPreview = computed(() => activeEditorTab.value === 'adjust' && hasAdjustmentChanges.value);
const currentPresetLabel = computed(() => {
  if (showOriginalWhilePressed.value) {
    return presetOptions.value.find(o => o.value === 'natural')?.label || '';
  }
  const key = resolvePresetKey(getCurrentAdjustmentValues());
  return presetOptions.value.find(o => o.value === key)?.label || '';
});
const previewOverlayBadges = computed(() => {
  if (!imageReady.value) return [];
  if (showDiffPreview.value && canShowDiffPreview.value) {
    return [
      { key: 'original', pos: 'left-3 top-3', text: localeMsg.value.msgbox.image_editor.original },
      { key: 'adjusted', pos: 'right-3 top-3', text: currentPresetLabel.value || localeMsg.value.msgbox.image_editor.adjusted },
    ];
  }
  if (currentPresetLabel.value) {
    return [{ key: 'preset', pos: 'right-3 top-3', text: currentPresetLabel.value }];
  }
  return [];
});
const adjustmentFilter = computed(() => {
  return buildAdjustmentFilter({
    brightness: brightness.value,
    contrast: contrast.value,
    saturation: saturation.value,
    hue: hue.value,
    blur: blur.value,
    filter: selectedFilter.value,
  });
});

const cropStatus = ref(0);
const cropApplied = ref(false);
const isPortrait = ref(false);
const cropBoxFixed = ref(false);

const cropBox = ref({ left: 0, top: 0, width: 0, height: 0 });
const crop = ref({ left: 0, top: 0, width: 0, height: 0 });

const cropAngle = ref(0);
const isRotating = ref(false);

// The rotation shown on screen: the fixed 90° orientation plus the arbitrary
// crop-time straighten angle (only meaningful while cropping / after crop).
const displayRotate = computed(() =>
  cropStatus.value === 1 || cropApplied.value
    ? rotate.value + cropAngle.value
    : rotate.value,
);

const isDragging = ref(false);
const dragHandle = ref('');
const dragStartX = ref(0);
const dragStartY = ref(0);

const cropBoxStyle = computed(() => ({
  top: `${cropBox.value.top}px`,
  left: `${cropBox.value.left}px`,
  width: `${cropBox.value.width}px`,
  height: `${cropBox.value.height}px`,
}));

const baseOutputWidth = computed(() => {
  if ((cropStatus.value === 1 || cropApplied.value) && crop.value.width > 0) {
    return crop.value.width;
  }
  return rotate.value % 180 !== 0 ? imageHeight.value : imageWidth.value;
});
const baseOutputHeight = computed(() => {
  if ((cropStatus.value === 1 || cropApplied.value) && crop.value.height > 0) {
    return crop.value.height;
  }
  return rotate.value % 180 !== 0 ? imageWidth.value : imageHeight.value;
});
const resizeWidthInput = ref('');
const resizeHeightInput = ref('');
const resizePercentageInput = ref('100');
const keepAspectRatio = ref(true);
const resizeAspectRatio = computed(() => {
  if (!baseOutputWidth.value || !baseOutputHeight.value) return 1;
  return baseOutputWidth.value / baseOutputHeight.value;
});
const parsedResizeWidth = computed(() => {
  const width = Number.parseInt(resizeWidthInput.value, 10);
  return Number.isFinite(width) && width > 0 ? width : null;
});
const parsedResizeHeight = computed(() => {
  const height = Number.parseInt(resizeHeightInput.value, 10);
  return Number.isFinite(height) && height > 0 ? height : null;
});
const parsedResizePercentage = computed(() => {
  const percentage = Number.parseFloat(resizePercentageInput.value);
  return Number.isFinite(percentage) && percentage > 0 ? percentage : null;
});
const maxResizeWidth = computed(() => Math.max(1, baseOutputWidth.value));
const maxResizeHeight = computed(() => Math.max(1, baseOutputHeight.value));
const hasResizeChanges = computed(() => {
  return (
    resizeWidthInput.value !== String(baseOutputWidth.value) ||
    resizeHeightInput.value !== String(baseOutputHeight.value) ||
    !keepAspectRatio.value
  );
});
const resizeOutput = computed(() => {
  const widthInput = parsedResizeWidth.value;
  const heightInput = parsedResizeHeight.value;
  const baseWidth = baseOutputWidth.value;
  const baseHeight = baseOutputHeight.value;
  const ratio = resizeAspectRatio.value || 1;

  if (!widthInput && !heightInput) {
    return { width: baseWidth, height: baseHeight, hasResize: false };
  }

  const buildResizeResult = (width: number, height: number) => ({
    width,
    height,
    hasResize: width !== baseWidth || height !== baseHeight,
  });

  if (keepAspectRatio.value) {
    if (widthInput && heightInput) {
      return buildResizeResult(widthInput, heightInput);
    }
    if (widthInput) {
      return buildResizeResult(widthInput, Math.max(1, Math.round(widthInput / ratio)));
    }
    if (heightInput) {
      return buildResizeResult(Math.max(1, Math.round(heightInput * ratio)), heightInput);
    }
  }

  return buildResizeResult(widthInput || baseWidth, heightInput || baseHeight);
});
const hasEditImageChanges = computed(() =>
  normalizeRotate(rotate.value) !== initialDisplayRotate.value ||
  isFlippedX.value ||
  isFlippedY.value
);
const presets: Record<string, AdjustmentValues> = {
  natural: { brightness: 0, contrast: 0, saturation: 100, hue: 0, blur: 0, filter: '' },
  vivid: { brightness: 0, contrast: 10, saturation: 120, hue: 0, blur: 0, filter: '' },
  muted: { brightness: 0, contrast: -10, saturation: 80, hue: 0, blur: 0, filter: '' },
  warm: { brightness: 5, contrast: 0, saturation: 100, hue: 5, blur: 0, filter: '' },
  cool: { brightness: 5, contrast: 0, saturation: 100, hue: -5, blur: 0, filter: '' },
  bw: { brightness: 0, contrast: 0, saturation: 0, hue: 0, blur: 0, filter: 'grayscale' },
  vintage: { brightness: 10, contrast: -10, saturation: 60, hue: 0, blur: 0, filter: 'sepia' },
  invert: { brightness: 0, contrast: 0, saturation: 100, hue: 0, blur: 0, filter: 'invert' },
  kodak: { brightness: 10, contrast: 15, saturation: 120, hue: -5, blur: 0, filter: '' },
  toyo: { brightness: 5, contrast: 0, saturation: 110, hue: 5, blur: 0, filter: '' },
  cinematic: { brightness: 0, contrast: 20, saturation: 80, hue: 0, blur: 0, filter: '' },
  dramatic: { brightness: 0, contrast: 30, saturation: 110, hue: 0, blur: 0, filter: '' },
  cyberpunk: { brightness: 10, contrast: 20, saturation: 130, hue: -15, blur: 0, filter: '' },
};

function sameAdjustmentValues(a: AdjustmentValues, b: AdjustmentValues) {
  return a.brightness === b.brightness
    && a.contrast === b.contrast
    && a.saturation === b.saturation
    && a.hue === b.hue
    && a.blur === b.blur
    && a.filter === b.filter;
}

function resolvePresetKey(values: AdjustmentValues) {
  if (autoPresetValues.value && sameAdjustmentValues(autoPresetValues.value, values)) {
    return 'auto';
  }

  for (const [key, preset] of Object.entries(presets)) {
    if (sameAdjustmentValues(preset, values)) {
      return key;
    }
  }

  return 'custom';
}

function getCurrentAdjustmentValues() {
  return {
    brightness: brightness.value,
    contrast: contrast.value,
    saturation: saturation.value,
    hue: hue.value,
    blur: blur.value,
    filter: selectedFilter.value,
  };
}

function getConfiguredCustomPreset() {
  return {
    brightness: Number(config.imageEditor.custom?.brightness ?? 0),
    contrast: Number(config.imageEditor.custom?.contrast ?? 0),
    saturation: Number(config.imageEditor.custom?.saturation ?? 100),
    hue: Number(config.imageEditor.custom?.hue ?? 0),
    blur: Number(config.imageEditor.custom?.blur ?? 0),
    filter: String(config.imageEditor.custom?.filter ?? ''),
  };
}

function persistCustomPreset(values = getCurrentAdjustmentValues()) {
  config.imageEditor.custom = {
    brightness: values.brightness,
    contrast: values.contrast,
    saturation: values.saturation,
    hue: values.hue,
    blur: values.blur,
    filter: values.filter,
  };
}

function applyAdjustmentValues(values: AdjustmentValues) {
  brightness.value = values.brightness;
  contrast.value = values.contrast;
  saturation.value = values.saturation;
  hue.value = values.hue;
  blur.value = values.blur;
  selectedFilter.value = values.filter;
}

const presetOptions = computed(() => [
  { value: 'auto', label: localeMsg.value.msgbox.image_editor.presets.auto },
  { value: 'natural', label: localeMsg.value.msgbox.image_editor.presets.natural },
  { value: 'vivid', label: localeMsg.value.msgbox.image_editor.presets.vivid },
  { value: 'muted', label: localeMsg.value.msgbox.image_editor.presets.muted },
  { value: 'warm', label: localeMsg.value.msgbox.image_editor.presets.warm },
  { value: 'cool', label: localeMsg.value.msgbox.image_editor.presets.cool },
  { value: 'bw', label: localeMsg.value.msgbox.image_editor.presets.bw },
  { value: 'vintage', label: localeMsg.value.msgbox.image_editor.presets.vintage },
  { value: 'kodak', label: localeMsg.value.msgbox.image_editor.presets.kodak },
  { value: 'toyo', label: localeMsg.value.msgbox.image_editor.presets.toyo },
  { value: 'cinematic', label: localeMsg.value.msgbox.image_editor.presets.cinematic },
  { value: 'dramatic', label: localeMsg.value.msgbox.image_editor.presets.dramatic },
  { value: 'cyberpunk', label: localeMsg.value.msgbox.image_editor.presets.cyberpunk },
  { value: 'invert', label: localeMsg.value.msgbox.image_editor.presets.invert },
  { value: 'custom', label: localeMsg.value.msgbox.image_editor.presets.custom },
]);
const adjustmentSliderGroups = computed(() => [
  [
    {
      key: 'brightness',
      label: localeMsg.value.msgbox.image_editor.brightness,
      model: brightness,
      min: -100,
      max: 100,
      step: 1,
      valueDisplay: `${brightness.value > 0 ? '+' : ''}${brightness.value}`,
    },
    {
      key: 'contrast',
      label: localeMsg.value.msgbox.image_editor.contrast,
      model: contrast,
      min: -100,
      max: 100,
      step: 1,
      valueDisplay: `${contrast.value > 0 ? '+' : ''}${contrast.value}`,
    },
  ],
  [
    {
      key: 'saturation',
      label: localeMsg.value.msgbox.image_editor.saturation,
      model: saturation,
      min: 0,
      max: 200,
      step: 1,
      valueDisplay: `${saturation.value}%`,
    },
    {
      key: 'hue',
      label: localeMsg.value.msgbox.image_editor.hue_rotate,
      model: hue,
      min: -180,
      max: 180,
      step: 1,
      valueDisplay: `${hue.value > 0 ? '+' : ''}${hue.value}`,
    },
    {
      key: 'blur',
      label: localeMsg.value.msgbox.image_editor.blur,
      model: blur,
      min: 0,
      max: 20,
      step: 1,
      valueDisplay: `${blur.value}`,
    },
  ],
]);
const hasAdjustmentChanges = computed(() => {
  const p = presets.natural;
  return (
    brightness.value !== p.brightness ||
    contrast.value !== p.contrast ||
    saturation.value !== p.saturation ||
    hue.value !== p.hue ||
    blur.value !== p.blur ||
    selectedFilter.value !== p.filter
  );
});

const cropShapeOptions = computed(() => {
  if (isPortrait.value) {
    return [
      { value: '0', label: localeMsg.value.msgbox.image_editor.crop_shape_custom },
      { value: '1', label: '1:1' },
      { value: '2', label: '3:4' },
      { value: '3', label: '2:3' },
      { value: '4', label: '10:16' },
      { value: '5', label: '9:16' },
      { value: '6', label: '1:2' },
    ];
  }

  return [
    { value: '0', label: localeMsg.value.msgbox.image_editor.crop_shape_custom },
    { value: '1', label: '1:1' },
    { value: '2', label: '4:3' },
    { value: '3', label: '3:2' },
    { value: '4', label: '16:10' },
    { value: '5', label: '16:9' },
    { value: '6', label: '2:1' },
  ];
});

const newFileName = ref('');

const fileFormatOptions = computed(() => getSelectOptions(localeMsg.value.msgbox.image_editor.format_options));
const fileQualityOptions = computed(() => getSelectOptions(localeMsg.value.msgbox.image_editor.quality_options));
const outputFormatValues = ['jpg', 'png', 'webp'] as const;

function getSelectedOutputFormat() {
  return outputFormatValues[config.imageEditor.format] || outputFormatValues[0];
}

const combinedFormatKey = computed({
  get: () => {
    if (config.imageEditor.format !== 0) return String(config.imageEditor.format);
    return `0-${config.imageEditor.quality}`;
  },
  set: (key: string) => {
    if (key.includes('-')) {
      const [f, q] = key.split('-').map(Number);
      config.imageEditor.format = f;
      config.imageEditor.quality = q;
    } else {
      config.imageEditor.format = Number(key);
      config.imageEditor.quality = 0;
    }
  },
});

const combinedFormatOptions = computed(() => {
  const fmt = fileFormatOptions.value;
  const qual = fileQualityOptions.value;
  const items: { value: string; label: string }[] = [];
  // JPEG with quality levels
  items.push({ value: '0-0', label: `${fmt[0].label} (${qual[0].label})` });
  items.push({ value: '0-1', label: `${fmt[0].label} (${qual[1].label})` });
  items.push({ value: '0-2', label: `${fmt[0].label} (${qual[2].label})` });
  // PNG, WebP — no quality variants
  for (let i = 1; i < fmt.length; i++) {
    items.push({ value: String(i), label: fmt[i].label });
  }
  return items;
});

const effectiveSaveAsNew = computed(() => config.imageEditor.saveAs === 1);

const handleResizeWidthInput = () => {
  const width = parsedResizeWidth.value;
  if (!width) return;

  const clampedWidth = Math.min(maxResizeWidth.value, Math.max(1, width));
  if (clampedWidth !== width) {
    resizeWidthInput.value = String(clampedWidth);
  }

  syncResizePercentage();
  if (!keepAspectRatio.value) return;
  resizeHeightInput.value = String(Math.min(maxResizeHeight.value, Math.max(1, Math.round(clampedWidth / resizeAspectRatio.value))));
};

const handleResizeHeightInput = () => {
  const height = parsedResizeHeight.value;
  if (!height) return;

  const clampedHeight = Math.min(maxResizeHeight.value, Math.max(1, height));
  if (clampedHeight !== height) {
    resizeHeightInput.value = String(clampedHeight);
  }

  if (!keepAspectRatio.value) return;
  resizeWidthInput.value = String(Math.min(maxResizeWidth.value, Math.max(1, Math.round(clampedHeight * resizeAspectRatio.value))));
  syncResizePercentage();
};

const syncResizePercentage = () => {
  if (!baseOutputWidth.value || !parsedResizeWidth.value) return;
  const percentage = Math.round((parsedResizeWidth.value / baseOutputWidth.value) * 1000) / 10;
  resizePercentageInput.value = String(percentage);
};

const handleResizePercentageInput = () => {
  const percentage = parsedResizePercentage.value;
  if (!percentage) return;

  const clampedPercentage = Math.min(100, Math.max(1, percentage));
  if (clampedPercentage !== percentage) {
    resizePercentageInput.value = String(clampedPercentage);
  }
  resizeWidthInput.value = String(Math.max(1, Math.round(baseOutputWidth.value * clampedPercentage / 100)));
  resizeHeightInput.value = String(Math.max(1, Math.round(baseOutputHeight.value * clampedPercentage / 100)));
};

const resetResize = () => {
  resizeWidthInput.value = String(baseOutputWidth.value);
  resizeHeightInput.value = String(baseOutputHeight.value);
  resizePercentageInput.value = '100';
  keepAspectRatio.value = true;
};

watch(
  () => [baseOutputWidth.value, baseOutputHeight.value],
  ([width, height]) => {
    resizeWidthInput.value = width > 0 ? String(width) : '';
    resizeHeightInput.value = height > 0 ? String(height) : '';
    resizePercentageInput.value = '100';
  },
  { immediate: true }
);

watch(
  () => keepAspectRatio.value,
  (enabled) => {
    if (!enabled || !parsedResizeWidth.value) return;
    resizeHeightInput.value = String(Math.max(1, Math.round(parsedResizeWidth.value / resizeAspectRatio.value)));
  }
);

watch(selectedPreset, () => {
  if (selectedPreset.value === 'custom') {
    autoPresetRequestId++;
    if (skipNextCustomPresetLoad) {
      skipNextCustomPresetLoad = false;
      return;
    }

    const custom = getConfiguredCustomPreset();
    isApplyingPreset = true;
    applyAdjustmentValues(custom);
    nextTick(() => {
      isApplyingPreset = false;
    });
    return;
  }

  if (selectedPreset.value === 'auto') {
    applyAutoPreset();
    return;
  }

  const p = presets[selectedPreset.value];
  if (!p) return;
  autoPresetRequestId++;
  isApplyingPreset = true;
  applyAdjustmentValues(p);
  nextTick(() => {
    isApplyingPreset = false;
  });
});

watch(activeEditorTab, (tab) => {
  if (tab !== 'adjust') {
    showDiffPreview.value = false;
    showOriginalWhilePressed.value = false;
    return;
  }
});

watch(histogramSource, () => {
  autoPresetValues.value = null;
});


watch([brightness, contrast, saturation, hue, blur, selectedFilter], () => {
  if (isApplyingPreset) return;

  const currentValues = getCurrentAdjustmentValues();
  const resolvedPreset = resolvePresetKey(currentValues);

  if (resolvedPreset === 'natural') {
    showDiffPreview.value = false;
  }

  if (resolvedPreset === 'custom') {
    persistCustomPreset(currentValues);
  }

  if (selectedPreset.value !== 'custom') {
    const p = presets[selectedPreset.value];
    if (!p) {
      skipNextCustomPresetLoad = true;
      selectedPreset.value = 'custom';
      return;
    }
    if (
      (brightness.value !== p.brightness ||
        contrast.value !== p.contrast ||
        saturation.value !== p.saturation ||
        hue.value !== p.hue ||
        blur.value !== p.blur ||
        selectedFilter.value !== p.filter)
    ) {
      skipNextCustomPresetLoad = true;
      selectedPreset.value = 'custom';
    }
  }
});

watch(
  [brightness, contrast, saturation, hue, blur, selectedFilter, () => resizeOutput.value.width, () => resizeOutput.value.height],
  () => {
    if (!fileInfo.value?.file_path) return;
    uiStore.setActiveAdjustments(fileInfo.value.file_path, {
      brightness: brightness.value,
      contrast: contrast.value,
      saturation: saturation.value,
      hue: hue.value,
      blur: blur.value,
      filter: selectedFilter.value || null,
      resize: resizeOutput.value.hasResize ? {
        width: resizeOutput.value.width,
        height: resizeOutput.value.height,
      } : null,
    });
  },
  { immediate: true }
);

watch(() => config.settings.language, (newLanguage) => {
  locale.value = newLanguage;
});

watch(() => Number(config.settings.scale || 1), (newScale) => {
  const normalizedScale = SCALE_VALUES.find((item) => item === newScale) ?? 1;
  document.documentElement.style.fontSize = `${normalizedScale * 16}px`;
});

onMounted(async () => {
  window.addEventListener('keydown', handleKeyDown);
  uiStore.pushInputHandler('EditImage');
  activeEditorTab.value = config.imageEditor.tab === 'adjust' ? 'adjust' : 'edit';

  const query = router.currentRoute.value.query;
  const fileId = Number(query.fileId || 0);
  if (fileId > 0) {
    await loadFileInfo(fileId, query.rawMode);
  }

  if (!fileInfo.value) {
    await closeEditorWindow();
    return;
  }

  await nextTick();
  isLoadingImage.value = true;
  initEditImage();

  // Show the hidden window after mount (avoid requestAnimationFrame: macOS WKWebView suspends rAF on hidden windows).
  try {
    await appWindow.show();
    await appWindow.setFocus();
  } catch {
    // Window might already be visible.
  }

  unlistenCloseRequested = await appWindow.onCloseRequested((event) => {
    if (allowClose || !hasUnsavedChanges()) return;
    event.preventDefault();
    clickCancel();
  });

  unlistenUpdateFile = await listen('update-file', async (event: any) => {
    const newFileId = Number(event?.payload?.fileId || 0);
    const rawMode = event?.payload?.rawMode;
    if (newFileId > 0 && (newFileId !== editorTargetId.value || rawMode !== editorRawMode)) {
      const request = editorFileRequest + 1;
      isLoadingImage.value = true;
      if (await loadFileInfo(newFileId, rawMode)) {
        clearCrop();
        resetResize();
        initEditImage();
      } else if (request === editorFileRequest) {
        isLoadingImage.value = false;
      }
    }
  });

  containerResizeObserver = new ResizeObserver(() => {
    containerRect.value = containerRef.value?.getBoundingClientRect() || null;
    if (containerRect.value) {
      containerBounds.value = {
        left: containerRect.value.left + containerPadding,
        top: containerRect.value.top + containerPadding,
        width: containerRect.value.width - containerPadding * 2,
        height: containerRect.value.height - containerPadding * 2,
      };
    }
    if (!imageReady.value) return;
    isResizing.value = true;
    enableTransition.value = false;
    cropBoxFixed.value = false;
    if (containerRect.value) {
      autoFitVisualArea();
    }
    if (cropStatus.value === 1 || cropApplied.value) {
      requestAnimationFrame(() => {
        imageRectOriginal.value = imageRef.value?.getBoundingClientRect() || null;
        updateCropBoxFromCrop();
        enableTransition.value = true;
        isResizing.value = false;
      });
    } else {
      enableTransition.value = true;
      isResizing.value = false;
    }
  });
  if (containerRef.value) {
    containerResizeObserver.observe(containerRef.value);
  }
});

onUnmounted(() => {
  initEditImageLoadingId.value++;
  window.removeEventListener('keydown', handleKeyDown);
  uiStore.removeInputHandler('EditImage');
  if (containerResizeObserver) {
    containerResizeObserver.disconnect();
    containerResizeObserver = null;
  }
  if (unlistenCloseRequested) {
    unlistenCloseRequested();
    unlistenCloseRequested = null;
  }
  if (unlistenUpdateFile) {
    unlistenUpdateFile();
    unlistenUpdateFile = null;
  }
});

const onImageLoad = async () => {
  enableTransition.value = false;
  await nextTick();

  if (imageRef.value && imageRef.value.naturalWidth > 0 && imageRef.value.naturalHeight > 0) {
    imageWidth.value = imageRef.value.naturalWidth;
    imageHeight.value = imageRef.value.naturalHeight;
    isPortrait.value = isPortraitForRotation(imageWidth.value, imageHeight.value, rotate.value);
  }

  if (pendingVersion !== undefined) {
    const version = pendingVersion;
    pendingVersion = undefined;
    await applyVersion(version);
  } else {
    autoFitVisualArea();
  }
  await nextTick();
  savedControlState = JSON.stringify(setEditParams('', ''));

  requestAnimationFrame(() => {
    imageReady.value = true;
    isLoadingImage.value = false;
    requestAnimationFrame(() => {
      enableTransition.value = true;
    });
  });
};

const initEditImageLoadingId = ref(0);

const initEditImage = async () => {
  initEditImageLoadingId.value++;
  const loadingId = initEditImageLoadingId.value;
  const filePath = fileInfo.value.file_path;
  originalUnavailable.value = false;
  const cloudOnly = await isCloudOnlyFile(filePath);
  if (loadingId !== initEditImageLoadingId.value) return;
  if (cloudOnly) {
    originalUnavailable.value = true;
    imageSrc.value = '';
    imageReady.value = false;
    isLoadingImage.value = false;
    return;
  }

  if (usesBackendPreview.value) {
    imageSrc.value = initialImageSrc.value;
  } else {
    imageSrc.value = getAssetSrc(filePath);
  }

  imageWidth.value = fileInfo.value.width;
  imageHeight.value = fileInfo.value.height;
  isPortrait.value = isPortraitForRotation(imageWidth.value, imageHeight.value, initialDisplayRotate.value);
  containerRect.value = containerRef.value?.getBoundingClientRect() || null;
  if (!containerRect.value) return;

  containerBounds.value = {
    left: containerRect.value.left + containerPadding,
    top: containerRect.value.top + containerPadding,
    width: containerRect.value.width - containerPadding * 2,
    height: containerRect.value.height - containerPadding * 2,
  };

  enableTransition.value = false;

  if (uiStore.activeAdjustments.filePath === fileInfo.value.file_path) {
    const adj = uiStore.activeAdjustments;
    rotate.value = initialDisplayRotate.value;
    isFlippedX.value = false;
    isFlippedY.value = false;
    brightness.value = adj.brightness || 0;
    contrast.value = adj.contrast || 0;
    saturation.value = adj.saturation ?? 100;
    hue.value = adj.hue || 0;
    blur.value = adj.blur || 0;
    selectedFilter.value = adj.filter || '';
    const restoredPreset = resolvePresetKey({
      brightness: brightness.value,
      contrast: contrast.value,
      saturation: saturation.value,
      hue: hue.value,
      blur: blur.value,
      filter: selectedFilter.value,
    });
    if (restoredPreset === 'custom') {
      skipNextCustomPresetLoad = true;
    }
    selectedPreset.value = restoredPreset;
  } else {
    rotate.value = initialDisplayRotate.value;
    isFlippedX.value = false;
    isFlippedY.value = false;
    resetAdjustments();
  }

};

async function getAutoPresetValues() {
  if (autoPresetValues.value) return autoPresetValues.value;
  autoPresetValues.value = await histogramRef.value?.getAutoPresetValues() || presets.natural;
  return autoPresetValues.value;
}

async function applyAutoPreset() {
  const requestId = ++autoPresetRequestId;
  try {
    const values = await getAutoPresetValues();
    if (requestId !== autoPresetRequestId || selectedPreset.value !== 'auto') return;
    isApplyingPreset = true;
    applyAdjustmentValues(values);
  } finally {
    if (isApplyingPreset && requestId === autoPresetRequestId) {
      nextTick(() => {
        isApplyingPreset = false;
      });
    }
  }
}

function presetThumbnailFilter(presetKey: string) {
  const p = presetKey === 'custom'
    ? getConfiguredCustomPreset()
    : presetKey === 'auto'
      ? (autoPresetValues.value || presets.natural)
      : presets[presetKey];
  if (!p) return '';
  return buildAdjustmentFilter(
    presetKey === 'custom'
      ? { ...p, brightness: brightness.value, contrast: contrast.value, saturation: saturation.value, hue: hue.value, blur: blur.value, filter: selectedFilter.value }
      : p
  );
}

const resetAdjustments = () => {
  const p = presets.natural;
  brightness.value = p.brightness;
  contrast.value = p.contrast;
  saturation.value = p.saturation;
  hue.value = p.hue;
  blur.value = p.blur;
  selectedFilter.value = p.filter;
  selectedPreset.value = 'natural';
  showDiffPreview.value = false;
  showOriginalWhilePressed.value = false;
};

function setActiveEditorTab(tab: 'edit' | 'adjust') {
  if (cropStatus.value === 1) return;
  activeEditorTab.value = tab;
  config.imageEditor.tab = tab;
}

function handlePreviewPointerDown() {
  if (activeEditorTab.value !== 'adjust' || showDiffPreview.value || !hasAdjustmentChanges.value) return;
  showOriginalWhilePressed.value = true;
}

function handlePreviewPointerUp() {
  showOriginalWhilePressed.value = false;
}

function toggleDiffPreview() {
  if (!hasAdjustmentChanges.value) return;
  showOriginalWhilePressed.value = false;
  showDiffPreview.value = !showDiffPreview.value;
}

const clickStartCrop = () => {
  cropStatus.value = 1;
  cropApplied.value = false;
  cropBoxFixed.value = false;
  cropAngle.value = 0;
  initCropBox();
};

const toggleCropMode = () => {
  if (cropStatus.value === 1) {
    clearCrop();
    return;
  }

  if (cropApplied.value) {
    clickRestoreCrop();
    return;
  }

  if (cropStatus.value === 0) {
    clickStartCrop();
    return;
  }
};

const clearCrop = () => {
  cropStatus.value = 0;
  cropApplied.value = false;
  cropBoxFixed.value = false;
  crop.value = { left: 0, top: 0, width: 0, height: 0 };
  cropBox.value = { left: 0, top: 0, width: 0, height: 0 };
  cropAngle.value = 0;
  autoFitVisualArea();
};

const clickRestoreAll = () => {
  if (cropStatus.value === 1 || cropApplied.value) return;

  rotate.value = initialDisplayRotate.value;
  isFlippedX.value = false;
  isFlippedY.value = false;
  isPortrait.value = isPortraitForRotation(imageWidth.value, imageHeight.value, initialDisplayRotate.value);
  autoFitVisualArea();
};

const clickCancelCrop = () => {
  cropStatus.value = 0;
  cropApplied.value = false;
  crop.value = { left: 0, top: 0, width: 0, height: 0 };
  cropBox.value = { left: 0, top: 0, width: 0, height: 0 };
  cropAngle.value = 0;
  autoFitVisualArea();
};

const clickRestoreCrop = () => {
  cropStatus.value = 1;
  cropBoxFixed.value = false;
  autoFitVisualArea();
};

const autoFitVisualArea = () => {
  if (cropApplied.value) {
    fitCropBoxToContainer();
  } else {
    fitImageToContainer();
  }
};

const clickDoCrop = () => {
  cropApplied.value = true;
  cropBoxFixed.value = false;
  fitCropBoxToContainer();

  cropStatus.value = 0;
};

const togglePortraitAndLandscape = () => {
  isPortrait.value = !isPortrait.value;
  initCropBox();
};

const toggleCropBoxFixed = () => {
  cropBoxFixed.value = !cropBoxFixed.value;
  cropBoxFixed.value ? fitCropBoxToContainer() : fitImageToContainer();
};

const onChangeCropShape = () => {
  initCropBox();
};

const recomputeCropBoxForAngle = () => {
  if (cropStatus.value !== 1) return;
  containerRect.value = containerRef.value?.getBoundingClientRect() || null;
  imageRect.value = imageRef.value?.getBoundingClientRect() || null;
  if (!imageRect.value || !containerRect.value) return;

  // Effective dimensions after the fixed 90° rotation, plus the rotated AABB the
  // backend crops from (shared helper keeps all three mappings on one formula).
  const { imgWidth, imgHeight, bbW, bbH } = getCropSpaceDims();

  // Selected crop aspect ratio (null when "custom" / free).
  const selectedShape = cropShapeOptions.value.find(option => option.value === String(config.imageEditor.cropShape) && option.value !== '0');
  let aspectRatio: number | undefined;
  if (selectedShape && selectedShape.label) {
    const parts = selectedShape.label.split(':');
    aspectRatio = parseInt(parts[0], 10) / parseInt(parts[1], 10);
  }

  // Largest axis-aligned rectangle inside the rotated image, expressed in the
  // rotated image's bounding-box pixel space (what the backend crops from).
  const rect = getMaxInscribedRect(imgWidth, imgHeight, cropAngle.value, aspectRatio);

  const scaleX = imageRect.value.width / bbW;
  const scaleY = imageRect.value.height / bbH;
  const wScreen = rect.width * scaleX;
  const hScreen = rect.height * scaleY;

  const centerX = imageRect.value.left - containerRect.value.left + imageRect.value.width / 2;
  const centerY = imageRect.value.top - containerRect.value.top + imageRect.value.height / 2;

  cropBox.value = {
    left: centerX - wScreen / 2,
    top: centerY - hScreen / 2,
    width: wScreen,
    height: hScreen,
  };

  crop.value = {
    left: Math.round(rect.x),
    top: Math.round(rect.y),
    width: Math.round(rect.width),
    height: Math.round(rect.height),
  };
};

let cropAngleRaf = 0;

// Apply an angle and refresh the crop box on the next frame. The recompute is
// rAF-coalesced: rapid slider events collapse to one layout read + inscribed-rect
// solve per frame, avoiding forced-reflow-per-tick. Vue patches the DOM in a
// microtask, so the rAF callback already sees the updated rotation.
const applyCropAngle = (v: number) => {
  const clamped = Math.min(45, Math.max(-45, Number.isFinite(v) ? v : 0));
  cropAngle.value = clamped;
  enableTransition.value = false;
  if (cropAngleRaf) cancelAnimationFrame(cropAngleRaf);
  cropAngleRaf = requestAnimationFrame(() => {
    cropAngleRaf = 0;
    recomputeCropBoxForAngle();
    enableTransition.value = true;
  });
};

const setCropAngle = (v: number) => applyCropAngle(v);

const cropAngleModel = computed({
  get: () => cropAngle.value,
  set: (v: number) => setCropAngle(v),
});

const initCropBox = () => {
  containerRect.value = containerRef.value?.getBoundingClientRect() || null;
  imageRect.value = imageRef.value?.getBoundingClientRect() || null;
  if (!imageRect.value || !containerRect.value) return;

  const selectedShape = cropShapeOptions.value.find(option => option.value === String(config.imageEditor.cropShape) && option.value !== '0');
  if (selectedShape && selectedShape.label) {
    const parts = selectedShape.label.split(':');
    const aspectRatio = parseInt(parts[0]) / parseInt(parts[1]);

    let newWidth;
    let newHeight;
    if (imageRect.value.width / imageRect.value.height > aspectRatio) {
      newHeight = imageRect.value.height;
      newWidth = newHeight * aspectRatio;
    } else {
      newWidth = imageRect.value.width;
      newHeight = newWidth / aspectRatio;
    }

    const imageLeft = imageRect.value.left - containerRect.value.left;
    const imageTop = imageRect.value.top - containerRect.value.top;

    cropBox.value = {
      left: imageLeft + (imageRect.value.width - newWidth) / 2,
      top: imageTop + (imageRect.value.height - newHeight) / 2,
      width: newWidth,
      height: newHeight,
    };
  } else {
    cropBox.value = {
      left: imageRect.value.left - containerRect.value.left,
      top: imageRect.value.top - containerRect.value.top,
      width: imageRect.value.width,
      height: imageRect.value.height,
    };
  }

  updateCropFromCropBox();

  // If the image is already straightened, re-constrain the crop box to the
  // rotated image (honoring the selected aspect ratio).
  if (cropAngle.value !== 0) {
    recomputeCropBoxForAngle();
  }
};

// Dimensions of the pixel space the backend crops from: the axis-aligned
// bounding box (AABB) of the image after the fixed 90° rotation PLUS the
// arbitrary straighten angle. `imgWidth/imgHeight` are the 90°-rotated natural
// dimensions; `bbW/bbH` are the AABB dimensions the crop coordinates live in.
// When cropAngle is 0, bbW/bbH equal imgWidth/imgHeight (pre-existing behavior).
const getCropSpaceDims = () => {
  const imgWidth = rotate.value % 180 === 0 ? imageWidth.value : imageHeight.value;
  const imgHeight = rotate.value % 180 === 0 ? imageHeight.value : imageWidth.value;
  const theta = Math.abs(cropAngle.value) * Math.PI / 180;
  const cos = Math.cos(theta);
  const sin = Math.sin(theta);
  return {
    imgWidth,
    imgHeight,
    bbW: imgWidth * cos + imgHeight * sin,
    bbH: imgHeight * cos + imgWidth * sin,
  };
};

// `cached` lets a caller supply already-known rects to skip the two forced
// reflows from getBoundingClientRect(). Used while dragging the crop box: the
// image itself does not move, so its rect (and the container's) are constant for
// the whole gesture. Pass nothing (or a null field) to read fresh — required when
// the image moves (cropBoxFixed) or on layout/resize.
const updateCropFromCropBox = (cached?: { imageRect?: DOMRect | null; containerRect?: DOMRect | null } | null) => {
  if (cropBox.value.width === 0 || cropBox.value.height === 0) {
    crop.value = { left: 0, top: 0, width: 0, height: 0 };
    return;
  }

  containerRect.value = cached?.containerRect ?? containerRef.value?.getBoundingClientRect() ?? null;
  imageRect.value = cached?.imageRect ?? imageRef.value?.getBoundingClientRect() ?? null;
  if (!imageRect.value || !containerRect.value) return;

  // imageRect is the rotated AABB, so map screen px into the AABB pixel space
  // (bbW×bbH) the backend crops from — NOT imgWidth/imgHeight.
  const { bbW, bbH } = getCropSpaceDims();

  const scaleX = bbW / imageRect.value.width;
  const scaleY = bbH / imageRect.value.height;

  crop.value = {
    left: Math.max(0, Math.round(scaleX * (cropBox.value.left + containerRect.value.left - imageRect.value.left))),
    top: Math.max(0, Math.round(scaleY * (cropBox.value.top + containerRect.value.top - imageRect.value.top))),
    width: Math.max(0, Math.round(scaleX * cropBox.value.width)),
    height: Math.max(0, Math.round(scaleY * cropBox.value.height)),
  };
};

const updateCropBoxFromCrop = () => {
  if (crop.value.width === 0 || crop.value.height === 0) {
    cropBox.value = { left: 0, top: 0, width: 0, height: 0 };
    return;
  }

  imageRect.value = imageRectOriginal.value;
  if (!imageRect.value || !containerRect.value) return;

  // imageRectOriginal is likewise the rotated AABB; map crop (AABB pixel space)
  // back to screen px using bbW/bbH so it stays consistent with an active angle.
  const { bbW, bbH } = getCropSpaceDims();

  const scaleX = bbW / imageRect.value.width;
  const scaleY = bbH / imageRect.value.height;

  if (scaleX === 0 || scaleY === 0) return;

  cropBox.value = {
    left: (crop.value.left / scaleX) - containerRect.value.left + imageRect.value.left,
    top: (crop.value.top / scaleY) - containerRect.value.top + imageRect.value.top,
    width: crop.value.width / scaleX,
    height: crop.value.height / scaleY,
  };
};

const scaleFit = (imgWidth: number, imgHeight: number) => {
  scale.value = Math.min(containerBounds.value.width / imgWidth, containerBounds.value.height / imgHeight);
};

const fitImageToContainer = () => {
  containerRect.value = containerRef.value?.getBoundingClientRect() || null;
  if (!containerRect.value) return;

  position.value = {
    left: (containerRect.value.width - imageWidth.value) / 2,
    top: (containerRect.value.height - imageHeight.value) / 2,
  };

  rotate.value % 180 !== 0
    ? scaleFit(imageHeight.value, imageWidth.value)
    : scaleFit(imageWidth.value, imageHeight.value);

  updateCropBoxFromCrop();
};

const fitCropBoxToContainer = () => {
  if (!containerBounds.value || !containerRect.value) return;

  imageRectOriginal.value = imageRect.value;
  const oldScale = scale.value;

  scale.value = Math.min(
    (containerBounds.value.width / cropBox.value.width) * oldScale,
    (containerBounds.value.height / cropBox.value.height) * oldScale,
  );

  position.value = {
    left: position.value.left + (containerRect.value.width / 2 - (cropBox.value.left + cropBox.value.width / 2)) * scale.value / oldScale,
    top: position.value.top + (containerRect.value.height / 2 - (cropBox.value.top + cropBox.value.height / 2)) * scale.value / oldScale,
  };

  const newCropBoxWidth = cropBox.value.width * scale.value / oldScale;
  const newCropBoxHeight = cropBox.value.height * scale.value / oldScale;
  cropBox.value = {
    left: (containerRect.value.width - newCropBoxWidth) / 2,
    top: (containerRect.value.height - newCropBoxHeight) / 2,
    width: newCropBoxWidth,
    height: newCropBoxHeight,
  };

  imageRef.value?.addEventListener('transitionend', () => updateCropFromCropBox(), { once: true });
};

const clickRotate = (degree: number) => {
  rotate.value += degree;
  isPortrait.value = !isPortrait.value;
  scaleFit(
    rotate.value % 180 !== 0 ? imageHeight.value : imageWidth.value,
    rotate.value % 180 !== 0 ? imageWidth.value : imageHeight.value,
  );
};

const clickFlipX = () => {
  rotate.value % 180 !== 0
    ? isFlippedY.value = !isFlippedY.value
    : isFlippedX.value = !isFlippedX.value;
};

const clickFlipY = () => {
  rotate.value % 180 !== 0
    ? isFlippedX.value = !isFlippedX.value
    : isFlippedY.value = !isFlippedY.value;
};

const startDrag = (handle: string, event: MouseEvent) => {
  isDragging.value = true;
  dragHandle.value = handle;
  dragStartX.value = event.clientX;
  dragStartY.value = event.clientY;

  if (cropBoxFixed.value && dragHandle.value === 'move') {
    enableTransition.value = false;
  }

  const initialCropBoxData = { ...cropBox.value };
  const initialImagePosition = { ...position.value };
  const initialImageRect = imageRef.value?.getBoundingClientRect() || null;

  // Precompute the image geometry once (it is stable while dragging the crop box).
  // `cos`/`sin` are of the full display rotation; `hw`/`hh` the half display size
  // of the un-rotated image. The crop box is axis-aligned in screen space, so the
  // "box inside rotated image" constraint is solved in the rotated frame (see
  // geometry.ts) — O(1), exact and kink-free.
  const imgRect = initialImageRect;
  const cRect = containerRef.value?.getBoundingClientRect() || null;
  const geo = imgRect && cRect
    ? {
        cx: imgRect.left - cRect.left + imgRect.width / 2,
        cy: imgRect.top - cRect.top + imgRect.height / 2,
        cos: Math.cos((displayRotate.value * Math.PI) / 180),
        sin: Math.sin((displayRotate.value * Math.PI) / 180),
        hw: (imageWidth.value * scale.value) / 2,
        hh: (imageHeight.value * scale.value) / 2,
      }
    : null;

  const doDrag = (e: MouseEvent) => {
    if (!isDragging.value || !initialImageRect || !containerRect.value) return;

    const dx = e.clientX - dragStartX.value;
    const dy = e.clientY - dragStartY.value;

    if (cropBoxFixed.value && dragHandle.value === 'move') {
      const initialImageLeft = initialImageRect.left - containerRect.value.left;
      const initialImageRight = initialImageLeft + initialImageRect.width;
      const maxDx = cropBox.value.left - initialImageLeft;
      const minDx = (cropBox.value.left + cropBox.value.width) - initialImageRight;
      const clampedDx = Math.max(minDx, Math.min(dx, maxDx));

      const initialImageTop = initialImageRect.top - containerRect.value.top;
      const initialImageBottom = initialImageTop + initialImageRect.height;
      const maxDy = cropBox.value.top - initialImageTop;
      const minDy = (cropBox.value.top + cropBox.value.height) - initialImageBottom;
      const clampedDy = Math.max(minDy, Math.min(dy, maxDy));

      position.value.left = initialImagePosition.left + clampedDx;
      position.value.top = initialImagePosition.top + clampedDy;
    } else if (dragHandle.value === 'move') {
      if (!geo) return;
      const a = initialCropBoxData.width / 2;
      const b = initialCropBoxData.height / 2;
      // Desired box center (screen/container frame) from the raw drag delta.
      const dxo = initialCropBoxData.left + dx + a - geo.cx;
      const dyo = initialCropBoxData.top + dy + b - geo.cy;
      // Project the center onto the valid region (rotated rect) — smooth slide
      // along the boundary, no binary search / path dependence.
      const c = clampCenterInRotatedRect(dxo, dyo, a, b, geo.cos, geo.sin, geo.hw, geo.hh);
      cropBox.value.left = geo.cx + c.x - a;
      cropBox.value.top = geo.cy + c.y - b;
    } else {
      if (!geo) return;
      const proposedBox = { ...initialCropBoxData };

      if (dragHandle.value.includes('right')) proposedBox.width += dx;
      if (dragHandle.value.includes('left')) {
        proposedBox.width -= dx;
        proposedBox.left += dx;
      }
      if (dragHandle.value.includes('bottom')) proposedBox.height += dy;
      if (dragHandle.value.includes('top')) {
        proposedBox.height -= dy;
        proposedBox.top += dy;
      }

      const shape = String(config.imageEditor.cropShape);
      if (shape !== '0') {
        const selectedShape = cropShapeOptions.value.find(o => o.value === shape);
        if (selectedShape && selectedShape.label) {
          const parts = selectedShape.label.split(':');
          const aspectRatio = parseInt(parts[0]) / parseInt(parts[1]);

          if (dragHandle.value.includes('left') || dragHandle.value.includes('right')) {
            proposedBox.height = proposedBox.width / aspectRatio;
          } else {
            proposedBox.width = proposedBox.height * aspectRatio;
          }
          if (dragHandle.value.includes('top')) {
            proposedBox.top = initialCropBoxData.top + (initialCropBoxData.height - proposedBox.height);
          }
          if (dragHandle.value.includes('left')) {
            proposedBox.left = initialCropBoxData.left + (initialCropBoxData.width - proposedBox.width);
          }
        }
      }

      // Largest t in [0,1] toward the proposed box that still fits (closed form).
      // t === 1 applies the full proposal; t < 1 glides the handle to the exact
      // boundary instead of snapping back. Min size (10px) is enforced inside.
      const t = maxResizeT(
        initialCropBoxData, proposedBox,
        geo.cx, geo.cy, geo.cos, geo.sin, geo.hw, geo.hh, 10,
      );
      cropBox.value = {
        left: initialCropBoxData.left + t * (proposedBox.left - initialCropBoxData.left),
        top: initialCropBoxData.top + t * (proposedBox.top - initialCropBoxData.top),
        width: initialCropBoxData.width + t * (proposedBox.width - initialCropBoxData.width),
        height: initialCropBoxData.height + t * (proposedBox.height - initialCropBoxData.height),
      };
    }

    // The image only moves in the cropBoxFixed 'move' case; otherwise reuse the
    // drag-start rects to skip two forced reflows per frame.
    const imageMoved = cropBoxFixed.value && dragHandle.value === 'move';
    updateCropFromCropBox(
      imageMoved ? null : { imageRect: initialImageRect, containerRect: cRect },
    );
  };

  // Coalesce mousemove into one solve per animation frame (pointer events can
  // arrive faster than the display refresh on high-Hz mice / trackpads).
  let rafId = 0;
  let lastEvent: MouseEvent | null = null;
  const onMouseMove = (e: MouseEvent) => {
    lastEvent = e;
    if (rafId) return;
    rafId = requestAnimationFrame(() => {
      rafId = 0;
      if (lastEvent) doDrag(lastEvent);
    });
  };

  const stopDrag = () => {
    if (rafId) {
      cancelAnimationFrame(rafId);
      rafId = 0;
    }
    // Apply the final pointer position synchronously so no pending frame is lost.
    if (lastEvent) {
      doDrag(lastEvent);
      lastEvent = null;
    }
    if (cropBoxFixed.value && dragHandle.value === 'move') {
      enableTransition.value = true;
    }
    isDragging.value = false;
    window.removeEventListener('mousemove', onMouseMove);
    window.removeEventListener('mouseup', stopDrag);
  };

  window.addEventListener('mousemove', onMouseMove);
  window.addEventListener('mouseup', stopDrag);
};

function handleKeyDown(event: KeyboardEvent) {
  if (!uiStore.isInputActive('EditImage')) return;

  switch (event.key) {
    case 'ArrowLeft':
      if (activeEditorTab.value === 'adjust' && !isProcessing.value && cropStatus.value !== 1) {
        movePresetSelection(-1);
        event.preventDefault();
        event.stopPropagation();
      }
      break;
    case 'ArrowRight':
      if (activeEditorTab.value === 'adjust' && !isProcessing.value && cropStatus.value !== 1) {
        movePresetSelection(1);
        event.preventDefault();
        event.stopPropagation();
      }
      break;
    case 'Enter':
      if (isProcessing.value) break;
      if (cropStatus.value === 1) {
        clickDoCrop();
      } else {
        clickSave();
      }
      event.preventDefault();
      event.stopPropagation();
      break;
    case 'Escape':
      if (showDiffPreview.value) {
        showDiffPreview.value = false;
      } else if (cropStatus.value === 1) {
        clickCancelCrop();
      } else {
        clickCancel();
      }
      event.preventDefault();
      event.stopPropagation();
      break;
    case ' ':
      if (cropStatus.value === 1) {
        toggleCropBoxFixed();
        event.preventDefault();
        event.stopPropagation();
      }
      break;
    default:
      break;
  }
}

const clickCancel = () => {
  discardIfNeeded(() => {
    if (uiStore.activeAdjustments.filePath === fileInfo.value?.file_path) {
      uiStore.clearActiveAdjustments();
    }
    void closeEditorWindow();
  });
};

function closeSaveDropdown() {
  (document.activeElement as HTMLElement)?.blur();
}

function movePresetSelection(direction: number) {
  const currentIndex = presetOptions.value.findIndex(option => option.value === selectedPreset.value);
  if (currentIndex === -1) return;
  const nextIndex = Math.max(0, Math.min(presetOptions.value.length - 1, currentIndex + direction));
  selectedPreset.value = presetOptions.value[nextIndex].value;
}

const setEditParams = (destFilePath: string, outputFormat: string) => {
  return {
    sourceFilePath: fileInfo.value.file_path,
    rawDisplayOptions: editingRawOptions && { ...editingRawOptions },
    inputWidth: imageWidth.value,
    inputHeight: imageHeight.value,
    destFilePath,
    outputFormat,
    quality: [90, 80, 60][config.imageEditor.quality] || 80,
    orientation: fileInfo.value.e_orientation || 1,
    flipHorizontal: isFlippedX.value,
    flipVertical: isFlippedY.value,
    rotate: ((rotate.value % 360) + 360) % 360,
    cropAngle: cropAngle.value,
    crop: {
      x: crop.value.left,
      y: crop.value.top,
      width: crop.value.width,
      height: crop.value.height,
    },
    resize: {
      width: resizeOutput.value.hasResize ? resizeOutput.value.width : null,
      height: resizeOutput.value.hasResize ? resizeOutput.value.height : null,
    },
    filter: selectedFilter.value || null,
    brightness: brightness.value !== 0 ? brightness.value : null,
    contrast: contrast.value !== 0 ? contrast.value : null,
    blur: blur.value > 0 ? blur.value : null,
    hue_rotate: hue.value !== 0 ? hue.value : null,
    saturation: saturation.value !== 100 ? saturation.value / 100.0 : null,
  };
};

async function applyVersion(version: EditVersion | null) {
  clearCrop();
  resetAdjustments();
  const p = version?.adjustments;
  rotate.value = p?.rotate ?? initialDisplayRotate.value;
  isFlippedX.value = p?.flipHorizontal ?? false;
  isFlippedY.value = p?.flipVertical ?? false;
  brightness.value = p?.brightness ?? 0;
  contrast.value = p?.contrast ?? 0;
  saturation.value = (p?.saturation ?? 1) * 100;
  hue.value = p?.hue_rotate ?? 0;
  blur.value = p?.blur ?? 0;
  selectedFilter.value = p?.filter || '';
  const restoredPreset = resolvePresetKey({
    brightness: brightness.value, contrast: contrast.value, saturation: saturation.value,
    hue: hue.value, blur: blur.value, filter: selectedFilter.value,
  });
  skipNextCustomPresetLoad = restoredPreset === 'custom';
  selectedPreset.value = restoredPreset;
  if (p?.crop.width && p.crop.height) {
    cropAngle.value = p.cropAngle;
    crop.value = { left: p.crop.x, top: p.crop.y, width: p.crop.width, height: p.crop.height };
    cropStatus.value = 1;
  }
  await nextTick();
  fitImageToContainer();
  await nextTick();
  if (cropStatus.value === 1) {
    imageRectOriginal.value = imageRef.value?.getBoundingClientRect() || null;
    updateCropBoxFromCrop();
    clickDoCrop();
  }
  await nextTick();
  resetResize();
  if (p?.resize.width && p.resize.height) {
    resizeWidthInput.value = String(p.resize.width);
    resizeHeightInput.value = String(p.resize.height);
    keepAspectRatio.value = Math.abs(p.resize.width / p.resize.height - resizeAspectRatio.value) < 0.001;
    syncResizePercentage();
  }
  await nextTick();
  savedControlState = JSON.stringify(setEditParams('', ''));
}

function hasUnsavedChanges() {
  return !!savedControlState && savedControlState !== JSON.stringify(setEditParams('', ''));
}

function discardIfNeeded(action: () => void) {
  if (hasUnsavedChanges()) {
    pendingDiscard.value = action;
  } else action();
}

function confirmDiscard() {
  const action = pendingDiscard.value;
  pendingDiscard.value = null;
  action?.();
}

async function changeVersion(change: Record<string, unknown>) {
  const current = versionState.value;
  if (!current || isSaving.value) return;
  isSaving.value = true;
  try {
    const updated = await invoke<VersionState>('change_image_version', {
      libraryId: libConfig._libraryId, fileId: fileInfo.value.id,
      expectedRevision: current.revision, expectedSourceRevision: current.sourceRevision, change,
      thumbnailSize: config.settings.thumbnailSize,
    });
    versionState.value = updated;
    const filePath = fileInfo.value.file_path;
    uiStore.updateFileVersion(filePath);
    uiStore.clearActiveAdjustments();
    sendToParent({ type: 'success', sourceFileId: editorTargetId.value, editedFileId: fileInfo.value.id,
      saveAsNew: false, nonDestructive: true, filePath, libraryId: libConfig._libraryId, warning: updated.warning });
  } catch (error) {
    versionError.value = String(error);
  } finally {
    isSaving.value = false;
  }
}

function revertToOriginal() {
  discardIfNeeded(() => { void changeVersion({ action: 'restore', id: null }); });
}

const executeSave = async (sourceFileId: number, params: ReturnType<typeof setEditParams>) => {
  let success = false;
  const { sourceFilePath, destFilePath } = params;
  const saveAsNew = destFilePath !== sourceFilePath;
  try {
    success = await editImage(params);
  } finally {
    isSaving.value = false;
    if (success) {
      uiStore.updateFileVersion(sourceFilePath);
      if (saveAsNew) {
        uiStore.updateFileVersion(destFilePath);
      }
      if (uiStore.activeAdjustments.filePath === sourceFilePath) {
        uiStore.clearActiveAdjustments();
      }
      sendToParent({ type: 'success', sourceFileId, saveAsNew, filePath: destFilePath, libraryId: libConfig._libraryId });
    } else {
      sendToParent({ type: 'failed', sourceFileId, libraryId: libConfig._libraryId });
    }
  }
};

const clickSave = async () => {
  if (cropStatus.value === 1 || isProcessing.value || pendingDiscard.value) return;

  const sourceFileId = editorTargetId.value;
  const sourceFilePath = fileInfo.value.file_path;
  if (effectiveSaveAsNew.value) {
    const params = setEditParams('', getSelectedOutputFormat());
    const folderPath = getFolderPath(sourceFilePath);
    const baseName = newFileName.value;
    isSaving.value = true;
    try {
      let counter = 1;
      let candidatePath = getFullPath(folderPath, combineFileName(`${baseName}_${counter}`, params.outputFormat));

      while (await checkFileExists(candidatePath)) {
        counter++;
        candidatePath = getFullPath(folderPath, combineFileName(`${baseName}_${counter}`, params.outputFormat));
      }

      params.destFilePath = candidatePath;
    } catch {
      isSaving.value = false;
      sendToParent({ type: 'failed', sourceFileId });
      return;
    }
    await executeSave(sourceFileId, params);
  } else {
    await changeVersion({ action: 'save', params: setEditParams('', ''), base_version_id: versionState.value?.state.activeVersionId || null });
  }
};

</script>

<style scoped>
.crop-box-active {
  position: absolute;
  border: 1px solid #fff;
  box-shadow: 0 0 0 9999px color-mix(in srgb, var(--color-base-200) 80%, transparent);
  box-sizing: border-box;
  will-change: transform;
  transition: all 0.3s ease;
}

.crop-box-done {
  position: absolute;
  box-shadow: 0 0 0 9999px var(--color-base-200);
  box-sizing: border-box;
  will-change: transform;
}

.no-transition {
  transition: none !important;
}

.drag-handle {
  position: absolute;
  width: 10px;
  height: 10px;
  background-color: #fff;
  border: 1px solid #000;
  box-sizing: border-box;
}

.top-left {
  top: -5px;
  left: -5px;
  cursor: nwse-resize;
}

.top {
  top: -5px;
  left: 50%;
  transform: translateX(-50%);
  cursor: ns-resize;
}

.top-right {
  top: -5px;
  right: -5px;
  cursor: nesw-resize;
}

.left {
  top: 50%;
  left: -5px;
  transform: translateY(-50%);
  cursor: ew-resize;
}

.right {
  top: 50%;
  right: -5px;
  cursor: ew-resize;
}

.bottom-left {
  bottom: -5px;
  left: -5px;
  cursor: nesw-resize;
}

.bottom {
  bottom: -5px;
  left: 50%;
  transform: translateX(-50%);
  cursor: ns-resize;
}

.bottom-right {
  bottom: -5px;
  right: -5px;
  cursor: nwse-resize;
}

.grid-line-h,
.grid-line-v {
  position: absolute;
  background-color: rgba(255, 255, 255, 0.2);
}

.grid-line-h {
  width: 100%;
  height: 1px;
  left: 0;
}

.grid-line-v {
  width: 1px;
  height: 100%;
  top: 0;
}

.grid-line-h-1 {
  top: 33.33%;
}

.grid-line-h-2 {
  top: 66.66%;
}

.grid-line-v-1 {
  left: 33.33%;
}

.grid-line-v-2 {
  left: 66.66%;
}

.crop-dimensions-display {
  position: absolute;
  bottom: 10px;
  left: 50%;
  transform: translateX(-50%);
  background-color: rgba(0, 0, 0, 0.5);
  color: rgba(255, 255, 255, 0.85);
  padding: 2px 8px;
  border-radius: 14px;
  white-space: nowrap;
}
</style>
