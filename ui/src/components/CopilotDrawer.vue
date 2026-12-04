<script setup lang="ts">
import { computed, nextTick, onMounted, ref, watch } from 'vue'
import { dispatch } from '../api/dispatch'
import { useApp } from '../stores/app'
import { useWorkspace } from '../stores/workspace'
import { useRuntime } from '../stores/runtime'
import { useCopilot, type Msg } from '../stores/copilot'
import { useAgent } from '../stores/agent'
import { t } from '../i18n'
const app = useApp()
const ws = useWorkspace()
const rt = useRuntime()
const cp = useCopilot()
const ag = useAgent()
const box = ref<HTMLElement>()
const modelLabel = ref('')
async function loadModel() {
  try { const r = await dispatch('settings.models'); const m = r.models.find((x: any) => x.is_default) ?? r.models[0]; modelLabel.value = m ? m.name : '' } catch { modelLabel.value = '' }
}
onMounted(() => { loadModel(); if (!cp.messages.length) cp.messages.push({ role: 'ai', text: t('ai.welcome'), source: 'local' }); scroll() })
watch(() => cp.messages.length, scroll)
function scroll() { nextTick(() => { if (box.value) box.value.scrollTop = box.value.scrollHeight }) }
const ctxLabel = computed(() => (app.nav.view === 'apis' && app.nav.reqId ? ws.requestById(app.nav.reqId)?.name ?? '' : app.nav.view === 'mock' && app.nav.routeId ? ws.routeById(app.nav.routeId)?.route.name ?? '' : ''))
const chips = [['ai.chipAssert', '帮我补断言'], ['ai.chipBody', '造测试报文'], ['ai.chipMock', 'mock 缺少 customerId 时返回 400'], ['ai.chipStress', '压测瓶颈诊断']] as const
function context() {
  const reqId = app.nav.view === 'apis' ? app.nav.reqId : undefined
  return { view: app.nav.view, request_id: reqId, route_id: app.nav.view === 'mock' ? app.nav.routeId : undefined, last_result: reqId ? rt.responses[reqId] : undefined }
}
async function send(text?: string) {
  const msg = (text ?? cp.draft).trim()
  if (!msg && !cp.pendingImages.length) return
  cp.messages.push({ role: 'user', text: msg, image: cp.pendingImages[0] })
  cp.draft = ''
  cp.busy = true
  try {
    const images = [...cp.pendingImages]
    cp.pendingImages = []
    const r = await dispatch('ai.chat', { message: msg || t('ai.imagePrompt'), context: context(), images })
    const m: Msg = { role: 'ai', text: r.reply, source: r.source }
    if (r.scan_card) m.scan_card = { ...r.scan_card, state: 'pending' }
    if (r.changes?.length) m.changes = r.changes.map((c: any) => ({ ...c, state: 'pending' }))
    cp.messages.push(m)
    loadModel()
  } catch (e: any) { cp.messages.push({ role: 'ai', text: e.message, source: 'error' }) } finally { cp.busy = false }
}
async function confirmScan(m: Msg) {
  if (!m.scan_card) return
  try {
    const r = await dispatch('ai.scanCode', { paths: m.scan_card.paths, confirmed: true })
    ag.pathInput = m.scan_card.paths[0]
    ag.skippedGateways = r.skipped_gateways ?? []
    ag.excludedCount = r.excluded_count ?? 0
    ag.openapiDoc = r.openapi
    ag.load({ title: r.title, operations: r.operations, kind: 'code', notes: r.notes }, r.title)
    m.scan_card.state = 'done'
    app.go({ view: 'agent' })
    app.toast(t('ai.scanDone', { n: r.operations.length }))
  } catch (e: any) { app.toast(e.message, 'err') }
}
async function apply(c: NonNullable<Msg['changes']>[number]) {
  try {
    await dispatch('ai.applyChange', { change: c.change, confirmed: true })
    c.state = 'applied'
    await Promise.all([ws.loadCollection(), ws.loadMock()])
    app.toast(t('ai.applied'))
  } catch (e: any) { app.toast(e.message, 'err') }
}
async function clearSession() {
  try {
    const r = await dispatch('ai.clearSession')
    cp.resetConversation()
    app.toast(t('ai.sessionCleared', { r: r.cleared_rounds, m: r.cleared_memories }))
  } catch (e: any) { app.toast(e.message, 'err') }
}
function key(e: KeyboardEvent) { if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); send() } }
</script>
<template>
  <aside class="ai-drawer" data-testid="copilot">
    <div class="ai-head"><div class="row" style="color: var(--accent-ai); font-weight: 700">✨ {{ t('top.ai') }} <span class="hint">{{ ctxLabel }}</span></div><span class="grow"></span><button class="btn-ghost sm" data-testid="ai-clear-session" :title="t('ai.clearSessionTip')" :disabled="cp.busy" @click="clearSession">{{ t('ai.clearSession') }}</button><button class="icon-btn" @click="app.aiOpen = false">✕</button></div>
    <div ref="box" class="ai-messages" data-testid="ai-messages">
      <div v-for="(m, i) in cp.messages" :key="i" class="msg" :class="m.role === 'user' ? 'msg-user' : 'msg-ai'" data-testid="ai-msg">
        <img v-if="m.image" :src="m.image" style="max-width: 100%; border-radius: 6px; margin-bottom: 6px" />
        {{ m.text }}
        <div v-if="m.role === 'ai' && m.source" class="hint" style="margin-top: 4px">{{ m.source === 'model' ? t('ai.fromModel') : m.source === 'error' ? '' : t('ai.fromLocal') }}</div>
        <div v-if="m.scan_card" class="ai-card" style="margin-top: 8px" data-testid="chat-scan-card">
          <b style="color: var(--accent-ai)">🛡 {{ t('agent.confirmTitle') }}</b>
          <div class="mono" style="font-size: 11px; word-break: break-all">{{ m.scan_card.paths[0] }}</div>
          <div>{{ m.scan_card.preview.framework }} · {{ m.scan_card.preview.controller_files }} {{ t('agent.controllers') }}</div>
          <div>🚫 {{ (m.scan_card.preview.skipped_gateways || []).join(', ') || '—' }}</div>
          <div class="hint">{{ t('agent.zeroWrite') }} · {{ t('ai.noRead') }}</div>
          <div v-if="m.scan_card.state === 'pending'" class="row" style="justify-content: flex-end"><button class="btn-secondary sm" @click="m.scan_card.state = 'cancelled'">{{ t('common.cancel') }}</button><button class="btn-primary sm" data-testid="chat-scan-confirm" @click="confirmScan(m)">{{ t('agent.confirmScan') }}</button></div>
          <div v-else class="hint">{{ m.scan_card.state === 'done' ? '✓ ' + t('ai.scanned') : t('ai.cancelled') }}</div>
        </div>
        <div v-for="(c, j) in m.changes ?? []" :key="j" class="ai-card" style="margin-top: 8px" data-testid="diff-change">
          <b>{{ c.diff.title }}</b>
          <div v-if="c.diff.before" class="mono" style="font-size: 11px; color: var(--st-err-fg); white-space: pre-wrap; max-height: 90px; overflow: auto">− {{ c.diff.before }}</div>
          <div class="mono" style="font-size: 11px; color: var(--st-ok-fg); white-space: pre-wrap; max-height: 130px; overflow: auto">+ {{ c.diff.after }}</div>
          <div class="hint">{{ t('ai.schemaOk') }}</div>
          <div v-if="c.state === 'pending'" class="row" style="justify-content: flex-end"><button class="btn-secondary sm" @click="c.state = 'rejected'">{{ t('ai.reject') }}</button><button class="btn-primary sm" data-testid="apply-change" @click="apply(c)">{{ t('ai.apply') }}</button></div>
          <div v-else class="hint">{{ c.state === 'applied' ? '✓ ' + t('ai.applied') : t('ai.cancelled') }}</div>
        </div>
      </div>
      <div v-if="cp.busy" class="hint">…</div>
    </div>
    <div style="padding: 10px 12px 0" class="row wrap"><button v-for="c in chips" :key="c[0]" class="chip" @click="send(c[1])">{{ t(c[0]) }}</button></div>
    <div style="padding: 12px; border-top: 1px solid var(--border-hairline); display: flex; flex-direction: column; gap: 8px; margin-top: 8px">
      <div v-if="cp.pendingImages.length" class="row"><img :src="cp.pendingImages[0]" style="height: 40px; border-radius: 4px" /><button class="btn-ghost" @click="cp.pendingImages = []">✕</button></div>
      <textarea v-model="cp.draft" class="input-tech" style="height: 64px; resize: none" data-testid="ai-input" :placeholder="t('ai.placeholder')" @keydown="key"></textarea>
      <div class="row"><span class="hint grow" data-testid="ai-model-status">{{ modelLabel ? modelLabel + ' · ' + t('ai.memoryOn') : t('ai.noModel') }}</span><button class="btn-primary sm" data-testid="ai-send" :disabled="cp.busy" @click="send()">{{ t('ai.send') }}</button></div>
    </div>
  </aside>
</template>