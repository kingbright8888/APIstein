<script setup lang="ts">
import { onMounted, ref, watch } from 'vue'
import { dispatch } from '../api/dispatch'
import { useApp } from '../stores/app'
import { t } from '../i18n'
import ModalFrame from '../components/ModalFrame.vue'
const emit = defineEmits<{ (e: 'close'): void }>()
const app = useApp()
const batches = ref<any[]>([])
const a = ref('')
const b = ref('')
const cmp = ref<any>(null)
onMounted(async () => {
  batches.value = (await dispatch('analytics.batches', { run_kind: 'stress', limit: 40 })).batches
  if (batches.value.length >= 2) { b.value = batches.value[0].id; a.value = batches.value[1].id }
})
watch([a, b], async () => { cmp.value = a.value && b.value && a.value !== b.value ? await dispatch('analytics.compare', { batch_a: a.value, batch_b: b.value }) : null })
const label = (x: any) => `${x.created_at.replace('T', ' ').slice(0, 19)} · VU ${x.summary.vu ?? '—'} · ${x.summary.total ?? 0} req`
const f = (v: any) => (v === null || v === undefined ? '—' : Number(v).toFixed(1))
async function report() {
  const r = await dispatch('analytics.exportReport', { batch_id: b.value })
  const s = await dispatch('app.saveText', { filename: r.filename, content: r.content })
  if (s.path) app.toast(t('agent.exported', { p: s.path }))
}
</script>
<template>
  <ModalFrame :title="t('cmp.title')" width="760px" @close="emit('close')">
    <div v-if="batches.length < 2" class="hint">{{ t('cmp.need') }}</div>
    <template v-else>
      <div class="row"><span class="hint">A</span><select v-model="a" class="input-tech grow" data-testid="cmp-a"><option v-for="x in batches" :key="x.id" :value="x.id">{{ label(x) }}</option></select><span class="hint">B</span><select v-model="b" class="input-tech grow" data-testid="cmp-b"><option v-for="x in batches" :key="x.id" :value="x.id">{{ label(x) }}</option></select></div>
      <table v-if="cmp" class="tech-table" data-testid="cmp-table"><thead><tr><th>{{ t('cmp.metric') }}</th><th>A</th><th>B</th><th>Δ</th></tr></thead><tbody>
        <tr v-for="m in cmp.metrics" :key="m.metric"><td>{{ t('cmp.' + m.metric) }}</td><td class="mono">{{ m.metric === 'error_rate' && m.a !== null ? (m.a * 100).toFixed(1) + '%' : f(m.a) }}</td><td class="mono">{{ m.metric === 'error_rate' && m.b !== null ? (m.b * 100).toFixed(1) + '%' : f(m.b) }}</td>
          <td class="mono" :class="m.delta === null ? '' : (m.metric === 'qps_avg' ? (m.delta >= 0 ? 'ok' : 'err') : (m.delta <= 0 ? 'ok' : 'err'))">{{ m.delta === null ? '—' : (m.delta > 0 ? '+' : '') + (m.metric === 'error_rate' ? (m.delta * 100).toFixed(1) + 'pp' : m.delta) }}<template v-if="m.delta_pct !== null && m.metric !== 'error_rate'"> ({{ m.delta_pct > 0 ? '+' : '' }}{{ m.delta_pct }}%)</template></td></tr>
      </tbody></table>
      <div class="row" style="justify-content: flex-end"><button class="btn-secondary" data-testid="cmp-report" @click="report">{{ t('cmp.report') }}</button></div>
    </template>
  </ModalFrame>
</template>