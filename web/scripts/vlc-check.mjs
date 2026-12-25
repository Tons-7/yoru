import { execSync } from 'node:child_process'
import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const LIB = process.env.YORU_LIB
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
const pids = (exe) => {
  try {
    return execSync(`tasklist /FI "IMAGENAME eq ${exe}" /FO CSV /NH`, { encoding: 'utf8' })
      .split('\n')
      .filter((l) => l.toLowerCase().includes(exe))
      .map((l) => l.split('","')[1])
  } catch {
    return []
  }
}
const vlcPids = () => pids('vlc.exe')
const vlcRunning = () => vlcPids().length > 0
const episode = async (n) => ((await api(`/api/episodes?id=${ANIME}`)).body?.items ?? []).find((e) => e.number === n)
const resume = async (n) => (await post('/api/play', { animeId: ANIME, episode: n, external: false })).body?.startAt ?? -1

await post('/api/local/paths', { paths: [LIB] })
await post('/api/local/scan', {})
let files = []
for (let i = 0; i < 30 && files.length < 2; i++) {
  await sleep(1000)
  files = ((await api('/api/local/files')).body?.items ?? []).filter((f) => /Yoru Test Show - 0[13]/.test(String(f.path ?? '')))
}
check(files.length === 2, 'two local test episodes listed')
if (files.length < 2) process.exit(1)
for (const f of files) {
  await post('/api/local/assign', { id: f.id, animeId: ANIME, episode: f.path.includes('01') ? 1 : 2 })
}

const found = (await api('/api/setup')).body?.vlc
check(!!found, 'VLC was found on this machine', found)
if (process.env.YORU_VLC_EXPECT) {
  check(found === process.env.YORU_VLC_EXPECT, 'vlc_path decided which VLC is used', found)
}
check(!vlcRunning(), 'no VLC running before the test')
await post('/api/prefs', { key: 'playback.player', value: 'vlc' })
for (const [key, value] of [['playback.voice', 'medium'], ['playback.night', 'true'], ['playback.boost', 'medium']]) {
  await post('/api/prefs', { key, value })
}
await post('/api/prefs', { key: 'playback.autonext', value: 'true' })
await post('/api/prefs', { key: 'playback.autoskip_op', value: 'true' })
await post('/api/prefs', { key: 'playback.skip_keep_bookends', value: 'false' })

const browser = await chromium.launch()
const page = await browser.newPage({ viewport: { width: 1280, height: 800 } })
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 160)))

await post('/api/progress', { animeId: ANIME, episode: 1, position: 0, duration: 180, played: 0 })
await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
check(await until(() => page.getByText('Playing in VLC').isVisible().catch(() => false), 30000), 'the page says it is playing in VLC')
check(await until(vlcRunning, 15000), 'a VLC process is running')
check(await until(async () => ((await episode(1))?.position ?? 0) >= 40, 40000), 'VLC plays past the opening')
await page.getByRole('button', { name: 'Stop', exact: true }).click()
check(await until(() => !vlcRunning(), 15000), 'Stop ends VLC')
await sleep(1500)
const saved = await resume(1)
check(saved >= 40 && saved <= 60, 'the position VLC reached, past the skipped opening, was saved', String(saved))
check(!(await episode(1))?.watched, 'a stopped episode is not watched')

await post('/api/progress', { animeId: ANIME, episode: 1, position: 150, duration: 180, played: 100 })
check(!(await episode(1))?.watched, 'episode 1 is not watched before the ending plays')
const play = (await post('/api/play', { animeId: ANIME, episode: 1, external: true })).body ?? {}
check(play.player === 'vlc' && Math.round(play.startAt) === 150, 'play resumes in VLC at the saved point', JSON.stringify({ player: play.player, startAt: play.startAt }))
check(await until(vlcRunning, 15000), 'VLC opened for the ending')
const ending = new Set(vlcPids())
const panel = (name) => page.getByRole('button', { name, exact: true })
await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
check(await until(() => panel('Stop').isVisible().catch(() => false), 15000), 'coming back to the page finds VLC still playing')
check(vlcPids().length === 1 && vlcPids().every((p) => ending.has(p)), 'coming back to the page did not restart VLC')
check(await until(async () => (await episode(1))?.watched === true, 60000), 'reaching the end marks the episode watched')
check(await until(() => vlcPids().some((p) => !ending.has(p)) && vlcPids().length === 1, 30000), 'auto-next opened episode 2 in a new VLC')
let two = 0
check(await until(async () => (two = (await episode(2))?.position ?? 0) > 3, 30000), 'episode 2 is being tracked', String(two))
const followed = vlcPids()
check(await until(() => page.url().includes(`/watch/${ANIME}/2`), 15000), 'the page follows VLC to episode 2', page.url())
check(await until(() => panel('Stop').isVisible().catch(() => false), 15000), 'and shows VLC playing there')
check(vlcPids().join() === followed.join(), 'following did not restart VLC')
await post('/api/stop', { animeId: ANIME, episode: 2 })
check(await until(() => !vlcRunning(), 15000), 'API stop ends VLC')
check(await until(() => panel('Open in VLC again').isVisible().catch(() => false), 15000), 'the page offers to open VLC again')
await panel('Open in VLC again').click()
check(await until(vlcRunning, 30000), 'the button opens VLC again')
check(await until(() => panel('Stop').isVisible().catch(() => false), 15000), 'and the page shows it playing')
await post('/api/stop', { animeId: ANIME, episode: 2 })
check(await until(() => !vlcRunning(), 15000), 'API stop ends the reopened VLC')

if ((await api('/api/setup')).body?.components?.find((c) => c.name === 'mpv')?.present) {
  await post('/api/prefs', { key: 'playback.player', value: 'mpv' })
  await post('/api/progress', { animeId: ANIME, episode: 2, position: 60, duration: 180, played: 30 })
  const others = pids('mpv.exe').length
  const mpv = (await post('/api/play', { animeId: ANIME, episode: 2, external: true })).body ?? {}
  check(mpv.player === 'mpv' && Math.round(mpv.startAt) === 60, 'play resumes in mpv at the saved point', JSON.stringify({ player: mpv.player, startAt: mpv.startAt, error: mpv.error }))
  check(await until(async () => (two = (await episode(2))?.position ?? 0) >= 65, 40000), 'the position follows mpv', String(two))
  await post('/api/stop', { animeId: ANIME, episode: 2 })
  check(await until(() => pids('mpv.exe').length <= others, 15000), 'stop ends mpv')
  await sleep(1500)
  const left = await resume(2)
  check(left >= 65 && left <= 120, 'and the place mpv reached is kept', String(left))
} else console.log('skip mpv: not in the bin folder')

await post('/api/prefs', { key: 'playback.player', value: 'browser' })
await page.goto(`${BASE}/watch/${ANIME}/2`, { waitUntil: 'domcontentloaded' })
check(await until(() => page.locator('video').evaluate((v) => v.readyState >= 1).catch(() => false), 60000), 'browser playback works again')
check(!vlcRunning(), 'VLC was not launched for the browser player')
check(errors.length === 0, 'no page errors', errors.join(' | '))

await browser.close()
console.log(failures === 0 ? '\nall checks passed' : `\n${failures} check(s) failed`)
process.exit(failures === 0 ? 0 : 1)
