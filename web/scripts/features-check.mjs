import { spawnSync } from 'node:child_process'
import { copyFileSync } from 'node:fs'
import { join } from 'node:path'
import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const LIB = process.env.YORU_LIB
const ANIME = Number(process.env.YORU_ANIME ?? 127230)
const shots = process.env.SHOTS ?? '.'

const api = async (path, init) => {
  const res = await fetch(BASE + path, {
    ...init,
    headers: { 'content-type': 'application/json', ...(init?.headers ?? {}) },
  })
  let body
  try {
    body = await res.json()
  } catch {
    body = undefined
  }
  return { ok: res.ok, status: res.status, body }
}
const post = (path, body) => api(path, { method: 'POST', body: JSON.stringify(body) })

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const until = async (fn, ms = 8000) => {
  const end = Date.now() + ms
  while (Date.now() < end) {
    if (await fn()) return true
    await sleep(150)
  }
  return false
}

for (let i = 0; i < 60; i++) {
  try {
    if ((await api('/api/setup')).ok) break
  } catch {}
  await sleep(1000)
}
await post('/api/local/paths', { paths: [LIB] })
await post('/api/local/scan', {})
let file
for (let i = 0; i < 30 && !file; i++) {
  await sleep(1000)
  const files = await api('/api/local/files')
  file = (files.body?.items ?? []).find((f) => String(f.path ?? '').includes('Yoru Test Show'))
}
check(!!file, 'test file listed')
if (!file) process.exit(1)
await post('/api/local/assign', { id: file.id, animeId: ANIME, episode: 1 })
copyFileSync(join(LIB, 'Yoru Test Show - 01.mkv'), join(LIB, 'third.mkv'))
await post('/api/local/scan', {})
let third
for (let i = 0; i < 30 && !third; i++) {
  await sleep(1000)
  const files = await api('/api/local/files')
  third = (files.body?.items ?? []).find((f) => String(f.path ?? '').includes('third.mkv'))
}
check(!!third, 'second local file scanned')
await post('/api/local/assign', { id: third.id, animeId: ANIME, episode: 3 })

if (!process.env.YORU_DB || !process.env.YORU_REPO) {
  console.error('YORU_DB and YORU_REPO are required (run through run-player-check.mjs)')
  process.exit(2)
}
const seed = (...flags) =>
  spawnSync('go', ['run', './scripts/e2e-seed', '-db', process.env.YORU_DB, '-anime', String(ANIME), ...flags], {
    cwd: process.env.YORU_REPO,
    stdio: 'inherit',
  }).status === 0
check(seed('-pack'), 'download rows seeded')

const browser = await chromium.launch()
const page = await browser.newPage({ viewport: { width: 1280, height: 900 } })
const errors = []
page.on('pageerror', (e) => errors.push(`uncaught: ${e.message.slice(0, 200)}`))

await page.goto(`${BASE}/downloads`, { waitUntil: 'domcontentloaded' })
const showGroups = page.getByRole('button', { name: /^Show downloads of / })
await until(() => showGroups.first().isVisible(), 5000)
for (let left = 10; left > 0 && (await showGroups.count()) > 0; left--) {
  await showGroups.first().click()
}
const rowTitle = (re) => page.locator('li p').filter({ hasText: re })
const episodeRow = (n) => rowTitle(new RegExp(`^\\s*Episode ${n}\\s*(·|$)`)).locator('xpath=ancestor::li[1]')
check(
  await until(() => Promise.all([episodeRow(4).count(), episodeRow(5).count()]).then(([a, b]) => a === 1 && b === 1)),
  'a season pack lists each of its episodes on its own row',
)
check(
  await until(() => episodeRow(4).innerText().then((t) => /\d (GB|MB)/.test(t))),
  'each episode of the pack gives its own size',
  (await episodeRow(4).innerText().catch(() => '')).replace(/\s+/g, ' ').slice(0, 120),
)
check((await rowTitle(/episodes 4, 5/i).count()) === 0, 'and never one row of several episodes')
await page.screenshot({ path: `${shots}/features-downloads.png` })

await page.goto(`${BASE}/anime/${ANIME}`, { waitUntil: 'domcontentloaded' })
const episodeRows = page.locator('ul li', { has: page.locator('a[href*="/watch/"]') })
const listed = await until(() => episodeRows.count().then((n) => n > 3), 45_000)
check(listed, 'episode list rendered (needs AniList reachable)')

const tickFor = (n) =>
  page
    .locator('li', { has: page.locator(`a[href$="/watch/${ANIME}/${n}"]`) })
    .getByRole('button', { name: /^Mark .*watched$/ })
    .first()
const ticked = async (n) => /not watched$/.test((await tickFor(n).getAttribute('aria-label')) ?? '')

if (listed) {
  check((await tickFor(3).getAttribute('aria-label')) === 'Mark 1 to 3 watched', 'the tick says it marks 1 to 3')
  await tickFor(3).click()
  const confirmRange = page.getByRole('button', { name: 'Mark 1–3' })
  check(await until(() => confirmRange.isVisible()), 'marking past unwatched episodes asks first')
  await confirmRange.click()
  check(await until(() => ticked(3)), 'episode 3 ticks when marked')
  check(await until(() => ticked(2)), 'episodes before it tick too (progress is a count)')
  check((await tickFor(4).getAttribute('aria-label')) === 'Mark watched', 'episode 4 stays unticked')
  let entry = await api(`/api/anime/${ANIME}`)
  check(entry.body?.progress === 3, 'tracker progress is 3', String(entry.body?.progress))

  check((await tickFor(2).getAttribute('aria-label')) === 'Mark 2 to 3 not watched', 'the tick says it unmarks 2 to 3')
  await tickFor(2).click()
  const confirmUnmark = page.getByRole('button', { name: 'Unmark 2–3' })
  check(await until(() => confirmUnmark.isVisible()), 'unmarking past later ticks asks first')
  await confirmUnmark.click()
  check(await until(async () => !(await ticked(3))), 'unmarking 2 also unticks 3')
  check(await until(() => ticked(1)), 'episode 1 stays ticked')
  entry = await api(`/api/anime/${ANIME}`)
  check(entry.body?.progress === 1, 'tracker progress rewound to 1', String(entry.body?.progress))

  await tickFor(3).click()
  await page.getByRole('button', { name: 'Mark 2–3' }).click()
  check(await until(() => ticked(3)), 'episode 3 ticks again after an unmark')

  const scoreButton = page.getByRole('button', { name: 'Your score' })
  await scoreButton.click()
  const stars = page.getByRole('slider', { name: 'Your score' })
  check(await until(() => stars.isVisible()), 'score sheet opens with stars')
  const lit = await stars.evaluate((el) => getComputedStyle(el.lastElementChild).color)
  const bg = await stars.evaluate((el) => getComputedStyle(el.closest('[role=dialog]') ?? document.body).backgroundColor)
  check(lit !== bg && !/255, 255, 255/.test(bg), 'stars are not lost on the sheet', `${lit} on ${bg}`)
  const box = await stars.boundingBox()
  await page.mouse.click(box.x + box.width * 0.73, box.y + box.height / 2)
  await page.getByRole('button', { name: 'Done' }).click()
  check(await until(() => scoreButton.innerText().then((t) => t.includes('7.5/10'))), 'button shows 7.5/10', await scoreButton.innerText())
  entry = await api(`/api/anime/${ANIME}`)
  check(entry.body?.score === 75, 'half a point stored as 75/100', String(entry.body?.score))
  await page.reload({ waitUntil: 'domcontentloaded' })
  check(await until(() => scoreButton.innerText().then((t) => t.includes('7.5/10')), 45_000), 'score survives a reload')
  await scoreButton.click()
  await page.getByRole('button', { name: 'Remove' }).click()
  await page.getByRole('button', { name: 'Done' }).click()
  check(await until(() => scoreButton.innerText().then((t) => t.includes('Rate'))), 'score can be cleared')

  const fav = page.getByRole('button', { name: /favourite/i })
  await fav.click()
  check(await until(() => fav.getAttribute('aria-pressed').then((v) => v === 'true')), 'favourite toggles on')
  await page.getByRole('button', { name: 'Add a note' }).click()
  const note = page.getByPlaceholder(/Your note/)
  await note.fill('rewatch in winter')
  await note.blur()
  check(await until(async () => (await api(`/api/anime/${ANIME}`)).body?.bookmark?.note === 'rewatch in winter'), 'note saved on blur')
  await page.screenshot({ path: `${shots}/features-series.png` })

  await page.goto(`${BASE}/library?status=favourites`, { waitUntil: 'domcontentloaded' })
  check(await until(() => page.locator(`a[href="/anime/${ANIME}"]`).count().then((n) => n > 0)), 'favourites tab lists the show')
  const favs = await api('/api/bookmarks')
  check(favs.body?.items?.length === 1, 'bookmarks endpoint has one favourite')
}

await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
const choose = page.getByRole('button', { name: 'Choose release' })
check(await until(() => choose.isVisible(), 30_000), 'watch page offers Choose release')
await choose.click()
const dialog = page.getByRole('dialog', { name: 'Choose a release' })
check(await until(() => dialog.isVisible()), 'release picker opens')
check(
  await until(async () => {
    const text = await dialog.innerText()
    return /seeders/.test(text) || /No release found|couldn't search for releases/.test(text)
  }, 60_000),
  'picker lists releases or says why there are none',
)
await page.screenshot({ path: `${shots}/features-picker.png` })
await page.keyboard.press('Escape')
check(await until(() => dialog.isVisible().then((v) => !v)), 'picker closes on Escape')

await page.goto(`${BASE}/browse`, { waitUntil: 'domcontentloaded' })
const random = page.getByRole('button', { name: /Surprise me/ })
await random.click()
check(await until(() => page.url().includes('/anime/'), 30_000), 'random lands on a series page', page.url())
await page.goto(`${BASE}/browse?genres=Romance,Comedy&formats=TV`, { waitUntil: 'domcontentloaded' })
let randomRequest
page.on('request', (r) => {
  if (r.url().includes('/api/random')) randomRequest = r.url()
})
await page.getByRole('button', { name: /Surprise me/ }).click()
check(await until(() => !!randomRequest), 'filtered random asks the server')
check(/genres=Romance%2CComedy/.test(randomRequest ?? '') && /format=TV/.test(randomRequest ?? ''), 'random carries the genre and format filters', randomRequest)

await page.goto(`${BASE}/settings`, { waitUntil: 'domcontentloaded' })
await page.getByRole('navigation', { name: 'Settings sections' }).getByRole('button', { name: 'Storage' }).click()
const find = page.getByRole('button', { name: 'Find', exact: true })
check(await until(() => find.isVisible()), 'orphan clean-up is offered')
await find.click()
check(
  await until(
    async () =>
      (await page.getByText('Nothing orphaned.').isVisible()) ||
      (await page.getByRole('button', { name: /^Delete \d+$/ }).isVisible()),
  ),
  'clean-up says what it found',
)

await page.getByRole('navigation', { name: 'Settings sections' }).getByRole('button', { name: 'Downloads' }).click()
const groups = page.getByLabel('Preferred release groups')
await groups.fill('SubsPlease, Erai-raws')
await groups.blur()
check(
  await until(async () => (await api('/api/prefs')).body?.effective?.['release.prefer_groups'] === '["SubsPlease","Erai-raws"]'),
  'preferred groups saved as a list',
)
await page.reload({ waitUntil: 'domcontentloaded' })
check(await until(() => page.getByLabel('Preferred release groups').inputValue().then((v) => v === 'SubsPlease, Erai-raws')), 'preferred groups survive a reload')

const effective = async () => (await api('/api/prefs')).body?.effective ?? {}
const pick = async (box, name) => {
  await box.click()
  await page.getByRole('option', { name, exact: true }).click()
}
const speedLimit = page.getByRole('combobox', { name: 'Download speed limit' })
await pick(speedLimit, '5 Mbps')
check(await until(async () => (await effective())['downloads.limit_bytes'] === '625000'), 'speed limit saved in bytes a second')
check(await until(() => page.getByText(/plays faster than it downloads/).isVisible()), 'a cap under a 1080p stream says playback waits')
const unit = page.getByRole('combobox', { name: 'Show speeds in' })
await pick(unit, 'MB/s')
check(await until(async () => (await effective())['display.speed'] === 'mbs'), 'speeds set to MB/s')
check(await until(async () => (await speedLimit.innerText()) === '0.6 MB/s'), 'the 5 Mbps cap now reads in MB/s',
  await speedLimit.innerText())
check(await until(() => page.getByText(/Under about 1 MB\/s/).isVisible()), 'the warning names its speed in MB/s too')
await pick(speedLimit, '2 MB/s')
check(await until(async () => (await effective())['downloads.limit_bytes'] === '2097152'), 'a cap in MB/s saved in bytes a second')
await pick(unit, 'Mbps')
check(await until(async () => (await speedLimit.innerText()) === '16.8 Mbps'), 'and back in Mbps it reads 16.8 Mbps',
  await speedLimit.innerText())
const sharing = page.getByRole('combobox', { name: 'Sharing', exact: true })
await pick(sharing, 'Never')
check(await until(async () => (await effective())['downloads.upload'] === 'never'), 'sharing set to never')
check(await until(() => page.getByText(/Downloads get slower/).isVisible()), 'never sharing says downloads get slower')
const torrentNet = page.getByRole('combobox', { name: 'Network for torrents' })
check(await until(() => torrentNet.isVisible()), 'the network for torrents is offered here, on the host')
check((await torrentNet.innerText()) === 'Any network', 'torrents use any network by default')
await torrentNet.click()
const adapters = page.getByRole('listbox', { name: 'Network for torrents' }).getByRole('option')
check(await until(async () => (await adapters.count()) >= 2), 'this machine\'s adapters are listed', String(await adapters.count()))
await page.keyboard.press('Escape')
await pick(speedLimit, 'No limit')
await pick(sharing, 'While downloading')
check(
  await until(async () => {
    const e = await effective()
    return e['downloads.limit_bytes'] === '0' && e['downloads.upload'] === 'while_downloading'
  }),
  'back to no limit, sharing while downloading',
)

copyFileSync(join(LIB, 'Yoru Test Show - 01.mkv'), join(LIB, 'mystery clip.mkv'))
await post('/api/local/scan', {})
let mystery
for (let i = 0; i < 30 && !mystery; i++) {
  await sleep(1000)
  const files = await api('/api/local/files?unmatched=true')
  mystery = (files.body?.items ?? []).find((f) => String(f.path ?? '').includes('mystery clip'))
}
check(!!mystery && !mystery.animeId, 'the copy scanned in as unmatched')
await page.goto(`${BASE}/local`, { waitUntil: 'domcontentloaded' })
const row = page.locator('li', { hasText: 'mystery clip' })
await row.getByRole('button', { name: 'Assign' }).click()
await page.getByLabel('Search for the show').fill('Chainsaw Man')
const hit = page.locator('li button', { hasText: /Chainsaw Man/ }).first()
const offered = await until(() => hit.isVisible(), 30_000)
check(offered, 'search offers a show to pick (AniList reachable)')
if (offered) {
  await hit.click()
  await page.getByLabel('Episode number').fill('9')
  await page.getByRole('button', { name: 'Save', exact: true }).click()
  check(
    await until(async () => {
      const files = await api('/api/local/files')
      const f = (files.body?.items ?? []).find((x) => String(x.path ?? '').includes('mystery clip'))
      return f?.animeId === ANIME && f?.episode === 9
    }),
    'file assigned to episode 9 by hand',
  )
  check(await until(() => row.getByRole('link', { name: 'Play Ep 9' }).isVisible()), 'row now offers to play it')
}
const ep1 = (await api('/api/local/files')).body?.items?.find((f) => String(f.path ?? '').includes('Yoru Test Show - 01'))
check(ep1?.animeId === ANIME && ep1?.episode === 1, 'hand assignment survives a rescan', JSON.stringify(ep1 ?? {}).slice(0, 120))
const localPlay = await post('/api/play', { animeId: ANIME, episode: 1 })
check(localPlay.body?.source === 'local', 'episode 1 still plays from the local file', localPlay.body?.source)
await page.screenshot({ path: `${shots}/features-local.png` })

await post('/api/prefs', { key: 'playback.autoplay', value: 'true' })
await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
const video = page.locator('video')
check(await until(() => video.evaluate((v) => v.readyState >= 1), 60_000), 'episode loads')
await page.mouse.move(400, 300)
await page.getByRole('button', { name: /^Player settings/ }).click()
await page.getByRole('menuitem', { name: /^Speed/ }).click()
await page.getByRole('menuitemradio', { name: '1.5×' }).click()
check(await until(() => video.evaluate((v) => v.playbackRate === 1.5)), 'speed applies to the video')
await video.evaluate((v) => {
  v.volume = 0.3
})
check(await until(() => video.evaluate((v) => Math.abs(v.volume - 0.3) < 0.01)), 'volume set to 30%')
check(await until(() => page.evaluate(() => /"volume":0\.3/.test(localStorage.getItem('yoru.player') ?? ''))), 'volume remembered')
await page.goto(`${BASE}/watch/${ANIME}/9`, { waitUntil: 'domcontentloaded' })
check(await until(() => video.evaluate((v) => v.readyState >= 1), 60_000), 'next episode loads')
check(await until(() => video.evaluate((v) => Math.abs(v.volume - 0.3) < 0.01 && v.playbackRate === 1.5)), 'volume and speed carried to the next episode', await video.evaluate((v) => `vol=${v.volume} rate=${v.playbackRate}`))

const cursorHidden = () =>
  page.evaluate(() => !!document.querySelector('.group\\/player')?.classList.contains('cursor-none'))
await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
check(await until(() => video.evaluate((v) => v.readyState >= 1), 60_000), 'episode 1 loads for the controls check')
await page.mouse.move(400, 300)
await video.evaluate((v) => v.play().catch(() => {}))
check(await until(cursorHidden, 8000), 'controls fade while playing')
await page.keyboard.press('Space')
check(await until(() => video.evaluate((v) => v.paused)), 'space pauses')
await sleep(4000)
check(!(await cursorHidden()), 'controls stay up while paused')
await page.keyboard.press('Space')
check(await until(() => video.evaluate((v) => !v.paused)), 'space resumes')
check(await until(cursorHidden, 8000), 'controls fade again after a keyboard resume')

await sleep(11_000)
const stats = await api('/api/history/stats')
check((stats.body?.totalSeconds ?? 0) > 0, 'played time is counted', String(stats.body?.totalSeconds))
await page.goto(`${BASE}/history`, { waitUntil: 'domcontentloaded' })
check(await until(() => page.getByLabel('Watch stats').isVisible()), 'history page shows watch stats')

await page.goto(`${BASE}/`, { waitUntil: 'domcontentloaded' })
const search = page.getByRole('combobox', { name: 'Search anime' })
await search.fill('Chainsaw')
const option = page.locator('#yoru-search-results [role=option]').first()
check(await until(() => option.isVisible()), 'typing opens instant results')
check(await until(() => option.innerText().then((t) => /Chainsaw Man/.test(t))), 'the library show is listed', await option.innerText().catch(() => ''))
await search.press('ArrowDown')
await search.press('Enter')
check(await until(() => page.url().endsWith(`/anime/${ANIME}`)), 'keyboard pick opens the series page', page.url())
await search.fill('zzzz nothing')
check(await until(() => page.getByText(/^Nothing matches/).isVisible(), 30_000), 'no match says so')
check(await page.getByRole('option', { name: /See all results for/ }).isVisible(), 'all results offered as the last row')
await search.press('Escape')

const aniLink = page.getByRole('link', { name: /^AniList/ })
check(await until(() => aniLink.isVisible()), 'AniList link on the series page')
check((await aniLink.getAttribute('href')) === `https://anilist.co/anime/${ANIME}`, 'AniList link targets the show')
const malLink = page.getByRole('link', { name: /^MyAnimeList/ })
check(await malLink.isVisible(), 'MyAnimeList link on the series page')
const trailerBtn = page.getByRole('button', { name: /Trailer/ }).first()
if (await trailerBtn.isVisible()) {
  await trailerBtn.click()
  const trailer = page.getByRole('dialog', { name: 'Trailer' })
  check(await until(() => trailer.isVisible()), 'trailer opens over the page')
  check(await trailer.locator('iframe').getAttribute('src').then((s) => /youtube-nocookie\.com\/embed\//.test(s ?? '')), 'trailer is an embedded video')
  check(page.url().endsWith(`/anime/${ANIME}`), 'still on the series page underneath')
  await page.keyboard.press('Escape')
  check(await until(() => trailer.isVisible().then((v) => !v)), 'Escape closes the trailer')
} else {
  console.log('SKIP trailer: none listed for this show')
}

await post('/api/score', { animeId: ANIME, score: 80 })
await page.goto(`${BASE}/library?sort=score`, { waitUntil: 'domcontentloaded' })
check(await until(() => page.locator(`a[href="/anime/${ANIME}"]`).first().isVisible()), 'library lists the show')
check(await until(() => page.getByTitle('Your score').first().innerText().then((t) => /8\/10/.test(t))), 'own score shown on the card')
await page.getByLabel('Filter library').fill('zzzz')
check(await until(() => page.getByText('No match in your list').isVisible()), 'filter narrows the list to nothing')
await page.getByLabel('Filter library').fill('Chainsaw')
check(await until(() => page.locator(`a[href="/anime/${ANIME}"]`).first().isVisible()), 'filter finds the show')
check(await until(() => page.url().includes('q=Chainsaw')), 'filter lives in the URL')
await page.getByRole('button', { name: 'Your score', exact: true }).click()
await page.getByRole('option', { name: 'Title A to Z' }).click()
check(await until(() => page.url().includes('sort=title')), 'sort lives in the URL')

check(seed('-extras'), 'filler and notification rows seeded')
await post('/api/prefs', { key: 'playback.skip_filler', value: 'true', animeId: ANIME })
const nextApi = await api(`/api/episodes/next?id=${ANIME}&after=1`)
check(nextApi.body?.next === 3, 'next after 1 skips the filler episode 2', String(nextApi.body?.next))
await post('/api/prefs', { key: 'playback.autonext', value: 'false' })
await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
check(await until(() => video.evaluate((v) => v.readyState >= 1), 60_000), 'episode 1 loads for the up-next check')
await video.evaluate((v) => {
  v.currentTime = v.duration - 0.5
})
const upNext = page.getByRole('region', { name: 'Up next' })
check(await until(() => upNext.isVisible(), 20_000), 'up-next card appears at the end')
check(
  await page.evaluate(() => {
    const card = document.querySelector('[role="region"][aria-label="Up next"]')
    return !!card && !!document.querySelector('.group\\/player')?.contains(card)
  }),
  'up-next card sits inside the player',
)
check(await until(() => upNext.innerText().then((t) => /Episode 3/.test(t))), 'up next is episode 3, not the filler', await upNext.innerText().catch(() => ''))
check(await upNext.getByRole('button', { name: 'Play now' }).isVisible(), 'without auto-next it only offers a button')
await upNext.getByRole('button', { name: 'Dismiss' }).click()
check(await until(() => upNext.isVisible().then((v) => !v)), 'dismiss hides the card')

await post('/api/prefs', { key: 'playback.autonext', value: 'true' })
await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
check(await until(() => video.evaluate((v) => v.readyState >= 1), 60_000), 'episode 1 reloads')
await video.evaluate((v) => {
  v.currentTime = v.duration - 0.5
})
check(await until(() => upNext.isVisible(), 20_000), 'countdown card appears with auto-next on')
check(await until(() => upNext.getByRole('timer', { name: /Plays in [1-5] seconds/ }).isVisible()), 'card counts down from 5')
await upNext.getByRole('button', { name: 'Cancel' }).click()
await sleep(6500)
check(page.url().endsWith(`/watch/${ANIME}/1`), 'cancel stops the countdown', page.url())
await video.evaluate((v) => {
  v.currentTime = v.duration - 0.5
  void v.play()
})
check(await until(() => page.url().endsWith(`/watch/${ANIME}/3`), 20_000), 'auto-next lands on episode 3 after five seconds', page.url())
await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
check(await until(() => video.evaluate((v) => v.readyState >= 1), 60_000), 'episode 1 loads for the fullscreen check')
await page.evaluate(() => {
  document.querySelector('.group\\/player').dataset.mark = 'kept'
})
const wentFullscreen = await page
  .evaluate(() => document.querySelector('.group\\/player').requestFullscreen().then(() => true))
  .catch(() => false)
await video.evaluate((v) => {
  v.currentTime = v.duration - 0.5
  void v.play()
})
check(await until(() => page.url().endsWith(`/watch/${ANIME}/3`), 25_000), 'auto-next moved to episode 3', page.url())
check(
  await page.evaluate(() => document.querySelector('.group\\/player')?.dataset.mark === 'kept'),
  'the player element survived the episode change',
)
if (wentFullscreen) {
  check(await page.evaluate(() => !!document.fullscreenElement), 'still fullscreen on the next episode')
} else {
  console.log('SKIP fullscreen is not available in this browser; element continuity checked instead')
}
check(await until(() => video.evaluate((v) => !v.paused), 20_000), 'the next episode plays rather than sitting paused')

await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
check(await until(() => video.evaluate((v) => v.readyState >= 1), 60_000), 'episode 1 loads for the skip check')
const dur = Math.round(await video.evaluate((v) => v.duration))
const marks = await api(`/api/episode/skips?anime=${ANIME}&episode=1&duration=${dur}`)
const sources = (marks.body?.ranges ?? []).map((r) => r.source).join(',')
check(sources === 'chapters,chapters', 'skip ranges come from the file chapters', sources)
const kinds = (marks.body?.ranges ?? []).map((r) => r.kind).join(',')
check(kinds === 'op,ed', 'both an opening and an ending were found', kinds)
const op = (marks.body?.ranges ?? []).find((r) => r.kind === 'op')
check(op && Math.round(op.start) === 10 && Math.round(op.end) === 40, 'the opening carries the chapter times', JSON.stringify(op))
const guessed = await api(`/api/episode/skips?anime=${ANIME}&episode=1`)
check((guessed.body?.ranges ?? []).some((r) => r.source === 'chapters'), 'chapters resolve without a duration',
  JSON.stringify(guessed.body?.ranges))
await page.mouse.move(400, 300)
const marker = page.locator('div.group\\/scrub div[title^="Opening"]')
check(await until(() => marker.first().isVisible(), 20_000), 'the opening is marked on the scrub bar',
  await marker.first().getAttribute('title').catch(() => 'absent'))
check(await until(() => page.locator('div.group\\/scrub div[title^="Ending"]').first().isVisible()), 'the ending is marked too')

await post('/api/progress', { animeId: ANIME, episode: 3, position: 40, duration: 180, played: 40 })
await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
check(await until(() => video.evaluate((v) => v.readyState >= 1), 60_000), 'episode 1 loads before the switch')
await page.locator(`a[href="/watch/${ANIME}/3"]`).first().click()
check(await until(() => page.url().endsWith(`/watch/${ANIME}/3`)), 'switched episode without a page load', page.url())
check(
  await until(() => video.evaluate((v) => v.currentTime > 25), 45_000),
  'resumes at the saved position after an in-app switch',
  await video.evaluate((v) => `t=${v.currentTime.toFixed(1)}`).catch(() => '?'),
)

const thirdPlay = await post('/api/play', { animeId: ANIME, episode: 3 })
check(thirdPlay.body?.source === 'local', 'episode 3 plays from the local copy, not a torrent', thirdPlay.body?.source)

const notifyContext = await browser.newContext({ viewport: { width: 1280, height: 900 } })
await notifyContext.grantPermissions(['notifications'], { origin: BASE })
const notifyPage = await notifyContext.newPage()
await notifyPage.addInitScript(() => {
  window.__notes = []
  class FakeNotification {
    constructor(title, opts) {
      window.__notes.push({ title, body: opts?.body })
    }
    static permission = 'granted'
    static requestPermission() {
      return Promise.resolve('granted')
    }
  }
  window.Notification = FakeNotification
  ServiceWorkerRegistration.prototype.showNotification = function (title, opts) {
    window.__notes.push({ title, body: opts?.body })
    return Promise.resolve()
  }
})
await notifyPage.goto(`${BASE}/settings?tab=Notifications`, { waitUntil: 'domcontentloaded' })
const desktopSwitch = notifyPage.getByRole('switch', { name: 'Alerts on this device' })
check(await until(() => desktopSwitch.isVisible()), 'alerts switch offered')
await desktopSwitch.click()
check(await until(() => notifyPage.evaluate(() => localStorage.getItem('yoru.notify.desktop') === '1')), 'alerts switch turns on')
await notifyPage.goto(`${BASE}/`, { waitUntil: 'domcontentloaded' })
await sleep(1500)
check(await notifyPage.evaluate(() => window.__notes.length === 0), 'existing notifications are not replayed')
await post('/api/prefs', { key: 'notify.enabled', value: 'true' })
check(seed('-extras'), 'a fresh notification seeded')
await notifyPage.reload({ waitUntil: 'domcontentloaded' })
check(
  await until(() => notifyPage.evaluate(() => window.__notes.length === 1 && /Episode 7/.test(window.__notes[0].title)), 10_000),
  'a new notification pops up on the desktop',
  await notifyPage.evaluate(() => JSON.stringify(window.__notes)),
)
await notifyContext.close()

const phone = await browser.newContext({ viewport: { width: 420, height: 800 }, hasTouch: true, isMobile: true })
const phonePage = await phone.newPage()
await phonePage.goto(`${BASE}/watch/${ANIME}/9`, { waitUntil: 'domcontentloaded' })
const pv = phonePage.locator('video')
check(await until(() => pv.evaluate((v) => v.readyState >= 1), 60_000), 'phone player loads')
await pv.evaluate((v) => {
  v.currentTime = 30
  v.pause()
})
const pbox = await pv.boundingBox()
const tapAt = async (fx) => {
  await phonePage.touchscreen.tap(pbox.x + pbox.width * fx, pbox.y + pbox.height / 2)
}
await tapAt(0.85)
await sleep(80)
await tapAt(0.85)
check(await until(() => pv.evaluate((v) => v.currentTime >= 39 && v.currentTime <= 42)), 'double tap on the right seeks forward ten seconds', String(await pv.evaluate((v) => v.currentTime)))
await pv.evaluate((v) => {
  v.pause()
  v.currentTime = 40
})
await sleep(400)
await tapAt(0.15)
await sleep(80)
await tapAt(0.15)
check(await until(() => pv.evaluate((v) => v.currentTime >= 29 && v.currentTime <= 31.5)), 'double tap on the left seeks back ten seconds', String(await pv.evaluate((v) => v.currentTime)))
await pv.evaluate((v) => v.pause())
await sleep(400)
await tapAt(0.5)
check(await until(() => pv.evaluate((v) => !v.paused)), 'single tap plays')
await phone.close()

const android = await browser.newContext({
  viewport: { width: 420, height: 800 },
  hasTouch: true,
  isMobile: true,
  userAgent: 'Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Mobile Safari/537.36',
})
const ap = await android.newPage()
await ap.goto(`${BASE}/watch/${ANIME}/9`, { waitUntil: 'domcontentloaded' })
const openInApp = ap.getByRole('button', { name: /^(Open or save|Open)$/ })
check(await until(() => openInApp.isVisible(), 60_000), 'open or save is offered')
await openInApp.click()
const chooser = ap.getByRole('link', { name: 'Choose an app' })
check(await until(() => chooser.isVisible(), 15_000), 'android gets one link to its app chooser')
const intent = (await chooser.getAttribute('href')) ?? ''
check(/^intent:\/\/127\.0\.0\.1:\d+\/x\/[^/]+\/[^#]+#Intent;scheme=http;type=video\/\*;/.test(intent), 'the chooser hands over this file as a video', intent)
const appLink = await ap.getByLabel('Link to the episode').inputValue()
const firstBytes = await fetch(appLink, { headers: { Range: 'bytes=0-15' } })
check(
  firstBytes.status === 206 && (await firstBytes.arrayBuffer()).byteLength === 16,
  'the link plays from its first byte, ranged',
  String(firstBytes.status),
)
const saveHref = (await ap.getByRole('link', { name: 'Download the file' }).getAttribute('href')) ?? ''
const saved = await fetch(saveHref, { headers: { Range: 'bytes=0-15' } })
check(/^attachment; filename=/.test(saved.headers.get('content-disposition') ?? ''), 'Download the file downloads it',
  `${saved.status} ${saved.headers.get('content-disposition')}`)
await android.close()

const FRIEREN = 154587
const upNextKeys = async () =>
  ((await api('/api/upnext')).body?.items ?? []).map((it) => `${it.animeId}:${it.episode}`).join(' ')
await api('/api/upnext', { method: 'DELETE' })
await page.goto(`${BASE}/anime/${ANIME}`, { waitUntil: 'domcontentloaded' })
const moreNine = page.getByRole('button', { name: 'More for episode 9', exact: true })
check(await until(() => moreNine.isVisible(), 30_000), 'episode rows have a More menu')
await moreNine.click()
const addNine = page.getByRole('menuitem', { name: 'Add to Up next' })
check(await until(() => addNine.isVisible()), 'which offers Add to Up next')
await addNine.click()
check(await until(async () => (await upNextKeys()) === `${ANIME}:9`), 'it put episode 9 on the list', await upNextKeys())
await moreNine.click()
check(
  await until(() => page.getByRole('menuitem', { name: 'Remove from Up next' }).isVisible()),
  'the menu then offers to take it off',
)
await page.keyboard.press('Escape')
check(await until(() => page.getByText('In Up next').first().isVisible()), 'the row says In Up next')
await post('/api/upnext', { animeId: FRIEREN, episode: 1 })

await page.goto(`${BASE}/`, { waitUntil: 'domcontentloaded' })
const upNextRail = page.locator('section').filter({ has: page.getByRole('heading', { name: 'Up next', exact: true }) })
check(await until(() => upNextRail.isVisible(), 15_000), 'Home shows the Up next row while it has episodes')
check(await upNextRail.getByText(/^2 episodes/).isVisible(), 'the row says how much is on it')
await upNextRail.getByRole('button', { name: 'Edit list' }).click()
const sheet = page.getByRole('dialog', { name: 'Edit Up next' })
check(await until(() => sheet.isVisible()), 'Edit list opens the sheet')
await sheet.getByRole('button', { name: /^More for / }).last().click()
await page.getByRole('menuitem', { name: 'Move to top' }).click()
check(await until(async () => (await upNextKeys()).startsWith(`${FRIEREN}:`)), 'Move to top puts that show first', await upNextKeys())
const rowOrder = () => sheet.locator('[data-show]').evaluateAll((els) => els.map((e) => e.dataset.show).join(' '))
await until(async () => (await rowOrder()) === `${FRIEREN} ${ANIME}`)
await sleep(300)
const grips = sheet.getByRole('button', { name: /^Reorder / })
const gripFrom = await sheet.locator(`[data-show="${FRIEREN}"]`).getByRole('button', { name: /^Reorder / }).boundingBox()
const gripTo = await sheet.locator(`[data-show="${ANIME}"]`).getByRole('button', { name: /^Reorder / }).boundingBox()
await page.mouse.move(gripFrom.x + gripFrom.width / 2, gripFrom.y + gripFrom.height / 2)
await page.mouse.down()
await page.mouse.move(gripTo.x + gripTo.width / 2, gripTo.y + gripTo.height / 2 + 20, { steps: 8 })
await page.mouse.up()
check(await until(async () => (await upNextKeys()).startsWith(`${ANIME}:`)), 'dragging the grip reorders the shows', await upNextKeys())
await until(async () => (await rowOrder()) === `${ANIME} ${FRIEREN}`)
await grips.first().focus()
await page.keyboard.press('ArrowDown')
check(await until(async () => (await upNextKeys()).startsWith(`${FRIEREN}:`)), 'arrow down on the grip moves the show down', await upNextKeys())
check(await until(async () => (await rowOrder()) === `${FRIEREN} ${ANIME}`), 'the rows show the new order', await rowOrder())
check(
  await until(() => page.evaluate(() => /^Reorder /.test(document.activeElement?.getAttribute('aria-label') ?? ''))),
  'the moved show\'s grip keeps the focus',
)
await page.keyboard.press('ArrowUp')
check(await until(async () => (await upNextKeys()).startsWith(`${ANIME}:`)), 'arrow up moves it back', await upNextKeys())
await page.keyboard.press('Escape')
check(await until(() => sheet.isVisible().then((v) => !v)), 'Escape closes the sheet')

const upNextPhone = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })
const upp = await upNextPhone.newPage()
await upp.goto(`${BASE}/`, { waitUntil: 'domcontentloaded' })
const phoneEdit = upp.getByRole('button', { name: 'Edit list' })
check(await until(() => phoneEdit.isVisible(), 15_000), 'the phone shows the Up next row')
await phoneEdit.click()
const phoneSheet = upp.getByRole('dialog', { name: 'Edit Up next' })
check(await until(() => phoneSheet.isVisible()), 'the phone opens the sheet')
const atBottom = async () => {
  const b = await phoneSheet.boundingBox()
  return !!b && Math.abs(b.y + b.height - 844) < 2 && b.width >= 389
}
check(await until(atBottom), 'on a phone it is a bottom sheet', JSON.stringify(await phoneSheet.boundingBox()))
await upNextPhone.close()

await post('/api/prefs', { key: 'playback.autonext', value: 'false' })
await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
check(await until(() => video.evaluate((v) => v.readyState >= 1), 60_000), 'episode 1 loads for the Up next list check')
await video.evaluate((v) => {
  v.currentTime = v.duration - 0.5
  void v.play()
})
check(await until(() => upNext.isVisible(), 20_000), 'the end card appears')
const cardText = async () => (await upNext.innerText().catch(() => '')).replace(/\s+/g, ' ')
check(
  await until(async () => /Next: Episode 9\b|Up next: .+ · Ep 9\b/.test(await cardText())),
  'the card offers the list\'s episode 9, not the show\'s next',
  await cardText(),
)
check(/Then .+ · Ep 1/.test(await cardText()), 'and says what plays after it', await cardText())
await upNext.getByRole('button', { name: 'Play now' }).click()
check(await until(() => page.url().endsWith(`/watch/${ANIME}/9`)), 'Play now goes to the list\'s episode', page.url())

await post('/api/progress', { animeId: ANIME, episode: 9, position: 175, duration: 180, played: 100, final: true })
check(await until(async () => (await upNextKeys()) === `${FRIEREN}:1`), 'a watched episode leaves the list', await upNextKeys())

await post('/api/status', { animeId: ANIME, status: 'CURRENT' })
await page.goto(`${BASE}/`, { waitUntil: 'domcontentloaded' })
await page.getByRole('button', { name: 'Edit list' }).click()
check(await until(() => sheet.isVisible()), 'the sheet opens again')
await sheet.getByRole('button', { name: 'Add next episodes' }).click()
check(await until(() => page.getByText(/^Added 1$/).isVisible()), 'Add next episodes says what it added')
check(await until(async () => (await upNextKeys()).includes(`${ANIME}:10`)), 'it added the show\'s next unwatched episode', await upNextKeys())
await sheet.getByRole('button', { name: 'Add next episodes' }).click()
check(await until(() => page.getByText('Nothing to add').isVisible()), 'a second press has nothing to add')
await sheet.getByRole('button', { name: 'Clear list' }).click()
await sheet.getByRole('button', { name: 'Clear list' }).click()
check(await until(async () => (await upNextKeys()) === ''), 'Clear list empties it', await upNextKeys())
await page.keyboard.press('Escape')
check(
  await until(async () =>
    (await upNextKeys()) === '' &&
    (!(await upNextRail.isVisible()) || (await upNextRail.getByRole('button', { name: 'Line up episodes' }).isVisible()))),
  'an empty list leaves no queued episodes on Home',
)
await post('/api/prefs', { key: 'playback.autonext', value: 'true' })

const hentai = await api('/api/filters')
check((hentai.body?.genres ?? []).includes('Hentai'), 'Hentai is in the genre vocabulary (AniList reachable)')

await browser.close()
check(errors.length === 0, 'no page errors', errors.join(' | '))
console.log(`\n${failures === 0 ? 'all checks passed' : `${failures} check(s) failed`}`)
process.exit(failures === 0 ? 0 : 1)
