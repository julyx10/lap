<template>
  <div class="relative flex-1 min-w-0">
    <input
      ref="inputRef"
      :value="modelValue"
      type="text"
      :maxlength="maxlength"
      :placeholder="placeholder"
      class="input px-1 w-full focus:border text-base"
      autocomplete="off"
      @input="onInput"
      @focus="onFocus"
      @blur="onBlur"
      @keydown.down.prevent="moveHighlight(1)"
      @keydown.up.prevent="moveHighlight(-1)"
      @keydown.enter.prevent="handleEnter"
      @keydown.esc.prevent="handleCancel"
    />
    <div
      v-if="open && (loading || suggestions.length)"
      class="absolute left-0 top-full mt-1 z-1100 menu ui-popover w-max min-w-full max-w-72 max-h-56 overflow-y-auto"
    >
      <div v-if="loading" class="px-2 py-1 text-xs text-base-content/50">{{ $t('tooltip.loading') }}</div>
      <button
        v-for="(item, index) in suggestions"
        :key="item.id"
        type="button"
        :class="[
          'w-full px-2 py-1 flex items-center gap-2 text-left text-sm',
          index === highlighted ? 'bg-base-100/40 rounded-box' : 'hover:bg-base-100/30 hover:rounded-box',
        ]"
        @mousedown.prevent="choose(item)"
        @mouseenter="highlighted = index"
      >
        <span class="w-6 h-6 rounded-full overflow-hidden bg-base-300/70 shrink-0 flex items-center justify-center">
          <img v-if="item.thumbnail" :src="'data:image/jpeg;base64,' + item.thumbnail" class="w-full h-full object-cover" />
          <IconPerson v-else class="w-4 h-4 text-base-content/30" />
        </span>
        <span class="min-w-0 flex-1 truncate">{{ item.name }}</span>
        <span class="text-xs text-base-content/40 tabular-nums">{{ item.count }}</span>
      </button>
    </div>
  </div>
</template>

<script setup lang="ts">
import { nextTick, onMounted, onUnmounted, ref } from 'vue';
import { IconPerson } from '@/common/icons';
import { searchPersonNames } from '@/common/api';

const props = withDefaults(defineProps<{
  modelValue: string;
  excludePersonId?: number | null;
  placeholder?: string;
  autofocus?: boolean;
  maxlength?: number | string;
}>(), {
  excludePersonId: null,
  placeholder: '',
  autofocus: false,
  maxlength: 255,
});

const emit = defineEmits<{
  (event: 'update:modelValue', value: string): void;
  (event: 'select', value: any): void;
  (event: 'submit', value: string): void;
  (event: 'cancel'): void;
  (event: 'blur'): void;
}>();

const inputRef = ref<HTMLInputElement | null>(null);
const suggestions = ref<any[]>([]);
const highlighted = ref(-1);
const open = ref(false);
const loading = ref(false);
let searchTimer: ReturnType<typeof setTimeout> | null = null;
let blurTimer: ReturnType<typeof setTimeout> | null = null;
let requestId = 0;
let ignoreBlur = false;

onMounted(() => {
  if (props.autofocus) {
    nextTick(() => {
      inputRef.value?.focus();
      inputRef.value?.select();
      void fetchSuggestions(props.modelValue);
    });
  }
});

onUnmounted(() => {
  if (searchTimer) clearTimeout(searchTimer);
  if (blurTimer) clearTimeout(blurTimer);
});

function onFocus() {
  open.value = true;
  void fetchSuggestions(props.modelValue);
}

function onInput(event: Event) {
  const value = (event.target as HTMLInputElement).value;
  emit('update:modelValue', value);
  highlighted.value = -1;
  open.value = true;
  if (searchTimer) clearTimeout(searchTimer);
  searchTimer = setTimeout(() => {
    searchTimer = null;
    void fetchSuggestions(value);
  }, 140);
}

async function fetchSuggestions(query: string) {
  const current = ++requestId;
  loading.value = true;
  const result = await searchPersonNames(query.trim(), 8);
  if (current !== requestId) return;
  loading.value = false;
  suggestions.value = (Array.isArray(result) ? result : [])
    .filter((item: any) => item && Number(item.id) !== Number(props.excludePersonId));
  highlighted.value = -1;
  open.value = true;
}

function moveHighlight(delta: number) {
  if (!suggestions.value.length) return;
  open.value = true;
  const length = suggestions.value.length;
  highlighted.value = (highlighted.value + delta + length) % length;
}

function choose(item: any) {
  ignoreBlur = true;
  emit('update:modelValue', item.name || '');
  emit('select', item);
  close(true);
}

function handleEnter() {
  if (open.value && highlighted.value >= 0 && suggestions.value[highlighted.value]) {
    choose(suggestions.value[highlighted.value]);
    return;
  }
  ignoreBlur = true;
  open.value = false;
  emit('submit', props.modelValue.trim());
  close(true);
}

function handleCancel() {
  ignoreBlur = true;
  open.value = false;
  emit('cancel');
  close(true);
}

function close(blurInput: boolean) {
  suggestions.value = [];
  highlighted.value = -1;
  if (blurInput) {
    nextTick(() => inputRef.value?.blur());
    setTimeout(() => { ignoreBlur = false; }, 0);
  }
}

function onBlur() {
  if (ignoreBlur) return;
  if (blurTimer) clearTimeout(blurTimer);
  blurTimer = setTimeout(() => {
    blurTimer = null;
    if (ignoreBlur) return;
    open.value = false;
    emit('blur');
  }, 100);
}
</script>
