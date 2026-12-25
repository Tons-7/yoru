import { chromium } from 'playwright'
import { copyFileSync, rmSync } from 'node:fs'
import { join } from 'node:path'
import { prepareLocalEpisode } from './harness-lib.mjs'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const ANIME = Number(process.env.YORU_ANIME ?? 127230)
const SHOTS = process.env.SHOTS ?? '.'
const LIB = process.env.YORU_LIB
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const until = async (fn, ms = 10_000) => {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(100)) {
    if (await Promise.resolve().then(fn).catch(() => false)) return true
  }
  return false
}

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}
const post = (path, body) =>
  fetch(BASE + path, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) })

check(await prepareLocalEpisode({ base: BASE, lib: LIB, anime: ANIME, autoplay: false }), 'test episode ready')
await fetch(`${BASE}/api/anime/${ANIME}`)
check((await post('/api/status', { animeId: ANIME, status: 'CURRENT' })).ok, 'the show is on the list')

const browser = await chromium.launch()
const errors = []
const listen = (page) => page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))

const watching = await browser.newContext({ viewport: { width: 1280, height: 900 } })
await watching.clock.install()
const visit = async (path) => {
  const page = await watching.newPage()
  listen(page)
  await page.goto(BASE + path, { waitUntil: 'domcontentloaded' })
  return page
}
const series = await visit(`/anime/${ANIME}`)
const library = await visit('/library?status=CURRENT')
const local = await visit('/local')
const score = series.getByRole('button', { name: 'Your score: 8 out of 10' })
const watched = series.getByLabel(/^Episode 1\b.*\bwatched\b/).first()
const card = library.locator(`main a[href="/anime/${ANIME}"]`).first()
check(await until(() => series.getByLabel(/^Episode 1\b/).first().isVisible(), 30_000), 'the series page is open')
check(await until(() => card.isVisible(), 20_000), 'the library is open')
check(await until(() => local.getByText('Yoru Test Show - 01.mkv').first().isVisible(), 20_000), 'Local files is open')
const minute = () => Promise.all([series, library, local].map((page) => page.clock.runFor(61_000)))
const searching = async () => {
  const now = await (await fetch(`${BASE}/api/episodes?id=${ANIME}`)).json()
  return now.derivePending || now.titlesPending
}
check(await until(async () => !(await searching()), 60_000), 'the first look for episodes and releases is over')
await minute()
await sleep(1500)

const asked = []
series.on('request', (r) => {
  if (/\/api\/(anime|episodes)\b/.test(r.url())) asked.push(new URL(r.url()).pathname + new URL(r.url()).search)
})
await minute()
await sleep(1500)
check(asked.length === 0, 'with nothing changed, the series page is not loaded again', asked.join(' '))

await post('/api/score', { animeId: ANIME, score: 80 })
await post('/api/watched', { animeId: ANIME, episode: 1, watched: true })
copyFileSync(join(LIB, 'Yoru Test Show - 01.mkv'), join(LIB, 'live-refresh-two.mkv'))
await post('/api/local/scan', {})
check(await until(async () => JSON.stringify(await (await fetch(`${BASE}/api/local/files`)).json()).includes('live-refresh-two'), 30_000), 'a new file is on the PC')
check(!(await watched.isVisible()), 'the open page still shows the old state')
await minute()
check(await until(() => score.isVisible()), 'a score given on another device reaches the open series page within a minute')
check(await until(() => watched.isVisible()), 'and so does an episode watched there')
check(await until(async () => (await library.locator('main').innerText()).includes('8/10')), 'the open library shows the score too')
check(await until(() => local.getByText('live-refresh-two.mkv').first().isVisible()), 'a new file shows up in the open Local files')

rmSync(join(LIB, 'live-refresh-two.mkv'))
await post('/api/local/scan', {})
check(await until(async () => (await (await fetch(`${BASE}/api/local`)).json()).stats.missing === 1, 30_000), 'a file deleted from the disk counts as missing')
await local.reload({ waitUntil: 'domcontentloaded' })
const forget = local.getByRole('button', { name: 'Forget 1 missing' })
check(await until(() => forget.isVisible(), 20_000), 'Local files offers to forget it')
check(await until(() => local.getByText('Yoru Test Show - 01.mkv').first().isVisible()) && (await local.getByText('live-refresh-two.mkv').count()) === 0, 'and lists only the files that are there')
await local.getByRole('button', { name: 'Missing only' }).click()
check(await until(() => local.getByText('live-refresh-two.mkv').first().isVisible()), 'Missing only shows it')
await forget.click()
const forgets = local.getByRole('button', { name: 'Forget 1', exact: true })
check(await until(() => forgets.isVisible()) && (await (await fetch(`${BASE}/api/local`)).json()).stats.missing === 1, 'Forget asks first')
await forgets.click()
check(await until(async () => (await local.getByRole('button', { name: /^Forget / }).count()) === 0), 'then the button goes away')
check(await until(() => local.getByText('Yoru Test Show - 01.mkv').first().isVisible()) && (await local.getByText('live-refresh-two.mkv').count()) === 0, 'and the other files stay')
await watching.close()

let down = false
const away = await browser.newContext({ viewport: { width: 1280, height: 900 }, serviceWorkers: 'block' })
await away.route('**/*', (route) => (down ? route.abort('connectionrefused') : route.continue()))
const page = await away.newPage()
listen(page)
await page.goto(`${BASE}/settings`, { waitUntil: 'domcontentloaded' })
const mark = page.locator('header [data-catalogue]').first()
const notice = page.getByRole('status').filter({ hasText: "Can't reach Yoru" })
check(await until(async () => (await mark.getAttribute('data-catalogue')) === 'fresh', 20_000), 'while Yoru answers, the top bar says Up to date')

down = true
await page.getByRole('link', { name: 'Home', exact: true }).first().click()
check(await until(() => notice.isVisible(), 20_000), "with Yoru gone, one message says it can't be reached")
check((await mark.getAttribute('data-catalogue')) === 'gone', 'and the top bar no longer says Up to date', (await mark.getAttribute('data-catalogue')) ?? '')
await sleep(6000)
check((await page.getByText("Couldn't load this").count()) === 0, 'without repeating it on every row')
await page.screenshot({ path: `${SHOTS}/live-gone-home.png` })
await page.setViewportSize({ width: 390, height: 844 })
await sleep(500)
check(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth), 'the message fits a phone')
await page.screenshot({ path: `${SHOTS}/live-gone-phone.png` })
await page.setViewportSize({ width: 1280, height: 900 })
await page.getByRole('link', { name: 'Schedule', exact: true }).first().click()
check(await until(() => page.getByText('This page opens by itself once it answers.').isVisible()), 'a page never opened before says so instead of going blank')
await page.screenshot({ path: `${SHOTS}/live-gone-page.png` })
down = false
check(await until(async () => (await page.locator('main').innerText()).length > 150 && !(await notice.isVisible()), 30_000), 'and opens by itself when Yoru is back')

await page.getByRole('link', { name: 'Library', exact: true }).first().click()
await until(() => page.locator('main a[href^="/anime/"]').first().isVisible(), 20_000)
await page.evaluate(() => window.scrollTo(0, 0))
down = true
await page.getByRole('link', { name: 'Home', exact: true }).first().click()
check(await until(() => notice.isVisible(), 20_000), 'gone again, Home says so')
await sleep(6000)
down = false
check(await until(() => notice.isHidden(), 15_000), 'back again, the message leaves by itself')
check(await until(async () => (await page.locator('main a[href^="/anime/"]').count()) > 5, 30_000), 'and Home fills in without Try again', `${await page.locator('main a[href^="/anime/"]').count()} cards`)
check((await page.getByText("Couldn't load this").count()) === 0, 'with no row left broken')
check((await mark.getAttribute('data-catalogue')) !== 'gone', 'and the top bar is back to normal')

const outdated = async () => {
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, serviceWorkers: 'block' })
  await context.route('**/assets/Schedule-*.js', (route) => route.fulfill({ status: 404, body: 'gone' }))
  await context.route('**/api/client-error', (route) => route.fulfill({ status: 204 }))
  const tab = await context.newPage()
  const loads = []
  tab.on('request', (r) => r.isNavigationRequest() && r.frame() === tab.mainFrame() && loads.push(r.url()))
  return { context, tab, loads }
}
const updated = (tab) => tab.getByText('Yoru was updated', { exact: true })
{
  const { context, tab, loads } = await outdated()
  await tab.goto(`${BASE}/settings`, { waitUntil: 'domcontentloaded' })
  await tab.getByRole('link', { name: 'Schedule', exact: true }).first().click()
  check(await until(() => updated(tab).isVisible(), 20_000), 'a page whose file went away in an update says Yoru was updated')
  await sleep(2000)
  check(loads.length === 2, 'after reloading once by itself', `${loads.length - 1} reloads`)
  await context.close()
}
{
  const { context, tab, loads } = await outdated()
  await tab.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
  await tab.locator('video').first().waitFor({ timeout: 30_000 })
  await tab.evaluate(() => {
    window.__video = document.querySelector('video')
    window.__video.muted = true
    void window.__video.play()
  })
  const plays = () => tab.evaluate(() => document.querySelector('video') === window.__video && !window.__video.paused && window.__video.currentTime > 1)
  check(await until(plays, 30_000), 'with an episode playing')
  await tab.getByRole('link', { name: 'Schedule', exact: true }).first().click()
  check(await until(() => updated(tab).isVisible(), 20_000), 'the same page says so without reloading')
  await sleep(2000)
  check(loads.length === 1 && (await plays()), 'and the episode plays on', `${loads.length - 1} reloads`)
  await context.close()
}

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures === 0 ? '\nall passed' : `\n${failures} FAILED`)
process.exitCode = failures ? 1 : 0
