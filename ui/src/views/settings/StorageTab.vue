<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { dispatch } from '../../api/dispatch'
import { useApp } from '../../stores/app'
import { useWorkspace } from '../../stores/workspace'
import { t } from '../../i18n'
const app = useApp()
const ws = useWorkspace()
const info = ref<any>(null)
const syncResult = ref<any>(null)
onMounted(async () => { info.value = await ws.loadSettings() })
const get = (k: string) => ws.settings[k] ?? ''
async function set(k: string, v: string) { try { await app.saveSetting(k, v); await ws.loadSettings(); app.toast(t('mock.saved')) } catch (e: any) { app.toast(e.message, 'err') } }
async function prune() { const r = await dispatch('history.prune'); app.toast(t('set.store.pruned', { n: r.deleted })); await ws.loadStatus() }
async function sync() { try { syncResult.value = await dispatch('settings.gitSync'); app.toast(t('set.store.synced', { n: syncResult.value.written })) } catch (e: any) { app.toast(e.message, 'err') } }
</script>
<template>
  <div style="display: flex; flex-direction: column; gap: 14px; max-width: 760px" data-testid="set-storage">
    <div class="card"><h4>{{ t('set.store.sqlite') }}</h4>
      <div class="form-grid" v-if="info"><label>{{ t('set.store.path') }}</label><span class="mono" style="user-select: text; word-break: break-all" data-testid="db-path">{{ info.db_path }}</span><label>user_version</label><span class="mono" data-testid="db-version">{{ info.db_version }}</span><label>{{ t('set.store.backup') }}</label><span class="mono" style="user-select: text; word-break: break-all">{{ info.backup ?? t('set.store.noBackup') }}</span></div>
      <div class="hint">WAL · foreign_keys=ON · {{ t('set.store.backupHint') }}</div></div>
    <div class="card"><h4>{{ t('set.store.retention') }}</h4>
      <div class="form-grid"><label>{{ t('set.store.days') }}</label><input class="input-tech mono" type="number" min="0" :value="get('history.retention_days')" data-testid="ret-days" @change="set('history.retention_days', ($event.target as HTMLInputElement).value)" />
        <label>{{ t('set.store.rows') }}</label><input class="input-tech mono" type="number" min="0" :value="get('history.max_rows')" @change="set('history.max_rows', ($event.target as HTMLInputElement).value)" />
        <label>{{ t('set.store.sensitive') }}</label><textarea class="input-tech mono" rows="2" :value="get('history.sensitive_headers')" data-testid="sens-headers" placeholder="X-Tenant-Secret, X-Session" @change="set('history.sensitive_headers', ($event.target as HTMLTextAreaElement).value)"></textarea></div>
      <div class="hint">{{ t('set.store.builtin') }}: Authorization, Cookie, Set-Cookie, X-Api-Key, X-Token</div>
      <div class="row"><button class="btn-secondary" @click="prune">{{ t('set.store.prune') }}</button></div></div>
    <div class="card"><h4>{{ t('set.store.git') }}</h4>
      <div class="row"><input class="input-tech mono grow" :value="get('git.sync_dir')" placeholder="D:\\repos\\api-workspace" data-testid="git-dir" @change="set('git.sync_dir', ($event.target as HTMLInputElement).value)" /><button class="btn-primary" data-testid="git-sync" @click="sync">{{ t('set.store.syncNow') }}</button></div>
      <div class="hint">{{ t('set.store.gitHint') }}</div>
      <div v-if="syncResult" class="hint mono">{{ syncResult.dir }} · {{ syncResult.written }} files · {{ t('set.store.excluded') }}: {{ syncResult.excluded.join(', ') }}</div></div>
  </div>
</template>