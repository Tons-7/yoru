import { rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const ANIME = Number(process.env.YORU_ANIME ?? 127230)
const LIB = process.env.YORU_LIB
const EPISODE = 9
const ROUNDS = Number(process.env.PROBE_ROUNDS ?? 6)
const EVERY = Number(process.env.PROBE_EVERY_MS ?? 2000)
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const api = (path, init) => fetch(BASE + path, { headers: { 'content-type': 'application/json' }, ...init }).then((r) => r.json().catch(() => ({})))
const post = (path, body) => api(path, { method: 'POST', body: JSON.stringify(body ?? {}) })

for (let i = 0; i < 60; i++) {
  if (await fetch(`${BASE}/api/setup`).then((r) => r.ok, () => false)) break
  await sleep(1000)
}
await post('/api/local/paths', { paths: [LIB] })
await post('/api/local/scan', {})
let file
for (let i = 0; i < 30 && !file; i++) {
  await sleep(1000)
  file = ((await api('/api/local/files')).items ?? []).find((f) => String(f.path ?? '').includes('Yoru Test Show - 07'))
}
if (!file) throw new Error('no episode with fonts; run with YORU_FONTS=1')
await post('/api/local/assign', { id: file.id, animeId: ANIME, episode: EPISODE })
await post('/api/prefs', { key: 'playback.anime4k', value: process.env.PROBE_ANIME4K === '0' ? 'false' : 'true' })
let smooth = await api('/api/smooth')
if (!smooth.ready) {
  await post('/api/setup/install/flyhigh')
  for (let i = 0; i < 120 && !smooth.ready; i++) {
    await sleep(1000)
    smooth = await api('/api/smooth')
  }
}
if (!smooth.ready) throw new Error('FlyHigh did not install')

const browser = await chromium.launch({
  headless: true,
  channel: 'chromium',
  args: ['--autoplay-policy=no-user-gesture-required', '--enable-unsafe-webgpu', '--enable-features=Vulkan', '--force-high-performance-gpu'],
})
const context = await browser.newContext({ viewport: { width: 1400, height: 1000 }, screen: { width: 2560, height: 1440 } })
await context.addInitScript(() => {
  localStorage.setItem('yoru.smooth', 'on')
  window.__p = { presents: 0, pipelines: 0, devices: 0, renderers: 0, gaps: [], last: 0 }
  const p = window.__p
  const take = GPUCanvasContext.prototype.getCurrentTexture
  GPUCanvasContext.prototype.getCurrentTexture = function (...a) {
    p.presents++
    return take.apply(this, a)
  }
  for (const name of ['createRenderPipeline', 'createComputePipeline', 'createRenderPipelineAsync', 'createComputePipelineAsync']) {
    const make = GPUDevice.prototype[name]
    GPUDevice.prototype[name] = function (...a) {
      p.pipelines++
      return make.apply(this, a)
    }
  }
  const ask = GPUAdapter.prototype.requestDevice
  GPUAdapter.prototype.requestDevice = function (...a) {
    p.devices++
    return ask.apply(this, a)
  }
  new MutationObserver((changes) => {
    for (const c of changes) for (const n of c.addedNodes) if (n instanceof HTMLCanvasElement && n.classList.contains('JASSUB')) p.renderers++
  }).observe(document, { childList: true, subtree: true })
  const tick = (now) => {
    if (p.last && now - p.last > 50) p.gaps.push(Math.round(now - p.last))
    p.last = now
    requestAnimationFrame(tick)
  }
  requestAnimationFrame(tick)
  p.long = 0
  new PerformanceObserver((list) => {
    p.long += list.getEntries().length
  }).observe({ type: 'longtask', buffered: false })
})
const page = await context.newPage()
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 160)))
page.on('console', (m) => m.type() === 'warning' && /anime4k|smooth|jassub/i.test(m.text()) && errors.push(m.text().slice(0, 160)))

await page.goto(`${BASE}/watch/${ANIME}/${EPISODE}`, { waitUntil: 'domcontentloaded' })
const adapter = await page.evaluate(async () => {
  const a = await navigator.gpu?.requestAdapter({ powerPreference: 'high-performance' })
  return a ? `${a.info.vendor} ${a.info.architecture}${a.info.isFallbackAdapter ? ' (software)' : ''}` : 'none'
})
console.log(`adapter: ${adapter}`)
const video = page.locator('video')
await video.waitFor({ timeout: 60000 })
for (let i = 0; i < 40; i++) {
  if (await video.evaluate((v) => !v.paused && v.currentTime > 1).catch(() => false)) break
  await video.evaluate((v) => v.play().catch(() => {})).catch(() => {})
  await sleep(1000)
}
const covering = () =>
  page.evaluate(() => {
    const c = document.querySelector('video')?.previousElementSibling
    return c instanceof HTMLCanvasElement && getComputedStyle(c).opacity === '1' ? { size: `${c.width}x${c.height}`, target: c.dataset.target ?? '' } : null
  })
let up = null
for (let i = 0; i < 60 && !up; i++, await sleep(1000)) up = await covering()
console.log(`picture: ${JSON.stringify(up)}`)
await sleep(8000)

const snapshot = () =>
  page.evaluate(() => {
    const p = window.__p
    const v = document.querySelector('video')
    const c = v?.previousElementSibling
    const gaps = p.gaps.splice(0)
    return {
      at: performance.now(),
      presents: p.presents,
      long: p.long,
      pipelines: p.pipelines,
      devices: p.devices,
      renderers: p.renderers,
      gaps,
      size: c instanceof HTMLCanvasElement ? `${c.width}x${c.height}` : '',
      shown: c instanceof HTMLCanvasElement ? Number(c.dataset.shown ?? 0) : 0,
      target: c instanceof HTMLCanvasElement ? Number(c.dataset.target ?? 0) : 0,
      covering: c instanceof HTMLCanvasElement && getComputedStyle(c).opacity === '1',
      gaveUp: /turned itself off|fell behind/i.test(document.body.innerText),
      time: v?.currentTime ?? 0,
      paused: v?.paused ?? true,
    }
  })

async function phase(label, act) {
  const before = await snapshot()
  const shown = []
  const targets = new Set([before.target])
  const gaps = []
  for (let r = 0; r < ROUNDS; r++) {
    if (act) await act(r)
    for (const end = Date.now() + EVERY; Date.now() < end; await sleep(250)) {
      const s = await snapshot()
      shown.push(s.shown)
      targets.add(s.target)
      gaps.push(...s.gaps)
    }
  }
  if (act) await act(-1)
  await sleep(3000)
  const after = await snapshot()
  gaps.push(...after.gaps)
  const seconds = (after.at - before.at) / 1000
  const workers = page.workers().length
  const row = {
    phase: label,
    presentsPerSecond: Math.round((after.presents - before.presents) / seconds),
    lowestShown: Math.min(...shown.filter((n) => n > 0), Infinity),
    targets: [...targets].join('/'),
    stallsOver50ms: gaps.length,
    longestStallMs: Math.max(0, ...gaps),
    longTasks: after.long - before.long,
    newSubtitleRenderers: after.renderers - before.renderers,
    newGpuPipelines: after.pipelines - before.pipelines,
    newGpuDevices: after.devices - before.devices,
    workersAlive: workers,
    size: after.size,
    covering: after.covering,
    gaveUp: after.gaveUp,
    videoMovedS: +(after.time - before.time).toFixed(1),
  }
  console.log(JSON.stringify(row))
  return row
}

await phase('baseline')
await phase('old full screen: subtitles rebuilt each switch', async (r) => {
  if (r >= 0) await video.evaluate((v) => v.dispatchEvent(new Event('resize')))
})
await sleep(6000)
await page.mouse.move(700, 500)
await phase('full screen switches now', async (r) => {
  const on = await page.evaluate(() => !!document.fullscreenElement)
  if (r < 0) {
    if (on) await page.keyboard.press('f')
    return
  }
  await page.keyboard.press('f')
})
await sleep(6000)
await phase('full screen event alone (pacer resettles, nothing else changes)', async (r) => {
  if (r >= 0) await page.evaluate(() => document.dispatchEvent(new Event('fullscreenchange')))
})
await sleep(6000)
await phase('chat shown and hidden (picture resizes)', async (r) => {
  await page.setViewportSize(r >= 0 && r % 2 === 0 ? { width: 960, height: 1000 } : { width: 1400, height: 1000 })
})
await sleep(6000)
const top = await browser.newBrowserCDPSession()
const cdp = await context.newCDPSession(page)
const own = (await cdp.send('Target.getTargetInfo')).targetInfo
let other = ''
const seen = new Set()
await phase('alt-tab (another tab in front, then back)', async (r) => {
  if (r >= 0 && r % 2 === 0) {
    other = (await top.send('Target.createTarget', { url: 'about:blank', browserContextId: own.browserContextId, background: false })).targetId
    await top.send('Target.activateTarget', { targetId: other })
    await sleep(300)
    seen.add(await page.evaluate(() => document.visibilityState))
  } else if (other) {
    await top.send('Target.activateTarget', { targetId: own.targetId })
    await top.send('Target.closeTarget', { targetId: other })
    other = ''
    await sleep(300)
    seen.add(await page.evaluate(() => document.visibilityState))
  }
})
console.log(`tab states seen: ${[...seen].join(', ')}`)
await phase('after everything')

let spot = 0
const controlsInAndOut = async (r) => {
  if (r < 0 || r % 2 === 1) return
  spot = 1 - spot
  await page.mouse.move(700 + spot * 30, 450 + spot * 30)
}
await video.evaluate((v) => {
  v.currentTime = 5
  return v.play()
})
await page.mouse.move(5, 995)
await sleep(5000)
await phase('controls shown and hidden (subtitles lift and drop)', controlsInAndOut)

const sign = (n) => {
  const x = 60 + ((n * 137) % 1800)
  const y = 60 + ((n * 71) % 900)
  return `Dialogue: 0,0:00:00.00,0:03:00.00,Sign,,0,0,0,,{\\an7\\pos(${x},${y})\\blur8\\bord6\\frz${n % 40}\\fs${36 + (n % 30)}}Sign number ${n}`
}
const mover = (n) =>
  `Dialogue: 1,0:00:00.00,0:03:00.00,Sign,,0,0,0,,{\\an5\\move(${100 + n * 50},200,${1700 - n * 40},800)\\t(\\frz720\\fscx160)\\blur3\\bord4}Moving ${n}`
const said = Array.from({ length: 90 }, (_, i) => {
  const at = (s) => `0:0${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}.00`
  return `Dialogue: 0,${at(i * 2)},${at(i * 2 + 2)},Default,,0,0,0,,Spoken line ${i} at the bottom`
})
const heavy = `[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,64,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,3,2,2,10,10,40,1
Style: Sign,Georgia,48,&H0000FFFF,&H000000FF,&H00402000,&H00000000,1,0,0,0,100,100,0,0,1,4,0,7,0,0,0,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
${[...Array.from({ length: 150 }, (_, n) => sign(n)), ...Array.from({ length: 30 }, (_, n) => mover(n)), ...said].join('\n')}
`
const heavyPath = join(tmpdir(), 'yoru-heavy-typeset.ass')
writeFileSync(heavyPath, heavy)
await page.mouse.move(700, 450)
await page.getByRole('button', { name: /^Audio & subtitles/ }).click()
const chooser = page.waitForEvent('filechooser')
await page.getByRole('button', { name: 'Load a subtitle file…' }).click()
await (await chooser).setFiles(heavyPath)
await page.keyboard.press('Escape')
await page.mouse.move(5, 995)
await sleep(8000)
await phase('heavy typesetting (150 blurred signs, 30 moving), controls left alone')
await phase('heavy typesetting, controls shown and hidden (subtitles lift and drop)', controlsInAndOut)
rmSync(heavyPath, { force: true })
console.log(`warnings: ${JSON.stringify(errors.slice(0, 8))}`)
await browser.close()
