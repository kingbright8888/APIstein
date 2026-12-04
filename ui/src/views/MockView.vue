<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useApp } from '../stores/app'
import { useWorkspace } from '../stores/workspace'
import { dispatch } from '../api/dispatch'
import { clone, type MockRoute, type MockRule, type MockService } from '../api/types'
import { t } from '../i18n'
import { copy, fmtTime } from '../util'
import MethodBadge from '../components/MethodBadge.vue'
import StatusBadge from '../components/StatusBadge.vue'
import InlineEdit from '../components/InlineEdit.vue'
import KvTable from '../components/KvTable.vue'

const app = useApp()
const ws = useWorkspace()
const draft = ref<MockRoute | null>(null)
const service = ref<MockService | null>(null)
const ruleId = ref('')
const tab = ref<'when' | 'body' | 'headers' | 'chaos'>('when')
const logsOpen = ref(false)
const logs = ref<any[]>([])
const testResult = ref<any>(null)
let removed: string[] = []
let loading = false

function load() {
  loading = true
  const rid = app.nav.routeId
  const found = rid ? ws.routeById(rid) : null
  service.value = found?.service ?? ws.services.find((s) => s.id === app.nav.serviceId) ?? (rid ? null : ws.services[0] ?? null)
  if (found) {
    draft.value = app.mockDrafts[found.route.id] ? clone(app.mockDrafts[found.route.id]) : clone(found.route)
    if (!draft.value.rules.some((r) => r.id === ruleId.value)) ruleId.value = draft.value.rules[0]?.id ?? ''
    removed = []
  } else draft.value = null
  setTimeout(() => (loading = false), 0)
  refreshLogs()
}
watch(() => [app.nav.routeId, app.nav.serviceId], load, { immediate: true })
watch(() => ws.services, () => { if (draft.value && !(draft.value.id in app.mockDrafts)) load() })
watch(draft, (v) => {
  if (!v || loading) return
  const saved = ws.routeById(v.id)?.route
  if (saved && JSON.stringify(saved) === JSON.stringify(v)) delete app.mockDrafts[v.id]
  else app.mockDrafts[v.id] = clone(v)
}, { deep: true })

const rule = computed(() => draft.value?.rules.find((r) => r.id === ruleId.value) ?? null)
const dirty = computed(() => !!draft.value && draft.value.id in app.mockDrafts)
const port = computed(() => service.value?.active_port ?? service.value?.port ?? 0)
const fullUrl = computed(() => (draft.value && service.value ? `http://127.0.0.1:${port.value}${service.value.base_path}${draft.value.path}` : ''))

async function saveRoute() {
  const d = draft.value
  if (!d || !service.value) return
  try {
    await dispatch('mock.saveRoute', { service_id: service.value.id, route: { id: d.id, method: d.method, path: d.path, name: d.name, description: d.description, source_ref: d.source_ref, enabled: d.enabled, chaos_preset: d.chaos_preset } })
    for (const id of removed) await dispatch('mock.deleteRule', { id })
    removed = []
    for (const [i, r] of d.rules.entries()) {
      const out = await dispatch('mock.saveRule', { route_id: d.id, rule: { ...r, ord: i + 1, id: r.id.startsWith('new-') ? '' : r.id } })
      if (r.id.startsWith('new-')) { if (ruleId.value === r.id) ruleId.value = out.id; r.id = out.id }
    }
    delete app.mockDrafts[d.id]
    await ws.loadMock()
    load()
    app.toast(t('mock.saved'))
  } catch (e: any) { app.toast(e.message, 'err') }
}
async function commitMeta() { await saveMeta() }
async function saveMeta() {
  const d = draft.value
  if (!d || !service.value) return
  try {
    await dispatch('mock.saveRoute', { service_id: service.value.id, route: { id: d.id, method: d.method, path: d.path, name: d.name, description: d.description, source_ref: d.source_ref, enabled: d.enabled, chaos_preset: d.chaos_preset } })
    await ws.loadMock()
    app.toast(t('mock.metaSaved'))
  } catch (e: any) { app.toast(e.message, 'err') }
}
async function setPreset(p: string) {
  if (!draft.value) return
  await dispatch('mock.setPreset', { route_id: draft.value.id, preset: p })
  draft.value.chaos_preset = p
  const saved = ws.routeById(draft.value.id)?.route
  if (saved) saved.chaos_preset = p
}
async function testCall() {
  if (!draft.value) return
  try { testResult.value = await dispatch('mock.testCall', { route_id: draft.value.id }); await refreshLogs(); logsOpen.value = true } catch (e: any) { app.toast(e.message, 'err') }
}
function addRule() {
  if (!draft.value) return
  const id = 'new-' + Date.now()
  draft.value.rules.push({ id, route_id: draft.value.id, ord: draft.value.rules.length + 1, name: t('mock.newRule'), logic: 'AND', conditions: [], headers: [], status: 200, body: '{}', delay_min: 0, delay_max: 0, fault_rate: 0, fault_status: 503 })
  ruleId.value = id
}
function delRule(r: MockRule) {
  if (!draft.value) return
  if (!r.id.startsWith('new-')) removed.push(r.id)
  draft.value.rules = draft.value.rules.filter((x) => x.id !== r.id)
  ruleId.value = draft.value.rules[0]?.id ?? ''
}
function moveRule(i: number, d: number) {
  const a = draft.value?.rules
  if (!a || i + d < 0 || i + d >= a.length) return
  ;[a[i], a[i + d]] = [a[i + d], a[i]]
}
function addCond() { rule.value?.conditions.push({ source: 'body', key: '$.field', op: 'exists', value: '' }) }
function insertToken(tok: string) { if (rule.value) rule.value.body += tok }
const tokens = ['{{req.method}}', '{{req.path.id}}', '{{req.query.page}}', '{{req.header.x-trace}}', '{{req.body.customerId}}', '{{$uuid}}', '{{$isoDate}}', '{{$timestamp}}', '{{$randomInt(1,100)}}', '{{$faker.name}}', '{{$faker.email}}']
const ruleSummary = (r: MockRule) => (r.conditions.length ? `${r.conditions.length} ${t('mock.conds')} · ${r.logic}` : t('mock.always')) + (r.delay_max ? ` · ${r.delay_min}-${r.delay_max}ms` : '') + (r.fault_rate ? ` · ${Math.round(r.fault_rate * 100)}%` : '')

async function refreshLogs() {
  if (!draft.value) { logs.value = []; return }
  try { logs.value = (await dispatch('mock.logs', { route_id: draft.value.id, limit: 100 })).logs } catch { /* ignore */ }
}
watch(() => ws.mockLogs.length, () => { if (draft.value && ws.mockLogs[0]?.route_id === draft.value.id) refreshLogs() })
async function logToRule(l: any) {
  try { await dispatch('mock.logToRule', { log_id: l.id }); await ws.loadMock(); load(); app.toast(t('mock.ruleFromLog')) } catch (e: any) { app.toast(e.message, 'err') }
}
async function logToDebugger(l: any) {
  const d = await dispatch('history.toDef', { id: l.id, base_url: `http://127.0.0.1:${port.value}` })
  d.id = 'req-' + Math.random().toString(16).slice(2, 14)
  app.drafts[d.id] = d
  app.openRequest(d.id)
}
async function saveService() {
  const s = service.value
  if (!s) return
  try { await dispatch('mock.saveService', { service: s }); await ws.loadMock(); app.toast(t('mock.saved')) } catch (e: any) { app.toast(e.message, 'err') }
}
function onKey(e: KeyboardEvent) {
  if (app.nav.view === 'mock' && e.ctrlKey && !e.shiftKey && e.key.toLowerCase() === 's' && draft.value) { e.preventDefault(); saveRoute() }
}
onMounted(() => window.addEventListener('keydown', onKey))
onBeforeUnmount(() => window.removeEventListener('keydown', onKey))
const PRESETS = ['normal', 'slow', 'jitter', 'once503']
</script>

<template>
  <div class="workbench" data-testid="mock-view">
    <!-- service overview -->
    <div v-if="!draft && service" class="dash-scroll" data-testid="mock-service-view">
      <div class="card" style="max-width: 640px">
        <h4>{{ t('mock.serviceSettings') }}</h4>
        <div class="form-grid">
          <label>{{ t('common.name') }}</label><input v-model="service.name" class="input-tech" />
          <label>{{ t('mock.port') }}</label><input v-model.number="service.port" class="input-tech mono" type="number" />
          <label>base_path</label><input v-model="service.base_path" class="input-tech mono" placeholder="/v1" />
          <label>{{ t('mock.proxyUpstream') }}</label><input v-model="service.proxy_upstream" class="input-tech mono" placeholder="http://upstream:8080" />
        </div>
        <div class="row"><button class="btn-primary" @click="saveService">{{ t('common.save') }}</button><span class="hint">{{ service.running ? t('mock.runningOn', { p: port }) : t('mock.stopped') }}</span></div>
      </div>
      <div class="card"><h4>{{ t('mock.routes') }} ({{ service.routes.length }})</h4>
        <table class="tech-table"><tbody><tr v-for="r in service.routes" :key="r.id" class="clickable" @click="app.go({ view: 'mock', serviceId: service.id, routeId: r.id })"><td><MethodBadge :method="r.method" /></td><td>{{ r.name }}</td><td class="mono muted">{{ r.path }}</td><td>{{ r.rules.length }}</td></tr></tbody></table>
      </div>
    </div>
    <div v-else-if="!draft" class="empty-state"><h3>{{ t('mock.pick') }}</h3><div>{{ t('mock.pickHint') }}</div><button class="btn-primary" @click="app.go({ view: 'agent' })">{{ t('api.goAgent') }}</button></div>

    <template v-else>
      <div class="view-header">
        <div class="view-header-row">
          <span class="srv-dot" :class="service?.running ? 'on' : 'off'"></span>
          <MethodBadge :method="draft.method" />
          <span class="mono" data-testid="mock-url" style="font-weight: 600">{{ fullUrl }}</span>
          <button class="btn-ghost" @click="copy(fullUrl); app.toast(t('common.copied'))">{{ t('common.copy') }}</button>
          <div class="grow"></div>
          <div class="seg-switch" data-testid="preset-switch">
            <button v-for="p in PRESETS" :key="p" class="seg-btn" :class="{ active: draft.chaos_preset === p }" :data-testid="'preset-' + p" @click="setPreset(p)">{{ t('preset.' + p) }}</button>
          </div>
          <button class="btn-secondary" data-testid="test-call" @click="testCall">{{ t('mock.testCall') }}</button>
          <button class="btn-primary" data-testid="save-route" :disabled="!dirty" @click="saveRoute">{{ t('common.save') }}<template v-if="dirty"> •</template></button>
        </div>
        <div class="view-header-row">
          <InlineEdit v-model="draft.name" bold testid="route-name" @commit="commitMeta" />
          <span class="muted">—</span>
          <InlineEdit v-model="draft.description" :placeholder="t('mock.descPlaceholder')" testid="route-desc" @commit="commitMeta" />
          <div class="grow"></div>
          <span v-if="draft.source_ref" class="kbd" data-testid="route-source">{{ draft.source_ref }}</span>
          <span v-if="testResult" class="row"><StatusBadge :code="testResult.status" /><span class="mono muted">{{ testResult.dur_ms }}ms</span></span>
        </div>
      </div>
      <div class="mock-body">
        <div class="rule-rail">
          <div class="rule-rail-head"><span>{{ t('mock.ruleChain') }}</span><button class="mini-btn" data-testid="add-rule" @click="addRule">＋ {{ t('mock.rule') }}</button></div>
          <div class="rule-rail-list">
            <div v-for="(r, i) in draft.rules" :key="r.id" class="rule-row" :class="{ active: r.id === ruleId }" data-testid="rule-row" @click="ruleId = r.id">
              <div class="row"><b class="ellipsis grow">{{ r.name.replace(/^gen:/, '') || t('mock.unnamed') }}</b><StatusBadge :code="r.status" /></div>
              <div class="row hint"><span class="grow ellipsis">{{ ruleSummary(r) }}</span><button class="mini-btn" @click.stop="moveRule(i, -1)">↑</button><button class="mini-btn" @click.stop="moveRule(i, 1)">↓</button><button class="mini-btn" @click.stop="delRule(r)">×</button></div>
            </div>
          </div>
        </div>
        <div class="grow" style="display: flex; flex-direction: column; min-width: 0; min-height: 0">
          <template v-if="rule">
            <div class="underline-tabs">
              <div class="utab-list">
                <button class="utab" :class="{ active: tab === 'when' }" data-testid="mt-when" @click="tab = 'when'">{{ t('mock.tabWhen') }}</button>
                <button class="utab" :class="{ active: tab === 'body' }" data-testid="mt-body" @click="tab = 'body'">{{ t('mock.tabBody') }}</button>
                <button class="utab" :class="{ active: tab === 'headers' }" data-testid="mt-headers" @click="tab = 'headers'">{{ t('mock.tabHeaders') }}</button>
                <button class="utab" :class="{ active: tab === 'chaos' }" data-testid="mt-chaos" @click="tab = 'chaos'">{{ t('mock.tabChaos') }}</button>
              </div>
              <div class="row"><input :value="rule.name.replace(/^gen:/, '')" class="input-tech" style="height: 26px; width: 180px" data-testid="rule-name" @input="rule.name = ($event.target as HTMLInputElement).value" /><span class="hint">{{ t('common.status') }}</span><input v-model.number="rule.status" class="input-tech mono" style="height: 26px; width: 70px" type="number" data-testid="rule-status" /></div>
            </div>
            <div class="editor-panel">
              <template v-if="tab === 'when'">
                <div class="row"><span class="hint">{{ t('mock.logic') }}</span><select v-model="rule.logic" class="input-tech" data-testid="rule-logic"><option value="AND">{{ t('mock.and') }}</option><option value="OR">{{ t('mock.or') }}</option></select><div class="grow"></div><button class="btn-secondary sm" data-testid="add-cond" @click="addCond">＋ {{ t('mock.addCond') }}</button></div>
                <div v-if="!rule.conditions.length" class="hint">{{ t('mock.noCond') }}</div>
                <div v-for="(c, i) in rule.conditions" :key="i" class="cond-row" data-testid="cond-row">
                  <select v-model="c.source" class="input-tech"><option value="path">Path</option><option value="query">Query</option><option value="header">Header</option><option value="body">Body (JSONPath)</option><option value="method">Method</option></select>
                  <input v-model="c.key" class="input-tech mono" :placeholder="c.source === 'body' ? '$.partyId' : 'name'" />
                  <select v-model="c.op" class="input-tech"><option value="eq">{{ t('mock.op.eq') }}</option><option value="ne">{{ t('mock.op.ne') }}</option><option value="contains">{{ t('mock.op.contains') }}</option><option value="regex">{{ t('mock.op.regex') }}</option><option value="exists">{{ t('mock.op.exists') }}</option><option value="not_exists">{{ t('mock.op.not_exists') }}</option><option value="gt">&gt;</option><option value="gte">≥</option><option value="lt">&lt;</option><option value="lte">≤</option></select>
                  <input v-model="c.value" class="input-tech mono" :disabled="c.op === 'exists' || c.op === 'not_exists'" :type="c.value === '••••••' ? 'password' : 'text'" />
                  <button class="icon-btn" @click="rule.conditions.splice(i, 1)">×</button>
                </div>
              </template>
              <template v-if="tab === 'body'">
                <div class="row wrap"><span class="hint">{{ t('mock.insert') }}</span><button v-for="k in tokens" :key="k" class="preset-chip mono" @click="insertToken(k)">{{ k }}</button></div>
                <div class="code-editor"><textarea v-model="rule.body" class="code-textarea" data-testid="rule-body" spellcheck="false"></textarea></div>
              </template>
              <template v-if="tab === 'headers'">
                <KvTable v-model="rule.headers" key-placeholder="X-Header" />
                <div class="hint">🔒 {{ t('mock.sensitiveHint') }}</div>
              </template>
              <template v-if="tab === 'chaos'">
                <div class="form-grid" style="max-width: 560px">
                  <label>{{ t('mock.delayMin') }}</label><input v-model.number="rule.delay_min" class="input-tech mono" type="number" min="0" />
                  <label>{{ t('mock.delayMax') }}</label><input v-model.number="rule.delay_max" class="input-tech mono" type="number" min="0" />
                  <label>{{ t('mock.faultRate') }}</label><input v-model.number="rule.fault_rate" class="input-tech mono" type="number" min="0" max="1" step="0.05" />
                  <label>{{ t('mock.faultStatus') }}</label><select v-model.number="rule.fault_status" class="input-tech"><option :value="503">503</option><option :value="500">500</option><option :value="429">429</option><option :value="502">502</option><option :value="504">504</option></select>
                </div>
                <div class="hint">{{ t('mock.chaosHint') }}</div>
              </template>
            </div>
          </template>
          <div v-else class="empty-state"><div>{{ t('mock.noRules') }}</div><button class="btn-primary" @click="addRule">＋ {{ t('mock.rule') }}</button></div>
          <div class="log-drawer" :class="{ collapsed: !logsOpen }" data-testid="log-drawer">
            <div class="log-head" data-testid="log-head" @click="logsOpen = !logsOpen"><span>{{ logsOpen ? '▾' : '▸' }} {{ t('mock.logTitle', { n: logs.length }) }}</span><button class="mini-btn" @click.stop="refreshLogs">⟳</button></div>
            <div v-if="logsOpen" class="log-body">
              <table class="tech-table"><tbody>
                <tr v-for="l in logs" :key="l.id" data-testid="log-row"><td class="mono">{{ fmtTime(l.ts_ms) }}</td><td class="mono muted">{{ l.ip }}</td><td><StatusBadge :code="l.status" /></td><td class="mono">{{ Math.round(l.dur_ms) }}ms</td><td class="hint">{{ l.rule_name || l.note }}</td><td class="mono muted ellipsis" style="max-width: 220px">{{ l.method }} {{ l.path }}{{ l.query }} {{ l.summary }}</td>
                  <td style="white-space: nowrap"><button class="mini-btn" @click="logToRule(l)">✨ {{ t('mock.aiToRule') }}</button> <button class="mini-btn" @click="logToDebugger(l)">{{ t('mock.toDebugger') }}</button></td></tr>
              </tbody></table>
            </div>
          </div>
        </div>
      </div>
    </template>
  </div>
</template>
