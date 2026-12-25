import { execFileSync, spawn } from 'node:child_process'
import { existsSync, readFileSync, statSync, writeFileSync } from 'node:fs'
import { createInterface } from 'node:readline'
import { join } from 'node:path'
import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const ANIME = Number(process.env.YORU_ANIME ?? 127230)
const LIB = process.env.YORU_LIB
const REPO = process.env.YORU_REPO
const PORT = Number(new URL(BASE).port)
const PEER_PORT = PORT === 4399 ? 4341 : PORT - 60
const SEED_PORT = PEER_PORT + 1000
const SPEED = Number(process.env.SPEED ?? 1.6)
const WATCH_S = Number(process.env.WATCH_S ?? 30)

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const until = async (fn, ms = 30_000) => {
  const end = Date.now() + ms
  while (Date.now() < end) {
    if (await Promise.resolve().then(fn).catch(() => false)) return true
    await sleep(250)
  }
  return false
}
const post = (p, b) =>
  fetch(BASE + p, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(b) })

const REAL = process.env.REAL === '1'
const LENGTH = REAL ? 600 : 180
const CYCLE = 90

function makeRealEpisode() {
  const scratch = join(LIB, '..')
  const at = (s) => new Date(s * 1000).toISOString().slice(11, 22)
  const header = readFileSync(join(scratch, 'markers.ass'), 'utf8').split('[Events]')[0]
  const cues = []
  for (let i = 0; i < LENGTH / 2; i++) {
    cues.push(`Dialogue: 0,${at(2 * i)},${at(2 * i + 1.9)},Default,,0,0,0,,{\\an7\\pos(${40 + 12 * (i % CYCLE)},300)\\p1}m 0 0 l 10 0 l 10 40 l 0 40{\\p0}`)
  }
  const tracks = []
  const languages = ['eng', 'spa', 'por', 'fre', 'ger', 'ita', 'ara', 'rus', 'tha', 'ind']
  for (const [n, lang] of languages.entries()) {
    const path = join(scratch, `real-${lang}.ass`)
    const lines = n === 0 ? cues : cues.map((c) => c.replace(/\{\\an7[^}]*\\p1\}.*$/, `Line ${lang}`))
    writeFileSync(path, `${header}[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n${lines.join('\n')}\n`)
    tracks.push(path)
  }
  const fontDir = join(process.env.WINDIR ?? 'C:\\Windows', 'Fonts')
  const fonts = ['msyh.ttc', 'malgun.ttf', 'YuGothR.ttc', 'Nirmala.ttc', 'seguisym.ttf', 'arial.ttf', 'arialbd.ttf', 'times.ttf', 'tahoma.ttf', 'segoeui.ttf']
    .map((f) => join(fontDir, f))
    .filter((f) => existsSync(f))
  const out = join(scratch, 'real.mkv')
  execFileSync(join(REPO, 'bin', process.platform === 'win32' ? 'ffmpeg.exe' : 'ffmpeg'), [
    '-y', '-hide_banner', '-loglevel', 'error',
    '-f', 'lavfi', '-i', `testsrc2=size=640x360:rate=24:duration=${LENGTH}`,
    '-f', 'lavfi', '-i', `sine=frequency=440:sample_rate=48000:duration=${LENGTH}`,
    ...tracks.flatMap((t) => ['-i', t]),
    '-map', '0:v', '-map', '1:a', ...tracks.flatMap((_, i) => ['-map', `${i + 2}:s`]),
    '-c:v', 'libx264', '-preset', 'ultrafast', '-crf', '28', '-pix_fmt', 'yuv420p', '-g', '48',
    '-c:a', 'aac', '-b:a', '64k', '-c:s', 'ass',
    ...languages.flatMap((lang, i) => [`-metadata:s:s:${i}`, `language=${lang}`]),
    '-disposition:s:0', 'default',
    ...fonts.flatMap((f, i) => ['-attach', f, `-metadata:s:t:${i}`, `mimetype=${f.endsWith('.ttc') ? 'application/x-font-ttc' : 'application/x-truetype-font'}`]),
    out,
  ])
  console.log(`built a ${LENGTH / 60} min episode with ${languages.length} subtitle tracks and ${fonts.length} fonts (${(statSync(out).size / 2 ** 20).toFixed(0)} MiB)`)
  return out
}

await until(async () => (await fetch(`${BASE}/api/setup`)).ok, 60_000)
const title = (await (await fetch(`${BASE}/api/anime/${ANIME}`)).json()).title
const src = REAL ? makeRealEpisode() : join(LIB, 'Yoru Test Show - 03.mkv')
const bytesPerSecond = Math.round((statSync(src).size / LENGTH) * SPEED)
console.log(`seeding the marker episode at ${(bytesPerSecond / 1024).toFixed(0)} KiB/s (${SPEED}x its bitrate)`)

const swarm = spawn('go', ['run', './scripts/e2e-swarm',
  '-src', src, '-dir', join(LIB, '..', 'swarm'), '-title', title, '-count', '2',
  '-listen', String(SEED_PORT), '-peer', `127.0.0.1:${PEER_PORT}`, '-http', `127.0.0.1:${PORT + 2000}`,
  '-rate', String(bytesPerSecond),
], { cwd: REPO, stdio: ['ignore', 'pipe', 'inherit'], detached: process.platform !== 'win32' })
const killSwarm = () => {
  try {
    if (process.platform === 'win32') execFileSync('taskkill', ['/PID', String(swarm.pid), '/T', '/F'], { stdio: 'ignore' })
    else process.kill(-swarm.pid, 'SIGKILL')
  } catch {}
}
process.on('exit', killSwarm)
const ready = await new Promise((resolve) => {
  const lines = createInterface({ input: swarm.stdout })
  const timer = setTimeout(() => resolve(false), 180_000)
  lines.on('line', (line) => {
    if (line.startsWith('{') && JSON.parse(line).ready) {
      clearTimeout(timer)
      resolve(true)
    }
  })
})
check(ready, 'the swarm seeds the marker episodes')
if (!ready) process.exit(1)
await post('/api/prefs', { key: 'playback.autoplay', value: 'true' })
await post('/api/prefs', { key: 'playback.ready_next', value: 'false' })

const browser = await chromium.launch({
  headless: process.env.HEADLESS !== '0',
  args: ['--autoplay-policy=no-user-gesture-required'],
})
const page = await browser.newPage({ viewport: { width: 1280, height: 800 } })
const errors = []
page.on('console', (m) => (m.type() === 'error' || /JASSUB/i.test(m.text())) && errors.push(m.text().slice(0, 240)))
page.on('pageerror', (e) => errors.push(`uncaught: ${e.message.slice(0, 200)}`))
let t0 = Date.now()
const stamp = () => ((Date.now() - t0) / 1000).toFixed(1)
const log = []
page.on('response', async (r) => {
  const url = r.url().replace(BASE, '')
  if (url.includes('/subtitle/')) {
    const body = await r.text().catch(() => '')
    const cues = (body.match(/^Dialogue:/gm) ?? []).length
    const scripted = /\[V4\+? Styles\]/.test(body) && /\[Events\]/.test(body)
    log.push(`${stamp()}s subtitle ${r.status()} ${url.replace(/^.*subtitle\//, '')} cues=${cues}${scripted ? '' : ' NO-HEADER'} complete=${r.headers()['x-yoru-complete']}`)
  } else if (/playlist\.m3u8/.test(url) || r.status() >= 400) {
    log.push(`${stamp()}s ${r.status()} ${url.slice(0, 80)}`)
  }
})
await page.addInitScript(() => {
  window.__events = []
  const note = (what) => window.__events.push([performance.now(), what])
  for (const type of ['loadedmetadata', 'seeking', 'seeked', 'waiting', 'emptied', 'resize']) {
    document.addEventListener(type, (e) => e.target instanceof HTMLVideoElement && note(`${type} t=${e.target.currentTime.toFixed(1)}`), true)
  }
})

const decoder = await browser.newPage()
const readSubtitle = async () => {
  const box = await page.evaluate(() => {
    const v = document.querySelector('video')
    if (!v) return null
    v.style.filter = 'brightness(0)'
    for (const c of document.querySelectorAll('canvas:not(.JASSUB)')) c.style.filter = 'brightness(0)'
    const r = v.getBoundingClientRect()
    const ratio = v.videoWidth && v.videoHeight ? v.videoWidth / v.videoHeight : 16 / 9
    let w = r.width
    let h = w / ratio
    if (h > r.height) {
      h = r.height
      w = h * ratio
    }
    return {
      x: r.left + (r.width - w) / 2, y: r.top + (r.height - h) / 2, w, h,
      t: v.currentTime, paused: v.paused, ready: v.readyState, canvases: document.querySelectorAll('canvas.JASSUB').length,
    }
  })
  if (!box) return { why: 'no video' }
  const state = { t: box.t, paused: box.paused, ready: box.ready, canvases: box.canvases }
  const clip = { x: box.x, y: box.y + box.h * (280 / 720), width: box.w, height: box.h * (80 / 720) }
  const png = await page.screenshot({ clip, animations: 'allow' })
  const found = await decoder.evaluate(async (b64) => {
    const bmp = await createImageBitmap(await (await fetch(`data:image/png;base64,${b64}`)).blob())
    const c = new OffscreenCanvas(bmp.width, bmp.height)
    const ctx = c.getContext('2d')
    ctx.drawImage(bmp, 0, 0)
    const d = ctx.getImageData(0, 0, bmp.width, bmp.height).data
    let n = 0
    let sx = 0
    for (let y = 0; y < bmp.height; y++) {
      for (let x = 0; x < bmp.width; x++) {
        const i = (y * bmp.width + x) * 4
        if (d[i] > 180 && d[i + 1] > 180 && d[i + 2] > 180) {
          n++
          sx += x
        }
      }
    }
    return n < 12 ? null : { x: sx / n, width: bmp.width }
  }, png.toString('base64'))
  if (!found) return { ...state, blank: true }
  return { ...state, blank: false, cue: Math.round(((found.x / found.width) * 1280 - 45) / 12) }
}

const watch = async (label, seconds) => {
  const samples = []
  const end = Date.now() + seconds * 1000
  while (Date.now() < end) {
    const r = await readSubtitle().catch(() => ({ why: 'page gone' }))
    samples.push({ at: stamp(), ...r })
    await sleep(500)
  }
  const shown = samples.filter((s) => s.why || (s.ready >= 2 && s.t > 0 && s.t % 2 > 0.1 && s.t % 2 < 0.95))
  const blank = shown.filter((s) => s.blank || s.why)
  const want = (t) => Math.floor(t / 2) % CYCLE
  const off = (s) => Math.min((s.cue - want(s.t) + CYCLE) % CYCLE, (want(s.t) - s.cue + CYCLE) % CYCLE)
  const wrong = shown.filter((s) => !s.blank && !s.why && off(s) > 1)
  const lastBlank = blank.at(-1)
  console.log(`\n-- ${label}: ${blank.length}/${shown.length} samples blank, ${wrong.length} showing the wrong line, canvases ${Math.max(0, ...samples.map((s) => s.canvases ?? 0))}`)
  const line = (s) => `${s.at}s t=${s.t?.toFixed(1)} ${s.paused ? 'paused ' : ''}rs=${s.ready} ${s.why ?? (s.blank ? 'BLANK' : `cue ${s.cue} (want ${want(s.t ?? 0)})`)}`
  for (const s of samples.filter((_, i) => i % 4 === 0 || samples[i].blank || samples[i].why)) console.log('   ' + line(s))
  return { samples, shown, blank, wrong, lastBlank }
}

const plays = (r, from, label) => {
  const times = r.samples.filter((s) => Number(s.at) > from && s.t !== undefined).map((s) => s.t)
  const judged = r.shown.filter((s) => Number(s.at) > from && !s.why).length
  check(judged >= 4 && times.at(-1) > times[0] + 1, `${label}: the video plays on`,
    `${times[0]?.toFixed(1)} → ${times.at(-1)?.toFixed(1)} s, ${judged} samples judged`)
}

const playing = () => page.evaluate(() => {
  const v = document.querySelector('video')
  return !!v && v.currentTime > 3 && !v.paused
})
const dumpEvents = async () => {
  const events = await page.evaluate(() => window.__events.splice(0).map(([t, w]) => `${(t / 1000).toFixed(1)}s ${w}`))
  console.log('   video events: ' + (events.join(' | ') || 'none'))
  console.log('   requests:')
  for (const l of log.splice(0)) console.log('     ' + l)
}
const downloaded = async (episode = 1) => {
  const items = (await (await fetch(`${BASE}/api/downloads`)).json()).items ?? []
  const it = items.find((d) => d.animeId === ANIME && d.episode === String(episode))
  return it ? `${it.percent?.toFixed?.(0) ?? it.percent}%` : 'not listed'
}

t0 = Date.now()
await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
check(await until(playing, 180_000), 'the torrent episode plays')
console.log(`downloaded so far: ${await downloaded()}`)

const base = await watch('from the start', 10)
check(base.blank.length <= 2, 'subtitles show from the start', `${base.blank.length} blank`)
check(base.wrong.length <= 2, 'and the right ones', `${base.wrong.length} wrong`)
const wrongAfter = (r, from) => r.wrong.filter((s) => Number(s.at) > from).length
await dumpEvents()

if (process.env.LOST !== '0') {
  console.log(`\n== stream session lost and reopened (downloaded ${await downloaded()})`)
  t0 = Date.now()
  await page.route('**/subtitle/**', (route) => route.fulfill({ status: 404, contentType: 'application/json', body: '{"error":"no such stream session"}' }))
  await fetch(`${BASE}/api/stream/${ANIME}-1`, { method: 'DELETE' })
  await sleep(12_000)
  await page.unroute('**/subtitle/**')
  const r = await watch('session lost', 45)
  await dumpEvents()
  const settled = r.shown.filter((s) => Number(s.at) > 25)
  const late = settled.filter((s) => s.blank || s.why)
  plays(r, 25, 'session lost')
  check(late.length <= 2, 'session lost: subtitles come back without a refresh', `${late.length}/${settled.length} blank after 25 s`)
  check(wrongAfter(r, 25) <= 2, 'session lost: and they are the right lines', `${wrongAfter(r, 25)} wrong`)
}

if (process.env.SPLICE !== '0') {
  let armed = ''
  let served = 0
  await page.route('**/subtitle/**', async (route) => {
    const how = armed
    if (!how || !route.request().url().includes('fill=')) return route.continue()
    armed = ''
    if (how === 'broken') {
      served++
      return route.fulfill({ status: 200, contentType: 'text/plain', body: '[Events]\nDialogue: this is not a subtitle line\n' })
    }
    const real = await route.fetch()
    const body = await real.text()
    const at = Number(new URL(route.request().url()).searchParams.get('at') ?? 0)
    const start = (line) => {
      const m = line.match(/^Dialogue:\s*[^,]*,(\d+):(\d+):(\d+(?:\.\d+)?)/)
      return m ? Number(m[1]) * 3600 + Number(m[2]) * 60 + Number(m[3]) : 0
    }
    served++
    return route.fulfill({
      status: real.status(), headers: real.headers(),
      body: body.split('\n').filter((l) => !l.startsWith('Dialogue:') || start(l) >= at - 5).join('\n'),
    })
  })

  const seekTo = (t) => page.evaluate((to) => { document.querySelector('video').currentTime = to }, t)
  const now = () => page.evaluate(() => document.querySelector('video').currentTime)

  console.log(`\n== an answer missing the earlier lines (downloaded ${await downloaded()})`)
  const before = await now()
  armed = 'drop'
  await seekTo(before + 20)
  await until(() => served === 1, 30_000)
  await sleep(3000)
  t0 = Date.now()
  await seekTo(Math.max(4, before - 10))
  const dropped = await watch('earlier lines after a partial answer', 15)
  await dumpEvents()
  const late = dropped.shown.filter((s) => Number(s.at) > 5).filter((s) => s.blank || s.why)
  check(served === 1, 'the partial answer was served', `${served}`)
  check(late.length <= 1, 'lines already loaded survive an answer that lacks them', `${late.length} blank`)
  check(wrongAfter(dropped, 5) <= 2, 'and the right lines show', `${wrongAfter(dropped, 5)} wrong`)

  console.log('\n== a broken answer')
  armed = 'broken'
  await seekTo((await now()) + 6)
  await until(() => served === 2, 30_000)
  t0 = Date.now()
  const broken = await watch('after a broken answer', 15)
  await dumpEvents()
  const lost = broken.shown.filter((s) => Number(s.at) > 5).filter((s) => s.blank || s.why)
  check(served === 2, 'the broken answer was served', `${served}`)
  check(lost.length <= 1, 'a broken answer does not wipe the lines', `${lost.length} blank`)
  check(wrongAfter(broken, 5) <= 2, 'nor shift them', `${wrongAfter(broken, 5)} wrong`)
  await page.unroute('**/subtitle/**')

  const noted = readFileSync(join(LIB, '..', 'server.log'), 'utf8').split('\n').filter((l) => /event=subtitles/.test(l))
  check(noted.some((l) => /what=renderer/.test(l)), 'the log notes when the subtitle renderer starts')
  check(noted.some((l) => /lines missing/.test(l)), 'and when an answer lacks lines it already had', noted.slice(-4).join(' | '))
}

t0 = Date.now()
await page.goto(`${BASE}/watch/${ANIME}/2`, { waitUntil: 'domcontentloaded' })
check(await until(playing, 180_000), 'a second episode plays, hardly downloaded yet')

for (const [label, to, past] of [['skip ahead 60 s', (t) => t + 60, true], ['skip ahead 30 s', (t) => t + 30], ['skip back 50 s', (t) => t - 50]]) {
  console.log(`\n== ${label} (downloaded ${await downloaded(2)})`)
  const aim = await page.evaluate((code) => {
    const v = document.querySelector('video')
    return Math.max(0, Math.min(v.duration - 15, new Function('t', `return (${code})(t)`)(v.currentTime)))
  }, to.toString())
  if (past) {
    const loaded = await fetch(`${BASE}/api/stream/${ANIME}-2/loaded`).then((r) => r.json()).catch(() => ({}))
    check(loaded.ranges?.every(([from, end]) => aim < from || aim + 10 >= end) === true, `${label}: goes past the downloaded part`, `to ${aim.toFixed(0)} s, has ${JSON.stringify(loaded.ranges)}`)
  }
  t0 = Date.now()
  await page.evaluate((code) => {
    const v = document.querySelector('video')
    const over = v.ended
    v.currentTime = Math.max(0, Math.min(v.duration - 15, new Function('t', `return (${code})(t)`)(v.currentTime)))
    if (over) void v.play()
  }, to.toString())
  const r = await watch(label, WATCH_S)
  await dumpEvents()
  const settled = r.shown.filter((s) => Number(s.at) > 8)
  const late = settled.filter((s) => s.blank || s.why)
  plays(r, 8, label)
  check(late.length <= 2, `${label}: subtitles stay after the first 8 s`, `${late.length}/${settled.length} blank after 8 s`)
  check(r.wrong.length <= 2, `${label}: the right line shows`, `${r.wrong.length} wrong`)
}

console.log('\nconsole errors: ' + ([...new Set(errors)].slice(0, 8).join(' | ') || 'none'))
const crashes = errors.filter((e) => e.startsWith('uncaught:'))
check(crashes.length === 0, 'no page errors', crashes.join(' | '))
await browser.close()
killSwarm()
console.log(failures ? `\n${failures} FAILED` : '\nall passed')
process.exit(failures ? 1 : 0)
