<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { AnomalyCase, RequestDef } from '../api/types'
import { dispatch } from '../api/dispatch'
import { useApp } from '../stores/app'
import { useRuntime } from '../stores/runtime'
import { t } from '../i18n'
import { fmtMs } from '../util'
import ModalFrame from './ModalFrame.vue'
import AnomalyCaseModal from '../modals/AnomalyCaseModal.vue'
import AnomalyImportModal from '../modals/AnomalyImportModal.vue'
import SnapshotModal from '../modals/SnapshotModal.vue'
const props = defineProps<{ modelValue: RequestDef }>()
const app = useApp()
const rt = useRuntime()
const r = computed(() => props.modelValue)
const edit = ref(-1)
const showImport = ref(false)
const snapId = ref('')
const aiProposal = ref<AnomalyCase[] | null>(null)
const run = computed(() => rt.anomaly[r.value.id || '__new'])
const resMap = computed(() => Object.fromEntries((run.value?.results ?? []).map((x: any) => [x.id, x])))
const counts = computed(() => {
  const rs = run.value?.results ?? []
  return { ok: rs.filter((x: any) => x.verdict === 'ok').length, warn: rs.filter((x: any) => x.verdict === 'warn').length, risk: rs.filter((x: any) => x.verdict === 'risk').length }
})

async function derive(force = false) {
  try {
    const out = await dispatch('anomaly.derive', { request: r.value, save: false })
    const have = new Set(r.value.anomaly_cases.map((c) => c.id))
    const fresh = (out.cases as AnomalyCase[]).filter((c) => !have.has(c.id))
    if (force || !r.value.anomaly_cases.length) r.value.anomaly_cases.push(...fresh)
    else if (fresh.length) r.value.anomaly_cases.push(...fresh)
  } catch (e: any) { app.toast(e.message, 'err') }
}
watch(() => r.value.id, () => { if (!r.value.anomaly_cases.length) derive() }, { immediate: true })

function describe(c: AnomalyCase): string {
  const v = c.mutation.value
  const vs = v === null || v === undefined || v === '' ? '' : typeof v === 'string' ? ` = "${v.length > 40 ? v.slice(0, 40) + '…' : v}"` : ` = ${JSON.stringify(v).slice(0, 40)}`
  return `${t('case.k.' + c.mutation.kind)} ${c.mutation.target}${vs}`.trim()
}
function expectLabel(c: AnomalyCase): string {
  const e = c.expect
  const p = [(e.status_in as number[] | undefined)?.join('|'), e.max_ms ? `<${e.max_ms}ms` : '', e.expect_timeout ? 'timeout' : ''].filter(Boolean)
  return p.join(' ') || '—'
}
async function runAll() {
  const key = r.value.id || '__new'
  if (!r.value.anomaly_cases.some((c) => c.enabled)) { app.toast(t('anom.noneSelected'), 'err'); return }
  rt.anomaly[key] = { results: [], batch_id: '', running: true, progress: 0 }
  try {
    const out = await dispatch('anomaly.run', { request: r.value, cases: r.value.anomaly_cases })
    rt.anomaly[key] = { results: out.results, batch_id: out.batch_id, running: false, progress: 1 }
    app.toast(t('anom.done', { n: out.risk_count }))
  } catch (e: any) { rt.anomaly[key] = undefined; app.toast(e.message, 'err') }
}
async function aiMore() {
  try {
    const out = await dispatch('ai.suggestAnomalyCases', { request: r.value })
    const have = new Set(r.value.anomaly_cases.map((c) => c.id))
    aiProposal.value = (out.cases as AnomalyCase[]).filter((c) => !have.has(c.id))
    if (!aiProposal.value.length) { aiProposal.value = null; app.toast(t('anom.noMore')) }
  } catch (e: any) { app.toast(e.message, 'err') }
}
function acceptAi() { if (aiProposal.value) r.value.anomaly_cases.push(...aiProposal.value); aiProposal.value = null }
function addManual() {
  r.value.anomaly_cases.push({ id: 'anom-man-' + Date.now().toString(36), group: 'custom', name: t('anom.newCase'), enabled: true, custom: true, mutation: { kind: 'replace_header', target: 'X-Test', value: 'x' }, expect: { status_in: [400], forbid_5xx: true } })
  edit.value = r.value.anomaly_cases.length - 1
}
function del(i: number) { r.value.anomaly_cases.splice(i, 1); edit.value = -1 }
function selectAll(v: boolean) { r.value.anomaly_cases.forEach((c) => (c.enabled = v)) }
const verdictText = (v: string) => (v === 'ok' ? '✓ ' + t('anom.vOk') : v === 'warn' ? '⚠ ' + t('anom.vWarn') : '✕ ' + t('anom.vRisk'))
</script>
<template>
  <div class="split-panes" style="background: var(--bg-subtle)" data-testid="anomaly-pane">
    <div style="padding: 12px 20px 0">
      <div class="stress-config-bar">
        <b>{{ t('anom.base') }}</b><span class="hint">{{ t('anom.summary', { n: r.anomaly_cases.length }) }}</span>
        <template v-if="run && !run.running"><span class="st-badge st-ok" data-testid="cnt-ok">✓ {{ counts.ok }}</span><span class="st-badge st-warn" data-testid="cnt-warn">⚠ {{ counts.warn }}</span><span class="st-badge st-err" data-testid="cnt-risk">✕ {{ counts.risk }}</span></template>
        <div class="grow"></div>
        <button class="btn-secondary" data-testid="anom-import" @click="showImport = true">📥 {{ t('anom.import') }}</button>
        <button class="btn-secondary" @click="derive(true)">↻ {{ t('anom.rederive') }}</button>
        <button class="btn-ghost ai" data-testid="anom-ai" @click="aiMore">✨ {{ t('anom.ai') }}</button>
        <button class="btn-primary" data-testid="anom-run" :disabled="run?.running" @click="runAll">⚡ {{ t('anom.run') }}</button>
      </div>
    </div>
    <div class="editor-panel" style="padding-top: 12px">
      <div class="chart-panel" style="padding: 0; overflow: hidden">
        <table class="tech-table" data-testid="anom-table" style="table-layout: fixed"><thead><tr><th style="width: 34px"><input type="checkbox" :checked="r.anomaly_cases.every((c) => c.enabled)" @change="selectAll(($event.target as HTMLInputElement).checked)" /></th><th style="width: 118px; white-space: nowrap">{{ t('anom.dim') }}</th><th>{{ t('anom.rule') }}</th><th style="width: 112px; white-space: nowrap">{{ t('anom.expect') }}</th><th style="width: 84px; white-space: nowrap">{{ t('anom.actual') }}</th><th style="width: 70px; white-space: nowrap">{{ t('mon.cost') }}</th><th style="width: 120px; white-space: nowrap">{{ t('anom.verdict') }}</th></tr></thead>
          <tbody>
            <tr v-for="(c, i) in r.anomaly_cases" :key="c.id" class="clickable" data-testid="anom-row" @click="edit = i">
              <td @click.stop><input v-model="c.enabled" type="checkbox" /></td>
              <td style="white-space: nowrap"><span class="kbd">{{ t('anom.group.' + c.group) }}</span></td>
              <td><div class="ellipsis">{{ c.name }}</div><div class="mono muted ellipsis" style="font-size: 11px">{{ describe(c) }}</div></td>
              <td class="mono ellipsis">{{ expectLabel(c) }}</td>
              <td class="mono">{{ resMap[c.id]?.statuses?.length > 1 ? resMap[c.id].statuses.join(',') : resMap[c.id]?.status ?? '—' }}</td>
              <td class="mono">{{ resMap[c.id] ? fmtMs(resMap[c.id].dur_ms) : '—' }}</td>
              <td style="white-space: nowrap"><span v-if="resMap[c.id]" :class="'verdict-' + resMap[c.id].verdict" data-testid="verdict" :title="resMap[c.id].message">{{ verdictText(resMap[c.id].verdict) }}</span><span v-else class="muted">—</span></td>
            </tr>
            <tr v-if="!r.anomaly_cases.length"><td colspan="7" class="hint" style="text-align: center; padding: 20px">{{ t('anom.empty') }}</td></tr>
          </tbody></table>
        <div class="row" style="padding: 8px 12px"><button class="btn-ghost" data-testid="anom-add" @click="addManual">＋ {{ t('anom.add') }}</button><span class="hint">{{ t('anom.clickHint') }}</span></div>
      </div>
      <div v-if="run?.running" class="hint">{{ t('anom.running') }} {{ Math.round((run.progress || 0) * 100) }}%</div>
    </div>
    <AnomalyCaseModal v-if="edit >= 0 && r.anomaly_cases[edit]" :req="r" :index="edit" :result="resMap[r.anomaly_cases[edit].id]" @close="edit = -1" @delete="del" @snapshot="(id: string) => (snapId = id)" />
    <AnomalyImportModal v-if="showImport" :req="r" @close="showImport = false" />
    <SnapshotModal v-if="snapId" :id="snapId" @close="snapId = ''" />
    <ModalFrame v-if="aiProposal" :title="'✨ ' + t('anom.aiReview')" width="640px" @close="aiProposal = null">
      <div class="hint">{{ t('anom.aiHint') }}</div>
      <table class="tech-table"><tbody><tr v-for="c in aiProposal" :key="c.id"><td>+ {{ c.name }}</td><td class="mono muted">{{ describe(c) }}</td></tr></tbody></table>
      <div class="row" style="justify-content: flex-end"><button class="btn-secondary" @click="aiProposal = null">{{ t('common.cancel') }}</button><button class="btn-primary" data-testid="anom-ai-accept" @click="acceptAi">{{ t('anom.accept', { n: aiProposal.length }) }}</button></div>
    </ModalFrame>
  </div>
</template>