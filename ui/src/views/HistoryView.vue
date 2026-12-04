<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { useApp } from '../stores/app'
import { useWorkspace } from '../stores/workspace'
import { dispatch } from '../api/dispatch'
import type { HistoryItem } from '../api/types'
import { t } from '../i18n'
import { dayKey, fmtBytes, fmtMs, fmtTime, highlightJson, esc } from '../util'
import MethodBadge from '../components/MethodBadge.vue'
import StatusBadge from '../components/StatusBadge.vue'

const app = useApp()
const ws = useWorkspace()
const items = ref<HistoryItem[]>([])
const sel = ref<any>(null)
const kinds = ref<string[]>([])
const band = ref('')
const range = ref('all')
const starred = ref(false)
const q = ref('')
const replayResult = ref<any>(null)
const busy = ref(false)

const KINDS = [['debug', 'hist.debug'], ['anomaly', 'hist.anomaly'], ['stress', 'hist.stress'], ['mock', 'hist.mock']]
const RANGES: [string, number][] = [['all', 0], ['1h', 3600e3], ['today', -1], ['7d', 7 * 86400e3]]

function since(): number | undefined {
  const r = range.value
  if (r === 'all') return undefined
  if (r === 'today') { const d = new Date(); d.setHours(0, 0, 0, 0); return d.getTime() }
  return Date.now() - (RANGES.find((x) => x[0] === r)?.[1] ?? 0)
}
async function load() {
  const r = await dispatch('history.list', { kinds: kinds.value, status_band: band.value || undefined, starred: starred.value, since_ms: since(), q: q.value || undefined, limit: 400 })
  items.value = r.items
  if (app.nav.historyId && !sel.value) await open(app.nav.historyId)
}
onMounted(load)
watch([kinds, band, range, starred, q], load, { deep: true })
watch(() => ws.status.history, load)

async function open(id: string) {
  sel.value = await dispatch('history.get', { id })
  replayResult.value = null
}
function toggleKind(k: string) {
  kinds.value = kinds.value.includes(k) ? kinds.value.filter((x) => x !== k) : [...kinds.value, k]
}
const groups = computed(() => {
  const m = new Map<string, HistoryItem[]>()
  for (const i of items.value) {
    const k = dayKey(i.ts_ms)
    if (!m.has(k)) m.set(k, [])
    m.get(k)!.push(i)
  }
  return [...m.entries()]
})
const kindLabel = (k: string) => t('hist.' + k)

async function replay() {
  if (!sel.value) return
  busy.value = true
  try {
    const base = sel.value.source === 'mock_log' ? `http://127.0.0.1:${ws.status.mock_running[0]?.port ?? 4321}` : undefined
    replayResult.value = await dispatch('history.replay', { id: sel.value.id, base_url: base })
    await Promise.all([load(), ws.loadStatus()])
    app.toast(t('hist.replayed', { s: replayResult.value.status }))
  } catch (e: any) { app.toast(e.message, 'err') } finally { busy.value = false }
}
async function toCanvas() {
  if (!sel.value) return
  const d = await dispatch('history.toDef', { id: sel.value.id, base_url: sel.value.source === 'mock_log' ? `http://127.0.0.1:${ws.status.mock_running[0]?.port ?? 4321}` : undefined })
  d.id = 'req-' + Math.random().toString(16).slice(2, 14)
  app.drafts[d.id] = d
  app.openRequest(d.id)
}
async function star() {
  if (!sel.value || sel.value.source === 'mock_log') return
  const on = !sel.value.starred
  await dispatch('history.star', { id: sel.value.id, starred: on })
  sel.value.starred = on
  await load()
}
async function archive() {
  if (!sel.value) return
  const f = prompt(t('hist.archivePrompt'), sel.value.archived_folder || 'Archive')
  if (f === null) return
  await dispatch('history.archive', { id: sel.value.id, folder: f })
  sel.value.archived_folder = f
  app.toast(t('hist.archived'))
}
async function toMock() {
  if (!sel.value) return
  try {
    const svc = ws.services[0]
    if (!svc) { app.toast(t('mock.needService'), 'err'); return }
    const r = await dispatch('mock.fromHistory', { history_id: sel.value.id, service_id: svc.id })
    await ws.loadMock()
    app.go({ view: 'mock', serviceId: svc.id, routeId: r.route_id })
  } catch (e: any) { app.toast(e.message, 'err') }
}
function prettyBody(s: string): string {
  try { return highlightJson(JSON.stringify(JSON.parse(s), null, 2)) } catch { return esc(s) }
}
</script>

<template>
  <div class="workbench" data-testid="history-view">
    <div class="view-header">
      <div class="view-header-row">
        <b style="font-size: 15px">{{ t('hist.title') }}</b><span class="count-pill" data-testid="hist-count">{{ items.length }}</span>
        <div class="grow"></div>
        <input v-model="q" class="input-tech" style="width: 220px" :placeholder="t('hist.search')" data-testid="hist-search" />
      </div>
      <div class="view-header-row">
        <span class="hint">{{ t('hist.source') }}</span>
        <button v-for="k in KINDS" :key="k[0]" class="chip" :style="kinds.includes(k[0]) ? 'background:var(--accent-ai-gradient);color:#fff' : ''" :data-testid="'kind-' + k[0]" @click="toggleKind(k[0])">{{ t(k[1]) }}</button>
        <span class="hint" style="margin-left: 10px">{{ t('hist.status') }}</span>
        <select v-model="band" class="input-tech" style="height: 26px" data-testid="hist-band"><option value="">{{ t('hist.all') }}</option><option value="2xx">2xx</option><option value="3xx">3xx</option><option value="4xx">4xx</option><option value="5xx">5xx</option><option value="none">{{ t('hist.noResp') }}</option></select>
        <span class="hint" style="margin-left: 10px">{{ t('hist.time') }}</span>
        <select v-model="range" class="input-tech" style="height: 26px"><option value="all">{{ t('hist.all') }}</option><option value="1h">{{ t('hist.last1h') }}</option><option value="today">{{ t('hist.today') }}</option><option value="7d">{{ t('hist.last7d') }}</option></select>
        <label class="row gap-s" style="margin-left: 10px"><input v-model="starred" type="checkbox" data-testid="hist-starred" />★ {{ t('hist.starred') }}</label>
      </div>
    </div>
    <div class="mock-body">
      <div class="rule-rail" style="width: 380px">
        <div class="rule-rail-list" style="padding-top: 4px" data-testid="hist-list">
          <div v-if="!items.length" class="hint" style="padding: 24px; text-align: center">{{ t('hist.empty') }}</div>
          <template v-for="[day, list] in groups" :key="day">
            <div class="timeline-day">{{ day }}</div>
            <div v-for="i in list" :key="i.id" class="rule-row" :class="{ active: sel?.id === i.id }" data-testid="hist-row" @click="open(i.id)">
              <div class="row"><MethodBadge :method="i.method" /><b class="ellipsis grow">{{ i.request_name || i.path }}</b><StatusBadge :code="i.status" /></div>
              <div class="row hint"><span class="mono">{{ fmtTime(i.ts_ms) }}</span><span class="kbd">{{ kindLabel(i.run_kind) }}</span><span class="mono ellipsis grow">{{ i.path }}</span><span class="mono">{{ fmtMs(i.dur_ms) }}</span><span v-if="i.starred">★</span></div>
            </div>
          </template>
        </div>
      </div>
      <div class="grow" style="overflow-y: auto; background: var(--bg-subtle); padding: 16px 20px; display: flex; flex-direction: column; gap: 12px" data-testid="hist-preview">
        <div v-if="!sel" class="empty-state"><h3>{{ t('hist.pick') }}</h3><div>{{ t('hist.pickHint') }}</div></div>
        <template v-else>
          <div class="card">
            <div class="row"><MethodBadge :method="sel.method" /><b>{{ sel.request_name || sel.path }}</b><StatusBadge :code="sel.status" /><span class="mono muted">{{ fmtMs(sel.dur_ms) }}</span><span class="kbd">{{ kindLabel(sel.run_kind) }}</span><span class="kbd">{{ t('hist.readonly') }}</span><div class="grow"></div><span class="mono muted">{{ sel.created_at }}</span></div>
            <div class="mono sec" data-testid="snap-url" style="user-select: text; word-break: break-all">{{ sel.url }}</div>
            <div class="row wrap">
              <button class="btn-primary sm" data-testid="hist-replay" :disabled="busy" @click="replay">▶ {{ t('hist.replay') }}</button>
              <button class="btn-secondary sm" data-testid="hist-canvas" @click="toCanvas">{{ t('hist.toCanvas') }}</button>
              <button v-if="sel.source !== 'mock_log'" class="btn-secondary sm" @click="star">{{ sel.starred ? '★' : '☆' }} {{ t('hist.star') }}</button>
              <button v-if="sel.source !== 'mock_log'" class="btn-secondary sm" @click="archive">{{ t('hist.archive') }}</button>
              <button class="btn-secondary sm" @click="toMock">{{ t('dbg.toMock') }}</button>
              <button v-if="sel.request_id && ws.requestById(sel.request_id)" class="btn-ghost" @click="app.openRequest(sel.request_id)">{{ t('hist.openApi') }}</button>
            </div>
            <div v-if="sel.archived_folder" class="hint">📁 {{ sel.archived_folder }}</div>
          </div>
          <div v-if="replayResult" class="ai-card" data-testid="replay-result">
            <b>{{ t('hist.replayResult') }}</b>
            <div class="row"><StatusBadge :code="replayResult.status" /><span class="mono">{{ fmtMs(replayResult.dur_ms) }}</span><span class="mono muted">{{ fmtBytes(replayResult.size) }}</span><span class="hint">{{ t('hist.newSnapshot') }} {{ replayResult.history_id }}</span></div>
          </div>
          <div class="card"><h4>{{ t('hist.request') }}</h4>
            <table class="tech-table"><tbody><tr v-for="(h, i) in sel.req_headers" :key="i"><td class="mono" style="width: 28%">{{ h[0] }}</td><td class="mono" style="user-select: text">{{ h[1] }}</td></tr></tbody></table>
            <pre v-if="sel.req_body" class="code-editor code-pre" style="padding: 10px" data-testid="snap-req-body" v-html="prettyBody(sel.req_body)"></pre>
          </div>
          <div class="card"><h4>{{ t('hist.response') }}</h4>
            <div v-if="sel.error" class="err mono">{{ sel.error }}</div>
            <table class="tech-table"><tbody><tr v-for="(h, i) in sel.resp_headers" :key="i"><td class="mono" style="width: 28%">{{ h[0] }}</td><td class="mono" style="user-select: text">{{ h[1] }}</td></tr></tbody></table>
            <pre class="code-editor code-pre" style="padding: 10px" data-testid="snap-resp-body" v-html="prettyBody(sel.resp_body ?? '')"></pre>
          </div>
        </template>
      </div>
    </div>
  </div>
</template>
