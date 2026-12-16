import { chromium } from 'playwright'
import { prepareLocalEpisode } from './harness-lib.mjs'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const ANIME = Number(process.env.YORU_ANIME ?? 127230)
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const until = async (fn, ms = 15_000) => {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(250)) if (await fn().catch(() => false)) return true
  return false
}

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}
const post = (path, body) =>
  fetch(BASE + path, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) }).then((r) => r.json().catch(() => ({})))
const alive = (id) => fetch(`${BASE}/api/stream/${id}/playlist.m3u8`).then((r) => r.status === 200, () => false)

check(await prepareLocalEpisode({ base: BASE, lib: process.env.YORU_LIB, anime: ANIME }), 'test episode ready')
await post('/api/prefs', { key: 'audio.prefer', value: 'sub' })

const browser = await chromium.launch({ args: ['--autoplay-policy=no-user-gesture-required'] })
const context = await browser.newContext({ viewport: { width: 1400, height: 900 } })
const errors = []
const opened = new Map()
const watchPage = async () => {
  const page = await context.newPage()
  page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))
  const ids = []
  opened.set(page, ids)
  page.on('response', async (r) => {
    if (r.request().method() === 'POST' && r.url().includes('/api/stream/open') && r.ok()) ids.push((await r.json().catch(() => ({}))).id ?? '')
  })
  await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
  await page.locator('video').first().waitFor({ timeout: 30_000 })
  await page.evaluate(() => {
    const v = document.querySelector('video')
    v.muted = true
    v.play().catch(() => {})
  })
  await until(() => page.evaluate(() => { const v = document.querySelector('video'); return !!v && !v.paused && v.currentTime > 1 }), 30_000)
  return page
}
const leave = async (page) => {
  await page.evaluate(() => document.querySelector('video')?.pause())
  await page.getByRole('link', { name: 'Home', exact: true }).first().click()
  await until(async () => new URL(page.url()).pathname === '/')
}

try {
  const page = await watchPage()
  const ids = opened.get(page)
  check(ids.length === 1, 'the episode opens its stream once', ids.join(', '))
  const id = ids[0]

  await page.mouse.move(700, 450)
  await page.getByRole('button', { name: /^Audio & subtitles/ }).click()
  await page.getByRole('radio', { name: /Whichever is ready first/ }).click()
  check(await until(async () => ids.length >= 2, 20_000), 'picking other audio opens the stream again', ids.join(', '))
  check(ids.at(-1) === id, 'and lands on the same session', ids.join(', '))
  await page.keyboard.press('Escape')
  await until(() => page.evaluate(() => { const v = document.querySelector('video'); return !!v && !v.paused }), 20_000)

  await leave(page)
  check(await until(async () => !(await alive(id)), 10_000), 'leaving the episode closes its stream, however often it was opened', id)
  await page.close()

  await post('/api/prefs', { key: 'audio.prefer', value: 'sub' })
  const first = await watchPage()
  const second = await watchPage()
  const shared = opened.get(first)[0]
  check(!!shared && opened.get(second)[0] === shared, 'the same episode in two tabs shares one session', `${opened.get(first)} | ${opened.get(second)}`)
  await second.close()
  await sleep(1500)
  check(await alive(shared), 'closing one tab leaves it open for the other')
  check(await first.evaluate(() => { const v = document.querySelector('video'); return !!v && !v.paused }), 'and the other keeps playing')
  await leave(first)
  check(await until(async () => !(await alive(shared)), 10_000), 'leaving the last tab closes it', shared)

  check(errors.length === 0, 'no page errors', errors.join(' | '))
} finally {
  await post('/api/prefs', { key: 'audio.prefer', value: 'sub' })
  await browser.close()
}
console.log(failures ? `\n${failures} FAILED` : '\nall passed')
process.exit(failures ? 1 : 0)
