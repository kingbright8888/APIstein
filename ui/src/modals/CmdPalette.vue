<script setup lang="ts">
import { computed, nextTick, onMounted, ref, watch } from 'vue'
import { useApp } from '../stores/app'
import { useWorkspace } from '../stores/workspace'
import { dispatch } from '../api/dispatch'
import { t } from '../i18n'
import { pathOf } from '../util'
import MethodBadge from '../components/MethodBadge.vue'
const emit = defineEmits<{ (e: 'close'): void }>()
const app = useApp()
const ws = useWorkspace()
const q = ref('')
const idx = ref(0)
const input = ref<HTMLInputElement>()
const hist = ref<any[]>([])
onMounted(async () => { await nextTick(); input.value?.focus() })
watch(q, async (v) => {
  idx.value = 0
  if (v.trim().length >= 2) { try { hist.value = (await dispatch('history.list', { q: v.trim(), limit: 6 })).items } catch { hist.value = [] } } else hist.value = []
})
function fuzzy(text: string, needle: string): boolean {
  const a = text.toLowerCase(); const n = needle.toLowerCase().replace(/\s+/g, '')
  if (!n) return true
  let j = 0
  for (const ch of a) if (ch === n[j]) j++
  return j >= n.length
}
interface Row { kind: string; label: string; sub: string; method?: string; run: () => void }
const rows = computed<Row[]>(() => {
  const n = q.value.trim()
  const out: Row[] = []
  for (const r of ws.requests) if (fuzzy(r.name + ' ' + pathOf(r.url), n)) out.push({ kind: t('cmd.api'), label: app.drafts[r.id]?.name ?? r.name, sub: pathOf(r.url), method: r.method, run: () => app.openRequest(r.id) })
  for (const s of ws.services) for (const r of s.routes) if (fuzzy((r.name || '') + ' ' + r.path, n)) out.push({ kind: t('cmd.mock'), label: r.name || r.path, sub: r.path, method: r.method, run: () => app.go({ view: 'mock', serviceId: s.id, routeId: r.id }) })
  for (const h of hist.value) out.push({ kind: t('cmd.history'), label: h.request_name || h.path, sub: `${h.status} · ${h.path}`, method: h.method, run: () => app.go({ view: 'history', historyId: h.id }) })
  for (const v of ['agent', 'apis', 'mock', 'history', 'monitor', 'settings'] as const) if (fuzzy(t('nav.' + v), n)) out.push({ kind: t('cmd.view'), label: t('nav.' + v), sub: '', run: () => app.switchView(v) })
  return out.slice(0, 40)
})
function pick(i: number) { const r = rows.value[i]; if (r) { r.run(); emit('close') } }
function key(e: KeyboardEvent) {
  if (e.key === 'ArrowDown') { idx.value = Math.min(rows.value.length - 1, idx.value + 1); e.preventDefault() }
  else if (e.key === 'ArrowUp') { idx.value = Math.max(0, idx.value - 1); e.preventDefault() }
  else if (e.key === 'Enter') { pick(idx.value); e.preventDefault() }
  else if (e.key === 'Escape') emit('close')
}
</script>
<template>
  <div class="modal-backdrop" data-testid="cmd-palette" @mousedown.self="emit('close')">
    <div class="modal-box" style="width: 560px">
      <div class="row" style="padding: 12px 16px; border-bottom: 1px solid var(--border-hairline)">
        <span style="color: var(--accent-primary)">⌕</span>
        <input ref="input" v-model="q" data-testid="cmd-input" style="flex: 1; border: none; outline: none; background: transparent; font-size: 13.5px; user-select: text" :placeholder="t('cmd.placeholder')" @keydown="key" />
        <span class="kbd">ESC</span>
      </div>
      <div style="overflow-y: auto; padding: 6px" data-testid="cmd-list">
        <div v-for="(r, i) in rows" :key="i" class="sb-item" :class="{ active: i === idx }" data-testid="cmd-row" @mouseenter="idx = i" @click="pick(i)">
          <div class="sb-item-row1"><span class="sb-item-name">{{ r.label }}</span><span class="kbd">{{ r.kind }}</span></div>
          <div class="sb-item-row2"><MethodBadge v-if="r.method" :method="r.method" /><span class="sb-path mono">{{ r.sub }}</span></div>
        </div>
        <div v-if="!rows.length" class="hint" style="padding: 18px; text-align: center">{{ t('cmd.none') }}</div>
      </div>
    </div>
  </div>
</template>