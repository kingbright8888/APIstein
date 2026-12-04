<script setup lang="ts">
import { useApp } from '../../stores/app'
import { useWorkspace } from '../../stores/workspace'
import Switch from '../../components/Switch.vue'
import { t } from '../../i18n'
const app = useApp()
const ws = useWorkspace()
const get = (k: string) => ws.settings[k] ?? ''
const on = (k: string) => ['1', 'true'].includes(get(k))
async function set(k: string, v: string | boolean) { try { await app.saveSetting(k, typeof v === 'boolean' ? (v ? '1' : '0') : v); await ws.loadSettings(); app.toast(t('mock.saved')) } catch (e: any) { app.toast(e.message, 'err') } }
</script>
<template>
  <div class="card" style="max-width: 720px" data-testid="set-net">
    <h4>{{ t('set.net.title') }}</h4>
    <div class="row"><Switch :model-value="on('net.insecure_tls')" data-testid="net-tls" @update:model-value="(v: boolean) => set('net.insecure_tls', v)" /><span>{{ t('set.net.tls') }}</span></div><div class="hint">{{ t('set.net.tlsHint') }}</div>
    <div class="row"><Switch :model-value="on('net.proxy_enabled')" data-testid="net-proxy" @update:model-value="(v: boolean) => set('net.proxy_enabled', v)" /><span>{{ t('set.net.proxy') }}</span></div>
    <div class="form-grid">
      <label>{{ t('set.net.proxyType') }}</label><select class="input-tech" :value="get('net.proxy_type')" @change="set('net.proxy_type', ($event.target as HTMLSelectElement).value)"><option value="http">HTTP</option><option value="socks5">SOCKS5</option></select>
      <label>{{ t('set.net.proxyAddr') }}</label><input class="input-tech mono" :value="get('net.proxy_addr')" placeholder="127.0.0.1:7890" data-testid="net-proxy-addr" @change="set('net.proxy_addr', ($event.target as HTMLInputElement).value)" />
      <label>{{ t('set.net.timeout') }}</label><input class="input-tech mono" type="number" :value="get('net.timeout_ms')" data-testid="net-timeout" @change="set('net.timeout_ms', ($event.target as HTMLInputElement).value)" />
      <label>{{ t('set.net.mockPort') }}</label><input class="input-tech mono" type="number" :value="get('net.mock_start_port')" data-testid="net-mockport" @change="set('net.mock_start_port', ($event.target as HTMLInputElement).value)" />
    </div>
    <div class="hint">{{ t('set.net.localBypass') }}</div>
  </div>
</template>