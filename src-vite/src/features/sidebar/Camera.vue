<template>

  <div class="sidebar-panel">
    <div class="sidebar-panel-header">
      <div class="sidebar-header-tabs flex-1" role="tablist" :aria-label="props.titlebar">
        <button
          v-for="tab in cameraTabs"
          :key="tab.value"
          type="button"
          role="tab"
          class="sidebar-header-tab"
          :class="{ 'tab-active': activeTab === tab.value }"
          :aria-selected="activeTab === tab.value"
          @click="setActiveTab(tab.value)"
        >
          {{ tab.label }}<template v-if="tab.count > 0"> ({{ tab.count.toLocaleString() }})</template>
        </button>
      </div>
      <SortMenuButton v-model="config.settings.cameraSort" kind="category" />
    </div>

    <!-- search -->
    <div v-if="activeItems.length > 0" class="mx-1 mb-2 px-1 shrink-0">
      <TSearchInput
        v-model="search"
        maxlength="255"
        :placeholder="activeTab === 'lens' ? $t('menu.camera_panel.lens_search') : $t('menu.camera_panel.camera_search')"
      />
    </div>

    <!-- Display message if no data are found -->
    <div v-else-if="!isLoadingCameraInfo" class="mt-2 px-2 flex flex-col items-center justify-center t-text-muted">
      <span class="text-sm text-center">{{ search ? (activeTab === 'lens' ? $t('tooltip.not_found.lens') : $t('tooltip.not_found.camera')) : $t('tooltip.not_found.camera_hint') }}</span>
    </div>
  </div>

</template>


<script setup lang="ts">

import { ref, onMounted, onUnmounted, computed, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { getLocaleMessages } from '@/shared/lib/localeMessages';
import { fileInfoRevision } from '@/features/file-actions/lib/fileInfoRefresh';
import { config, libConfig } from '@/app/config';
import { getCameraInfo, getLensInfo } from '@/shared/api';
import { useLibraryChangeRefresh } from '@/composables/useLibraryChangeRefresh';
import { SIDEBAR } from '@/shared/lib/constants';
import { IconCamera, IconCameraAperture, IconRight } from '@/shared/lib/icons';
import SortMenuButton from '@/components/ui/SortMenuButton.vue';

const props = defineProps({
  titlebar: {
    type: String,
    required: true
  }
});

const { locale, messages } = useI18n();
const localeMsg = computed(() => getLocaleMessages(messages.value, locale.value));
const cameras = ref<any[]>([]);
const lenses = ref<any[]>([]);
const search = ref('');
const isLoadingCameraInfo = ref(true);
let isCameraMounted = true;
let cameraRequestVersion = 0;

onUnmounted(() => {
  isCameraMounted = false;
  cameraRequestVersion++;
});

const activeTab = computed(() => {
  return config.camera.isCamera ? 'camera' : 'lens';
});

const activeItems = computed(() => {
  return activeTab.value === 'lens' ? lenses.value : cameras.value;
});

// Search mirrors the Tags behavior: a make (first-level) match keeps all its
// models; otherwise keep the item with only the matching models (and parallel
// counts). Shared by the list and the tab counts.
const searchQuery = computed(() => search.value.trim().toLowerCase());
const hasSearch = computed(() => !!search.value.trim());
function filterBySearch(items: any[], q: string) {
  if (!q) return items;
  const out: any[] = [];
  for (const item of items) {
    if (String(item.make || '').toLowerCase().includes(q)) { out.push(item); continue; }
    const models = Array.isArray(item.models) ? item.models : [];
    const counts = Array.isArray(item.counts) ? item.counts : [];
    const keep: number[] = [];
    models.forEach((m: string, i: number) => { if (String(m).toLowerCase().includes(q)) keep.push(i); });
    if (keep.length > 0) {
      out.push({ ...item, models: keep.map((i) => models[i]), counts: keep.map((i) => counts[i]) });
    }
  }
  return out;
}
const filteredCameras = computed(() => filterBySearch(cameras.value, searchQuery.value));
const filteredLenses = computed(() => filterBySearch(lenses.value, searchQuery.value));

const cameraTabs = computed(() => [
  {
    value: 'camera' as const,
    label: localeMsg.value.menu.camera_panel?.camera_title || 'Cameras',
    count: filteredCameras.value.reduce((s: number, c: any) => s + (Array.isArray(c.models) ? c.models.length : 0), 0),
  },
  {
    value: 'lens' as const,
    label: localeMsg.value.menu.camera_panel?.lens_title || 'Lenses',
    count: filteredLenses.value.reduce((s: number, l: any) => s + (Array.isArray(l.models) ? l.models.length : 0), 0),
  },
]);

// Backend returns items already ordered by cameraSort (shared by the camera
// and lens tabs); the search box filters client-side, and the tab counts follow.
const sortedItems = computed(() => (activeTab.value === 'lens' ? filteredLenses.value : filteredCameras.value));

onMounted(async () => {
  await loadCameraInfo();
  expandSelectedItem(cameras.value, libConfig.camera.make, libConfig.camera.model);
  expandSelectedItem(lenses.value, libConfig.camera.lensMake, libConfig.camera.lensModel);
});

// Keep the current filter even if its last file moves out of this category.
watch(fileInfoRevision, async () => {
  if (libConfig.activePane === 'main' && config.main.sidebarIndex === SIDEBAR.CAMERA) await loadCameraInfo(true);
});
useLibraryChangeRefresh(() => loadCameraInfo(true));

// Only refresh the active view. Inactive panel data is refreshed on re-entry.
watch(() => [config.settings.cameraSort], async () => {
  if (libConfig.activePane === 'main' && config.main.sidebarIndex === SIDEBAR.CAMERA) await loadCameraInfo();
});

watch(() => [config.main.sidebarIndex, libConfig.activePane], async () => {
  if (libConfig.activePane === 'main' && config.main.sidebarIndex === SIDEBAR.CAMERA) await loadCameraInfo();
});

async function loadCameraInfo(preserveFilter = false) {
  const requestVersion = ++cameraRequestVersion;
  const libraryId = libConfig._libraryId;
  isLoadingCameraInfo.value = true;
  try {
    const [fetchedCameras, fetchedLenses] = await Promise.all([
      getCameraInfo(config.settings.cameraSort),
      getLensInfo(config.settings.cameraSort),
    ]);
    if (!isCameraMounted || requestVersion !== cameraRequestVersion || libraryId !== libConfig._libraryId) return;

    if (fetchedCameras) {
      cameras.value = fetchedCameras.map((camera: any) => ({ ...camera, is_expanded: false }));
      restoreExpandedItem(cameras.value, libConfig.camera.make, libConfig.camera.model);
    }
    if (fetchedLenses) {
      lenses.value = fetchedLenses.map((lens: any) => ({ ...lens, is_expanded: false }));
      restoreExpandedItem(lenses.value, libConfig.camera.lensMake, libConfig.camera.lensModel);
    }
    if (!preserveFilter) validateSelections();
  } finally {
    if (isCameraMounted && requestVersion === cameraRequestVersion) {
      isLoadingCameraInfo.value = false;
    }
  }
}

function restoreExpandedItem(items: any[], selectedMake: string | null, selectedModel: string | null) {
  if (!selectedMake) return;

  const item = items.find(data => data.make === selectedMake);
  if (!item) return;

  item.is_expanded = true;

  if (selectedModel && !item.models.includes(selectedModel)) {
    if (items === cameras.value) {
      libConfig.camera.model = null;
    } else {
      libConfig.camera.lensModel = null;
    }
  }
}

function setActiveTab(tab: 'camera' | 'lens') {
  config.camera.isCamera = tab === 'camera';
}

function isMakeSelected(make: string) {
  if (activeTab.value === 'lens') {
    return libConfig.camera.lensMake === make && !libConfig.camera.lensModel;
  }
  return libConfig.camera.make === make && !libConfig.camera.model;
}

function isModelSelected(model: string) {
  if (activeTab.value === 'lens') {
    return libConfig.camera.lensModel === model;
  }
  return libConfig.camera.model === model;
}

function clickExpand(item: any) {
  item.is_expanded = !item.is_expanded;
}

function clickMake(item: any) {
  if (activeTab.value === 'lens') {
    libConfig.camera.lensMake = item.make;
    libConfig.camera.lensModel = null;
  } else {
    libConfig.camera.make = item.make;
    libConfig.camera.model = null;
  }
  item.is_expanded = true;
}

function clickModel(make: string, model: string) {
  if (activeTab.value === 'lens') {
    libConfig.camera.lensMake = make;
    libConfig.camera.lensModel = model;
  } else {
    libConfig.camera.make = make;
    libConfig.camera.model = model;
  }
}

function expandSelectedItem(items: any[], selectedMake: string | null, selectedModel: string | null) {
  if (!selectedMake || !selectedModel) return;
  const item = items.find(data => data.make === selectedMake);
  if (item) item.is_expanded = true;
}

function validateSelections() {
  if (cameras.value.length === 0) {
    libConfig.camera.make = null;
    libConfig.camera.model = null;
  } else if (libConfig.camera.make) {
    const hasMake = cameras.value.some(camera => camera.make === libConfig.camera.make);
    if (!hasMake) {
      libConfig.camera.make = null;
      libConfig.camera.model = null;
    }
  }

  if (lenses.value.length === 0) {
    libConfig.camera.lensMake = null;
    libConfig.camera.lensModel = null;
    if (activeTab.value === 'lens') {
      config.camera.isCamera = true;
    }
  } else if (libConfig.camera.lensMake) {
    const hasLensMake = lenses.value.some(lens => lens.make === libConfig.camera.lensMake);
    if (!hasLensMake) {
      libConfig.camera.lensMake = null;
      libConfig.camera.lensModel = null;
    }
  }
}

</script>
