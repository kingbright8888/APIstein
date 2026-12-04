<script setup lang="ts">
import { computed, ref } from 'vue'
import type { Assertion, Extractor, KV, RequestDef, SendResult } from '../api/types'
import { useApp } from '../stores/app'
import { useWorkspace } from '../stores/workspace'
import { dispatch } from '../api/dispatch'
import { t } from '../i18n'
import { highlightJson, fmtBytes, fmtMs, esc } from '../util'
import { applyParams } from '../urlsync'
import KvTable from './KvTable.vue'
import StatusBadge from './StatusBadge.vue'

const props = defineProps<{ modelValue: RequestDef; result?: SendResult; sending?: boolean }>()
const emit = defineEmits<{ (e: 'to-mock'): void }>()
const app = useApp()
const ws = useWorkspace()
const r = computed(() => props.modelValue)

const reqTab = ref<'params' | 'headers' | 'auth' | 'body' | 'asserts' | 'extract'>('params')
const resTab = ref<'body' | 'headers' | 'asserts' | 'raw'>('body')
const pretty = ref(true)
const explain = ref<Record<string, string>>({})

function onParams() { applyParams(r.value) }

// ---------- inherited headers ----------
function folderChain(id: string | null): KV[] {
  const out: KV[][] = []
  let cur = id
  let guard = 0
  while (cur && guard++ < 20) {
    const f = ws.folders.find((x) => x.id === cur)
    if (!f) break
    out.push(f.headers ?? [])
    cur = f.parent_id
  }
  return out.reverse().flat().filter((h) => h.enabled && h.key)
}
const inherited = computed(() => [...(ws.activeEnv?.headers ?? []).filter((h) => h.enabled && h.key).map((h) => ({ ...h, from: t('dbg.fromEnv') })), ...folderChain(r.value.folder_id).map((h) => ({ ...h, from: t('dbg.fromFolder') }))])
const customCount = computed(() => r.value.headers.filter((h) => h.key).length)

// ---------- body ----------
function formatJson() {
  try {
    r.value.body.raw = JSON.stringify(JSON.parse(r.value.body.raw), null, 2)
  } catch (e: any) {
    app.toast(t('dbg.badJson', { m: e.message }), 'err')
  }
}
async function aiBody() {
  try {
    const out = await dispatch('ai.generateBody', { request: r.value })
    r.value.body.mode = 'raw'
    r.value.body.raw = out.body
    app.toast(out.source === 'model' ? t('dbg.aiBodyModel') : t('dbg.aiBodyLocal'))
  } catch (e: any) {
    app.toast(e.message, 'err')
  }
}
async function pickBinary() {
  const f = await dispatch('app.pickFile', { title: t('dbg.pickBinary') })
  if (f.path) r.value.body.binary_path = f.path
}
async function pickFormFile(i: number) {
  const f = await dispatch('app.pickFile', { title: t('dbg.pickBinary') })
  if (f.path) { r.value.body.form[i].value = f.path; r.value.body.form[i].desc = 'file' }
}

// ---------- assertions / extractors ----------
const kinds = ['status', 'jsonpath', 'header', 'body_contains', 'time_lt']
const ops = ['eq', 'ne', 'gt', 'lt', 'gte', 'lte', 'contains', 'matches', 'exists', 'not_exists', 'type_is']
function expType(a: Assertion): string {
  const v = a.expected
  return v === null || v === undefined ? 'null' : typeof v === 'number' ? 'number' : typeof v === 'boolean' ? 'boolean' : typeof v === 'object' ? 'json' : 'string'
}
function expText(a: Assertion): string {
  const v = a.expected
  return v === null || v === undefined ? '' : typeof v === 'object' ? JSON.stringify(v) : String(v)
}
function setExpected(a: Assertion, text: string, type: string) {
  if (type === 'number') a.expected = text.trim() === '' ? 0 : Number(text)
  else if (type === 'boolean') a.expected = text === 'true'
  else if (type === 'null') a.expected = null
  else if (type === 'json') { try { a.expected = JSON.parse(text) } catch { a.expected = text } }
  else a.expected = text
}
function addAssertion() {
  r.value.assertions.push({ id: 'a-' + Date.now().toString(36), name: '', kind: 'status', target: '', op: 'eq', expected: 200, enabled: true })
}
async function aiAssertions() {
  try {
    const out = await dispatch('ai.suggestAssertions', { request: r.value, result: props.result ?? null })
    let n = 0
    for (const a of out.assertions as Assertion[]) if (!r.value.assertions.some((x) => x.id === a.id)) { r.value.assertions.push(a); n++ }
    app.toast(t('dbg.addedAsserts', { n }))
  } catch (e: any) { app.toast(e.message, 'err') }
}
function addExtract() {
  r.value.extract.push({ id: 'x-' + Date.now().toString(36), kind: 'jsonpath', source: '$.data.accessToken', var: 'token', enabled: true } as Extractor)
}
async function explainFail(a: { id: string; name: string; message: string; actual: any; expected: any }) {
  try {
    const out = await dispatch('ai.explainAssertion', { assertion: a, result: props.result })
    explain.value[a.id + a.name] = out.text
  } catch (e: any) { app.toast(e.message, 'err') }
}

const bodyHtml = computed(() => {
  const res = props.result
  if (!res) return ''
  if (pretty.value && res.is_json) return highlightJson(res.body_pretty)
  return esc(res.body)
})
const passedCount = computed(() => props.result?.assertions.filter((a) => a.ok).length ?? 0)
const totalAsserts = computed(() => props.result?.assertions.length ?? 0)
function esc2(s: string) { return s.replace(/&/g, '&amp;').replace(/</g, '&lt;') }
</script>

<template>
  <div class="split-panes" :class="{ 'side-by-side': app.sideBySide }" data-testid="debug-pane">
    <!-- request -->
    <div class="split-half">
      <div class="underline-tabs">
        <div class="utab-list">
          <button class="utab" :class="{ active: reqTab === 'params' }" data-testid="rt-params" @click="reqTab = 'params'">Params</button>
          <button class="utab" :class="{ active: reqTab === 'headers' }" data-testid="rt-headers" @click="reqTab = 'headers'">Headers ({{ t('dbg.inheritCount', { a: inherited.length, b: customCount }) }})</button>
          <button class="utab" :class="{ active: reqTab === 'auth' }" data-testid="rt-auth" @click="reqTab = 'auth'">Auth<template v-if="r.auth.type !== 'none'"> ({{ r.auth.type }})</template></button>
          <button class="utab" :class="{ active: reqTab === 'body' }" data-testid="rt-body" @click="reqTab = 'body'">Body<template v-if="app.isDirty(r.id)"> •</template></button>
          <button class="utab" :class="{ active: reqTab === 'asserts' }" data-testid="rt-asserts" @click="reqTab = 'asserts'">{{ t('dbg.asserts') }} ({{ r.assertions.length }})</button>
          <button class="utab" :class="{ active: reqTab === 'extract' }" data-testid="rt-extract" @click="reqTab = 'extract'">{{ t('dbg.extract') }} ({{ r.extract.length }})</button>
        </div>
      </div>
      <div class="editor-panel">
        <!-- params -->
        <template v-if="reqTab === 'params'">
          <div class="hint">{{ t('dbg.paramsHint') }}</div>
          <KvTable v-model="r.params" key-placeholder="name" @change="onParams" />
        </template>
        <!-- headers -->
        <template v-if="reqTab === 'headers'">
          <div class="inherited-box" data-testid="inherited-headers">
            <div class="hint"><b>{{ t('dbg.inherited') }}</b> · {{ t('dbg.inheritedHint') }}</div>
            <div v-if="!inherited.length && r.auth.type === 'none'" class="hint">{{ t('dbg.noInherited') }}</div>
            <div v-for="(h, i) in inherited" :key="i" class="row mono" style="font-size: 12px"><span class="kbd">{{ h.from }}</span><span>{{ h.key }}:</span><span class="muted">{{ h.value }}</span></div>
            <div v-if="r.auth.type !== 'none'" class="row mono" style="font-size: 12px"><span class="kbd">Auth</span><span>{{ r.auth.type === 'bearer' || r.auth.type === 'basic' ? 'Authorization' : r.auth.key || 'X-Api-Key' }}:</span><span class="muted">[{{ r.auth.type }}]</span></div>
          </div>
          <div><b>{{ t('dbg.custom') }}</b></div>
          <KvTable v-model="r.headers" key-placeholder="Header-Name" />
        </template>
        <!-- auth -->
        <template v-if="reqTab === 'auth'">
          <div class="form-grid" style="max-width: 560px">
            <label>{{ t('dbg.authType') }}</label>
            <select v-model="r.auth.type" class="input-tech" data-testid="auth-type"><option value="none">No Auth</option><option value="bearer">Bearer Token</option><option value="apikey">API Key</option><option value="basic">Basic Auth</option></select>
            <template v-if="r.auth.type === 'bearer'"><label>Token</label><input v-model="r.auth.token" class="input-tech mono" data-testid="auth-token" placeholder="{{token}}" /></template>
            <template v-if="r.auth.type === 'apikey'">
              <label>Key</label><input v-model="r.auth.key" class="input-tech mono" placeholder="X-Api-Key" />
              <label>Value</label><input v-model="r.auth.value" class="input-tech mono" />
              <label>{{ t('dbg.addTo') }}</label><select v-model="r.auth.location" class="input-tech"><option value="header">Header</option><option value="query">Query</option></select>
            </template>
            <template v-if="r.auth.type === 'basic'">
              <label>{{ t('dbg.username') }}</label><input v-model="r.auth.username" class="input-tech" />
              <label>{{ t('dbg.password') }}</label><input v-model="r.auth.password" class="input-tech" type="password" />
            </template>
          </div>
          <div class="hint">🔒 {{ t('dbg.authHint') }}</div>
        </template>
        <!-- body -->
        <template v-if="reqTab === 'body'">
          <div class="row wrap">
            <label v-for="m in ['none', 'form', 'urlencoded', 'raw', 'binary']" :key="m" class="row gap-s"><input type="radio" :value="m" v-model="r.body.mode" :data-testid="'body-' + m" />{{ m === 'form' ? 'form-data' : m === 'urlencoded' ? 'x-www-form-urlencoded' : m }}</label>
            <select v-if="r.body.mode === 'raw'" v-model="r.body.raw_type" class="input-tech" style="height: 26px"><option value="json">JSON</option><option value="xml">XML</option><option value="text">Text</option></select>
            <div class="grow"></div>
            <button v-if="r.body.mode === 'raw' && r.body.raw_type === 'json'" class="btn-secondary sm" data-testid="format-json" @click="formatJson">{{ t('dbg.formatJson') }}</button>
            <button v-if="r.body.mode === 'raw'" class="btn-ghost ai" data-testid="ai-body" @click="aiBody">✨ {{ t('dbg.aiBody') }}</button>
          </div>
          <div v-if="r.body.mode === 'raw'" class="code-editor"><textarea v-model="r.body.raw" class="code-textarea" data-testid="body-editor" spellcheck="false"></textarea></div>
          <template v-else-if="r.body.mode === 'form' || r.body.mode === 'urlencoded'">
            <KvTable v-model="r.body.form" />
            <div v-if="r.body.mode === 'form'" class="row wrap"><button v-for="(f, i) in r.body.form" :key="i" class="btn-ghost" @click="pickFormFile(i)">📎 {{ f.key || '#' + (i + 1) }}</button></div>
          </template>
          <template v-else-if="r.body.mode === 'binary'">
            <div class="row"><input v-model="r.body.binary_path" class="input-tech mono grow" placeholder="C:\\path\\file.bin" /><button class="btn-secondary" @click="pickBinary">{{ t('agent.chooseFile') }}</button></div>
          </template>
          <div v-else class="hint">{{ t('dbg.noBody') }}</div>
        </template>
        <!-- assertions -->
        <template v-if="reqTab === 'asserts'">
          <div v-for="(a, i) in r.assertions" :key="a.id || i" class="row" style="margin-bottom: 4px" data-testid="assert-row">
            <input type="checkbox" v-model="a.enabled" />
            <select v-model="a.kind" class="input-tech" style="width: 118px"><option v-for="k in kinds" :key="k" :value="k">{{ k }}</option></select>
            <input v-model="a.target" class="input-tech mono" style="width: 170px" :disabled="a.kind === 'status' || a.kind === 'body_contains' || a.kind === 'time_lt'" :placeholder="a.kind === 'header' ? 'Content-Type' : '$.data.id'" />
            <select v-model="a.op" class="input-tech" style="width: 104px"><option v-for="o in ops" :key="o" :value="o">{{ o }}</option></select>
            <input class="input-tech mono grow" :value="expText(a)" :disabled="a.op === 'exists' || a.op === 'not_exists'" @input="setExpected(a, ($event.target as HTMLInputElement).value, expType(a))" />
            <select class="input-tech" style="width: 84px" :value="expType(a)" @change="setExpected(a, expText(a), ($event.target as HTMLSelectElement).value)"><option>string</option><option>number</option><option>boolean</option><option>null</option><option>json</option></select>
            <button class="icon-btn" @click="r.assertions.splice(i, 1)">×</button>
          </div>
          <div class="row"><button class="btn-ghost" data-testid="add-assert" @click="addAssertion">＋ {{ t('common.add') }}</button><button class="btn-ghost ai" @click="aiAssertions">✨ {{ t('dbg.aiAsserts') }}</button></div>
          <div class="hint">{{ t('dbg.strictHint') }}</div>
        </template>
        <!-- extract -->
        <template v-if="reqTab === 'extract'">
          <div v-for="(x, i) in r.extract" :key="x.id || i" class="row" style="margin-bottom: 4px">
            <input type="checkbox" v-model="x.enabled" />
            <select v-model="x.kind" class="input-tech" style="width: 110px"><option value="jsonpath">JSONPath</option><option value="header">Header</option></select>
            <input v-model="x.source" class="input-tech mono grow" :placeholder="x.kind === 'header' ? 'X-Request-Id' : '$.data.accessToken'" />
            <span class="muted">→ &#123;&#123;</span><input v-model="x.var" class="input-tech mono" style="width: 120px" /><span class="muted">&#125;&#125;</span>
            <button class="icon-btn" @click="r.extract.splice(i, 1)">×</button>
          </div>
          <button class="btn-ghost" data-testid="add-extract" @click="addExtract">＋ {{ t('common.add') }}</button>
          <div class="hint">{{ t('dbg.extractHint') }}</div>
        </template>
      </div>
    </div>

    <!-- response -->
    <div class="split-half" data-testid="response-pane">
      <div class="underline-tabs">
        <div class="utab-list">
          <button class="utab" :class="{ active: resTab === 'body' }" data-testid="res-body" @click="resTab = 'body'">{{ t('dbg.resBody') }}</button>
          <button class="utab" :class="{ active: resTab === 'headers' }" data-testid="res-headers" @click="resTab = 'headers'">{{ t('dbg.resHeaders') }}<template v-if="result"> ({{ result.headers.length }})</template></button>
          <button class="utab" :class="{ active: resTab === 'asserts' }" data-testid="res-asserts" @click="resTab = 'asserts'">{{ t('dbg.resAsserts') }}<template v-if="result"> ({{ passedCount }}/{{ totalAsserts }} {{ passedCount === totalAsserts ? '✓' : '✕' }})</template></button>
          <button class="utab" :class="{ active: resTab === 'raw' }" data-testid="res-raw" @click="resTab = 'raw'">{{ t('dbg.resRaw') }}</button>
        </div>
        <div v-if="result" class="row" data-testid="res-meta">
          <StatusBadge :code="result.status" /><span class="mono sec">{{ fmtMs(result.dur_ms) }}</span><span class="mono muted">{{ fmtBytes(result.size) }}</span>
          <button class="btn-secondary sm" data-testid="to-mock" @click="emit('to-mock')">{{ t('dbg.toMock') }}</button>
        </div>
      </div>
      <div class="editor-panel" style="gap: 8px">
        <div v-if="sending" class="hint">{{ t('dbg.sending') }}…</div>
        <div v-else-if="!result" class="empty-state"><h3>{{ t('dbg.noResp') }}</h3><div>{{ t('dbg.noRespHint') }} <span class="kbd">Ctrl+Enter</span></div></div>
        <template v-else>
          <div v-if="result.error" class="ai-card" style="border-color: var(--st-err-fg)"><b class="err">{{ t('dbg.reqFailed') }}</b><div class="mono">{{ result.error }}</div></div>
          <template v-if="resTab === 'body'">
            <div class="row"><label class="row gap-s"><input type="radio" :value="true" v-model="pretty" />Pretty</label><label class="row gap-s"><input type="radio" :value="false" v-model="pretty" />Raw</label></div>
            <div class="code-editor"><pre class="code-pre" data-testid="res-body-pre" v-html="bodyHtml"></pre></div>
          </template>
          <table v-else-if="resTab === 'headers'" class="tech-table"><tbody><tr v-for="(h, i) in result.headers" :key="i"><td class="mono" style="width: 30%">{{ h[0] }}</td><td class="mono">{{ h[1] }}</td></tr></tbody></table>
          <template v-else-if="resTab === 'asserts'">
            <div v-if="!result.assertions.length" class="hint">{{ t('dbg.noAsserts') }}</div>
            <div v-for="a in result.assertions" :key="a.id + a.name" class="row wrap" style="align-items: flex-start" data-testid="assert-result">
              <span class="st-badge" :class="a.ok ? 'st-ok' : 'st-err'">{{ a.ok ? '✓' : '✕' }}</span>
              <div class="grow"><div>{{ a.name }}</div><div class="hint mono">{{ a.message }}</div><div v-if="explain[a.id + a.name]" class="ai-card" style="margin-top: 4px">{{ explain[a.id + a.name] }}</div></div>
              <button v-if="!a.ok" class="btn-ghost ai" @click="explainFail(a)">✨ {{ t('dbg.aiExplain') }}</button>
            </div>
            <div v-for="x in result.extracted" :key="x.var" class="hint">↳ {{ t('dbg.extracted', { v: x.var }) }}: {{ x.ok ? '✓' : '✕ ' + (x.message ?? '') }}</div>
          </template>
          <div v-else class="code-editor"><pre class="code-pre" data-testid="raw-request" v-html="esc2(result.raw_request)"></pre></div>
        </template>
      </div>
    </div>
  </div>
</template>
