<script setup lang="ts">
import { ref } from 'vue'
import { useApp } from '../stores/app'
import { useWorkspace } from '../stores/workspace'
import { dispatch } from '../api/dispatch'
import { t } from '../i18n'
import ModalFrame from '../components/ModalFrame.vue'
const emit = defineEmits<{ (e: 'close'): void }>()
const app = useApp()
const ws = useWorkspace()
const text = ref("curl -X POST 'http://127.0.0.1:4321/api/orders' -H 'Content-Type: application/json' -H 'Authorization: Bearer {{token}}' -d '{\"customerId\":\"6f1a0f0e-1d2c-4c33-9a38-2f6b6a8a3c01\",\"quantity\":1}'")
const hint = ref('')
async function go() {
  try {
    const r = await dispatch('collection.importCurl', { curl_text: text.value, save: true })
    hint.value = r.redaction_hint ?? ''
    await ws.loadCollection()
    app.toast(t('curl.done', { n: 0 }))
    emit('close')
    app.openRequest(r.request.id)
  } catch (e: any) { app.toast(e.message, 'err') }
}
</script>
<template>
  <ModalFrame :title="t('curl.title')" width="640px" @close="emit('close')">
    <textarea v-model="text" class="input-tech mono" rows="7" data-testid="curl-input" style="line-height: 1.5"></textarea>
    <div class="row"><span class="hint grow">🔒 {{ t('curl.hint') }}</span><button class="btn-secondary" @click="emit('close')">{{ t('common.cancel') }}</button><button class="btn-primary" data-testid="curl-go" @click="go">{{ t('curl.go') }} →</button></div>
    <div v-if="hint" class="hint">{{ hint }}</div>
  </ModalFrame>
</template>