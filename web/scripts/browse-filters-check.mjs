import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const SHOTS = process.env.SHOTS ?? '.'

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}
const until = async (fn, ms = 30_000) => {
  const end = Date.now() + ms
  while (Date.now() < end) {
    if (await fn()) return true
    await new Promise((r) => setTimeout(r, 150))
  }
  return false
}

const browser = await chromium.launch()
const page = await browser.newPage({ viewport: { width: 1440, height: 900 } })
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))
const asked = []
page.on('request', (r) => {
  const m = r.url().match(/\/api\/browse\?(.*)$/)
  if (m && !r.url().includes('/api/browse/')) asked.push(decodeURIComponent(m[1]))
})
const lastAsk = () => asked.at(-1) ?? ''
const pageParam = (key) => new URL(page.url()).searchParams.get(key)
const cards = page.locator('a[href^="/anime/"]')
const shown = async () => new Set(await cards.evaluateAll((els) => els.map((e) => e.getAttribute('href')))).size
const results = () => page.locator('body').innerText().then((t) => t.match(/([\d,]+) results?\b/)?.[1]?.replaceAll(',', '') ?? '')
const count = async (qs) => {
  const until = Date.now() + 8 * 60_000
  while (Date.now() < until) {
    const r = await page.request.get(`${BASE}/api/browse/count${qs ? `?${qs}` : ''}`, { timeout: 120_000 }).catch(() => null)
    if (r?.ok()) return (await r.json()).count
    await new Promise((res) => setTimeout(res, 1500))
  }
  return -1
}

const pill = (label) => page.getByRole('button', { name: new RegExp(`^${label}`) })
const choose = async (label, option) => {
  const b = pill(label)
  if ((await b.getAttribute('aria-expanded')) !== 'true') await b.click()
  await page.getByRole('option', { name: new RegExp(`^${option}$`, 'i') }).click()
}

await page.goto(`${BASE}/`, { waitUntil: 'domcontentloaded' })
await page.evaluate(() => localStorage.setItem('yoru.search.recent', JSON.stringify(['detective', 'kaisen', 'death', 'jujutsu', 'this monster'])))
const recents = page.getByRole('list', { name: 'Recent' })
await page.reload({ waitUntil: 'domcontentloaded' })
await page.locator('#yoru-search').click()
check(await until(() => recents.isVisible()), "the header's empty search lists recent searches")
await page.locator('#yoru-search').press('ArrowDown')
check(await until(() => page.evaluate(() => document.activeElement?.textContent === 'detective')), 'and Down goes to the first')
await page.keyboard.press('Escape')
check(await until(async () => (await recents.count()) === 0 && (await page.evaluate(() => document.activeElement?.id)) === 'yoru-search'),
  'Escape closes them and goes back to the field')
await page.goto(`${BASE}/browse`, { waitUntil: 'domcontentloaded' })
check(await until(() => cards.count().then((n) => n > 5), 60_000), 'Browse lists anime before any filter')
check((await page.getByRole('button', { name: /^Remove / }).count()) === 0, 'and nothing narrows it')

check((await recents.count()) === 0, 'recent searches wait until the field is used')
check(await page.locator('form[role="search"][aria-hidden="true"]').count() === 1, "the header's search steps aside on the Search page")
await page.locator('body').click({ position: { x: 5, y: 300 } })
await page.keyboard.press('/')
check(await until(() => page.evaluate(() => document.activeElement?.id === 'yoru-page-search')), "/ focuses the page's own search")
await page.keyboard.press('Escape')
const heading = page.getByRole('heading', { name: /results?$/ })
check(await until(() => heading.isVisible()), 'the grid says how many it lists', await heading.textContent().catch(() => ''))
check(await until(() => pill('Most popular').isVisible()), 'with the sort beside the count')
await page.screenshot({ path: `${SHOTS}/browse-start.png` })
const phone = await browser.newPage({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })
await phone.goto(`${BASE}/`, { waitUntil: 'domcontentloaded' })
await phone.evaluate(() => localStorage.setItem('yoru.search.recent', JSON.stringify(['detective', 'kaisen', 'death', 'jujutsu', 'this monster'])))
await phone.goto(`${BASE}/browse`, { waitUntil: 'domcontentloaded' })
await phone.locator('a[href^="/anime/"]').first().waitFor({ timeout: 60_000 }).catch(() => {})
await phone.screenshot({ path: `${SHOTS}/browse-start-phone.png` })
await phone.close()
await page.locator('#yoru-page-search').click()
check(await until(() => recents.getByRole('button', { name: /^Forget / }).count().then((n) => n === 5)), 'focusing the field lists the five recent searches')
await recents.getByRole('button', { name: 'Forget kaisen' }).click()
check(await until(() => recents.getByRole('button', { name: /^Forget / }).count().then((n) => n === 4)), 'a row forgets its search')
await page.getByRole('button', { name: 'Clear', exact: true }).click()
check(await until(() => recents.count().then((n) => n === 0)), 'Clear forgets them all')
await page.locator('#yoru-page-search').blur()

await choose('Genre', 'romance')
check(await until(() => pageParam('genres') === 'Romance'), 'a genre lands in the URL', page.url())
await choose('Genre', 'comedy')
check(await until(() => pageParam('genres') === 'Romance,Comedy'), 'a second genre joins it', pageParam('genres'))
check(await until(() => /genres=Romance,Comedy/.test(lastAsk())), 'both genres are sent to the server', lastAsk())
await page.keyboard.press('Escape')
const one = await count('genres=Romance')
const two = await count('genres=Romance,Comedy')
check(one > 0 && two > 0 && two < one, 'the count narrows with the second genre', `${one} → ${two}`)
check(await until(async () => (await results()) === String(two), 60_000), 'the page shows that count', await results())
const chip = (label) => page.getByRole('button', { name: `Remove ${label}` })
check((await chip('Romance').count()) === 1 && (await chip('Comedy').count()) === 1, 'both genres show as chips')

await choose('Format', 'Movie')
check(await until(() => pageParam('formats') === 'MOVIE'), 'a format lands in the URL', pageParam('formats'))
await page.keyboard.press('Escape')
await choose('Status', 'Finished')
check(await until(() => pageParam('statuses') === 'FINISHED'), 'a status lands in the URL', pageParam('statuses'))
await page.keyboard.press('Escape')
check(await until(() => /formats=MOVIE/.test(lastAsk()) && /statuses=FINISHED/.test(lastAsk()) && /genres=Romance,Comedy/.test(lastAsk())), 'every filter travels together', lastAsk())
const four = await count('genres=Romance,Comedy&formats=MOVIE&statuses=FINISHED')
check(four > 0 && four < two, 'format and status narrow it further', `${two} → ${four}`)

await choose('Year', '2023')
check(await until(() => pageParam('year') === '2023'), 'a year lands in the URL')
await page.keyboard.press('Escape')
check(await until(() => pill('Year: 2023').isVisible()),'the button says what the year filters')
await choose('Year', '2022')
check(await until(() => pageParam('year') === '2022'), 'picking another year replaces it', pageParam('year'))
await page.keyboard.press('Escape')
await choose('Season', 'spring')
check(await until(() => pageParam('season') === 'SPRING'), 'a season lands in the URL')
await page.keyboard.press('Escape')
check(await until(() => /year=2022/.test(lastAsk()) && /season=SPRING/.test(lastAsk())), 'year and season are sent', lastAsk())
await page.screenshot({ path: `${SHOTS}/browse-filters.png` })

await chip('Romance').click()
check(await until(() => pageParam('genres') === 'Comedy'), 'removing a chip drops that genre alone', pageParam('genres'))

await choose('Most popular', 'Highest rated')
check(await until(() => /sort=/.test(lastAsk()) && pageParam('sort') !== null), 'a sort is sent', `${pageParam('sort')} · ${lastAsk()}`)
await page.keyboard.press('Escape')

await page.getByLabel('Search', { exact: true }).fill('love')
check(await until(() => pageParam('q') === 'love' && /q=love/.test(lastAsk())), 'a search joins the filters', lastAsk())
check(await until(() => /genres=Comedy/.test(lastAsk()) && /sort=score/.test(lastAsk())), 'without dropping the filters', lastAsk())

const api = async (qs) => (await fetch(`${BASE}/api/browse?${qs}`)).json()
await page.goto(`${BASE}/browse`, { waitUntil: 'domcontentloaded' })
await page.getByRole('button', { name: 'Studio', exact: true }).click()
await page.getByPlaceholder('Search studios…').fill('MAPPA')
const mappa = page.getByRole('option', { name: /^MAPPA$/i }).first()
check(await until(() => mappa.isVisible(), 60_000), 'the studio picker finds MAPPA')
await mappa.click()
check(await until(() => pageParam('studio') === '569' && pageParam('studioName') === 'MAPPA'), 'the studio lands in the URL', page.url())
check(await until(() => cards.count().then((n) => n > 3), 60_000), "and the studio's work is listed")
const studioChip = page.getByRole('button', { name: 'Remove Studio: MAPPA' })
check(await until(() => studioChip.isVisible()), 'as a chip')
await choose('Genre', 'action')
await page.keyboard.press('Escape')
await choose('Format', 'TV')
await page.keyboard.press('Escape')
await choose('Status', 'Finished')
await page.keyboard.press('Escape')
check(await until(() => ['studio=569', 'genres=Action', 'formats=TV', 'statuses=FINISHED'].every((p) => lastAsk().includes(p))), 'genre, format and status travel with the studio', lastAsk())
const narrowed = await api('studio=569&genres=Action&formats=TV&statuses=FINISHED&perPage=42')
const genresOf = (i) => i.Genres ?? i.genres ?? []
check((narrowed.items ?? []).length > 0 && narrowed.items.every((i) => i.format === 'TV' && i.status === 'FINISHED' && genresOf(i).includes('Action')), 'the server narrows the studio list by all three', `${(narrowed.items ?? []).length} shows`)
check(await until(async () => (await shown()) === narrowed.items.length, 30_000), 'and the page lists exactly those', String(await shown()))
await choose('Year', '2022')
await page.keyboard.press('Escape')
const withYear = await api('studio=569&genres=Action&formats=TV&statuses=FINISHED&year=2022&perPage=42')
check((withYear.items ?? []).length > 0 && withYear.items.length < narrowed.items.length && withYear.items.every((i) => i.seasonYear === 2022), 'a year narrows the studio list too', `${(withYear.items ?? []).length} of ${narrowed.items.length}`)
check(await until(async () => (await results()) === String(withYear.total), 30_000), 'and the page shows the exact count', `${await results()} vs ${withYear.total}`)
check(await until(async () => (await shown()) === withYear.items.length), 'and lists those', String(await shown()))
await page.getByLabel('Search', { exact: true }).fill('chainsaw')
check(await until(() => /studio=569/.test(lastAsk()) && /q=chainsaw/.test(lastAsk())), 'a search is sent with the studio', lastAsk())
const found = await api('studio=569&q=chainsaw&perPage=42')
check((found.items ?? []).length > 0 && found.items.every((i) => /chainsaw/i.test(i.title)), 'and narrows the studio list by title', (found.items ?? []).map((i) => i.title).join(' | '))
await page.getByLabel('Search', { exact: true }).fill('')
await choose('Most popular', 'Highest rated')
await page.keyboard.press('Escape')
check(await until(() => /studio=569/.test(lastAsk()) && /sort=score/.test(lastAsk())), 'a sort is sent with the studio', lastAsk())
const byScore = await api('studio=569&sort=score&perPage=42')
const scores = (byScore.items ?? []).map((i) => i.score ?? 0)
check(scores.length > 3 && scores.every((s, i) => i === 0 || s <= scores[i - 1]), 'and the studio list comes sorted by it', scores.slice(0, 8).join(' '))
await studioChip.click()
check(await until(() => pageParam('studio') === null && pageParam('studioName') === null && pageParam('genres') === 'Action' && pageParam('formats') === 'TV' && pageParam('statuses') === 'FINISHED'), 'removing the studio chip keeps the other filters', page.url())
check(await until(() => !/studio=/.test(lastAsk()) && /genres=Action/.test(lastAsk())), 'and the request drops it alone', lastAsk())
await page.screenshot({ path: `${SHOTS}/browse-filters-studio.png` })

const adultTitles = (value) =>
  page.route('**/api/prefs*', async (route) => {
    if (route.request().method() !== 'GET') return route.fallback()
    const res = await route.fetch()
    const body = await res.json()
    return route.fulfill({ response: res, json: { ...body, effective: { ...body.effective, 'home.adult_picks': value } } })
  })
for (const [value, listed] of [['false', 0], ['true', 1]]) {
  await adultTitles(value)
  await page.goto(`${BASE}/browse`, { waitUntil: 'domcontentloaded' })
  await pill('Genre').click()
  check(await until(() => page.getByRole('option', { name: /^action$/i }).isVisible(), 60_000), 'the genres are listed')
  const hentai = page.getByRole('option', { name: /^hentai$/i })
  check(await until(async () => (await hentai.count()) === listed), `the adult genre is ${listed ? 'offered with Adult titles on' : 'left out with Adult titles off'}`)
  await page.keyboard.press('Escape')
  await page.unroute('**/api/prefs*')
}

await page.route('**/api/browse?*', async (route) => {
  const res = await route.fetch()
  return route.fulfill({ response: res, json: { ...(await res.json()), japaneseOrder: true } })
})
await page.goto(`${BASE}/browse?genres=Action&sort=title`, { waitUntil: 'domcontentloaded' })
check(await until(() => page.getByText(/^This list is too long to sort by English names/).isVisible(), 60_000), 'a list too long to sort by English names says so')
await page.unroute('**/api/browse?*')

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures ? `\n${failures} FAILED` : '\nall passed')
process.exit(failures ? 1 : 0)
