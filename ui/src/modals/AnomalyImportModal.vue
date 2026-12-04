<script setup lang="ts">
import { onMounted, ref } from 'vue'
import type { RequestDef } from '../api/types'
import { dispatch } from '../api/dispatch'
import { useApp } from '../stores/app'
import { t } from '../i18n'
import ModalFrame from '../components/ModalFrame.vue'
const props = defineProps<{ req: RequestDef }>()
const emit = defineEmits<{ (e: 'close'): void }>()
const app = useApp()
const tab = ref<'file' | 'fuzz'>('file')
const text = ref('')
const fmt = ref<'csv' | 'json'>('csv')
const preview = ref<{ cases: any[]; rejected: any[] } | null>(null)
const dicts = ref<any[]>([])
const dictId = ref('dict-invalid-dates')
const txt = ref('')
const loc = ref('body')
const field = ref('')
const expect = ref('400')
const fuzzPreview = ref<any[]>([])
onMounted(async () => {
  dicts.value = (await dispatch('anomaly.dicts')).dicts
  const body = (() => { try { return JSON.parse(props.req.body.raw) } catch { return null } })()
  if (body && typeof body === 'object') { const k = Object.keys(body).find((x) => /date|at$/i.test(x)) ?? Object.keys(body)[0]; field.value = '$.' + k }
})
function ensureSaved() { if (!props.req.id) { app.toast(t('stress.saveFirst'), 'err'); return false } return true }
async function pickFile() {
  const r = await dispatch('app.pickFile', { exts: ['csv', 'json'], title: t('anom.pickCases') })
  if (!r.path) return
  fmt.value = r.path.toLowerCase().endsWith('.json') ? 'json' : 'csv'
  const res = await dispatch('anomaly.importCases', { request_id: props.req.id, file_path: r.path, format: fmt.value, preview: true })
  preview.value = res
}
async function parseText() {
  if (!ensureSaved() || !text.value.trim()) return
  try { preview.value = await dispatch('anomaly.importCases', { request_id: props.req.id, content: text.value, format: fmt.value, preview: true }) } catch (e: any) { app.toast(e.message, 'err') }
}
function applyImported() {
  if (!preview.value) return
  props.req.anomaly_cases.push(...preview.value.cases)
  app.toast(t('anom.appended', { n: preview.value.cases.length }))
  emit('close')
}
async function template() {
  const r = await dispatch('dataset.exportTemplate', { kind: 'anomaly_csv' })
  const s = await dispatch('app.saveText', { filename: r.filename, content: r.content })
  if (s.path) app.toast(t('agent.exported', { p: s.path }))
}
const txtPath = ref('')
async function pickTxt() {
  const r = await dispatch('app.pickFile', { exts: ['txt'], title: t('anom.pickDict') })
  if (r.path) txtPath.value = r.path
}
async function fuzz(apply: boolean) {
  if (!ensureSaved()) return
  try {
    const r = await dispatch('anomaly.applyFuzzDict', { request_id: props.req.id, dict_id: txtPath.value ? undefined : dictId.value, txt_path: txtPath.value || undefined, target_location: loc.value, field_path: field.value, expect_status: expect.value, preview: true })
    fuzzPreview.value = r.cases
    if (apply) {
      props.req.anomaly_cases = [...props.req.anomaly_cases.filter((c) => !r.cases.some((n: any) => n.id === c.id)), ...r.cases]
      app.toast(t('anom.appended', { n: r.cases.length }))
      emit('close')
    }
  } catch (e: any) { app.toast(e.message, 'err') }
}
</script>
<template>
  <ModalFrame :title="'📥 ' + t('anom.importTitle')" width="780px" top="5vh" @close="emit('close')">
    <div class="seg-switch" style="align-self: flex-start"><button class="seg-btn" :class="{ active: tab === 'file' }" data-testid="imp-tab-file" @click="tab = 'file'">{{ t('anom.tabFile') }}</button><button class="seg-btn" :class="{ active: tab === 'fuzz' }" data-testid="imp-tab-fuzz" @click="tab = 'fuzz'">{{ t('anom.tabFuzz') }}</button></div>
    <template v-if="tab === 'file'">
      <div class="hint">{{ t('anom.fileHint') }}</div>
      <div class="row"><select v-model="fmt" class="input-tech"><option value="csv">CSV</option><option value="json">JSON</option></select><button class="btn-secondary" @click="pickFile">{{ t('agent.chooseFile') }}</button><button class="btn-ghost" @click="template">{{ t('ds.template') }}</button></div>
      <textarea v-model="text" class="input-tech mono" rows="5" data-testid="imp-text" :placeholder="'用例名,作用位置,字段路径,变异方式,注入值,预期状态码'"></textarea>
      <div class="row"><button class="btn-secondary" data-testid="imp-parse" @click="parseText">{{ t('anom.parse') }}</button></div>
      <template v-if="preview">
        <table class="tech-table" data-testid="imp-preview"><thead><tr><th>{{ t('common.name') }}</th><th>{{ t('case.kind') }}</th><th>{{ t('case.target') }}</th><th>{{ t('case.expect') }}</th></tr></thead><tbody><tr v-for="c in preview.cases" :key="c.id"><td>{{ c.name }}</td><td>{{ t('case.k.' + c.mutation.kind) }}</td><td class="mono">{{ c.mutation.target }}</td><td class="mono">{{ (c.expect.status_in || []).join('|') }}</td></tr></tbody></table>
        <div v-for="r in preview.rejected" :key="r.row" class="err hint">#{{ r.row }}: {{ r.error }}</div>
        <div class="row" style="justify-content: flex-end"><button class="btn-primary" data-testid="imp-apply" :disabled="!preview.cases.length" @click="applyImported">{{ t('anom.append', { n: preview.cases.length }) }}</button></div>
      </template>
    </template>
    <template v-else>
      <div class="form-grid">
        <label>{{ t('anom.dict') }}</label><div class="row"><select v-model="dictId" class="input-tech grow" data-testid="fuzz-dict"><option v-for="d in dicts" :key="d.id" :value="d.id">{{ d.name }} ({{ d.count }})</option></select><button class="btn-secondary" @click="pickTxt">{{ t('anom.importTxt') }}</button><span v-if="txtPath" class="kbd" @click="txtPath = ''">{{ txtPath.split(/[\\/]/).pop() }} ✕</span></div>
        <label>{{ t('anom.location') }}</label><select v-model="loc" class="input-tech"><option value="body">Body</option><option value="query">Query</option><option value="header">Header</option><option value="path">Path</option></select>
        <label>{{ t('case.target') }}</label><input v-model="field" class="input-tech mono" data-testid="fuzz-field" placeholder="$.plannedAt" />
        <label>{{ t('case.expect') }}</label><input v-model="expect" class="input-tech mono" data-testid="fuzz-expect" />
      </div>
      <div class="row"><button class="btn-secondary" data-testid="fuzz-preview" @click="fuzz(false)">{{ t('anom.preview') }}</button><button class="btn-primary" data-testid="fuzz-apply" @click="fuzz(true)">⚡ {{ t('anom.derive') }}</button></div>
      <div v-if="fuzzPreview.length" class="hint" data-testid="fuzz-count">{{ t('anom.willAdd', { n: fuzzPreview.length }) }}</div>
    </template>
  </ModalFrame>
</template>