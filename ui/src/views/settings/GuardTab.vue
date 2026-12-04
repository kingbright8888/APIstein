<script setup lang="ts">
import { useApp } from '../../stores/app'
import { useWorkspace } from '../../stores/workspace'
import Switch from '../../components/Switch.vue'
import { t } from '../../i18n'
const app = useApp()
const ws = useWorkspace()
async function set(k: string, v: string | boolean) { try { await app.saveSetting(k, typeof v === 'boolean' ? (v ? '1' : '0') : v); await ws.loadSettings(); app.toast(t('set.guard.synced')) } catch (e: any) { app.toast(e.message, 'err') } }
</script>
<template>
  <div class="card" style="max-width: 720px" data-testid="set-guard">
    <h4>{{ t('set.guard.title') }}</h4>
    <div class="form-grid">
      <label>{{ t('set.guard.vu') }}</label><input class="input-tech mono" type="number" min="1" :value="app.guard.vuThreshold" data-testid="guard-vu" @change="set('stress.vu_threshold', ($event.target as HTMLInputElement).value)" />
      <label>{{ t('set.guard.breaker') }}</label><div class="row"><input class="input-tech mono" type="number" min="1" max="100" style="width: 90px" :value="app.guard.breakerPct" data-testid="guard-breaker" @change="set('stress.breaker_pct', ($event.target as HTMLInputElement).value)" /><span>%</span></div>
      <label>{{ t('set.guard.external') }}</label><Switch :model-value="app.guard.confirmExternal" data-testid="guard-external" @update:model-value="(v: boolean) => set('stress.confirm_external', v)" />
    </div>
    <div class="hint">{{ t('set.guard.hint') }}</div>
  </div>
</template>