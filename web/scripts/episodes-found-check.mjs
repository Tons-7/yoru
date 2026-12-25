import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const ANIME = Number(process.env.YORU_ANIME ?? 127230)

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
async function until(fn, ms = 8000) {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(100)) {
    if (await fn().catch(() => false)) return true
  }
  return false
}

const day = 86_400
const aired = Math.floor(Date.now() / 1000) - 10 * day
const row = (n, extra = {}) => ({
  animeId: ANIME, epKey: String(n), number: n, display: n, airDate: aired + n * 7 * day - 30 * day,
  recap: false, watched: false, onDisk: false, ...extra,
})
const state = {
  derivePending: true,
  releases: '4-100',
  items: [
    row(1, { titleEn: 'The First' }),
    row(2, { titleEn: 'The Second' }),
    row(3, { planned: true, found: true }),
    row(4, { planned: true }),
  ],
}
let asked = 0

const browser = await chromium.launch()
const page = await browser.newPage({ viewport: { width: 1280, height: 900 } })
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))
await page.route(/\/api\/episodes\?/, (route) => {
  asked++
  return route.fulfill({ json: { items: state.items, count: state.items.length, derivePending: state.derivePending } })
})
await page.route(/\/api\/notifications\?/, async (route) => {
  const res = await route.fetch()
  const json = await res.json()
  return route.fulfill({ json: { ...json, releases: state.releases, checking: true } })
})

await page.goto(`${BASE}/anime/${ANIME}`, { waitUntil: 'domcontentloaded' })
const list = page.locator('li').filter({ hasText: /^\s*\d/ })
const episodeRow = (n) => page.locator('li').filter({ hasText: new RegExp(`Episode ${n}(?!\\d)`) }).last()
check(await until(() => episodeRow(4).isVisible(), 15_000), 'the episode list shows', String(await list.count()))

const third = await episodeRow(3).innerText().catch(() => '')
const fourth = await episodeRow(4).innerText().catch(() => '')
check(!/Not found yet/i.test(third), 'an episode Yoru has a release for does not say "Not found yet"', third.replace(/\s+/g, ' ').slice(0, 120))
check(/Not found yet/i.test(fourth), 'one without a release still does', fourth.replace(/\s+/g, ' ').slice(0, 120))

const whilePending = asked
await sleep(4500)
check(asked > whilePending, 'while episode numbers are still being worked out, the list asks again on its own', `${whilePending} → ${asked} asks`)

state.derivePending = false
state.items = state.items.map((e) => (e.number === 4 ? { ...e, found: true } : e))
await sleep(3500)
const settled = asked
await sleep(4000)
check(asked === settled, 'once worked out, it stops asking every few seconds', `${settled} → ${asked} asks`)
check(await until(async () => !/Not found yet/i.test(await episodeRow(4).innerText())), 'and the answer it brought replaces "Not found yet"')

state.items = state.items.map((e) => (e.number === 4 ? { ...e, found: false } : e))
await sleep(1000)
check(!/Not found yet/i.test(await episodeRow(4).innerText()), 'nothing changes while the feed reports no new release')
state.releases = '5-200'
check(await until(async () => /Not found yet/i.test(await episodeRow(4).innerText()), 10_000), 'a new release in the feed refreshes the open list without a reload', `${asked} asks`)

const plays = []
let failure = { error: 'no release found for episode 4' }
await page.route('**/api/play', (route) => {
  plays.push(route.request().postDataJSON())
  return route.fulfill({ status: 502, json: failure })
})
let results = []
await page.route('**/api/episode/sources*', (route) => route.fulfill({ json: { results, queries: ['Show'] } }))
await page.goto(`${BASE}/watch/${ANIME}/4`, { waitUntil: 'domcontentloaded' })
check(await until(() => page.getByText('No release found for episode 4', { exact: true }).isVisible(), 30_000), 'the watch page says when no site has the episode')
await page.getByRole('button', { name: 'Try another release' }).click()
const picker = page.getByRole('dialog', { name: 'Choose a release' })
check(await until(() => picker.getByText("No release found under any of the show's titles.").last().isVisible()), 'and so does the release list')
const title = '[Group] Show - 04 (1080p)'
results = [{ Torrent: { title, infoHash: 'a'.repeat(40), size: 1 << 30, seeders: 9, seedersKnown: true, leechers: 0 }, Release: { Group: 'Group', Resolution: '1080p' }, score: 500, playable: true, autoPick: true }]
await picker.getByRole('button', { name: 'Search again' }).click()
check(await until(() => picker.getByText(title, { exact: true }).isVisible()), 'where Search again shows one that came since')
await page.keyboard.press('Escape')
await until(async () => !(await picker.isVisible()))
failure = { error: 'episode 4 is out as a raw broadcast, but no subtitled release yet', rawAvailable: true, rawTitle: '[Raws] Show - 04' }
await page.getByRole('button', { name: 'Try again', exact: true }).click()
const raw = page.getByRole('button', { name: 'Watch the raw anyway' })
check(await until(() => raw.isVisible()), 'Try again asks once more and brings the new answer', String(plays.length))
await raw.click()
check(await until(async () => plays.at(-1).allowRaw === true), 'and the raw plays only when asked for', JSON.stringify(plays.map((p) => p.allowRaw)))

const left = await browser.newPage({ viewport: { width: 390, height: 844 } })
left.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))
await left.clock.install()
let started = 0
let looks = 0
let answer = { error: 'no release found for episode 4', unaired: false, notOut: true }
await left.route('**/api/play', (route) => {
  started++
  return route.fulfill({ status: 502, json: { error: 'episode 4 has not aired yet; it airs in 3 minutes', notOut: true, unaired: true } })
})
await left.route('**/api/play/again*', (route) => {
  looks++
  return route.fulfill({ json: answer })
})
await left.goto(`${BASE}/watch/${ANIME}/4`, { waitUntil: 'domcontentloaded' })
check(await until(() => left.getByText('Episode 4 has not aired yet; it airs in 3 minutes').isVisible(), 30_000), 'an episode that has not aired says so')
check(looks === 0, 'and Yoru does not look again at once', String(looks))
await left.clock.fastForward('05:10')
check(await until(() => left.getByText('No release found for episode 4', { exact: true }).isVisible()), 'a few minutes later the page says what is true now', String(looks))
answer = { ready: true }
await left.clock.fastForward('05:10')
check(await until(() => left.getByText('Episode 4 is out now.').isVisible()), 'and once the episode is out it says that', String(looks))
check(started === 1, 'without starting it', String(started))
await left.clock.fastForward('10:20')
check(looks === 2, 'then it stops looking', String(looks))
await left.getByRole('button', { name: 'Play', exact: true }).click()
check(await until(async () => started === 2), 'Play starts it', String(started))
check(await until(() => left.getByText('Episode 4 has not aired yet; it airs in 3 minutes').isVisible()), 'and a start that fails shows its own reason again')

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures === 0 ? 'all passed' : `${failures} failed`)
process.exit(failures === 0 ? 0 : 1)
