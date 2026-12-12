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
        <div class="file-info-grid px-1">
          <div class="file-info-label">{{ $t('file_info.geo_location') }}</div>
          <div v-if="!pickedCoords" class="flex items-center min-w-0 min-h-6 text-xs text-base-content/50">
            <span class="truncate">{{ $t('file_info.capture_edit.pick_gps_hint') }}</span>
          </div>
          <Breadcrumb
            v-else
            :icon="IconLocation"
            :items="locationBreadcrumbs"
            size="small"
            disabled
          />

          <div class="file-info-label">GPS</div>
          <div
            class="flex items-center min-w-0 text-xs tabular-nums"
            :class="formattedPickedGps ? 'text-base-content/70' : 'text-base-content/30'"
          >
            <span class="truncate" :title="formattedPickedGps || undefined">
              {{ formattedPickedGps }}
            </span>
          </div>
        </div>

        <div class="relative h-80 rounded-box overflow-hidden border border-base-content/5">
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
        <button
          type="button"
          class="t-button-default"
          :disabled="saving || (mode === 'gps' ? !pickedCoords : !dateInput)"
          @click="clearValue"
        >
          {{ $t('file_info.clear') }}
        </button>
        <button type="button" class="t-button-default" :disabled="saving" @click="close">
          {{ $t('msgbox.cancel') }}
        </button>
        <button type="submit" class="t-button-primary" :disabled="saving || !canSave">
          {{ $t('msgbox.save') }}
        </button>
      </div>
    </form>
  </ModalDialog>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import Breadcrumb from '@/components/Breadcrumb.vue';
import ModalDialog from '@/components/ModalDialog.vue';
import DatePicker from '@/components/DatePicker.vue';
import MapView from '@/components/MapView.vue';
import { IconLocation } from '@/common/icons';
import { libConfig } from '@/common/config';
import { editCaptureMetadata, previewGeoLocation } from '@/common/api';
import {
  computeShiftOffsetSeconds,
  loadLastPickedLocation,
  localInputValueToTimestamp,
  saveLastPickedLocation,
  timestampToLocalInputValue,
} from '@/common/captureMetadata';
import { buildLocationBreadcrumbs, formatGpsCoordinates, formatSelectionDialogHeader, formatTimestamp } from '@/common/utils';
import { useUIStore } from '@/stores/uiStore';

const props = defineProps<{
  files: Record<string, any>[];
  mode: 'date' | 'gps';
}>();

const emit = defineEmits(['saved', 'cancel']);
const { locale, t } = useI18n();
const uiStore = useUIStore();

const libraryId = libConfig._libraryId;
const files = [...props.files];
const fileIds = files.map(file => Number(file.id));

const action = ref<'set' | 'shift'>('set');
const saving = ref(false);
const errorMessage = ref('');
const primaryInput = ref<InstanceType<typeof DatePicker> | null>(null);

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

const formattedPickedGps = computed(() => {
  const coords = pickedCoords.value;
  if (!coords) return '';
  return formatGpsCoordinates(coords.latitude, coords.longitude);
});

const canSave = computed(() => {
  if (props.mode === 'date') {
    if (action.value === 'shift') return shiftOffsetSeconds.value !== 0;
    if (!dateInput.value) return Boolean(firstDatedFile);
    return localInputValueToTimestamp(dateInput.value) != null;
  }
  return Boolean(pickedCoords.value || firstGpsFile);
});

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
  pickedCoords.value = { latitude: lat, longitude: lon };
  void refreshGeoPreview(pickedCoords.value);
}

function clearPickedGps() {
  pickedCoords.value = null;
  void refreshGeoPreview(null);
}

function clearValue() {
  if (props.mode === 'gps') {
    clearPickedGps();
  } else {
    action.value = 'set';
    dateInput.value = '';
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
  primaryInput.value?.focus();
});

onBeforeUnmount(() => {
  window.removeEventListener('keydown', handleKeyDown);
  geoRequestSeq++;
  queuedCoords = null;
  uiStore.removeInputHandler('EditCaptureMetadataDialog');
});

function close() {
  if (!saving.value) emit('cancel');
}

async function save() {
  if (saving.value || !canSave.value) return;
  let payload: Record<string, any>;
  if (props.mode === 'date') {
    if (action.value === 'shift') {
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
    if (!coords) {
      payload = { gpsMode: 'clear' };
    } else {
      payload = {
        gpsMode: 'set',
        latitude: coords.latitude,
        longitude: coords.longitude,
      };
    }
  }

  saving.value = true;
  errorMessage.value = '';
  try {
    const updatedItems = await editCaptureMetadata(libraryId, fileIds, payload);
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
