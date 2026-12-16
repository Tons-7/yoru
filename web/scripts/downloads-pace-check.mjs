import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}

const MB = 1 << 20
const part = (animeId, size, done, extra = {}) => ({
  animeId, epKey: '1', fileIndex: 0, size, done, complete: false, kept: true, pinned: false, paused: false, ...extra,
})
const items = [
  {
    infoHash: 'aaaa', animeId: 1, title: 'Crown Handler 1', name: '[SubsPlease] Princess Principal - Crown Handler - 01 (1080p).mkv',
    episodes: ['1'], episode: '1', totalBytes: 3000 * MB, bytesOnDisk: 300 * MB, percent: 10, pinned: false, kept: true,
    state: 'live', paused: false, mbps: 6, peers: 6, group: 'SubsPlease', resolution: '1080p',
    parts: [part(1, 3000 * MB, 300 * MB)],
  },
  {
    infoHash: 'old0', animeId: 2, title: 'Crown Handler 2', name: 'Princess Principal Crown Handler 02 [BDRip 1080p x264 FLAC] [Dual-Audio].mkv',
    episodes: ['1'], episode: '1', totalBytes: 5000 * MB, bytesOnDisk: 0, percent: 0, pinned: false, kept: true,
    state: 'live', paused: true, resolution: '1080p',
    parts: [part(2, 5000 * MB, 0, { paused: true })],
  },
  {
    infoHash: 'pdpd', animeId: 4, title: 'Picture Drama', name: '[Kametsu] Princess Principal - Picture Dramas (BD 1080p Hi10 FLAC)',
    episodes: ['1'], episode: '1', totalBytes: 180 * MB, bytesOnDisk: 12 * MB, percent: 7, pinned: false, kept: true,
    state: 'live', paused: false, mbps: 0.3, peers: 1, group: 'Kametsu', resolution: '1080p', files: 7,
    parts: [{ ...part(4, 180 * MB, 12 * MB), fileIndex: 3 }],
  },
]
const pack = {
  infoHash: 'pack', animeId: 5, title: 'Lighthouse Keepers', name: '[Kametsu] Lighthouse Keepers (BD 1080p Hi10 FLAC)',
  episodes: ['1', '2'], episode: '1-2', totalBytes: 2400 * MB, bytesOnDisk: 600 * MB, percent: 25, pinned: false, kept: true,
  state: 'live', paused: false, mbps: 8, peers: 12, group: 'Kametsu', resolution: '1080p', files: 2,
  parts: [{ ...part(5, 1200 * MB, 600 * MB) }, { ...part(5, 1200 * MB, 0), epKey: '2', fileIndex: 1 }],
}
items.push(pack)
const queued = [
  { animeId: 1, epKey: '1', episode: 1, state: 'active', title: 'Crown Handler 1' },
  {
    animeId: 2, epKey: '1', episode: 1, state: 'active', title: 'Crown Handler 2', infoHash: 'new0',
    release: '[SubsPlease] Princess Principal - Crown Handler - 02 (1080p).mkv',
  },
  { animeId: 3, epKey: '1', episode: 1, state: 'pending', title: 'Crown Handler 3' },
]

const browser = await chromium.launch()
const page = await browser.newPage({ viewport: { width: 1440, height: 900 } })
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))
const shown = { items, queued }
await page.route('**/api/download/queue', (route) => route.fulfill({ json: { items: shown.queued, waiting: {}, paused: false } }))
await page.route('**/api/downloads', (route) => {
  for (const p of shown.growing ?? []) p.done += 20 * MB
  return route.fulfill({ json: { items: shown.items, count: shown.items.length } })
})
const calls = []
await page.route(/\/api\/downloads\/pdpd\//, (route) => {
  calls.push(new URL(route.request().url()).pathname)
  return route.fulfill({ json: { ok: true } })
})
const setPace = (value) =>
  page.request.post(`${BASE}/api/prefs`, { data: { key: 'downloads.parallel', value } })
await setPace('1')

await page.goto(`${BASE}/downloads`, { waitUntil: 'domcontentloaded' })
const main = page.locator('main')
await main.getByText('Downloading', { exact: true }).waitFor({ timeout: 10_000 })
await page.waitForTimeout(300)

const pace = main.getByRole('combobox', { name: 'Downloads at once' })
check(await pace.isVisible(), 'the Downloading header carries the downloads-at-once control')
check(/One at a time/.test(await pace.innerText()), 'and says the current pace', await pace.innerText())
check(await main.getByText('plus 1 alongside').isVisible(), 'queue downloads past the pace count as alongside, a download outside the queue does not')

const text = await main.innerText()
check(!/BDRip 1080p x264 FLAC/.test(text), 'a copy being replaced does not wait in line', text.slice(0, 300))
check(/Chosen: \[SubsPlease\] Princess Principal - Crown Handler - 02/.test(text), 'the episode shows the release it is fetching')

const drama = main.locator('li', { hasText: 'Picture Drama' }).first()
check(/Episode 1|episode 1/.test(await drama.innerText()), 'one episode of a many-file torrent gets an episode row', (await drama.innerText()).slice(0, 80))
await drama.getByRole('button', { name: /^Pause/ }).first().click()
check(await until(async () => calls.length > 0), 'pausing it asks for something')
check(calls.some((c) => c === '/api/downloads/pdpd/files/3/pause') && !calls.includes('/api/downloads/pdpd/pause'),
  'and pauses only that episode, not the torrent its later episodes will come from', calls.join(' | '))

await pace.click()
await page.getByRole('option', { name: 'Up to 3 at a time' }).click()
check(await until(() => pace.innerText().then((t) => /Up to 3 at a time/.test(t))), 'picking a pace saves it and shows it')
check(await until(() => main.getByText(/alongside/).count().then((n) => n === 0)), 'three downloads under a pace of three are no longer extra')
const saved = await (await page.request.get(`${BASE}/api/prefs`)).json()
check(saved.effective?.['downloads.parallel'] === '3', 'the setting itself changed', JSON.stringify(saved.effective?.['downloads.parallel']))

const packRow = (n) => main.locator('li').filter({ hasText: 'Lighthouse Keepers' }).filter({ hasText: new RegExp(`Episode ${n}(?!\\d)`) }).last()
const second = await packRow(2).innerText({ timeout: 5000 }).catch(async () => `no row; page: ${(await main.innerText()).replace(/\s+/g, ' ').slice(0, 900)}`)
check(/Next in this pack, after episode 1/.test(second), "a pack's second episode says it comes after the first", second.replace(/\s+/g, ' ').slice(0, 900))
check(!/peers?\b/.test(second) && !/about .* left/i.test(second), 'and shows no speed, peers or time left it is not getting', second.replace(/\s+/g, ' ').slice(0, 160))
const first = await packRow(1).innerText({ timeout: 5000 }).catch(() => 'no row')
check(/12 peers/.test(first) && /Downloading/.test(first), 'the first episode carries the pack\'s speed and peers', first.replace(/\s+/g, ' ').slice(0, 160))

shown.items = [pack]
shown.queued = []
await page.reload({ waitUntil: 'domcontentloaded' })
await main.getByText('Lighthouse Keepers').first().waitFor({ timeout: 10_000 })
check(await until(() => main.getByText('Downloading', { exact: true }).isVisible()), 'a download outside the queue, like a playing episode or the next one fetched ahead, still sits under Downloading')
check(await until(() => pace.isVisible()), 'with the downloads-at-once control')

const firstPart = { ...pack.parts[0] }
const secondPart = { ...pack.parts[1], done: 40 * MB }
shown.items = [{ ...pack, parts: [firstPart, secondPart] }]
shown.growing = [firstPart, secondPart]
await page.reload({ waitUntil: 'domcontentloaded' })
await main.getByText('Lighthouse Keepers').first().waitFor({ timeout: 10_000 })
await packRow(2).waitFor({ timeout: 10_000 })
const firstSight = await packRow(2).innerText().catch(() => 'no row')
check(!/Next in this pack/.test(firstSight), 'a later episode that already has data is not called waiting the moment the page opens',
  firstSight.replace(/\s+/g, ' ').slice(0, 160))
await page.waitForTimeout(11_000)
const fed = await packRow(2).innerText().catch(() => 'no row')
check(!/Next in this pack/.test(fed) && /12 peers/.test(fed), 'a later episode that is getting data too shows its own progress, not a wait',
  fed.replace(/\s+/g, ' ').slice(0, 160))
shown.growing = [firstPart]
check(await until(async () => /Next in this pack, after episode 1/.test(await packRow(2).innerText()), 20_000),
  'once its data stops growing for 10 s, it says it comes after the first', (await packRow(2).innerText().catch(() => 'no row')).replace(/\s+/g, ' ').slice(0, 160))

shown.items = []
shown.queued = [{ animeId: 3, epKey: '1', episode: 1, state: 'pending', title: 'Crown Handler 3' }]
await page.reload({ waitUntil: 'domcontentloaded' })
await main.getByText('Crown Handler 3').first().waitFor({ timeout: 10_000 })
check(await until(() => pace.isVisible()), 'with nothing downloading, the control sits on Waiting')

await setPace('1')
check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures === 0 ? 'all passed' : `${failures} failed`)
process.exit(failures === 0 ? 0 : 1)

async function until(fn, ms = 5000) {
  for (const end = Date.now() + ms; Date.now() < end; await new Promise((r) => setTimeout(r, 100))) {
    if (await fn().catch(() => false)) return true
  }
  return false
}
