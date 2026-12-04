<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useApp } from '../stores/app'
import { useWorkspace } from '../stores/workspace'
import { useRuntime } from '../stores/runtime'
import { dispatch } from '../api/dispatch'
import { t } from '../i18n'
import { fmtMs, pathOf, pct } from '../util'
import MethodBadge from '../components/MethodBadge.vue'
import StatusBadge from '../components/StatusBadge.vue'
import LiveStress from '../components/LiveStress.vue'
import ModalFrame from '../components/ModalFrame.vue'
import StressParamModal from '../modals/StressParamModal.vue'

const app = useApp()
const ws = useWorkspace()
const rt = useRuntime()
const folder = computed(() => ws.folders.find((f) => f.id === app.nav.folderId))
const reqs = computed(() => ws.requests.filter((r) => r.folder_id === app.nav.folderId))
const mode = computed(() => app.nav.runner ?? 'suite')
const picked = ref<Record<string, boolean>>({})
const weights = ref<Record<string, number>>({})
const results = ref<Record<string, any>>({})
const running = ref(false)
const sel = ref<string>('')
const summary = ref<any>(null)
const cfg = ref<any>({ vu: 10, duration_s: 10, model: 'constant', param: { dataset_id: '', consumption_mode: 'sequential_loop' } })
const showParam = ref(false)
const confirmText = ref('')
const envId = ref('')

watch(reqs, (v) => {
  for (const r of v) { if (picked.value[r.id] === undefined) picked.value[r.id] = true; if (weights.value[r.id] === undefined) weights.value[r.id] = Math.round(100 / Math.max(1, v.length)) }
}, { immediate: true })
const chosen = computed(() => reqs.value.filter((r) => picked.value[r.id]))
const wSum = computed(() => chosen.value.reduce((a, r) => a + (Number(weights.value[r.id]) || 0), 0))
const normalized = (id: string) => (wSum.value > 0 ? pct((Number(weights.value[id]) || 0) / wSum.value, 0) : '—')
const live = computed(() => rt.stress[app.nav.folderId ?? ''])
const dsName = computed(() => ws.datasets.find((d) => d.id === cfg.value.param.dataset_id)?.name)
const expected = (r: any) => r.assertions.find((a: any) => a.kind === 'status' && a.enabled)?.expected ?? '2xx'
const progress = computed(() => rt.suite.progress)
const passCount = computed(() => Object.values(results.value).filter((x: any) => x.ok).length)
const failCount = computed(() => Object.values(results.value).filter((x: any) => !x.ok).length)

function setMode(m: 'suite' | 'mixed') { app.go({ ...app.nav, runner: m }) }
async function runSuite() {
  if (!chosen.value.length) { app.toast(t('run.none'), 'err'); return }
  running.value = true
  results.value = {}
  summary.value = null
  rt.suite.progress = null
  try {
    const out = await dispatch('http.runSuite', { folder_id: app.nav.folderId, request_ids: chosen.value.map((r) => r.id), env_id: envId.value || undefined })
    for (const it of out.results) results.value[it.request_id] = it
    summary.value = out.summary
    sel.value = out.results[0]?.request_id ?? ''
    await ws.loadEnvs(); await ws.loadStatus()
  } catch (e: any) { app.toast(e.message, 'err') } finally { running.value = false }
}
watch(progress, (p) => { if (p && running.value && p.item) results.value[p.item.request_id] = p.item })
async function startMixed(confirmed = false) {
  if (chosen.value.length < 1) { app.toast(t('run.none'), 'err'); return }
  try {
    const p = cfg.value.param
    const res = await dispatch('stress.start', {
      target_kind: 'folder', target_id: app.nav.folderId, request_ids: chosen.value.map((r) => r.id), weights: Object.fromEntries(chosen.value.map((r) => [r.id, Number(weights.value[r.id]) || 0])),
      config: { vu: Number(cfg.value.vu), duration_s: Number(cfg.value.duration_s) || null, total_requests: cfg.value.total_requests ? Number(cfg.value.total_requests) : null, model: cfg.value.model },
      param_config: { dataset_id: p.dataset_id || undefined, consumption_mode: p.consumption_mode, pre_auth_hook: p.pre_auth_hook }, env_id: envId.value || undefined, confirmed_external: confirmed,
    })
    rt.begin(app.nav.folderId ?? '', res.batch_id)
    confirmText.value = ''
  } catch (e: any) { if (e.code === 'confirm_required') confirmText.value = e.message; else app.toast(e.message, 'err') }
}
async function stopMixed() {
  if (!live.value) return
  const res = await dispatch('stress.stop', { batch_id: live.value.batch_id })
  live.value.running = false
  if (res.summary) live.value.summary = res.summary
}
const selItem = computed(() => results.value[sel.value])
</script>

<template>
  <div class="workbench" data-testid="folder-runner">
    <div class="view-header">
      <div class="view-header-row">
        <b style="font-size: 15px">{{ t('run.folder') }}: {{ folder?.name }} <span class="count-pill">{{ reqs.length }}</span></b>
        <div class="grow"></div>
        <div class="seg-switch"><button class="seg-btn" :class="{ active: mode === 'suite' }" data-testid="runner-suite" @click="setMode('suite')">{{ t('run.suite') }}</button><button class="seg-btn" :class="{ active: mode === 'mixed' }" data-testid="runner-mixed" @click="setMode('mixed')">{{ t('run.mixed') }}</button></div>
        <button v-if="mode === 'suite'" class="btn-primary" data-testid="run-suite" :disabled="running" @click="runSuite">▶ {{ t('run.runSel', { n: chosen.length }) }}</button>
        <template v-else><button v-if="!live?.running" class="btn-primary" data-testid="run-mixed" @click="startMixed(false)">▶ {{ t('stress.start') }}</button><button v-else class="btn-danger" @click="stopMixed">■ {{ t('stress.stop') }}</button></template>
      </div>
      <div class="view-header-row">
        <span class="cfg-item">{{ t('run.env') }} <select v-model="envId" class="input-tech"><option value="">{{ ws.activeEnv?.name ?? '—' }}</option><option v-for="e in ws.envs" :key="e.id" :value="e.id">{{ e.name }}</option></select></span>
        <template v-if="mode === 'suite'"><span class="hint" data-testid="suite-progress">{{ t('run.progress', { a: Object.keys(results).length, b: chosen.length, p: passCount, f: failCount }) }}<template v-if="summary"> · {{ fmtMs(summary.dur_ms) }}</template></span></template>
        <template v-else>
          <span class="cfg-item">VU <input v-model.number="cfg.vu" class="input-tech mono" style="width: 60px" type="number" min="1" /></span>
          <span class="cfg-item">{{ t('stress.model') }} <select v-model="cfg.model" class="input-tech"><option value="constant">{{ t('stress.constant') }}</option><option value="ramp">{{ t('stress.ramp') }}</option><option value="spike">{{ t('stress.spike') }}</option></select></span>
          <span class="cfg-item">{{ t('stress.duration') }} <input v-model.number="cfg.duration_s" class="input-tech mono" style="width: 60px" type="number" min="1" />s</span>
          <button class="btn-secondary" data-testid="mixed-param" @click="showParam = true">📦 {{ t('stress.param') }}<template v-if="dsName">: {{ dsName }}</template></button>
          <span class="hint" :class="{ err: wSum <= 0 }" data-testid="weight-sum">{{ t('run.weightSum', { n: wSum }) }}</span>
        </template>
      </div>
    </div>
    <div style="flex: 1; min-height: 0; display: flex; flex-direction: column; overflow: hidden">
      <div style="overflow-y: auto; max-height: 48%; flex-shrink: 0; border-bottom: 1px solid var(--border-hairline)">
        <table class="tech-table" data-testid="runner-table"><thead><tr><th style="width: 34px"></th><th>{{ t('run.method') }}</th><th>{{ t('run.name') }}</th><th>{{ t('run.path') }}</th><th v-if="mode === 'mixed'">{{ t('run.weight') }}</th><th>{{ t('run.expected') }}</th><th>{{ t('run.actual') }}</th><th></th></tr></thead>
          <tbody>
            <tr v-for="r in reqs" :key="r.id" class="clickable" :class="{ hl: sel === r.id }" data-testid="runner-row" @click="sel = r.id">
              <td @click.stop><input v-model="picked[r.id]" type="checkbox" /></td>
              <td><MethodBadge :method="r.method" /></td><td>{{ r.name }}</td><td class="mono muted">{{ pathOf(r.url) }}</td>
              <td v-if="mode === 'mixed'" @click.stop><input v-model.number="weights[r.id]" class="input-tech mono" style="width: 64px" type="number" min="0" data-testid="weight-input" /> <span class="hint">{{ normalized(r.id) }}</span></td>
              <td class="mono">{{ expected(r) }}</td>
              <td><template v-if="results[r.id]"><StatusBadge :code="results[r.id].status" /> <span :class="results[r.id].ok ? 'ok' : 'err'" data-testid="row-verdict">{{ results[r.id].ok ? '✓' : '✕' }}</span> <span class="mono muted">{{ fmtMs(results[r.id].dur_ms) }}</span></template><span v-else class="muted">—</span></td>
              <td @click.stop><button class="mini-btn" data-testid="row-tune" @click="app.openRequest(r.id)">{{ t('run.tune') }}</button></td>
            </tr>
          </tbody></table>
      </div>
      <div v-if="mode === 'suite'" class="editor-panel" data-testid="suite-detail">
        <div v-if="!selItem" class="hint">{{ t('run.detailHint') }}</div>
        <template v-else>
          <div class="row"><b>{{ selItem.name }}</b><StatusBadge :code="selItem.status" /><span class="mono muted">{{ fmtMs(selItem.dur_ms) }}</span><span v-if="selItem.error" class="err mono">{{ selItem.error }}</span><div class="grow"></div><button class="btn-secondary sm" @click="app.openRequest(selItem.request_id)">{{ t('run.tune') }}</button></div>
          <div v-for="a in selItem.assertions" :key="a.id + a.name" class="row"><span class="st-badge" :class="a.ok ? 'st-ok' : 'st-err'">{{ a.ok ? '✓' : '✕' }}</span><span>{{ a.name }}</span><span class="hint mono">{{ a.message }}</span></div>
          <div v-if="!selItem.assertions?.length" class="hint">{{ t('dbg.noAsserts') }}</div>
          <b>{{ t('hist.request') }}</b><pre class="code-editor code-pre" style="padding: 10px; flex: none; max-height: 140px">{{ selItem.raw_request }}</pre>
          <b>{{ t('hist.response') }}</b><pre class="code-editor code-pre" style="padding: 10px; flex: none; max-height: 200px">{{ selItem.body }}</pre>
        </template>
      </div>
      <LiveStress v-else :live="live" />
    </div>
    <StressParamModal v-if="showParam" :param="cfg.param" @close="showParam = false" />
    <ModalFrame v-if="confirmText" :title="t('stress.confirmTitle')" width="520px" @close="confirmText = ''">
      <div style="line-height: 1.6">{{ confirmText }}</div>
      <div class="row" style="justify-content: flex-end"><button class="btn-secondary" @click="confirmText = ''">{{ t('common.cancel') }}</button><button class="btn-primary" @click="startMixed(true)">{{ t('stress.confirmGo') }}</button></div>
    </ModalFrame>
  </div>
</template>
