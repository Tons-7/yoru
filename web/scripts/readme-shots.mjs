import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const shots = process.env.SHOTS ?? '.'
const SHOW = Number(process.env.SHOW ?? 154587)
const EPISODE = Number(process.env.EPISODE ?? 2)
const AT = Number(process.env.AT ?? 305)

const api = async (path, init) => {
  const res = await fetch(BASE + path, { ...init, headers: { 'content-type': 'application/json' } })
  return res.json().catch(() => undefined)
}
const post = (path, body) => api(path, { method: 'POST', body: JSON.stringify(body) })
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const until = async (fn, ms = 15_000) => {
  const end = Date.now() + ms
  while (Date.now() < end) {
    if (await fn().catch(() => false)) return true
    await sleep(250)
  }
  return false
}
const need = (ok, what) => {
  if (ok) return
  console.error(what)
  process.exit(1)
}

await post('/api/prefs', { key: 'downloads.upload', value: 'never' })

const trending = (await api('/api/discover?sort=trending&perPage=12'))?.items ?? []
let listed = 0
for (const show of trending) {
  if (listed === 3) break
  const episode = show.nextEpisode ? show.nextEpisode - 1 : Math.min(show.episodes ?? 1, 3)
  if (episode < 1 || show.isAdult) continue
  await api(`/api/anime/${show.id}`)
  await post('/api/upnext', { animeId: show.id, episode })
  listed++
}
console.log(`${listed} shows on Up next`)
need(listed > 0, 'no trending shows came')

const browser = await chromium.launch()
const page = await browser.newPage({ viewport: { width: 1280, height: 800 }, deviceScaleFactor: 1 })
await page.addInitScript(() => {
  localStorage.setItem('yoru.anime4k', 'off')
  localStorage.setItem('yoru.smooth', 'off')
})
const gotIt = async () => {
  const button = page.getByRole('button', { name: 'Got it' })
  if (await until(() => button.isVisible(), 3000)) {
    await button.click()
    await sleep(600)
  }
}
const settled = () =>
  until(() =>
    page.evaluate(() =>
      [...document.images]
        .filter((img) => {
          const box = img.getBoundingClientRect()
          return box.top < innerHeight && box.bottom > 0 && box.left < innerWidth && box.right > 0 && box.width > 0
        })
        .every((img) => img.complete && img.naturalWidth > 0),
    ),
  )

await page.goto(`${BASE}/`, { waitUntil: 'domcontentloaded' })
await gotIt()
need(await until(() => page.getByRole('heading', { name: 'Up next', exact: true }).isVisible()), 'Up next never showed on Home')
need(await until(() => page.locator('h1').first().isVisible(), 60_000), 'Home never showed its first show')
need(await settled(), 'the covers on Home never loaded')
await sleep(1500)
await page.screenshot({ path: `${shots}/home.jpg`, type: 'jpeg', quality: 85 })

await page.setViewportSize({ width: 1280, height: 1048 })
await page.goto(`${BASE}/anime/${SHOW}`, { waitUntil: 'domcontentloaded' })
need(await until(() => page.getByRole('heading', { name: 'Episodes' }).isVisible(), 30_000), 'the episodes of the show never came')
need(await until(() => page.locator('h1').first().isVisible(), 60_000), 'the show never showed its title')
need(await until(() => page.locator('li img').count().then((n) => n >= 3), 60_000), 'the episode pictures never came')
need(await settled(), 'the pictures of the show never loaded')
await sleep(1500)
await page.screenshot({ path: `${shots}/series.jpg`, type: 'jpeg', quality: 85 })

await page.setViewportSize({ width: 1280, height: 800 })
await page.goto(`${BASE}/watch/${SHOW}/${EPISODE}`, { waitUntil: 'domcontentloaded' })
const video = page.locator('video')
need(await until(() => video.evaluate((v) => v.readyState >= 1), 300_000), 'the episode never started')
await video.evaluate((v, at) => {
  v.currentTime = at
  return v.play().catch(() => {})
}, AT)
need(await until(() => video.evaluate((v, at) => v.currentTime > at + 2 && v.readyState >= 3, AT), 180_000), `the episode never played from ${AT} s`)
await video.evaluate((v) => v.pause())
await page.mouse.move(640, 300)
await sleep(1200)
await page.screenshot({ path: `${shots}/player.jpg`, type: 'jpeg', quality: 85 })

const phone = await browser.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2, isMobile: true, hasTouch: true })
const loaded = () =>
  until(() =>
    phone.evaluate(() =>
      [...document.images].filter((img) => img.getBoundingClientRect().top < innerHeight).every((img) => img.complete && img.naturalWidth > 0),
    ),
  )
for (const [name, path] of [
  ['phone-home', '/'],
  ['phone-series', `/anime/${SHOW}`],
]) {
  await phone.goto(`${BASE}${path}`, { waitUntil: 'domcontentloaded' })
  const button = phone.getByRole('button', { name: 'Got it' })
  if (await until(() => button.isVisible(), 3000)) await button.click()
  need(await until(() => phone.locator('h1').first().isVisible(), 60_000), `${name} never showed its title`)
  await loaded()
  await sleep(1500)
  await phone.screenshot({ path: `${shots}/${name}.jpg`, type: 'jpeg', quality: 85 })
}

await browser.close()
console.log(`shots in ${shots}`)
