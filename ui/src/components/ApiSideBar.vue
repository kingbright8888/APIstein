<script setup lang="ts">
import { computed, ref } from 'vue'
import { useApp } from '../stores/app'
import { useWorkspace } from '../stores/workspace'
import { blankRequest } from '../api/types'
import { dispatch } from '../api/dispatch'
import { pathOf } from '../util'
import { t } from '../i18n'
import MethodBadge from './MethodBadge.vue'
import Popover from './Popover.vue'
const app = useApp()
const ws = useWorkspace()
const q = ref('')
const collapsed = ref<Record<string, boolean>>({})
const imp = ref<{ x: number; y: number } | null>(null)

const groups = computed(() => {
  const needle = q.value.trim().toLowerCase()
  const match = (r: { name: string; url: string; method: string }) => !needle || r.name.toLowerCase().includes(needle) || pathOf(r.url).toLowerCase().includes(needle)
  const out = ws.folders.map((f) => ({ id: f.id, name: f.name, items: ws.requests.filter((r) => r.folder_id === f.id && match(r)) }))
  const loose = ws.requests.filter((r) => !r.folder_id && match(r))
  if (loose.length) out.push({ id: '', name: t('api.ungrouped'), items: loose })
  return out.filter((g) => g.items.length || !needle)
})

async function newRequest() {
  const d = blankRequest()
  d.name = t('api.newName')
  const saved = await ws.persistRequest(d)
  app.openRequest(saved.id)
}
function openImport(e: MouseEvent) {
  const r = (e.currentTarget as HTMLElement).getBoundingClientRect()
  imp.value = { x: r.left, y: r.bottom + 4 }
}
function toAgent(tab: string) {
  imp.value = null
  sessionStorage.setItem('agent.tab', tab)
  app.go({ view: 'agent' })
}
async function newFolder() {
  const name = prompt(t('api.folderName'), 'New folder')
  if (!name) return
  await dispatch('collection.saveFolder', { folder: { name } })
  await ws.loadCollection()
}
</script>
<template>
  <aside class="sidebar" data-testid="api-sidebar">
    <div class="sb-head">
      <span class="sb-title">{{ t('api.title') }}</span>
      <span class="row gap-s">
        <button class="btn-ghost" data-testid="api-import" @click="openImport">{{ t('api.import') }}</button>
        <button class="btn-secondary sm" data-testid="api-new" @click="newRequest">＋ {{ t('api.new') }}</button>
      </span>
    </div>
    <div class="sb-search"><input v-model="q" class="input-tech" style="width: 100%" :placeholder="t('api.search')" data-testid="api-search" /></div>
    <div class="sb-list">
      <div v-if="!ws.requests.length" class="hint" style="padding: 18px 10px; text-align: center">{{ t('api.empty') }}</div>
      <template v-for="g in groups" :key="g.id || 'loose'">
        <div class="sb-group-head" @click="collapsed[g.id] = !collapsed[g.id]">
          <span>{{ collapsed[g.id] ? '▸' : '▾' }}</span><span class="grow ellipsis">{{ g.name }}</span><span class="count-pill">{{ g.items.length }}</span>
          <button v-if="g.id" class="mini-btn" data-testid="folder-run" @click.stop="app.go({ view: 'apis', folderId: g.id, runner: 'suite' })">{{ t('api.batch') }}</button>
        </div>
        <template v-if="!collapsed[g.id]">
          <div v-for="r in g.items" :key="r.id" class="sb-item" :class="{ active: app.nav.view === 'apis' && app.nav.reqId === r.id && !app.nav.folderId }" data-testid="api-item" @click="app.openRequest(r.id, app.nav.mode ?? 'debug')">
            <div class="sb-item-row1"><span class="sb-item-name">{{ (app.drafts[r.id]?.name ?? r.name) }}</span><span v-if="app.isDirty(r.id)" class="draft-dot" data-testid="draft-dot"></span></div>
            <div class="sb-item-row2"><MethodBadge :method="app.drafts[r.id]?.method ?? r.method" /><span class="sb-path mono">{{ pathOf(app.drafts[r.id]?.url ?? r.url) }}</span></div>
          </div>
        </template>
      </template>
    </div>
    <div style="padding: 8px 12px; border-top: 1px solid var(--border-hairline)"><button class="btn-ghost" @click="newFolder">＋ {{ t('api.newFolder') }}</button></div>
    <Popover v-if="imp" :x="imp.x" :y="imp.y" @close="imp = null">
      <div class="pop-sec">{{ t('api.importTitle') }}</div>
      <button class="pop-item" data-testid="import-curl" @click="imp = null; app.openModal('curl')"><span>{{ t('api.importCurl') }}</span><span class="kbd">0 Token</span></button>
      <button class="pop-item" data-testid="import-openapi" @click="toAgent('openapi')"><span>{{ t('api.importOpenapi') }}</span><span class="kbd">.json/.yaml</span></button>
      <button class="pop-item" @click="toAgent('doc')"><span>✨ {{ t('api.importDoc') }}</span><span class="kbd">AI</span></button>
      <button class="pop-item" @click="toAgent('code')"><span>{{ t('api.importCode') }}</span><span class="kbd">Java</span></button>
    </Popover>
  </aside>
</template>