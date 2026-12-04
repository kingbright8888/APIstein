<script setup lang="ts">
import { onMounted, onBeforeUnmount } from 'vue'
const props = defineProps<{ title: string; width?: string; top?: string }>()
const emit = defineEmits<{ (e: 'close'): void }>()
function key(e: KeyboardEvent) { if (e.key === 'Escape') emit('close') }
onMounted(() => window.addEventListener('keydown', key))
onBeforeUnmount(() => window.removeEventListener('keydown', key))
void props
</script>
<template>
  <div class="modal-backdrop" :style="{ paddingTop: top ?? '7vh' }" @mousedown.self="emit('close')">
    <div class="modal-box" :style="{ width: width ?? '660px' }">
      <div class="modal-head">
        <span><slot name="title">{{ title }}</slot></span>
        <button class="icon-btn" @click="emit('close')">✕</button>
      </div>
      <div class="modal-body"><slot /></div>
    </div>
  </div>
</template>