import type { KV, RequestDef } from './api/types'

export function encodeQuery(v: string): string {
  return encodeURIComponent(v).replace(/%7B%7B/gi, '{{').replace(/%7D%7D/gi, '}}').replace(/%24/g, '$').replace(/%2C/g, ',')
}

export function queryPairs(url: string): KV[] {
  const q = url.split('#')[0].split('?')[1]
  if (!q) return []
  return q.split('&').filter(Boolean).map((p) => {
    const i = p.indexOf('=')
    const k = i < 0 ? p : p.slice(0, i)
    const v = i < 0 ? '' : p.slice(i + 1)
    let dv = v
    try { dv = decodeURIComponent(v) } catch { /* keep raw value */ }
    return { key: k, value: dv, enabled: true, desc: '' }
  })
}

/** URL edited by hand: rebuild the query params, keep path params and disabled rows (FR-18). */
export function applyUrl(r: RequestDef, url: string) {
  r.url = url
  const disabled = r.params.filter((p) => !p.enabled && p.desc !== 'path')
  const names = [...url.split('?')[0].matchAll(/\{([A-Za-z_][\w-]*)\}/g)].map((m) => m[1]).filter((n) => n !== 'baseUrl')
  const path: KV[] = names.map((n) => r.params.find((p) => p.desc === 'path' && p.key === n) ?? { key: n, value: '', enabled: true, desc: 'path' })
  r.params = [...path, ...queryPairs(url), ...disabled]
}

/** Params edited in the table: rewrite the query string of the URL. */
export function applyParams(r: RequestDef) {
  const base = r.url.split('?')[0]
  const q = r.params.filter((p) => p.enabled && p.desc !== 'path' && p.key).map((p) => `${p.key}=${encodeQuery(p.value)}`)
  r.url = base + (q.length ? '?' + q.join('&') : '')
}