<script setup lang="ts">
import { ref, watch } from 'vue'
import { dispatch } from '../../api/dispatch'
import { useApp } from '../../stores/app'
import { useWorkspace } from '../../stores/workspace'
import { clone, type Environment } from '../../api/types'
import KvTable from '../../components/KvTable.vue'
import { t } from '../../i18n'
const app = useApp()
const ws = useWorkspace()
const cur = ref<Environment | null>(null)
function pick(id?: string) { const e = ws.envs.find((x) => x.id === (id ?? cur.value?.id)) ?? ws.envs[0]; cur.value = e ? clone(e) : null }
watch(() => ws.envs, () => pick(), { immediate: true })
function addEnv() { cur.value = { id: '', name: t('set.env.new'), vars: [{ key: 'baseUrl', value: '', secret: false }], headers: [], is_active: false } }
function addVar() { cur.value?.vars.push({ key: '', value: '', secret: false }) }
async function save() {
  if (!cur.value) return
  const r = await dispatch('env.save', { env: cur.value })
  await ws.loadEnvs(); pick(r.id); app.toast(t('mock.saved'))
}
async function activate() { if (cur.value?.id) { await ws.setActiveEnv(cur.value.id) } }
async function remove() { if (!cur.value?.id || !confirm(t('set.env.confirmDelete'))) return; await dispatch('env.delete', { id: cur.value.id }); await ws.loadEnvs(); pick() }
</script>
<template>
  <div class="settings-split" data-testid="set-env">
    <div class="card"><div class="row"><h4 class="grow">{{ t('set.env.envs') }}</h4><button class="btn-secondary sm" data-testid="env-add" @click="addEnv">＋</button></div>
      <div v-for="e in ws.envs" :key="e.id" class="model-list-item" :class="{ active: cur?.id === e.id }" data-testid="env-item" @click="pick(e.id)"><div class="row"><b class="grow">{{ e.name }}</b><span v-if="e.is_active" class="st-badge st-ok">{{ t('set.ai.default') }}</span></div><div class="hint">{{ e.vars.length }} {{ t('set.env.vars') }}</div></div></div>
    <div class="card" v-if="cur">
      <div class="row"><input v-model="cur.name" class="input-tech grow" data-testid="env-name" /><button v-if="cur.id && !cur.is_active" class="btn-secondary" @click="activate">{{ t('set.env.activate') }}</button></div>
      <table class="kv-table"><thead><tr><th class="hint" style="text-align: left">{{ t('set.env.key') }}</th><th class="hint" style="text-align: left">{{ t('set.env.value') }}</th><th class="hint">{{ t('set.env.secret') }}</th><th></th></tr></thead>
        <tbody><tr v-for="(v, i) in cur.vars" :key="i" data-testid="env-var"><td style="width: 30%"><input v-model="v.key" class="input-tech mono" data-testid="env-key" /></td><td><input v-model="v.value" :type="v.secret ? 'password' : 'text'" class="input-tech mono" data-testid="env-value" /></td><td style="width: 60px; text-align: center"><input v-model="v.secret" type="checkbox" data-testid="env-secret" /></td><td style="width: 30px"><button class="icon-btn" @click="cur.vars.splice(i, 1)">×</button></td></tr></tbody></table>
      <button class="btn-ghost" data-testid="env-addvar" @click="addVar">＋ {{ t('common.add') }}</button>
      <div><b>{{ t('set.env.headers') }}</b><div class="hint">{{ t('set.env.headersHint') }}</div><KvTable v-model="cur.headers" key-placeholder="X-Tenant" /></div>
      <div class="hint">🔒 {{ t('set.env.secretHint') }}</div>
      <div class="row"><button class="btn-primary" data-testid="env-save" @click="save">{{ t('common.save') }}</button><div class="grow"></div><button v-if="cur.id" class="btn-ghost" @click="remove">🗑 {{ t('common.delete') }}</button></div>
    </div>
  </div>
</template>