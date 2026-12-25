import { execFileSync } from 'node:child_process'
import { mkdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const LIB = process.env.YORU_LIB
const LOG = process.env.YORU_LOG
const SHOTS = process.env.SHOTS
const ANIME = Number(process.env.YORU_ANIME ?? 127230)

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const until = async (fn, ms = 10000) => {
  const end = Date.now() + ms
  while (Date.now() < end) {
    if (await fn()) return true
    await sleep(500)
  }
  return false
}
const api = async (p, init) => {
  const res = await fetch(BASE + p, { ...init, headers: { 'content-type': 'application/json' } })
  let body
  try {
    body = await res.json()
  } catch {}
  return { ok: res.ok, body }
}
const post = (p, b) => api(p, { method: 'POST', body: JSON.stringify(b) })
const pref = (key, value) => post('/api/prefs', { key, value })
const commandLines = (name) => {
  try {
    return execFileSync(
      'powershell',
      ['-NoProfile', '-Command', `Get-CimInstance Win32_Process -Filter "Name='${name}'" | ForEach-Object { $_.CommandLine }`],
      { encoding: 'utf8' },
    )
      .split('\n')
      .map((l) => l.trim())
      .filter(Boolean)
  } catch {
    return []
  }
}
const logSince = (from) => {
  try {
    return readFileSync(LOG, 'utf8').slice(from)
  } catch {
    return ''
  }
}
const logSize = () => logSince(0).length
const filtersIn = (text) => [...text.matchAll(/graphics card video.*?filter=("[^"]*"|\S*)/g)].map((m) => m[1].replace(/"/g, ''))

if (process.platform !== 'win32') {
  const gpu = (await api('/api/setup')).body?.gpuVideo
  check(gpu == null, 'only Windows offers graphics card video', JSON.stringify(gpu))
  process.exit(failures ? 1 : 0)
}

const open = ['mpv.exe', 'vlc.exe'].filter((name) => commandLines(name).length > 0)
check(open.length === 0, 'no mpv or VLC is open before the test', open.length ? `close ${open.join(' and ')} first` : '')
if (open.length) process.exit(1)

await post('/api/local/paths', { paths: [LIB] })
await post('/api/local/scan', {})
let files = []
for (let i = 0; i < 30 && !files.length; i++) {
  await sleep(1000)
  files = ((await api('/api/local/files')).body?.items ?? []).filter((f) => /Yoru Test Show - 01/.test(String(f.path ?? '')))
}
check(files.length === 1, 'a local test episode is listed')
if (!files.length) process.exit(1)
await post('/api/local/assign', { id: files[0].id, animeId: ANIME, episode: 1 })

const setup = (await api('/api/setup')).body ?? {}
const gpu = setup.gpuVideo
check(!!gpu && typeof gpu.hdr === 'boolean' && typeof gpu.rtx === 'boolean', 'the host reports its graphics card', JSON.stringify(gpu))
if (!gpu) process.exit(1)

const browser = await chromium.launch()
const page = await browser.newPage({ viewport: { width: 1280, height: 900 } })
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 160)))
await page.goto(`${BASE}/settings?tab=Sound`, { waitUntil: 'domcontentloaded' })
const section = page.getByRole('heading', { name: 'Graphics card', exact: true })
check(await until(() => section.isVisible().catch(() => false), 15000), 'Sound and picture has a Graphics card section')
const upscaleHint = gpu.upscaleOff
  ? 'Super resolution is off in the NVIDIA App'
  : gpu.upscale
    ? 'in place of Anime4K in mpv'
    : gpu.vlc
      ? 'VLC only'
      : 'Needs an'
check(await page.getByText(upscaleHint, { exact: false }).first().isVisible(), 'upscaling says what this card needs', upscaleHint)
const hdrHint = !gpu.rtx
  ? 'Needs an NVIDIA RTX graphics card.'
  : !gpu.hdr
    ? 'press Win + Alt + B'
    : gpu.hdrOff
      ? 'RTX Video HDR is off in the NVIDIA App'
      : 'Brighter highlights and richer colour'
check(await page.getByText(hdrHint, { exact: false }).first().isVisible(), 'HDR says what is missing', hdrHint)
const toggle = page.getByRole('switch', { name: 'Graphics card upscaling' })
await toggle.click()
check(
  await until(async () => (await api('/api/prefs')).body?.effective?.['playback.gpu_upscale'] === 'true', 5000),
  'the switch turns graphics card upscaling on',
)
if (SHOTS) {
  mkdirSync(SHOTS, { recursive: true })
  await section.scrollIntoViewIfNeeded()
  await page.screenshot({ path: join(SHOTS, 'gpu-video-settings.png') })
}

const play = async (player) => {
  await pref('playback.player', player)
  const from = logSize()
  const res = (await post('/api/play', { animeId: ANIME, episode: 1, external: true })).body ?? {}
  const exe = player === 'vlc' ? 'vlc.exe' : 'mpv.exe'
  await until(() => commandLines(exe).length > 0, 15000)
  return { res, from, line: commandLines(exe).join(' ') }
}
const stop = async (exe) => {
  await post('/api/stop', { animeId: ANIME, episode: 1 })
  return until(() => commandLines(exe).length === 0, 15000)
}

if (gpu.upscale === 'nvidia') {
  await pref('playback.anime4k', 'true')
  const mpv = await play('mpv')
  check(mpv.res.player === 'mpv', 'the episode opens in mpv', JSON.stringify(mpv.res.player))
  check(mpv.line.includes('--gpu-api=d3d11') && /--d3d11-adapter=NVIDIA[^-]*RTX/.test(mpv.line), 'mpv renders on the RTX card', mpv.line.slice(0, 400))
  check(!mpv.line.includes('--glsl-shaders'), 'graphics card upscaling stands in for Anime4K in mpv')
  check(
    await until(() => filtersIn(logSince(mpv.from)).some((f) => f.startsWith('d3d11vpp=scaling-mode=nvidia:scale=')), 20000),
    'Yoru sizes the RTX upscale to the screen',
    filtersIn(logSince(mpv.from)).join(' | '),
  )
  await sleep(2500)
  check(commandLines('mpv.exe').length === 1, 'mpv keeps playing with the filter')
  check(await stop('mpv.exe'), 'stop ends mpv')

  await pref('playback.gpu_hdr', 'true')
  const hdr = await play('mpv')
  await until(() => filtersIn(logSince(hdr.from)).length > 0, 20000)
  await sleep(1500)
  const applied = filtersIn(logSince(hdr.from)).at(-1) ?? ''
  check(applied.includes('nvidia-true-hdr') === gpu.hdr, gpu.hdr ? 'an HDR screen gets RTX Video HDR' : 'an SDR screen gets no RTX Video HDR', applied)
  check(await stop('mpv.exe'), 'stop ends mpv again')

  await pref('playback.gpu_upscale', 'false')
  await pref('playback.gpu_hdr', 'false')
  const plain = await play('mpv')
  check(!plain.line.includes('--gpu-api') && plain.line.includes('--glsl-shaders'), 'with both off mpv plays as before, Anime4K included', plain.line.slice(0, 300))
  await sleep(3000)
  check(filtersIn(logSince(plain.from)).length === 0, 'no filter is sent with both off')
  check(await stop('mpv.exe'), 'stop ends plain mpv')
  await pref('playback.anime4k', 'false')
} else {
  console.log('skip mpv: no RTX card here')
}

if (setup.vlc) {
  await pref('playback.gpu_upscale', 'true')
  await pref('playback.gpu_hdr', 'true')
  const vlc = await play('vlc')
  check(vlc.res.player === 'vlc', 'the episode opens in VLC', JSON.stringify(vlc.res.player))
  check(vlc.line.includes('--d3d11-upscale-mode=super'), 'VLC upscales with super resolution', vlc.line.slice(0, 400))
  check(vlc.line.includes('--d3d11-hdr-mode=generate') === (gpu.hdr && gpu.rtx), gpu.hdr && gpu.rtx ? 'VLC converts to HDR' : 'VLC keeps SDR on an SDR screen')
  await sleep(4000)
  check(commandLines('vlc.exe').length === 1, 'VLC keeps playing with the switches')
  check(await stop('vlc.exe'), 'stop ends VLC')
  await pref('playback.gpu_upscale', 'false')
  await pref('playback.gpu_hdr', 'false')
  const plain = await play('vlc')
  check(!plain.line.includes('--d3d11'), 'with both off VLC gets no driver switches')
  check(await stop('vlc.exe'), 'stop ends plain VLC')
} else {
  console.log('skip VLC: not installed')
}

await pref('playback.player', 'browser')
check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures === 0 ? '\nall checks passed' : `\n${failures} check(s) failed`)
process.exit(failures === 0 ? 0 : 1)
