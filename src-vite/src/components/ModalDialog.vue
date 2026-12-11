<template>
  <Teleport to="body">
    <Transition name="modal">
      <div v-if="visible" class="fixed inset-0 bg-black/30 z-600" :class="{ invisible: hidden }" :inert="hidden" :aria-hidden="hidden || undefined">
        <div
          v-bind="$attrs"
          ref="modalDialogRef"
          role="dialog"
          aria-modal="true"
          :aria-label="title"
          tabindex="-1"
          class="modal-dialog max-w-[calc(100vw-2rem)] max-h-[calc(100dvh-2rem)] outline-none text-sm ui-popover overflow-hidden flex flex-col"
          :style="{ position: 'fixed', top: y + 'px', left: x + 'px' }"
        >
        <!-- title bar -->
        <div
          class="h-12 px-4 flex items-center justify-between select-none cursor-default shrink-0"
          @mousedown="dragStart"
        >
          <span class="min-w-0 flex-1 text-base">{{ title }}</span>
          <div v-if="$slots['title-actions']" class="mr-2 shrink-0" @mousedown.stop>
            <slot name="title-actions"></slot>
          </div>
          <TButton
            v-if="!hideClose"
            :icon="IconClose"
            :buttonSize="'small'"
            @mousedown.stop
            @click="clickCancel"
          />
        </div>

        <!-- dialog content -->
        <div class="px-3 pb-3 flex-1 min-h-0 flex flex-col" :class="scrollable ? 'overflow-y-auto' : 'overflow-hidden'">
          <slot></slot>
        </div>
      </div>
    </div>
    </Transition>
  </Teleport>
</template>

<script setup lang="ts">
import { ref, onMounted, onBeforeUnmount, onUnmounted, nextTick } from 'vue';
import { IconClose } from '@/common/icons';
import TButton from '@/components/TButton.vue';

defineOptions({ inheritAttrs: false });

const props = defineProps({
  hideClose: Boolean,
  hidden: Boolean,
  scrollable: { type: Boolean, default: true },
  title: { 
    type: String, 
    required: true
  },
  // When provided, dialog position is persisted in localStorage under this key
  // and restored on next mount. Without it, dialog always centers on mount.
  positionKey: {
    type: String,
    default: ''
  }
});

const emit = defineEmits(['cancel']);

const modalDialogRef = ref<HTMLDivElement | null>(null);
const visible = ref(false);
let resizeObserver: ResizeObserver | null = null;
let sizeAnimation: Animation | null = null;
let lastDialogWidth = 0;
let lastDialogHeight = 0;
let sizeAnimationReady = false;
let sizeAnimationReadyTimer: ReturnType<typeof setTimeout> | null = null;
onMounted(() => { visible.value = true; });

let previousFocus: HTMLElement | null = null;

onBeforeUnmount(() => {
  if (modalDialogRef.value?.contains(document.activeElement) && previousFocus?.isConnected) {
    previousFocus.focus({ preventScroll: true });
  }
});

const x = ref(0);
const y = ref(0);
const isDragging = ref(false);
const visibleEdge = 96;
// Auto-centered dialogs keep this much room to the window edge.
const viewportMargin = 16;
// True while the dialog is still positioning itself: it re-centers whenever its own
// content or the window changes size. Dragging the dialog hands the position to the user.
const keepCentered = ref(false);
let sizeObserver: ResizeObserver | null = null;

let startX = 0;
let startY = 0;
let initialX = 0;
let initialY = 0;

const dragStart = (event: MouseEvent) => {
  if (event.button !== 0) return;
  isDragging.value = true;
  startX = event.clientX;
  startY = event.clientY;
  initialX = x.value;
  initialY = y.value;
  document.addEventListener('mousemove', dragMove);
  document.addEventListener('mouseup', dragEnd);
};

const dragMove = (event: MouseEvent) => {
  if (isDragging.value) {
    event.preventDefault();
    // The user is placing the dialog themselves; stop re-centering it.
    keepCentered.value = false;
    
    const dx = event.clientX - startX;
    const dy = event.clientY - startY;
    
    let newX = initialX + dx;
    let newY = initialY + dy;

    if (modalDialogRef.value) {
      const boxWidth = modalDialogRef.value.offsetWidth;
      const boxHeight = modalDialogRef.value.offsetHeight;
      const windowWidth = window.innerWidth;
      const windowHeight = window.innerHeight;
      const minX = -(boxWidth - visibleEdge);
      const maxX = windowWidth - visibleEdge;
      const minY = 0;
      const maxY = windowHeight - visibleEdge;

      if (newX < minX) newX = minX;
      if (newX > maxX) newX = maxX;
      if (newY < minY) newY = minY;
      if (newY > maxY) newY = maxY;
    }
    
    x.value = newX;
    y.value = newY;
  }
};

const dragEnd = () => {
  isDragging.value = false;
  document.removeEventListener('mousemove', dragMove);
  document.removeEventListener('mouseup', dragEnd);
};

const centerDialog = () => {
  if (modalDialogRef.value) {
    const boxWidth = modalDialogRef.value.offsetWidth;
    const boxHeight = modalDialogRef.value.offsetHeight;
    // Center, but never let the dialog hang off the window: content that is taller than
    // the space we have (a long list, a small window) stays reachable from the top edge.
    const maxY = Math.max(viewportMargin, window.innerHeight - boxHeight - viewportMargin);
    x.value = Math.max(viewportMargin, (window.innerWidth - boxWidth) / 2);
    y.value = Math.min(
      Math.max((window.innerHeight - boxHeight) / 2, viewportMargin),
      maxY
    );
  }
};

const POS_PREFIX = 'lap.dialog.pos.';
// Guards against persisting the initial (0,0) if the dialog unmounts
// before the nextTick positioning pass has run.
let positionReady = false;

const loadPosition = (): boolean => {
  if (!props.positionKey) return false;
  try {
    const raw = localStorage.getItem(POS_PREFIX + props.positionKey);
    if (!raw) return false;
    const parsed = JSON.parse(raw);
    if (typeof parsed?.x !== 'number' || typeof parsed?.y !== 'number') return false;
    if (!Number.isFinite(parsed.x) || !Number.isFinite(parsed.y)) return false;
    x.value = parsed.x;
    y.value = parsed.y;
    return true;
  } catch {
    return false;
  }
};

const savePosition = () => {
  if (!props.positionKey || !positionReady) return;
  try {
    localStorage.setItem(
      POS_PREFIX + props.positionKey,
      JSON.stringify({ x: Math.round(x.value), y: Math.round(y.value) })
    );
  } catch {
    // ignore quota / private-mode errors
  }
};

function observeDialogSize() {
  const dialog = modalDialogRef.value;
  if (!dialog) return;
  lastDialogWidth = dialog.offsetWidth;
  lastDialogHeight = dialog.offsetHeight;
  sizeAnimationReady = false;
  sizeAnimationReadyTimer = setTimeout(() => {
    sizeAnimationReady = true;
    sizeAnimationReadyTimer = null;
  }, 500);
  resizeObserver = new ResizeObserver(([entry]) => {
    const target = entry.target as HTMLElement;
    if (sizeAnimation) return;
    const width = target.offsetWidth;
    const height = target.offsetHeight;
    if (!sizeAnimationReady) {
      lastDialogWidth = width;
      lastDialogHeight = height;
      return;
    }
    if (!lastDialogWidth || !lastDialogHeight || (width === lastDialogWidth && height === lastDialogHeight)) return;
    const fromWidth = lastDialogWidth;
    const fromHeight = lastDialogHeight;
    lastDialogWidth = width;
    lastDialogHeight = height;
    if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    // Keep the top-left anchor fixed: dialogs with tabs should not shift their
    // header while the body grows or shrinks.
    sizeAnimation = target.animate(
      [
        { width: `${fromWidth}px`, height: `${fromHeight}px` },
        { width: `${width}px`, height: `${height}px` },
      ],
      { duration: 180, easing: 'ease-out' },
    );
    sizeAnimation.onfinish = () => {
      sizeAnimation = null;
      if (modalDialogRef.value) {
        lastDialogWidth = modalDialogRef.value.offsetWidth;
        lastDialogHeight = modalDialogRef.value.offsetHeight;
      }
    };
  });
  resizeObserver.observe(dialog);
}

onMounted(() => {
  previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  window.addEventListener('resize', handleViewportResize);
  nextTick(() => {
    const dialog = modalDialogRef.value;
    if (!dialog) return;
    if (!dialog.contains(document.activeElement)) dialog.focus({ preventScroll: true });
    // Restore saved position if available, otherwise center.
    // Either way, clamp to viewport to handle resolution / display changes.
    if (!loadPosition()) {
      centerDialog();
      keepCentered.value = true;
    } else {
      clampPosition();
    }
    positionReady = true;
    // Keep dialogs centered as content loads, while animating later size changes.
    if (typeof ResizeObserver !== 'undefined') {
      sizeObserver = new ResizeObserver(() => {
        if (keepCentered.value) centerDialog();
      });
      if (modalDialogRef.value) sizeObserver.observe(modalDialogRef.value);
    }
    observeDialogSize();
  });
});

onUnmounted(() => {
  window.removeEventListener('resize', handleViewportResize);
  sizeObserver?.disconnect();
  sizeObserver = null;
  resizeObserver?.disconnect();
  resizeObserver = null;
  if (sizeAnimationReadyTimer) {
    clearTimeout(sizeAnimationReadyTimer);
    sizeAnimationReadyTimer = null;
  }
  sizeAnimation?.cancel();
  sizeAnimation = null;

  // In case component is unmounted while dragging
  if (isDragging.value) {
    dragEnd();
  }

  // Persist final position once per dialog session (on close), not per drag.
  savePosition();
});

const clampPosition = () => {
  if (modalDialogRef.value) {
    const boxWidth = modalDialogRef.value.offsetWidth;
    const boxHeight = modalDialogRef.value.offsetHeight;
    const windowWidth = window.innerWidth;
    const windowHeight = window.innerHeight;
    const minX = -(boxWidth - visibleEdge);
    const maxX = windowWidth - visibleEdge;
    const minY = 0;
    const maxY = windowHeight - visibleEdge;

    let newX = x.value;
    let newY = y.value;

    if (newX < minX) newX = minX;
    if (newX > maxX) newX = maxX;
    if (newY < minY) newY = minY;
    if (newY > maxY) newY = maxY;
    
    x.value = newX;
    y.value = newY;
  }
};

// The window changed size: follow it when the dialog is still ours, otherwise just keep
// the user's placement inside the new viewport.
const handleViewportResize = () => {
  if (keepCentered.value) centerDialog();
  else clampPosition();
};

const clickCancel = () => {
  emit('cancel');
};
</script>

<style scoped>
@layer components {
  .modal-dialog {
    width: 25rem;
  }
}

.modal-enter-active,
.modal-leave-active {
  transition: opacity 0.2s ease-out;
}
.modal-enter-active .modal-dialog,
.modal-leave-active .modal-dialog {
  transition: opacity 0.2s ease-out;
}

.modal-enter-from,
.modal-leave-to {
  opacity: 0;
}
.modal-enter-from .modal-dialog,
.modal-leave-to .modal-dialog {
  opacity: 0;
}
</style>
