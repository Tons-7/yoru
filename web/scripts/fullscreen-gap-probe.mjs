import { chromium } from 'playwright'
import { prepareLocalEpisode } from './harness-lib.mjs'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const ANIME = Number(process.env.YORU_ANIME ?? 127230)
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const get = (path) => fetch(BASE + path).then((r) => r.json())
const post = (path, body) =>
  fetch(BASE + path, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body ?? {}) })

if (!(await prepareLocalEpisode({ base: BASE, lib: process.env.YORU_LIB, anime: ANIME }))) throw new Error('no test episode')
let status = await get('/api/smooth')
if (!status.ready) {
  await post('/api/setup/install/flyhigh')
  for (let i = 0; i < 120 && !status.ready; i++) {
    await sleep(1000)
    status = await get('/api/smooth')
  }
}
if (!status.ready) throw new Error('FlyHigh did not install')

const browser = await chromium.launch({
  headless: false,
  ignoreDefaultArgs: ['--disable-backgrounding-occluded-windows', '--disable-renderer-backgrounding', '--disable-background-timer-throttling'],
  args: ['--autoplay-policy=no-user-gesture-required', '--enable-unsafe-webgpu', '--enable-features=Vulkan', '--force-high-performance-gpu'],
})

const record = () => {
  window.__log = []
  window.__presents = 0
  const take = GPUCanvasContext.prototype.getCurrentTexture
  GPUCanvasContext.prototype.getCurrentTexture = function (...a) {
    window.__presents++
    return take.apply(this, a)
  }
  document.addEventListener('fullscreenchange', () => window.__log.push({ t: performance.now(), event: document.fullscreenElement ? 'fullscreen on' : 'fullscreen off' }))
  document.addEventListener('visibilitychange', () => window.__log.push({ t: performance.now(), event: document.hidden ? 'hidden' : 'visible' }))
  const tick = () => {
    const video = document.querySelector('video')
    const canvas = video?.previousElementSibling
    const shown = canvas instanceof HTMLCanvasElement ? Number(getComputedStyle(canvas).opacity) : -1
    window.__log.push({ t: performance.now(), shown, presents: window.__presents, time: video?.currentTime ?? -1, paused: video?.paused ?? true })
    requestAnimationFrame(tick)
  }
  requestAnimationFrame(tick)
}

const brightness = async (page) => {
  const png = (await page.screenshot()).toString('base64')
  return page.evaluate(async (b64) => {
    const bmp = await createImageBitmap(await (await fetch(`data:image/png;base64,${b64}`)).blob())
    const c = new OffscreenCanvas(64, 36)
    const x = c.getContext('2d')
    x.drawImage(bmp, 0, 0, 64, 36)
    const d = x.getImageData(0, 0, 64, 36).data
    let sum = 0
    for (let i = 0; i < d.length; i += 4) sum += (d[i] + d[i + 1] + d[i + 2]) / 3
    return Math.round(sum / (d.length / 4))
  }, png)
}

const state = (page) =>
  page.evaluate(() => {
    const video = document.querySelector('video')
    const canvas = video?.previousElementSibling
    const isCanvas = canvas instanceof HTMLCanvasElement
    return {
      covering: isCanvas && getComputedStyle(canvas).opacity === '1',
      size: isCanvas ? `${canvas.width}x${canvas.height}` : '',
      target: isCanvas ? Number(canvas.dataset.target ?? 0) : 0,
      shown: isCanvas ? Number(canvas.dataset.shown ?? 0) : 0,
      gaveUp: [...document.querySelectorAll('body *')].some((e) => e.childElementCount === 0 && /turned itself off/i.test(e.textContent ?? '')),
      playing: !!video && !video.paused,
    }
  })

function measure(log, label) {
  const ev = log.filter((e) => e.event === label).at(-1)
  if (!ev) return { event: label, missing: true }
  const after = log.filter((e) => !e.event && e.t >= ev.t && e.t < ev.t + 4000)
  const before = log.filter((e) => !e.event && e.t < ev.t).at(-1)
  let hiddenFrom = null
  let plain = 0
  for (const e of after) {
    if (e.shown < 1 && hiddenFrom === null) hiddenFrom = e.t
    if (e.shown >= 1 && hiddenFrom !== null) {
      plain += e.t - hiddenFrom
      hiddenFrom = null
    }
  }
  if (hiddenFrom !== null && after.length) plain += after.at(-1).t - hiddenFrom
  let stall = 0
  for (let i = 1; i < after.length; i++) {
    if (after[i].presents !== after[i - 1].presents) continue
    let j = i
    while (j < after.length && after[j].presents === after[i - 1].presents) j++
    stall = Math.max(stall, after[Math.min(j, after.length - 1)].t - after[i - 1].t)
    i = j
  }
  const first = after.find((e) => e.shown >= 1 && e.presents > (before?.presents ?? 0))
  return {
    event: label,
    plainPictureMs: Math.round(plain),
    longestWaitForNewPictureMs: Math.round(stall),
    firstNewPictureAfterMs: first ? Math.round(first.t - ev.t) : null,
  }
}

const mark = (page, label) => page.evaluate((l) => window.__log.push({ t: performance.now(), event: l }), label)

const modes = [
  { label: 'smooth motion only', store: { 'yoru.smooth': 'on', 'yoru.anime4k': 'off' } },
  { label: 'Anime4K only', store: { 'yoru.smooth': 'off', 'yoru.anime4k': 'balanced' }, big: true },
  { label: 'smooth motion + Anime4K', store: { 'yoru.smooth': 'on', 'yoru.anime4k': 'balanced' }, big: true },
  { label: 'plain video', store: { 'yoru.smooth': 'off', 'yoru.anime4k': 'off' } },
]
const actions = (process.env.PROBE_ACTIONS ?? 'fullscreen,tab,minimize,resize,pause,speed,seek').split(',')

for (const mode of (process.env.PROBE_MODES ?? '0,1,2').split(',').map(Number).map((i) => modes[i])) {
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, ...(mode.big ? { screen: { width: 2560, height: 1440 } } : {}) })
  await context.addInitScript((s) => {
    for (const [k, v] of Object.entries(s)) localStorage.setItem(k, v)
  }, mode.store)
  await context.addInitScript(record)
  const page = await context.newPage()
  const warnings = []
  page.on('console', (m) => {
    const t = m.text()
    if ((m.type() === 'warning' || m.type() === 'error') && !t.includes('powerPreference')) warnings.push(t.slice(0, 160))
  })
  page.on('pageerror', (e) => warnings.push(`error: ${e.message.slice(0, 160)}`))
  await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
  const video = page.locator('video')
  await video.waitFor({ timeout: 60000 })
  for (let i = 0; i < 40; i++) {
    if (await video.evaluate((v) => !v.paused && v.currentTime > 1).catch(() => false)) break
    await video.evaluate((v) => v.play().catch(() => {})).catch(() => {})
    await sleep(1000)
  }
  await video.evaluate((v) => (v.currentTime = 3))
  await sleep(8000)
  const start = await state(page)
  const results = []
  const cdp = await context.newCDPSession(page)
  const { windowId } = await cdp.send('Browser.getWindowForTarget')
  await cdp.send('Emulation.setFocusEmulationEnabled', { enabled: false }).catch(() => {})
  for (const action of actions) {
    await page.evaluate(() => (window.__log = []))
    const t0 = await video.evaluate((v) => v.currentTime)
    const labels = []
    if (action === 'fullscreen') {
      await page.mouse.move(640, 400)
      await page.keyboard.press('f')
      await sleep(2500)
      results.push({ action, litInFullscreen: await brightness(page) })
      await sleep(1500)
      await page.keyboard.press('f')
      await sleep(2500)
      results.push({ action: 'after fullscreen', litWindowed: await brightness(page) })
      await sleep(1500)
      labels.push('fullscreen on', 'fullscreen off')
    } else if (action === 'tab') {
      const top = await browser.newBrowserCDPSession()
      const own = (await cdp.send('Target.getTargetInfo')).targetInfo
      const { targetId } = await top.send('Target.createTarget', { url: 'about:blank', browserContextId: own.browserContextId, newWindow: false, background: false })
      await top.send('Target.activateTarget', { targetId })
      await sleep(5000)
      const hidden = await page.evaluate(() => document.visibilityState)
      await top.send('Target.activateTarget', { targetId: own.targetId })
      await sleep(4000)
      await top.send('Target.closeTarget', { targetId })
      await top.detach()
      results.push({ action: 'tab', whileAway: hidden })
      labels.push('visible')
    } else if (action === 'minimize') {
      await cdp.send('Browser.setWindowBounds', { windowId, bounds: { windowState: 'minimized' } })
      await sleep(5000)
      const hidden = await page.evaluate(() => document.visibilityState)
      await cdp.send('Browser.setWindowBounds', { windowId, bounds: { windowState: 'normal' } })
      await sleep(4000)
      results.push({ action: 'minimize', whileAway: hidden })
      labels.push('visible')
    } else if (action === 'resize') {
      await mark(page, 'resize')
      await page.setViewportSize({ width: 900, height: 600 })
      await sleep(3000)
      await mark(page, 'resize back')
      await page.setViewportSize({ width: 1280, height: 800 })
      await sleep(4000)
      labels.push('resize', 'resize back')
    } else if (action === 'pause') {
      await video.evaluate((v) => v.pause())
      await sleep(3000)
      await mark(page, 'play')
      await video.evaluate((v) => v.play())
      await sleep(4000)
      labels.push('play')
    } else if (action === 'speed') {
      await mark(page, 'speed 1.5x')
      await video.evaluate((v) => (v.playbackRate = 1.5))
      await sleep(3000)
      await mark(page, 'speed 1x')
      await video.evaluate((v) => (v.playbackRate = 1))
      await sleep(4000)
      labels.push('speed 1.5x', 'speed 1x')
    } else if (action === 'seek') {
      await mark(page, 'seek')
      await video.evaluate((v) => (v.currentTime = Math.min(v.duration - 30, v.currentTime + 20)))
      await sleep(4000)
      labels.push('seek')
    }
    const log = await page.evaluate(() => window.__log)
    const t1 = await video.evaluate((v) => v.currentTime)
    const after = await state(page)
    results.push({
      action,
      transitions: labels.map((l) => measure(log, l)),
      kept: { playing: after.playing, videoMovedS: +(t1 - t0).toFixed(1), covering: after.covering, size: after.size, fps: `${start.target}->${after.target}`, gaveUp: after.gaveUp },
    })
    await sleep(3000)
  }
  console.log(JSON.stringify({ mode: mode.label, start, results, warnings: warnings.slice(0, 6) }))
  await context.close()
}
await browser.close()
