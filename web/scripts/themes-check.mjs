import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const SHOTS = process.env.THEME_SHOTS
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const until = async (fn, ms = 8000) => {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(100)) if (await Promise.resolve().then(fn).catch(() => false)) return true
  return false
}
const pref = async (key) => (await (await fetch(`${BASE}/api/prefs`)).json()).effective?.[key]
const setPref = (key, value) =>
  fetch(`${BASE}/api/prefs`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ key, value }) })

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}

const THEMES = [
  ['blurple', 'Blurple'], ['violet', 'Violet'], ['moon', 'Moon'], ['sakura', 'Sakura'], ['tide', 'Tide'], ['mono', 'Black and white'],
]

const browser = await chromium.launch()
const context = await browser.newContext({ viewport: { width: 1280, height: 900 } })
const page = await context.newPage()
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))

const look = () =>
  page.evaluate(() => {
    const c = document.createElement('canvas').getContext('2d', { willReadFrequently: true })
    const read = (v) => {
      c.clearRect(0, 0, 1, 1)
      c.fillStyle = v
      c.fillRect(0, 0, 1, 1)
      return [...c.getImageData(0, 0, 1, 1).data].slice(0, 3)
    }
    const lum = (rgb) => {
      const [r, g, b] = rgb.map((v) => ((v /= 255) <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4))
      return 0.2126 * r + 0.7152 * g + 0.0722 * b
    }
    const ratio = (a, b) => {
      const [x, y] = [lum(a), lum(b)].sort((m, n) => n - m)
      return Math.round(((x + 0.05) / (y + 0.05)) * 100) / 100
    }
    const root = document.documentElement
    const at = (k) => read(getComputedStyle(root).getPropertyValue(k).trim())
    return {
      theme: root.dataset.theme,
      black: root.hasAttribute('data-black'),
      page: read(getComputedStyle(document.body).backgroundColor).join(','),
      bar: document.querySelector('meta[name="theme-color"]').content,
      accent: at('--color-accent-500').join(','),
      button: ratio(at('--color-on-accent'), at('--color-accent-500')),
      hover: ratio(at('--color-on-accent'), at('--color-accent-600')),
      link: ratio(at('--color-accent-300'), at('--color-base-900')),
      mark: ratio(at('--color-accent-400'), at('--color-base-900')),
      muted: ratio(at('--color-base-400'), at('--color-base-900')),
    }
  })

await page.goto(`${BASE}/settings?tab=Language`, { waitUntil: 'domcontentloaded' })
const group = page.getByRole('radiogroup', { name: 'Theme' })
await group.waitFor({ timeout: 20_000 })
check((await look()).theme === 'blurple', 'Yoru starts in blurple')
check((await group.getByRole('radio').count()) === THEMES.length, 'every theme is offered')
check(await group.getByRole('radio', { name: 'Blurple' }).isChecked(), 'and the one in use is marked')

const accents = new Set()
for (const [id, name] of THEMES) {
  await group.getByText(name, { exact: true }).click()
  check(await until(async () => (await look()).theme === id), `${name} applies at once`)
  const l = await look()
  accents.add(l.accent)
  check(l.button >= 4.5 && l.hover >= 4.5 && l.link >= 4.5 && l.muted >= 4.5 && l.mark >= 3,
    `${name} is readable`, `button ${l.button}, hover ${l.hover}, link ${l.link}, muted ${l.muted}, mark ${l.mark}`)
  check(await until(async () => (await pref('display.theme')) === id), `${name} is saved`)
  if (SHOTS) {
    await page.screenshot({ path: `${SHOTS}/theme-${id}-language.png` })
    for (const [path, shot] of [['/settings?tab=Playback', 'playback'], ['/schedule', 'schedule'], ['/you', 'you']]) {
      await page.goto(`${BASE}${path}`, { waitUntil: 'domcontentloaded' })
      await sleep(2500)
      await page.screenshot({ path: `${SHOTS}/theme-${id}-${shot}.png` })
    }
    await page.goto(`${BASE}/settings?tab=Language`, { waitUntil: 'domcontentloaded' })
    await group.waitFor({ timeout: 20_000 })
  }
}
check(accents.size === THEMES.length, 'no two themes share a colour')

const black = page.getByRole('switch', { name: 'Pure black background' })
check((await black.isDisabled()) && (await black.getAttribute('aria-checked')) === 'true', 'black and white is always pure black')
const knob = await page.goto(`${BASE}/settings?tab=Playback`, { waitUntil: 'domcontentloaded' }).then(async () => {
  const s = page.getByRole('switch', { name: 'Auto next episode' })
  await s.waitFor({ timeout: 20_000 })
  if ((await s.getAttribute('aria-checked')) !== 'true') await s.click()
  const colours = () => s.evaluate((b) => [getComputedStyle(b).backgroundColor, getComputedStyle(b.firstElementChild).backgroundColor].join(' '))
  await until(async () => (await colours()) === 'rgb(255, 255, 255) rgb(0, 0, 0)', 3000)
  return colours()
})
check(knob === 'rgb(255, 255, 255) rgb(0, 0, 0)', 'its switches show their knob', knob)
await setPref('playback.autonext', 'false')

await page.goto(`${BASE}/settings?tab=Language`, { waitUntil: 'domcontentloaded' })
await group.waitFor({ timeout: 20_000 })
await group.getByText('Moon', { exact: true }).click()
await until(async () => (await look()).theme === 'moon')
check((await look()).page === '8,11,18' && (await look()).bar === '#080b12', 'a theme colours the page and the browser bar', JSON.stringify(await look()))
await black.click()
check(await until(async () => (await look()).page === '0,0,0'), 'pure black turns the page black')
check((await look()).accent !== '255,255,255', 'and keeps the theme colour')
check(await until(async () => (await pref('display.black')) === 'true'), 'and is saved')

await context.route('**/api/prefs*', (route) => route.abort())
await page.goto(`${BASE}/settings?tab=Language`, { waitUntil: 'domcontentloaded' })
check(await until(async () => (await look()).theme === 'moon' && (await look()).black), 'the theme is there before Yoru answers')
await page.goto(`${BASE}/offline.html`, { waitUntil: 'domcontentloaded' })
const away = await page.evaluate(() => [getComputedStyle(document.body).backgroundColor, getComputedStyle(document.querySelector('button')).backgroundColor].join(' '))
check(away === 'rgb(0, 0, 0) rgb(44, 111, 220)', 'and on the out-of-reach page', away)
await context.unroute('**/api/prefs*')

const bad = await setPref('display.theme', 'neon')
check(bad.status === 400, 'an unknown theme is refused', String(bad.status))
const other = await browser.newContext()
const fresh = await other.newPage()
await fresh.goto(BASE, { waitUntil: 'domcontentloaded' })
check(await until(() => fresh.evaluate(() => document.documentElement.dataset.theme === 'moon'), 15_000), 'another device gets the theme')
await other.close()
await setPref('display.theme', '')
await setPref('display.black', '')

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures ? `\n${failures} FAILED` : '\nall passed')
process.exit(failures ? 1 : 0)
