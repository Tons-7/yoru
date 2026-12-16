import { copyFileSync } from 'node:fs'
import { join } from 'node:path'
import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const LIB = process.env.YORU_LIB
const ANIME = Number(process.env.YORU_ANIME ?? 127230)
const SHOTS = process.env.SHOTS ?? '.'
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const until = async (fn, ms = 10_000) => {
  const end = Date.now() + ms
  while (Date.now() < end) {
    if (await Promise.resolve().then(fn).catch(() => false)) return true
    await sleep(200)
  }
  return false
}
const api = async (path, body) =>
  (await fetch(`${BASE}${path}`, body ? { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) } : {})).json().catch(() => ({}))

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}

for (let i = 0; i < 60; i++) {
  try {
    if ((await fetch(`${BASE}/api/setup`)).ok) break
  } catch {}
  await sleep(1000)
}
await api('/api/local/paths', { paths: [LIB] })
for (const n of [11, 12]) copyFileSync(join(LIB, 'Yoru Test Show - 01.mkv'), join(LIB, `pip-end-${n}.mkv`))
await api('/api/local/scan', {})
const files = async () => (await api('/api/local/files')).items ?? []
await until(async () => (await files()).filter((f) => /pip-end-\d+/.test(f.path ?? '')).length >= 2, 40_000)
for (const f of await files()) {
  const n = /pip-end-(\d+)/.exec(f.path ?? '')?.[1]
  if (n) await api('/api/local/assign', { id: f.id, animeId: ANIME, episode: Number(n) })
}
await api('/api/prefs', { key: 'playback.autoplay', value: 'true' })
await api('/api/prefs', { key: 'playback.autonext', value: 'true' })
await api('/api/prefs', { key: 'playback.still_watching', value: '0' })
await api('/api/prefs', { key: 'playback.ask_score', value: 'true' })

const browser = await chromium.launch({ args: ['--autoplay-policy=no-user-gesture-required'] })
const context = await browser.newContext({ viewport: { width: 1400, height: 900 } })
const page = await context.newPage()
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))

await page.goto(`${BASE}/watch/${ANIME}/11`, { waitUntil: 'domcontentloaded' })
const playingIn = (where) => until(() => where.evaluate(() => {
  const v = document.querySelector('video')
  return !!v && !v.paused && v.currentTime > 0
}), 60_000)
check(await playingIn(page), 'episode 11 plays')

const opened = context.waitForEvent('page', { timeout: 15000 }).catch(() => null)
await page.hover('video')
await page.getByRole('button', { name: 'Picture in picture' }).click()
const pip = await opened
check(!!pip, 'a picture-in-picture window opens')
if (!pip) {
  await browser.close()
  process.exit(1)
}
pip.on('pageerror', (e) => errors.push(`pip: ${e.message.slice(0, 200)}`))
await pip.setViewportSize({ width: 600, height: 338 })
await pip.waitForTimeout(1500)

const runOut = () => pip.evaluate(() => {
  const v = document.querySelector('video')
  v.currentTime = v.duration - 0.6
  void v.play()
})
const card = pip.getByRole('region', { name: 'Up next' })
const cardBox = () =>
  pip.evaluate(() => {
    const card = document.querySelector('[aria-label="Up next"]').getBoundingClientRect()
    const play = Array.from(document.querySelectorAll('button')).find((b) => b.textContent?.startsWith('Play now')).getBoundingClientRect()
    const styles = {
      sheets: document.styleSheets.length,
      rules: Array.from(document.styleSheets).reduce((n, sh) => { try { return n + sh.cssRules.length } catch { return n } }, 0),
      links: Array.from(document.querySelectorAll('link[rel=stylesheet]')).map((l) => `${l.href.split('/').pop()}:${!!l.sheet}`),
      inline: document.querySelectorAll('style').length,
    }
    return { box: { x: card.x, y: card.y, width: card.width, height: card.height }, play: { height: play.height }, size: [innerWidth, innerHeight], styles }
  })

await runOut()
check(await until(() => card.isVisible(), 20_000), 'at the end, the next-episode card shows in the floating window')
await sleep(700)
check(!(await page.getByRole('region', { name: 'Up next' }).isVisible().catch(() => false)), 'and not in the tab left behind')
check(await card.getByRole('timer').isVisible(), 'counting down to the next episode')
const small = await cardBox()
check(
  small.box.x >= 0 && small.box.y >= 0 && small.box.x + small.box.width <= small.size[0] && small.box.y + small.box.height <= small.size[1] && small.play.height >= 44,
  'in a small window the card fits, buttons still 44px',
  JSON.stringify({ window: small.size, card: [small.box.x, small.box.y, small.box.width, small.box.height].map(Math.round), play: Math.round(small.play.height), styles: small.styles.links }),
)
await sleep(500)
await pip.screenshot({ path: `${SHOTS}/pip-end-small.png` })
await pip.setViewportSize({ width: 1280, height: 720 })
await sleep(600)
const big = await cardBox()
check(big.box.width > small.box.width + 150, 'made bigger, the window grows the card with it',
  JSON.stringify({ small: Math.round(small.box.width), big: Math.round(big.box.width) }))
await pip.screenshot({ path: `${SHOTS}/pip-end-big.png` })
await pip.setViewportSize({ width: 600, height: 338 })

check(await until(() => page.url().endsWith(`/watch/${ANIME}/12`), 25_000), 'auto next moves on to episode 12')
check(!pip.isClosed(), 'with the floating window still open')
check(await playingIn(pip), 'and episode 12 plays in it')

await runOut()
const rate = pip.getByRole('dialog', { name: /^How was / })
check(await until(() => rate.isVisible(), 20_000), 'at the last episode, the score question shows in the floating window')
check(!(await page.getByRole('dialog', { name: /^How was / }).isVisible().catch(() => false)), 'not in the tab left behind')
const fit = await pip.evaluate(() => {
  const stars = document.querySelector('[role="slider"][aria-label="Your score"]')?.getBoundingClientRect()
  const done = Array.from(document.querySelectorAll('button')).find((b) => /^(Not now|Done)$/.test(b.textContent ?? ''))?.getBoundingClientRect()
  return { window: [innerWidth, innerHeight], stars: stars && [stars.x, stars.right, stars.bottom].map(Math.round), done: done && Math.round(done.bottom) }
})
check(!!fit.stars && fit.stars[0] >= 0 && fit.stars[1] <= fit.window[0] && fit.stars[2] <= fit.window[1], 'its stars fit the window', JSON.stringify(fit))
await pip.screenshot({ path: `${SHOTS}/pip-end-score.png` })
await rate.getByRole('button', { name: 'Not now' }).click()
check(await until(async () => !(await rate.isVisible())), 'Not now closes it there')

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures ? `\n${failures} failed` : '\nall passed')
process.exit(failures ? 1 : 0)
