<template>
  <ModalDialog
    class="w-135"
    :scrollable="false"
    :title="dialogHeader.title"
    :subtitle="dialogHeader.subtitle"
    position-key="edit-capture-metadata"
    @cancel="close"
  >
    <form
      class="flex flex-col gap-3 min-h-0 max-h-[75vh] overflow-hidden"
      @submit.prevent="save"
    >
      <div v-if="mode === 'date'" role="tablist" class="mx-1 flex gap-6 border-b border-base-content/10" :aria-label="dialogHeader.title">
        <button
          v-for="option in actionOptions"
          :key="option.value"
          type="button"
          role="tab"
          class="-mb-px cursor-pointer border-b-2 pb-2 text-sm transition-colors"
          :class="action === option.value
            ? 'border-primary text-base-content/70'
            : 'border-transparent text-base-content/50 hover:text-base-content/70'"
          :aria-selected="action === option.value"
          @click="action = option.value"
        >
          {{ option.label }}
        </button>
      </div>

      <div
        v-if="mode === 'date'"
        class="flex flex-col gap-3 min-h-0 overflow-y-auto [scrollbar-width:none] [&::-webkit-scrollbar]:hidden rounded-box p-3 bg-base-300/30 border border-base-content/5"
      >
        <div v-if="action === 'set'" class="flex flex-col gap-1.5">
          <span class="text-xs text-base-content/70">{{ $t('file_info.taken_at') }}</span>
          <DatePicker
            ref="primaryInput"
            v-model="dateInput"
            with-time
            size="sm"
            :disabled="saving"
            @confirm="save"
          />
        </div>

        <div v-else-if="action === 'shift'" class="flex flex-col gap-3">
          <div class="flex items-center gap-2">
            <button
              type="button"
              class="btn btn-xs rounded-field"
              :class="shiftDirection > 0 ? 'btn-primary' : 'btn-ghost text-base-content/70'"
              @click="shiftDirection = 1"
            >
              {{ $t('file_info.capture_edit.shift_forward') }}
            </button>
            <button
              type="button"
              class="btn btn-xs rounded-field"
              :class="shiftDirection < 0 ? 'btn-primary' : 'btn-ghost text-base-content/70'"
              @click="shiftDirection = -1"
            >
              {{ $t('file_info.capture_edit.shift_backward') }}
            </button>
          </div>
          <div class="grid grid-cols-4 gap-2">
            <label v-for="unit in shiftUnits" :key="unit.key" class="flex flex-col gap-1">
              <span class="text-xs text-base-content/50">{{ unit.label }}</span>
              <input
                v-model.number="shiftValues[unit.key]"
                type="number"
                min="0"
                step="1"
                class="input input-sm input-bordered w-full text-sm text-base-content"
                @keydown="$event.key !== 'Escape' && $event.stopPropagation()"
              />
            </label>
          </div>
          <div v-if="shiftPreview" class="text-xs text-base-content/70 bg-base-100/50 rounded-box px-2.5 py-2 border border-base-content/5">
            {{ shiftPreview }}
          </div>
        </div>
      </div>

      <div v-else class="flex flex-col gap-3 min-h-0">
        <!-- Place search -->
        <div class="relative">
          <SearchInput
            ref="locationSearchInput"
            v-model="searchQuery"
            :placeholder="$t('file_info.capture_edit.search_location_placeholder')"
            :disabled="saving"
            @focus="searchOpen = searchQuery.trim().length > 0"
            @blur="searchOpen = false"
            @keydown="onSearchKeyDown"
          />
          <div
            v-if="searchOpen && (searchResults.length > 0 || (searchDone && searchQuery.trim().length >= 2))"
            class="absolute left-0 right-0 top-full mt-1 z-[1100] max-h-52 overflow-y-auto rounded-box border border-base-content/10 bg-base-100 shadow-lg py-1"
          >
            <button
              v-for="(item, idx) in searchResults"
              :key="`${item.geo_cc}-${item.geo_admin1}-${item.geo_name}-${item.latitude}-${item.longitude}`"
              type="button"
              class="flex w-full items-center justify-between gap-2 px-3 py-1.5 text-left text-xs transition-colors cursor-pointer"
              :class="idx === activeSearchIndex ? 'bg-primary/15 text-base-content' : 'text-base-content/80 hover:bg-base-content/5'"
              @mousedown.prevent="selectSearchResult(item)"
            >
              <span class="flex items-center gap-1.5 min-w-0">
                <IconLocation class="w-3.5 h-3.5 shrink-0 text-base-content/45" />
                <span class="font-medium truncate">{{ getLocalizedCity(item.geo_cc, item.geo_name, locale) }}</span>
                <span v-if="formatSearchSubtext(item)" class="text-base-content/50 truncate">
                  {{ formatSearchSubtext(item) }}
                </span>
              </span>
              <span class="shrink-0 text-[11px] tabular-nums text-base-content/40">
                {{ item.latitude.toFixed(2) }}, {{ item.longitude.toFixed(2) }}
              </span>
            </button>
            <div
              v-if="!searchResults.length && searchDone"
              class="px-3 py-2 text-xs text-base-content/50"
            >
              {{ $t('file_info.capture_edit.no_location_results') }}
            </div>
          </div>
        </div>

        <!-- Combined Latitude, Longitude & optional Altitude input -->
        <div class="grid grid-cols-[1fr_8rem] gap-3">
          <label class="flex flex-col gap-1">
            <span class="text-xs text-base-content/60">
              {{ $t('file_info.capture_edit.latitude') }}, {{ $t('file_info.capture_edit.longitude') }}
            </span>
            <input
              ref="coordsInputRef"
              v-model="coordsInput"
              type="text"
              placeholder="31.324600, 120.629300"
              class="input input-sm input-bordered w-full text-sm tabular-nums text-base-content"
              :class="{ 'input-error': coordsInputInvalid }"
              :disabled="saving"
              @input="onCoordInput"
              @keydown="$event.key !== 'Escape' && $event.stopPropagation()"
            />
          </label>
          <label class="flex flex-col gap-1">
            <span class="text-xs text-base-content/60">
              {{ $t('file_info.capture_edit.altitude') }} (m)
            </span>
            <input
              v-model="altitudeInput"
              type="text"
              inputmode="decimal"
              placeholder="0"
              class="input input-sm input-bordered w-full text-sm tabular-nums text-base-content"
              :class="{ 'input-error': altitudeInputInvalid }"
              :disabled="saving"
              @input="pendingReset = false"
              @keydown="$event.key !== 'Escape' && $event.stopPropagation()"
            />
          </label>
        </div>

        <!-- Resolved location preview / hint -->
        <div class="flex items-center min-w-0 min-h-5 px-0.5">
          <Breadcrumb
            v-if="pickedCoords && locationBreadcrumbs.length"
            :icon="IconLocation"
            :items="locationBreadcrumbs"
            size="small"
            disabled
          />
          <span v-else class="text-xs text-base-content/45 truncate">
            {{ $t('file_info.capture_edit.pick_gps_hint') }}
          </span>
        </div>

        <div class="relative h-72 rounded-box overflow-hidden border border-base-content/5">
          <MapView
            :lat="pickedCoords?.latitude ?? null"
            :lon="pickedCoords?.longitude ?? null"
            :initial-lat="lastPickedLocation?.latitude ?? null"
            :initial-lon="lastPickedLocation?.longitude ?? null"
            :initial-zoom="lastPickedLocation?.zoom ?? 10"
            :label="geoPreview?.geo_name || files[0]?.geo_name || files[0]?.name || 'Lap'"
            :editable="true"
            @pick="onMapPick"
            @zoom="pickedZoom = $event"
          />
        </div>
      </div>

      <p v-if="errorMessage" class="px-1 text-xs text-error">{{ errorMessage }}</p>

      <div class="flex items-center justify-end gap-4 shrink-0">
        <div class="mr-auto flex items-center gap-2">
          <button
            type="button"
            class="t-button-default"
            :disabled="saving || resetting"
            :title="$t('file_info.reset_to_original_hint')"
            @click="resetToOriginal"
          >
            {{ $t('file_info.reset') }}
          </button>
          <button
            type="button"
            class="t-button-default"
            :disabled="saving || resetting || (mode === 'gps' ? (!pickedCoords && !coordsInput.trim() && !altitudeInput.trim()) : !dateInput)"
            @click="clearValue"
          >
            {{ $t('file_info.clear') }}
          </button>
        </div>
        <button type="button" class="t-button-default" :disabled="saving" @click="close">
          {{ $t('msgbox.cancel') }}
        </button>
        <button type="submit" class="t-button-primary" :disabled="saving || resetting || !canSave">
          {{ $t('msgbox.save') }}
        </button>
      </div>
    </form>
  </ModalDialog>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import Breadcrumb from '@/components/Breadcrumb.vue';
import ModalDialog from '@/components/ModalDialog.vue';
import DatePicker from '@/components/DatePicker.vue';
import MapView from '@/components/MapView.vue';
import SearchInput from '@/components/SearchInput.vue';
import { IconLocation } from '@/common/icons';
import { libConfig } from '@/common/config';
import { editCaptureMetadata, previewGeoLocation, previewNativeCapture, searchGeoLocations } from '@/common/api';
import { getLocalizedAdmin1, getLocalizedCity } from '@/common/geoI18n';
import {
  computeShiftOffsetSeconds,
  loadLastPickedLocation,
  localInputValueToTimestamp,
  saveLastPickedLocation,
  timestampToLocalInputValue,
} from '@/common/captureMetadata';
import { buildLocationBreadcrumbs, formatSelectionDialogHeader, formatTimestamp, getCountryName } from '@/common/utils';
import { useUIStore } from '@/stores/uiStore';

const props = defineProps<{
  files: Record<string, any>[];
  mode: 'date' | 'gps';
  focusField?: 'search' | 'coords';
}>();

const emit = defineEmits(['saved', 'cancel']);
const { locale, t } = useI18n();
const uiStore = useUIStore();

const libraryId = libConfig._libraryId;
const files = [...props.files];
const fileIds = files.map(file => Number(file.id));

const action = ref<'set' | 'shift'>('set');
const saving = ref(false);
const resetting = ref(false);
const pendingReset = ref(false);
const errorMessage = ref('');
const primaryInput = ref<InstanceType<typeof DatePicker> | null>(null);
const locationSearchInput = ref<InstanceType<typeof SearchInput> | null>(null);
const coordsInputRef = ref<HTMLInputElement | null>(null);

interface GeoSearchItem {
  latitude: number;
  longitude: number;
  geo_name: string;
  geo_admin1: string;
  geo_admin2: string;
  geo_cc: string;
}

const searchQuery = ref('');
const searchResults = ref<GeoSearchItem[]>([]);
const searchOpen = ref(false);
const searchDone = ref(false);
const activeSearchIndex = ref(0);
let searchTimer: ReturnType<typeof setTimeout> | null = null;
let searchSeq = 0;

const firstDatedFile = files.find(file => file.taken_date != null && Number.isFinite(Number(file.taken_date)));
const dateInput = ref(
  timestampToLocalInputValue(firstDatedFile?.taken_date ?? Math.floor(Date.now() / 1000)),
);

const shiftDirection = ref<1 | -1>(1);
const shiftValues = reactive({
  days: 0,
  hours: 0,
  minutes: 0,
  seconds: 0,
});

const firstGpsFile = files.find(
  file => file.gps_latitude != null && file.gps_longitude != null,
);
const lastPickedLocation = loadLastPickedLocation();
const pickedZoom = ref(firstGpsFile ? 13 : (lastPickedLocation?.zoom ?? 10));
const pickedCoords = ref<{ latitude: number; longitude: number } | null>(
  firstGpsFile
    ? {
        latitude: Number(firstGpsFile.gps_latitude),
        longitude: Number(firstGpsFile.gps_longitude),
      }
    : null,
);
function formatCoordsInput(coords: { latitude: number; longitude: number } | null): string {
  return coords ? `${coords.latitude.toFixed(6)}, ${coords.longitude.toFixed(6)}` : '';
}

function parseCoordsInput(raw: string): { latitude: number; longitude: number } | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  const parts = trimmed.split(/[,\s，;]+/).filter(Boolean);
  if (parts.length !== 2) return null;
  const lat = Number(parts[0]);
  const lon = Number(parts[1]);
  if (
    !Number.isFinite(lat) || !Number.isFinite(lon)
    || lat < -90 || lat > 90
    || lon < -180 || lon > 180
  ) {
    return null;
  }
  return { latitude: lat, longitude: lon };
}

function formatAltitudeInput(altitude: number | string | null | undefined): string {
  if (altitude == null || altitude === '') return '';
  const num = Number(altitude);
  return Number.isFinite(num) ? String(Number(num.toFixed(2))) : '';
}

function parseAltitudeInput(raw: string): number | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  const alt = Number(trimmed);
  if (!Number.isFinite(alt) || alt < -12000 || alt > 100000) return null;
  return alt;
}

const coordsInput = ref(formatCoordsInput(pickedCoords.value));
const altitudeInput = ref(formatAltitudeInput(firstGpsFile?.gps_altitude));
const geoPreview = ref<{
  geo_name?: string | null;
  geo_admin1?: string | null;
  geo_admin2?: string | null;
  geo_cc?: string | null;
} | null>(
  firstGpsFile
    ? {
        geo_name: firstGpsFile.geo_name ?? null,
        geo_admin1: firstGpsFile.geo_admin1 ?? null,
        geo_admin2: firstGpsFile.geo_admin2 ?? null,
        geo_cc: firstGpsFile.geo_cc ?? null,
      }
    : null,
);

const dialogHeader = computed(() =>
  formatSelectionDialogHeader(
    props.mode === 'date' ? t('file_info.edit_taken_at') : t('file_info.edit_location_title'),
    t,
    files.length,
    files[0]?.name,
  ),
);

const actionOptions = computed(() => [
  { value: 'set' as const, label: t('file_info.capture_edit.mode_set') },
  { value: 'shift' as const, label: t('file_info.capture_edit.mode_shift') },
]);

const shiftUnits = computed(() => [
  { key: 'days' as const, label: t('file_info.capture_edit.days') },
  { key: 'hours' as const, label: t('file_info.capture_edit.hours') },
  { key: 'minutes' as const, label: t('file_info.capture_edit.minutes') },
  { key: 'seconds' as const, label: t('file_info.capture_edit.seconds') },
]);

const shiftOffsetSeconds = computed(() =>
  computeShiftOffsetSeconds({
    direction: shiftDirection.value,
    days: shiftValues.days,
    hours: shiftValues.hours,
    minutes: shiftValues.minutes,
    seconds: shiftValues.seconds,
  }),
);

const shiftPreview = computed(() => {
  if (!firstDatedFile || shiftOffsetSeconds.value === 0) return '';
  const from = Number(firstDatedFile.taken_date);
  const to = from + shiftOffsetSeconds.value;
  return `${formatTimestamp(from, 'date_time')} -> ${formatTimestamp(to, 'date_time')}`;
});

const locationBreadcrumbs = computed(() => {
  if (!pickedCoords.value) return [];
  return buildLocationBreadcrumbs(geoPreview.value, locale.value);
});

const coordsInputInvalid = computed(() => {
  if (props.mode !== 'gps') return false;
  if (!coordsInput.value.trim()) return Boolean(altitudeInput.value.trim());
  return parseCoordsInput(coordsInput.value) === null;
});

const altitudeInputInvalid = computed(() => {
  if (props.mode !== 'gps') return false;
  if (!altitudeInput.value.trim()) return false;
  return parseAltitudeInput(altitudeInput.value) === null;
});

const canSave = computed(() => {
  if (pendingReset.value) return true;
  if (props.mode === 'date') {
    if (action.value === 'shift') return shiftOffsetSeconds.value !== 0;
    if (!dateInput.value) return Boolean(firstDatedFile);
    return localInputValueToTimestamp(dateInput.value) != null;
  }
  if (coordsInputInvalid.value || altitudeInputInvalid.value) return false;
  return Boolean(pickedCoords.value || firstGpsFile);
});

watch([dateInput, action], () => {
  if (!resetting.value) pendingReset.value = false;
}, { flush: 'sync' });

function formatSearchSubtext(item: GeoSearchItem): string {
  const parts: string[] = [];
  const admin1 = getLocalizedAdmin1(item.geo_cc, item.geo_admin1, locale.value);
  const city = getLocalizedCity(item.geo_cc, item.geo_name, locale.value);
  if (admin1 && admin1 !== city) parts.push(admin1);
  const country = item.geo_cc ? getCountryName(item.geo_cc, locale.value) : '';
  if (country) parts.push(country);
  return parts.join(', ');
}

function clearSearch() {
  searchQuery.value = '';
  searchResults.value = [];
  searchOpen.value = false;
  searchDone.value = false;
  activeSearchIndex.value = 0;
}

function selectSearchResult(item: GeoSearchItem) {
  pendingReset.value = false;
  geoRequestSeq++;
  queuedCoords = null;
  pickedCoords.value = { latitude: item.latitude, longitude: item.longitude };
  coordsInput.value = formatCoordsInput(pickedCoords.value);
  geoPreview.value = {
    geo_name: item.geo_name || null,
    geo_admin1: item.geo_admin1 || null,
    geo_admin2: item.geo_admin2 || null,
    geo_cc: item.geo_cc || null,
  };
  clearSearch();
}

function onSearchKeyDown(event: KeyboardEvent) {
  if (event.key === 'Escape') {
    if (searchOpen.value) {
      event.preventDefault();
      event.stopPropagation();
      searchOpen.value = false;
    }
    return;
  }
  event.stopPropagation();
  if (event.key === 'Enter' && searchQuery.value.trim()) event.preventDefault();
  if (!searchOpen.value || !searchResults.value.length) return;
  if (event.key === 'ArrowDown') {
    event.preventDefault();
    activeSearchIndex.value = (activeSearchIndex.value + 1) % searchResults.value.length;
  } else if (event.key === 'ArrowUp') {
    event.preventDefault();
    activeSearchIndex.value = (activeSearchIndex.value - 1 + searchResults.value.length) % searchResults.value.length;
  } else if (event.key === 'Enter') {
    event.preventDefault();
    const chosen = searchResults.value[activeSearchIndex.value];
    if (chosen) selectSearchResult(chosen);
  }
}

watch(searchQuery, (raw) => {
  if (searchTimer) clearTimeout(searchTimer);
  const seq = ++searchSeq;
  searchResults.value = [];
  activeSearchIndex.value = 0;
  searchDone.value = false;
  const query = raw.trim();
  searchOpen.value = Boolean(query);
  if (!query) return;
  searchTimer = setTimeout(async () => {
    try {
      const results = await searchGeoLocations(query, 12, locale.value);
      if (seq !== searchSeq) return;
      searchResults.value = Array.isArray(results) ? results : [];
      activeSearchIndex.value = 0;
      searchDone.value = true;
    } catch (error) {
      if (seq !== searchSeq) return;
      console.error('Geo search failed:', error);
      searchResults.value = [];
      searchDone.value = true;
    }
  }, 150);
}, { flush: 'sync' });

function onCoordInput() {
  pendingReset.value = false;
  if (!coordsInput.value.trim()) {
    pickedCoords.value = null;
    void refreshGeoPreview(null);
    return;
  }
  const parsed = parseCoordsInput(coordsInput.value);
  if (parsed) {
    pickedCoords.value = parsed;
    void refreshGeoPreview(pickedCoords.value);
  }
}

let geoRequestSeq = 0;
let geoPending = false;
let queuedCoords: { latitude: number; longitude: number } | null = null;

async function refreshGeoPreview(coords: { latitude: number; longitude: number } | null) {
  if (!coords) {
    geoRequestSeq++;
    queuedCoords = null;
    geoPreview.value = null;
    return;
  }
  queuedCoords = coords;
  if (geoPending) return;
  geoPending = true;
  try {
    while (queuedCoords) {
      const next = queuedCoords;
      queuedCoords = null;
      const seq = ++geoRequestSeq;
      const result = await previewGeoLocation(next.latitude, next.longitude);
      if (seq !== geoRequestSeq || !pickedCoords.value) return;
      geoPreview.value = result || null;
    }
  } catch (error) {
    console.error('Geo preview failed:', error);
  } finally {
    geoPending = false;
  }
}

function onMapPick({ lat, lon }: { lat: number; lon: number }) {
  pendingReset.value = false;
  pickedCoords.value = { latitude: lat, longitude: lon };
  coordsInput.value = formatCoordsInput(pickedCoords.value);
  searchOpen.value = false;
  void refreshGeoPreview(pickedCoords.value);
}

function clearPickedGps() {
  pickedCoords.value = null;
  coordsInput.value = '';
  altitudeInput.value = '';
  clearSearch();
  void refreshGeoPreview(null);
}

function clearValue() {
  pendingReset.value = false;
  if (props.mode === 'gps') {
    clearPickedGps();
  } else {
    action.value = 'set';
    dateInput.value = '';
  }
}

async function resetToOriginal() {
  if (saving.value || resetting.value) return;
  resetting.value = true;
  errorMessage.value = '';
  try {
    const firstId = fileIds[0];
    const native = firstId ? await previewNativeCapture(libraryId, firstId) : null;
    if (props.mode === 'gps') {
      geoRequestSeq++;
      queuedCoords = null;
      if (native && native.gps_latitude != null && native.gps_longitude != null) {
        pickedCoords.value = {
          latitude: Number(native.gps_latitude),
          longitude: Number(native.gps_longitude),
        };
        coordsInput.value = formatCoordsInput(pickedCoords.value);
        altitudeInput.value = formatAltitudeInput(native.gps_altitude);
        geoPreview.value = {
          geo_name: native.geo_name ?? null,
          geo_admin1: native.geo_admin1 ?? null,
          geo_admin2: native.geo_admin2 ?? null,
          geo_cc: native.geo_cc ?? null,
        };
      } else {
        pickedCoords.value = null;
        coordsInput.value = '';
        altitudeInput.value = '';
        geoPreview.value = null;
      }
      clearSearch();
    } else {
      action.value = 'set';
      dateInput.value = native?.taken_date != null
        ? timestampToLocalInputValue(native.taken_date)
        : '';
    }
    pendingReset.value = true;
  } catch (error) {
    console.error('Capture metadata reset preview failed', {
      libraryId,
      mode: props.mode,
      count: fileIds.length,
      error,
    });
    errorMessage.value = String(error);
  } finally {
    resetting.value = false;
  }
}

function handleKeyDown(event: KeyboardEvent) {
  if (event.key !== 'Escape' || event.defaultPrevented) return;
  event.preventDefault();
  event.stopPropagation();
  close();
}

onMounted(async () => {
  window.addEventListener('keydown', handleKeyDown);
  uiStore.pushInputHandler('EditCaptureMetadataDialog');
  if (props.mode === 'gps' && pickedCoords.value && !locationBreadcrumbs.value.length) {
    void refreshGeoPreview(pickedCoords.value);
  }
  await nextTick();
  if (props.mode === 'date') primaryInput.value?.focus();
  else if (props.focusField === 'coords') coordsInputRef.value?.focus();
  else locationSearchInput.value?.focus();
});

onBeforeUnmount(() => {
  window.removeEventListener('keydown', handleKeyDown);
  if (searchTimer) clearTimeout(searchTimer);
  searchSeq++;
  geoRequestSeq++;
  queuedCoords = null;
  uiStore.removeInputHandler('EditCaptureMetadataDialog');
});

function close() {
  if (!saving.value) emit('cancel');
}

async function save() {
  if (saving.value || resetting.value || !canSave.value) return;
  let payload: Record<string, any>;
  if (props.mode === 'date') {
    if (pendingReset.value) {
      payload = { dateMode: 'reset' };
    } else if (action.value === 'shift') {
      payload = { dateMode: 'shift', dateOffsetSecs: shiftOffsetSeconds.value };
    } else if (!dateInput.value) {
      payload = { dateMode: 'clear' };
    } else {
      const ts = localInputValueToTimestamp(dateInput.value);
      if (ts == null) {
        errorMessage.value = t('file_info.invalid_date');
        return;
      }
      payload = { dateMode: 'set', takenDate: ts };
    }
  } else {
    const coords = pickedCoords.value;
    if (pendingReset.value) {
      payload = { gpsMode: 'reset' };
    } else if (!coords) {
      payload = { gpsMode: 'clear' };
    } else {
      payload = {
        gpsMode: 'set',
        latitude: coords.latitude,
        longitude: coords.longitude,
        altitude: parseAltitudeInput(altitudeInput.value),
      };
    }
  }

  saving.value = true;
  errorMessage.value = '';
  try {
    const updatedItems = await editCaptureMetadata(libraryId, fileIds, payload);
    if (libraryId !== libConfig._libraryId) return;
    if (props.mode === 'gps' && pickedCoords.value) {
      saveLastPickedLocation(pickedCoords.value.latitude, pickedCoords.value.longitude, pickedZoom.value);
    }
    emit('saved', files, updatedItems || []);
  } catch (error) {
    console.error('Batch capture metadata save failed', {
      libraryId,
      mode: props.mode,
      count: fileIds.length,
      error,
    });
    errorMessage.value = String(error);
  } finally {
    saving.value = false;
  }
}
</script>
