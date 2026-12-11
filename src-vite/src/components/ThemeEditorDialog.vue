<template>
  <ModalDialog class="w-100" :title="title" @cancel="$emit('close')">
    <template #title-actions>
      <TButton
        :icon="IconRestore"
        buttonSize="small"
        :disabled="!hasOverrides"
        :title="$t('statusbar.restore_defaults')"
        :aria-label="$t('statusbar.restore_defaults')"
        @click="restoreDefaults"
      />
    </template>
    <div class="space-y-2 select-none">
      <div v-for="[token, labelKey, fallback] in THEME_COLOR_TOKENS" :key="token" class="flex items-center gap-2 text-sm">
        <input
          type="color"
          :aria-label="$t(labelKey, fallback)"
          class="h-7 w-8 shrink-0 cursor-pointer rounded border border-base-content/10 bg-transparent p-0"
          :value="colorPickerValue(token)"
          @input="setColor(token, ($event.target as HTMLInputElement).value)"
        />
        <span class="w-28 shrink-0 truncate text-base-content/50">{{ $t(labelKey, fallback) }}</span>
        <input
          :value="colors[token]"
          :aria-label="$t(labelKey, fallback)"
          class="input input-xs min-w-0 flex-1 font-mono"
          :class="{ 'input-error border-error focus:border-error focus:ring-error': isTokenInvalid(token) }"
          @input="setColor(token, ($event.target as HTMLInputElement).value)"
        />
      </div>
    </div>
  </ModalDialog>
</template>

<script setup lang="ts">
import { computed, ref } from 'vue';
import ModalDialog from '@/components/ModalDialog.vue';
import TButton from '@/components/TButton.vue';
import { IconRestore } from '@/common/icons';
import {
  THEME_COLOR_TOKENS,
  colorToHex,
  isReadablePair,
  isValidColorValue,
  pickReadableTextColor,
  sanitizeThemeColors,
  type ThemeColors,
} from '@/common/themes';

const props = defineProps<{
  title: string;
  defaults: ThemeColors;
  overrides?: ThemeColors | null;
}>();
const emit = defineEmits<{
  update: [colors: ThemeColors | null];
  close: [];
}>();

const colors = ref<ThemeColors>({
  ...props.defaults,
  ...(props.overrides || {}),
});
const hasOverrides = computed(() =>
  THEME_COLOR_TOKENS.some(([token]) =>
    (colors.value[token] || '').trim().toLowerCase() !== (props.defaults[token] || '').trim().toLowerCase()
  ),
);

function colorPickerValue(token: string) {
  return colorToHex(colors.value[token] || '') || '#000000';
}
function isBaseReadable() {
  return isReadablePair(colors.value['--color-base-100'], colors.value['--color-base-content']);
}
function isTokenInvalid(token: string): boolean {
  if (!isValidColorValue(colors.value[token])) return true;
  return (token === '--color-base-100' || token === '--color-base-content') && !isBaseReadable();
}
function applyColors() {
  const sanitized = sanitizeThemeColors(colors.value);
  if (!sanitized || !isReadablePair(sanitized['--color-base-100'], sanitized['--color-base-content'])) return;
  const changed: ThemeColors = {};
  for (const [token] of THEME_COLOR_TOKENS) {
    const value = sanitized[token];
    if (value && value.toLowerCase() !== (props.defaults[token] || '').trim().toLowerCase()) {
      changed[token] = value;
    }
  }
  emit('update', Object.keys(changed).length ? changed : null);
}
function setColor(token: string, value: string) {
  colors.value[token] = value;
  if (token === '--color-base-100' && isValidColorValue(value) && !isReadablePair(value, colors.value['--color-base-content'], 3)) {
    colors.value['--color-base-content'] = pickReadableTextColor(value);
  }
  applyColors();
}
function restoreDefaults() {
  colors.value = { ...props.defaults };
  emit('update', null);
}
</script>
