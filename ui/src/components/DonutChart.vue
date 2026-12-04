<script setup lang="ts">
import { computed } from 'vue'
import { t } from '../i18n'
export interface Slice { key: string; label: string; value: number; color: string }
const props = defineProps<{ slices: Slice[]; active?: string | null; centerTop?: string; centerSub?: string }>()
const emit = defineEmits<{ (e: 'pick', key: string): void }>()
const R = 62, r = 40, C = 80
const total = computed(() => props.slices.reduce((a, s) => a + s.value, 0))
function arc(a0: number, a1: number): string {
  const p = (a: number, rad: number) => [C + rad * Math.cos(a - Math.PI / 2), C + rad * Math.sin(a - Math.PI / 2)]
  const [x0, y0] = p(a0, R), [x1, y1] = p(a1, R), [x2, y2] = p(a1, r), [x3, y3] = p(a0, r)
  const large = a1 - a0 > Math.PI ? 1 : 0
  return `M${x0},${y0} A${R},${R} 0 ${large} 1 ${x1},${y1} L${x2},${y2} A${r},${r} 0 ${large} 0 ${x3},${y3} Z`
}
// every slice is its own arc geometry: no overlap, no mis-clicks
const arcs = computed(() => {
  let acc = 0
  const gap = props.slices.filter((s) => s.value > 0).length > 1 ? 0.025 : 0
  return props.slices.filter((s) => s.value > 0).map((s) => {
    const span = (s.value / total.value) * Math.PI * 2
    const a0 = acc + gap / 2, a1 = Math.max(a0 + 0.001, acc + span - gap / 2)
    acc += span
    return { s, d: s.value === total.value ? `${arc(0, Math.PI - 0.001)} ${arc(Math.PI, Math.PI * 2 - 0.001)}` : arc(a0, a1) }
  })
})
</script>
<template>
  <div class="donut-wrap">
    <svg viewBox="0 0 160 160" width="160" height="160" data-testid="donut">
      <circle v-if="!total" :cx="C" :cy="C" :r="(R + r) / 2" fill="none" stroke="var(--border-hairline)" :stroke-width="R - r" />
      <path v-for="a in arcs" :key="a.s.key" :d="a.d" :fill="a.s.color" class="svg-click" :opacity="active && active !== a.s.key ? 0.35 : 1" :data-testid="'slice-' + a.s.key" @click="emit('pick', a.s.key)"><title>{{ a.s.label }}: {{ a.s.value }}</title></path>
      <text pointer-events="none" :x="C" :y="C - 2" text-anchor="middle" font-size="17" font-weight="800" fill="var(--text-primary)" class="mono">{{ centerTop ?? '—' }}</text>
      <text pointer-events="none" :x="C" :y="C + 14" text-anchor="middle" font-size="10" fill="var(--text-muted)">{{ centerSub }}</text>
    </svg>
    <div class="donut-legend">
      <div v-for="s in slices" :key="s.key" class="legend-row" :class="{ active: active === s.key }" :data-testid="'legend-' + s.key" @click="emit('pick', s.key)">
        <span class="legend-dot" :style="{ background: s.color }"></span><span class="grow">{{ s.label }}</span><span class="mono">{{ s.value }}</span>
      </div>
      <div v-if="!total" class="hint">{{ t('chart.noData') }}</div>
    </div>
  </div>
</template>