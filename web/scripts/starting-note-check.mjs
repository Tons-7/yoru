import { chromium } from 'playwright'
import { prepareLocalEpisode } from './harness-lib.mjs'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const ANIME = Number(process.env.YORU_ANIME ?? 127230)
const SHOTS = process.env.SHOTS ?? '.'
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}

check(await prepareLocalEpisode({ base: BASE, lib: process.env.YORU_LIB, anime: ANIME }), 'test episode ready')

const browser = await chromium.launch({ args: ['--autoplay-policy=no-user-gesture-required'], ignoreDefaultArgs: ['--hide-scrollbars'] })
const page = await browser.newPage({ viewport: { width: 1280, height: 800 } })
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))

let stage = { step: 'search' }
let release
const held = new Promise((r) => (release = r))
await page.route('**/api/play', async (route) => {
  await held
  await route.continue()
})
await page.route('**/api/play/stage**', (route) => route.fulfill({ json: stage }))

await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
const says = (text) => page.getByText(text).first().waitFor({ timeout: 6000 }).then(() => true, () => false)
const atStep = (name) =>
  page.getByRole('list', { name: 'Starting the episode' }).locator('[aria-current="step"]', { hasText: name }).waitFor({ timeout: 6000 }).then(() => true, () => false)

check(await says('Checking release sites for Episode 1.'), 'it starts by saying it is searching')
stage = { step: 'files', release: '[Group] Show - 01 [1080p].mkv' }
check(await says('Found a release. Asking the people sharing it for its list of files.'), 'then that it is getting the file list')
check(await atStep('Connect'), 'with the release found, on the step Connect')
stage = { step: 'data', release: '[Group] Show - 01 [1080p].mkv', peers: 2, bytes: 3 * 1024 * 1024 }
check(await says(/Connected to 2 people sharing this release, 3\.0 MB so far/), 'then the people sharing it and what has arrived')
stage = { step: 'data', release: '[Group] Show - 01 [1080p].mkv', peers: 0, bytes: 0 }
check(await says('Connecting to the people sharing this release.'), 'it claims nothing about them before they were counted')
stage = { step: 'checking', release: '[Group] Show - 01 [1080p].mkv' }
check(await says('Checking the part already on this computer.'), 'a file being checked is not called a search for people')
stage = { step: 'data', release: '[Group] Show - 01 [1080p].mkv', peers: 0, bytes: 0, asked: true }
check(await says('Looking for people sharing this release. No one has answered yet.'), 'and says when nobody is connected')
stage = { step: 'slow', release: '[Group] Show - 01 [1080p].mkv' }
check(await says('This release downloads slower than the episode plays. Checking whether another one is faster.'), 'and when it is too slow to watch')
check(await atStep('Connect'), 'still on the step Connect')
stage = { step: 'start' }
check(await says(/^Reading the start of the episode/), 'then that it is reading the start of the episode')
const spill = await page.getByRole('list', { name: 'Starting the episode' }).evaluate((list) => {
  let el = list.parentElement
  while (el && getComputedStyle(el).overflowY !== 'auto') el = el.parentElement
  return el && { art: !!el.querySelector('img'), tall: el.scrollHeight - el.clientHeight, wide: el.scrollWidth - el.clientWidth }
})
check(!!spill?.art && spill.tall <= 0 && spill.wide <= 0, 'its blurred art stays inside, so no scroll bar shows while it loads', JSON.stringify(spill))
await page.screenshot({ path: `${SHOTS}/starting-note.png` })

stage = {}
release()
const video = page.locator('video').first()
await video.waitFor({ timeout: 30_000 })
await page.waitForFunction(() => (document.querySelector('video')?.currentTime ?? 0) > 1, null, { timeout: 30_000 }).catch(() => {})
check((await page.getByText(/^Reading the start of the episode/).count()) === 0, 'the note is gone once it plays')

await sleep(1500)
const bar = await page.evaluate(() => {
  const v = document.querySelector('video')
  const parts = [...document.querySelectorAll('[data-loaded]')].map((el) => {
    const track = el.parentElement.getBoundingClientRect()
    const box = el.getBoundingClientRect()
    return { from: (box.left - track.left) / track.width, to: (box.right - track.left) / track.width }
  })
  return { parts, played: v.currentTime / v.duration, buffered: v.buffered.length ? v.buffered.end(v.buffered.length - 1) / v.duration : 0 }
})
const ahead = bar.parts.find((p) => p.to > bar.played)
check(bar.parts.length > 0, 'the seek bar draws the loaded part', JSON.stringify(bar))
check(!!ahead && ahead.to > 0.99 && bar.buffered <= ahead.to, 'it spans the whole file, with the browser buffer inside', JSON.stringify(bar))
await page.locator('video').first().hover()
await page.screenshot({ path: `${SHOTS}/loaded-bar.png` })

const hung = await browser.newPage({ viewport: { width: 1280, height: 800 } })
hung.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))
await hung.clock.install()
await hung.route('**/api/play', () => {})
await hung.route('**/api/play/stage**', (route) => route.fulfill({ json: { step: 'search' } }))
await hung.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
await hung.getByText('Checking release sites for Episode 1.').first().waitFor({ timeout: 30_000 }).catch(() => {})
await hung.clock.runFor(61_000)
const stuck = hung.getByText('Still searching for Episode 1').first()
check(await stuck.waitFor({ timeout: 6000 }).then(() => true, () => false), 'after a minute without a release it says it is still searching')
check((await hung.getByRole('button', { name: 'Try again', exact: true }).isVisible()) && (await hung.getByRole('button', { name: 'Choose release', exact: true }).first().isVisible()),
  'and offers Try again and Choose release')
const again = hung.waitForRequest('**/api/play', { timeout: 6000 }).then(() => true, () => false)
await hung.getByRole('button', { name: 'Try again', exact: true }).click()
check(await again, 'Try again asks again')
check(await hung.getByText('Checking release sites for Episode 1.').waitFor({ timeout: 6000 }).then(() => true, () => false), 'and starts over')
await hung.getByRole('button', { name: 'Cancel', exact: true }).click()
check(await hung.waitForURL(`**/anime/${ANIME}`, { timeout: 10_000 }).then(() => true, () => false), 'Cancel goes back to the show', hung.url())
await hung.close()

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures ? `\n${failures} FAILED` : '\nall passed')
process.exit(failures ? 1 : 0)
