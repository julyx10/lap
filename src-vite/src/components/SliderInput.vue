<template>
  <div class="h-6 flex flex-col items-start justify-center" :style="{width: slider_width + 'px'}">
    <label v-if="label.length > 0" :for="id" class="mb-2">
      {{ label }}: <span>{{ sliderValue }}</span>
    </label>
    <input
      ref="inputRef"
      type="range"
      class="range range-xs [--range-fill:0]"
      v-model="sliderValue"
      :id="id"
      :min="min"
      :max="max"
      :step="step"
      @pointerdown="onPointerDown"
      @input="updateValue"
      @blur="onBlur"
      :disabled="disabled"
    />
    <Teleport to="body">
      <div
        v-if="showTooltip"
        ref="tooltipRef"
        role="tooltip"
        class="fixed z-1000 ui-popover px-2 py-0.5 text-xs tabular-nums whitespace-nowrap pointer-events-none"
        :style="tooltipStyle"
      >
        {{ tooltip }}
      </div>
    </Teleport>
  </div>
</template>

<script setup lang="js">
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue';

const props = defineProps({
  modelValue: {
    type: Number,
    required: true,
  },
  min: {
    type: Number,
    default: 0,
  },
  max: {
    type: Number,
    default: 100,
  },
  step: {
    type: Number,
    default: 1,
  },
  label: {
    type: String,
    default: '',
  },
  id: {
    type: String,
    default: 'slider-input',
  },
  slider_width: {
    type: Number,
    default: 160,
  },
  disabled: {
    type: Boolean,
    default: false,
  },
  tooltip: {
    type: String,
    default: '',
  },
});

const emit = defineEmits(['update:modelValue']);

// Define slider value
const sliderValue = ref(props.modelValue);
const inputRef = ref(null);
const tooltipRef = ref(null);
const isPointerSliding = ref(false);
const isKeyboardSliding = ref(false);
const tooltipStyle = ref({ left: '0px', top: '0px', visibility: 'hidden' });
let keyboardTimer = null;

const hasTooltip = computed(() => Boolean(props.tooltip) && !props.disabled);
const showTooltip = computed(() => hasTooltip.value && (isPointerSliding.value || isKeyboardSliding.value));

const updateTooltipPosition = () => {
  const inputEl = inputRef.value;
  const tipEl = tooltipRef.value;
  if (!inputEl || !tipEl) return;

  const rect = inputEl.getBoundingClientRect();
  const tipRect = tipEl.getBoundingClientRect();
  const thumbSize = rect.height || 16;
  const min = Number(props.min);
  const max = Number(props.max);
  const val = Number(sliderValue.value);
  const ratio = max > min ? Math.max(0, Math.min(1, (val - min) / (max - min))) : 0;
  const thumbCenterX = rect.left + thumbSize / 2 + ratio * Math.max(0, rect.width - thumbSize);
  const padding = 8;
  const left = Math.max(padding, Math.min(thumbCenterX - tipRect.width / 2, window.innerWidth - tipRect.width - padding));
  let top = rect.top - tipRect.height - 6;
  if (top < padding) top = rect.bottom + 6;

  tooltipStyle.value = { left: `${left}px`, top: `${top}px`, visibility: 'visible' };
};

const onPointerEnd = () => {
  isPointerSliding.value = false;
  window.removeEventListener('pointerup', onPointerEnd);
  window.removeEventListener('pointercancel', onPointerEnd);
};

const onPointerDown = () => {
  if (!hasTooltip.value) return;
  if (keyboardTimer) {
    clearTimeout(keyboardTimer);
    keyboardTimer = null;
  }
  isKeyboardSliding.value = false;
  isPointerSliding.value = true;
  window.addEventListener('pointerup', onPointerEnd);
  window.addEventListener('pointercancel', onPointerEnd);
  nextTick(updateTooltipPosition);
};

const onBlur = () => {
  if (keyboardTimer) {
    clearTimeout(keyboardTimer);
    keyboardTimer = null;
  }
  isKeyboardSliding.value = false;
};

// Watch for changes in the modelValue from the parent component
watch(() => props.modelValue, (newValue) => { 
  sliderValue.value = newValue; 
});

watch(() => props.disabled, (disabled) => {
  if (disabled) {
    onPointerEnd();
    onBlur();
  }
});

watch([showTooltip, () => props.tooltip, sliderValue], ([visible]) => {
  if (!visible) {
    tooltipStyle.value = { ...tooltipStyle.value, visibility: 'hidden' };
    return;
  }
  nextTick(updateTooltipPosition);
});

// Update slider value
const updateValue = () => {
  emit('update:modelValue', Number(sliderValue.value));
  if (!isPointerSliding.value && hasTooltip.value) {
    if (keyboardTimer) clearTimeout(keyboardTimer);
    isKeyboardSliding.value = true;
    keyboardTimer = setTimeout(() => {
      isKeyboardSliding.value = false;
      keyboardTimer = null;
    }, 800);
  }
};

onBeforeUnmount(() => {
  onPointerEnd();
  onBlur();
});
</script>
