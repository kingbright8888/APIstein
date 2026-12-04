<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useApp, type Mode } from '../stores/app'
import { useWorkspace } from '../stores/workspace'
import { useRuntime } from '../stores/runtime'
import { dispatch } from '../api/dispatch'
import { clone, type RequestDef } from '../api/types'
import { t } from '../i18n'
import { applyUrl } from '../urlsync'
import MethodBadge from '../components/MethodBadge.vue'
import InlineEdit from '../components/InlineEdit.vue'
import DebugPane from '../components/DebugPane.vue'
import AnomalyPane from '../components/AnomalyPane.vue'
import StressPane from '../components/StressPane.vue'
import FolderRunnerView from './FolderRunnerView.vue'

const app = useApp()
const ws = useWorkspace()
const rt = useRuntime()
const cur = ref<RequestDef | null>(null)
let loading = false

function load() {
  const id = app.nav.reqId
  loading = true
  if (!id) cur.value = null
  else if (app.drafts[id]) cur.value = clone(app.drafts[id])
  else { const s = ws.requestById(id); cur.value = s ? clone(s) : null }
  setTimeout(() => (loading = false), 0)
}
watch(() => app.nav.reqId, load, { immediate: true })
watch(() => ws.requests, () => { if (cur.value && !app.isDirty(cur.value.id)) load() })
watch(cur, (v) => {
  if (!v || loading || !v.id) return
  const saved = ws.requestById(v.id)
  if (saved && JSON.stringify(saved) === JSON.stringify(v)) app.clearDraft(v.id)
  else app.setDraft(v)
}, { deep: true })

const mode = computed<Mode>(() => app.nav.mode ?? 'debug')
function setMode(m: Mode) { app.go({ ...app.nav, view: 'apis', mode: m }) }
const result = computed(() => (cur.value ? rt.responses[cur.value.id || '__new'] : undefined))
const route = computed(() => ws.routeById(cur.value?.mock_route_id))
const anomalyCount = computed(() => cur.value?.anomaly_cases.filter((c) => c.enabled).length ?? 0)

async function save() {
  if (!cur.value) return
  try {
    const wasNew = !cur.value.id
    const saved = await ws.persistRequest(cur.value)
    app.clearDraft(cur.value.id)
    cur.value = clone(saved)
    if (wasNew) app.openRequest(saved.id, mode.value)
    app.toast(t('api.saved'))
  } catch (e: any) { app.toast(e.message, 'err') }
}
async function send() {
  const c = cur.value
  if (!c) return
  const key = c.id || '__new'
  rt.sending[key] = true
  try {
    rt.responses[key] = await dispatch('http.send', { request: c })
    await Promise.all([ws.loadEnvs(), ws.loadStatus()])
  } catch (e: any) { app.toast(e.message, 'err') } finally { rt.sending[key] = false }
}
async function toMock() {
  const c = cur.value
  if (!c) return
  const res = rt.responses[c.id || '__new']
  if (!res) { app.toast(t('dbg.sendFirst'), 'err'); return }
  try {
    const svc = ws.services[0]
    if (!svc) { app.toast(t('mock.needService'), 'err'); return }
    const r = await dispatch('mock.fromHistory', { history_id: res.history_id, service_id: svc.id })
    c.mock_route_id = r.route_id
    await ws.loadMock()
    app.toast(t('dbg.mockCreated'))
  } catch (e: any) { app.toast(e.message, 'err') }
}
async function setPreset(preset: string) {
  if (!route.value) return
  await dispatch('mock.setPreset', { route_id: route.value.route.id, preset })
  await ws.loadMock()
}
async function deleteReq() {
  if (!cur.value?.id || !confirm(t('api.confirmDelete', { n: cur.value.name }))) return
  await dispatch('collection.deleteRequest', { id: cur.value.id })
  app.clearDraft(cur.value.id)
  await ws.loadCollection()
  app.go({ view: 'apis' })
}
function onKey(e: KeyboardEvent) {
  if (app.nav.view !== 'apis' || app.nav.folderId || !cur.value) return
  if (e.ctrlKey && e.key === 'Enter') { e.preventDefault(); send() }
  else if (e.ctrlKey && !e.shiftKey && e.key.toLowerCase() === 's') { e.preventDefault(); save() }
}
onMounted(() => window.addEventListener('keydown', onKey))
onBeforeUnmount(() => window.removeEventListener('keydown', onKey))
const PRESETS = ['normal', 'slow', 'jitter', 'once503']
</script>

<template>
  <FolderRunnerView v-if="app.nav.folderId" />
  <div v-else-if="!cur" class="workbench" data-testid="api-empty">
    <div class="empty-state"><h3>{{ t('api.pick') }}</h3><div>{{ t('api.pickHint') }}</div><button class="btn-primary" @click="app.go({ view: 'agent' })">{{ t('api.goAgent') }}</button></div>
  </div>
  <div v-else class="workbench" data-testid="api-view">
    <div class="view-header">
      <div class="view-header-row">
        <MethodBadge :method="cur.method" />
        <InlineEdit v-model="cur.name" bold testid="req-name" />
        <span v-if="app.isDirty(cur.id)" class="draft-dot" data-testid="dirty-dot" :title="t('api.draftKept')"></span>
        <span v-if="app.isDirty(cur.id)" class="hint">{{ t('api.draftKept') }}</span>
        <div class="grow"></div>
        <div class="seg-switch">
          <button class="seg-btn" :class="{ active: mode === 'debug' }" data-testid="mode-debug" @click="setMode('debug')">{{ t('api.modeDebug') }}</button>
          <button class="seg-btn" :class="{ active: mode === 'anomaly' }" data-testid="mode-anomaly" @click="setMode('anomaly')">{{ t('api.modeAnomaly') }} ({{ anomalyCount }})</button>
          <button class="seg-btn" :class="{ active: mode === 'stress' }" data-testid="mode-stress" @click="setMode('stress')">{{ t('api.modeStress') }}</button>
        </div>
        <button v-if="mode === 'debug'" class="btn-primary" data-testid="send" :disabled="rt.sending[cur.id || '__new']" @click="send">▶ {{ t('api.send') }}</button>
      </div>
      <div class="view-header-row">
        <InlineEdit v-model="cur.description" :placeholder="t('api.descPlaceholder')" testid="req-desc" />
        <span v-if="cur.source_ref" class="kbd" data-testid="req-source">{{ cur.source_ref }}</span>
        <div class="grow"></div>
        <template v-if="route">
          <span class="hint">{{ t('api.linkedMock') }}: <span class="mono">{{ route.route.method }} {{ route.route.path }}</span></span>
          <button v-for="p in PRESETS" :key="p" class="mini-btn" :style="route.route.chaos_preset === p ? 'background:var(--accent-soft);border-color:var(--accent-primary)' : ''" @click="setPreset(p)">{{ t('preset.' + p) }}</button>
        </template>
      </div>
      <div v-if="mode === 'debug'" class="view-header-row">
        <select v-model="cur.method" class="input-tech" style="width: 96px; font-weight: 700" data-testid="req-method"><option v-for="m in ['GET', 'POST', 'PUT', 'PATCH', 'DELETE', 'HEAD', 'OPTIONS']" :key="m">{{ m }}</option></select>
        <input class="input-tech mono grow" data-testid="req-url" :value="cur.url" spellcheck="false" @input="(e) => applyUrl(cur as RequestDef, (e.target as HTMLInputElement).value)" />
        <button class="btn-secondary" data-testid="save-req" @click="save">{{ t('common.save') }}</button>
        <button class="btn-secondary" @click="toMock">{{ t('dbg.toMock') }}</button>
        <button v-if="cur.id" class="icon-btn" :title="t('common.delete')" @click="deleteReq">🗑</button>
      </div>
    </div>
    <DebugPane v-if="mode === 'debug'" v-model="cur" :result="result" :sending="rt.sending[cur.id || '__new']" @to-mock="toMock" />
    <AnomalyPane v-else-if="mode === 'anomaly'" v-model="cur" />
    <StressPane v-else v-model="cur" />
  </div>
</template>
