<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { dispatch } from '../../api/dispatch'
import { useApp } from '../../stores/app'
import { useWorkspace } from '../../stores/workspace'
import { useCopilot } from '../../stores/copilot'
import Switch from '../../components/Switch.vue'
import { t } from '../../i18n'
const app = useApp()
const ws = useWorkspace()
const cp = useCopilot()
const items = ref<any[]>([])
const draft = ref({ scope: 'long', category: 'conventions', content: '' })
async function load() { items.value = (await dispatch('settings.memory')).items }
onMounted(load)
const on = (k: string) => (ws.settings[k] ?? '1') === '1'
async function setSw(k: string, v: boolean) {
  await app.saveSetting(k, v ? '1' : '0')
  await ws.loadSettings()
  // turning short-term memory off drops this run's short entries and the dialogue buffer at once
  if (k === 'memory.short' && !v) { cp.resetConversation(); await load() }
}
const scopeLabel = (s: string) => (s === 'short' ? t('set.mem.scopeShort') : t('set.mem.scopeLong'))
async function add() { if (!draft.value.content.trim()) return; await dispatch('settings.saveMemory', { item: { ...draft.value, enabled: true } }); draft.value.content = ''; await load() }
async function toggle(i: any) { await dispatch('settings.saveMemory', { item: { ...i, enabled: !i.enabled } }); await load() }
async function del(i: any) { await dispatch('settings.deleteMemory', { id: i.id }); await load() }
async function exportMd() { const r = await dispatch('settings.exportMemory'); app.toast(t('set.mem.exported', { p: r.path })) }
const cats = () => [...new Set(items.value.map((i) => i.category))]
</script>
<template>
  <div data-testid="set-memory" style="display: flex; flex-direction: column; gap: 14px">
    <div class="card"><h4>{{ t('set.mem.switches') }}</h4>
      <div class="row"><Switch :model-value="on('memory.long')" data-testid="mem-long" @update:model-value="(v: boolean) => setSw('memory.long', v)" /><span>{{ t('set.mem.long') }}</span></div>
      <div class="row"><Switch :model-value="on('memory.short')" data-testid="mem-short" @update:model-value="(v: boolean) => setSw('memory.short', v)" /><span>{{ t('set.mem.short') }}</span></div>
      <div class="hint" data-testid="mem-short-hint">{{ t('set.mem.shortHint') }}</div>`n      <div class="row"><Switch :model-value="on('memory.auto')" @update:model-value="(v: boolean) => setSw('memory.auto', v)" /><span>{{ t('set.mem.auto') }}</span></div></div>
    <div class="card"><div class="row"><h4 class="grow">{{ t('set.mem.items') }}</h4><button class="btn-secondary sm" data-testid="mem-export" @click="exportMd">{{ t('set.mem.export') }}</button></div>
      <div class="row"><input v-model="draft.category" class="input-tech" style="width: 150px" :placeholder="t('set.mem.category')" /><select v-model="draft.scope" class="input-tech"><option value="long">{{ t('set.mem.scopeLong') }}</option><option value="short">{{ t('set.mem.scopeShort') }}</option></select><input v-model="draft.content" class="input-tech grow" data-testid="mem-content" :placeholder="t('set.mem.contentPh')" @keyup.enter="add" /><button class="btn-primary sm" data-testid="mem-add" @click="add">{{ t('common.add') }}</button></div>
      <div v-for="c in cats()" :key="c"><div class="hint" style="font-weight: 700; margin: 6px 0">{{ c }}</div>
        <div v-for="i in items.filter((x) => x.category === c)" :key="i.id" class="mem-card" style="margin-bottom: 6px" data-testid="mem-item"><div class="row"><Switch :model-value="i.enabled" @update:model-value="toggle(i)" /><span class="grow" :class="{ muted: !i.enabled }">{{ i.content }}</span><span class="kbd" :data-scope="i.scope">{{ scopeLabel(i.scope) }}</span><button class="icon-btn" @click="del(i)">×</button></div></div></div>
      <div v-if="!items.length" class="hint">{{ t('set.mem.none') }}</div></div>
  </div>
</template>