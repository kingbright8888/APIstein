<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { useAgent, type SourceTab } from '../stores/agent'
import { useApp } from '../stores/app'
import { useWorkspace } from '../stores/workspace'
import { dispatch } from '../api/dispatch'
import { t } from '../i18n'
import { readFileDataUrl } from '../util'
import MethodBadge from '../components/MethodBadge.vue'
import ModalFrame from '../components/ModalFrame.vue'
import type { ApiOp } from '../api/types'

const ag = useAgent()
const app = useApp()
const ws = useWorkspace()
const snippetOp = ref<ApiOp | null>(null)
const imgInput = ref<HTMLInputElement>()
const exportMenu = ref(false)

onMounted(() => {
  const want = sessionStorage.getItem('agent.tab') as SourceTab | null
  if (want) {
    ag.tab = want
    ag.step = 1
    sessionStorage.removeItem('agent.tab')
  }
  const pending = sessionStorage.getItem('agent.scanPath')
  if (pending) {
    ag.tab = 'code'
    ag.pathInput = pending
    sessionStorage.removeItem('agent.scanPath')
    probe()
  }
})

const stepState = (n: number) => (ag.step === n ? 'active' : ag.step > n ? 'done' : '')

async function guarded<T>(fn: () => Promise<T>): Promise<T | undefined> {
  ag.busy = true
  try {
    return await fn()
  } catch (e: any) {
    app.toast(e.message, 'err')
  } finally {
    ag.busy = false
  }
}

// ---------- source: code ----------
async function pickDir() {
  const r = await dispatch('ai.pickCodeSource', { mode: 'dir' })
  if (r.paths?.[0]) {
    ag.pathInput = r.paths[0]
    await probe()
  }
}
async function probe() {
  const p = ag.pathInput.trim().replace(/^"|"$/g, '')
  if (!p) return
  await guarded(async () => {
    ag.preview = await dispatch('ai.scanPreview', { paths: [p] })
  })
}
async function confirmScan() {
  await guarded(async () => {
    const r = await dispatch('ai.scanCode', { paths: [ag.pathInput.trim().replace(/^"|"$/g, '')], confirmed: true })
    ag.skippedGateways = r.skipped_gateways ?? []
    ag.excludedCount = r.excluded_count ?? 0
    ag.framework = r.framework ?? ''
    ag.openapiDoc = r.openapi
    ag.load({ title: r.title, operations: r.operations, kind: 'code', notes: r.notes }, r.title)
    ag.preview = null
  })
}

// ---------- source: openapi ----------
async function pickOpenapi() {
  const r = await dispatch('app.pickFile', { exts: ['json', 'yaml', 'yml'], title: t('agent.pickSpec') })
  if (!r.path) return
  await guarded(async () => {
    const p = await dispatch('ai.parseDoc', { kind: 'openapi_file', content_or_path: r.path })
    ag.load(p, r.path)
  })
}
async function readSpecPath() {
  const p = ag.specPath.trim().replace(/^"|"$/g, '')
  if (!p) return
  await guarded(async () => {
    const r = await dispatch('ai.parseDoc', { kind: 'openapi_file', content_or_path: p })
    ag.load(r, p)
  })
}
async function fetchUrl() {
  if (!ag.urlInput.trim()) return
  await guarded(async () => {
    const p = await dispatch('ai.parseDoc', { kind: 'openapi_url', content_or_path: ag.urlInput.trim() })
    ag.load(p, ag.urlInput.trim())
  })
}
async function parsePasted(kind: string) {
  if (!ag.pasteInput.trim()) return
  await guarded(async () => {
    const p = await dispatch('ai.parseDoc', { kind, content_or_path: ag.pasteInput })
    ag.load(p, t('agent.pasted'))
  })
}
async function pickDoc() {
  const r = await dispatch('app.pickFile', { exts: ['md', 'txt', 'markdown'], title: t('agent.pickDoc') })
  if (!r.path) return
  await guarded(async () => {
    const p = await dispatch('ai.parseDoc', { kind: 'markdown', content_or_path: r.path })
    ag.load(p, r.path)
  })
}
async function pickPostman() {
  const r = await dispatch('app.pickFile', { exts: ['json'], title: t('agent.pickPostman') })
  if (!r.path) return
  await guarded(async () => {
    const p = await dispatch('ai.parseDoc', { kind: 'postman', content_or_path: r.path })
    ag.load(p, r.path)
  })
}
async function readPostmanPath() {
  const p = ag.postmanPath.trim().replace(/^"|"$/g, '')
  if (!p) return
  await guarded(async () => {
    ag.load(await dispatch('ai.parseDoc', { kind: 'postman', content_or_path: p }), p)
  })
}
async function readDocPath() {
  const p = ag.docPath.trim().replace(/^"|"$/g, '')
  if (!p) return
  await guarded(async () => {
    ag.load(await dispatch('ai.parseDoc', { kind: 'markdown', content_or_path: p }), p)
  })
}
async function onImage(ev: Event) {
  const f = (ev.target as HTMLInputElement).files?.[0]
  if (!f) return
  const data = await readFileDataUrl(f)
  await guarded(async () => {
    const p = await dispatch('ai.parseDoc', { kind: 'image', content_or_path: data })
    ag.load(p, f.name)
  })
  ;(ev.target as HTMLInputElement).value = ''
}
function parseAuto() {
  const txt = ag.pasteInput.trim()
  if (/^curl\b/i.test(txt)) return parsePasted('curl')
  if (txt.startsWith('{') || txt.startsWith('[') || txt.includes('openapi:') || txt.includes('swagger:')) {
    if (ag.tab === 'postman') return parsePasted('postman')
    return parsePasted('openapi_text')
  }
  return parsePasted('markdown')
}

// ---------- step 2 ----------
async function exportSpec(format: 'openapi_json' | 'markdown') {
  exportMenu.value = false
  const operations = ag.chosen.length ? ag.chosen : ag.ops
  const r = await dispatch('ai.exportSpec', { format, operations, title: ag.title })
  const saved = await dispatch('app.saveText', { filename: r.filename, content: r.content })
  if (saved.path) app.toast(t('agent.exported', { p: saved.path }))
}
async function buildDraft(useAi: boolean) {
  await guarded(async () => {
    let operations: ApiOp[] = ag.chosen
    if (useAi) {
      try {
        const r = await dispatch('ai.enhance', { operations, supplement: ag.supplement })
        operations = r.operations
        app.toast(t('agent.aiDone'))
      } catch (e: any) {
        app.toast(t('agent.aiFallback', { m: e.message }), 'err')
      }
    }
    await makeDraft(operations)
    ag.step = 3
  })
}
async function makeDraft(operations?: ApiOp[]) {
  ag.draft = await dispatch('ai.importApiBundle', {
    operations: operations ?? ag.chosen, title: ag.title, base_url: ag.baseUrl, origin: ag.origin,
    outputs: { apis: ag.outApis, mock: ag.outMock }, merge_mode: ag.mergeMode, auto_token_chain: ag.autoToken,
  })
}
async function changeMode(m: 'smart' | 'add_only' | 'new_folder') {
  ag.mergeMode = m
  await guarded(() => makeDraft())
}
async function toggleToken(v: boolean) {
  ag.autoToken = v
  await guarded(() => makeDraft())
}
async function apply() {
  await guarded(async () => {
    const r = await dispatch('collection.applyBundle', { bundle_id: ag.draft.id, confirmed: true, merge_mode: ag.mergeMode, auto_token_chain: ag.autoToken, start_mock: ag.outMock })
    ag.result = r
    await ws.refreshAll()
  })
}
const stateLabel = (s: string) => (s === 'new' ? t('agent.stateNew') : s === 'merge' ? t('agent.stateMerge') : t('agent.stateSame'))
const created = computed(() => ag.result?.summary?.created ?? 0)
function openFirst() {
  const id = ag.result?.created?.[0] ?? ag.result?.merged?.[0]
  if (id) app.openRequest(id)
}
function openMock() {
  app.go({ view: 'mock', serviceId: ag.result?.service_id })
}
</script>

<template>
  <div class="workbench" data-testid="agent-view" style="flex: 1">
    <div class="wizard-header">
      <div class="stepper">
        <button class="step-item" :class="stepState(1)" data-testid="step-1" @click="ag.step = 1"><span class="step-num">{{ ag.step > 1 ? '✓' : 1 }}</span>{{ t('agent.step1') }}</button>
        <span class="muted">—</span>
        <button class="step-item" :class="stepState(2)" data-testid="step-2" :disabled="!ag.ops.length" @click="ag.ops.length && (ag.step = 2)"><span class="step-num">{{ ag.step > 2 ? '✓' : 2 }}</span>{{ t('agent.step2') }}<template v-if="ag.ops.length"> ({{ ag.chosen.length }})</template></button>
        <span class="muted">—</span>
        <button class="step-item" :class="stepState(3)" data-testid="step-3" :disabled="!ag.draft" @click="ag.draft && (ag.step = 3)"><span class="step-num">3</span>{{ t('agent.step3') }}</button>
      </div>
      <span class="hint">{{ ag.sourceLabel ? ag.sourceLabel : t('agent.multiSource') }}</span>
    </div>

    <!-- STEP 1 -->
    <div v-if="ag.step === 1" class="dash-scroll" style="align-items: center">
      <div class="card" :class="{ 'drop-hot': app.dragging }" data-testid="import-card" style="width: 760px; max-width: 100%; margin-top: 4vh">
        <h4 style="font-size: 15px">{{ t('agent.headline') }}</h4>
        <div class="hint" data-testid="drop-hint">{{ t('agent.dropHint') }}</div>
        <div class="seg-switch" style="align-self: flex-start">
          <button class="seg-btn" :class="{ active: ag.tab === 'code' }" data-testid="tab-code" @click="ag.tab = 'code'">{{ t('agent.tabCode') }}</button>
          <button class="seg-btn" :class="{ active: ag.tab === 'openapi' }" data-testid="tab-openapi" @click="ag.tab = 'openapi'">{{ t('agent.tabOpenapi') }}</button>
          <button class="seg-btn" :class="{ active: ag.tab === 'doc' }" data-testid="tab-doc" @click="ag.tab = 'doc'">{{ t('agent.tabDoc') }}</button>
          <button class="seg-btn" :class="{ active: ag.tab === 'postman' }" data-testid="tab-postman" @click="ag.tab = 'postman'">{{ t('agent.tabPostman') }}</button>
        </div>

        <template v-if="ag.tab === 'code'">
          <div class="hint">{{ t('agent.codeHint') }}</div>
          <div class="row"><input v-model="ag.pathInput" class="input-tech mono grow" data-testid="scan-path" placeholder="E:\\workspace\\order-server" @keyup.enter="probe" /><button class="btn-secondary" data-testid="scan-probe" :disabled="ag.busy" @click="probe">{{ t('agent.probe') }}</button><button class="btn-secondary" @click="pickDir">{{ t('agent.pickDir') }}</button></div>
          <div v-if="ag.preview" class="ai-card" data-testid="scan-confirm">
            <div style="font-weight: 700; color: var(--accent-ai)">🛡 {{ t('agent.confirmTitle') }}</div>
            <div>{{ t('agent.framework') }}: <b>{{ ag.preview.framework }}</b> <span class="muted">({{ ag.preview.controller_files }} {{ t('agent.controllers') }} · {{ ag.preview.modules?.length ?? 0 }} {{ t('agent.modules') }})</span></div>
            <div>🚫 {{ t('agent.skipGateway') }}: <b>{{ (ag.preview.skipped_gateways || []).join(', ') || '—' }}</b></div>
            <div>🔒 {{ t('agent.maskSensitive') }}: <span class="mono">{{ (ag.preview.sensitive_patterns || []).join(', ') }}</span></div>
            <div class="hint">{{ t('agent.zeroWrite') }}</div>
            <div class="row" style="justify-content: flex-end"><button class="btn-secondary" @click="ag.preview = null">{{ t('common.cancel') }}</button><button class="btn-primary" data-testid="scan-confirm-btn" :disabled="ag.busy" @click="confirmScan">{{ t('agent.confirmScan') }} →</button></div>
          </div>
        </template>

        <template v-if="ag.tab === 'openapi'">
          <div class="drop-zone-clean"><div><b>{{ t('agent.localSpec') }}</b><div class="hint">{{ t('agent.localSpecHint') }}</div></div><button class="btn-primary" data-testid="pick-openapi" :disabled="ag.busy" @click="pickOpenapi">{{ t('agent.chooseFile') }}</button></div>
          <div class="row"><input v-model="ag.specPath" class="input-tech mono grow" data-testid="spec-path" placeholder="E:\\specs\\orders.openapi.json" @keyup.enter="readSpecPath" /><button class="btn-secondary" data-testid="spec-read" :disabled="ag.busy" @click="readSpecPath">{{ t('agent.readPath') }}</button></div>
          <div class="row"><input v-model="ag.urlInput" class="input-tech mono grow" data-testid="spec-url" placeholder="https://host/v3/api-docs" /><button class="btn-secondary" data-testid="spec-fetch" :disabled="ag.busy" @click="fetchUrl">{{ t('agent.fetchSpec') }}</button></div>
          <div class="hint">{{ t('agent.urlHint') }}</div>
          <textarea v-model="ag.pasteInput" class="input-tech mono" rows="5" data-testid="spec-paste" :placeholder="t('agent.pasteSpec')"></textarea>
          <div class="row" style="justify-content: flex-end"><button class="btn-secondary" :disabled="ag.busy || !ag.pasteInput.trim()" @click="parsePasted('openapi_text')">{{ t('agent.parsePasted') }}</button></div>
        </template>

        <template v-if="ag.tab === 'doc'">
          <div class="hint">{{ t('agent.docHint') }}</div>
          <textarea v-model="ag.pasteInput" class="input-tech mono" rows="8" data-testid="doc-paste" :placeholder="t('agent.docPlaceholder')"></textarea>
          <div class="row"><input v-model="ag.docPath" class="input-tech mono grow" data-testid="doc-path" placeholder="E:\\docs\\orders-api.md" @keyup.enter="readDocPath" /><button class="btn-secondary" data-testid="doc-read" :disabled="ag.busy" @click="readDocPath">{{ t('agent.readPath') }}</button></div>`n          <div class="row wrap"><button class="btn-primary" data-testid="doc-parse" :disabled="ag.busy || !ag.pasteInput.trim()" @click="parsePasted('markdown')">{{ t('agent.parseDoc') }}</button><button class="btn-secondary" @click="pickDoc">{{ t('agent.chooseDoc') }}</button><button class="btn-ghost ai" @click="imgInput?.click()">📷 {{ t('agent.uploadShot') }}</button><input ref="imgInput" type="file" accept="image/*" style="display: none" @change="onImage" /></div>
        </template>

        <template v-if="ag.tab === 'postman'">
          <div class="hint">{{ t('agent.postmanHint') }}</div>
          <div class="row"><input v-model="ag.postmanPath" class="input-tech mono grow" data-testid="postman-path" placeholder="E:\\exports\\orders.postman_collection.json" @keyup.enter="readPostmanPath" /><button class="btn-secondary" data-testid="postman-read" :disabled="ag.busy" @click="readPostmanPath">{{ t('agent.readPath') }}</button></div>`n          <textarea v-model="ag.pasteInput" class="input-tech mono" rows="7" data-testid="postman-paste" placeholder="curl -X POST 'http://127.0.0.1:4321/api/orders' -H 'Content-Type: application/json' -d '{...}'"></textarea>
          <div class="row wrap"><button class="btn-primary" data-testid="postman-parse" :disabled="ag.busy || !ag.pasteInput.trim()" @click="parseAuto">{{ t('agent.parsePasted') }}</button><button class="btn-secondary" @click="pickPostman">{{ t('agent.choosePostman') }}</button></div>
        </template>
        <div v-if="ag.busy" class="hint">{{ t('common.working') }}…</div>
      </div>
    </div>

    <!-- STEP 2 -->
    <template v-else-if="ag.step === 2">
      <div class="step2-body">
        <div class="module-rail">
          <button class="mod-btn" :class="{ active: !ag.moduleFilter }" @click="ag.moduleFilter = ''"><span>{{ t('agent.allApis') }}</span><span class="count-pill">{{ ag.ops.length }}</span></button>
          <button v-for="m in ag.modules" :key="m.name" class="mod-btn" :class="{ active: ag.moduleFilter === m.name }" @click="ag.moduleFilter = m.name"><span class="ellipsis">{{ m.name }}</span><span class="count-pill">{{ m.n }}</span></button>
          <template v-if="ag.skippedGateways.length">
            <div class="hint" style="margin-top: 14px">{{ t('agent.excluded') }}</div>
            <div class="mono" style="font-size: 11.5px">{{ ag.skippedGateways.join(', ') }}</div>
          </template>
          <div v-if="ag.notes.length" class="hint" style="margin-top: 10px">{{ ag.notes.join(' · ') }}</div>
        </div>
        <div class="grow" style="display: flex; flex-direction: column; min-width: 0">
          <div class="row" style="padding: 10px 16px; border-bottom: 1px solid var(--border-hairline)">
            <input v-model="ag.search" class="input-tech grow" data-testid="op-search" :placeholder="t('agent.searchOps')" />
            <select v-model="ag.methodFilter" class="input-tech"><option value="">{{ t('agent.allMethods') }}</option><option v-for="m in ['GET', 'POST', 'PUT', 'PATCH', 'DELETE']" :key="m">{{ m }}</option></select>
            <button class="btn-secondary sm" data-testid="op-all" @click="ag.selectAllVisible()">{{ t('agent.selectAll') }}</button>
            <button class="btn-secondary sm" @click="ag.clearSelection()">{{ t('agent.clear') }}</button>
            <span style="position: relative"><button class="btn-secondary sm" data-testid="export-menu" @click="exportMenu = !exportMenu">{{ t('agent.export') }} ▾</button>
              <div v-if="exportMenu" class="popover" style="position: absolute; right: 0; top: 30px">
                <button class="pop-item" data-testid="export-openapi" @click="exportSpec('openapi_json')"><span>OpenAPI 3.0.3</span><span class="kbd">.openapi.json</span></button>
                <button class="pop-item" data-testid="export-md" @click="exportSpec('markdown')"><span>{{ t('agent.exportMd') }}</span><span class="kbd">.md</span></button>
              </div></span>
          </div>
          <div style="flex: 1; overflow-y: auto">
            <div v-for="o in ag.visible" :key="ag.key(o)" class="op-row" data-testid="op-row" @click="ag.toggle(o)">
              <input type="checkbox" :checked="ag.selected.has(ag.key(o))" data-testid="op-check" @click.stop @change="ag.toggle(o)" />
              <div class="grow" style="display: flex; flex-direction: column; gap: 3px; min-width: 0">
                <div class="row"><b class="ellipsis">{{ o.name }}</b><span v-if="o.doc_source" class="kbd">{{ o.doc_source }}</span><span v-if="o.confidence < 0.7" class="st-badge st-warn" style="font-size: 10px">{{ t('agent.inferred') }}</span></div>
                <div class="sec" style="font-size: 12px">{{ o.summary }}</div>
                <div class="row muted" style="font-size: 11.5px"><MethodBadge :method="o.method" /><span class="mono">{{ o.path }}</span><span v-if="o.source_ref">· {{ o.source_ref }}</span></div>
              </div>
              <button class="btn-ghost" @click.stop="snippetOp = o">{{ t('agent.viewSource') }}</button>
            </div>
            <div v-if="!ag.visible.length" class="hint" style="padding: 24px; text-align: center">{{ t('agent.noMatch') }}</div>
          </div>
        </div>
      </div>
      <div class="wizard-dock">
        <div class="dock-row">
          <b data-testid="chosen-count">{{ t('agent.chosen', { n: ag.chosen.length }) }}</b>
          <label class="out-check-pill" :class="{ checked: ag.outApis }"><input v-model="ag.outApis" type="checkbox" data-testid="out-apis" /> {{ t('agent.outApis') }}</label>
          <label class="out-check-pill" :class="{ checked: ag.outMock }"><input v-model="ag.outMock" type="checkbox" data-testid="out-mock" /> {{ t('agent.outMock') }}</label>
          <input v-model="ag.supplement" class="input-tech grow" :placeholder="t('agent.supplement')" />
          <button class="btn-secondary" data-testid="build-offline" :disabled="ag.busy || !ag.chosen.length || (!ag.outApis && !ag.outMock)" @click="buildDraft(false)">{{ t('agent.offline') }}</button>
          <button class="btn-ghost ai" data-testid="build-ai" :disabled="ag.busy || !ag.chosen.length" @click="buildDraft(true)">✨ {{ t('agent.aiGen') }}</button>
        </div>
      </div>
    </template>

    <!-- STEP 3 -->
    <template v-else>
      <div v-if="ag.result" class="dash-scroll" style="align-items: center" data-testid="apply-result">
        <div class="card" style="width: 640px; max-width: 100%">
          <h4 style="font-size: 15px" class="ok">✓ {{ t('agent.applied') }}</h4>
          <div>{{ t('agent.appliedSummary', { c: ag.result.summary.created, m: ag.result.summary.merged, s: ag.result.summary.skipped }) }}</div>
          <div v-if="ag.result.mock?.running" class="row"><span class="srv-dot on"></span><b data-testid="mock-started">{{ t('agent.mockStarted', { p: ag.result.mock.port }) }}</b></div>
          <div class="row"><button class="btn-primary" data-testid="open-first" @click="openFirst">{{ t('agent.openApi') }}</button><button v-if="ag.result.service_id" class="btn-secondary" @click="openMock">{{ t('agent.openMock') }}</button><button class="btn-ghost" @click="ag.reset()">{{ t('agent.again') }}</button></div>
        </div>
      </div>
      <template v-else-if="ag.draft">
        <div class="view-header">
          <div class="view-header-row">
            <b>{{ t('agent.reviewTitle', { a: ag.draft.summary.total, m: ag.outMock ? ag.draft.summary.total : 0 }) }}</b>
            <span class="count-pill" data-testid="sum-new">🆕 {{ ag.draft.summary.new }}</span><span class="count-pill" data-testid="sum-merge">🔄 {{ ag.draft.summary.merge }}</span><span class="count-pill">✓ {{ ag.draft.summary.unchanged }}</span>
            <div class="grow"></div>
            <span class="hint">{{ t('agent.mergeStrategy') }}</span>
            <div class="seg-switch">
              <button class="seg-btn" :class="{ active: ag.mergeMode === 'smart' }" data-testid="merge-smart" @click="changeMode('smart')">{{ t('agent.mergeSmart') }}</button>
              <button class="seg-btn" :class="{ active: ag.mergeMode === 'add_only' }" data-testid="merge-add" @click="changeMode('add_only')">{{ t('agent.mergeAdd') }}</button>
              <button class="seg-btn" :class="{ active: ag.mergeMode === 'new_folder' }" data-testid="merge-new" @click="changeMode('new_folder')">{{ t('agent.mergeNew') }}</button>
            </div>
            <button class="btn-secondary" @click="ag.step = 2">← {{ t('agent.reselect') }}</button>
            <button class="btn-primary" data-testid="apply-bundle" :disabled="ag.busy" @click="apply">{{ t('agent.confirmWrite') }} →</button>
          </div>
          <div v-if="ag.draft.login_hint?.token_path" class="ai-card" data-testid="login-hint">
            <label class="row"><input type="checkbox" :checked="ag.autoToken" data-testid="auto-token" @change="toggleToken(($event.target as HTMLInputElement).checked)" /> 🔗 {{ t('agent.loginHint', { n: ag.draft.login_hint.name, p: ag.draft.login_hint.token_path }) }}</label>
          </div>
        </div>
        <div class="dash-scroll">
          <div v-for="it in ag.draft.items" :key="it.op_key" class="diff-card" :class="{ 'is-new': it.state === 'new', 'is-same': it.state === 'unchanged' }" data-testid="diff-card">
            <div class="row">
              <span class="st-badge" :class="it.state === 'new' ? 'st-ok' : it.state === 'merge' ? 'st-warn' : ''" :data-state="it.state">{{ it.state === 'new' ? '🆕' : it.state === 'merge' ? '🔄' : '✓' }} {{ stateLabel(it.state) }}</span>
              <MethodBadge :method="it.op.method" /><b>{{ it.op.name }}</b><span class="mono muted">{{ it.op.path }}</span>
              <div class="grow"></div>
              <span v-if="!it.request || it.request === null" class="hint"></span><span v-else class="kbd">{{ t('agent.tagApi') }}</span><span v-if="it.mock_route" class="kbd">{{ t('agent.tagMock') }}</span>
            </div>
            <div class="hint">{{ it.state === 'merge' ? t('agent.mergeNote', { c: (it.changes || []).join(', ') }) : t('agent.newNote') }}</div>
          </div>
        </div>
      </template>
    </template>

    <ModalFrame v-if="snippetOp" :title="t('agent.srcTitle')" width="700px" @close="snippetOp = null">
      <div class="row"><MethodBadge :method="snippetOp.method" /><b>{{ snippetOp.name }}</b><span class="mono muted">{{ snippetOp.path }}</span></div>
      <div class="hint">{{ snippetOp.source_ref }} · {{ snippetOp.doc_source }}</div>
      <div v-if="snippetOp.snippet"><b>{{ t('agent.snippet') }}</b><pre class="code-editor code-pre" style="padding: 10px">{{ snippetOp.snippet }}</pre></div>
      <div v-if="snippetOp.dto_source"><b>{{ t('agent.dto') }}</b><pre class="code-editor code-pre" style="padding: 10px">{{ snippetOp.dto_source }}</pre></div>
      <div v-if="snippetOp.inferred_req_fields.length"><b>{{ t('agent.fields') }}</b><div class="mono">{{ snippetOp.inferred_req_fields.join(', ') }}</div></div>
      <div v-if="snippetOp.body?.example"><b>{{ t('agent.bodyExample') }}</b><pre class="code-editor code-pre" style="padding: 10px">{{ JSON.stringify(snippetOp.body.example, null, 2) }}</pre></div>
    </ModalFrame>
  </div>
</template>
