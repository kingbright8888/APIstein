<script setup lang="ts">
import { computed } from 'vue'
const props = defineProps<{ buckets: { key: string; label: string; value: number }[]; active?: string | null }>()
const emit = defineEmits<{ (e: 'pick', key: string): void }>()
const max = computed(() => Math.max(1, ...props.buckets.map((b) => b.value)))
const W = 300, H = 170, B = 28, T = 16
const bw = computed(() => (W - 20) / props.buckets.length)
const colors = ['#10b981', '#06b6d4', '#f59e0b', '#ef4444']
</script>
<template>
  <svg :viewBox="`0 0 ${W} ${H}`" style="width: 100%; height: auto" data-testid="histogram">
    <g v-for="(b, i) in buckets" :key="b.key">
      <rect :x="10 + bw * i + 8" :y="T + (H - T - B) * (1 - b.value / max)" :width="bw - 16" :height="(H - T - B) * (b.value / max)" rx="4" :fill="colors[i % 4]" :opacity="active && active !== b.key ? 0.35 : 1" class="svg-click" :data-testid="'bar-' + b.key" @click="emit('pick', b.key)"><title>{{ b.label }}: {{ b.value }}</title></rect>
      <text :x="10 + bw * i + bw / 2" :y="T + (H - T - B) * (1 - b.value / max) - 4" text-anchor="middle" font-size="11" font-weight="700" fill="var(--text-primary)" class="mono">{{ b.value }}</text>
      <text :x="10 + bw * i + bw / 2" :y="H - 10" text-anchor="middle" font-size="10" fill="var(--text-muted)">{{ b.label }}</text>
    </g>
  </svg>
</template>