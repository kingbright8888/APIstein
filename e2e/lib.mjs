// Launches the real APIstein exe with WebView2 remote debugging and drives the real UI over CDP.
// Every UI action goes through the app's own Tauri `invoke('dispatch')`; nothing is stubbed.
import { chromium } from 'playwright-core'
import { spawn, execSync } from 'node:child_process'
import { mkdirSync, rmSync, existsSync } from 'node:fs'
import { join, resolve } from 'node:path'
import http from 'node:http'

export const ROOT = resolve(import.meta.dirname, '..')
export const SHOTS = join(ROOT, 'docs', 'screenshots')
mkdirSync(SHOTS, { recursive: true })

function getJson(url) {
  return new Promise((res, rej) => {
    http.get(url, (r) => { let b = ''; r.on('data', (c) => (b += c)); r.on('end', () => { try { res(JSON.parse(b)) } catch (e) { rej(e) } }) }).on('error', rej)
  })
}
export const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

export async function launch({ exe, dataDir, port = 9333, fresh = false, size = [1440, 900] }) {
  if (fresh && existsSync(dataDir)) rmSync(dataDir, { recursive: true, force: true })
  if (process.env.NO_DATA_ENV !== '1') mkdirSync(dataDir, { recursive: true })
  const env = { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}` }
  // NO_DATA_ENV=1 exercises the release default: data\ next to the exe
  if (process.env.NO_DATA_ENV !== '1') { env.APISTEIN_DATA_DIR = dataDir } else { delete env.APISTEIN_DATA_DIR }
  const child = spawn(exe, [], { env, stdio: 'ignore', detached: false })
  let ok = false
  for (let i = 0; i < 80; i++) {
    try { await getJson(`http://127.0.0.1:${port}/json/version`); ok = true; break } catch { await sleep(250) }
  }
  if (!ok) { child.kill(); throw new Error('WebView2 debug port did not open') }
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`)
  const ctx = browser.contexts()[0]
  let page = ctx.pages()[0]
  for (let i = 0; i < 40 && !page; i++) { await sleep(250); page = ctx.pages()[0] }
  await page.waitForSelector('[data-testid="app-shell"]', { timeout: 20000 })
  await page.setViewportSize({ width: size[0], height: size[1] }).catch(() => {})
  return { child, browser, page, pid: child.pid, close: () => closeApp(child, browser) }
}

export async function closeApp(child, browser) {
  try { await browser.close() } catch { /* ignore */ }
  try { execSync(`taskkill /PID ${child.pid}`, { stdio: 'ignore' }) } catch { /* already gone */ }
  for (let i = 0; i < 40; i++) {
    try { process.kill(child.pid, 0); await sleep(250) } catch { return }
  }
  try { execSync(`taskkill /F /PID ${child.pid}`, { stdio: 'ignore' }) } catch { /* ignore */ }
}

/** Calls the engine exactly like the UI does. */
export async function dispatch(page, action, payload = {}) {
  return page.evaluate(async ([a, p]) => {
    try { return { ok: true, data: await window.__TAURI_INTERNALS__.invoke('dispatch', { action: a, payload: p }) } } catch (e) { return { ok: false, error: e } }
  }, [action, payload])
}

export function check(cond, msg) {
  if (!cond) { console.error('  ✗ FAIL:', msg); process.exitCode = 1; throw new Error('check failed: ' + msg) }
  console.log('  ✓', msg)
}

export async function shot(page, name) {
  const p = join(SHOTS, name + '.png')
  await page.screenshot({ path: p })
  console.log('  📷', p)
}
