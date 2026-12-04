<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { dispatch } from '../api/dispatch'
import { useApp } from '../stores/app'
import { useWorkspace } from '../stores/workspace'
import { t } from '../i18n'
import { fmtMs, highlightJson, esc } from '../util'
import ModalFrame from '../components/ModalFrame.vue'
import MethodBadge from '../components/MethodBadge.vue'
import StatusBadge from '../components/StatusBadge.vue'
const props = defineProps<{ id: string }>()
const emit = defineEmits<{ (e: 'close'): void }>()
const app = useApp()
const ws = useWorkspace()
const snap = ref<any>(null)
onMounted(async () => { snap.value = await dispatch('history.get', { id: props.id }) })
function pretty(s: string) { try { return highlightJson(JSON.stringify(JSON.parse(s), null, 2)) } catch { return esc(s) } }
function go(mode: 'debug' | 'anomaly' | 'stress') {
  if (!snap.value?.request_id) return
  emit('close')
  app.openRequest(snap.value.request_id, mode)
}
const canGo = () => !!snap.value?.request_id && !!ws.requestById(snap.value.request_id)
</script>
<template>
  <ModalFrame :title="t('snap.title')" width="760px" @close="emit('close')">
    <div v-if="!snap" class="hint">…</div>
    <template v-else>
      <div class="row wrap"><MethodBadge :method="snap.method" /><b>{{ snap.request_name || snap.path }}</b><StatusBadge :code="snap.status" /><span class="mono muted">{{ fmtMs(snap.dur_ms) }}</span><span class="kbd">{{ t('hist.' + snap.run_kind) }}</span><span class="kbd">{{ t('hist.readonly') }}</span></div>
      <div class="mono sec" style="word-break: break-all; user-select: text" data-testid="snap-modal-url">{{ snap.url }}</div>
      <div v-if="snap.note" class="hint">{{ snap.note }}</div>
      <div class="row wrap">
        <template v-if="canGo()"><button class="btn-secondary sm" data-testid="goto-debug" @click="go('debug')">{{ t('snap.toDebug') }}</button><button class="btn-secondary sm" data-testid="goto-anomaly" @click="go('anomaly')">{{ t('snap.toAnomaly') }}</button><button class="btn-secondary sm" data-testid="goto-stress" @click="go('stress')">{{ t('snap.toStress') }}</button></template>
        <button class="btn-ghost" @click="emit('close'); app.go({ view: 'history', historyId: snap.id })">{{ t('snap.openHistory') }}</button>
      </div>
      <b>{{ t('hist.request') }}</b>
      <table class="tech-table"><tbody><tr v-for="(h, i) in snap.req_headers" :key="i"><td class="mono" style="width: 28%">{{ h[0] }}</td><td class="mono" style="user-select: text">{{ h[1] }}</td></tr></tbody></table>
      <pre v-if="snap.req_body" class="code-editor code-pre" style="padding: 10px" v-html="pretty(snap.req_body)"></pre>
      <b>{{ t('hist.response') }}</b>
      <div v-if="snap.error" class="err mono">{{ snap.error }}</div>
      <pre class="code-editor code-pre" style="padding: 10px" v-html="pretty(snap.resp_body ?? '')"></pre>
    </template>
  </ModalFrame>
</template>