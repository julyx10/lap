<template>
  <div
    ref="rootRef"
    class="absolute inset-0 pointer-events-none select-none overflow-hidden"
    data-face-overlay
  >
    <div
      v-for="item in projectedFaces"
      :key="item.face.face_id"
      data-face-hit
      role="button"
      class="absolute pointer-events-auto"
      :class="hoveredFaceId === item.face.face_id || selectedFaceId === item.face.face_id ? 'z-30' : 'z-10'"
      :style="faceBoxStyle(item.box)"
      @pointerdown.stop
      @mouseenter="setHovered(item.face.face_id)"
      @mouseleave="clearHoveredSoon(item.face.face_id)"
      @click.stop="selectFace(item.face)"
      @contextmenu.prevent.stop="openFaceMenu(item.face)"
    >
      <div
        class="absolute inset-0 border-[1.5px] cursor-pointer transition-colors duration-150"
        :class="[
          selectedFaceId === item.face.face_id
            ? 'border-primary bg-primary/10'
            : hoveredFaceId === item.face.face_id
              ? 'border-white bg-white/5'
              : 'border-white/75',
        ]"
        :style="{
          borderRadius: '6px',
          boxShadow: selectedFaceId === item.face.face_id
            ? '0 0 0 1px rgba(0, 0, 0, 0.35), 0 2px 8px rgba(0, 0, 0, 0.3)'
            : '0 0 0 1px rgba(0, 0, 0, 0.35), 0 1px 4px rgba(0, 0, 0, 0.25)',
        }"
      ></div>
      <button
        v-if="hoveredFaceId === item.face.face_id || selectedFaceId === item.face.face_id"
        :ref="(el: any) => setMoreButtonElement(item.face.face_id, el)"
        data-face-overlay-ui
        type="button"
        class="absolute z-30 btn btn-ghost btn-xs btn-square rounded-box border-0 shadow-none bg-base-300/30 text-base-content/70 hover:bg-base-100/30 hover:text-base-content cursor-pointer"
        :class="item.box.width >= 60 && item.box.height >= 48 ? 'top-1 right-1' : 'top-0 left-full ml-1'"
        :title="$t('face_overlay.menu')"
        :aria-label="$t('face_overlay.menu')"
        @mouseenter="setHovered(item.face.face_id)"
        @mouseleave="clearHoveredSoon(item.face.face_id)"
        @pointerdown.stop
        @click.stop="openFaceMenu(item.face)"
      >
        <IconMore class="w-4 h-4" />
      </button>
    </div>

    <template v-for="item in labelItems" :key="'label-' + item.face.face_id">
      <div
        :ref="(el: any) => setLabelElement(item.face.face_id, el)"
        data-face-overlay-ui
        class="absolute z-20 flex items-center pointer-events-auto whitespace-nowrap"
        :style="labelStyle(item)"
        @mouseenter="setHovered(item.face.face_id)"
        @mouseleave="clearHoveredSoon(item.face.face_id)"
        @contextmenu.prevent.stop="openFaceMenu(item.face)"
      >
        <button
          type="button"
          class="min-h-6 px-1.5 py-0.5 rounded-box border border-base-content/10 bg-base-100/95 text-[11px] leading-tight text-base-content shadow-sm hover:text-primary cursor-pointer whitespace-nowrap flex flex-col items-center"
          @pointerdown.stop
          @click.stop="openNameEditor(item.face)"
        >
          <span>{{ faceLabel(item.face) }}</span>
          <span v-if="formatFaceAge(item.face)" class="text-[10px] leading-tight text-base-content/60">
            {{ formatFaceAge(item.face) }}
          </span>
        </button>
      </div>
    </template>

    <div
      v-if="menuVisible"
      :ref="(el: any) => menuEl = el"
      data-face-overlay-ui
      role="menu"
      class="absolute z-40 min-w-36 w-max whitespace-nowrap rounded-box border border-base-content/10 bg-base-100 p-1 shadow-lg pointer-events-auto"
      :style="menuStyle"
      @pointerdown.stop
      @wheel.stop
    >
      <button
        v-for="item in menuItems"
        :key="item.key"
        type="button"
        role="menuitem"
        class="w-full flex items-center gap-2 rounded-box px-2 py-1.5 text-left text-sm whitespace-nowrap hover:bg-base-200/70 cursor-pointer"
        :class="item.danger ? 'text-error' : ''"
        @click.stop="item.action"
      >
        <component :is="item.icon" class="w-4 h-4 shrink-0" />
        <span>{{ item.label }}</span>
      </button>
    </div>

    <div
      v-if="editorVisible"
      :ref="(el: any) => editorEl = el"
      data-face-overlay-ui
      class="absolute z-50 w-64 max-w-[calc(100%-16px)] rounded-box border border-base-content/10 bg-base-100 p-2 shadow-lg pointer-events-auto"
      :style="editorStyle"
      @pointerdown.stop
      @mousedown.stop
      @click.stop
    >
      <input
        ref="editorInputEl"
        v-model="editorQuery"
        type="text"
        maxlength="50"
        class="input input-sm w-full"
        :placeholder="$t('face_overlay.enter_name')"
        autocomplete="off"
        @input="handleEditorInput"
        @keydown="handleEditorKeydown"
        @compositionstart="composing = true"
        @compositionend="composing = false"
      />
      <div v-if="editorMode === 'assign'" class="mt-1.5">
        <div
          v-if="editorLoading && editorOptions.length === 0"
          class="px-2 py-1.5 text-xs text-base-content/50"
        >
          {{ $t('tooltip.loading') }}
        </div>
        <div
          v-else-if="editorOptions.length > 0"
          ref="editorListEl"
          class="max-h-48 overflow-y-auto flex flex-col"
          role="listbox"
        >
          <button
            v-for="(option, index) in editorOptions"
            :key="option.key"
            type="button"
            role="option"
            :aria-selected="editorHighlighted === index"
            class="h-8 shrink-0 w-full flex items-center gap-2 rounded-box px-2 text-left text-sm cursor-pointer whitespace-nowrap"
            :class="editorHighlighted === index ? 'bg-base-200/80' : 'hover:bg-base-200/50'"
            :data-option-index="index"
            @mousedown.prevent
            @mouseenter="editorHighlighted = index"
            @click.stop="chooseEditorOption(option)"
          >
            <template v-if="option.kind === 'person'">
              <span class="w-6 h-6 rounded-full overflow-hidden bg-base-300/70 shrink-0 flex items-center justify-center">
                <img v-if="option.thumbnail" :src="'data:image/jpeg;base64,' + option.thumbnail" class="w-full h-full object-cover" />
                <IconPerson v-else class="w-4 h-4 text-base-content/30" />
              </span>
              <span class="min-w-0 flex-1 truncate">{{ option.name }}</span>
              <span class="text-xs text-base-content/40 tabular-nums shrink-0">{{ option.count }}</span>
            </template>
            <span v-else class="min-w-0 flex-1 truncate text-primary">
              {{ $t('face_overlay.create_name', { name: option.name }) }}
            </span>
          </button>
        </div>
      </div>
      <div v-if="editorMode === 'rename'" class="mt-1.5 flex justify-end gap-1">
        <button
          type="button"
          class="btn btn-ghost btn-xs"
          :disabled="busy"
          @mousedown.prevent
          @click.stop="closeInteraction"
        >
          {{ $t('msgbox.cancel') }}
        </button>
        <button
          type="button"
          class="btn btn-primary btn-xs"
          :disabled="busy || !editorQuery.trim()"
          @mousedown.prevent
          @click.stop="submitRenamePerson"
        >
          {{ $t('face_overlay.save') }}
        </button>
      </div>
    </div>

    <div
      v-if="draftScreenBox"
      class="absolute z-30 border-2 border-dashed border-primary bg-primary/10 pointer-events-none"
      :style="faceBoxStyle(draftScreenBox)"
    ></div>
    <div
      v-if="pendingScreenBox"
      class="absolute z-30 border-2 border-primary bg-primary/10 pointer-events-none"
      :style="faceBoxStyle(pendingScreenBox)"
    ></div>

    <div
      v-if="addFaceMode"
      data-face-draw-layer
      data-face-overlay-ui
      class="absolute inset-0 z-20 pointer-events-auto cursor-crosshair touch-none"
      @pointerdown="startDrawing"
      @pointermove="updateDrawing"
      @pointerup="finishDrawing"
      @pointercancel="cancelDrawing"
      @contextmenu.prevent
    ></div>

    <div
      v-if="undoOffer"
      data-face-overlay-ui
      class="absolute bottom-4 left-1/2 -translate-x-1/2 z-50 flex items-center gap-3 rounded-box border border-base-content/10 bg-base-100/95 px-3 py-2 text-sm shadow-lg pointer-events-auto"
      @pointerdown.stop
      @click.stop
    >
      <span>{{ undoOffer.message }}</span>
      <button
        type="button"
        class="btn btn-primary btn-xs"
        :disabled="busy"
        @click.stop="undoLastAction"
      >
        {{ $t('face_overlay.undo') }}
      </button>
    </div>
  </div>

  <MessageBox
    v-if="mergeConfirm"
    :title="$t('merge_person.title')"
    :message="$t('face_overlay.merge_confirm', { count: mergeConfirm.count, name: mergeConfirm.targetName })"
    :OkText="$t('face_overlay.merge')"
    :cancelText="$t('msgbox.cancel')"
    :isLoading="busy"
    warningOk
    @ok="confirmMerge"
    @cancel="mergeConfirm = null"
  />
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, onUpdated, reactive, ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { emit as tauriEmit } from '@tauri-apps/api/event';
import MessageBox from '@/components/MessageBox.vue';
import {
  addManualFace,
  getFaceActionUndoSnapshot,
  getFileFaces,
  ignoreFaces,
  mergePersons,
  reassignFaces,
  removeFacesFromPerson,
  renamePerson,
  searchPersonNames,
  setPersonCoverFace,
  undoFaceAction,
} from '@/common/api';
import { useToast } from '@/common/toast';
import {
  IconHide,
  IconMore,
  IconPerson,
  IconPersonCover,
  IconPersonSearch,
  IconRemove,
  IconRename,
} from '@/common/icons';

type ImageBox = { x: number; y: number; width: number; height: number };
type ScreenBox = {
  left: number;
  top: number;
  right: number;
  bottom: number;
  centerX: number;
  centerY: number;
  width: number;
  height: number;
  rotation: number;
};
type EditorOption = {
  key: string;
  kind: 'person' | 'create';
  id: number | null;
  name: string;
  count: number;
  thumbnail: string | null;
};
type UndoOffer = { snapshot: any; message: string };
type MergeConfirm = {
  sourcePersonId: number;
  targetPersonId: number;
  targetName: string;
  count: number;
};

const props = withDefaults(defineProps<{
  fileId?: number | null;
  scale?: number;
  rotation?: number;
  active?: boolean;
  addFaceMode?: boolean;
  imageLeft?: number;
  imageTop?: number;
  imageWidth?: number;
  imageHeight?: number;
  transformTransition?: string;
}>(), {
  fileId: null,
  scale: 1,
  rotation: 0,
  active: false,
  addFaceMode: false,
  imageLeft: 0,
  imageTop: 0,
  imageWidth: 0,
  imageHeight: 0,
});

const emit = defineEmits<{
  (event: 'face-add-mode-change', value: boolean): void;
}>();

const { t } = useI18n();
const toast = useToast();
const MARGIN = 8;

const faces = ref<any[]>([]);
const rootRef = ref<HTMLElement | null>(null);
const viewport = ref({ width: 0, height: 0 });
const visibleFaces = computed(() => faces.value.filter((face) => !face.is_ignored));
const selectedFaceId = ref<number | null>(null);
const hoveredFaceId = ref<number | null>(null);
const interaction = ref<'none' | 'input' | 'menu'>('none');
const popoversHidden = ref(false);
const busy = ref(false);
const undoOffer = ref<UndoOffer | null>(null);
const mergeConfirm = ref<MergeConfirm | null>(null);

const editorMode = ref<'assign' | 'rename'>('assign');
const editorFaceId = ref<number | null>(null);
const editorQuery = ref('');
const editorResults = ref<any[]>([]);
const editorLoading = ref(false);
const editorHighlighted = ref(-1);
const editorInputEl = ref<HTMLInputElement | null>(null);
const editorEl = ref<HTMLElement | null>(null);
const editorSize = ref({ width: 0, height: 0 });
const editorListEl = ref<HTMLElement | null>(null);
const composing = ref(false);

const menuEl = ref<HTMLElement | null>(null);
const menuSize = ref({ width: 0, height: 0 });
const moreButtonElements = new Map<number, HTMLElement>();
function setMoreButtonElement(faceId: number, el: any) {
  if (el instanceof HTMLElement) {
    moreButtonElements.set(faceId, el);
  } else {
    moreButtonElements.delete(faceId);
  }
}
const moreButtonBox = ref<{
  left: number;
  top: number;
  right: number;
  bottom: number;
  width: number;
  height: number;
} | null>(null);
const labelElements = new Map<number, HTMLElement>();
const labelSizes = reactive<Record<number, { width: number; height: number }>>({});

const draftBox = ref<ImageBox | null>(null);
const manualBox = ref<ImageBox | null>(null);
let drawPointerId: number | null = null;
let drawStart: { x: number; y: number } | null = null;

let loadRequest = 0;
let editorRequest = 0;
let editorSearchTimer: ReturnType<typeof setTimeout> | null = null;
let hoverTimer: ReturnType<typeof setTimeout> | null = null;
let transformSettleTimer: ReturnType<typeof setTimeout> | null = null;
let undoTimeout: ReturnType<typeof setTimeout> | null = null;
let resizeObserver: ResizeObserver | null = null;
let outsidePointer: { id: number; x: number; y: number } | null = null;

function getFaceState(face: any): 'A' | 'B' | 'C' {
  if (!face?.person_id) return 'A';
  if (face.person_is_named && String(face.person_name || '').trim()) return 'C';
  return 'B';
}

function faceLabel(face: any) {
  return getFaceState(face) === 'C'
    ? String(face.person_name || '')
    : t('face_overlay.add_name');
}

function formatFaceAge(face: any): string {
  const birthDate = typeof face?.person_birth_date === 'string' ? face.person_birth_date.trim() : '';
  const takenTs = Number(face?.file_taken_date || 0);
  if (!birthDate || !Number.isFinite(takenTs) || takenTs <= 0) {
    return '';
  }
  const parts = birthDate.split('-').map((p: string) => Number(p));
  const birthYear = parts[0];
  const birthMonth = parts.length >= 2 && Number.isFinite(parts[1]) ? parts[1] : null;
  if (!Number.isFinite(birthYear) || birthYear < 1850 || birthYear > 2100) {
    return '';
  }
  const taken = new Date(takenTs * 1000);
  if (Number.isNaN(taken.getTime())) {
    return '';
  }
  const takenYear = taken.getFullYear();
  const takenMonth = taken.getMonth() + 1;
  if (birthMonth !== null && birthMonth >= 1 && birthMonth <= 12) {
    const totalMonths = (takenYear - birthYear) * 12 + (takenMonth - birthMonth);
    if (totalMonths < 0 || totalMonths > 150 * 12) {
      return '';
    }
    if (totalMonths < 12) {
      return t('face_overlay.age_months', { count: totalMonths });
    }
    return t('face_overlay.age_years', { count: Math.floor(totalMonths / 12) });
  }
  const years = takenYear - birthYear;
  if (years < 0 || years > 150) {
    return '';
  }
  return t('face_overlay.age_years', { count: years });
}

function isPersistentLabel(face: any) {
  return getFaceState(face) === 'C';
}

function clampValue(value: number, min: number, max: number) {
  if (max < min) return min;
  return Math.min(Math.max(value, min), max);
}

function projectBox(box: ImageBox): ScreenBox {
  const scale = Number(props.scale || 1);
  const rotation = Number(props.rotation || 0);
  const angle = (rotation * Math.PI) / 180;
  const cos = Math.cos(angle);
  const sin = Math.sin(angle);
  const imageWidth = Number(props.imageWidth || 0);
  const imageHeight = Number(props.imageHeight || 0);
  const centerX = Number(props.imageLeft || 0) + imageWidth / 2;
  const centerY = Number(props.imageTop || 0) + imageHeight / 2;
  const localCenterX = Number(box.x || 0) + Number(box.width || 0) / 2;
  const localCenterY = Number(box.y || 0) + Number(box.height || 0) / 2;
  const dx = (localCenterX - imageWidth / 2) * scale;
  const dy = (localCenterY - imageHeight / 2) * scale;
  const projectedCenterX = centerX + dx * cos - dy * sin;
  const projectedCenterY = centerY + dx * sin + dy * cos;
  const width = Number(box.width || 0) * scale;
  const height = Number(box.height || 0) * scale;
  return {
    left: projectedCenterX - width / 2,
    top: projectedCenterY - height / 2,
    right: projectedCenterX + width / 2,
    bottom: projectedCenterY + height / 2,
    centerX: projectedCenterX,
    centerY: projectedCenterY,
    width,
    height,
    rotation,
  };
}

const boxTransition = computed(() => {
  const t = (props.transformTransition || '').trim();
  if (!t || t === 'none') return 'none';
  const timing = t.replace(/^transform\s+/, '');
  return `left ${timing}, top ${timing}, width ${timing}, height ${timing}, transform ${timing}`;
});

const labelTransition = computed(() => {
  const t = (props.transformTransition || '').trim();
  if (!t || t === 'none') return 'none';
  const timing = t.replace(/^transform\s+/, '');
  return `left ${timing}, top ${timing}`;
});

function faceBoxStyle(box: ScreenBox) {
  return {
    left: `${box.left}px`,
    top: `${box.top}px`,
    width: `${box.width}px`,
    height: `${box.height}px`,
    transform: `rotate(${box.rotation}deg)`,
    transformOrigin: 'center',
    transition: boxTransition.value,
  };
}

const projectedFaces = computed(() =>
  visibleFaces.value.map((face) => ({ face, box: projectBox(face) }))
);
const selectedFace = computed(() =>
  visibleFaces.value.find((face) => Number(face.face_id) === Number(selectedFaceId.value)) || null
);
const selectedBox = computed(() => selectedFace.value ? projectBox(selectedFace.value) : null);
const editorFace = computed(() =>
  editorFaceId.value == null
    ? null
    : visibleFaces.value.find((face) => Number(face.face_id) === Number(editorFaceId.value)) || null
);
const editorBox = computed(() => {
  if (manualBox.value) return projectBox(manualBox.value);
  return editorFace.value ? projectBox(editorFace.value) : null;
});
const draftScreenBox = computed(() => draftBox.value ? projectBox(draftBox.value) : null);
const pendingScreenBox = computed(() => manualBox.value ? projectBox(manualBox.value) : null);
const menuVisible = computed(() => interaction.value === 'menu' && !!selectedFace.value && !popoversHidden.value);
const editorVisible = computed(() => interaction.value === 'input' && !!editorBox.value && !popoversHidden.value);

const labelItems = computed(() => {
  if (props.addFaceMode) return [];
  return projectedFaces.value.filter(({ face }) => {
    const id = Number(face.face_id);
    return isPersistentLabel(face)
      || Number(hoveredFaceId.value) === id
      || Number(selectedFaceId.value) === id;
  });
});

const editorExcludePersonId = computed(() =>
  editorFace.value?.person_id == null ? null : Number(editorFace.value.person_id)
);

const editorOptions = computed<EditorOption[]>(() => {
  const query = editorQuery.value.trim();
  const lower = query.toLowerCase();
  const currentPersonId = editorExcludePersonId.value;
  const exactExists = query.length > 0 && editorResults.value.some((person) =>
    String(person?.name || '').trim().toLowerCase() === lower
  );
  const people: EditorOption[] = (editorResults.value || [])
    .filter((person) => Number(person.id) !== currentPersonId)
    .filter((person) => !lower || String(person?.name || '').toLowerCase().includes(lower))
    .map((person) => ({
      key: `person-${person.id}`,
      kind: 'person' as const,
      id: Number(person.id),
      name: String(person.name || ''),
      count: Number(person.count || 0),
      thumbnail: person.thumbnail || null,
    }));
  if (query && !exactExists) {
    people.push({
      key: 'create',
      kind: 'create',
      id: null,
      name: query,
      count: 0,
      thumbnail: null,
    });
  }
  return people;
});

const menuItems = computed(() => {
  const face = selectedFace.value;
  if (!face) return [] as any[];
  const state = getFaceState(face);
  const name = String(face.person_name || '');
  const items: any[] = [];
  if (state === 'C') {
    items.push(
      {
        key: 'view',
        label: t('face_overlay.view_all_photos', { name }),
        icon: IconPersonSearch,
        action: () => void navigateToPerson(face),
      },
      {
        key: 'rename',
        label: t('face_overlay.rename_person'),
        icon: IconRename,
        action: () => openRenameEditor(face),
      },
      {
        key: 'not-person',
        label: t('face_overlay.not_person', { name }),
        icon: IconRemove,
        action: () => void removeFaceFromPerson(face),
      },
    );
  } else if (state === 'B') {
    items.push({
      key: 'not-same',
      label: t('face_overlay.not_same_person'),
      icon: IconRemove,
      action: () => void removeFaceFromPerson(face),
    });
  }
  if ((state === 'B' || state === 'C') && !face.is_cover) {
    items.push({
      key: 'cover',
      label: t('face_overlay.set_cover'),
      icon: IconPersonCover,
      action: () => void setCover(face),
    });
  }
  items.push({
    key: 'ignore',
    label: t('face_overlay.ignore_this_face'),
    icon: IconHide,
    action: () => void ignoreFace(face),
    danger: true,
  });
  return items;
});

function placeLabel(box: ScreenBox, size: { width: number; height: number }) {
  const vw = viewport.value.width;
  const vh = viewport.value.height;
  if (!vw || !vh) return { x: box.centerX - size.width / 2, y: box.bottom + MARGIN };
  let y = box.bottom + MARGIN;
  if (y + size.height > vh - MARGIN) y = box.top - MARGIN - size.height;
  y = clampValue(y, MARGIN, vh - MARGIN - size.height);
  const x = clampValue(box.centerX - size.width / 2, MARGIN, vw - MARGIN - size.width);
  return { x, y };
}

function placeBelowLeft(box: ScreenBox, size: { width: number; height: number }) {
  const vw = viewport.value.width;
  const vh = viewport.value.height;
  if (!vw || !vh) return { x: box.left, y: box.bottom + MARGIN };
  let x = box.left;
  if (x + size.width > vw - MARGIN) x = box.right - size.width;
  x = clampValue(x, MARGIN, vw - MARGIN - size.width);
  let y = box.bottom + MARGIN;
  if (y + size.height > vh - MARGIN) y = box.top - MARGIN - size.height;
  y = clampValue(y, MARGIN, vh - MARGIN - size.height);
  return { x, y };
}

function placePopoverForFace(
  box: ScreenBox,
  faceId: number | null | undefined,
  size: { width: number; height: number }
) {
  if (faceId != null) {
    const labelSize = labelSizes[Number(faceId)];
    if (labelSize && labelSize.height > 0) {
      const labelPosition = placeLabel(box, labelSize);
      const labelIsBelow = labelPosition.y >= box.bottom - 0.5;
      if (labelIsBelow) {
        const vw = viewport.value.width;
        const vh = viewport.value.height;
        if (!vw || !vh) {
          return {
            x: labelPosition.x,
            y: labelPosition.y + labelSize.height + MARGIN,
          };
        }
        let x = labelPosition.x;
        if (x + size.width > vw - MARGIN) {
          x = labelPosition.x + labelSize.width - size.width;
        }
        x = clampValue(x, MARGIN, vw - MARGIN - size.width);
        let y = labelPosition.y + labelSize.height + MARGIN;
        if (y + size.height > vh - MARGIN) {
          y = box.top - MARGIN - size.height;
        }
        y = clampValue(y, MARGIN, vh - MARGIN - size.height);
        return { x, y };
      }
    }
  }
  return placeBelowLeft(box, size);
}

const labelReady = reactive<Record<number, boolean>>({});

function labelStyle(item: { face: any; box: ScreenBox }) {
  const id = Number(item.face.face_id);
  const measured = labelSizes[id];
  const ready = Boolean(measured && labelReady[id]);
  if (measured && !labelReady[id]) {
    requestAnimationFrame(() => {
      if (labelSizes[id]) {
        labelReady[id] = true;
      }
    });
  }
  const size = measured || { width: 0, height: 24 };
  const position = placeLabel(item.box, size);
  const posTransition = labelTransition.value;
  return {
    left: `${position.x}px`,
    top: `${position.y}px`,
    opacity: ready ? 1 : 0,
    transition: ready
      ? (posTransition === 'none' ? 'opacity 0.15s ease' : `opacity 0.15s ease, ${posTransition}`)
      : 'none',
  };
}

const menuStyle = computed(() => {
  const box = selectedBox.value;
  if (!box) return {};
  const moreBox = moreButtonBox.value;
  if (moreBox) {
    const vw = viewport.value.width;
    const vh = viewport.value.height;
    let x = moreBox.left;
    if (x + menuSize.value.width > vw - MARGIN) x = moreBox.right - menuSize.value.width;
    x = clampValue(x, MARGIN, Math.max(MARGIN, vw - MARGIN - menuSize.value.width));
    let y = moreBox.bottom + MARGIN;
    if (y + menuSize.value.height > vh - MARGIN) {
      y = box.top - MARGIN - menuSize.value.height;
    }
    y = clampValue(y, MARGIN, Math.max(MARGIN, vh - MARGIN - menuSize.value.height));
    return { left: `${x}px`, top: `${y}px` };
  }
  const position = placePopoverForFace(box, selectedFaceId.value, menuSize.value);
  return { left: `${position.x}px`, top: `${position.y}px` };
});

const editorStyle = computed(() => {
  const box = editorBox.value;
  if (!box) return {};
  const position = placePopoverForFace(box, editorFaceId.value, editorSize.value);
  return { left: `${position.x}px`, top: `${position.y}px` };
});

function setLabelElement(faceId: number, element: any) {
  if (element instanceof HTMLElement) {
    labelElements.set(Number(faceId), element);
  } else {
    labelElements.delete(Number(faceId));
    delete labelSizes[Number(faceId)];
    delete labelReady[Number(faceId)];
  }
}

function sameSize(a: { width: number; height: number }, b: { width: number; height: number }) {
  return Math.abs(a.width - b.width) < 0.25 && Math.abs(a.height - b.height) < 0.25;
}

function measureElements() {
  const root = rootRef.value;
  if (root) {
    const width = root.clientWidth;
    const height = root.clientHeight;
    if (viewport.value.width !== width || viewport.value.height !== height) {
      viewport.value = { width, height };
    }
  }
  for (const [faceId, element] of labelElements) {
    const rect = element.getBoundingClientRect();
    const next = { width: rect.width, height: rect.height };
    if (!labelSizes[faceId] || !sameSize(labelSizes[faceId], next)) {
      labelSizes[faceId] = next;
    }
  }
  if (menuEl.value) {
    const rect = menuEl.value.getBoundingClientRect();
    const next = { width: rect.width, height: rect.height };
    if (!sameSize(menuSize.value, next)) menuSize.value = next;
  }
  if (editorEl.value) {
    const rect = editorEl.value.getBoundingClientRect();
    const next = { width: rect.width, height: rect.height };
    if (!sameSize(editorSize.value, next)) editorSize.value = next;
  }
  const activeMoreButtonEl = selectedFaceId.value != null
    ? moreButtonElements.get(selectedFaceId.value) ?? null
    : null;
  if (root && activeMoreButtonEl) {
    const rootRect = root.getBoundingClientRect();
    const rect = activeMoreButtonEl.getBoundingClientRect();
    const next = {
      left: rect.left - rootRect.left,
      top: rect.top - rootRect.top,
      right: rect.right - rootRect.left,
      bottom: rect.bottom - rootRect.top,
      width: rect.width,
      height: rect.height,
    };
    const previous = moreButtonBox.value;
    if (
      !previous
      || Math.abs(previous.left - next.left) >= 0.25
      || Math.abs(previous.top - next.top) >= 0.25
      || Math.abs(previous.width - next.width) >= 0.25
      || Math.abs(previous.height - next.height) >= 0.25
    ) {
      moreButtonBox.value = next;
    }
  } else if (moreButtonBox.value) {
    moreButtonBox.value = null;
  }
}

onUpdated(measureElements);

function isBoxOutside(box: ScreenBox) {
  const vw = viewport.value.width;
  const vh = viewport.value.height;
  return box.right <= 0 || box.left >= vw || box.bottom <= 0 || box.top >= vh;
}

function setHovered(faceId: number) {
  if (hoverTimer) {
    clearTimeout(hoverTimer);
    hoverTimer = null;
  }
  hoveredFaceId.value = Number(faceId);
}

function clearHoveredSoon(faceId: number) {
  if (hoverTimer) clearTimeout(hoverTimer);
  hoverTimer = setTimeout(() => {
    hoverTimer = null;
    if (Number(hoveredFaceId.value) === Number(faceId)) hoveredFaceId.value = null;
  }, 150);
}

function cancelDrawing() {
  drawPointerId = null;
  drawStart = null;
  draftBox.value = null;
}

function clearUndoTimer() {
  if (undoTimeout) {
    clearTimeout(undoTimeout);
    undoTimeout = null;
  }
}

function clearEditorSearchTimer() {
  if (editorSearchTimer) {
    clearTimeout(editorSearchTimer);
    editorSearchTimer = null;
  }
}

function closeEditor() {
  clearEditorSearchTimer();
  editorRequest++;
  interaction.value = 'none';
  editorFaceId.value = null;
  if (manualBox.value) manualBox.value = null;
  editorQuery.value = '';
  editorResults.value = [];
  editorLoading.value = false;
  editorHighlighted.value = -1;
  composing.value = false;
}

function closeInteraction() {
  if (interaction.value === 'input') {
    closeEditor();
  } else {
    interaction.value = 'none';
  }
}

function resetFaceUi() {
  closeInteraction();
  selectedFaceId.value = null;
  hoveredFaceId.value = null;
  manualBox.value = null;
  cancelDrawing();
  composeValueReset();
}

function composeValueReset() {
  composing.value = false;
  clearEditorSearchTimer();
}

async function loadFaces() {
  const request = ++loadRequest;
  if (!props.active || !props.fileId) {
    faces.value = [];
    resetFaceUi();
    return;
  }
  const result = await getFileFaces(Number(props.fileId));
  if (request !== loadRequest) return;
  faces.value = Array.isArray(result) ? result : [];
  if (selectedFaceId.value != null && !selectedFace.value) {
    closeInteraction();
    selectedFaceId.value = null;
    hoveredFaceId.value = null;
  }
  if (editorFaceId.value != null && !editorFace.value) {
    closeInteraction();
  }
}

async function refreshAfterChange() {
  await loadFaces();
}

function selectFace(face: any) {
  if (props.addFaceMode) return;
  const id = Number(face.face_id);
  if (selectedFaceId.value === id) {
    if (interaction.value !== 'none') closeInteraction();
    return;
  }
  if (interaction.value !== 'none') closeInteraction();
  selectedFaceId.value = id;
}

function focusEditorInput(selectAll: boolean) {
  const input = editorInputEl.value;
  if (!input) return;
  input.focus();
  if (selectAll) input.select();
}

function beginEditor(faceId: number | null, mode: 'assign' | 'rename', box: ImageBox | null, prefill: string) {
  popoversHidden.value = false;
  if (transformSettleTimer) {
    clearTimeout(transformSettleTimer);
    transformSettleTimer = null;
  }
  clearEditorSearchTimer();
  editorRequest++;
  interaction.value = 'input';
  editorMode.value = mode;
  editorFaceId.value = faceId;
  manualBox.value = box;
  editorQuery.value = prefill;
  editorResults.value = [];
  editorHighlighted.value = -1;
  editorLoading.value = mode === 'assign';
  composing.value = false;
  void nextTick(() => {
    focusEditorInput(mode === 'rename');
    if (mode === 'assign') void fetchEditorResults();
  });
}

function openNameEditor(face: any) {
  if (props.addFaceMode) return;
  selectedFaceId.value = Number(face.face_id);
  beginEditor(Number(face.face_id), 'assign', null, '');
}

function openRenameEditor(face: any) {
  selectedFaceId.value = Number(face.face_id);
  beginEditor(Number(face.face_id), 'rename', null, String(face.person_name || ''));
}

function openFaceMenu(face: any) {
  selectedFaceId.value = Number(face.face_id);
  if (interaction.value === 'input') closeEditor();
  if (interaction.value !== 'menu') {
    menuSize.value = { width: 0, height: 0 };
  }
  interaction.value = 'menu';
  popoversHidden.value = false;
  if (transformSettleTimer) {
    clearTimeout(transformSettleTimer);
    transformSettleTimer = null;
  }
}

function updateEditorHighlight() {
  const options = editorOptions.value;
  if (options.length === 0) {
    editorHighlighted.value = -1;
    return;
  }
  const query = editorQuery.value.trim();
  if (!query) {
    editorHighlighted.value = -1;
    return;
  }
  const lower = query.toLowerCase();
  const exact = options.findIndex((option) =>
    option.kind === 'person' && option.name.trim().toLowerCase() === lower
  );
  if (exact >= 0) {
    editorHighlighted.value = exact;
    return;
  }
  const create = options.findIndex((option) => option.kind === 'create');
  editorHighlighted.value = create >= 0 ? create : 0;
}

async function fetchEditorResults() {
  if (editorMode.value !== 'assign' || interaction.value !== 'input') return;
  const request = ++editorRequest;
  editorLoading.value = true;
  try {
    const result = await searchPersonNames(editorQuery.value.trim(), 50);
    if (request !== editorRequest || interaction.value !== 'input' || editorMode.value !== 'assign') return;
    editorResults.value = Array.isArray(result) ? result : [];
    updateEditorHighlight();
    await nextTick();
    measureElements();
  } finally {
    if (request === editorRequest) editorLoading.value = false;
  }
}

function handleEditorInput() {
  editorHighlighted.value = -1;
  if (editorMode.value !== 'assign') return;
  clearEditorSearchTimer();
  editorLoading.value = true;
  editorSearchTimer = setTimeout(() => {
    editorSearchTimer = null;
    void fetchEditorResults();
  }, 120);
  updateEditorHighlight();
}

function scrollEditorOptionIntoView(index: number) {
  void nextTick(() => {
    const option = editorListEl.value?.querySelector(`[data-option-index="${index}"]`) as HTMLElement | null;
    option?.scrollIntoView({ block: 'nearest' });
  });
}

function handleEditorKeydown(event: KeyboardEvent) {
  if (event.isComposing || composing.value || (event as any).keyCode === 229) return;
  if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
    if (editorMode.value !== 'assign') return;
    const options = editorOptions.value;
    if (options.length === 0) return;
    event.preventDefault();
    event.stopPropagation();
    const direction = event.key === 'ArrowDown' ? 1 : -1;
    const start = editorHighlighted.value < 0 ? 0 : editorHighlighted.value;
    const next = (start + direction + options.length) % options.length;
    editorHighlighted.value = next;
    scrollEditorOptionIntoView(next);
    return;
  }
  if (event.key === 'Enter') {
    event.preventDefault();
    event.stopPropagation();
    if (!editorQuery.value.trim()) return;
    if (editorMode.value === 'rename') {
      void submitRenamePerson();
      return;
    }
    const option = editorOptions.value[editorHighlighted.value];
    if (option) void chooseEditorOption(option);
    return;
  }
  if (event.key === 'Escape') {
    event.preventDefault();
    event.stopPropagation();
    closeInteraction();
  }
}

async function submitRenamePerson() {
  const face = editorFace.value;
  const name = editorQuery.value.trim();
  if (!face?.person_id || !name || busy.value) return;
  const currentName = String(face.person_name || '').trim();
  if (currentName.toLowerCase() === name.toLowerCase()) {
    closeInteraction();
    return;
  }
  busy.value = true;
  try {
    const matches = await searchPersonNames(name, 50);
    const existing = (Array.isArray(matches) ? matches : []).find((person: any) =>
      Number(person.id) !== Number(face.person_id)
      && String(person.name || '').trim().toLowerCase() === name.toLowerCase()
    );
    if (existing) {
      mergeConfirm.value = {
        sourcePersonId: Number(face.person_id),
        targetPersonId: Number(existing.id),
        targetName: String(existing.name || ''),
        count: Number(face.person_face_count || 0),
      };
      return;
    }
    const result = await renamePerson(Number(face.person_id), name);
    if (!result) {
      toast.error(t('face_overlay.action_failed'));
      return;
    }
    closeInteraction();
    await refreshAfterChange();
  } finally {
    busy.value = false;
  }
}

function openMergeConfirm(face: any, target: { id: number; name: string }) {
  mergeConfirm.value = {
    sourcePersonId: Number(face.person_id),
    targetPersonId: Number(target.id),
    targetName: String(target.name || ''),
    count: Number(face.person_face_count || 0),
  };
}

async function confirmMerge() {
  const pending = mergeConfirm.value;
  if (!pending || busy.value) return;
  busy.value = true;
  try {
    const result = await mergePersons([pending.sourcePersonId], pending.targetPersonId);
    if (!result) {
      toast.error(t('face_overlay.action_failed'));
      return;
    }
    mergeConfirm.value = null;
    closeInteraction();
    await refreshAfterChange();
  } finally {
    busy.value = false;
  }
}

async function renameGroupToNewName(face: any, name: string) {
  if (!face?.person_id || busy.value) return;
  busy.value = true;
  try {
    const result = await renamePerson(Number(face.person_id), name);
    if (!result) {
      toast.error(t('face_overlay.action_failed'));
      return;
    }
    closeInteraction();
    await refreshAfterChange();
  } finally {
    busy.value = false;
  }
}

async function chooseEditorOption(option: EditorOption) {
  if (!option || busy.value) return;
  if (manualBox.value) {
    if (option.kind === 'person') {
      await submitManualFace(Number(option.id), null);
    } else {
      await submitManualFace(null, option.name);
    }
    return;
  }
  const face = editorFace.value;
  if (!face) return;
  if (editorMode.value === 'rename') {
    await submitRenamePerson();
    return;
  }
  const state = getFaceState(face);
  if (option.kind === 'person') {
    if (state === 'B') {
      openMergeConfirm(face, { id: Number(option.id), name: option.name });
      return;
    }
    await moveFaceToExistingPerson(face, Number(option.id), option.name);
    return;
  }
  if (state === 'B') {
    await renameGroupToNewName(face, option.name);
  } else {
    await moveFaceToNewPerson(face, option.name);
  }
}

async function captureUndoSnapshot(faceId: number) {
  const snapshot = await getFaceActionUndoSnapshot(Number(faceId));
  if (!snapshot) {
    toast.error(t('face_overlay.action_failed'));
    return null;
  }
  return snapshot;
}

function showUndoOffer(snapshot: any, message: string) {
  clearUndoTimer();
  undoOffer.value = { snapshot, message };
  undoTimeout = setTimeout(() => {
    undoTimeout = null;
    undoOffer.value = null;
  }, 5000);
}

async function undoLastAction() {
  const offer = undoOffer.value;
  if (!offer || busy.value) return;
  busy.value = true;
  try {
    const undone = await undoFaceAction(offer.snapshot);
    if (!undone) {
      toast.error(t('face_overlay.action_failed'));
      return;
    }
    clearUndoTimer();
    undoOffer.value = null;
    await refreshAfterChange();
    if (visibleFaces.value.some((face) => Number(face.face_id) === Number(offer.snapshot.faceId))) {
      selectedFaceId.value = Number(offer.snapshot.faceId);
    }
  } finally {
    busy.value = false;
  }
}

async function moveFaceToExistingPerson(face: any, targetPersonId: number, targetName: string) {
  const snapshot = await captureUndoSnapshot(Number(face.face_id));
  if (!snapshot || busy.value) return;
  busy.value = true;
  try {
    const result = await reassignFaces([Number(face.face_id)], targetPersonId, null);
    if (!result) {
      toast.error(t('face_overlay.action_failed'));
      return;
    }
    closeInteraction();
    await refreshAfterChange();
    showUndoOffer(snapshot, t('face_overlay.moved_to_person', { name: targetName }));
  } finally {
    busy.value = false;
  }
}

async function moveFaceToNewPerson(face: any, name: string) {
  const snapshot = await captureUndoSnapshot(Number(face.face_id));
  if (!snapshot || busy.value) return;
  busy.value = true;
  try {
    const result = await reassignFaces([Number(face.face_id)], null, name);
    if (!result) {
      toast.error(t('face_overlay.action_failed'));
      return;
    }
    snapshot.createdPersonId = Number(result.id);
    closeInteraction();
    await refreshAfterChange();
    showUndoOffer(snapshot, t('face_overlay.moved_to_person', { name }));
  } finally {
    busy.value = false;
  }
}

async function removeFaceFromPerson(face: any) {
  if (!face?.person_id || busy.value) return;
  const state = getFaceState(face);
  const snapshot = await captureUndoSnapshot(Number(face.face_id));
  if (!snapshot) return;
  busy.value = true;
  try {
    const ok = await removeFacesFromPerson([Number(face.face_id)], Number(face.person_id));
    if (!ok) {
      toast.error(t('face_overlay.action_failed'));
      return;
    }
    closeInteraction();
    await refreshAfterChange();
    showUndoOffer(
      snapshot,
      state === 'C'
        ? t('face_overlay.removed_from_person', { name: face.person_name || '' })
        : t('face_overlay.not_same_person')
    );
  } finally {
    busy.value = false;
  }
}

async function ignoreFace(face: any) {
  if (!face || busy.value) return;
  const snapshot = await captureUndoSnapshot(Number(face.face_id));
  if (!snapshot) return;
  busy.value = true;
  try {
    const ok = await ignoreFaces([Number(face.face_id)], true);
    if (!ok) {
      toast.error(t('face_overlay.action_failed'));
      return;
    }
    closeInteraction();
    await refreshAfterChange();
    showUndoOffer(snapshot, t('face_overlay.ignored_this_face'));
  } finally {
    busy.value = false;
  }
}

async function setCover(face: any) {
  if (!face?.person_id || face.is_cover || busy.value) return;
  busy.value = true;
  try {
    const thumbnail = await setPersonCoverFace(Number(face.person_id), Number(face.face_id));
    if (!thumbnail) {
      toast.error(t('face_overlay.action_failed'));
      return;
    }
    closeInteraction();
    await refreshAfterChange();
  } finally {
    busy.value = false;
  }
}

async function navigateToPerson(face: any) {
  if (!face?.person_id) return;
  closeInteraction();
  await tauriEmit('message-from-image-viewer', {
    message: 'navigate-person',
    personId: Number(face.person_id),
    personName: face.person_name || '',
  });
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
      toast.error(t('face_overlay.action_failed'));
      return;
    }
    closeInteraction();
    emit('face-add-mode-change', false);
    await refreshAfterChange();
    if (visibleFaces.value.some((face) => Number(face.face_id) === Number(faceId))) {
      selectedFaceId.value = Number(faceId);
    }
  } finally {
    busy.value = false;
  }
}

function pointFromClient(clientX: number, clientY: number, clampToImage: boolean) {
  const root = rootRef.value;
  if (!root) return null;
  const rect = root.getBoundingClientRect();
  const imageWidth = Number(props.imageWidth || 0);
  const imageHeight = Number(props.imageHeight || 0);
  if (imageWidth <= 0 || imageHeight <= 0) return null;
  const angle = (Number(props.rotation || 0) * Math.PI) / 180;
  const cos = Math.cos(angle);
  const sin = Math.sin(angle);
  const scale = Math.max(Math.abs(Number(props.scale || 1)), 0.01);
  const centerX = rect.left + Number(props.imageLeft || 0) + imageWidth / 2;
  const centerY = rect.top + Number(props.imageTop || 0) + imageHeight / 2;
  const dx = clientX - centerX;
  const dy = clientY - centerY;
  let x = (dx * cos + dy * sin) / scale + imageWidth / 2;
  let y = (-dx * sin + dy * cos) / scale + imageHeight / 2;
  if (!clampToImage && (x < 0 || y < 0 || x > imageWidth || y > imageHeight)) return null;
  x = Math.min(imageWidth, Math.max(0, x));
  y = Math.min(imageHeight, Math.max(0, y));
  return { x, y };
}

function startDrawing(event: PointerEvent) {
  if (!props.addFaceMode || manualBox.value || interaction.value !== 'none' || drawPointerId !== null) return;
  if (event.pointerType === 'mouse' && event.button !== 0) return;
  const point = pointFromClient(event.clientX, event.clientY, false);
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
  const point = pointFromClient(event.clientX, event.clientY, true);
  if (!point) return;
  event.preventDefault();
  draftBox.value = draftBoxFromPoints(drawStart, point);
}

function draftBoxFromPoints(start: { x: number; y: number }, end: { x: number; y: number }): ImageBox {
  const x = Math.min(start.x, end.x);
  const y = Math.min(start.y, end.y);
  return {
    x,
    y,
    width: Math.max(start.x, end.x) - x,
    height: Math.max(start.y, end.y) - y,
  };
}

function finishDrawing(event: PointerEvent) {
  if (drawPointerId !== event.pointerId || !drawStart) return;
  const point = pointFromClient(event.clientX, event.clientY, true);
  const start = drawStart;
  drawPointerId = null;
  drawStart = null;
  draftBox.value = null;
  (event.currentTarget as HTMLElement | null)?.releasePointerCapture?.(event.pointerId);
  if (!point) return;
  const box = draftBoxFromPoints(start, point);
  if (box.width < 3 || box.height < 3) return;
  selectedFaceId.value = null;
  beginEditor(null, 'assign', box, '');
}

function handleWindowKeydown(event: KeyboardEvent) {
  if (!props.active || mergeConfirm.value) return;
  if (event.key === 'Escape' && !event.repeat) {
    if (interaction.value !== 'none') {
      event.preventDefault();
      event.stopPropagation();
      closeInteraction();
      return;
    }
    if (selectedFaceId.value !== null) {
      event.preventDefault();
      event.stopPropagation();
      selectedFaceId.value = null;
      hoveredFaceId.value = null;
      return;
    }
    if (props.addFaceMode) {
      event.preventDefault();
      event.stopPropagation();
      cancelDrawing();
      if (manualBox.value) closeEditor();
      emit('face-add-mode-change', false);
    }
  }
}

function isOverlayUiTarget(target: EventTarget | null) {
  return target instanceof Element
    && Boolean(target.closest('[data-face-overlay-ui],[data-face-hit],[role="dialog"]'));
}

function handleDocumentPointerDown(event: PointerEvent) {
  if (!props.active || mergeConfirm.value) return;
  if (isOverlayUiTarget(event.target)) return;
  if (interaction.value === 'none' && selectedFaceId.value === null) return;
  outsidePointer = { id: event.pointerId, x: event.clientX, y: event.clientY };
}

function handleDocumentPointerUp(event: PointerEvent) {
  if (!outsidePointer || outsidePointer.id !== event.pointerId) return;
  const start = outsidePointer;
  outsidePointer = null;
  if (mergeConfirm.value) return;
  const moved = Math.hypot(event.clientX - start.x, event.clientY - start.y);
  if (moved > 4) return;
  if (isOverlayUiTarget(event.target)) return;
  if (interaction.value !== 'none') {
    closeInteraction();
  } else if (selectedFaceId.value !== null) {
    selectedFaceId.value = null;
    hoveredFaceId.value = null;
  }
}

function handleDocumentPointerCancel() {
  outsidePointer = null;
}

watch(() => props.fileId, () => {
  resetFaceUi();
});

watch(() => props.active, (active) => {
  if (!active) resetFaceUi();
});

watch(() => [props.fileId, props.active], () => {
  void loadFaces();
}, { immediate: true });

watch(() => props.addFaceMode, (enabled) => {
  if (enabled) {
    closeInteraction();
    selectedFaceId.value = null;
    hoveredFaceId.value = null;
    cancelDrawing();
  } else {
    cancelDrawing();
    if (manualBox.value) closeEditor();
  }
});

watch(() => props.fileId, () => {
  closeInteraction();
  selectedFaceId.value = null;
  hoveredFaceId.value = null;
  cancelDrawing();
});

watch(() => [props.scale, props.rotation, props.imageLeft, props.imageTop, props.imageWidth, props.imageHeight], () => {
  if (interaction.value === 'none') return;
  popoversHidden.value = true;
  if (transformSettleTimer) clearTimeout(transformSettleTimer);
  transformSettleTimer = setTimeout(() => {
    transformSettleTimer = null;
    popoversHidden.value = false;
  }, 350);
});

watch(popoversHidden, (hidden) => {
  if (!hidden && interaction.value === 'input') {
    void nextTick(() => focusEditorInput(false));
  }
});

watch(() => visibleFaces.value.map((face) => Number(face.face_id)).join(','), () => {
  if (selectedFaceId.value != null && !selectedFace.value) {
    closeInteraction();
    selectedFaceId.value = null;
    hoveredFaceId.value = null;
  }
  if (editorFaceId.value != null && !editorFace.value) {
    closeInteraction();
  }
});

watch(selectedBox, (box) => {
  if (selectedFaceId.value != null && (!box || isBoxOutside(box))) {
    closeInteraction();
    selectedFaceId.value = null;
    hoveredFaceId.value = null;
  }
});

watch(selectedFaceId, () => {
  moreButtonBox.value = null;
});

watch(pendingScreenBox, (box) => {
  if (manualBox.value && box && isBoxOutside(box)) {
    closeInteraction();
  }
});

onMounted(() => {
  window.addEventListener('keydown', handleWindowKeydown, true);
  window.addEventListener('pointerdown', handleDocumentPointerDown, true);
  window.addEventListener('pointerup', handleDocumentPointerUp, true);
  window.addEventListener('pointercancel', handleDocumentPointerCancel, true);
  if (rootRef.value && typeof ResizeObserver !== 'undefined') {
    resizeObserver = new ResizeObserver(() => measureElements());
    resizeObserver.observe(rootRef.value);
  }
  void nextTick(measureElements);
});

onBeforeUnmount(() => {
  window.removeEventListener('keydown', handleWindowKeydown, true);
  window.removeEventListener('pointerdown', handleDocumentPointerDown, true);
  window.removeEventListener('pointerup', handleDocumentPointerUp, true);
  window.removeEventListener('pointercancel', handleDocumentPointerCancel, true);
  resizeObserver?.disconnect();
  resizeObserver = null;
  if (editorSearchTimer) clearTimeout(editorSearchTimer);
  if (hoverTimer) clearTimeout(hoverTimer);
  if (transformSettleTimer) clearTimeout(transformSettleTimer);
  clearUndoTimer();
  cancelDrawing();
});
</script>
