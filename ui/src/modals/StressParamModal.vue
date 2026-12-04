<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { dispatch } from '../api/dispatch'
import { useApp } from '../stores/app'
import { useWorkspace } from '../stores/workspace'
import { t } from '../i18n'
import { copy } from '../util'
import ModalFrame from '../components/ModalFrame.vue'
const props = defineProps<{ param: Record<string, any> }>()
const emit = defineEmits<{ (e: 'close'): void }>()
const app = useApp()
const ws = useWorkspace()
const p = props.param
if (!p.pre_auth_hook) p.pre_auth_hook = { enabled: false, login_request_id: '', extract_jsonpath: '$.data.accessToken', max_warmup_concurrency: 10 }
const preview = ref<{ columns: string[]; rows: Record<string, string>[]; meta: any } | null>(null)
const pathInput = ref('')
const pool = ref<{ ready: number; failed: number } | null>(null)
const busy = ref(false)
const VARS = ['{{$uuid}}', '{{$timestamp}}', '{{$seq}}', '{{$vu}}', '{{$iter}}', '{{$randomPhone}}', '{{$randomInt(1,100)}}']
const MODES = ['sequential_loop', 'per_vu', 'random', 'unique_once']
const ds = computed(() => ws.datasets.find((d) => d.id === p.dataset_id))
async function loadPreview() {
  preview.value = null
  if (!p.dataset_id) return
  preview.value = await dispatch('dataset.preview', { dataset_id: p.dataset_id })
}
onMounted(async () => { await ws.loadDatasets(); await loadPreview() })
async function importPath(path: string) {
  if (!path) return
  busy.value = true
  try {
    const r = await dispatch('dataset.import', { file_path: path })
    await ws.loadDatasets(); await ws.loadStatus()
    p.dataset_id = r.id
    await loadPreview()
    app.toast(t('ds.imported', { n: r.row_count, m: r.storage_mode === 'managed' ? t('ds.managed') : t('ds.streamRef') }))
  } catch (e: any) { app.toast(e.message, 'err') } finally { busy.value = false }
}
async function pickImport() {
  const r = await dispatch('app.pickFile', { exts: ['csv', 'json', 'jsonl'], title: t('ds.pick') })
  if (r.path) await importPath(r.path)
}
async function template() {
  const r = await dispatch('dataset.exportTemplate', { kind: 'stress_csv' })
  const s = await dispatch('app.saveText', { filename: r.filename, content: r.content })
  if (s.path) app.toast(t('agent.exported', { p: s.path }))
}
async function generate() {
  busy.value = true
  try {
    const r = await dispatch('ai.generateDataset', { count: 50 })
    await ws.loadDatasets(); await ws.loadStatus()
    p.dataset_id = r.id
    await loadPreview()
    app.toast(t('ds.generated', { n: r.row_count }))
  } catch (e: any) { app.toast(e.message, 'err') } finally { busy.value = false }
}
async function warm() {
  const h = p.pre_auth_hook
  if (!p.dataset_id || !h.login_request_id) { app.toast(t('ds.needLogin'), 'err'); return }
  busy.value = true
  try {
    const r = await dispatch('stress.prepareTokenPool', { dataset_id: p.dataset_id, login_request_id: h.login_request_id, extract_jsonpath: h.extract_jsonpath, max_concurrency: h.max_warmup_concurrency })
    p.pool_id = r.pool_id
    pool.value = { ready: r.ready_count, failed: r.failed_count }
  } catch (e: any) { app.toast(e.message, 'err') } finally { busy.value = false }
}
async function wipe() {
  if (p.pool_id) await dispatch('stress.wipePool', { pool_id: p.pool_id })
  p.pool_id = ''
  pool.value = null
}
async function remove() {
  if (!p.dataset_id || !confirm(t('ds.confirmDelete'))) return
  await dispatch('dataset.delete', { id: p.dataset_id })
  p.dataset_id = ''
  preview.value = null
  await ws.loadDatasets(); await ws.loadStatus()
}
function sens(c: string) { return !!ds.value?.sensitive_columns.includes(c) }
</script>
<template>
  <ModalFrame :title="'📦 ' + t('ds.title')" width="860px" top="3vh" @close="emit('close')">
    <div class="row wrap"><b>① {{ t('ds.vars') }}</b><button v-for="v in VARS" :key="v" class="preset-chip mono" @click="copy(v); app.toast(t('common.copied'))">{{ v }}</button></div>
    <div class="row wrap"><b>② {{ t('ds.shared') }}</b>
      <select v-model="p.dataset_id" class="input-tech grow" data-testid="ds-select" @change="loadPreview"><option value="">{{ t('ds.none') }}</option><option v-for="d in ws.datasets" :key="d.id" :value="d.id">{{ d.name }} ({{ d.row_count }} {{ t('ds.rows') }} · {{ d.storage_mode === 'managed' ? t('ds.managed') : t('ds.streamRef') }})</option></select>
      <button class="btn-secondary" data-testid="ds-import" :disabled="busy" @click="pickImport">📥 {{ t('ds.import') }}</button><button class="btn-secondary" @click="template">{{ t('ds.template') }}</button><button class="btn-ghost ai" data-testid="ds-generate" :disabled="busy" @click="generate">✨ {{ t('ds.aiGen') }}</button><button v-if="p.dataset_id" class="btn-ghost" @click="remove">🗑</button></div>
    <div class="row"><input v-model="pathInput" class="input-tech mono grow" data-testid="ds-path" placeholder="D:\\data\\users-500.csv  (.csv / .json / .jsonl)" @keyup.enter="importPath(pathInput)" /><button class="btn-secondary" data-testid="ds-path-go" :disabled="busy" @click="importPath(pathInput)">{{ t('agent.readPath') }}</button></div>
    <div v-if="ds" class="hint" data-testid="ds-meta">{{ ds.name }} · {{ ds.row_count }} {{ t('ds.rows') }} · {{ (ds.size_bytes / 1024).toFixed(1) }} KB · {{ ds.storage_mode === 'managed' ? t('ds.managedHint') : t('ds.streamHint') }} · SHA256 {{ ds.sha256.slice(0, 12) }}…</div>
    <div class="row wrap"><b>③ {{ t('ds.strategy') }}</b>
      <div class="seg-switch"><button v-for="m in MODES" :key="m" class="seg-btn" :class="{ active: (p.consumption_mode ?? 'sequential_loop') === m }" :data-testid="'mode-' + m" @click="p.consumption_mode = m">{{ t('ds.mode.' + m) }}</button></div>
      <span class="hint">🔒 {{ t('ds.sensitive') }}</span></div>
    <div class="row wrap"><b>④ {{ t('ds.preauth') }}</b><label class="switch"><input v-model="p.pre_auth_hook.enabled" type="checkbox" data-testid="preauth-toggle" /><span class="slider"></span></label>
      <template v-if="p.pre_auth_hook.enabled">
        <select v-model="p.pre_auth_hook.login_request_id" class="input-tech" data-testid="preauth-login"><option value="">{{ t('ds.pickLogin') }}</option><option v-for="r in ws.requests.filter((x) => x.method === 'POST')" :key="r.id" :value="r.id">{{ r.name }} · {{ r.method }}</option></select>
        <input v-model="p.pre_auth_hook.extract_jsonpath" class="input-tech mono" style="width: 200px" />
        <button class="btn-secondary" data-testid="preauth-warm" :disabled="busy" @click="warm">⚡ {{ t('ds.warm') }}</button>
        <span v-if="pool" class="st-badge st-ok" data-testid="pool-state">{{ t('ds.poolReady', { a: pool.ready, b: pool.failed }) }}</span><button v-if="p.pool_id" class="btn-ghost" @click="wipe">{{ t('ds.wipe') }}</button>
      </template>
      <span class="hint">🧠 {{ t('ds.memoryOnly') }}</span></div>
    <div><b>⑤ {{ t('ds.preview') }}</b></div>
    <div v-if="preview" style="overflow: auto; max-height: 260px"><table class="tech-table" data-testid="ds-preview"><thead><tr><th v-for="c in preview.columns" :key="c" class="mono">&#123;&#123;data.{{ c }}&#125;&#125; <span v-if="sens(c)">🔒</span></th></tr></thead><tbody><tr v-for="(r, i) in preview.rows" :key="i"><td v-for="c in preview.columns" :key="c" class="mono">{{ r[c] }}</td></tr></tbody></table></div>
    <div v-else class="hint">{{ t('ds.noPreview') }}</div>
    <div class="row" style="justify-content: flex-end"><button class="btn-primary" data-testid="ds-done" @click="emit('close')">{{ t('common.done') }}</button></div>
  </ModalFrame>
</template>