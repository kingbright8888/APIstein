// First-batch main flow on the packaged desktop app:
// import local OpenAPI -> pick endpoints -> create + start Mock -> send -> redacted history in SQLite
// -> restart the app -> history survives -> replay.
import { DatabaseSync } from 'node:sqlite'
import { join } from 'node:path'
import { launch, check, shot, sleep, ROOT, dispatch } from './lib.mjs'

const exe = process.env.EXE ?? 'H:\\apistein-target\\debug\\apistein.exe'
const dataDir = process.env.DATA ?? 'H:\\apistein-e2e\\golden'
const spec = join(ROOT, 'fixtures', 'orders.openapi.json')
const t = (id) => `[data-testid="${id}"]`

console.log('== run 1: fresh data directory')
let app = await launch({ exe, dataDir, fresh: true })
let page = app.page
try {
  await page.click(t('act-agent'))
  await page.click(t('tab-openapi'))
  await page.fill(t('spec-path'), spec)
  await page.click(t('spec-read'))
  await page.waitForSelector(t('op-row'))
  check((await page.locator(t('op-row')).count()) === 5, 'step 2 lists the 5 operations of the fictional order spec')
  await shot(page, 'golden-1-select')
  await page.locator(t('op-row'), { hasText: 'Cancel order' }).locator(t('op-check')).click()
  check((await page.textContent(t('chosen-count'))).includes('4'), 'unticking one operation leaves 4 selected')
  await page.click(t('build-offline'))
  await page.waitForSelector(t('diff-card'))
  check((await page.locator(t('diff-card')).count()) === 4, 'step 3 shows 4 review cards')
  check((await page.textContent(t('sum-new'))).includes('4'), 'all 4 are marked as new')
  check(await page.locator(t('login-hint')).isVisible(), 'login token chain suggestion is offered')
  await shot(page, 'golden-2-review')
  await page.click(t('apply-bundle'))
  await page.waitForSelector(t('apply-result'))
  check((await page.textContent(t('mock-started'))).includes('4321'), 'Mock started on :4321')
  await shot(page, 'golden-3-applied')

  // open the first generated request (login), send, then create order
  await page.click(t('act-apis'))
  await page.waitForSelector(t('api-item'))
  await page.locator(t('api-item'), { hasText: 'Buyer login' }).click()
  await page.click(t('send'))
  await page.waitForSelector(t('res-meta'))
  check((await page.textContent(t('res-meta'))).includes('200'), 'login returns 200 from the real Mock')
  await page.locator(t('api-item'), { hasText: 'Create order' }).click()
  await page.click(t('send'))
  await page.waitForFunction(() => document.querySelector('[data-testid="res-meta"]')?.textContent?.includes('201'))
  check(true, 'create order returns 201 using the extracted token')
  await page.click(t('res-asserts'))
  check((await page.locator(t('assert-result')).count()) >= 2, 'generated assertions were evaluated')
  await page.click(t('res-raw'))
  const raw = await page.textContent(t('raw-request'))
  check(raw.includes('Authorization: [REDACTED]'), 'raw request view shows the credential as [REDACTED]')
  await page.click(t('res-body'))
  await shot(page, 'golden-4-debug')

  // history list + snapshot
  await page.click(t('act-history'))
  await page.waitForSelector(t('hist-row'))
  check((await page.locator(t('hist-row')).count()) >= 2, 'history center lists both sends')
  await page.locator(t('hist-row'), { hasText: 'Create order' }).first().click()
  await page.waitForSelector(t('snap-url'))
  const preview = await page.textContent(t('hist-preview'))
  check(preview.includes('[REDACTED]') && !preview.includes('demo-access-token-0001'), 'snapshot preview is redacted')
  await shot(page, 'golden-5-history')
  await page.click(t('hist-replay'))
  await page.waitForSelector(t('replay-result'))
  check((await page.textContent(t('replay-result'))).includes('201'), 'replay returns 201')
  await sleep(300)
} finally {
  await app.close()
}

console.log('== SQLite check (read from the data file, outside the app)')
{
  const db = new DatabaseSync(join(dataDir, 'apistein.sqlite3'), { readOnly: true })
  const rows = db.prepare("SELECT id, request_name, status, req_headers_json, resp_body, run_kind, replay_of FROM request_history ORDER BY ts_ms").all()
  check(rows.length >= 3, `request_history has ${rows.length} rows (2 sends + 1 replay)`)
  const create = rows.find((r) => r.request_name === 'Create order' && !r.replay_of)
  check(create && create.status === 201, 'the Create order snapshot is stored with status 201')
  check(create.req_headers_json.includes('[REDACTED]') && !create.req_headers_json.includes('demo-access-token'), 'Authorization is stored as [REDACTED]')
  const login = rows.find((r) => r.request_name === 'Buyer login')
  check(!login.resp_body.includes('demo-access-token-0001'), 'access token in the login response is redacted before storage')
  check(db.prepare('PRAGMA user_version').get().user_version === 4, 'user_version is 4')
  check(rows.some((r) => r.replay_of), 'the replay row references its source snapshot')
  const mocks = db.prepare('SELECT count(*) c FROM mock_log').get().c
  check(mocks >= 3, `Mock inbound log has ${mocks} rows`)
  db.close()
}

console.log('== run 2: restart the app on the same data directory')
app = await launch({ exe, dataDir, fresh: false })
page = app.page
try {
  await page.click(t('act-history'))
  await page.waitForSelector(t('hist-row'))
  check((await page.locator(t('hist-row')).count()) >= 3, 'history is still there after the restart')
  await page.locator(t('hist-row'), { hasText: 'Create order' }).last().click()
  await page.waitForSelector(t('snap-url'))
  check((await page.textContent(t('hist-preview'))).includes('201'), 'the stored snapshot opens after the restart')
  // mock is stopped after a restart; start it from the Mock view, then replay
  await page.click(t('act-mock'))
  await page.waitForSelector(t('mock-service'))
  check((await page.textContent(t('status-mock'))).includes('0'), 'status bar shows 0 running Mock services after restart')
  await page.locator(`${t('mock-service')} input[type=checkbox]`).first().evaluate((el) => el.click())
  await page.waitForFunction(() => document.querySelector('[data-testid="status-mock"]')?.textContent?.includes('1'))
  await page.click(t('act-history'))
  await page.waitForSelector(t('hist-row'))
  await page.locator(t('hist-row'), { hasText: 'Create order' }).last().click()
  await page.click(t('hist-replay'))
  await page.waitForSelector(t('replay-result'))
  check((await page.textContent(t('replay-result'))).includes('201'), 'replay after restart returns 201 from the restarted Mock')
  await shot(page, 'golden-6-after-restart')
} finally {
  await app.close()
}
console.log('GOLDEN PATH OK')
