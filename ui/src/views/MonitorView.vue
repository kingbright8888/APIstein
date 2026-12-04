<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { dispatch } from '../api/dispatch'
import { useApp } from '../stores/app'
import { useWorkspace } from '../stores/workspace'
import { t } from '../i18n'
import { fmtMs, fmtTime, pct } from '../util'
import { CAT } from '../catmeta'
import DualAxisChart from '../components/DualAxisChart.vue'
import DonutChart, { type Slice } from '../components/DonutChart.vue'
import HistogramChart from '../components/HistogramChart.vue'
import MethodBadge from '../components/MethodBadge.vue'
import StatusBadge from '../components/StatusBadge.vue'
import SnapshotModal from '../modals/SnapshotModal.vue'
import CompareModal from '../modals/CompareModal.vue'

const app = useApp()
const ws = useWorkspace()
const data = ref<any>(null)
const windowS = ref(3600)
const f = ref<{ error_category: string; latency_bucket: string; time_bucket: number | null; target_id: string }>({ error_category: '', latency_bucket: '', time_bucket: null, target_id: '' })
const snapId = ref('')
const showCompare = ref(false)
const detailsEl = ref<HTMLElement>()
const flash = ref(false)
let timer: number | undefined

async function load() {
  data.value = await dispatch('analytics.overview', { window_s: windowS.value, error_category: f.value.error_category || undefined, latency_bucket: f.value.latency_bucket || undefined, time_bucket: f.value.time_bucket ?? undefined, target_id: f.value.target_id || undefined })
}
onMounted(() => {
  const h = sessionStorage.getItem('mon.filter')
  if (h) { try { f.value = { error_category: '', latency_bucket: '', time_bucket: null, target_id: '', ...JSON.parse(h) } } catch { /* ignore */ } sessionStorage.removeItem('mon.filter') }
  load(); timer = window.setInterval(load, 3000) })
onBeforeUnmount(() => clearInterval(timer))
watch([windowS, f], load, { deep: true })

const slices = computed<Slice[]>(() => Object.entries(data.value?.categories ?? {}).filter(([k]) => k !== 'none').map(([k, v]) => ({ key: k, label: t(CAT[k]?.key ?? 'cat.none'), value: v as number, color: CAT[k]?.color ?? '#94a3b8' })).sort((a, b) => b.value - a.value))
const healthy = computed(() => { const tot = slices.value.reduce((a, s) => a + s.value, 0); const ok = slices.value.find((s) => s.key === 'ok')?.value ?? 0; return tot ? pct(ok / tot, 0) : '—' })
const hist = computed(() => ['<50ms', '50-200ms', '200ms-1s', '>1s'].map((k) => ({ key: k, label: k === '>1s' ? t('mon.slow') : k, value: data.value?.histogram?.[k] ?? 0 })))
const kpi = computed(() => data.value?.kpi ?? {})
const filtered = computed(() => !!(f.value.error_category || f.value.latency_bucket || f.value.time_bucket !== null || f.value.target_id))

async function drill(patch: Partial<typeof f.value>) {
  f.value = { error_category: '', latency_bucket: '', time_bucket: null, target_id: '', ...patch }
  await nextTick()
  setTimeout(() => { detailsEl.value?.scrollIntoView({ behavior: 'smooth', block: 'start' }); flash.value = true; setTimeout(() => (flash.value = false), 1200) }, 150)
}
function clear() { f.value = { error_category: '', latency_bucket: '', time_bucket: null, target_id: '' } }
function filterLabel() {
  const p: string[] = []
  if (f.value.error_category) p.push(t(CAT[f.value.error_category]?.key ?? 'cat.none'))
  if (f.value.latency_bucket) p.push(f.value.latency_bucket)
  if (f.value.time_bucket !== null) p.push(fmtTime(f.value.time_bucket))
  if (f.value.target_id) p.push(t('mon.endpoint'))
  return p.join(' · ')
}
const insightText = computed(() => {
  const i = data.value?.insight
  if (!i) return ''
  if (i.kind === 'spike') return t('mon.insightSpike', { time: fmtTime(i.t_ms), rate: pct(i.err_rate), name: i.top?.name ?? '—', cat: i.top ? t(CAT[i.top.category]?.key ?? 'cat.none') : '—' })
  if (i.kind === 'empty') return t('mon.insightEmpty')
  return t('mon.insightOk', { rate: pct(i.pass_rate ?? 0) })
})
const spikeCat = computed(() => data.value?.insight?.top?.category as string | undefined)
function openTarget(r: any, mode: 'debug' | 'anomaly' | 'stress') { if (r.linkable && ws.requestById(r.target_id)) app.openRequest(r.target_id, mode) }
const range = [[900, 'mon.r15m'], [3600, 'mon.r1h'], [86400, 'mon.r24h'], [604800, 'mon.r7d']] as const
</script>

<template>
  <div class="workbench" data-testid="monitor-view">
    <div class="view-header">
      <div class="view-header-row">
        <b style="font-size: 15px">{{ t('mon.title') }}</b><span class="row gap-s"><span class="env-dot"></span><span class="hint">{{ t('mon.live') }}</span></span>
        <div class="grow"></div>
        <select v-model.number="windowS" class="input-tech" style="height: 28px" data-testid="mon-window"><option v-for="r in range" :key="r[0]" :value="r[0]">{{ t(r[1]) }}</option></select>
        <button class="btn-secondary" data-testid="open-compare" @click="showCompare = true">{{ t('mon.compare') }}</button>
        <button class="btn-primary" @click="app.go({ view: 'apis', mode: 'stress', reqId: ws.requests[0]?.id })">{{ t('mon.toStress') }} →</button>
      </div>
    </div>
    <div v-if="data" class="dash-scroll">
      <div class="ai-insight-bar" data-testid="insight">
        <div class="row grow"><span class="ai-pulse-badge">✨ {{ t('mon.ai') }}</span><span>{{ insightText }}</span></div>
        <div v-if="data.insight.kind === 'spike'" class="row"><button class="btn-secondary sm" @click="drill({ error_category: spikeCat ?? 'server_error', time_bucket: data.insight.t_ms })">{{ t('mon.locate') }}</button></div>
      </div>
      <div class="kpi-grid">
        <div class="kpi-card"><div class="kpi-top"><span>{{ t('mon.kpiQps') }}</span></div><div class="kpi-val mono" data-testid="kpi-qps">{{ kpi.peak_qps ?? 0 }}<small style="font-size: 12px"> /s</small></div><div class="kpi-sub">{{ t('mon.total', { n: kpi.total ?? 0 }) }}</div></div>
        <div class="kpi-card"><div class="kpi-top"><span>P95 / P99</span></div><div class="kpi-val mono" data-testid="kpi-p95">{{ fmtMs(kpi.p95) }} <span class="muted" style="font-size: 14px">/ {{ fmtMs(kpi.p99) }}</span></div><div class="kpi-sub">P50 {{ fmtMs(kpi.p50) }} · {{ t('mon.samples', { n: kpi.latency_samples ?? 0 }) }}</div></div>
        <div class="kpi-card"><div class="kpi-top"><span>{{ t('mon.kpiPass') }}</span></div><div class="kpi-val mono" data-testid="kpi-pass">{{ kpi.pass_rate === null || kpi.pass_rate === undefined ? '—' : pct(kpi.pass_rate) }}</div><div class="kpi-sub">{{ t('mon.passHint') }}</div></div>
        <div class="kpi-card"><div class="kpi-top"><span>{{ t('mon.kpiChaos') }}</span></div><div class="kpi-val mono">{{ kpi.chaos_routes ?? 0 }}</div><div class="kpi-sub">{{ t('mon.chaosHint', { n: kpi.chaos_services ?? 0 }) }}</div></div>
      </div>
      <div class="charts-row">
        <div class="chart-panel"><div class="chart-head"><span class="chart-title">{{ t('mon.chartQps') }}</span><span class="chart-hint">{{ t('mon.clickTime') }}</span></div>
          <DualAxisChart :points="data.series" :active-t="f.time_bucket" @pick="(tt: number) => drill({ time_bucket: tt })" /></div>
        <div class="chart-panel"><div class="chart-head"><span class="chart-title">{{ t('mon.chartCat') }}</span><span class="chart-hint">{{ t('mon.clickSlice') }}</span></div>
          <DonutChart :slices="slices" :active="f.error_category" :center-top="healthy" :center-sub="t('mon.healthy')" @pick="(k: string) => drill({ error_category: k })" /></div>
      </div>
      <div class="charts-row-equal">
        <div class="chart-panel"><div class="chart-head"><span class="chart-title">{{ t('mon.chartHist') }}</span><span class="chart-hint">{{ t('mon.clickBar') }}</span></div>
          <HistogramChart :buckets="hist" :active="f.latency_bucket" @pick="(k: string) => drill({ latency_bucket: k })" /></div>
        <div class="chart-panel"><div class="chart-head"><span class="chart-title">{{ t('mon.chartRank') }}</span><span class="chart-hint">{{ t('mon.rankHint') }}</span></div>
          <table class="tech-table" data-testid="ranking"><tbody>
            <tr v-for="r in data.ranking" :key="r.target_id + r.path + r.method" class="clickable" data-testid="rank-row" @click="drill({ target_id: r.target_id })">
              <td><div class="row"><MethodBadge :method="r.method" /><b class="ellipsis" style="max-width: 190px">{{ r.name }}</b></div><div class="mono muted ellipsis" style="max-width: 260px; font-size: 11px">{{ r.path }}</div></td>
              <td class="mono">{{ fmtMs(r.p95) }}</td>
              <td><div class="health-bar-bg"><div class="health-bar-fg" :style="{ width: Math.min(100, r.error_rate * 100 + 4) + '%', background: r.error_rate > 0.2 ? 'var(--st-err-fg)' : r.error_rate > 0.05 ? 'var(--st-warn-fg)' : 'var(--st-ok-fg)' }"></div></div><div class="mono hint">{{ pct(r.error_rate) }}</div></td>
              <td style="white-space: nowrap" @click.stop><template v-if="r.linkable && ws.requestById(r.target_id)"><button class="mini-btn" data-testid="rank-stress" @click="openTarget(r, 'stress')">{{ t('api.modeStress') }}</button> <button class="mini-btn" @click="openTarget(r, 'anomaly')">{{ t('api.modeAnomaly') }}</button> <button class="mini-btn" data-testid="rank-debug" @click="openTarget(r, 'debug')">{{ t('api.modeDebug') }}</button></template></td>
            </tr>
            <tr v-if="!data.ranking.length"><td class="hint" style="text-align: center">{{ t('chart.noData') }}</td></tr>
          </tbody></table></div>
      </div>
      <div ref="detailsEl" class="chart-panel" :class="{ 'drill-flash': flash }" data-testid="details-panel">
        <div class="chart-head"><span class="chart-title">{{ t('mon.details') }} <span class="count-pill">{{ data.detail_total }}</span></span>
          <span v-if="filtered" class="filter-chip" data-testid="filter-chip" @click="clear">{{ filterLabel() }} ✕</span><span v-else class="chart-hint">{{ t('mon.detailsHint') }}</span></div>
        <div style="max-height: 340px; overflow-y: auto"><table class="tech-table"><thead><tr><th>{{ t('hist.time') }}</th><th>{{ t('hist.source') }}</th><th>{{ t('mon.endpoint') }}</th><th>{{ t('common.status') }}</th><th>{{ t('mon.cost') }}</th></tr></thead><tbody>
          <tr v-for="r in data.details" :key="r.id" class="clickable" data-testid="detail-row" @click="snapId = r.id">
            <td class="mono">{{ fmtTime(r.ts_ms) }}</td><td><span class="kbd">{{ t('hist.' + r.run_kind) }}</span></td>
            <td><div class="row"><MethodBadge :method="r.method" /><span class="ellipsis" style="max-width: 360px">{{ r.name || r.path }}</span></div></td>
            <td><StatusBadge :code="r.status" /></td><td class="mono">{{ fmtMs(r.dur_ms) }}</td></tr>
          <tr v-if="!data.details.length"><td colspan="5" class="hint" style="text-align: center">{{ t('chart.noData') }}</td></tr></tbody></table></div>
      </div>
    </div>
    <SnapshotModal v-if="snapId" :id="snapId" @close="snapId = ''" />
    <CompareModal v-if="showCompare" @close="showCompare = false" />
  </div>
</template>
