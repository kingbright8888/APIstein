<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { dispatch } from '../../api/dispatch'
import { useApp } from '../../stores/app'
import { t } from '../../i18n'
import { clone } from '../../api/types'
const app = useApp()
const models = ref<any[]>([])
const presets = ref<any[]>([])
const cur = ref<any | null>(null)
const test = ref<{ ok: boolean; text: string } | null>(null)
async function load() { const r = await dispatch('settings.models'); models.value = r.models; presets.value = r.presets; if (!cur.value && models.value.length) cur.value = clone(models.value[0]) }
onMounted(load)
function blank(p?: any) { return { id: '', name: p?.name ?? 'New model', provider: p?.provider ?? 'openai', base_url: p?.base_url ?? '', model: p?.model ?? '', api_key: '', use_keychain: true, temperature: 0.2, max_tokens: 4096, vision: p?.vision ?? false, has_key: false, is_default: false } }
function add() { cur.value = blank(); test.value = null }
function preset(p: any) { const id = cur.value?.id ?? ''; cur.value = { ...(cur.value ?? blank()), ...blank(p), id, api_key: cur.value?.api_key ?? '' }; test.value = null }
async function save() {
  if (!cur.value) return
  try { const r = await dispatch('settings.saveModel', { model: cur.value }); await load(); cur.value = clone(models.value.find((m) => m.id === r.id)); app.toast(t('mock.saved')) } catch (e: any) { app.toast(e.message, 'err') }
}
async function makeDefault() { await dispatch('settings.setDefaultModel', { id: cur.value.id }); await load() }
async function remove() { if (!cur.value?.id || !confirm(t('set.ai.confirmDelete'))) return; await dispatch('settings.deleteModel', { id: cur.value.id }); cur.value = null; await load(); cur.value = models.value[0] ? clone(models.value[0]) : null }
async function check() {
  if (!cur.value?.id) { app.toast(t('set.ai.saveFirst'), 'err'); return }
  test.value = null
  try { const r = await dispatch('settings.testModel', { id: cur.value.id }); test.value = { ok: true, text: t('set.ai.testOk', { ms: r.latency_ms, r: r.reply }) } } catch (e: any) { test.value = { ok: false, text: e.message } }
}
</script>
<template>
  <div class="settings-split" data-testid="set-ai">
    <div class="card"><div class="row"><h4 class="grow">{{ t('set.ai.models') }}</h4><button class="btn-secondary sm" data-testid="model-add" @click="add">＋ {{ t('common.add') }}</button></div>
      <div v-for="m in models" :key="m.id" class="model-list-item" :class="{ active: cur?.id === m.id }" data-testid="model-item" @click="cur = clone(m); test = null"><div class="row"><b class="grow ellipsis">{{ m.name }}</b><span v-if="m.is_default" class="st-badge st-ok">{{ t('set.ai.default') }}</span></div><div class="hint mono">{{ m.model }} · {{ m.has_key ? '🔑' : t('set.ai.noKey') }}</div></div>
      <div v-if="!models.length" class="hint">{{ t('set.ai.none') }}</div></div>
    <div class="card" v-if="cur">
      <div class="row wrap"><span class="hint">{{ t('set.ai.presets') }}</span><button v-for="p in presets" :key="p.key" class="preset-chip" :data-testid="'preset-' + p.key" @click="preset(p)">{{ p.name }}</button></div>
      <div class="form-grid">
        <label>{{ t('common.name') }}</label><input v-model="cur.name" class="input-tech" data-testid="model-name" />
        <label>{{ t('set.ai.provider') }}</label><select v-model="cur.provider" class="input-tech"><option value="openai">OpenAI-compatible</option><option value="anthropic">Anthropic</option></select>
        <label>Base URL</label><input v-model="cur.base_url" class="input-tech mono" data-testid="model-url" />
        <label>Model</label><input v-model="cur.model" class="input-tech mono" data-testid="model-model" />
        <label>API Key</label><div class="row"><input v-model="cur.api_key" type="password" class="input-tech mono grow" data-testid="model-key" autocomplete="off" /><label class="row gap-s"><input v-model="cur.use_keychain" type="checkbox" />{{ t('set.ai.keychain') }}</label></div>
        <label>Temperature</label><input v-model.number="cur.temperature" class="input-tech mono" type="number" step="0.1" min="0" max="2" />
        <label>Max Tokens</label><input v-model.number="cur.max_tokens" class="input-tech mono" type="number" min="16" />
        <label>Vision</label><label class="switch"><input v-model="cur.vision" type="checkbox" /><span class="slider"></span></label>
      </div>
      <div class="hint">🔒 {{ t('set.ai.keyHint') }}</div>
      <div class="row"><button class="btn-primary" data-testid="model-save" @click="save">{{ t('common.save') }}</button><button class="btn-secondary" data-testid="model-test" @click="check">{{ t('set.ai.test') }}</button><button v-if="cur.id && !cur.is_default" class="btn-secondary" @click="makeDefault">{{ t('set.ai.makeDefault') }}</button><div class="grow"></div><button v-if="cur.id" class="btn-ghost" @click="remove">🗑 {{ t('common.delete') }}</button></div>
      <div v-if="test" :class="test.ok ? 'ok' : 'err'" data-testid="model-test-result" class="mono">{{ test.ok ? '✓' : '✕' }} {{ test.text }}</div>
    </div>
    <div v-else class="card"><div class="hint">{{ t('set.ai.pickOrAdd') }}</div></div>
  </div>
</template>