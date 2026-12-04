import { defineStore } from 'pinia'
import { computed, ref } from 'vue'
import { dispatch, onEvent } from '../api/dispatch'
import type { Dataset, Environment, Folder, MockService, RequestDef } from '../api/types'
import { clone } from '../api/types'
import { useApp } from './app'
import { useRuntime } from './runtime'

export const useWorkspace = defineStore('workspace', () => {
  const folders = ref<Folder[]>([])
  const requests = ref<RequestDef[]>([])
  const envs = ref<Environment[]>([])
  const services = ref<MockService[]>([])
  const datasets = ref<Dataset[]>([])
  const settings = ref<Record<string, string>>({})
  const status = ref<{ sqlite_ready: boolean; db_version: number; mock_running: { id: string; name: string; port: number }[]; datasets: number; requests: number; history: number }>({
    sqlite_ready: false, db_version: 0, mock_running: [], datasets: 0, requests: 0, history: 0,
  })
  const dataDir = ref('')
  const mockLogs = ref<any[]>([])
  const stressFrames = ref<any[]>([])
  let booted = false

  const activeEnv = computed(() => envs.value.find((e) => e.is_active) ?? null)
  const requestById = (id?: string | null) => requests.value.find((r) => r.id === id) ?? null
  const routeById = (id?: string | null) => {
    for (const s of services.value) for (const r of s.routes) if (r.id === id) return { route: r, service: s }
    return null
  }
  const baseUrlOf = computed(() => {
    const v = activeEnv.value?.vars.find((x) => x.key === 'baseUrl')
    return v?.value ?? ''
  })

  async function loadSettings() {
    const r = await dispatch('settings.get')
    settings.value = r.settings
    dataDir.value = r.data_dir
    useApp().applySettings(r.settings)
    return r
  }
  async function loadCollection() {
    const r = await dispatch('collection.list')
    folders.value = r.folders
    requests.value = r.requests
  }
  async function loadEnvs() {
    envs.value = (await dispatch('env.list')).environments
  }
  async function loadMock() {
    services.value = (await dispatch('mock.listServices')).services
  }
  async function loadDatasets() {
    datasets.value = (await dispatch('dataset.list')).datasets ?? []
  }
  async function loadStatus() {
    status.value = await dispatch('app.status')
  }
  async function refreshAll() {
    await Promise.all([loadCollection(), loadEnvs(), loadMock(), loadDatasets().catch(() => {}), loadStatus()])
  }

  async function boot() {
    if (booted) return
    booted = true
    await loadSettings()
    await refreshAll()
    await useRuntime().initEvents()
    await onEvent<any>('mock:log', (l) => {
      mockLogs.value = [l, ...mockLogs.value].slice(0, 300)
    })
    await onEvent<any>('mock:status', () => {
      loadMock()
      loadStatus()
    })
    await onEvent<any>('mock:preset', (p) => {
      for (const s of services.value) for (const r of s.routes) if (r.id === p.route_id) r.chaos_preset = p.preset
    })
  }

  async function persistRequest(def: RequestDef): Promise<RequestDef> {
    const saved = (await dispatch('collection.saveRequest', { request: def })) as RequestDef
    const i = requests.value.findIndex((r) => r.id === saved.id)
    if (i >= 0) requests.value[i] = saved
    else requests.value.push(saved)
    return clone(saved)
  }

  async function setActiveEnv(id: string) {
    await dispatch('env.setActive', { id })
    await loadEnvs()
  }

  return {
    folders, requests, envs, services, datasets, settings, status, dataDir, mockLogs, stressFrames,
    activeEnv, baseUrlOf, requestById, routeById,
    loadSettings, loadCollection, loadEnvs, loadMock, loadDatasets, loadStatus, refreshAll, boot,
    persistRequest, setActiveEnv,
  }
})
