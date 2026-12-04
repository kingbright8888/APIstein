// Lists t('key') literals used in src and compares them with the zh/en dictionaries.
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join } from 'node:path'

function walk(dir, out = []) {
  for (const f of readdirSync(dir)) {
    const p = join(dir, f)
    if (statSync(p).isDirectory()) walk(p, out)
    else if (/\.(vue|ts)$/.test(f) && !p.includes(join('src', 'i18n'))) out.push(p)
  }
  return out
}
const used = new Set()
for (const f of walk('src')) {
  const s = readFileSync(f, 'utf8')
  for (const m of s.matchAll(/\bt\(\s*'([A-Za-z0-9_.]+)'/g)) used.add(m[1])
  for (const m of s.matchAll(/\bt\(\s*"([A-Za-z0-9_.]+)"/g)) used.add(m[1])
}
function dictKeys(file) {
  const s = readFileSync(file, 'utf8')
  return new Set([...s.matchAll(/(?:^|,)\s*'([A-Za-z0-9_.]+)'\s*:/gm)].map((m) => m[1]))
}
const zh = dictKeys('src/i18n/zh.ts')
const en = dictKeys('src/i18n/en.ts')
// keys built at runtime, e.g. t('nav.' + view)
const DYNAMIC = ['hist.debug', 'hist.anomaly', 'hist.stress', 'hist.mock', 'nav.agent', 'nav.apis', 'nav.mock', 'nav.history', 'nav.monitor', 'nav.settings', 'preset.normal', 'preset.slow', 'preset.jitter', 'preset.once503', 'preset.danger35', 'preset.timeout']
const extra = [...DYNAMIC, ...(process.env.EXTRA_KEYS ?? '').split(',').filter(Boolean)]
for (const k of extra) used.add(k)
for (const k of [...used]) if (k.endsWith('.')) used.delete(k)
const missZh = [...used].filter((k) => !zh.has(k))
const missEn = [...used].filter((k) => !en.has(k))
const onlyZh = [...zh].filter((k) => !en.has(k))
const onlyEn = [...en].filter((k) => !zh.has(k))
console.log(`used=${used.size} zh=${zh.size} en=${en.size}`)
if (missZh.length) console.log('MISSING zh:', missZh.join(' '))
if (missEn.length) console.log('MISSING en:', missEn.join(' '))
if (onlyZh.length) console.log('ONLY zh:', onlyZh.join(' '))
if (onlyEn.length) console.log('ONLY en:', onlyEn.join(' '))
if (process.argv.includes('--list')) console.log([...used].sort().join('\n'))
process.exit(missZh.length || missEn.length || onlyZh.length || onlyEn.length ? 1 : 0)