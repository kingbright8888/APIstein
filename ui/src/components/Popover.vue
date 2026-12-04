<script setup lang="ts">
import { onMounted, onBeforeUnmount, ref } from 'vue'
const props = defineProps<{ x: number; y: number; align?: 'left' | 'right' }>()
const emit = defineEmits<{ (e: 'close'): void }>()
const el = ref<HTMLElement>()
function away(ev: MouseEvent) { if (el.value && !el.value.contains(ev.target as Node)) emit('close') }
function key(e: KeyboardEvent) { if (e.key === 'Escape') emit('close') }
onMounted(() => { setTimeout(() => window.addEventListener('mousedown', away), 0); window.addEventListener('keydown', key) })
onBeforeUnmount(() => { window.removeEventListener('mousedown', away); window.removeEventListener('keydown', key) })
const left = props.align === 'right' ? Math.max(8, props.x - 240) : props.x
</script>
<template>
  <div ref="el" class="popover" :style="{ left: left + 'px', top: y + 'px' }"><slot /></div>
</template>