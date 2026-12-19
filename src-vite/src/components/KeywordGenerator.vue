<template>
  <details class="rounded-box border border-base-content/15 p-2">
    <summary class="cursor-pointer">Generate photo keywords</summary>
    <div class="mt-2 flex flex-col gap-2" @keydown.stop>
      <label>Provider <select v-model="provider" class="select select-sm" :disabled="running">
        <option v-for="name in providers" :key="name">{{ name }}</option>
      </select></label>
      <label v-if="provider !== builtin">Vision model <input v-model.trim="model" list="keyword-vision-models" class="input input-sm" :disabled="running">
        <datalist id="keyword-vision-models"><option v-for="id in models" :key="id" :value="id" /></datalist></label>
      <label v-if="cloud">API key <input v-model.trim="apiKey" type="password" autocomplete="off" class="input input-sm" :disabled="running"></label>
      <p v-if="cloud" class="text-sm">Generate sends a resized preview of each selected photo to {{ provider }}. API charges apply.</p>
      <p v-else-if="provider === builtin" class="text-sm">Matches visible subjects with LAP’s on-device AI. No account or download from a provider is needed.</p>
      <p v-else class="text-sm">Uses {{ provider }} on this computer or through a localhost SSH tunnel.</p>
      <button v-if="!running" class="t-button-default" :disabled="disabled || !model || (cloud && !apiKey)" @click="generate">
        Generate and add keywords ({{ fileIds.length }})
      </button>
      <button v-else class="t-button-default" @click="stop = true" :disabled="stop">Stop generation</button>
      <p v-if="status" role="status" class="text-sm">{{ status }}</p>
      <p v-if="error" role="alert" class="text-error text-sm">{{ error }}</p>
    </div>
  </details>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { SMART_TAG_CATEGORIES } from '@/common/smartTags';
import { config, libConfig } from '@/common/config';
import { getRawDisplayOptions } from '@/common/rawDisplay';
const props = defineProps<{ fileIds: number[], disabled: boolean }>();
const emit = defineEmits<{
  busy: [value: boolean],
  saved: [states: {file_id: number, has_tags: boolean}[]]
}>();
const builtin = 'LAP built-in' as const;
const defaults = { [builtin]: 'CLIP', Ollama: 'qwen3-vl:4b-instruct', Osaurus: 'minicpm-v-4.7-1b-jang_8m', OpenAI: 'gpt-5.4-mini', Anthropic: 'claude-haiku-5-5' };
type Provider = keyof typeof defaults;
const providers = Object.keys(defaults);
const savedProvider = localStorage.getItem('keywords.provider') as Provider;
const provider = ref<Provider>(providers.includes(savedProvider) ? savedProvider : builtin);
const modelFor = (name: Provider) => localStorage.getItem('keywords.model.' + name) || defaults[name];
const model = ref(modelFor(provider.value));
const apiKey = ref('');
const models = ref<string[]>([]);
watch(provider, async name => {
  models.value = [];
  if (name !== 'Osaurus' && name !== 'Ollama') return;
  const installed = await invoke<string[]>('keyword_models', { provider: name }).catch(() => []);
  if (provider.value === name) models.value = installed;
}, { immediate: true });
const cloud = computed(() => provider.value === 'OpenAI' || provider.value === 'Anthropic');
const running = ref(false), stop = ref(false), status = ref(''), error = ref('');
watch(provider, name => { model.value = modelFor(name); apiKey.value = ''; });
onBeforeUnmount(() => { stop.value = true; });
async function generate() {
  if (running.value || props.disabled) return;
  running.value = true;
  stop.value = false;
  emit('busy', true);
  error.value = '';
  const libraryId = libConfig._libraryId;
  const active = () => !stop.value && libraryId === libConfig._libraryId;
  const ids = [...new Set(props.fileIds)];
  const threshold = config.smartTagSearchThreshold;
  const subjects = [
    ...SMART_TAG_CATEGORIES.flatMap(group => group.items.map(item => ({
      id: item.id, prompt: item.prompt, threshold: item.threshold ?? threshold
    }))),
    ...['leaf', 'flower', 'tree', 'forest', 'mountain', 'lake', 'river', 'beach', 'ocean', 'waterfall',
      'bird', 'insect', 'butterfly', 'dog', 'cat', 'wildlife', 'architecture', 'bridge', 'street',
      'boat', 'train', 'airplane', 'snow', 'sunset', 'garden'].map(id => ({
        id, prompt: 'a photograph of a ' + id, threshold
      }))
  ];
  const states: {file_id:number, has_tags:boolean}[] = [];
  let failed = 0, skipped = 0, analyzed = 0;
  try {
    localStorage.setItem('keywords.provider', provider.value);
    localStorage.setItem('keywords.model.' + provider.value, model.value);
    for (const [index, fileId] of ids.entries()) {
      if (!active()) break;
      status.value = `Processing ${index + 1} of ${ids.length}`;
      try {
        const keywords = provider.value === builtin
          ? await invoke<string[] | null>('builtin_keywords', { libraryId, fileId, subjects })
          : await invoke<string[] | null>('suggest_keywords', {
          libraryId, fileId, rawDisplayOptions: getRawDisplayOptions(), provider: provider.value, model: model.value, apiKey: apiKey.value
        });
        if (!active()) break;
        if (keywords === null) { skipped++; continue; }
        if (keywords.length) {
          await invoke('save_keywords', { libraryId, fileId, keywords });
          states.push({ file_id: fileId, has_tags: true });
        }
        analyzed++;
      } catch (cause) {
        failed++;
        error.value = `Photo ${fileId}: ${String(cause)}`;
        if (/HTTP (401|403|404|429)|Could not reach|Library changed/i.test(String(cause))) break;
      }
    }
    status.value = `${analyzed} analyzed · ${skipped} skipped · ${failed} failed · ${ids.length - analyzed - failed - skipped} remaining`;
  } finally {
    running.value = false;
    emit('busy', false);
    if (libraryId === libConfig._libraryId && states.length) emit('saved', states);
  }
}
</script>
