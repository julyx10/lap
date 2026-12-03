<template>
  <slot
    v-if="$slots.trigger"
    name="trigger"
    :enter="enter"
    :leave="leave"
    :focus="focusIn"
    :blur="focusOut"
  />
  <button
    v-else
    ref="trigger"
    type="button"
    class="cursor-pointer inline-flex size-5 shrink-0 items-center justify-center rounded text-base-content/40 hover:text-base-content focus-visible:text-base-content focus-visible:outline-2 focus-visible:outline-primary"
    :aria-label="label"
    :aria-describedby="open ? tooltipId : undefined"
    @mouseenter="enter"
    @mouseleave="leave"
    @focus="focusIn"
    @blur="focusOut"
    @click.stop="toggle"
  >
    <IconInformation class="size-3.5" aria-hidden="true" />
  </button>
  <Teleport to="body">
    <Transition name="info-tooltip-fade">
    <div
      v-if="open"
      :id="tooltipId"
      ref="tooltip"
      role="tooltip"
      class="fixed z-900 w-max max-w-[min(420px,calc(100vw-16px))] rounded-box border border-base-content/30 bg-base-200/80 backdrop-blur-md px-3 py-2 text-xs leading-5 text-base-content/70 shadow-lg"
      :style="position"
      @mouseenter="enter"
      @mouseleave="leave"
    >
      <slot name="content">{{ text }}</slot>
    </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.info-tooltip-fade-enter-active,
.info-tooltip-fade-leave-active {
  transition: opacity 0.15s ease;
}

.info-tooltip-fade-enter-from,
.info-tooltip-fade-leave-to {
  opacity: 0;
}
</style>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, useId, watch } from 'vue';
import { IconInformation } from '@/common/icons';

const props = withDefaults(defineProps<{
  label: string;
  text?: string;
  hoverDelay?: number;
  placement?: 'top' | 'bottom';
  disabled?: boolean;
  anchor?: HTMLElement | null;
}>(), {
  text: '',
  hoverDelay: 500,
  placement: 'top',
  disabled: false,
  anchor: null,
});

const tooltipId = useId();
const trigger = ref<HTMLButtonElement | null>(null);
const tooltip = ref<HTMLElement | null>(null);
const hovered = ref(false);
const focused = ref(false);
const pinned = ref(false);
const dismissed = ref(false);
const open = computed(() => !props.disabled && !dismissed.value && (hovered.value || focused.value || pinned.value));
const position = ref({ left: '0px', top: '0px', visibility: 'hidden' as 'hidden' | 'visible' });
let enterTimer: ReturnType<typeof setTimeout> | undefined;
let leaveTimer: ReturnType<typeof setTimeout> | undefined;

function enter() {
  if (props.disabled) return;
  clearTimeout(enterTimer);
  clearTimeout(leaveTimer);
  if (props.hoverDelay > 0) {
    enterTimer = setTimeout(() => { hovered.value = true; }, props.hoverDelay);
  } else {
    hovered.value = true;
  }
}

function leave() {
  clearTimeout(enterTimer);
  clearTimeout(leaveTimer);
  leaveTimer = setTimeout(() => { hovered.value = false; }, 150);
}

function focusIn() {
  focused.value = true;
}

function focusOut() {
  focused.value = false;
}

function close() {
  pinned.value = false;
  dismissed.value = true;
}

function toggle() {
  if (props.disabled) return;
  if (pinned.value) close();
  else {
    dismissed.value = false;
    pinned.value = true;
  }
}

async function updatePosition() {
  await nextTick();
  const anchor = props.anchor ?? trigger.value;
  if (!anchor || !tooltip.value) return;
  const anchorBox = anchor.getBoundingClientRect();
  const box = tooltip.value.getBoundingClientRect();
  const left = Math.max(8, Math.min(anchorBox.left + (anchorBox.width - box.width) / 2, window.innerWidth - box.width - 8));
  let top = anchorBox.top - box.height - 6;
  if (props.placement === 'bottom') {
    top = anchorBox.bottom + 6;
    if (top + box.height > window.innerHeight - 8) top = anchorBox.top - box.height - 6;
  } else if (top < 8) {
    top = anchorBox.bottom + 6;
  }
  top = Math.max(8, Math.min(top, window.innerHeight - box.height - 8));
  position.value = { left: `${Math.round(left)}px`, top: `${Math.round(top)}px`, visibility: 'visible' };
}

function onPointerDown(event: PointerEvent) {
  const target = event.target as Node;
  const anchor = props.anchor ?? trigger.value;
  if (!anchor?.contains(target) && !tooltip.value?.contains(target)) close();
}

function onKeyDown(event: KeyboardEvent) {
  if (event.key === 'Escape') {
    event.stopPropagation();
    close();
  }
}

function removeListeners() {
  window.removeEventListener('resize', updatePosition);
  window.removeEventListener('scroll', updatePosition, true);
  window.removeEventListener('pointerdown', onPointerDown, true);
  window.removeEventListener('keydown', onKeyDown, true);
}

watch([hovered, focused], ([hover, focus]) => {
  if (!hover && !focus) dismissed.value = false;
});
watch(open, (visible) => {
  removeListeners();
  if (!visible) return;
  position.value.visibility = 'hidden';
  void updatePosition();
  window.addEventListener('resize', updatePosition);
  window.addEventListener('scroll', updatePosition, true);
  window.addEventListener('pointerdown', onPointerDown, true);
  window.addEventListener('keydown', onKeyDown, true);
});
watch(() => props.disabled, (disabled) => {
  if (!disabled) return;
  hovered.value = false;
  focused.value = false;
  pinned.value = false;
});
onBeforeUnmount(() => {
  clearTimeout(enterTimer);
  clearTimeout(leaveTimer);
  removeListeners();
});
</script>
