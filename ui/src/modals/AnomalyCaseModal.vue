<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import type { AnomalyCase, RequestDef } from '../api/types'
import { dispatch } from '../api/dispatch'
import { useApp } from '../stores/app'
import { t } from '../i18n'
import ModalFrame from '../components/ModalFrame.vue'
const props = defineProps<{ req: RequestDef; index: number; result?: any }>()
const emit = defineEmits<{ (e: 'close'): void; (e: 'delete', i: number): void; (e: 'snapshot', id: string): void }>()
const app = useApp()
const c = props.req.anomaly_cases[props.index] as AnomalyCase
const KINDS = ['remove_header', 'replace_header', 'remove_body_field', 'replace_body_field', 'raw_body', 'concurrent_idempotency', 'remove_query', 'replace_query', 'replace_path']
const valueText = ref(typeof c.mutation.value === 'string' ? c.mutation.value : c.mutation.value == null ? '' : JSON.stringify(c.mutation.value))
const expectText = ref(((c.expect.status_in as number[]) ?? []).join('|'))
const diff = ref<{ before: any; after: any } | null>(null)
const err = ref('')
function commit() {
  let v: any = valueText.value
  if (c.mutation.kind.startsWith('remove')) v = null
  else if (/^(-?\d+(\.\d+)?|true|false|null|\{.*\}|\[.*\])$/s.test(v.trim()) && c.mutation.kind === 'replace_body_field') { try { v = JSON.parse(v) } catch { /* keep text */ } }
  c.mutation.value = v
  const codes = expectText.value.split(/[|,;\s]+/).map((x) => parseInt(x, 10)).filter((x) => !Number.isNaN(x))
  c.expect = { ...c.expect, status_in: codes }
  if (c.mutation.kind === 'concurrent_idempotency') { c.concurrency = c.concurrency ?? 10; c.barrier_sync = true }
}
async function refresh() {
  commit()
  err.value = ''
  try { diff.value = await dispatch('anomaly.preview', { request: props.req, case: JSON.parse(JSON.stringify(c)) }) } catch (e: any) { diff.value = null; err.value = e.message }
}
onMounted(refresh)
watch([() => c.mutation.kind, () => c.mutation.target, valueText, expectText], refresh)
function lines(o: any): string[] { return [`URL: ${o.url}`, `Auth: ${o.auth}`, ...o.headers.map((h: string) => `H ${h}`), ...String(o.body).split('\n').map((l: string) => `B ${l}`)] }
const rows = computed(() => {
  if (!diff.value) return []
  const a = lines(diff.value.before), b = lines(diff.value.after)
  const out: { k: string; text: string }[] = []
  for (const l of a) if (!b.includes(l)) out.push({ k: '-', text: l })
  for (const l of b) if (!a.includes(l)) out.push({ k: '+', text: l })
  return out
})
function close() { commit(); emit('close') }
</script>
<template>
  <ModalFrame :title="t('case.title')" width="760px" top="5vh" @close="close">
    <div class="form-grid">
      <label>{{ t('common.name') }}</label><input v-model="c.name" class="input-tech" data-testid="case-name" />
      <label>{{ t('case.kind') }}</label><select v-model="c.mutation.kind" class="input-tech" data-testid="case-kind"><option v-for="k in KINDS" :key="k" :value="k">{{ t('case.k.' + k) }}</option></select>
      <label>{{ t('case.target') }}</label><input v-model="c.mutation.target" class="input-tech mono" data-testid="case-target" />
      <label>{{ t('case.value') }}</label><textarea v-model="valueText" class="input-tech mono" rows="2" data-testid="case-value" :disabled="c.mutation.kind.startsWith('remove')"></textarea>
      <label>{{ t('case.expect') }}</label><input v-model="expectText" class="input-tech mono" placeholder="400|422" data-testid="case-expect" />
      <label>{{ t('case.concurrency') }}</label><input v-model.number="c.concurrency" class="input-tech mono" type="number" min="1" max="200" :disabled="c.mutation.kind !== 'concurrent_idempotency'" />
    </div>
    <div><b>{{ t('case.diff') }}</b></div>
    <div v-if="err" class="err mono">{{ err }}</div>
    <div v-else class="code-editor" style="max-height: 220px; flex: none"><div style="padding: 8px 12px; width: 100%" data-testid="case-diff">
      <div v-if="!rows.length" class="hint">{{ t('case.noDiff') }}</div>
      <div v-for="(r, i) in rows" :key="i" class="mono" :style="{ color: r.k === '+' ? 'var(--st-ok-fg)' : 'var(--st-err-fg)', background: r.k === '+' ? 'var(--st-ok-bg)' : 'var(--st-err-bg)', whiteSpace: 'pre-wrap', wordBreak: 'break-all', padding: '1px 6px' }">{{ r.k }} {{ r.text.length > 300 ? r.text.slice(0, 300) + '…' : r.text }}</div>
    </div></div>
    <div v-if="result" class="hint">{{ t('anom.lastRun') }}: <b :class="'verdict-' + result.verdict">{{ result.status }} · {{ result.message }}</b> <button v-if="result.history_id" class="btn-ghost" @click="emit('snapshot', result.history_id)">{{ t('anom.scene') }}</button></div>
    <div class="row"><button class="btn-ghost" @click="emit('delete', index)">🗑 {{ t('common.delete') }}</button><div class="grow"></div><button class="btn-primary" data-testid="case-done" @click="close">{{ t('common.done') }}</button></div>
  </ModalFrame>
</template>