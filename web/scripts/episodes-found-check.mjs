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
check(/Not found yet/i.test(await episodeRow(4).innerText()) === false, 'nothing changes while the feed reports no new release')
state.releases = '5-200'
check(await until(async () => /Not found yet/i.test(await episodeRow(4).innerText()), 10_000), 'a new release in the feed refreshes the open list without a reload', `${asked} asks`)

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures === 0 ? 'all passed' : `${failures} failed`)
process.exit(failures === 0 ? 0 : 1)
