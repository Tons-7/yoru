import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const ANIME = Number(process.env.YORU_ANIME ?? 127230)
const LIB = process.env.YORU_LIB
const EPISODE = 9
const SETTLE = Number(process.env.PROBE_SETTLE_MS ?? 4000)
const WATCH = Number(process.env.PROBE_WATCH_MS ?? 6000)
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const api = (path, init) => fetch(BASE + path, { headers: { 'content-type': 'application/json' }, ...init }).then((r) => r.json().catch(() => ({})))
const post = (path, body) => api(path, { method: 'POST', body: JSON.stringify(body ?? {}) })

for (let i = 0; i < 60; i++) {
  if (await fetch(`${BASE}/api/setup`).then((r) => r.ok, () => false)) break
  await sleep(1000)
}

const GB = 1 << 30
const items = [
  {
    infoHash: 'aa01', animeId: ANIME, title: 'Probe Show', name: '[G] Probe Show - 03 [1080p].mkv', episode: '3', episodes: ['3'],
    totalBytes: GB, bytesOnDisk: GB * 0.4, percent: 40, pinned: false, kept: false, state: 'live', mbps: 30, peers: 12,
    group: 'G', resolution: '1080p', codec: 'H264',
  },
  {
    infoHash: 'aa02', animeId: ANIME, title: 'Probe Show', name: '[G] Probe Show - 04 [1080p].mkv', episode: '4', episodes: ['4'],
    totalBytes: GB, bytesOnDisk: GB * 0.1, percent: 10, pinned: false, kept: false, state: 'paused', paused: true,
    group: 'G', resolution: '1080p', codec: 'H264',
  },
]
const queued = [
  { animeId: ANIME, epKey: '3', episode: 3, season: 0, state: 'active', title: 'Probe Show' },
  { animeId: ANIME, epKey: '4', episode: 4, season: 0, state: 'pending', title: 'Probe Show' },
  { animeId: 999001, epKey: '1', episode: 1, season: 0, state: 'active', title: 'Searching Show' },
  { animeId: 999001, epKey: '2', episode: 2, season: 0, state: 'pending', title: 'Searching Show' },
]

const browser = await chromium.launch({
  headless: true,
  channel: 'chromium',
  args: ['--autoplay-policy=no-user-gesture-required', '--enable-unsafe-webgpu', '--enable-features=Vulkan', '--force-high-performance-gpu'],
})
const context = await browser.newContext({ viewport: { width: 1400, height: 1000 }, screen: { width: 2560, height: 1440 } })
await context.addInitScript(() => {
  const g = (window.__g = { adapters: 0, devices: 0, raf: 0, presents: 0, contexts: [] })
  const raf = window.requestAnimationFrame.bind(window)
  window.requestAnimationFrame = (cb) => {
    g.raf++
    return raf(cb)
  }
  const getContext = HTMLCanvasElement.prototype.getContext
  HTMLCanvasElement.prototype.getContext = function (kind, ...rest) {
    g.contexts.push(kind)
    return getContext.call(this, kind, ...rest)
  }
  if (navigator.gpu) {
    const ask = navigator.gpu.requestAdapter.bind(navigator.gpu)
    navigator.gpu.requestAdapter = (...a) => {
      g.adapters++
      return ask(...a)
    }
    const device = GPUAdapter.prototype.requestDevice
    GPUAdapter.prototype.requestDevice = function (...a) {
      g.devices++
      return device.apply(this, a)
    }
    const take = GPUCanvasContext.prototype.getCurrentTexture
    GPUCanvasContext.prototype.getCurrentTexture = function (...a) {
      g.presents++
      return take.apply(this, a)
    }
  }
})
await context.route('**/api/downloads', (route) => route.fulfill({ json: { items, count: items.length } }))
await context.route('**/api/download/queue', (route) => route.fulfill({ json: { items: queued, waiting: {}, paused: false } }))

const page = await context.newPage()
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 160)))

const read = () =>
  page.evaluate(() => {
    const g = window.__g
    const describe = (a) => {
      const t = a.effect?.target
      const name = a.animationName ?? a.transitionProperty ?? a.id ?? a.constructor.name
      const where = t ? `${t.tagName.toLowerCase()}.${String(t.className?.baseVal ?? t.className ?? '').trim().split(/\s+/).slice(0, 4).join('.')}` : '?'
      const label = t?.closest('[aria-label]')?.getAttribute('aria-label') ?? t?.closest('li,button,section')?.textContent?.trim().slice(0, 40) ?? ''
      return `${name} on ${where}${label ? ` (${label})` : ''}`
    }
    const anims = document.getAnimations()
    const forever = anims.filter((a) => a.playState === 'running' && a.effect?.getComputedTiming().iterations === Infinity).map(describe)
    const running = anims.filter((a) => a.playState === 'running').length
    const videos = [...document.querySelectorAll('video')].map((v) => ({ paused: v.paused, time: Math.round(v.currentTime) }))
    return {
      at: performance.now(),
      raf: g.raf,
      presents: g.presents,
      adapters: g.adapters,
      devices: g.devices,
      contexts: [...g.contexts],
      canvases: document.querySelectorAll('canvas').length,
      running,
      forever,
      videos,
    }
  })

const report = (label, a, b) => {
  const secs = (b.at - a.at) / 1000
  const rafs = Math.round((b.raf - a.raf) / secs)
  const presents = Math.round((b.presents - a.presents) / secs)
  console.log(`\n== ${label}`)
  console.log(`  redraw requests ${rafs}/s · WebGPU presents ${presents}/s · animations running ${b.running} · canvases ${b.canvases}`)
  console.log(`  WebGPU adapters asked ${b.adapters} · devices made ${b.devices} · canvas contexts ${b.contexts.join(',') || 'none'}`)
  if (b.forever.length) for (const f of [...new Set(b.forever)]) console.log(`  never-ending: ${f}`)
  if (b.videos.length) console.log(`  videos ${JSON.stringify(b.videos)}`)
}

const pages = [
  ['home', '/'],
  ['browse', '/browse'],
  ['schedule', '/schedule'],
  ['library', '/library'],
  ['downloads', '/downloads'],
  ['show page', `/anime/${ANIME}`],
  ['settings', '/settings'],
]
for (const [label, path] of pages) {
  await page.goto(`${BASE}${path}`, { waitUntil: 'domcontentloaded' })
  await sleep(SETTLE)
  const a = await read()
  await sleep(WATCH)
  report(label, a, await read())
}

if (LIB) {
  await post('/api/local/paths', { paths: [LIB] })
  await post('/api/local/scan', {})
  let file
  for (let i = 0; i < 30 && !file; i++) {
    await sleep(1000)
    file = ((await api('/api/local/files')).items ?? []).find((f) => /Yoru Test Show - 0\d/.test(String(f.path ?? '')))
  }
  if (file) {
    await post('/api/local/assign', { id: file.id, animeId: ANIME, episode: EPISODE })
    await post('/api/prefs', { key: 'playback.anime4k', value: 'true' })
    let smooth = await api('/api/smooth')
    if (!smooth.ready) {
      await post('/api/setup/install/flyhigh')
      for (let i = 0; i < 120 && !smooth.ready; i++) {
        await sleep(1000)
        smooth = await api('/api/smooth')
      }
    }
    await page.evaluate(() => localStorage.setItem('yoru.smooth', 'on'))
    await page.goto(`${BASE}/watch/${ANIME}/${EPISODE}`, { waitUntil: 'domcontentloaded' })
    const video = page.locator('video')
    await video.waitFor({ timeout: 60000 })
    for (let i = 0; i < 40; i++) {
      if (await video.evaluate((v) => !v.paused && v.currentTime > 1).catch(() => false)) break
      await video.evaluate((v) => v.play().catch(() => {})).catch(() => {})
      await sleep(1000)
    }
    await sleep(10000)
    let a = await read()
    await sleep(WATCH)
    report(`playing (smooth ${smooth.ready ? 'installed' : 'missing'}, Anime4K on)`, a, await read())
    await video.evaluate((v) => v.pause())
    await sleep(SETTLE)
    a = await read()
    await sleep(WATCH)
    report('paused on the player', a, await read())
    await page.evaluate(() => {
      history.pushState({}, '', '/downloads')
      dispatchEvent(new PopStateEvent('popstate'))
    })
    await sleep(SETTLE)
    a = await read()
    await sleep(WATCH)
    report(`downloads, moved to inside the app from the player (${new URL(page.url()).pathname})`, a, await read())
  } else {
    console.log('\nno test episode found; player part skipped')
  }
}

console.log(errors.length ? `\npage errors: ${errors.join(' | ')}` : '\nno page errors')
await browser.close()
