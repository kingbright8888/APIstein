<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { RequestDef } from '../api/types'
import { dispatch } from '../api/dispatch'
import { useApp } from '../stores/app'
import { useWorkspace } from '../stores/workspace'
import { useRuntime } from '../stores/runtime'
import { t } from '../i18n'
import LiveStress from './LiveStress.vue'
import ModalFrame from './ModalFrame.vue'
import StressParamModal from '../modals/StressParamModal.vue'
const props = defineProps<{ modelValue: RequestDef }>()
const app = useApp()
const ws = useWorkspace()
const rt = useRuntime()
const r = computed(() => props.modelValue)
const showParam = ref(false)
const confirmText = ref('')
const sc = computed(() => r.value.stress_config as Record<string, any>)
function ensure() {
  if (!r.value.stress_config || typeof r.value.stress_config !== 'object') r.value.stress_config = {}
  const c = r.value.stress_config as Record<string, any>
  if (c.vu === undefined) Object.assign(c, { vu: 10, duration_s: 10, total_requests: null, qps_limit: null, model: 'constant', breaker_pct: app.guard.breakerPct, scene: 'normal', param: { consumption_mode: 'sequential_loop', dataset_id: '' } })
  if (!c.param) c.param = { consumption_mode: 'sequential_loop', dataset_id: '' }
}
watch(() => r.value.id, ensure, { immediate: true })
const live = computed(() => rt.stress[r.value.id])
const running = computed(() => !!live.value?.running)
const route = computed(() => ws.routeById(r.value.mock_route_id))
const dsName = computed(() => ws.datasets.find((d) => d.id === sc.value.param?.dataset_id)?.name)
const SCENES = ['normal', 'slow', 'jitter', 'danger35']

async function scene(v: string) {
  sc.value.scene = v
  if (!route.value) return
  await dispatch('mock.setPreset', { route_id: route.value.route.id, preset: v })
  await ws.loadMock()
}
function cfg() {
  const c = sc.value
  return { vu: Number(c.vu), duration_s: c.duration_s ? Number(c.duration_s) : null, total_requests: c.total_requests ? Number(c.total_requests) : null, qps_limit: c.qps_limit ? Number(c.qps_limit) : null, model: c.model, breaker_pct: c.breaker_pct ? Number(c.breaker_pct) : null }
}
async function start(confirmed = false) {
  if (!r.value.id) { app.toast(t('stress.saveFirst'), 'err'); return }
  try {
    const p = sc.value.param ?? {}
    const res = await dispatch('stress.start', { target_kind: 'request', target_id: r.value.id, request: r.value, config: cfg(), param_config: { dataset_id: p.dataset_id || undefined, consumption_mode: p.consumption_mode, pre_auth_hook: p.pre_auth_hook, pool_id: p.pool_id || undefined }, confirmed_external: confirmed })
    p.pool_id = ''
    rt.begin(r.value.id, res.batch_id)
    confirmText.value = ''
  } catch (e: any) {
    if (e.code === 'confirm_required') confirmText.value = e.message
    else app.toast(e.message, 'err')
  }
}
async function stop() {
  if (!live.value) return
  const res = await dispatch('stress.stop', { batch_id: live.value.batch_id })
  if (live.value && res.summary) { live.value.running = false; live.value.summary = res.summary }
}
</script>
<template>
  <div class="split-panes" style="background: var(--bg-subtle)" data-testid="stress-pane">
    <div style="padding: 12px 20px 0">
      <div class="stress-config-bar">
        <span class="cfg-item">VU <input v-model.number="sc.vu" class="input-tech mono" style="width: 64px" type="number" min="1" data-testid="cfg-vu" /></span>
        <span class="cfg-item">{{ t('stress.model') }} <select v-model="sc.model" class="input-tech" data-testid="cfg-model"><option value="constant">{{ t('stress.constant') }}</option><option value="ramp">{{ t('stress.ramp') }}</option><option value="spike">{{ t('stress.spike') }}</option></select></span>
        <span class="cfg-item">{{ t('stress.duration') }} <input v-model.number="sc.duration_s" class="input-tech mono" style="width: 64px" type="number" min="1" data-testid="cfg-duration" />s</span>
        <span class="cfg-item">{{ t('stress.totalReq') }} <input v-model.number="sc.total_requests" class="input-tech mono" style="width: 78px" type="number" min="1" data-testid="cfg-total" placeholder="∞" /></span>
        <span class="cfg-item">QPS<input v-model.number="sc.qps_limit" class="input-tech mono" style="width: 64px" type="number" min="1" placeholder="∞" /></span>
        <span class="cfg-item">Mock <select :value="sc.scene" class="input-tech" :disabled="!route" data-testid="cfg-scene" @change="scene(($event.target as HTMLSelectElement).value)"><option v-for="s in SCENES" :key="s" :value="s">{{ t('preset.' + s) }}</option></select></span>
        <button class="btn-secondary" data-testid="open-param" @click="showParam = true">📦 {{ t('stress.param') }}<template v-if="dsName">: {{ dsName }}</template></button>
        <span class="cfg-item">{{ t('stress.breakerPct') }}<input v-model.number="sc.breaker_pct" class="input-tech mono" style="width: 56px" type="number" min="1" max="100" />%</span>
        <div class="grow"></div>
        <button v-if="!running" class="btn-primary" data-testid="stress-start" @click="start(false)">▶ {{ t('stress.start') }}</button>
        <button v-else class="btn-danger" data-testid="stress-stop" @click="stop">■ {{ t('stress.stop') }}</button>
      </div>
    </div>
    <LiveStress :live="live" />
    <StressParamModal v-if="showParam" :param="sc.param" @close="showParam = false" />
    <ModalFrame v-if="confirmText" :title="t('stress.confirmTitle')" width="520px" @close="confirmText = ''">
      <div style="line-height: 1.6" data-testid="stress-confirm-text">{{ confirmText }}</div>
      <div class="row" style="justify-content: flex-end"><button class="btn-secondary" @click="confirmText = ''">{{ t('common.cancel') }}</button><button class="btn-primary" data-testid="stress-confirm" @click="start(true)">{{ t('stress.confirmGo') }}</button></div>
    </ModalFrame>
  </div>
</template>