import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const SHOTS = process.env.SHOTS ?? '.'

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}

const browser = await chromium.launch()
const page = await browser.newPage({ viewport: { width: 1500, height: 950 } })
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))
const panel = page.locator('div.fixed.z-50.rounded-sheet')

async function readPanel(shot) {
  await panel.waitFor({ timeout: 5000 }).catch(() => {})
  await panel
    .locator('img')
    .evaluate((img) => img.complete || new Promise((r) => img.addEventListener('load', r, { once: true })))
    .catch(() => {})
  const text = (await panel.innerText().catch(() => '')).replace(/\n/g, ' | ')
  await page.screenshot({ path: `${SHOTS}/${shot}.png` })
  const box = await panel.boundingBox().catch(() => null)
  if (box) await page.screenshot({ path: `${SHOTS}/${shot}-panel.png`, clip: box })
  return { text, panel }
}

async function hoverFirst(statuses, shot) {
  const api = await (await fetch(`${BASE}/api/browse?statuses=${statuses}&formats=TV&sort=popular&perPage=42`)).json()
  const pick = (api.items ?? []).find((i) =>
    statuses === 'RELEASING' ? i.episodes && i.nextEpisode && i.nextAiringAt * 1000 > Date.now() + 60_000 : true)
  await page.goto(`${BASE}/browse?statuses=${statuses}&formats=TV&sort=popular`, { waitUntil: 'domcontentloaded' })
  const card = pick
    ? page.locator(`a[href="/anime/${pick.id}"]`).filter({ has: page.locator('img') }).first()
    : page.locator('a[href^="/anime/"]').filter({ has: page.locator('img') }).first()
  await card.waitFor({ timeout: 30000 })
  await page.mouse.move(0, 0)
  await card.hover({ position: { x: 12, y: 60 } })
  return readPanel(shot)
}

const airing = await hoverFirst('RELEASING', 'hover-airing')
check(airing.text.length > 0, 'the panel opens on an airing show', airing.text.slice(0, 160))
check(/AIRING/i.test(airing.text), 'it says the show is airing')
check(/\d+\/\d+ EPS/i.test(airing.text), 'episodes shown as out/total', airing.text.match(/\d+(\/\d+)? EPS/i)?.[0] ?? '')
check(/EP \d+ in /i.test(airing.text), 'the next episode countdown is there')
check((await airing.panel.locator('a[href*="anilist.co/anime/"]').count()) === 1, 'an AniList link')
check((await airing.panel.locator('a[href^="/anime/"]').count()) === 1, 'a Details link')

const finished = await hoverFirst('FINISHED', 'hover-finished')
check(/FINISHED/i.test(finished.text), 'a finished show says so')
check(/\b\d+ EPS\b/i.test(finished.text) && !/\d+\/\d+ EPS/i.test(finished.text), 'a finished show reads "13 eps", not a fraction', finished.text.match(/\d+(\/\d+)? EPS/i)?.[0] ?? '')
check(/STUDIO/i.test(finished.text), 'the studio is listed')
check(/AIRED/i.test(finished.text), 'the air date is listed')
check(/\d{4} to \w{3} \d/.test(finished.text), 'a finished show gives its whole run, start to end', finished.text.match(/AIRED \| ([^|]+)/i)?.[1] ?? '')
check(/ to now/.test(airing.text), 'an airing show runs to now')
check((await finished.panel.locator('a[href*="myanimelist.net/anime/"]').count()) === 1, 'a MyAnimeList link')
const details = await finished.panel.locator('a[href^="/anime/"]').getAttribute('href').catch(() => null)
const play = finished.panel.getByRole('link', { name: 'Play Ep 1', exact: true })
const playTo = await play.getAttribute('href', { timeout: 3000 }).catch(() => null)
check(!!playTo && playTo === `${details?.replace('/anime/', '/watch/')}/1`, 'and Play opens its first episode', String(playTo))
const shown = Number(details?.split('/').pop())
const started = Date.now()
let real = null
while (!real && Date.now() - started < 60_000) {
  const res = await fetch(`${BASE}/api/seasons?id=${shown}`).catch(() => null)
  if (res?.ok) real = await res.json()
  else await page.waitForTimeout(1000)
}
check(real?.total > 0 && real.season > 0 && real.season <= real.total, 'the seasons of a show Yoru never looked up are found', `${JSON.stringify(real)} for ${shown} in ${((Date.now() - started) / 1000).toFixed(1)} s`)
const known = await hoverFirst('FINISHED', 'hover-seasons')
const seasons = known.panel.getByText(/^(Season \d+ of \d+|1 season)$/)
await seasons.waitFor({ timeout: 5000 }).catch(() => {})
const said = await seasons.innerText({ timeout: 1000 }).catch(() => '')
check(!!said, 'and the card says which season this is', said)
await readPanel('hover-seasons')

let answer = { season: 0, total: 0 }
await page.route('**/api/seasons?*', (route) => route.fulfill({ json: answer }))
const place = (locator) => locator.evaluate((el) => {
  const box = el.getBoundingClientRect()
  return { top: Math.round(box.top), left: Math.round(box.left), right: Math.round(box.right) }
})
const plain = await place((await hoverFirst('RELEASING', 'hover-seasons-plain')).panel.getByRole('link', { name: 'Details' }))
answer = { season: 12, total: 24 }
const wide = (await hoverFirst('RELEASING', 'hover-seasons-wide')).panel
const badge = wide.getByText('Season 12 of 24', { exact: true })
await badge.waitFor({ timeout: 5000 }).catch(() => {})
const withBadge = await place(wide.getByRole('link', { name: 'Details' }))
check(withBadge.top === plain.top, 'the season does not move the buttons', `${plain.top} → ${withBadge.top}`)
const [format, season, status] = [await place(wide.getByText('TV', { exact: true })), await place(badge), await place(wide.getByText('Airing', { exact: true }))]
check(season.top === format.top && season.left > format.right && season.right < status.left, 'it sits between the format and the status', JSON.stringify({ format, season, status }))
for (const [reply, words] of [
  [{ season: 2, total: 4 }, 'Season 2 of 4'],
  [{ season: 1, total: 1 }, '1 season'],
]) {
  answer = reply
  const again = await hoverFirst('FINISHED', 'hover-seasons-words')
  check(await again.panel.getByText(words, { exact: true }).waitFor({ timeout: 5000 }).then(() => true, () => false), `it can read "${words}"`)
}
answer = { season: 0, total: 0 }
const counted = page.waitForResponse((r) => r.url().includes('/api/seasons?'), { timeout: 60_000 }).then(() => true, () => false)
const none = await hoverFirst('FINISHED', 'hover-seasons-none')
const answered = await counted
await page.waitForTimeout(500)
const label = none.panel.getByText(/^(Season \d+ of \d+|\d+ seasons?)$/)
check(answered && (await none.panel.isVisible()) && (await label.count()) === 0, 'and nothing when there are none to count')
await page.unroute('**/api/seasons?*')

async function clickAniList(address, button) {
  const context = await browser.newContext({ viewport: { width: 1500, height: 950 } })
  const own = await context.newPage()
  const asked = []
  let tabs = 0
  own.on('popup', () => tabs++)
  await context.route('https://anilist.co/**', (route) => route.fulfill({ contentType: 'text/html', body: 'AniList' }))
  await own.route('**/api/open-link', (route) => {
    asked.push(route.request().postDataJSON().url)
    return route.fulfill({ status: 204 })
  })
  await own.goto(address, { waitUntil: 'domcontentloaded' })
  const marked = new URL(own.url()).searchParams.has('window')
  if (address !== `${BASE}/`) await own.reload({ waitUntil: 'domcontentloaded' })
  await own.evaluate(() => {
    const a = document.createElement('a')
    a.href = 'https://anilist.co/anime/1'
    a.target = '_blank'
    a.rel = 'noreferrer'
    a.textContent = 'AL'
    a.style.cssText = 'position:fixed;top:0;left:0;z-index:9999;padding:20px;background:#000'
    document.body.append(a)
  })
  await own.getByText('AL', { exact: true }).click({ button })
  await own.waitForTimeout(1500)
  await context.close()
  return { asked, tabs, marked }
}

const inWindow = await clickAniList(`${BASE}/?window=1`, 'left')
check(inWindow.asked.join() === 'https://anilist.co/anime/1' && inWindow.tabs === 0, "in Yoru's own window an outside link goes to the default browser, also after a reload", JSON.stringify(inWindow))
check(!inWindow.marked, "and the window's mark is gone from the address")
const middle = await clickAniList(`${BASE}/?window=1`, 'middle')
check(middle.asked.length === 1 && middle.tabs === 0, 'a middle click too', JSON.stringify(middle))
const inTab = await clickAniList(`${BASE}/`, 'left')
check(inTab.asked.length === 0 && inTab.tabs === 1, 'in a browser tab it opens beside, as before', JSON.stringify(inTab))

const at = new Date()
const airs = {
  animeId: shown, episode: 3, airingAt: Math.floor(at.getTime() / 1000) + 600, title: 'Airing Check Show', romaji: 'Airing Check Show',
  format: 'TV', onList: false, alerts: false, progress: 0, behind: 0, watched: false,
  jstWeekday: at.toLocaleDateString('en-US', { weekday: 'long' }),
}
const localDay = [at.getFullYear(), String(at.getMonth() + 1).padStart(2, '0'), String(at.getDate()).padStart(2, '0')].join('-')
await page.route('**/api/schedule*', (route) => route.fulfill({ json: {
  items: [airs], count: 1, start: airs.airingAt - 3600, end: airs.airingAt + 86_400,
  days: [{ date: localDay, weekday: airs.jstWeekday, today: true, items: [airs] }],
} }))
await page.goto(`${BASE}/`, { waitUntil: 'domcontentloaded' })
const today = page.locator('section').filter({ has: page.getByRole('heading', { name: /^Airing today/ }) }).first()
const todayCard = today.locator('a[href^="/anime/"]').first()
const offered = await todayCard.waitFor({ timeout: 60_000 }).then(() => true, () => false)
check(offered, 'Home shows what airs today')
if (offered) {
  await todayCard.scrollIntoViewIfNeeded()
  await page.mouse.move(0, 0)
  await todayCard.hover({ position: { x: 20, y: 20 } })
  const hovered = await readPanel('hover-airing-today')
  check(hovered.text.length > 0, 'Airing today cards open the hover panel too', hovered.text.slice(0, 120))
}

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures ? `\n${failures} FAILED` : '\nall passed')
process.exit(failures ? 1 : 0)
