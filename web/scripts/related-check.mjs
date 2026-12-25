import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const SHOTS = process.env.SHOTS ?? '.'
const ANIME = Number(process.env.YORU_RELATED ?? 235)

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}
const until = async (fn, ms = 30000) => {
  const end = Date.now() + ms
  while (Date.now() < end) {
    if (await Promise.resolve().then(fn).catch(() => false)) return true
    await new Promise((r) => setTimeout(r, 500))
  }
  return false
}

const browser = await chromium.launch()
const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 2 })
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 160)))

await page.goto(`${BASE}/anime/${ANIME}`, { waitUntil: 'domcontentloaded' })
check(await until(() => page.getByRole('heading', { level: 1 }).isVisible()), 'the series page loads')

const api = await (await fetch(`${BASE}/api/franchise?id=${ANIME}`)).json()
const total = (api.related ?? []).length
const movies = (api.related ?? []).filter((e) => e.format === 'MOVIE').length
check(total > 10 && movies > 1, 'the API returns the franchise films', `${total} related, ${movies} movies`)

const related = page.locator('section').filter({ has: page.getByRole('heading', { name: 'Related', exact: true }) })
check(await until(() => related.isVisible()), 'the related material has one rail')
const episodes = page.locator('section', { has: page.getByRole('heading', { name: 'Episodes' }) })
const [relBox, epBox] = [await related.boundingBox(), await episodes.boundingBox().catch(() => null)]
check(!!relBox && (!epBox || relBox.y < epBox.y), 'it sits above the episodes, where it is seen', `${relBox?.y} vs ${epBox?.y}`)

const chips = related.locator('a[href^="/anime/"]')
check(await until(async () => (await chips.count()) === total), 'All lists every entry, none hidden behind a button', `${await chips.count()} of ${total}`)
const shown = await chips.evaluateAll((els) => els.map((el) => ({ id: Number(el.getAttribute('href').split('/').pop()), text: el.innerText.replace(/\s+/g, ' ') })))
const entry = new Map((api.related ?? []).map((e) => [e.id, e]))
const undated = shown.filter(({ id, text }) => !text.includes(String(entry.get(id)?.year ?? 'TBA')))
check(undated.length === 0, 'every entry shows its year, or that it has none yet', undated.slice(0, 3).map((c) => c.text).join(' | '))
const miscounted = shown.filter(({ id, text }) => {
  const episodes = entry.get(id)?.episodes
  return episodes ? !new RegExp(`· ${episodes} eps?\\b`).test(text) : /· \d+ eps?\b/.test(text)
})
check(miscounted.length === 0, 'every entry shows its episode count when it is known', miscounted.slice(0, 3).map((c) => c.text).join(' | '))

const filters = related.getByRole('group', { name: 'Show only' })
check(await filters.isVisible(), 'its kinds are buttons in the heading')
await filters.getByRole('button', { name: /^Movies/ }).click()
check(await until(async () => (await chips.count()) === movies), 'Movies narrows it to the films', `${await chips.count()} of ${movies}`)
await page.screenshot({ path: `${SHOTS}/series-related-movies.png` })
await filters.getByRole('button', { name: /^All/ }).click()
check(await until(async () => (await chips.count()) === total), 'All brings everything back')

const pager = page.getByRole('navigation', { name: 'Episode pages', exact: true })
const find = page.getByRole('searchbox', { name: 'Search episodes' }).or(page.getByRole('textbox', { name: 'Search episodes' })).first()
const paged = await until(() => pager.isVisible(), 20000)
check(paged, 'a long show has page buttons for its episodes')
if (paged) {
  const [p, f, first] = [await pager.boundingBox(), await find.boundingBox().catch(() => null), await episodes.locator('li').first().boundingBox()]
  check(!!p && !!f && Math.abs(p.y + p.height / 2 - (f.y + f.height / 2)) < 8, 'the page buttons share a row with Find an episode', `${p?.y} vs ${f?.y}`)
  check(!!p && !!first && p.y < first.y, 'above the list')
  await pager.scrollIntoViewIfNeeded()
  await page.screenshot({ path: `${SHOTS}/series-episode-toolbar.png` })
}

const seasons = page.locator('section', { has: page.getByRole('heading', { name: /^Seasons/ }) })
if ((api.seasons ?? []).length > 1) {
  check(await until(() => seasons.isVisible()), 'its seasons have a rail')
  check(!/movie|side story/i.test(await seasons.innerText()), 'the seasons rail holds no films')
} else {
  console.log('SKIP the seasons rail: this show has one season')
}

const track = related.locator('[data-rail-track]')
const far = chips.nth(Math.min(total - 1, 14))
await far.scrollIntoViewIfNeeded()
await page.waitForTimeout(800)
const left = await track.evaluate((el) => el.scrollLeft)
const farHref = await far.getAttribute('href')
check(left > 0, 'the related rail scrolls to a film further in', String(left))
await far.click()
check(await until(() => page.url().endsWith(farHref)), 'that film opens', page.url())
const here = page.locator('[data-rail-track] [aria-current="page"]')
const film = await (await fetch(`${BASE}/api/franchise?id=${farHref.split('/').pop()}`)).json()
if ((film.seasons ?? []).length > 1) {
  check(await until(() => here.isVisible()), 'the film is marked in the row of its own series')
  const inView = await here.evaluate((el) => {
    const rail = el.closest('[data-rail-track]').getBoundingClientRect()
    const chip = el.getBoundingClientRect()
    return chip.left >= rail.left - 1 && chip.right <= rail.right + 1
  })
  check(inView, 'the row of its own series opens on the film you are on')
} else {
  console.log('SKIP the mark in its own series: that film has none')
}
await page.goBack()
let back = -1
check(await until(async () => Math.abs((back = await track.evaluate((el) => el.scrollLeft)) - left) < 4, 15000), 'coming back, the rail is where it was left', `${back} vs ${left}`)

const LONG = Number(process.env.YORU_SEASONS ?? 918)
const long = await (await fetch(`${BASE}/api/franchise?id=${LONG}`)).json()
const last = (long.seasons ?? []).at(-1)
check((long.seasons ?? []).length > 5, 'a show with many seasons', String((long.seasons ?? []).length))
if (last) {
  await page.goto(`${BASE}/anime/${last.id}`, { waitUntil: 'domcontentloaded' })
  const mine = page.locator('[data-rail-track] [aria-current="page"]')
  check(await until(() => mine.isVisible(), 90000), 'its last season marks itself in the seasons rail')
  const placed = await mine.evaluate((el) => {
    const rail = el.closest('[data-rail-track]')
    const [box, chip] = [rail.getBoundingClientRect(), el.getBoundingClientRect()]
    return { scrolls: rail.scrollWidth > rail.clientWidth + 1, left: rail.scrollLeft, inView: chip.left >= box.left - 1 && chip.right <= box.right + 1 }
  })
  check(placed.scrolls && placed.left > 0 && placed.inView, 'and the rail opens on it, not at the start', JSON.stringify(placed))
  await page.screenshot({ path: `${SHOTS}/series-seasons-here.png` })
}

const DONE = 991
const seasonRow = (id, ordinal, more) => ({ id, ordinal, title: `Season ${ordinal}`, format: 'TV', status: 'FINISHED', episodes: 12, progress: 0, ...more })
let follows = seasonRow(992, 2)
await page.route(`**/api/anime/${DONE}`, (route) => route.fulfill({ json: {
  anime: { id: DONE, title: { romaji: 'Done Show' }, format: 'TV', status: 'FINISHED', episodes: 12, genres: [] },
  title: 'Done Show', episodeCount: 12, progress: 12, listStatus: 'COMPLETED',
} }))
await page.route(`**/api/episodes?id=${DONE}`, (route) => route.fulfill({ json: {
  count: 12, items: Array.from({ length: 12 }, (_, i) => ({ number: i + 1, display: String(i + 1), airDate: 1_500_000_000 + i })),
} }))
await page.route(`**/api/franchise?id=${DONE}`, (route) => route.fulfill({ json: {
  rootId: DONE, related: [], seasons: [seasonRow(DONE, 1, { progress: 12, listStatus: 'COMPLETED' }), follows],
} }))
const openDone = () => page.goto(`${BASE}/anime/${DONE}`, { waitUntil: 'domcontentloaded' })
const goOn = page.getByRole('link', { name: /^Play next season/ })
const again = page.getByRole('button', { name: 'Rewatch from Ep 1' })
await openDone()
check(await until(() => goOn.isVisible()), "a finished season's main button plays the next one")
check((await goOn.getAttribute('href')) === '/watch/992/1', 'from its first episode', await goOn.getAttribute('href'))
check(await again.isVisible(), 'and Rewatch stays beside it')
follows = seasonRow(992, 2, { progress: 4 })
await openDone()
check(await until(async () => (await goOn.getAttribute('href')) === '/watch/992/5'), 'or from where you left it')
follows = seasonRow(992, 2, { status: 'NOT_YET_RELEASED' })
await openDone()
check((await until(() => again.isVisible())) && (await goOn.count()) === 0, 'a next season that is not out yet leaves Rewatch alone')
await page.unroute(`**/api/anime/${DONE}`)
await page.unroute(`**/api/episodes?id=${DONE}`)
await page.unroute(`**/api/franchise?id=${DONE}`)
if (last) await page.goto(`${BASE}/anime/${last.id}`, { waitUntil: 'domcontentloaded' })

const cast = page.locator('section').filter({ has: page.getByRole('heading', { name: 'Cast' }) })
const casted = await until(async () => (await cast.isVisible()) && (await cast.locator('img').count()) > 0)
check(casted, 'the series page shows its cast')
if (casted) {
  check(!/SUPPORTING/.test(await cast.innerText()), 'no shouted SUPPORTING label')
  const toggle = cast.getByRole('button', { name: /Show (all|\d+ of)/ })
  if (await toggle.isVisible().catch(() => false)) {
    await toggle.click()
    const fewer = cast.getByRole('button', { name: 'Show fewer' })
    check(await until(() => fewer.isVisible()), 'the cast toggle becomes Show fewer')
    check((await cast.getByRole('button', { name: /Show (all|\d+ of)/ }).count()) === 0, 'and does not sit beside its own opposite')
  }
  const [castBox, eps] = [await cast.boundingBox(), await episodes.boundingBox()]
  if (castBox && eps) check(castBox.y > eps.y, 'the cast sits below the episodes')
}

check(errors.length === 0, 'no page errors', errors.join(' | '))

await related.scrollIntoViewIfNeeded()
await page.screenshot({ path: `${SHOTS}/series-rails.png` })

await browser.close()
console.log(failures === 0 ? '\nall checks passed' : `\n${failures} check(s) failed`)
process.exit(failures === 0 ? 0 : 1)
