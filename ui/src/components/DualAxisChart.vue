<script setup lang="ts">
import { computed } from 'vue'
import { fmtTime } from '../util'
import { t } from '../i18n'
interface P { t_ms?: number; t?: number; qps: number; err_rate: number }
const props = defineProps<{ points: P[]; activeT?: number | null; byIndex?: boolean }>()
const emit = defineEmits<{ (e: 'pick', t: number): void }>()
const W = 640, H = 210, L = 38, R = 40, T = 14, B = 26
const key = (p: P, i: number) => (props.byIndex ? (p.t ?? i) : (p.t_ms ?? i))
const maxQ = computed(() => Math.max(1, ...props.points.map((p) => p.qps)) * 1.15)
const maxE = computed(() => Math.max(0.1, ...props.points.map((p) => p.err_rate)) * 1.15)
const n = computed(() => Math.max(1, props.points.length))
const colW = computed(() => (W - L - R) / n.value)
const x = (i: number) => L + colW.value * (i + 0.5)
const yq = (v: number) => T + (H - T - B) * (1 - v / maxQ.value)
const ye = (v: number) => T + (H - T - B) * (1 - v / maxE.value)
const line = computed(() => props.points.map((p, i) => `${i ? 'L' : 'M'}${x(i).toFixed(1)},${yq(p.qps).toFixed(1)}`).join(' '))
const area = computed(() => (props.points.length ? `${line.value} L${x(props.points.length - 1).toFixed(1)},${H - B} L${x(0).toFixed(1)},${H - B} Z` : ''))
const eline = computed(() => props.points.map((p, i) => `${i ? 'L' : 'M'}${x(i).toFixed(1)},${ye(p.err_rate).toFixed(1)}`).join(' '))
const label = (p: P, i: number) => (props.byIndex ? `${p.t ?? i}s` : fmtTime(p.t_ms ?? 0))
const ticks = computed(() => props.points.map((p, i) => ({ i, p })).filter((o) => o.i % Math.max(1, Math.ceil(n.value / 8)) === 0))
</script>
<template>
  <svg :viewBox="`0 0 ${W} ${H}`" style="width: 100%; height: auto" data-testid="dual-axis">
    <defs><linearGradient id="qa" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="var(--accent-primary)" stop-opacity="0.32" /><stop offset="1" stop-color="var(--accent-cyan)" stop-opacity="0.02" /></linearGradient></defs>
    <g v-for="g in 4" :key="g"><line :x1="L" :x2="W - R" :y1="T + ((H - T - B) * (g - 1)) / 3" :y2="T + ((H - T - B) * (g - 1)) / 3" stroke="var(--border-hairline)" /><text :x="L - 6" :y="T + ((H - T - B) * (g - 1)) / 3 + 4" text-anchor="end" font-size="10" fill="var(--text-muted)" class="mono">{{ Math.round(maxQ * (1 - (g - 1) / 3)) }}</text><text :x="W - R + 6" :y="T + ((H - T - B) * (g - 1)) / 3 + 4" font-size="10" fill="var(--st-err-fg)" class="mono">{{ (maxE * (1 - (g - 1) / 3) * 100).toFixed(0) }}%</text></g>
    <path :d="area" fill="url(#qa)" />
    <path :d="line" fill="none" stroke="var(--accent-primary)" stroke-width="2" stroke-linejoin="round" />
    <path :d="eline" fill="none" stroke="var(--st-err-fg)" stroke-width="1.5" stroke-dasharray="4 3" />
    <g v-for="(p, i) in points" :key="i">
      <rect :x="L + colW * i" :y="T" :width="colW" :height="H - T - B" fill="var(--accent-primary)" :opacity="activeT === key(p, i) ? 0.14 : 0" class="svg-click hit" :data-testid="'col-' + i" @click="emit('pick', key(p, i))"><title>{{ label(p, i) }} · {{ p.qps }} qps · {{ (p.err_rate * 100).toFixed(1) }}%</title></rect>
      <circle :cx="x(i)" :cy="yq(p.qps)" r="3" fill="var(--bg-surface)" stroke="var(--accent-primary)" stroke-width="1.5" pointer-events="none" />
    </g>
    <text v-for="o in ticks" :key="o.i" :x="x(o.i)" :y="H - 8" text-anchor="middle" font-size="10" fill="var(--text-muted)" class="mono">{{ label(o.p, o.i) }}</text>
    <text v-if="!points.length" :x="W / 2" :y="H / 2" text-anchor="middle" fill="var(--text-muted)">{{ t('chart.noData') }}</text>
  </svg>
</template>
<style scoped>.hit:hover { opacity: 0.12 !important; }</style>