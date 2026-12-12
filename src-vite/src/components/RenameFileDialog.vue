<template>
  <MessageBox
    position-key="rename-file"
    :title="dialogHeader.title"
    :subtitle="dialogHeader.subtitle"
    :showInput="true"
    :inputText="name"
    :inputPlaceholder="$t('msgbox.rename_file.placeholder')"
    :inputExtension="extension"
    :needValidateInput="true"
    :OkText="$t('msgbox.rename_file.ok')"
    :cancelText="$t('msgbox.cancel')"
    :errorMessage="errorMessage"
    @ok="$emit('ok', $event)"
    @cancel="$emit('cancel')"
    @reset="$emit('reset')"
  />
</template>

<script setup lang="ts">
import { computed } from 'vue';
import { useI18n } from 'vue-i18n';
import MessageBox from '@/components/MessageBox.vue';
import { combineFileName, formatSelectionDialogHeader } from '@/common/utils';

const props = defineProps<{
  name?: string;
  extension?: string;
  errorMessage?: string;
}>();

defineEmits<{
  ok: [value: string];
  cancel: [];
  reset: [];
}>();

const { t } = useI18n();
const dialogHeader = computed(() =>
  formatSelectionDialogHeader(
    t('msgbox.rename_file.title'),
    t,
    1,
    combineFileName(props.name || '', props.extension || ''),
  ),
);
</script>
