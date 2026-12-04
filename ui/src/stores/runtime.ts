import { defineStore } from 'pinia'
import { reactive } from 'vue'
import type { SendResult } from '../api/types'
import { onEvent } from '../api/dispatch'

export interface StressLive {
  batch_id: string
  running: boolean
  ticks: any[]
  tick: any | null
  points: { t: number; qps: number; err_rate: number }[]
  summary: any | null
}

export const useRuntime = defineStore('runtime', () => {
  /** Last response per request id, kept while switching objects. */
  const responses = reactive<Record<string, SendResult | undefined>>({})
  const sending = reactive<Record<string, boolean>>({})
  const anomaly = reactive<Record<string, { results: any[]; batch_id: string; running: boolean; progress: number } | undefined>>({})
  /** Live stress state per owner key (request id or folder id). */
  const stress = reactive<Record<string, StressLive | undefined>>({})
  const owners: Record<string, string> = {}
  const suite = reactive<{ progress: any | null }>({ progress: null })

  function begin(owner: string, batch_id: string) {
    owners[batch_id] = owner
    stress[owner] = { batch_id, running: true, ticks: [], tick: null, points: [], summary: null }
  }
  let started = false
  async function initEvents() {
    if (started) return
    started = true
    await onEvent<any>('stress:tick', (tk) => {
      const o = owners[tk.batch_id]
      const live = o ? stress[o] : undefined
      if (!live) return
      live.tick = tk
      const last = live.points[live.points.length - 1]
      if (tk.point && (!last || last.t !== tk.point.t)) live.points.push({ t: tk.point.t, qps: tk.point.qps, err_rate: tk.point.err_rate })
      else if (last && tk.point) { last.qps = tk.point.qps; last.err_rate = tk.point.err_rate }
    })
    await onEvent<any>('stress:done', (d) => {
      const o = owners[d.batch_id]
      const live = o ? stress[o] : undefined
      if (!live) return
      live.running = false
      live.summary = d.summary
    })
    await onEvent<any>('anomaly:progress', (p) => {
      for (const k of Object.keys(anomaly)) { const a = anomaly[k]; if (a && a.batch_id === p.batch_id) a.progress = p.index / p.total }
    })
    await onEvent<any>('suite:progress', (p) => { suite.progress = p })
  }
  return { responses, sending, anomaly, stress, suite, begin, initEvents }
})