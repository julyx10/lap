<template>
  <div ref="rootRef" class="relative min-w-0 w-full">
    <div
      :class="[
        'flex items-center gap-1 w-full min-w-0 rounded-box border bg-base-100 focus-within:border-primary transition-colors tabular-nums select-none outline-none',
        open ? 'border-primary' : 'border-base-content/20',
        size === 'xs' ? 'h-6 px-1.5 text-[11px]' : 'h-8 px-2 text-xs',
        disabled ? 'opacity-50 pointer-events-none' : '',
      ]"
      @paste.prevent="onPaste"
    >
      <div class="flex items-center min-w-0 flex-1 overflow-hidden">
        <template v-for="(item, idx) in displayItems" :key="idx">
          <span v-if="item.sep" class="text-base-content/35 shrink-0" :class="item.sep === ' ' ? 'w-1.5' : ''">{{ item.sep }}</span>
          <span
            v-else-if="item.key"
            :ref="el => setSegmentRef(item.key!, el)"
            role="spinbutton"
            tabindex="0"
            :aria-label="item.key"
            class="rounded-xs px-0.5 outline-none transition-colors cursor-default shrink-0"
            :class="[
              activeSegment === item.key ? 'bg-primary/20 text-base-content' : (parsedSegments ? 'text-base-content hover:bg-base-content/10' : 'text-base-content/40 hover:bg-base-content/10'),
            ]"
            @focus="onSegmentFocus(item.key!)"
            @blur="onSegmentBlur(item.key!)"
            @click.stop="onSegmentClick(item.key!)"
            @keydown="onSegmentKeydown(item.key!, $event)"
            @wheel.prevent.stop="onSegmentWheel(item.key!, $event)"
          >{{ item.text }}</span>
        </template>
      </div>

      <button
        ref="calendarBtnRef"
        type="button"
        class="p-0.5 rounded hover:bg-base-content/10 text-base-content/50 hover:text-base-content cursor-pointer shrink-0 transition-colors outline-none"
        :class="{ 'text-primary!': open }"
        :disabled="disabled"
        :aria-expanded="open"
        @click.stop="togglePopover"
      >
        <IconCalendar :class="size === 'xs' ? 'w-3 h-3' : 'w-3.5 h-3.5'" />
      </button>
    </div>

    <Teleport to="body">
      <div
        v-if="open"
        ref="popoverRef"
        class="fixed z-800 w-64 ui-popover p-2.5 select-none"
        :style="popoverStyle"
        @mousedown.stop
        @click.stop
        @keydown.stop="onPopoverKeydown"
      >
        <!-- Header -->
        <div class="flex items-center justify-between gap-1 mb-2">
          <button
            type="button"
            class="p-1 rounded-field transition-colors"
            :class="canStepPrev ? 'hover:bg-base-content/10 text-base-content/70 hover:text-base-content cursor-pointer' : 'text-base-content/20 cursor-default'"
            :disabled="!canStepPrev"
            @click="stepView(-1)"
          >
            <IconLeft class="w-3.5 h-3.5" />
          </button>

          <button
            type="button"
            class="px-2 py-1 rounded-field text-xs font-medium text-base-content hover:bg-base-content/10 cursor-pointer transition-colors"
            @click="cycleViewMode"
          >
            {{ headerLabel }}
          </button>

          <button
            type="button"
            class="p-1 rounded-field transition-colors"
            :class="canStepNext ? 'hover:bg-base-content/10 text-base-content/70 hover:text-base-content cursor-pointer' : 'text-base-content/20 cursor-default'"
            :disabled="!canStepNext"
            @click="stepView(1)"
          >
            <IconRight class="w-3.5 h-3.5" />
          </button>
        </div>

        <!-- Days Grid -->
        <template v-if="viewMode === 'days'">
          <div class="grid grid-cols-7 gap-0.5 mb-1 text-center text-[11px] font-medium text-base-content/50">
            <div v-for="(label, idx) in weekdayLabels" :key="idx" class="h-6 flex items-center justify-center">
              {{ label }}
            </div>
          </div>
          <div class="grid grid-cols-7 gap-0.5 text-center">
            <button
              v-for="cell in monthCells"
              :key="cell.key"
              type="button"
              :disabled="!isYearAllowed(cell.year)"
              class="h-7 rounded-field text-xs tabular-nums flex items-center justify-center transition-colors"
              :class="dayCellClass(cell)"
              @click="selectDay(cell)"
            >
              {{ cell.day }}
            </button>
          </div>
        </template>

        <!-- Months Grid -->
        <div v-else-if="viewMode === 'months'" class="grid grid-cols-3 gap-1.5 py-1">
          <button
            v-for="(label, idx) in monthLabels"
            :key="idx"
            type="button"
            :disabled="!isYearAllowed(viewYear)"
            class="h-9 rounded-field text-xs flex items-center justify-center transition-colors"
            :class="monthCellClass(idx + 1)"
            @click="selectMonth(idx + 1)"
          >
            {{ label }}
          </button>
        </div>

        <!-- Years Grid -->
        <div v-else class="grid grid-cols-3 gap-1.5 py-1">
          <button
            v-for="year in yearGrid"
            :key="year"
            type="button"
            :disabled="!isYearAllowed(year)"
            class="h-9 rounded-field text-xs tabular-nums flex items-center justify-center transition-colors"
            :class="yearCellClass(year)"
            @click="selectYear(year)"
          >
            {{ year }}
          </button>
        </div>

        <!-- Time / Footer Bar -->
        <div
          class="mt-2 pt-2 border-t border-base-content/10 flex items-center justify-between gap-2"
        >
          <div v-if="withTime" class="flex items-center gap-1 tabular-nums">
            <IconClock class="w-3.5 h-3.5 text-base-content/50 shrink-0" />
            <div class="flex items-center rounded-field bg-base-300/60 border border-base-content/10 px-1 py-0.5 text-xs">
              <template v-for="(key, idx) in (['hour', 'minute', 'second'] as const)" :key="key">
                <span v-if="idx > 0" class="text-base-content/40 px-0.5">:</span>
                <span
                  role="spinbutton"
                  tabindex="0"
                  class="px-1 py-0.5 rounded-xs outline-none cursor-default transition-colors"
                  :class="activeSegment === key ? 'bg-primary/20 text-base-content' : 'text-base-content/80 hover:bg-base-content/10'"
                  @focus="onSegmentFocus(key)"
                  @blur="onSegmentBlur(key)"
                  @keydown="onSegmentKeydown(key, $event)"
                  @wheel.prevent.stop="onSegmentWheel(key, $event)"
                >{{ pad2(effectiveSegments[key]) }}</span>
              </template>
            </div>
          </div>

          <div class="flex items-center gap-1 ml-auto">
            <button
              v-if="allowClear && modelValue"
              type="button"
              class="px-2 py-0.5 rounded-field text-xs text-base-content/60 hover:text-error hover:bg-base-content/10 cursor-pointer transition-colors"
              @click="clearValue"
            >
              {{ $t('file_info.clear') }}
            </button>
            <button
              type="button"
              class="px-2 py-0.5 rounded-field text-xs text-primary hover:bg-primary/15 cursor-pointer transition-colors"
              @click="pickNowOrToday"
            >
              {{ todayLabel }}
            </button>
          </div>
        </div>
      </div>
    </Teleport>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { IconCalendar, IconClock, IconLeft, IconRight } from '@/common/icons';
import {
  applySegmentDigit,
  buildCalendarMonthCells,
  buildYearGrid,
  clampDayInMonth,
  clampYear,
  computeYearGridStart,
  currentDateTimeSegments,
  DEFAULT_MIN_YEAR,
  formatPickerValue,
  getDefaultMaxYear,
  normalizeYearBounds,
  parsePickerValue,
  stepDateTimeSegment,
  type CalendarDayCell,
  type DateTimeSegmentKey,
  type DateTimeSegments,
} from '@/common/datePicker';

const props = withDefaults(defineProps<{
  modelValue: string;
  withTime?: boolean;
  size?: 'xs' | 'sm';
  disabled?: boolean;
  allowClear?: boolean;
  minYear?: number;
  maxYear?: number;
}>(), {
  modelValue: '',
  withTime: false,
  size: 'sm',
  disabled: false,
  allowClear: false,
  minYear: DEFAULT_MIN_YEAR,
  maxYear: undefined,
});

const emit = defineEmits<{
  (event: 'update:modelValue', value: string): void;
  (event: 'confirm'): void;
  (event: 'cancel'): void;
}>();

const { locale, messages } = useI18n();
const localeMsg = computed(() => messages.value[locale.value] as any);

const rootRef = ref<HTMLElement | null>(null);
const calendarBtnRef = ref<HTMLButtonElement | null>(null);
const popoverRef = ref<HTMLElement | null>(null);
const segmentRefs = new Map<DateTimeSegmentKey, HTMLElement>();

const open = ref(false);
const viewMode = ref<'days' | 'months' | 'years'>('days');
const activeSegment = ref<DateTimeSegmentKey | null>(null);
const digitBuffer = ref('');
const popoverStyle = ref<{ top: string; left: string }>({ top: '0px', left: '0px' });

const yearBounds = computed(() =>
  normalizeYearBounds({
    minYear: props.minYear,
    maxYear: props.maxYear ?? getDefaultMaxYear(),
  }),
);
const isYearAllowed = (year: number) => year >= yearBounds.value.minYear && year <= yearBounds.value.maxYear;

const parsedSegments = computed(() => parsePickerValue(props.modelValue, props.withTime));
const effectiveSegments = computed<DateTimeSegments>(() => parsedSegments.value ?? currentDateTimeSegments());

const initialNow = currentDateTimeSegments();
const viewYear = ref(clampYear(parsedSegments.value?.year ?? initialNow.year, yearBounds.value));
const viewMonth = ref(parsedSegments.value?.month ?? initialNow.month);
const yearGridStart = ref(computeYearGridStart(viewYear.value, yearBounds.value));

const pad2 = (value: number) => String(Math.trunc(value)).padStart(2, '0');
const pad4 = (value: number) => String(Math.trunc(value)).padStart(4, '0');

const segmentOrder = computed<DateTimeSegmentKey[]>(() => (
  props.withTime ? ['year', 'month', 'day', 'hour', 'minute', 'second'] : ['year', 'month', 'day']
));

const displayItems = computed(() => {
  const seg = parsedSegments.value;
  const base: Array<{ key?: DateTimeSegmentKey; text?: string; sep?: string }> = [
    { key: 'year', text: seg ? pad4(seg.year) : 'YYYY' },
    { sep: '-' },
    { key: 'month', text: seg ? pad2(seg.month) : 'MM' },
    { sep: '-' },
    { key: 'day', text: seg ? pad2(seg.day) : 'DD' },
  ];
  if (props.withTime) {
    base.push(
      { sep: ' ' },
      { key: 'hour', text: seg ? pad2(seg.hour) : 'HH' },
      { sep: ':' },
      { key: 'minute', text: seg ? pad2(seg.minute) : 'mm' },
      { sep: ':' },
      { key: 'second', text: seg ? pad2(seg.second) : 'ss' },
    );
  }
  return base;
});

const weekdayLabels = computed<string[]>(() => {
  const labels = localeMsg.value?.calendar?.weekdays;
  return Array.isArray(labels) && labels.length === 7 ? labels : ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];
});

const monthLabels = computed<string[]>(() => {
  const labels = localeMsg.value?.calendar?.months;
  return Array.isArray(labels) && labels.length === 12
    ? labels
    : ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
});

const todayLabel = computed(() => {
  try {
    const label = new Intl.RelativeTimeFormat(locale.value || 'en', { numeric: 'auto' }).format(0, 'day');
    return label.charAt(0).toUpperCase() + label.slice(1);
  } catch {
    return 'Today';
  }
});

const headerLabel = computed(() => {
  if (viewMode.value === 'years') {
    const endYear = Math.min(yearBounds.value.maxYear, yearGridStart.value + 11);
    return `${yearGridStart.value} – ${endYear}`;
  }
  if (viewMode.value === 'months') {
    return String(viewYear.value);
  }
  try {
    const sample = new Date(2000, viewMonth.value - 1, 1);
    sample.setFullYear(viewYear.value);
    return new Intl.DateTimeFormat(locale.value || 'en', { year: 'numeric', month: 'short' }).format(sample);
  } catch {
    return `${viewYear.value}-${pad2(viewMonth.value)}`;
  }
});

const canStepPrev = computed(() => {
  const { minYear } = yearBounds.value;
  if (viewMode.value === 'years') return yearGridStart.value > minYear;
  if (viewMode.value === 'months') return viewYear.value > minYear;
  return viewYear.value > minYear || viewMonth.value > 1;
});

const canStepNext = computed(() => {
  const { maxYear } = yearBounds.value;
  if (viewMode.value === 'years') return yearGridStart.value + 11 < maxYear;
  if (viewMode.value === 'months') return viewYear.value < maxYear;
  return viewYear.value < maxYear || viewMonth.value < 12;
});

const monthCells = computed(() => buildCalendarMonthCells(viewYear.value, viewMonth.value));
const yearGrid = computed(() => buildYearGrid(yearGridStart.value));

function setSegmentRef(key: DateTimeSegmentKey, el: unknown) {
  if (el instanceof HTMLElement) segmentRefs.set(key, el);
  else segmentRefs.delete(key);
}

function focusSegment(key: DateTimeSegmentKey) {
  digitBuffer.value = '';
  segmentRefs.get(key)?.focus();
}

function moveSegmentFocus(current: DateTimeSegmentKey, delta: number) {
  const order = segmentOrder.value;
  const idx = order.indexOf(current);
  if (idx < 0) return;
  const nextIdx = Math.min(Math.max(idx + delta, 0), order.length - 1);
  if (nextIdx !== idx) focusSegment(order[nextIdx]);
}

function emitSegments(segments: DateTimeSegments) {
  emit('update:modelValue', formatPickerValue(segments, props.withTime));
}

function onSegmentFocus(key: DateTimeSegmentKey) {
  activeSegment.value = key;
  digitBuffer.value = '';
}

function onSegmentBlur(key: DateTimeSegmentKey) {
  if (activeSegment.value === key) {
    activeSegment.value = null;
    digitBuffer.value = '';
  }
  if (key === 'year' && parsedSegments.value && !isYearAllowed(parsedSegments.value.year)) {
    const year = clampYear(parsedSegments.value.year, yearBounds.value);
    emitSegments({
      ...parsedSegments.value,
      year,
      day: clampDayInMonth(year, parsedSegments.value.month, parsedSegments.value.day),
    });
  }
}

function onSegmentClick(key: DateTimeSegmentKey) {
  focusSegment(key);
}

function onSegmentWheel(key: DateTimeSegmentKey, event: WheelEvent) {
  if (props.disabled || Math.abs(event.deltaY) < 1) return;
  const delta = event.deltaY < 0 ? 1 : -1;
  emitSegments(stepDateTimeSegment(effectiveSegments.value, key, delta, yearBounds.value));
}

function onSegmentKeydown(key: DateTimeSegmentKey, event: KeyboardEvent) {
  if (props.disabled) return;
  if (/^\d$/.test(event.key)) {
    event.preventDefault();
    event.stopPropagation();
    const res = applySegmentDigit(effectiveSegments.value, key, digitBuffer.value, event.key, yearBounds.value);
    digitBuffer.value = res.buffer;
    emitSegments(res.segments);
    if (res.advance) moveSegmentFocus(key, 1);
    return;
  }
  switch (event.key) {
    case 'ArrowUp':
      event.preventDefault();
      event.stopPropagation();
      digitBuffer.value = '';
      emitSegments(stepDateTimeSegment(effectiveSegments.value, key, 1, yearBounds.value));
      break;
    case 'ArrowDown':
      event.preventDefault();
      event.stopPropagation();
      digitBuffer.value = '';
      emitSegments(stepDateTimeSegment(effectiveSegments.value, key, -1, yearBounds.value));
      break;
    case 'ArrowLeft':
      event.preventDefault();
      event.stopPropagation();
      moveSegmentFocus(key, -1);
      break;
    case 'ArrowRight':
    case '-':
    case ':':
    case '/':
      event.preventDefault();
      event.stopPropagation();
      moveSegmentFocus(key, 1);
      break;
    case 'Backspace':
    case 'Delete':
      if (props.allowClear) {
        event.preventDefault();
        event.stopPropagation();
        digitBuffer.value = '';
        emit('update:modelValue', '');
      }
      break;
    case 'Enter':
      event.preventDefault();
      event.stopPropagation();
      if (open.value) closePopover();
      else emit('confirm');
      break;
    case 'Escape':
      if (open.value) {
        event.preventDefault();
        event.stopPropagation();
        closePopover();
      } else {
        emit('cancel');
      }
      break;
  }
}

function onPaste(event: ClipboardEvent) {
  if (props.disabled) return;
  const text = event.clipboardData?.getData('text') || '';
  const parsed = parsePickerValue(text, props.withTime);
  if (!parsed) return;
  const year = clampYear(parsed.year, yearBounds.value);
  const clamped = {
    ...parsed,
    year,
    day: clampDayInMonth(year, parsed.month, parsed.day),
  };
  emitSegments(clamped);
  viewYear.value = clamped.year;
  viewMonth.value = clamped.month;
}

function syncViewToValue() {
  const seg = effectiveSegments.value;
  viewYear.value = clampYear(seg.year, yearBounds.value);
  viewMonth.value = seg.month;
  yearGridStart.value = computeYearGridStart(viewYear.value, yearBounds.value);
  viewMode.value = 'days';
}

function positionPopover() {
  const anchor = rootRef.value;
  const pop = popoverRef.value;
  if (!anchor || !pop) return;

  const rect = anchor.getBoundingClientRect();
  const padding = 8;
  const width = pop.offsetWidth || 256;
  const height = pop.offsetHeight || 280;

  let top = rect.bottom + 4;
  if (top + height > window.innerHeight - padding) {
    top = Math.max(padding, rect.top - height - 4);
  }

  let left = rect.right - width;
  if (left < padding) left = rect.left;
  left = Math.min(Math.max(padding, left), window.innerWidth - width - padding);

  popoverStyle.value = { top: `${Math.round(top)}px`, left: `${Math.round(left)}px` };
}

function openPopover() {
  if (props.disabled) return;
  syncViewToValue();
  open.value = true;
  void nextTick(() => {
    positionPopover();
  });
}

function closePopover() {
  open.value = false;
}

function togglePopover() {
  if (open.value) closePopover();
  else openPopover();
}

function cycleViewMode() {
  if (viewMode.value === 'days') {
    yearGridStart.value = computeYearGridStart(viewYear.value, yearBounds.value);
    viewMode.value = 'months';
  } else if (viewMode.value === 'months') {
    yearGridStart.value = computeYearGridStart(viewYear.value, yearBounds.value);
    viewMode.value = 'years';
  } else {
    viewMode.value = 'days';
  }
  void nextTick(positionPopover);
}

function stepView(delta: number) {
  const { minYear, maxYear } = yearBounds.value;
  if (delta < 0 && !canStepPrev.value) return;
  if (delta > 0 && !canStepNext.value) return;
  if (viewMode.value === 'years') {
    const maxStart = computeYearGridStart(maxYear, yearBounds.value);
    yearGridStart.value = Math.min(maxStart, Math.max(minYear, yearGridStart.value + delta * 12));
    return;
  }
  if (viewMode.value === 'months') {
    viewYear.value = clampYear(viewYear.value + delta, yearBounds.value);
    return;
  }
  let nextMonth = viewMonth.value + delta;
  let nextYear = viewYear.value;
  if (nextMonth < 1) {
    nextMonth = 12;
    nextYear -= 1;
  } else if (nextMonth > 12) {
    nextMonth = 1;
    nextYear += 1;
  }
  if (!isYearAllowed(nextYear)) return;
  viewYear.value = nextYear;
  viewMonth.value = nextMonth;
}

function selectDay(cell: CalendarDayCell) {
  if (!isYearAllowed(cell.year)) return;
  const base = effectiveSegments.value;
  emitSegments({ ...base, year: cell.year, month: cell.month, day: cell.day });
  viewYear.value = cell.year;
  viewMonth.value = cell.month;
  if (!props.withTime) {
    closePopover();
  }
}

function selectMonth(month: number) {
  if (!isYearAllowed(viewYear.value)) return;
  viewMonth.value = month;
  viewMode.value = 'days';
  void nextTick(positionPopover);
}

function selectYear(year: number) {
  if (!isYearAllowed(year)) return;
  viewYear.value = year;
  viewMode.value = 'months';
  void nextTick(positionPopover);
}

function pickNowOrToday() {
  const now = currentDateTimeSegments();
  const year = clampYear(now.year, yearBounds.value);
  const clamped = {
    ...now,
    year,
    day: clampDayInMonth(year, now.month, now.day),
  };
  emitSegments(clamped);
  viewYear.value = clamped.year;
  viewMonth.value = clamped.month;
  yearGridStart.value = computeYearGridStart(clamped.year, yearBounds.value);
  viewMode.value = 'days';
  if (!props.withTime) closePopover();
}

function clearValue() {
  emit('update:modelValue', '');
  closePopover();
}

function dayCellClass(cell: CalendarDayCell) {
  if (!isYearAllowed(cell.year)) {
    return 'text-base-content/20 opacity-40 cursor-default';
  }
  const sel = parsedSegments.value;
  if (sel && sel.year === cell.year && sel.month === cell.month && sel.day === cell.day) {
    return 'bg-primary text-primary-content font-medium shadow-xs cursor-pointer';
  }
  if (cell.isToday) {
    return 'ring-1 ring-primary/50 text-primary font-medium hover:bg-primary/10 cursor-pointer';
  }
  return cell.inCurrentMonth
    ? 'text-base-content/85 hover:bg-base-content/10 hover:text-base-content cursor-pointer'
    : 'text-base-content/25 hover:bg-base-content/5 hover:text-base-content/50 cursor-pointer';
}

function monthCellClass(month: number) {
  if (!isYearAllowed(viewYear.value)) {
    return 'text-base-content/20 opacity-40 cursor-default';
  }
  const sel = parsedSegments.value;
  const selected = sel && sel.year === viewYear.value && sel.month === month;
  if (selected) return 'bg-primary text-primary-content font-medium shadow-xs cursor-pointer';
  const isCurrent = initialNow.year === viewYear.value && initialNow.month === month;
  if (isCurrent) return 'ring-1 ring-primary/50 text-primary font-medium hover:bg-primary/10 cursor-pointer';
  return 'text-base-content/80 hover:bg-base-content/10 hover:text-base-content cursor-pointer';
}

function yearCellClass(year: number) {
  if (!isYearAllowed(year)) {
    return 'text-base-content/20 opacity-40 cursor-default';
  }
  const sel = parsedSegments.value;
  if (sel && sel.year === year) return 'bg-primary text-primary-content font-medium shadow-xs cursor-pointer';
  if (initialNow.year === year) return 'ring-1 ring-primary/50 text-primary font-medium hover:bg-primary/10 cursor-pointer';
  return 'text-base-content/80 hover:bg-base-content/10 hover:text-base-content cursor-pointer';
}

function onPopoverKeydown(event: KeyboardEvent) {
  if (event.key === 'Escape') {
    event.preventDefault();
    closePopover();
  } else if (event.key === 'Enter') {
    event.preventDefault();
    closePopover();
  }
}

function onDocumentMousedown(event: MouseEvent) {
  if (!open.value) return;
  const target = event.target as Node | null;
  if (!target) return;
  if (rootRef.value?.contains(target) || popoverRef.value?.contains(target)) return;
  closePopover();
}

let scrollFrame = 0;
function onWindowChange() {
  if (!open.value || scrollFrame) return;
  scrollFrame = requestAnimationFrame(() => {
    scrollFrame = 0;
    positionPopover();
  });
}

function onOpenWindowKeydown(event: KeyboardEvent) {
  if (!open.value || event.key !== 'Escape') return;
  event.preventDefault();
  event.stopImmediatePropagation();
  closePopover();
}

watch(open, (visible) => {
  if (visible) {
    window.addEventListener('scroll', onWindowChange, true);
    window.addEventListener('resize', onWindowChange);
    window.addEventListener('keydown', onOpenWindowKeydown, true);
  } else {
    window.removeEventListener('scroll', onWindowChange, true);
    window.removeEventListener('resize', onWindowChange);
    window.removeEventListener('keydown', onOpenWindowKeydown, true);
  }
});

watch(() => props.modelValue, () => {
  const seg = parsedSegments.value;
  if (seg && !open.value) {
    viewYear.value = clampYear(seg.year, yearBounds.value);
    viewMonth.value = seg.month;
    yearGridStart.value = computeYearGridStart(viewYear.value, yearBounds.value);
  }
});

onMounted(() => {
  document.addEventListener('mousedown', onDocumentMousedown, true);
});

onBeforeUnmount(() => {
  document.removeEventListener('mousedown', onDocumentMousedown, true);
  window.removeEventListener('scroll', onWindowChange, true);
  window.removeEventListener('resize', onWindowChange);
  window.removeEventListener('keydown', onOpenWindowKeydown, true);
  if (scrollFrame) cancelAnimationFrame(scrollFrame);
});

defineExpose({
  focus: () => focusSegment('year'),
  open: openPopover,
});
</script>
