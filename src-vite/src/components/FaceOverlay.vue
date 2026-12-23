<template>
  <div ref="rootRef" class="absolute inset-0 pointer-events-none select-none overflow-visible" data-face-overlay>
    <div
      v-for="face in faces"
      :key="face.face_id"
      class="absolute pointer-events-auto"
      :style="boxStyle(face)"
      @mouseenter="hoveredFaceId = face.face_id"
      @mouseleave="hoveredFaceId = null"
    >
      <div
        class="absolute inset-0 rounded-box border-2 transition-colors"
        :class="[
          face.is_ignored ? 'border-base-content/30 border-dashed' : 'border-primary/80',
          hoveredFaceId === face.face_id ? 'bg-primary/10' : '',
        ]"
        :style="{ borderWidth: `${2 / safeScale}px` }"
      ></div>

      <button
        v-if="face.person_name"
        type="button"
        class="absolute left-0 top-0 -translate-y-full px-1.5 py-0.5 rounded-t-box bg-base-100/95 text-[11px] leading-tight text-base-content shadow-sm pointer-events-auto hover:text-primary cursor-pointer whitespace-nowrap"
        :style="labelStyle"
        @click.stop="navigateToPerson(face)"
        @mousedown.stop
      >
        {{ face.person_name }}
        <span v-if="face.is_ignored" class="ml-1 text-base-content/40">{{ $t('face_overlay.ignored') }}</span>
      </button>
      <button
        v-else
        type="button"
        class="absolute left-0 top-0 -translate-y-full px-1.5 py-0.5 rounded-t-box bg-base-100/95 text-[11px] leading-tight text-base-content/70 shadow-sm pointer-events-auto hover:text-primary cursor-pointer whitespace-nowrap"
        :style="labelStyle"
        @click.stop="startAddName(face)"
        @mousedown.stop
      >
        {{ $t('face_overlay.add_name') }}
      </button>

      <div
        v-if="hoveredFaceId === face.face_id && editingFaceId !== face.face_id"
        class="absolute left-0 top-full mt-1 flex items-center gap-0.5 rounded-box bg-base-100/95 p-0.5 shadow-md pointer-events-auto"
        :style="controlStyle"
        @mousedown.stop
        @mouseleave="hoveredFaceId = null"
      >
        <button
          v-if="face.person_id"
          type="button"
          class="btn btn-ghost btn-xs h-6 min-h-0 px-1.5"
          :title="$t('face_overlay.rename')"
          @click.stop="startRename(face)"
        >
          <IconRename class="w-3.5 h-3.5" />
          {{ $t('face_overlay.rename') }}
        </button>
        <button
          type="button"
          class="btn btn-ghost btn-xs h-6 min-h-0 px-1.5"
          :title="$t('face_overlay.reassign')"
          @click.stop="startReassign(face)"
        >
          <IconPerson class="w-3.5 h-3.5" />
          {{ $t('face_overlay.reassign') }}
        </button>
        <button
          v-if="face.person_id"
          type="button"
          class="btn btn-ghost btn-xs h-6 min-h-0 px-1.5"
          :title="$t('face_overlay.remove')"
          @click.stop="removeFace(face)"
        >
          <IconRemove class="w-3.5 h-3.5" />
          {{ $t('face_overlay.remove') }}
        </button>
        <button
          type="button"
          class="btn btn-ghost btn-xs h-6 min-h-0 px-1.5"
          :title="face.is_ignored ? $t('face_overlay.restore') : $t('face_overlay.ignore')"
          @click.stop="toggleIgnore(face)"
        >
          <component :is="face.is_ignored ? IconUnhide : IconHide" class="w-3.5 h-3.5" />
          {{ face.is_ignored ? $t('face_overlay.restore') : $t('face_overlay.ignore') }}
        </button>
        <button
          v-if="face.person_id && !face.is_ignored"
          type="button"
          class="btn btn-ghost btn-xs h-6 min-h-0 px-1.5"
          :title="$t('face_overlay.set_cover')"
          @click.stop="setCover(face)"
        >
          <IconStar class="w-3.5 h-3.5" />
          {{ $t('face_overlay.set_cover') }}
        </button>
      </div>

      <div
        v-if="editingFaceId === face.face_id"
        class="absolute left-0 top-full mt-1 w-64 max-w-[18rem] rounded-box bg-base-100/95 p-2 shadow-md pointer-events-auto"
        :style="controlStyle"
        @mousedown.stop
        @click.stop
      >
        <template v-if="editingMode === 'rename'">
          <input
            autofocus
            :ref="setRenameInput"
            v-model="editingName"
            type="text"
            maxlength="255"
            class="input input-sm w-full"
            :placeholder="$t('face_overlay.rename')"
            @keydown.enter.prevent="submitRename"
            @keydown.esc.prevent="cancelEditing"
          />
        </template>
        <PersonNameAutocomplete
          v-else
          v-model="editingName"
          :autofocus="true"
          :placeholder="editingMode === 'add' ? $t('face_overlay.add_name') : $t('face_overlay.reassign')"
          @select="handleSuggestionSelect"
          @submit="handleNameSubmit"
          @cancel="cancelEditing"
          @blur="cancelEditing"
        />
        <div class="mt-1.5 flex justify-end gap-1">
          <button type="button" class="btn btn-ghost btn-xs" @click="cancelEditing">{{ $t('msgbox.cancel') }}</button>
          <button
            type="button"
            class="btn btn-primary btn-xs"
            :disabled="busy || !editingName.trim()"
            @click="editingMode === 'rename' ? submitRename() : handleNameSubmit(editingName.trim())"
          >
            {{ $t('face_overlay.save') }}
          </button>
        </div>
      </div>
    </div>

    <div
      v-if="addFaceMode"
      data-face-draw-layer
      class="absolute inset-0 z-20 pointer-events-auto cursor-crosshair touch-none"
      @pointerdown="startDrawing"
      @pointermove="updateDrawing"
      @pointerup="finishDrawing"
      @pointercancel="cancelDrawing"
      @contextmenu.prevent
    ></div>

    <div
      v-if="draftBox"
      class="absolute z-30 border-2 border-dashed border-primary bg-primary/10 pointer-events-none"
      :style="[boxStyle(draftBox), { borderWidth: `${2 / safeScale}px` }]"
    ></div>
    <div
      v-if="manualBox"
      class="absolute z-30 border-2 border-primary bg-primary/10 pointer-events-none"
      :style="[boxStyle(manualBox), { borderWidth: `${2 / safeScale}px` }]"
    ></div>

    <div
      v-if="manualBox"
      class="absolute z-40 w-64 max-w-[18rem] rounded-box bg-base-100/95 p-2 shadow-md pointer-events-auto"
      :style="manualPanelStyle"
      @pointerdown.stop
      @mousedown.stop
      @click.stop
    >
      <PersonNameAutocomplete
        v-model="manualName"
        :autofocus="true"
        :placeholder="$t('face_overlay.manual_face_placeholder')"
        @select="submitManualFaceExisting"
        @submit="submitManualFaceNew"
        @cancel="cancelManualFace"
      />
      <div class="mt-1.5 flex justify-end gap-1">
        <button type="button" class="btn btn-ghost btn-xs" @click="cancelManualFace">
          {{ $t('msgbox.cancel') }}
        </button>
        <button
          type="button"
          class="btn btn-primary btn-xs"
          :disabled="busy || !manualName.trim()"
          @click="submitManualFaceNew(manualName.trim())"
        >
          {{ $t('face_overlay.save') }}
        </button>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { emit as tauriEmit } from '@tauri-apps/api/event';
import PersonNameAutocomplete from '@/components/PersonNameAutocomplete.vue';
import {
  getFileFaces,
  ignoreFaces,
  reassignFaces,
  removeFacesFromPerson,
  renamePerson,
  setPersonCoverFace,
  addManualFace,
} from '@/common/api';
import { useToast } from '@/common/toast';
import { IconHide, IconPerson, IconRemove, IconRename, IconStar, IconUnhide } from '@/common/icons';

const props = withDefaults(defineProps<{
  fileId?: number | null;
  scale?: number;
  rotation?: number;
  active?: boolean;
  addFaceMode?: boolean;
  imageWidth?: number;
  imageHeight?: number;
}>(), {
  fileId: null,
  scale: 1,
  rotation: 0,
  active: false,
  addFaceMode: false,
  imageWidth: 0,
  imageHeight: 0,
});

const emit = defineEmits<{
  (event: 'face-add-mode-change', value: boolean): void;
}>();

const { t } = useI18n();
const toast = useToast();

const faces = ref<any[]>([]);
const hoveredFaceId = ref<number | null>(null);
const editingFaceId = ref<number | null>(null);
const editingMode = ref<'rename' | 'add' | 'reassign'>('rename');
const editingName = ref('');
const busy = ref(false);
const rootRef = ref<HTMLElement | null>(null);
const draftBox = ref<{ x: number; y: number; width: number; height: number } | null>(null);
const manualBox = ref<{ x: number; y: number; width: number; height: number } | null>(null);
const manualName = ref('');
let drawPointerId: number | null = null;
let drawStart: { x: number; y: number } | null = null;
let loadRequest = 0;

const safeScale = computed(() => Math.max(Number(props.scale || 1), 0.01));
const labelTransform = computed(() => {
  const rotation = -Number(props.rotation || 0);
  return `rotate(${rotation}deg) scale(${1 / safeScale.value})`;
});
const labelStyle = computed(() => ({
  transform: `translateY(-100%) ${labelTransform.value}`,
  transformOrigin: 'top left',
}));
const controlStyle = computed(() => ({
  transform: labelTransform.value,
  transformOrigin: 'top left',
}));
const localImageWidth = computed(() => Number(props.imageWidth || rootRef.value?.clientWidth || 1));
const localImageHeight = computed(() => Number(props.imageHeight || rootRef.value?.clientHeight || 1));
const manualPanelStyle = computed(() => {
  const box = manualBox.value;
  if (!box) return {};
  return {
    left: `${Math.max(0, box.x)}px`,
    top: `${Math.max(0, box.y + box.height + 4)}px`,
    transform: labelTransform.value,
    transformOrigin: 'top left',
  };
});

const editingFace = computed(() =>
  faces.value.find((face) => Number(face.face_id) === Number(editingFaceId.value)) || null
);

function boxStyle(face: any) {
  return {
    left: `${Number(face.x || 0)}px`,
    top: `${Number(face.y || 0)}px`,
    width: `${Number(face.width || 0)}px`,
    height: `${Number(face.height || 0)}px`,
  };
}

function pointFromClient(clientX: number, clientY: number) {
  const root = rootRef.value;
  if (!root) return null;
  const rect = root.getBoundingClientRect();
  const centerX = rect.left + rect.width / 2;
  const centerY = rect.top + rect.height / 2;
  const angle = (Number(props.rotation || 0) * Math.PI) / 180;
  const cos = Math.cos(angle);
  const sin = Math.sin(angle);
  const dx = clientX - centerX;
  const dy = clientY - centerY;
  const localX = (dx * cos + dy * sin) / safeScale.value;
  const localY = (-dx * sin + dy * cos) / safeScale.value;
  const width = localImageWidth.value;
  const height = localImageHeight.value;
  return {
    x: Math.min(width, Math.max(0, localX + width / 2)),
    y: Math.min(height, Math.max(0, localY + height / 2)),
  };
}

function draftFromPoints(start: { x: number; y: number }, end: { x: number; y: number }) {
  const x = Math.min(start.x, end.x);
  const y = Math.min(start.y, end.y);
  return {
    x,
    y,
    width: Math.max(start.x, end.x) - x,
    height: Math.max(start.y, end.y) - y,
  };
}

function startDrawing(event: PointerEvent) {
  if (!props.addFaceMode || manualBox.value || drawPointerId !== null) return;
  if (event.pointerType === 'mouse' && event.button !== 0) return;
  const point = pointFromClient(event.clientX, event.clientY);
  if (!point) return;
  event.preventDefault();
  event.stopPropagation();
  drawPointerId = event.pointerId;
  drawStart = point;
  draftBox.value = { x: point.x, y: point.y, width: 0, height: 0 };
  (event.currentTarget as HTMLElement | null)?.setPointerCapture?.(event.pointerId);
}

function updateDrawing(event: PointerEvent) {
  if (drawPointerId !== event.pointerId || !drawStart) return;
  const point = pointFromClient(event.clientX, event.clientY);
  if (!point) return;
  event.preventDefault();
  draftBox.value = draftFromPoints(drawStart, point);
}

function finishDrawing(event: PointerEvent) {
  if (drawPointerId !== event.pointerId || !drawStart) return;
  const point = pointFromClient(event.clientX, event.clientY);
  const start = drawStart;
  drawPointerId = null;
  drawStart = null;
  draftBox.value = null;
  (event.currentTarget as HTMLElement | null)?.releasePointerCapture?.(event.pointerId);
  if (!point) return;
  const box = draftFromPoints(start, point);
  if (box.width < 3 || box.height < 3) return;
  manualBox.value = box;
  manualName.value = '';
}

function cancelDrawing() {
  drawPointerId = null;
  drawStart = null;
  draftBox.value = null;
}

function cancelManualFace() {
  manualBox.value = null;
  manualName.value = '';
}

async function submitManualFaceExisting(suggestion: any) {
  if (!suggestion?.id) return;
  await submitManualFace(Number(suggestion.id), null);
}

async function submitManualFaceNew(name: string) {
  const trimmed = String(name || '').trim();
  if (!trimmed) return;
  await submitManualFace(null, trimmed);
}

async function submitManualFace(targetPersonId: number | null, newName: string | null) {
  const box = manualBox.value;
  if (!box || !props.fileId || busy.value) return;
  busy.value = true;
  try {
    const faceId = await addManualFace(
      Number(props.fileId),
      box.x,
      box.y,
      box.width,
      box.height,
      targetPersonId,
      newName
    );
    if (!faceId) {
      toast.error(t('face_overlay.add_face_failed'));
      return;
    }
    cancelManualFace();
    cancelDrawing();
    emit('face-add-mode-change', false);
    await refreshAfterChange();
  } finally {
    busy.value = false;
  }
}

function handleDrawingKeydown(event: KeyboardEvent) {
  if (event.key !== 'Escape' || !props.addFaceMode || event.repeat) return;
  event.preventDefault();
  event.stopPropagation();
  cancelDrawing();
  cancelManualFace();
  emit('face-add-mode-change', false);
}

async function loadFaces() {
  const request = ++loadRequest;
  if (!props.active || !props.fileId) {
    faces.value = [];
    hoveredFaceId.value = null;
    cancelEditing();
    return;
  }
  const result = await getFileFaces(Number(props.fileId));
  if (request !== loadRequest) return;
  faces.value = Array.isArray(result) ? result : [];
  if (editingFaceId.value != null && !faces.value.some((face) => Number(face.face_id) === Number(editingFaceId.value))) {
    cancelEditing();
  }
}

watch(() => [props.fileId, props.active], () => { void loadFaces(); }, { immediate: true });
watch(() => props.addFaceMode, (enabled) => {
  if (!enabled) {
    cancelDrawing();
    cancelManualFace();
  } else {
    cancelEditing();
  }
});
watch(() => props.fileId, () => {
  cancelDrawing();
  cancelManualFace();
});

onMounted(() => {
  window.addEventListener('keydown', handleDrawingKeydown, true);
});

onBeforeUnmount(() => {
  window.removeEventListener('keydown', handleDrawingKeydown, true);
  cancelDrawing();
});

async function refreshAfterChange() {
  await loadFaces();
}

function cancelEditing() {
  editingFaceId.value = null;
  editingName.value = '';
}

function startRename(face: any) {
  if (!face?.person_id) return;
  editingFaceId.value = Number(face.face_id);
  editingMode.value = 'rename';
  editingName.value = face.person_name || '';
}

function setRenameInput(element: any) {
  if (!element) return;
  setTimeout(() => {
    element.focus?.();
    element.select?.();
  }, 0);
}

function startAddName(face: any) {
  editingFaceId.value = Number(face.face_id);
  editingMode.value = 'add';
  editingName.value = face.person_name || '';
}

function startReassign(face: any) {
  editingFaceId.value = Number(face.face_id);
  editingMode.value = 'reassign';
  editingName.value = '';
}

async function submitRename() {
  const face = editingFace.value;
  const name = editingName.value.trim();
  if (!face?.person_id || !name) return;
  busy.value = true;
  try {
    const result = await renamePerson(Number(face.person_id), name);
    if (result) {
      cancelEditing();
      await refreshAfterChange();
    } else {
      toast.error(t('face_overlay.failed'));
    }
  } finally {
    busy.value = false;
  }
}

async function handleNameSubmit(name: string) {
  const face = editingFace.value;
  const trimmed = String(name || '').trim();
  if (!face || !trimmed) return;
  busy.value = true;
  try {
    if (editingMode.value === 'add' && face.person_id && !face.person_name) {
      const result = await renamePerson(Number(face.person_id), trimmed);
      if (!result) {
        toast.error(t('face_overlay.failed'));
        return;
      }
    } else {
      if (face.is_ignored) await ignoreFaces([Number(face.face_id)], false);
      const result = await reassignFaces([Number(face.face_id)], null, trimmed);
      if (!result) {
        toast.error(t('face_overlay.failed'));
        return;
      }
    }
    cancelEditing();
    await refreshAfterChange();
  } finally {
    busy.value = false;
  }
}

async function handleSuggestionSelect(suggestion: any) {
  const face = editingFace.value;
  if (!face || !suggestion?.id) return;
  busy.value = true;
  try {
    if (editingMode.value === 'add' && face.person_id && !face.person_name) {
      // An unnamed group can simply take the chosen existing person's name
      // only if it is a pure rename; for a different person, move this face.
      if (Number(suggestion.id) === Number(face.person_id)) {
        cancelEditing();
        return;
      }
    }
    if (face.is_ignored) await ignoreFaces([Number(face.face_id)], false);
    const result = await reassignFaces([Number(face.face_id)], Number(suggestion.id), null);
    if (!result) {
      toast.error(t('face_overlay.failed'));
      return;
    }
    cancelEditing();
    await refreshAfterChange();
  } finally {
    busy.value = false;
  }
}

async function removeFace(face: any) {
  if (!face?.person_id || busy.value) return;
  busy.value = true;
  try {
    const ok = await removeFacesFromPerson([Number(face.face_id)], Number(face.person_id));
    if (!ok) toast.error(t('face_overlay.failed'));
    await refreshAfterChange();
  } finally {
    busy.value = false;
  }
}

async function toggleIgnore(face: any) {
  if (!face || busy.value) return;
  busy.value = true;
  try {
    const ok = await ignoreFaces([Number(face.face_id)], !face.is_ignored);
    if (!ok) toast.error(t('face_overlay.failed'));
    await refreshAfterChange();
  } finally {
    busy.value = false;
  }
}

async function setCover(face: any) {
  if (!face?.person_id || busy.value) return;
  busy.value = true;
  try {
    const thumbnail = await setPersonCoverFace(Number(face.person_id), Number(face.face_id));
    if (thumbnail) toast.success(t('face_overlay.cover_updated'));
    else toast.error(t('face_overlay.failed'));
  } finally {
    busy.value = false;
  }
}

async function navigateToPerson(face: any) {
  if (!face?.person_id) return;
  await tauriEmit('message-from-image-viewer', {
    message: 'navigate-person',
    personId: Number(face.person_id),
    personName: face.person_name || '',
  });
}
</script>
