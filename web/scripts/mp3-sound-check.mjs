import { execFileSync } from 'node:child_process'
import { copyFileSync } from 'node:fs'
import { extname, join } from 'node:path'
import { chromium } from 'playwright'
import { prepareLocalEpisode } from './harness-lib.mjs'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const ANIME = Number(process.env.YORU_ANIME ?? 127230)
const LIB = process.env.YORU_LIB
const REAL = process.env.YORU_REAL_FILE
const SHOTS = process.env.SHOTS ?? '.'
const ffmpeg = join(process.env.YORU_REPO, 'bin', process.platform === 'win32' ? 'ffmpeg.exe' : 'ffmpeg')
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const api = async (path, body) =>
  (await fetch(`${BASE}${path}`, body ? { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) } : {}))
    .json()
    .catch(() => ({}))

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}

const make = (name, video) =>
  execFileSync(ffmpeg, [
    '-y', '-hide_banner', '-loglevel', 'error',
    '-f', 'lavfi', '-i', 'testsrc2=size=640x480:rate=30000/1001:duration=60',
    '-f', 'lavfi', '-i', 'sine=frequency=440:sample_rate=48000:duration=60',
    ...video, '-pix_fmt', 'yuv420p', '-c:a', 'libmp3lame', '-ac', '2', '-b:a', '128k', join(LIB, name),
  ])
const episodes = [
  { episode: 8, name: 'Yoru Test Show - 08.avi', what: 'an AVI with MP3 sound' },
  { episode: 9, name: 'Yoru Test Show - 09.mkv', what: 'an MKV with MP3 sound' },
]
make(episodes[0].name, ['-c:v', 'mpeg4', '-vtag', 'XVID', '-bf', '1', '-b:v', '4M', '-minrate', '4M', '-maxrate', '4M', '-bufsize', '2M'])
make(episodes[1].name, ['-c:v', 'libx264', '-preset', 'ultrafast', '-g', '60', '-b:v', '4M', '-minrate', '4M', '-maxrate', '4M', '-bufsize', '2M', '-x264-params', 'nal-hrd=cbr'])
if (REAL) {
  const name = `Yoru Test Show - 10${extname(REAL)}`
  copyFileSync(REAL, join(LIB, name))
  episodes.push({ episode: 10, name, what: 'the real file' })
}

check(await prepareLocalEpisode({ base: BASE, lib: LIB, anime: ANIME }), 'test episodes ready')
const files = await api('/api/local/files')
for (const { episode, name } of episodes) {
  const file = (files.items ?? []).find((f) => String(f.path ?? '').endsWith(name))
  check(!!file, `${name} is in the library`)
  if (file) await api('/api/local/assign', { id: file.id, animeId: ANIME, episode })
}

const browser = await chromium.launch({ channel: 'chromium' })
await Promise.all(
  episodes.map(async ({ episode, what }) => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 800 } })
    const page = await context.newPage()
    let plan
    page.on('response', async (r) => {
      if (r.url().includes('/api/stream/open')) plan = (await r.json().catch(() => ({}))).plan ?? plan
    })
    await page.goto(`${BASE}/watch/${ANIME}/${episode}`, { waitUntil: 'domcontentloaded' })
    const state = () =>
      page.evaluate(() => {
        const v = document.querySelector('video')
        if (v?.paused && v.readyState >= 2) {
          v.muted = true
          void v.play().catch(() => {})
        }
        return { at: v?.currentTime ?? 0, width: v?.videoWidth ?? 0, sound: v?.webkitAudioDecodedByteCount ?? 0, text: /can.t decode/i.test(document.body.innerText) }
      })
    let now = await state()
    for (const end = Date.now() + 30_000; Date.now() < end && !now.text && now.at < 5; now = await state()) await sleep(300)
    check(!now.text, `${what}: no message that it can't be decoded`)
    check(now.at >= 5 && now.width > 0, `${what}: it plays`, `${now.at.toFixed(1)} s, ${now.width} px wide`)
    check(now.sound > 0, `${what}: its sound is decoded`, `${now.sound} bytes`)
    check(plan?.audioCopy === false && plan?.audioCodec === 'aac', `${what}: the sound is converted`, plan?.reason)
    await page.screenshot({ path: join(SHOTS, `mp3-${episode}.png`) })
    await context.close()
  }),
)
await browser.close()
console.log(failures ? `${failures} failed` : 'all passed')
process.exit(failures ? 1 : 0)
