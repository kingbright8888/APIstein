<script setup lang="ts">
import { computed } from 'vue'
import type { StressLive } from '../stores/runtime'
import { useApp } from '../stores/app'
import { dispatch } from '../api/dispatch'
import { CAT } from '../catmeta'
import { t } from '../i18n'
import { fmtMs, pct } from '../util'
import DualAxisChart from './DualAxisChart.vue'
import DonutChart, { type Slice } from './DonutChart.vue'
const props = defineProps<{ live?: StressLive }>()
const app = useApp()
const tk = computed(() => props.live?.tick)
const sum = computed(() => props.live?.summary)
const cats = computed(() => sum.value?.categories ?? tk.value?.categories ?? {})
const slices = computed<Slice[]>(() => Object.entries(cats.value).filter(([k]) => k !== 'none').map(([k, v]) => ({ key: k, label: t(CAT[k]?.key ?? 'cat.none'), value: v as number, color: CAT[k]?.color ?? '#94a3b8' })).sort((a, b) => b.value - a.value))
const total = computed(() => slices.value.reduce((a, s) => a + s.value, 0))
const okShare = computed(() => (total.value ? pct((slices.value.find((s) => s.key === 'ok')?.value ?? 0) / total.value, 0) : '—'))
const view = computed(() => sum.value ?? tk.value ?? {})
const insight = computed(() => {
  const i = view.value.insight
  if (!i) return t('stress.idle')
  return t('stress.insight.' + i.kind, { p95: i.p95_ms ?? '—', err: pct(i.error_rate ?? 0) })
})
function drill(cat: string) {
  sessionStorage.setItem('mon.filter', JSON.stringify({ error_category: cat }))
  app.switchView('monitor')
}
async function report() {
  if (!props.live) return
  const r = await dispatch('analytics.exportReport', { batch_id: props.live.batch_id })
  const s = await dispatch('app.saveText', { filename: r.filename, content: r.content })
  if (s.path) app.toast(t('agent.exported', { p: s.path }))
}
</script>
<template>
  <div class="dash-scroll" data-testid="live-stress">
    <div class="ai-insight-bar"><div class="row grow"><span class="ai-pulse-badge">✨ {{ t('stress.ai') }}</span><span data-testid="stress-insight">{{ insight }}</span></div></div>
    <div v-if="sum?.circuit_broken" class="ai-card" style="border-color: var(--st-err-fg)" data-testid="breaker-banner"><b class="err">⛔ {{ t('stress.breaker') }}</b><span>{{ t('stress.breakerText', { s: sum.circuit_at_s, r: Math.round(sum.circuit_rate) }) }}</span></div>
    <div v-if="sum?.exhausted" class="ai-card"><b>{{ t('stress.exhausted') }}</b></div>
    <div class="kpi-grid">
      <div class="kpi-card"><div class="kpi-top"><span>{{ t('stress.kpiQps') }}</span><span class="mono">{{ view.vu ?? '—' }} VU</span></div><div class="kpi-val mono" data-testid="kpi-live-qps">{{ sum ? sum.qps_avg : (tk?.qps ?? 0) }}<small style="font-size: 12px"> req/s</small></div><div class="kpi-sub" v-if="sum">{{ t('stress.peak', { n: sum.qps_peak }) }}</div></div>
      <div class="kpi-card"><div class="kpi-top"><span>P50 / P95 / P99</span></div><div class="kpi-val mono" style="font-size: 20px">{{ fmtMs(view.p50) }} / {{ fmtMs(view.p95) }} / {{ fmtMs(view.p99) }}</div></div>
      <div class="kpi-card"><div class="kpi-top"><span>{{ t('stress.kpiErr') }}</span><span v-if="(view.error_rate ?? 0) > 0.05" class="st-badge st-warn">{{ t('stress.high') }}</span></div><div class="kpi-val mono" data-testid="kpi-live-err">{{ pct(view.error_rate ?? 0) }}</div></div>
      <div class="kpi-card"><div class="kpi-top"><span>{{ t('stress.kpiDone') }}</span></div><div class="kpi-val mono" data-testid="kpi-live-done">{{ view.total ?? view.completed ?? 0 }}</div><div class="kpi-sub">{{ live?.running ? t('stress.running') + ' ' + (tk?.elapsed_s ?? 0).toFixed(1) + 's' : sum ? t('stress.finished', { s: sum.dur_s }) : '' }}</div></div>
    </div>
    <div class="charts-row">
      <div class="chart-panel"><div class="chart-head"><span class="chart-title">{{ t('mon.chartQps') }}</span></div><DualAxisChart :points="live?.points ?? []" by-index /></div>
      <div class="chart-panel"><div class="chart-head"><span class="chart-title">{{ t('mon.chartCat') }}</span><span class="chart-hint">{{ t('mon.clickSlice') }}</span></div><DonutChart :slices="slices" :center-top="okShare" :center-sub="t('mon.healthy')" @pick="drill" /></div>
    </div>
    <div v-if="sum?.targets?.length" class="chart-panel"><div class="chart-head"><span class="chart-title">{{ t('stress.perTarget') }}</span></div>
      <table class="tech-table" data-testid="per-target"><thead><tr><th>{{ t('mon.endpoint') }}</th><th>{{ t('stress.count') }}</th><th>P95</th><th>{{ t('stress.kpiErr') }}</th></tr></thead><tbody><tr v-for="x in sum.targets" :key="x.name"><td>{{ x.name }}</td><td class="mono">{{ x.count }}</td><td class="mono">{{ fmtMs(x.p95) }}</td><td class="mono">{{ pct(x.error_rate) }}</td></tr></tbody></table></div>
    <div v-if="sum" class="row"><button class="btn-secondary" data-testid="export-report" @click="report">{{ t('cmp.report') }}</button><button class="btn-secondary" @click="app.switchView('monitor')">{{ t('stress.openMonitor') }}</button></div>
  </div>
</template>