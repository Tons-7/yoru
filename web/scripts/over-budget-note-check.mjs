import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const ANIME = process.env.YORU_ANIME ?? '127230'
const SHOTS = process.env.SHOTS ?? '.'

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}
const until = async (fn, ms = 10_000) => {
  const end = Date.now() + ms
  while (Date.now() < end) {
    if (await fn()) return true
    await new Promise((r) => setTimeout(r, 150))
  }
  return false
}

const GB = 1 << 30
const HASH = 'f'.repeat(40)
let film = {
  infoHash: HASH, animeId: Number(ANIME), title: 'Big Film', name: '[Group] Big Film [1080p].mkv',
  episode: '1', episodes: ['1'], totalBytes: 8.5 * GB, bytesOnDisk: 8.5 * GB, percent: 100,
  pinned: true, kept: false, state: 'live',
}
const session = {
  animeId: Number(ANIME), episode: 1, title: film.name, source: 'torrent', infoHash: HASH,
  fileIndex: 0, streamUrl: 'http://127.0.0.1:1/nowhere', startAt: 0, player: 'browser',
}
const keeps = []

const browser = await chromium.launch()
const page = await browser.newPage({ viewport: { width: 1440, height: 900 } })
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))

await page.route('**/api/play', (route) => route.fulfill({ json: session }))
await page.route('**/api/cache', (route) => route.fulfill({ json: { budget: 5 * GB, bytes: 8.5 * GB, files: 1 } }))
await page.route('**/api/downloads', (route) => route.fulfill({ json: { items: [film], count: 1 } }))
await page.route(`**/api/downloads/${HASH}/keep`, (route) => {
  keeps.push(route.request().method())
  film = { ...film, kept: true }
  return route.fulfill({ json: { infoHash: HASH, kept: true } })
})

await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
const note = page.getByRole('status').filter({ hasText: 'bigger than' })
check(await until(() => note.isVisible()), 'the page says the release is bigger than the cache')
const text = (await note.innerText().catch(() => '')).replace(/\s+/g, ' ')
check(/8\.5 GB/.test(text) && /5(\.0)? GB cache/.test(text), 'it names both sizes', text)
await page.screenshot({ path: `${SHOTS}/over-budget-note.png` })

await note.getByRole('button', { name: 'Keep this episode' }).click()
check(await until(() => keeps.length === 1), 'Keep asks the server to keep the download', keeps.join(','))
check(await until(() => note.isVisible().then((v) => !v)), 'a kept download has no warning')

const reloadKnown = async () => {
  const known = Promise.all(['/api/cache', '/api/downloads'].map((path) =>
    page.waitForResponse((r) => new URL(r.url()).pathname === path, { timeout: 30_000 }))).then(() => true, () => false)
  await page.reload({ waitUntil: 'domcontentloaded' })
  return known
}
film = { ...film, kept: false, totalBytes: 2 * GB }
check(await reloadKnown(), 'opened again, the page asks for the cache and the downloads')
await new Promise((r) => setTimeout(r, 1500))
check(!(await note.isVisible()), 'a release that fits the cache gets no warning')

const part = (fileIndex, size) => ({
  epKey: String(fileIndex + 1), fileIndex, size, done: size, complete: true, kept: false, pinned: true, paused: false,
})
film = { ...film, episodes: ['1', '2', '3'], totalBytes: 9 * GB, parts: [part(0, 3 * GB), part(1, 3 * GB), part(2, 3 * GB)] }
check(await reloadKnown(), 'and again for a pack')
await new Promise((r) => setTimeout(r, 1500))
check(!(await note.isVisible()), 'a pack over the budget gives no warning when the episode itself fits')

const fileKeeps = []
await page.route(`**/api/downloads/${HASH}/files/*/keep`, (route) => {
  fileKeeps.push(route.request().url().split('/').at(-2))
  film = { ...film, parts: film.parts.map((p) => (p.fileIndex === 0 ? { ...p, kept: true } : p)) }
  return route.fulfill({ json: { infoHash: HASH, fileIndex: 0, kept: true } })
})
film = { ...film, totalBytes: 12 * GB, parts: [part(0, 6 * GB), part(1, 3 * GB), part(2, 3 * GB)] }
await page.reload({ waitUntil: 'domcontentloaded' })
check(await until(() => note.isVisible()), 'an episode bigger than the cache still gets the warning')
const packText = (await note.innerText().catch(() => '')).replace(/\s+/g, ' ')
check(/This episode is 6(\.0)? GB/.test(packText), 'it names the size of the episode, not of the pack', packText)
await note.getByRole('button', { name: 'Keep this episode' }).click()
check(await until(() => fileKeeps.length === 1), 'Keep this episode keeps one file', fileKeeps.join(','))
check(fileKeeps[0] === '0' && keeps.length === 1, 'the rest of the pack is left alone', `${fileKeeps} / ${keeps.length}`)
check(await until(() => note.isVisible().then((v) => !v)), 'the warning goes away')

const full = page.getByRole('status').filter({ hasText: 'Storage is full' })
check(!(await full.isVisible()), 'with room left there is no storage warning')
let room = { full: true, watched: 3, bytes: 4 * GB }
const cleared = []
let removes = 0
await page.route('**/api/cache/full?*', (route) => route.fulfill({ json: room }))
await page.route('**/api/cache/room', (route) => {
  cleared.push(route.request().postDataJSON().animeId)
  if (removes) room = { full: false }
  return route.fulfill({ json: { removed: removes } })
})
await page.reload({ waitUntil: 'domcontentloaded' })
check(await until(() => full.isVisible()), 'when nothing more fits, the page says storage is full')
const fullText = (await full.innerText().catch(() => '')).replace(/\s+/g, ' ')
check(/the 3 episodes you've watched here frees 4\.0 GB/.test(fullText), 'it says what removing the watched ones frees', fullText)
check(cleared.length === 0, 'nothing is removed without a press')
await full.getByRole('button', { name: 'Remove 3 watched' }).click()
check(await until(() => full.getByText('Nothing could be removed').isVisible()), 'a removal that did nothing says so')
removes = 3
await full.getByRole('button', { name: 'Remove 3 watched' }).click()
check(await until(() => full.isVisible().then((v) => !v)), 'once there is room the warning goes away')
check(cleared.length === 2 && cleared.every((id) => id === Number(ANIME)), 'only this show was asked for', cleared.join(','))
room = { full: true, watched: 0, bytes: 0 }
await page.reload({ waitUntil: 'domcontentloaded' })
check(await until(() => full.isVisible()), 'with nothing watched it still says storage is full')
check(!(await full.getByRole('button').count()) && (await full.getByRole('link', { name: 'Storage limit' }).isVisible()), 'and offers only the storage limit')
room = { full: false, watched: 2, bytes: 3 * GB, freeBytes: 1.5 * GB, drive: 'D:' }
await page.reload({ waitUntil: 'domcontentloaded' })
const low = page.getByRole('status').filter({ hasText: 'episodes stop loading' })
check(await until(() => low.isVisible()), 'a nearly full drive warns although the budget has room')
const lowText = (await low.innerText().catch(() => '')).replace(/\s+/g, ' ')
check(/D: has only 1\.5 GB free/.test(lowText) && /the 2 episodes you've watched here frees 3\.0 GB/.test(lowText), 'it names the drive and what removing frees', lowText)
check((await low.getByRole('button', { name: 'Remove 2 watched' }).isVisible()) && (await low.getByRole('link', { name: 'Free space' }).isVisible()), 'with both ways to make room')
check(cleared.length === 2, 'and removes nothing by itself', cleared.join(','))

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures ? `\n${failures} FAILED` : '\nall passed')
process.exit(failures ? 1 : 0)
