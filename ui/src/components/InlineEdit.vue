<script setup lang="ts">
import { nextTick, ref } from 'vue'
const props = defineProps<{ modelValue: string; placeholder?: string; bold?: boolean; testid?: string }>()
const emit = defineEmits<{ (e: 'update:modelValue', v: string): void; (e: 'commit', v: string): void }>()
const editing = ref(false)
const text = ref('')
const input = ref<HTMLInputElement>()
async function start() { text.value = props.modelValue; editing.value = true; await nextTick(); input.value?.focus(); input.value?.select() }
function commit() { if (!editing.value) return; editing.value = false; if (text.value !== props.modelValue) { emit('update:modelValue', text.value); emit('commit', text.value) } }
function cancel() { editing.value = false }
</script>
<template>
  <input v-if="editing" ref="input" v-model="text" class="inline-input" :data-testid="testid ? testid + '-input' : undefined" :style="bold ? 'font-weight:700;font-size:15px' : ''" @keydown.enter.prevent="commit" @keydown.esc.prevent="cancel" @blur="commit" />
  <span v-else class="inline-editable" :data-testid="testid" :style="bold ? 'font-weight:700;font-size:15px;color:var(--text-primary)' : ''" :title="'✎'" @click="start">{{ modelValue || placeholder || '—' }}</span>
</template>