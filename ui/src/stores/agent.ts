import { defineStore } from 'pinia'
import { computed, ref } from 'vue'
import type { ApiOp } from '../api/types'
import { dispatch } from '../api/dispatch'
import { t } from '../i18n'
import { useApp } from './app'

export type SourceTab = 'code' | 'openapi' | 'doc' | 'postman'

export const useAgent = defineStore('agent', () => {
  const step = ref<1 | 2 | 3>(1)
  const tab = ref<SourceTab>('openapi')
  const pathInput = ref('')
  const urlInput = ref('')
  const specPath = ref('')
  const postmanPath = ref('')
  const docPath = ref('')
  const pasteInput = ref('')
  const preview = ref<any>(null)
  const title = ref('')
  const baseUrl = ref('')
  const origin = ref('openapi')
  const sourceLabel = ref('')
  const notes = ref<string[]>([])
  const skippedGateways = ref<string[]>([])
  const excludedCount = ref(0)
  const framework = ref('')
  const ops = ref<ApiOp[]>([])
  const selected = ref<Set<string>>(new Set())
  const moduleFilter = ref('')
  const search = ref('')
  const methodFilter = ref('')
  const outApis = ref(true)
  const outMock = ref(true)
  const supplement = ref('')
  const mergeMode = ref<'smart' | 'add_only' | 'new_folder'>('smart')
  const autoToken = ref(true)
  const draft = ref<any>(null)
  const result = ref<any>(null)
  const busy = ref(false)
  const openapiDoc = ref<any>(null)

  const modules = computed(() => {
    const m = new Map<string, number>()
    for (const o of ops.value) m.set(o.module || 'default', (m.get(o.module || 'default') ?? 0) + 1)
    return [...m.entries()].map(([name, n]) => ({ name, n }))
  })
  const key = (o: ApiOp) => `${o.method} ${o.path}`
  const visible = computed(() => {
    const q = search.value.trim().toLowerCase()
    return ops.value.filter(
      (o) =>
        (!moduleFilter.value || (o.module || 'default') === moduleFilter.value) &&
        (!methodFilter.value || o.method === methodFilter.value) &&
        (!q || o.name.toLowerCase().includes(q) || o.path.toLowerCase().includes(q) || o.controller.toLowerCase().includes(q) || o.summary.toLowerCase().includes(q)),
    )
  })

  function load(p: { title?: string; base_url?: string; operations: ApiOp[]; notes?: string[]; kind?: string }, label: string) {
    ops.value = p.operations
    title.value = p.title || 'Imported APIs'
    baseUrl.value = p.base_url || ''
    notes.value = p.notes ?? []
    origin.value = p.kind ?? 'openapi'
    sourceLabel.value = label
    selected.value = new Set(p.operations.map(key))
    moduleFilter.value = ''
    search.value = ''
    methodFilter.value = ''
    draft.value = null
    result.value = null
    step.value = 2
  }
  function reset() {
    step.value = 1
    ops.value = []
    selected.value = new Set()
    draft.value = null
    result.value = null
    preview.value = null
    openapiDoc.value = null
  }
  function toggle(o: ApiOp) {
    const k = key(o)
    const s = new Set(selected.value)
    if (s.has(k)) s.delete(k)
    else s.add(k)
    selected.value = s
  }
  function selectAllVisible() {
    const s = new Set(selected.value)
    visible.value.forEach((o) => s.add(key(o)))
    selected.value = s
  }
  function clearSelection() {
    selected.value = new Set()
  }
  /**
   * Handles paths dropped on the window (FR-01). A directory only goes to the read-only probe, so the
   * user still sees the confirmation card before any file content is read (ai.scanCode needs confirmed: true).
   * An OpenAPI, Postman or doc file switches to its tab, fills the path and parses it.
   */
  async function ingestDrop(paths: string[]) {
    const app = useApp()
    if (!paths.length || busy.value) return
    if (paths.length > 1) app.toast(t('agent.dropFirstOnly'))
    const p = paths[0]
    app.go({ view: 'agent', mode: 'debug' })
    step.value = 1
    preview.value = null
    busy.value = true
    try {
      const st = await dispatch('app.statPath', { path: p })
      if (st.kind === 'dir') {
        tab.value = 'code'
        pathInput.value = st.path
        preview.value = await dispatch('ai.scanPreview', { paths: [st.path] })
      } else if (st.type === 'openapi') {
        tab.value = 'openapi'
        specPath.value = st.path
        load(await dispatch('ai.parseDoc', { kind: 'openapi_file', content_or_path: st.path }), st.path)
      } else if (st.type === 'postman') {
        tab.value = 'postman'
        postmanPath.value = st.path
        load(await dispatch('ai.parseDoc', { kind: 'postman', content_or_path: st.path }), st.path)
      } else if (st.type === 'doc') {
        tab.value = 'doc'
        docPath.value = st.path
        load(await dispatch('ai.parseDoc', { kind: 'markdown', content_or_path: st.path }), st.path)
      } else {
        app.toast(t('agent.dropUnsupported', { n: st.name }), 'err')
      }
    } catch (e: any) {
      app.toast(e.message, 'err')
    } finally {
      busy.value = false
    }
  }
  const chosen = computed(() => ops.value.filter((o) => selected.value.has(key(o))))

  return {
    step, tab, pathInput, urlInput, specPath, postmanPath, docPath, pasteInput, preview, title, baseUrl, origin, sourceLabel, notes, skippedGateways, excludedCount, framework,
    ops, selected, moduleFilter, search, methodFilter, outApis, outMock, supplement, mergeMode, autoToken, draft, result, busy, openapiDoc,
    modules, visible, chosen, key, load, reset, toggle, selectAllVisible, clearSelection, ingestDrop,
  }
})
