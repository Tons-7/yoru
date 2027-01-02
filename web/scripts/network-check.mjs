import { chromium } from 'playwright'
import { prepareLocalEpisode } from './harness-lib.mjs'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const ANIME = Number(process.env.YORU_ANIME ?? 127230)
const SHOTS = process.env.SHOTS ?? '.'
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const until = async (fn, ms = 15_000) => {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(200)) if (await Promise.resolve().then(fn).catch(() => false)) return true
  return false
}
const api = async (path, body) =>
  (await fetch(`${BASE}${path}`, body ? { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) } : {}))
    .json()
    .catch(() => ({}))

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}

check(await prepareLocalEpisode({ base: BASE, lib: process.env.YORU_LIB, anime: ANIME }), 'test episode ready')
await api('/api/prefs', { key: 'playback.autoplay', value: 'false' })

const browser = await chromium.launch()
const errors = []

async function phone(type, stored = {}) {
  const context = await browser.newContext({ viewport: { width: 1280, height: 860 } })
  await context.addInitScript(
    ({ type, stored }) => {
      const connection = new EventTarget()
      connection.type = type
      Object.defineProperty(navigator, 'connection', { get: () => connection })
      for (const [k, v] of Object.entries(stored)) localStorage.setItem(k, v)
    },
    { type, stored },
  )
  const page = await context.newPage()
  page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))
  await page.route('**/api/play', async (route) => {
    const answer = await route.fetch()
    const body = await answer.json().catch(() => null)
    return route.fulfill(body?.size ? { response: answer, json: { ...body, size: 1.4e9 } } : { response: answer })
  })
  const opens = []
  page.on('request', (r) => r.url().includes('/api/stream/open') && opens.push(new URL(r.url()).searchParams.get('quality') ?? ''))
  const plans = []
  page.on('response', async (r) => r.url().includes('/api/stream/open') && plans.push((await r.json().catch(() => ({}))).plan ?? {}))
  return { context, page, opens, plans }
}
const plays = (page) =>
  until(() =>
    page.evaluate(async () => {
      const v = document.querySelector('video')
      if (!v || v.readyState < 2) return false
      if (v.paused) await v.play().catch(() => {})
      const from = v.currentTime
      await new Promise((r) => setTimeout(r, 1200))
      return v.currentTime > from + 0.5
    }),
  )

{
  const { context, page, opens, plans } = await phone('cellular')
  await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
  const card = page.getByRole('dialog', { name: "You're on mobile data" })
  check(await until(() => card.isVisible()), 'on mobile data, the episode asks first')
  check(/The file is about .+ Data saver plays it at 480p, about/.test((await card.innerText().catch(() => '')).replace(/\n/g, ' ')),
    'saying its size and data saver’s', (await card.innerText().catch(() => '')).replace(/\n/g, ' '))
  check(opens.length === 0, 'and streams nothing until answered', `${opens.length} opens`)
  await page.screenshot({ path: `${SHOTS}/network-ask.png` })
  await card.getByRole('button', { name: 'Play with data saver' }).click()
  check(await until(() => opens.includes('480')), 'data saver opens it at 480p', opens.join(','))
  check(await until(() => plans.some((p) => p.maxRate > 0 && p.height === 480)), 'capped by the server', JSON.stringify(plans.at(-1)))
  check(await plays(page), 'and it plays')
  await page.reload({ waitUntil: 'domcontentloaded' })
  check(await until(() => opens.filter((q) => q === '480').length >= 2), 'the sitting keeps the answer, unasked', opens.join(','))
  check(!(await card.isVisible().catch(() => false)), 'with no card')
  await context.close()
}

{
  const { context, page, opens } = await phone('cellular')
  await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
  const card = page.getByRole('dialog', { name: "You're on mobile data" })
  await card.waitFor({ timeout: 15_000 })
  await card.getByRole('switch', { name: 'Remember on this device' }).click()
  await card.getByRole('button', { name: 'Play', exact: true }).click()
  check(await until(() => opens.length > 0 && opens.at(-1) === ''), 'Play opens it at full quality', opens.join(','))
  check((await page.evaluate(() => localStorage.getItem('yoru.mobileData'))) === 'full', 'and remembers it on this device')
  await context.close()
}

{
  const { context, page, opens } = await phone('cellular', { 'yoru.mobileData': 'wifi' })
  await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
  const card = page.getByRole('dialog', { name: "You're on mobile data" })
  check(await until(async () => /Wi-Fi only/.test(await card.innerText().catch(() => ''))), 'Wi-Fi only stops it on mobile data, saying so')
  await card.getByRole('button', { name: 'Play once anyway' }).click()
  check(await until(() => opens.length === 1 && opens[0] === ''), 'with a way to play once anyway', opens.join(','))
  await context.close()
}

{
  const { context, page, opens } = await phone('cellular', { 'yoru.mobileData': 'wifi' })
  await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
  const card = page.getByRole('dialog', { name: "You're on mobile data" })
  await card.waitFor({ timeout: 15_000 })
  await card.getByRole('button', { name: 'Play once with data saver' }).click()
  check(await until(() => opens.includes('480')), 'or to play once with data saver', opens.join(','))
  check((await page.evaluate(() => localStorage.getItem('yoru.mobileData'))) === 'wifi', 'without changing the device setting')
  await context.close()
}

const goesOn = (page) =>
  until(() =>
    page.evaluate(async () => {
      const v = document.querySelector('video')
      const from = v?.currentTime ?? 0
      await new Promise((r) => setTimeout(r, 1200))
      return !!v && !v.paused && v.currentTime > from + 0.5
    }),
  )
const place = (page) => page.evaluate(() => document.querySelector('video')?.currentTime ?? 0)

{
  const { context, page, opens } = await phone('wifi', { 'yoru.mobileData': 'wifi' })
  const move = (type) =>
    page.evaluate((type) => {
      navigator.connection.type = type
      navigator.connection.dispatchEvent(new Event('change'))
    }, type)
  const paused = () => page.evaluate(() => document.querySelector('video')?.paused === true)
  await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
  check(await plays(page), 'with Wi-Fi only, it plays on Wi-Fi')
  await page.evaluate(() => (document.querySelector('video').currentTime = 40))
  check(await goesOn(page), 'and after a jump')
  const card = page.getByRole('dialog', { name: "You're on mobile data" })
  await move('cellular')
  check(await until(paused), 'leaving Wi-Fi during the episode pauses it')
  check(await until(async () => /Paused\. This device streams on Wi-Fi only/.test(await card.innerText().catch(() => ''))), 'and asks, saying why')
  await page.screenshot({ path: `${SHOTS}/network-left-wifi.png` })
  await card.getByRole('button', { name: 'Not now' }).click()
  check(await until(async () => !(await card.isVisible())) && (await paused()), 'Not now leaves it paused')
  check(new URL(page.url()).pathname === `/watch/${ANIME}/1`, 'on the same page', page.url())
  await page.evaluate(() => void document.querySelector('video').play().catch(() => {}))
  check(await until(() => card.isVisible()) && (await until(paused)), 'pressing play asks again')
  await move('wifi')
  check(await until(async () => !(await card.isVisible())), 'back on Wi-Fi the question goes away')
  await sleep(1500)
  check(await paused(), 'and nothing starts by itself')
  check(await plays(page), 'but play works again')
  await move('cellular')
  await card.getByRole('button', { name: 'Play once anyway' }).click()
  check(await goesOn(page), 'Play once anyway plays on')
  check(opens.length === 1, 'without opening it again', opens.join(','))
  await page.evaluate(() => sessionStorage.removeItem('yoru.mobileData.sitting'))
  await move('wifi')
  await sleep(300)
  await move('cellular')
  await card.getByRole('button', { name: 'Play once with data saver' }).click()
  check(await until(() => opens.at(-1) === '480'), 'and data saver opens it at 480p', opens.join(','))
  check((await goesOn(page)) && (await place(page)) > 38, 'where it was paused', String(await place(page)))
  await context.close()
}

{
  const { context, page, opens } = await phone('cellular', { 'yoru.mobileData': 'full' })
  await page.unroute('**/api/play')
  const line = await context.newCDPSession(page)
  const speed = (bytes) =>
    line.send('Network.emulateNetworkConditions', { offline: false, latency: 20, downloadThroughput: bytes, uploadThroughput: bytes })
  await line.send('Network.enable')
  const opened = page.waitForResponse((r) => r.url().includes('/api/stream/open'))
  await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
  await opened
  await speed(40_000)
  await page.evaluate(() => void document.querySelector('video')?.play().catch(() => {}))
  check(await until(() => ['1080', '720', '480'].includes(opens.at(-1)), 120_000), 'a line that is too slow lowers the picture', opens.join(','))
  await speed(2_500_000)
  check(await until(() => page.getByText("the connection couldn't keep up").isVisible()), 'and says so')
  const low = opens.length
  check(await plays(page), 'the lowered picture plays')
  await sleep(20_000)
  check(opens.length === low, 'a short good moment changes nothing', opens.join(','))
  await page.evaluate(() => {
    const v = document.querySelector('video')
    const whole = v.duration
    Object.defineProperty(v, 'duration', { configurable: true, get: () => whole + 600 })
  })
  check(await until(() => opens.at(-1) === '', 110_000), 'once the line has been good for a while the picture goes back up', opens.join(','))
  check(await goesOn(page), 'and it plays on')
  check(!(await page.getByText("the connection couldn't keep up").isVisible().catch(() => false)), 'with the note gone')
  await context.close()
}

{
  const { context, page, opens, plans } = await phone('wifi')
  await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
  check(await until(() => opens.length === 1) && opens[0] === '', 'on Wi-Fi it just plays, as it is', opens.join(','))
  check(await plays(page), 'and it plays')
  await page.evaluate(() => (document.querySelector('video').currentTime = 60))
  await sleep(6000)
  let letGo = () => {}
  const wait = new Promise((r) => (letGo = r))
  await page.route('**/api/stream/open*', async (route) => {
    await wait
    await route.continue()
  })
  await page.mouse.move(640, 400)
  await page.getByRole('button', { name: /^Player settings/ }).click()
  await page.getByRole('menuitem', { name: /^Quality/ }).click()
  await page.getByRole('menuitemradio', { name: '720p' }).click()
  check(await until(() => opens.includes('720')), "the player's Quality menu reopens it at 720p", opens.join(','))
  const still = page.locator('canvas[data-held-picture]')
  check(await until(() => still.isVisible()), 'holding the last picture meanwhile')
  const drawn = await still
    .evaluate((c) => c.getContext('2d').getImageData(0, 0, c.width, c.height).data.some((v, i) => i % 4 !== 3 && v > 40))
    .catch(() => false)
  check(drawn, 'a real picture, not black')
  check(await page.getByText('Switching quality').last().isVisible(), 'with a small note')
  const seek = page.getByRole('slider', { name: 'Seek' })
  const [held, whole] = await seek.evaluate((s) => [s.getAttribute('aria-valuenow'), s.getAttribute('aria-valuemax')].map(Number))
  check(held > 58 && whole > 170, 'the seek bar keeps its place', `${held} of ${whole}`)
  await page.screenshot({ path: `${SHOTS}/network-switching.png` })
  await seek.press('PageUp')
  check(await until(async () => Number(await seek.getAttribute('aria-valuenow')) > held + 55), 'and can be moved')
  letGo()
  check(await until(async () => (await still.count()) === 0, 20_000), 'the held picture goes once the new one is there')
  check((await goesOn(page)) && (await place(page)) > held + 50, 'and it plays from the chosen place', String(await place(page)))
  check(await until(async () => (await page.locator('canvas.JASSUB').count()) > 0), 'with its subtitles')
  await page.unrouteAll({ behavior: 'ignoreErrors' })
  check(await until(() => plans.some((p) => p.maxRate === 3000000)), 'capped at 3 Mb/s', JSON.stringify(plans.at(-1)))
  const at = await until(() => page.evaluate(() => (document.querySelector('video')?.currentTime ?? 0) > 50), 20_000)
  check(at, 'where the picture was, not from the start', String(await page.evaluate(() => document.querySelector('video')?.currentTime)))
  check((await page.evaluate(() => localStorage.getItem('yoru.quality'))) === '720', 'kept for this device')
  await page.keyboard.press('i')
  const info = await page.locator('[aria-label="Playback info"]').innerText().catch(() => '')
  check(/capped at 720p/.test(info), 'Playback info says the picture is capped', info.replace(/\n/g, ' | '))
  await page.screenshot({ path: `${SHOTS}/network-quality.png` })

  await page.goto(`${BASE}/settings?tab=Devices`, { waitUntil: 'domcontentloaded' })
  const quality = page.getByRole('combobox', { name: 'Streaming quality' })
  check(await until(async () => (await quality.innerText().catch(() => '')) === '720p'), 'Settings shows this device’s quality')
  await quality.click()
  await page.getByRole('option', { name: 'Auto', exact: true }).click()
  await page.getByRole('combobox', { name: 'On mobile data' }).click()
  await page.getByRole('option', { name: 'Data saver', exact: true }).click()
  check((await page.evaluate(() => [localStorage.getItem('yoru.quality'), localStorage.getItem('yoru.mobileData')].join())) === ',saver',
    'and sets both')
  await context.close()
}

{
  const { context, page, plans } = await phone('wifi')
  await page.goto(`${BASE}/settings?tab=Sound`, { waitUntil: 'domcontentloaded' })
  const soften = page.getByRole('switch', { name: 'Soften flashing' })
  await soften.click()
  check(await until(async () => (await api('/api/prefs')).effective?.['playback.soften_flashing'] === 'true'), 'Soften flashing turns on')
  await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
  check(await until(() => plans.some((p) => p.soften && !p.videoCopy)), 'and episodes are converted with it', JSON.stringify(plans.at(-1)))
  check(await plays(page), 'and play')
  await page.evaluate(() => (document.querySelector('video').currentTime = 60))
  check(await goesOn(page), 'and go on after a jump')
  const before = plans.length
  await page.evaluate(() => {
    history.pushState(null, '', '/settings?tab=Sound')
    window.dispatchEvent(new PopStateEvent('popstate', { state: null }))
  })
  await soften.click()
  check(await until(() => plans.length > before && !plans.at(-1).soften), 'turning it off reaches the episode that is open', JSON.stringify(plans.at(-1)))
  check((await goesOn(page)) && (await place(page)) > 58, 'which goes on where it was', String(await place(page)))
  await soften.click()
  check(await until(() => plans.at(-1).soften === true), 'and so does turning it on', JSON.stringify(plans.at(-1)))
  check(await goesOn(page), 'and it still plays')
  await api('/api/prefs', { key: 'playback.soften_flashing', value: 'false' })

  await page.goto(`${BASE}/settings?tab=About`, { waitUntil: 'domcontentloaded' })
  const converting = page.locator('[data-row]', { hasText: 'Converting' })
  check(await until(() => converting.isVisible()), 'About names what converts', (await converting.innerText().catch(() => '')).replace(/\n/g, ' '))

  await page.route('**/api/update/since', (r) => r.fulfill({ json: { current: '2026.11.26', updatedFrom: '2026.10.20' } }))
  await api('/api/prefs', { key: 'settings.new_seen', value: '' })
  await page.goto(`${BASE}/settings`, { waitUntil: 'domcontentloaded' })
  const tab = page.getByRole('navigation', { name: 'Settings sections' }).getByRole('button', { name: /New/ })
  check(await until(() => tab.isVisible()), 'after an update, Settings has a New tab')
  check(await tab.locator('[aria-label="not seen yet"]').isVisible().catch(() => false), 'marked until seen')
  await page.getByRole('button', { name: 'Profile and settings' }).click()
  check(await page.getByRole('menuitem', { name: /Settings\s*New/ }).isVisible().catch(() => false), 'and in the profile menu')
  await page.keyboard.press('Escape')
  await tab.click()
  await page.getByText('Subtitle look').first().waitFor({ timeout: 10_000 }).catch(() => {})
  const body = await page.locator('body').innerText().catch(() => '')
  check(['Subtitle look', 'Soften flashing', 'Streaming quality', 'Smooth motion', 'Update automatically'].every((l) => body.includes(l)), 'it lists the new settings')
  check(!/Before: /.test(body), 'and no before-and-now list: what changed is in the release notes')
  check(!body.includes('Voice boost'), 'and nothing older')
  await page.getByRole('switch', { name: 'Soften flashing' }).click()
  check(await until(async () => (await api('/api/prefs')).effective?.['playback.soften_flashing'] === 'true'), 'its switches work right there')
  await api('/api/prefs', { key: 'playback.soften_flashing', value: 'false' })
  await page.screenshot({ path: `${SHOTS}/network-new-tab.png`, fullPage: true })
  await page.getByRole('button', { name: 'Seen them' }).click()
  check(await until(async () => !(await tab.locator('[aria-label="not seen yet"]').isVisible().catch(() => false))), 'Seen them clears the mark')
  await page.getByRole('navigation', { name: 'Settings sections' }).getByRole('button', { name: /Accounts/ }).click()
  check(await until(async () => !(await tab.isVisible().catch(() => false))), 'and the tab goes once it is left')

  await page.unroute('**/api/update/since')
  await page.route('**/api/update/since', (r) => r.fulfill({ json: { current: '2026.12.26', updatedFrom: '2026.12.21' } }))
  await api('/api/prefs', { key: 'settings.new_seen', value: '' })
  for (const offered of [true, false]) {
    await page.route('**/api/app/startup', (r) =>
      r.fulfill({ json: { on: false, tray: offered, ...(offered ? { startMenu: { on: false, other: '' } } : {}) } }))
    await page.goto(`${BASE}/settings?tab=New`, { waitUntil: 'domcontentloaded' })
    const row = page.getByRole('switch', { name: 'Yoru in the Start menu' })
    if (offered) {
      check(await until(() => row.isVisible()), 'the New tab offers the Start menu switch')
    } else {
      await page.getByRole('navigation', { name: 'Settings sections' }).getByRole('button', { name: /Playback/ }).waitFor({ timeout: 10_000 }).catch(() => {})
      await page.waitForTimeout(1500)
      check((await row.count()) === 0 && (await tab.count()) === 0, 'and has nothing to say on a computer without a Start menu')
    }
    await page.unroute('**/api/app/startup')
  }

  await page.unroute('**/api/update/since')
  await page.route('**/api/update/since', (r) => r.fulfill({ json: { current: '2099.01.02', updatedFrom: '2099.01.01' } }))
  await api('/api/prefs', { key: 'settings.new_seen', value: '' })
  await page.goto(`${BASE}/settings`, { waitUntil: 'domcontentloaded' })
  const sections = page.getByRole('navigation', { name: 'Settings sections' })
  await sections.getByRole('button', { name: /Playback/ }).waitFor({ timeout: 10_000 }).catch(() => {})
  await page.waitForTimeout(1500)
  check((await sections.getByRole('button', { name: /New/ }).count()) === 0, 'an update with no new options adds no New tab and no mark')
  await context.close()
}

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures ? `\n${failures} FAILED` : '\nall passed')
process.exit(failures ? 1 : 0)
