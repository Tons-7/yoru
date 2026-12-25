import { chromium } from 'playwright'
import { canHide, hideTab } from './background-tab.mjs'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const LIB = process.env.YORU_LIB
const ANIME = Number(process.env.YORU_ANIME ?? 127230)
const EP = 3

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const api = async (path, init) => {
  const res = await fetch(BASE + path, { ...init, headers: { 'content-type': 'application/json' } })
  const text = await res.text()
  try {
    return { ok: res.ok, body: JSON.parse(text) }
  } catch {
    return { ok: res.ok, body: text }
  }
}
const post = (path, body) => api(path, { method: 'POST', body: JSON.stringify(body) })

await post('/api/local/paths', { paths: [LIB] })
await post('/api/local/scan', {})
let file
for (let i = 0; i < 30 && !file; i++) {
  await sleep(1000)
  const files = await api('/api/local/files')
  file = (files.body.items ?? []).find((f) => String(f.path ?? '').includes('Yoru Test Show - 03'))
}
check(!!file, 'marker episode listed')
if (!file) process.exit(1)
check((await post('/api/local/assign', { id: file.id, animeId: ANIME, episode: EP })).ok, 'assigned as episode 3')
await post('/api/prefs', { key: 'playback.autoplay', value: 'true' })

const browser = await chromium.launch({
  headless: process.env.HEADLESS === '1',
  args: ['--autoplay-policy=no-user-gesture-required'],
})
const context = await browser.newContext({ viewport: { width: 1280, height: 800 } })
const page = await context.newPage()
const errors = []
page.on('console', (m) => m.type() === 'error' && errors.push(m.text().slice(0, 200)))
page.on('pageerror', (e) => errors.push(`uncaught: ${e.message.slice(0, 200)}`))

await canHide(page)
await page.addInitScript(() => {
  window.__seeks = []
  document.addEventListener(
    'seeked',
    (e) => {
      const v = e.target
      if (v instanceof HTMLVideoElement) {
        window.__seeks.push({ t: Number(v.currentTime.toFixed(3)), hidden: document.visibilityState === 'hidden' })
      }
    },
    true,
  )
})

await page.goto(`${BASE}/watch/${ANIME}/${EP}`, { waitUntil: 'domcontentloaded' })

const readSubtitle = () =>
  page.evaluate(() => {
    const v = document.querySelector('video')
    const canvas = document.querySelector('canvas.JASSUB')
    if (!v || !canvas) return { ok: false, why: canvas ? 'no video' : 'no subtitle canvas' }

    const probe = document.createElement('canvas')
    probe.width = 320
    probe.height = 180
    const ctx = probe.getContext('2d', { willReadFrequently: true })
    try {
      ctx.drawImage(canvas, 0, 0, probe.width, probe.height)
    } catch (e) {
      return { ok: false, why: 'canvas unreadable: ' + e.message }
    }
    const d = ctx.getImageData(0, 0, probe.width, probe.height).data

    let sum = 0
    let weighted = 0
    for (let y = 0; y < probe.height; y++) {
      for (let x = 0; x < probe.width; x++) {
        const a = d[(y * probe.width + x) * 4 + 3]
        if (a > 40) {
          sum += a
          weighted += a * x
        }
      }
    }
    const time = v.currentTime
    if (sum === 0) return { ok: true, time, blank: true }
    const cx = (weighted / sum / probe.width) * 1280
    return { ok: true, time, blank: false, cue: Math.round((cx - 45) / 12), cx }
  })

const expectedCue = (t) => {
  const i = Math.floor(t / 2)
  return t - i * 2 < 1.09 ? i : null
}

let s = null
for (let i = 0; i < 45; i++) {
  await sleep(1000)
  s = await page.evaluate(() => {
    const v = document.querySelector('video')
    return v ? { t: v.currentTime, paused: v.paused, ready: v.readyState } : null
  })
  if (s && s.t > 2 && !s.paused) break
  if (s && s.paused && s.ready >= 3 && i > 3) {
    await page.evaluate(() => document.querySelector('video')?.play().catch(() => {}))
  }
}
check(!!s && s.t > 2, 'marker episode plays', JSON.stringify(s))

await page.evaluate(() => {
  const v = document.querySelector('video')
  window.__frames = 0
  const tick = () => {
    window.__frames++
    v.requestVideoFrameCallback(tick)
  }
  v.requestVideoFrameCallback(tick)
})

let probe = await readSubtitle()
check(probe.ok, 'subtitle canvas is readable', probe.why ?? '')
if (!probe.ok) {
  await browser.close()
  process.exit(1)
}

const drift = (r) => (r.blank || r.cue === null ? null : r.cue * 2 + 0.95 - r.time)
let worst = 0
let samples = 0
for (let i = 0; i < 6; i++) {
  await sleep(700)
  const r = await readSubtitle()
  const d = drift(r)
  if (d === null) continue
  samples++
  worst = Math.max(worst, Math.abs(d))
}
check(samples >= 3, 'sampled the canvas while playing', `${samples} samples`)
check(worst < 1.6, 'subtitles track the clock during normal playback', `worst offset ${worst.toFixed(2)}s (a cue spans 1.9s)`)

const due = (t) => t % 2 > 0.1 && t % 2 < 0.95
const drawnSoon = async (first) => {
  let r = first
  for (const end = Date.now() + 2500; r.blank && Date.now() < end; r = await readSubtitle()) await sleep(100)
  return r
}
const inSync = (r) => !r.blank && Math.abs(drift(r)) < 1.6
const said = (r) => (r.blank ? `blank at ${r.time.toFixed(2)}` : `${drift(r).toFixed(2)}s off`)

const hideFor = async (seconds, { paused = false } = {}) => {
  if (paused) {
    await page.evaluate(() => new Promise((done) => {
      const v = document.querySelector('video')
      const tick = () => {
        const into = v.currentTime % 2
        if (into > 0.3 && into < 0.7) {
          v.pause()
          return done()
        }
        requestAnimationFrame(tick)
      }
      tick()
    }))
  }
  const before = await page.evaluate(() => ({
    t: document.querySelector('video').currentTime,
    frames: window.__frames,
  }))
  await hideTab(page, true)
  const visibility = await page.evaluate(() => document.visibilityState)
  await sleep(seconds * 1000)
  await hideTab(page, false)
  const immediate = await readSubtitle()
  const frames = await page.evaluate(() => window.__frames)
  await sleep(1200)
  const settled = paused ? await readSubtitle() : await drawnSoon(await readSubtitle())
  return { before, visibility, immediate, settled, frames }
}

let away = await hideFor(20)
const ran = away.immediate.time - away.before.t
const drawn = away.frames - away.before.frames
console.log(`     backgrounded: visibilityState=${away.visibility}, ${drawn} frames presented over ${ran.toFixed(1)}s of media`)
check(ran > 10, 'playback carried on while the tab was in the background', `${ran.toFixed(1)}s of media`)
check(
  drawn < ran * 5,
  'frame presentation really stalled while backgrounded',
  `${drawn} frames for ${ran.toFixed(1)}s (playing would be ~${Math.round(ran * 24)})`,
)

const immediateDrift = drift(away.immediate)
console.log(
  `     on return: t=${away.immediate.time.toFixed(2)} cue=${away.immediate.cue}` +
    ` (expected ${expectedCue(away.immediate.time)})` +
    ` | 1.2s later: t=${away.settled.time.toFixed(2)} cue=${away.settled.cue}` +
    ` (expected ${expectedCue(away.settled.time)})`,
)
check(inSync(away.settled), 'subtitles are back in sync shortly after returning', said(away.settled))
check(
  immediateDrift === null || Math.abs(immediateDrift) < 1.6,
  'subtitles are in sync at the instant of return (no stale cue)',
  immediateDrift === null ? 'blank' : `${immediateDrift.toFixed(2)}s off`,
)

await page.evaluate(() => document.querySelector('video').play().catch(() => {}))
await sleep(1500)
away = await hideFor(8, { paused: true })
check(due(away.settled.time), 'paused while a line is due', away.settled.time.toFixed(2))
check(
  inSync(away.settled) && (away.immediate.blank || inSync(away.immediate)),
  'a paused player comes back showing the right cue',
  `${said(away.immediate)}, then ${said(away.settled)}`,
)

await page.evaluate(() => {
  window.__seeks.length = 0
  const v = document.querySelector('video')
  v.play().catch(() => {})
  v.currentTime = 60
})
await sleep(500)
await hideTab(page, true)
await sleep(12000)
await hideTab(page, false)
await sleep(1500)

const seeks = await page.evaluate(() => window.__seeks)
const uninvited = seeks.filter((s) => Math.abs(s.t - 60) > 0.005)
check(
  uninvited.length === 0,
  'nothing seeks behind the viewer while the tab is away',
  uninvited.length ? JSON.stringify(uninvited.slice(0, 4)) : `seeks: ${JSON.stringify(seeks)}`,
)

const after = await drawnSoon(await readSubtitle())
check(inSync(after), 'still in sync after a seek followed by a tab switch', said(after))
check(errors.length === 0, 'no console errors', [...new Set(errors)].slice(0, 4).join(' | '))

await browser.close()
console.log(failures === 0 ? '\nALL PASSED' : `\n${failures} FAILED`)
process.exit(failures === 0 ? 0 : 1)
