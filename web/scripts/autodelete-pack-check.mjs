import { execFileSync, spawn } from 'node:child_process'
import { mkdirSync, readdirSync, readFileSync } from 'node:fs'
import { createInterface } from 'node:readline'
import { join } from 'node:path'
import { DatabaseSync } from 'node:sqlite'
import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const ANIME = Number(process.env.YORU_ANIME ?? 127230)
const LIB = process.env.YORU_LIB
const REPO = process.env.YORU_REPO
const SHOTS = process.env.SHOTS ?? join(LIB, '..', 'shots')
const PORT = Number(new URL(BASE).port)
const PEER_PORT = PORT === 4399 ? 4341 : PORT - 60
const SEED_PORT = PEER_PORT + 1000
const EPISODES = 3
mkdirSync(SHOTS, { recursive: true })

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const until = async (fn, ms = 30_000) => {
  const end = Date.now() + ms
  while (Date.now() < end) {
    if (await Promise.resolve().then(fn).catch(() => false)) return true
    await sleep(250)
  }
  return false
}
const get = async (p) => (await fetch(BASE + p)).json()
const post = (p, b) =>
  fetch(BASE + p, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(b ?? {}) })

const scratch = join(LIB, '..')
const onDisk = () => {
  const found = new Set()
  const walk = (dir) => {
    for (const e of readdirSync(dir, { withFileTypes: true })) {
      if (e.isDirectory()) {
        if (e.name !== 'swarm') walk(join(dir, e.name))
      } else {
        const m = e.name.match(/^\[E2E\].* - (\d+) \[1080p\]\.mkv$/)
        if (m) found.add(Number(m[1]))
      }
    }
  }
  walk(scratch)
  return [...found].sort()
}
const pack = async () => ((await get('/api/downloads')).items ?? []).find((d) => d.infoHash === hash)
const parts = async () => (await pack())?.parts ?? []
const keptEps = async () => (await parts()).filter((p) => p.kept).map((p) => Number(p.epKey)).sort()

await until(async () => (await fetch(`${BASE}/api/setup`)).ok, 60_000)
const title = (await get(`/api/anime/${ANIME}`)).title

const settleNewInstall = () => {
  const db = new DatabaseSync(process.env.YORU_DB)
  db.exec("PRAGMA busy_timeout = 5000; UPDATE setting SET value = '' WHERE key = 'cache.previous_database'")
  db.close()
}
settleNewInstall()

const swarm = spawn('go', ['run', './scripts/e2e-swarm', '-pack',
  '-src', join(LIB, 'Yoru Test Show - 01.mkv'), '-dir', join(scratch, 'swarm'), '-title', title,
  '-count', String(EPISODES), '-listen', String(SEED_PORT), '-peer', `127.0.0.1:${PEER_PORT}`,
  '-http', `127.0.0.1:${PORT + 2000}`,
], { cwd: REPO, stdio: ['ignore', 'pipe', 'inherit'], detached: process.platform !== 'win32' })
const killSwarm = () => {
  try {
    if (process.platform === 'win32') execFileSync('taskkill', ['/PID', String(swarm.pid), '/T', '/F'], { stdio: 'ignore' })
    else process.kill(-swarm.pid, 'SIGKILL')
  } catch {}
}
process.on('exit', killSwarm)
const seeded = await new Promise((resolve) => {
  const lines = createInterface({ input: swarm.stdout })
  const timer = setTimeout(() => resolve(null), 180_000)
  lines.on('line', (line) => {
    if (!line.startsWith('{')) return
    const msg = JSON.parse(line)
    if (msg.ready) {
      clearTimeout(timer)
      resolve(msg.torrents[0])
    }
  })
})
check(!!seeded, 'the swarm seeds one pack of every episode')
if (!seeded) process.exit(1)
const hash = seeded.infoHash.toLowerCase()

await post('/api/prefs', { key: 'cache.autodelete', value: 'off' })
for (let ep = 1; ep <= EPISODES; ep++) {
  const res = await post('/api/download/release', { animeId: ANIME, episode: ep, infoHash: hash, title: seeded.title })
  check(res.ok, `episode ${ep} downloads from the pack`, String(res.status))
}
const complete = await until(async () => {
  const p = await parts()
  return p.length === EPISODES && p.every((x) => x.complete)
}, 300_000)
check(complete, 'the whole pack downloads', JSON.stringify((await parts()).map((p) => [p.epKey, p.complete])))
check(onDisk().join() === '1,2,3', 'all three episodes are on disk', onDisk().join())
for (const ep of [1, 2, 3]) {
  if ((await keptEps()).includes(ep)) await post(`/api/downloads/${hash}/files/${(await parts()).find((p) => Number(p.epKey) === ep).fileIndex}/unkeep`)
}
check((await keptEps()).length === 0, 'none of them is kept to start with', (await keptEps()).join())
for (const ep of [1, 2]) await post('/api/watched', { animeId: ANIME, episode: ep })

const browser = await chromium.launch()
const page = await browser.newPage({ viewport: { width: 1440, height: 900 } })
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))

await page.goto(`${BASE}/downloads`, { waitUntil: 'domcontentloaded' })
const panelMenu = page.getByRole('combobox', { name: 'Auto-delete watched' }).first()
await panelMenu.waitFor({ timeout: 20_000 })
await panelMenu.click()
await page.getByRole('option', { name: 'Right after watching' }).click()
const ask = page.getByRole('group', { name: 'Already watched episodes' })
check(await ask.isVisible().catch(() => false) || await until(() => ask.isVisible(), 5000), 'Downloads asks before deleting what is already watched')
check(/2 watched episodes are here already/.test(await ask.innerText().catch(() => '')), 'and counts the two watched ones', await ask.innerText().catch(() => ''))
check(/\((?!0 B)[\d.]+ [KMG]?B\)/.test(await ask.innerText().catch(() => '')), 'with the size they take', await ask.innerText().catch(() => ''))
await page.screenshot({ path: join(SHOTS, 'autodelete-ask-downloads.png') })
await ask.getByRole('button', { name: 'Keep them' }).click()
check(await until(async () => (await keptEps()).join() === '1,2', 10_000), 'Keep them marks just those two episodes kept', (await keptEps()).join())
check(await until(async () => (await get('/api/prefs')).effective?.['cache.autodelete'] === 'now', 10_000), 'and turns auto-delete on')
await sleep(3000)
check(onDisk().join() === '1,2,3', 'nothing is deleted', onDisk().join())

await post('/api/prefs', { key: 'cache.autodelete', value: 'off' })
const one = (await parts()).find((p) => p.epKey === '1')
await post(`/api/downloads/${hash}/files/${one.fileIndex}/unkeep`)

await page.goto(`${BASE}/settings?tab=Storage`, { waitUntil: 'domcontentloaded' })
const settingsMenu = page.getByRole('combobox', { name: 'Auto-delete watched' }).first()
await settingsMenu.waitFor({ timeout: 20_000 })
await settingsMenu.click()
await page.getByRole('option', { name: 'Right after watching' }).click()
check(await until(() => ask.isVisible(), 5000), 'Settings asks too')
check(/1 watched episode is here already/.test(await ask.innerText().catch(() => '')), 'counting only the one no longer kept', await ask.innerText().catch(() => ''))
await page.screenshot({ path: join(SHOTS, 'autodelete-ask-settings.png') })
await ask.getByRole('button', { name: 'Delete them' }).click()
const heldEps = async () => (await parts()).map((p) => Number(p.epKey)).sort().join()
check(await until(async () => (await heldEps()) === '2,3', 30_000), 'Delete them takes that episode out of the pack', await heldEps())
check(!!(await pack()), 'the pack itself stays for the episodes left')

await post('/api/watched', { animeId: ANIME, episode: 3 })
check(await until(async () => (await heldEps()) === '2', 30_000), 'watching the next one deletes it from the pack too', await heldEps())
check((await keptEps()).join() === '2', 'the kept one is still kept', (await keptEps()).join())

await page.goto(`${BASE}/settings?tab=Storage`, { waitUntil: 'domcontentloaded' })
await settingsMenu.waitFor({ timeout: 20_000 })
await settingsMenu.click()
await page.getByRole('option', { name: 'Off' }).click()
await settingsMenu.click()
await page.getByRole('option', { name: 'Once two more are watched' }).click()
await sleep(1500)
check(!(await ask.isVisible().catch(() => false)), 'with nothing watched left to go, it does not ask')

check(errors.length === 0, 'no page errors', errors.join(' | '))
console.log('\nserver log, deletion-related lines:')
for (const l of readFileSync(join(scratch, 'server.log'), 'utf8').split('\n')) {
  if (/removed|evict|auto-delete|watched episodes|remove file|pack/i.test(l)) console.log('  ' + l.replace(/^time=\S+ /, '').slice(0, 240))
}
await browser.close()
killSwarm()
console.log(failures ? `\n${failures} FAILED` : '\nall passed')
process.exit(failures ? 1 : 0)
