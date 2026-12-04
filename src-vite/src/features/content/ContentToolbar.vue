<template>
  <div class="flex shrink-0 items-center">
    <ToolbarSearch ref="toolbarSearchRef" v-model="libConfig.search.searchText" :scope="contentTitle || $t('library.all_files')" :disabled="isScanStreamingMode" />
    <FilterPanel
      :type="activeFileTypeMask"
      :types="fileTypeOptions"
      :disabled="isBrowserFilterDisabled"
      :result-count="browserFilterMatched"
      :baseline="browserFilterBaseline"
      @type="emit('setBrowserFileType', $event)"
      @open="emit('browserFilterOpen', $event)"
    />

    <ContextMenu
      :iconMenu="toolbarSortOrder === 0 ? IconSortingAsc : IconSortingDesc"
      :tooltip="sortGroupTooltip"
      :menuItems="sortGroupMenuItems"
      :disabled="isSortControlDisabled"
    />

    <div class="flex flex-row items-center">
      <IconSeparator class="t-icon-size t-text-muted" />

      <div class="group flex shrink-0 flex-row items-center gap-2 px-2">
        <TButton :tooltip="$t('settings.grid.size')">
          <SliderInput
            v-model="gridSizePosition"
            :min="0"
            :max="100"
            :step="1"
            label=""
            :slider_width="80"
            :disabled="isMapView"
          />
        </TButton>
      </div>

      <TButton
        :icon="[IconCard, IconTile, IconJustified, IconJustified][config.settings.grid.style]"
        :iconStyle="{ transform: `rotate(${config.settings.grid.style === 3 ? 90 : 0}deg)` }"
        :tooltip="gridStyleTooltip"
        :selected="isGridLayoutView"
        :disabled="tempViewMode === 'map'"
        @click="emit('cycleGridStyle')"
      />

      <TButton
        :icon="IconFilmstrip"
        :iconStyle="{
          transform: `rotate(${config.settings.grid.previewPosition === 0 ? 180 : (config.settings.grid.previewPosition === 2 ? 90 : (config.settings.grid.previewPosition === 3 ? 270 : 0))}deg)`,
          transition: 'transform 0.3s ease-in-out',
        }"
        :tooltip="filmstripTooltip"
        :selected="isFilmstripView"
        :disabled="tempViewMode === 'map'"
        @click="emit('toggleFilmstrip')"
      />

      <TButton
        :icon="IconMapDefault"
        :tooltip="$t('sidebar.map')"
        :selected="isMapView"
        @click="emit('toggleMap')"
      />

      <IconSeparator class="t-icon-size t-text-muted" />
      <TButton
        :icon="IconMultiSelect"
        :tooltip="$t('info_panel.bulk_actions')"
        :selected="selectionPanelOpen"
        :disabled="isScanStreamingMode || isMapVisible"
        @click="emit('toggleSelect')"
      />

      <TButton
        :icon="IconSimilar"
        :tooltip="$t('info_panel.dedup.title')"
        :selected="isDedupPanelOpen"
        :disabled="isScanStreamingMode"
        @click="emit('toggleDedup')"
      />

      <TButton
        :icon="IconInformation"
        :tooltip="$t('toolbar.tooltip.info')"
        :shortcut="infoShortcut"
        :selected="isInfoPanelOpen"
        @click="emit('toggleInfo')"
      />
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, ref } from 'vue';
import {
  IconCard,
  IconFilmstrip,
  IconInformation,
  IconJustified,
  IconMapDefault,
  IconMultiSelect,
  IconSeparator,
  IconSimilar,
  IconSortingAsc,
  IconSortingDesc,
  IconTile,
} from '@/shared/lib/icons';
import ToolbarSearch from '@/features/content/ToolbarSearch.vue';
import FilterPanel from '@/features/content/FilterPanel.vue';
import ContextMenu from '@/components/ui/ContextMenu.vue';
import SliderInput from '@/components/ui/SliderInput.vue';
import TButton from '@/components/ui/TButton.vue';
import { config, libConfig } from '@/app/config';

const props = defineProps<{
  contentTitle: string;
  isScanStreamingMode: boolean;
  activeFileTypeMask: number;
  fileTypeOptions: any[];
  isBrowserFilterDisabled: boolean;
  browserFilterMatched: number | null;
  browserFilterBaseline: number | null;
  sortGroupTooltip: string;
  sortGroupMenuItems: any[];
  isSortControlDisabled: boolean;
  gridStyleTooltip: string;
  filmstripTooltip: string;
  isMapView: boolean;
  isMapVisible: boolean;
  tempViewMode: string;
  isGridLayoutView: boolean;
  isFilmstripView: boolean;
  selectionPanelOpen: boolean;
  isDedupPanelOpen: boolean;
  isInfoPanelOpen: boolean;
  infoShortcut: string;
}>();

const emit = defineEmits<{
  browserFilterOpen: [open: boolean];
  setBrowserFileType: [type: number];
  cycleGridStyle: [];
  toggleFilmstrip: [];
  toggleMap: [];
  toggleSelect: [];
  toggleDedup: [];
  toggleInfo: [];
}>();

const gridSizePosition = defineModel<number>('gridSizePosition', { required: true });
const toolbarSortOrder = computed(() => Number(config.search.sortOrder || 0));
const toolbarSearchRef = ref<InstanceType<typeof ToolbarSearch>>();

function focus() {
  toolbarSearchRef.value?.focus();
}

defineExpose({ focus });
</script>
