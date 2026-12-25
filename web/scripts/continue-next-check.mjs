import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const ANIME = Number(process.env.YORU_ANIME ?? 127230)

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const until = async (fn, ms = 20000) => {
  const end = Date.now() + ms
  while (Date.now() < end) {
    if (await fn().catch(() => false)) return true
    await sleep(300)
  }
  return false
}
const post = (p, b) =>
  fetch(BASE + p, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(b),
  })
const cont = async () => (await (await fetch(`${BASE}/api/continue?perPage=50`)).json()).items ?? []
const pick = async () => (await cont()).find((i) => i.id === ANIME)

for (let i = 0; i < 60; i++) {
  try {
    if ((await fetch(`${BASE}/api/setup`)).ok) break
  } catch {}
  await sleep(1000)
}
await fetch(`${BASE}/api/anime/${ANIME}`)

await post('/api/status', { animeId: ANIME, status: 'CURRENT' })
await post('/api/watched', { animeId: ANIME, episode: 1 })

let item = await pick()
check(!!item, 'a show watched up to episode 1 is in continue watching')
check(item?.progress === 1, 'the API reports the progress it has', String(item?.progress))
check(
  (item?.resume?.episode ?? item?.progress + 1) === 2,
  'and points at episode 2',
  String(item?.resume?.episode ?? item?.progress + 1),
)

const browser = await chromium.launch()
const page = await browser.newPage({ viewport: { width: 1440, height: 900 } })
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 160)))

await page.goto(`${BASE}/`, { waitUntil: 'domcontentloaded' })
const rail = page.locator('section', { has: page.getByText('Up next', { exact: true }) })
check(await until(() => rail.first().isVisible()), 'the Up next row is on the home page')
const card = rail.locator(`a[href="/watch/${ANIME}/2"]`).first()
check(await until(() => card.isVisible()), 'its card links straight to episode 2')
const named = (await card.getAttribute('aria-label').catch(() => '')) ?? ''
check(/\bepisode 2\b/i.test(named), 'and says which episode', named)

const hoverPlay = async () => {
  await page.goto(`${BASE}/library`, { waitUntil: 'domcontentloaded' })
  const poster = page.locator(`main a[href="/anime/${ANIME}"]`).first()
  await poster.waitFor({ timeout: 30_000 })
  await page.mouse.move(0, 0)
  await poster.hover({ position: { x: 20, y: 60 } })
  const play = page.locator('div.fixed.z-50.rounded-sheet').locator(`a[href="/watch/${ANIME}/2"]`)
  await play.waitFor({ timeout: 5000 }).catch(() => {})
  return play
}
check(await until(async () => (await (await hoverPlay()).getAttribute('aria-label')) === 'Play Ep 2'), 'a card says Play for an episode never started')
await page.route('**/api/continue?*', async (route) => {
  const res = await route.fetch()
  const body = await res.json()
  for (const i of body.items) if (i.id === ANIME) i.resume = { epKey: '2', episode: 2, position: 300, duration: 1400, watched: false }
  await route.fulfill({ response: res, json: body })
})
check(await until(async () => (await (await hoverPlay()).getAttribute('aria-label')) === 'Resume Ep 2'), 'and Resume for one left halfway')
await page.unroute('**/api/continue?*')
await page.goto(`${BASE}/`, { waitUntil: 'domcontentloaded' })

await post('/api/watched', { animeId: ANIME, episode: 12 })
check(!(await pick()), 'a finished show drops off the row')

await post('/api/watched', { animeId: ANIME, episode: 2, watched: false })
await post('/api/status', { animeId: ANIME, status: 'REPEATING' })
await post('/api/watched', { animeId: ANIME, episode: 1 })
item = await pick()
check(!!item, 'a rewatch in progress is in continue watching')
check(
  (item?.resume?.episode ?? item?.progress + 1) === 2,
  'and offers the next episode of the rewatch',
  String(item?.resume?.episode ?? item?.progress + 1),
)

await page.reload({ waitUntil: 'domcontentloaded' })
check(await until(() => rail.locator(`a[href="/watch/${ANIME}/2"]`).first().isVisible()),
  'the rewatch card is on the home page')

const hide = async () => {
  await rail.getByRole('button', { name: `More for ${item.title}`, exact: true }).first().click()
  await page.getByRole('menuitem', { name: /^Hide from Up next/ }).click()
}
const onRail = () => rail.locator(`a[href="/watch/${ANIME}/2"]`).first().isVisible()
await hide()
check(await until(async () => !(await onRail())), 'Hide from Up next in its menu takes the card away at once')
check(!(await pick()), 'and off the list')
await page.getByRole('button', { name: 'Undo' }).last().click()
check(await until(onRail), 'Undo brings it back')
await hide()
check(await until(async () => !(await pick())), 'hidden again, it goes')
await page.reload({ waitUntil: 'domcontentloaded' })
await sleep(1500)
check(!(await rail.locator(`a[href="/watch/${ANIME}/2"]`).first().isVisible().catch(() => false)), 'and it stays gone after a reload')

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures === 0 ? '\nall checks passed' : `\n${failures} check(s) failed`)
process.exit(failures === 0 ? 0 : 1)
