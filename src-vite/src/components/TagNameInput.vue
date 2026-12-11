<template>
  <div class="flex-1 min-w-0" @click.stop @mousedown.stop @dblclick.stop>
    <input
      ref="input"
      v-model="name"
      type="text"
      maxlength="255"
      class="input px-1 w-full"
      :class="compact ? 'h-6 text-inherit' : 'text-base'"
      :readonly="saving"
      :aria-invalid="!!error"
      @keydown.stop
      @keydown.enter.prevent="!$event.isComposing && emit('save', name)"
      @keydown.esc.prevent="cancel"
      @blur="!cancelled && emit('save', name)"
      @input="emit('clear-error')"
    />
    <p v-if="error && !compact" class="text-xs text-error">{{ error }}</p>
  </div>
</template>

<script setup lang="ts">
import { ref, watch, nextTick, onMounted, onBeforeUnmount } from "vue";
import { useUIStore } from "@/stores/uiStore";

const props = defineProps<{
  initialName: string;
  saving: boolean;
  error: string;
  compact?: boolean;
}>();
const emit = defineEmits<{
  save: [name: string];
  cancel: [];
  "clear-error": [];
}>();
const name = ref(props.initialName);
let cancelled = false;
function cancel() {
  if (props.saving) return;
  cancelled = true;
  emit('cancel');
}
const input = ref<HTMLInputElement | null>(null);
const uiStore = useUIStore();
onMounted(() => {
  uiStore.pushInputHandler("TagNameInput");
  input.value?.scrollIntoView({ block: "nearest" });
  input.value?.focus();
  input.value?.select();
});
onBeforeUnmount(() => uiStore.removeInputHandler("TagNameInput"));
watch(
  () => props.error,
  async (error) => {
    if (error) {
      await nextTick();
      input.value?.focus();
    }
  },
);
</script>
