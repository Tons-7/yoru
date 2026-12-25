import { spawnSync } from 'node:child_process'
import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const LIB = process.env.YORU_LIB
const ANIME = Number(process.env.YORU_ANIME ?? 127230)
const EP = 1
const shots = process.env.SHOTS ?? '.'

const api = async (path, init) => {
  const res = await fetch(BASE + path, {
    ...init,
    headers: { 'content-type': 'application/json', ...init?.headers },
  })
  const text = await res.text()
  let body
  try {
    body = JSON.parse(text)
  } catch {
    body = text
  }
  return { ok: res.ok, status: res.status, body, headers: res.headers }
}
const post = (path, body) => api(path, { method: 'POST', body: JSON.stringify(body) })

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

for (let i = 0; i < 60; i++) {
  try {
    const r = await api('/api/setup')
    if (r.ok) break
  } catch {}
  await sleep(1000)
}

let paths = await post('/api/local/paths', { paths: [LIB] })
check(paths.ok, 'library path set', JSON.stringify(paths.body).slice(0, 120))
let scan = await post('/api/local/scan', {})
check(scan.ok, 'library scan started', JSON.stringify(scan.body).slice(0, 160))
let file
for (let i = 0; i < 30 && !file; i++) {
  await sleep(1000)
  const files = await api('/api/local/files')
  file = (files.body.items ?? []).find((f) => String(f.path ?? '').includes('Yoru Test Show'))
}
check(!!file, 'test file listed', JSON.stringify(file ?? {}).slice(0, 200))
if (!file) process.exit(1)
const assign = await post('/api/local/assign', { id: file.id, animeId: ANIME, episode: EP })
check(assign.ok, 'file assigned to episode', JSON.stringify(assign.body))
const autoplay = await post('/api/prefs', { key: 'playback.autoplay', value: 'true' })
check(autoplay.ok, 'autoplay enabled for the run', JSON.stringify(autoplay.body))

if (process.env.YORU_DB && process.env.YORU_REPO) {
  const seed = spawnSync('go', ['run', './scripts/e2e-seed', '-db', process.env.YORU_DB, '-anime', String(ANIME)], {
    cwd: process.env.YORU_REPO,
    stdio: 'inherit',
  })
  check(seed.status === 0, 'download rows seeded')
}

const browser = await chromium.launch({ args: ['--autoplay-policy=no-user-gesture-required'] })
const page = await browser.newPage({ viewport: { width: 1280, height: 800 } })
const errors = []
page.on('console', (m) => m.type() === 'error' && errors.push(m.text().slice(0, 200)))
page.on('pageerror', (e) => errors.push(`uncaught: ${e.message.slice(0, 200)}`))

await page.goto(`${BASE}/downloads`, { waitUntil: 'domcontentloaded' })
const keptHeading = page.getByRole('heading', { name: 'Kept', exact: true })
const passingHeading = page.getByRole('heading', { name: 'Not kept', exact: true })
await keptHeading.waitFor({ timeout: 15_000 }).catch(() => {})
check(await keptHeading.isVisible(), 'a kept download sits under Kept')
check(await passingHeading.isVisible(), 'a watched episode sits under Not kept')
const keepButtons = page.getByRole('button', { name: /^Keep / })
check((await keepButtons.and(page.locator('[aria-pressed="true"]')).count()) === 1, 'only the kept one shows as kept')
await page.screenshot({ path: `${shots}/downloads-tiers.png` })

await keepButtons.and(page.locator('[aria-pressed="false"]')).first().click()
let keptBoth = false
for (let i = 0; i < 20 && !keptBoth; i++) {
  await sleep(250)
  keptBoth = !(await passingHeading.isVisible()) && (await page.getByRole('button', { name: 'Keep all', exact: true }).getAttribute('aria-pressed').catch(() => null)) === 'true'
}
check(keptBoth, 'Keep moves a watched episode under Kept, grouped with the other')
let usage = await api('/api/cache')
for (let i = 0; i < 20 && usage.body?.kept !== 2; i++) {
  await sleep(250)
  usage = await api('/api/cache')
}
check(
  usage.ok && usage.body.kept === 2 && usage.body.bytes === 0 && usage.body.keptBytes > 0,
  'kept downloads are outside the cache budget',
  JSON.stringify({ bytes: usage.body.bytes, kept: usage.body.kept, keptBytes: usage.body.keptBytes }),
)
await page.screenshot({ path: `${shots}/downloads-kept.png` })

await page.goto(`${BASE}/settings`, { waitUntil: 'domcontentloaded' })
await page.getByRole('navigation', { name: 'Settings sections' }).getByRole('button', { name: 'Storage' }).click()
const autodelete = page.getByRole('combobox', { name: 'Auto-delete watched' })
check(await autodelete.waitFor({ timeout: 5000 }).then(() => true, () => false), 'auto-delete watched setting is offered')
check(!(await page.getByText('Also delete kept episodes').isVisible()), 'downloads toggle hidden while auto-delete is off')
await autodelete.click()
await page.getByRole('option', { name: 'Once two more are watched', exact: true }).click()
const toggleShown = await page
  .getByText('Also delete kept episodes')
  .waitFor({ timeout: 5_000 })
  .then(() => true)
  .catch(() => false)
check(toggleShown, 'downloads toggle appears once auto-delete is on')
let saved = await api('/api/prefs')
for (let i = 0; i < 20 && saved.body?.effective?.['cache.autodelete'] !== 'keep2'; i++) {
  await sleep(250)
  saved = await api('/api/prefs')
}
check(saved.body?.effective?.['cache.autodelete'] === 'keep2', 'auto-delete choice is saved', JSON.stringify(saved.body?.effective?.['cache.autodelete']))
await page.screenshot({ path: `${shots}/settings-cache.png` })
await autodelete.click()
await page.getByRole('option', { name: 'Off', exact: true }).click()

await page.addInitScript(() => {
  window.__beacons = []
  const real = navigator.sendBeacon.bind(navigator)
  navigator.sendBeacon = (url, body) => {
    if (String(url).includes('/api/progress') && body instanceof Blob) {
      void body.text().then((t) => window.__beacons.push(JSON.parse(t)))
    }
    return real(url, body)
  }
})
const progressReports = []
const collectReports = async () => {
  const got = await page.evaluate(() => window.__beacons ?? []).catch(() => [])
  progressReports.splice(0, progressReports.length, ...got)
}
const prepared = []
page.on('request', (r) => {
  if (r.url().includes('/api/prepare')) {
    try {
      prepared.push(JSON.parse(r.postData() ?? '{}'))
    } catch {}
  }
})
const subtitleResponses = []
let streamOpen = null
page.on('response', (r) => {
  if (r.url().includes('/subtitle/')) {
    subtitleResponses.push({ status: r.status(), complete: r.headers()['x-yoru-complete'] })
  }
  if (r.url().includes('/api/stream/open')) {
    r.json().then((b) => { streamOpen = b }).catch(() => {})
  }
})

await page.goto(`${BASE}/watch/${ANIME}/${EP}`, { waitUntil: 'domcontentloaded' })

const state = () =>
  page.evaluate(() => {
    const v = document.querySelector('video')
    if (!v) return null
    const q = v.getVideoPlaybackQuality?.()
    return {
      t: Number(v.currentTime.toFixed(2)),
      dur: Number.isFinite(v.duration) ? Number(v.duration.toFixed(1)) : null,
      paused: v.paused,
      ready: v.readyState,
      frames: q?.totalVideoFrames ?? -1,
      dropped: q?.droppedVideoFrames ?? -1,
      error: v.error ? `${v.error.code}: ${v.error.message}` : null,
      subCanvas: document.querySelectorAll('canvas').length,
    }
  })

let s = null
for (let i = 0; i < 45; i++) {
  await sleep(1000)
  s = await state()
  if (s && s.t > 2 && !s.paused) break
  if (s && s.paused && s.ready >= 3 && i > 3) {
    await page.evaluate(() => document.querySelector('video')?.play().catch(() => {}))
  }
}
check(!!s && s.t > 2 && !s.paused, 'playback started', JSON.stringify(s))
check(!!s && s.error === null, 'no media error at start', s?.error ?? '')

const f0 = s.frames
await sleep(3000)
s = await state()
check(s.frames > f0, 'video frames advance while playing', `${f0} → ${s.frames}`)
check(s.subCanvas >= 1, 'subtitle canvas attached', `canvases=${s.subCanvas}`)

const session = await page.evaluate(() => ({
  title: navigator.mediaSession?.metadata?.title ?? null,
  artist: navigator.mediaSession?.metadata?.artist ?? null,
  state: navigator.mediaSession?.playbackState ?? null,
}))
check(/^Episode \d/.test(session.title ?? '') && !!session.artist, 'the media controls name the episode and the show', JSON.stringify(session))
check(session.state === 'playing', 'and know it is playing', session.state)

check(
  streamOpen?.audio?.length === 2 && streamOpen.audioTrack === 0,
  'stream opens on the Japanese track of a dual-audio file',
  JSON.stringify({ audio: streamOpen?.audio?.length, track: streamOpen?.audioTrack }),
)
const avPanel = page.getByRole('dialog', { name: 'Audio & subtitles' })
const audioTracks = avPanel.getByRole('radiogroup', { name: 'Audio track' })
await page.getByRole('region', { name: 'Video player' }).hover().catch(() => {})
await page.getByRole('region', { name: 'Video player' }).getByRole('button', { name: 'Audio & subtitles', exact: true }).click({ timeout: 10_000 }).catch(() => {})
await audioTracks.waitFor({ timeout: 5000 }).catch(() => {})
check(
  (await audioTracks.getByRole('radio').count()) === 2,
  'audio picker shown for a dual-audio file',
  `${await audioTracks.getByRole('radio').count()} audio tracks`,
)
await avPanel.getByRole('button', { name: 'Done', exact: true }).click({ timeout: 5000 }).catch(() => {})

await sleep(6000)
check(subtitleResponses.length > 0, 'subtitle track fetched', JSON.stringify(subtitleResponses.slice(0, 3)))
check(
  subtitleResponses.some((r) => r.status === 200 && r.complete === 'true'),
  'server reports the track complete for a whole file',
  JSON.stringify(subtitleResponses.slice(0, 3)),
)

await page.evaluate(() => {
  const v = document.querySelector('video')
  v.currentTime = 150
})
let after = null
for (let i = 0; i < 40; i++) {
  await sleep(1000)
  after = await state()
  if (after.t > 151 && !after.paused && after.ready >= 3) break
}
check(after.t > 151, 'playback resumed after a seek into unproduced segments', JSON.stringify(after))
const fSeek = after.frames
await sleep(3000)
after = await state()
check(after.frames > fSeek, 'video frames advance after the seek (no black picture)', `${fSeek} → ${after.frames}`)
check(after.error === null, 'no media error after the seek', after.error ?? '')
await page.screenshot({ path: `${shots}/after-seek.png` })

const luminance = await page.evaluate(async () => {
  const v = document.querySelector('video')
  const c = document.createElement('canvas')
  c.width = 64
  c.height = 36
  const ctx = c.getContext('2d')
  ctx.drawImage(v, 0, 0, 64, 36)
  const d = ctx.getImageData(0, 0, 64, 36).data
  let sum = 0
  for (let i = 0; i < d.length; i += 4) sum += d[i] + d[i + 1] + d[i + 2]
  return sum / (d.length / 4) / 3
})
check(luminance > 20, 'picture is not black after the seek', `mean luminance ${luminance.toFixed(1)}`)

await page.evaluate(() => {
  const v = document.querySelector('video')
  v.currentTime = 6
  void v.play()
})
let back = null
for (let i = 0; i < 40; i++) {
  await sleep(1000)
  back = await state()
  if (back.t > 6.5 && back.t < 60 && !back.paused && back.ready >= 3) break
}
check(back && back.t > 6.5 && back.t < 60, 'playback resumes after seeking backward', JSON.stringify(back))
check(back && back.error === null, 'no media error after the backward seek', back?.error ?? '')
const bFrames = back.frames
await sleep(3000)
back = await state()
check(back.frames > bFrames, 'frames advance after the backward seek', `${bFrames} → ${back.frames}`)

const bar = page.locator('.group\\/scrub')
const box = await bar.boundingBox()
check(!!box, 'scrubber present')

const loadedBar = bar.locator('[data-loaded]').first()
let loadedWidth = 0
for (let i = 0; i < 30 && loadedWidth < 99; i++) {
  loadedWidth = await loadedBar.evaluate((el) => parseFloat(el.style.width)).catch(() => 0)
  if (loadedWidth < 99) await sleep(500)
}
check(loadedWidth >= 99, 'the loaded part of the bar spans a file that is all on disk', `${loadedWidth.toFixed(1)}%`)
if (box) {
  const y = box.y + box.height / 2
  await page.mouse.move(box.x + box.width * 0.2, y)
  await page.mouse.down()
  await page.mouse.move(box.x + box.width * 0.3, y, { steps: 5 })
  await page.mouse.move(box.x + box.width * 0.4, y, { steps: 5 })
  const fillWidth = await page.evaluate(() => {
    const fill = document.querySelector('.group\\/scrub .bg-accent-500')
    return fill ? parseFloat(fill.style.width) : -1
  })
  check(Math.abs(fillWidth - 40) < 3, 'bar follows the pointer while dragging', `fill=${fillWidth}%`)
  await page.mouse.up()
  await sleep(2500)
  const dragged = await state()
  check(
    Math.abs(dragged.t - 0.4 * dragged.dur) < 6,
    'release seeks to where the finger left the bar',
    `t=${dragged.t} want≈${(0.4 * dragged.dur).toFixed(1)}`,
  )
}

await page.evaluate(() => document.querySelector('video').pause())
await sleep(800)
await collectReports()
check(progressReports.length > 0, 'progress reported', `${progressReports.length} reports`)
const withPlayed = progressReports.filter((p) => typeof p.played === 'number')
check(withPlayed.length === progressReports.length, 'every report carries played', JSON.stringify(progressReports.slice(-2)))
const totalPlayed = progressReports.reduce((n, p) => n + (p.played ?? 0), 0)
check(totalPlayed > 5 && totalPlayed < 60, 'played counts time played, not seeks', `played=${totalPlayed.toFixed(1)}s`)
check(
  progressReports.every((p) => (p.played ?? 0) < 120),
  'no single report claims more than it can',
  JSON.stringify(progressReports.slice(-1)),
)

const paused = await state()
let detail = await api(`/api/anime/${ANIME}`)
check(
  detail.body.resume && Math.abs(detail.body.resume.position - paused.t) < 3 && detail.body.resume.episode === EP,
  'series page offers to continue at the paused position',
  JSON.stringify(detail.body.resume),
)
let eps = await api(`/api/episodes?id=${ANIME}`)
let row = (eps.body.items ?? []).find((e) => e.number === EP)
check(row && row.resumable && !row.watched, 'episode row is resumable and not watched', JSON.stringify(row))

await page.evaluate(() => {
  const v = document.querySelector('video')
  v.currentTime = v.duration - 6
  void v.play()
})
let ended = false
for (let i = 0; i < 40; i++) {
  await sleep(1000)
  ended = await page.evaluate(() => document.querySelector('video')?.ended ?? false)
  if (ended) break
}
check(ended, 'played out to the end after the peek')
await sleep(1500)

detail = await api(`/api/anime/${ANIME}`)
eps = await api(`/api/episodes?id=${ANIME}`)
row = (eps.body.items ?? []).find((e) => e.number === EP)
check(row && !row.watched, 'a peek at the ending did not mark the episode watched', JSON.stringify(row))
check(
  detail.body.resume && Math.abs(detail.body.resume.position - paused.t) < 3,
  'the resume point survived the peek',
  JSON.stringify(detail.body.resume),
)

if (streamOpen?.id) {
  const sid = streamOpen.id
  const audio = (await api(`/api/stream/${sid}/audio?track=1`, { method: 'POST' })).body
  check(audio?.audioTrack === 1 && audio?.changed, 'switching selects the English track', JSON.stringify(audio))
  const same = (await api(`/api/stream/${sid}/audio?track=1`, { method: 'POST' })).body
  check(same?.changed === false, 'switching to the current track is a no-op', JSON.stringify(same))
  const bad = await api(`/api/stream/${sid}/audio?track=9`, { method: 'POST' })
  check(bad.status === 400, 'an out-of-range track is rejected', String(bad.status))
}

await page.goto(`${BASE}/anime/${ANIME}`, { waitUntil: 'domcontentloaded' })
await sleep(2500)
const button = await page.locator('a', { hasText: /Resume Ep/ }).first().innerText().catch(() => '')
check(/Resume Ep 1 · (\d+ min left|Under a minute left|\d+:\d\d)/.test(button), 'series page button names the episode and time', button)

check(
  prepared.some((p) => p.animeId === ANIME && p.episode === EP),
  'series page asks for the continue episode to be made ready',
  JSON.stringify(prepared),
)

await page.getByRole('button', { name: 'Select episodes…' }).click()
const firstRow = page.locator('li > button[aria-pressed]').first()
await firstRow.click()
check((await firstRow.getAttribute('aria-pressed')) === 'true', 'episode row toggles selected')
check(
  await page.getByRole('toolbar', { name: 'Selected episodes' }).getByText(/1 of [\d,]+ selected/).isVisible().catch(() => false),
  'selection count follows the picks',
)
await page.screenshot({ path: `${shots}/select-episodes.png` })
let lined
await page.route('**/api/upnext', (route) => {
  if (route.request().method() !== 'POST') return route.fallback()
  lined = route.request().postDataJSON()
  return route.fulfill({ json: { added: 1 } })
})
await page.getByRole('toolbar', { name: 'Selected episodes' }).getByRole('button', { name: 'Add to Up next', exact: true }).click()
const linedNote = await page
  .getByText('Added 1 episode to Up next')
  .waitFor({ timeout: 10_000 })
  .then(() => true)
  .catch(() => false)
check(linedNote && lined?.animeId === ANIME && lined.episodes?.length === 1, 'the picked episodes go to Up next together', JSON.stringify(lined))
check((await page.locator('li > button[aria-pressed]').count()) === 0, 'and select mode closes')
await page.unroute('**/api/upnext')
await page.getByRole('button', { name: 'Select episodes…' }).click()
await firstRow.click()
await page.getByRole('toolbar', { name: 'Selected episodes' }).getByRole('button', { name: 'Download 1', exact: true }).click()
const heldNote = await page
  .getByText('Already queued or downloaded')
  .waitFor({ timeout: 10_000 })
  .then(() => true)
  .catch(() => false)
check(heldNote, 'downloading an episode already on the PC says so')
check(
  (await page.locator('li > button[aria-pressed]').count()) === 0,
  'select mode closes after queuing',
)
let queue
let inLine
for (let i = 0; i < 30; i++) {
  await sleep(1000)
  queue = await api('/api/download/queue')
  inLine = (queue.body?.items ?? []).filter((q) => q.animeId === ANIME)
  if (queue.ok && (inLine.length === 0 || inLine.some((q) => q.state === 'failed'))) break
}
check(queue.ok && inLine.length === 0, 'the queued library episode leaves the queue without failing', JSON.stringify(inLine))

await page.goto(`${BASE}/watch/${ANIME}/${EP}`, { waitUntil: 'domcontentloaded' })
let resumed = null
for (let i = 0; i < 40; i++) {
  await sleep(1000)
  resumed = await state()
  if (resumed && resumed.t > 5) break
}
check(resumed && Math.abs(resumed.t - paused.t) < 8, 'reopening resumes at the paused position', JSON.stringify(resumed))

check(errors.length === 0, 'no console errors', [...new Set(errors)].slice(0, 4).join(' | '))

await browser.close()
console.log(failures === 0 ? '\nALL PASSED' : `\n${failures} FAILED`)
process.exit(failures === 0 ? 0 : 1)
