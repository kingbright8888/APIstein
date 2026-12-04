import { defineStore } from 'pinia'
import { computed, reactive, ref } from 'vue'
import { dispatch } from '../api/dispatch'
import { setLocaleValue, type Locale } from '../i18n'
import { clone, type RequestDef, type MockRoute } from '../api/types'

export type View = 'agent' | 'apis' | 'mock' | 'history' | 'monitor' | 'settings'
export type Mode = 'debug' | 'anomaly' | 'stress'
export type Theme = 'glacier' | 'aurora' | 'sapphire'

export interface NavEntry {
  view: View
  reqId?: string
  mode?: Mode
  routeId?: string
  serviceId?: string
  historyId?: string
  folderId?: string
  runner?: 'suite' | 'mixed'
  settingsTab?: number
}

export interface Toast { id: number; msg: string; kind: 'info' | 'err' }

export const useApp = defineStore('app', () => {
  const nav = reactive<NavEntry>({ view: 'agent', mode: 'debug' })
  const stack = ref<NavEntry[]>([{ view: 'agent', mode: 'debug' }])
  const idx = ref(0)
  const theme = ref<Theme>('glacier')
  const locale = ref<Locale>('zh-CN')
  const sideBySide = ref(false)
  const aiOpen = ref(false)
  /** True while a file or directory is dragged over the window (FR-01). */
  const dragging = ref(false)
  const toasts = ref<Toast[]>([])
  const modal = ref<{ name: string; props: any } | null>(null)
  /** In-memory draft pool: unsaved edits survive switching objects (FR-12). */
  const drafts = reactive<Record<string, RequestDef>>({})
  const mockDrafts = reactive<Record<string, MockRoute>>({})
  const guard = ref({ vuThreshold: 100, breakerPct: 30, confirmExternal: true })
  let toastSeq = 1

  const canBack = computed(() => idx.value > 0)
  const canForward = computed(() => idx.value < stack.value.length - 1)

  function applyEntry(e: NavEntry) {
    for (const k of Object.keys(nav)) delete (nav as any)[k]
    Object.assign(nav, e)
  }

  function go(e: NavEntry, push = true) {
    const merged: NavEntry = { ...e }
    if (push) {
      const cur = stack.value[idx.value]
      const same = cur && JSON.stringify(cur) === JSON.stringify(merged)
      if (!same) {
        stack.value = stack.value.slice(0, idx.value + 1)
        stack.value.push(merged)
        if (stack.value.length > 50) stack.value.shift()
        idx.value = stack.value.length - 1
      }
    }
    applyEntry(merged)
  }
  function back() {
    if (!canBack.value) return
    idx.value--
    applyEntry(stack.value[idx.value])
  }
  function forward() {
    if (!canForward.value) return
    idx.value++
    applyEntry(stack.value[idx.value])
  }
  function switchView(view: View) {
    const last = [...stack.value].reverse().find((s) => s.view === view)
    go(last && view !== 'agent' ? { ...last } : { view, mode: 'debug' })
  }
  function openRequest(id: string, mode: Mode = 'debug') {
    go({ view: 'apis', reqId: id, mode })
  }

  function toast(msg: string, kind: 'info' | 'err' = 'info') {
    const id = toastSeq++
    toasts.value.push({ id, msg, kind })
    setTimeout(() => (toasts.value = toasts.value.filter((x) => x.id !== id)), kind === 'err' ? 6000 : 2600)
  }
  function openModal(name: string, props: any = {}) {
    modal.value = { name, props }
  }
  function closeModal() {
    modal.value = null
  }

  async function saveSetting(key: string, value: string | boolean | number) {
    await dispatch('settings.save', { key, value })
  }
  async function setTheme(t: Theme) {
    theme.value = t
    document.documentElement.dataset.theme = t
    await saveSetting('ui.theme', t)
  }
  async function setLocale(l: Locale) {
    locale.value = l
    setLocaleValue(l)
    await saveSetting('ui.locale', l)
  }
  async function toggleSplit() {
    sideBySide.value = !sideBySide.value
    await saveSetting('ui.split', sideBySide.value ? 'horizontal' : 'vertical')
  }
  function applySettings(s: Record<string, string>) {
    theme.value = (s['ui.theme'] as Theme) || 'glacier'
    document.documentElement.dataset.theme = theme.value
    locale.value = (s['ui.locale'] as Locale) || 'zh-CN'
    setLocaleValue(locale.value)
    sideBySide.value = s['ui.split'] === 'horizontal'
    guard.value = {
      vuThreshold: Number(s['stress.vu_threshold'] || 100),
      breakerPct: Number(s['stress.breaker_pct'] || 30),
      confirmExternal: (s['stress.confirm_external'] ?? '1') === '1',
    }
  }

  function setDraft(r: RequestDef) {
    drafts[r.id] = clone(r)
  }
  function clearDraft(id: string) {
    delete drafts[id]
  }
  const isDirty = (id: string) => id in drafts

  return {
    nav, stack, idx, theme, locale, sideBySide, aiOpen, dragging, toasts, modal, drafts, mockDrafts, guard,
    canBack, canForward, go, back, forward, switchView, openRequest, toast, openModal, closeModal,
    setTheme, setLocale, toggleSplit, applySettings, setDraft, clearDraft, isDirty, saveSetting,
  }
})
