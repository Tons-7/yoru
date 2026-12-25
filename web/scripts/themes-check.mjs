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
const listen = (on, name) => on.on('pageerror', (e) => errors.push(`${name}: ${e.message.slice(0, 200)}`))
listen(page, 'desktop')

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
    const ground = read(getComputedStyle(document.body).backgroundColor)
    return {
      theme: root.dataset.theme,
      black: root.hasAttribute('data-black'),
      page: ground.join(','),
      tint: Math.max(...ground) - Math.min(...ground),
      fill: ratio(at('--color-accent-500'), ground),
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
check((await group.getByRole('radio').count()) === THEMES.length + 1, 'every theme and a custom colour are offered')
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

await group.getByText('Custom colour', { exact: true }).click()
check(await until(async () => (await look()).theme === 'custom'), 'custom applies at once')
const picker = page.getByRole('dialog', { name: 'Custom colour' })
check(await until(() => picker.isVisible()), 'tapping Custom colour opens the picker')
await sleep(400)
const fit = await picker.evaluate((el) => ({ top: el.getBoundingClientRect().top, bottom: el.getBoundingClientRect().bottom, scroll: el.scrollHeight - el.clientHeight }))
check(fit.top >= 0 && fit.bottom <= 900 && fit.scroll <= 1, 'the picker fits on screen without scrolling', JSON.stringify(fit))
check((await picker.getByLabel('G', { exact: true }).count()) === 0, 'no R, G, B boxes')
check(await until(async () => (await pref('display.accent')) === '#ffffff'), 'it starts from the theme in use', await pref('display.accent'))
const hexField = page.getByLabel('Hex', { exact: true })
await hexField.fill('#E91E63')
check(await until(async () => (await look()).accent === '233,30,99'), 'typing a hex colour paints it')
check(await until(async () => (await pref('display.accent')) === '#e91e63'), 'and saves it')
await picker.getByRole('button', { name: 'Teal' }).click()
check(await until(async () => (await look()).accent === '18,165,148'), 'a ready-made colour paints it')
check(await until(async () => (await pref('display.accent')) === '#12a594', 1500), 'and saves it at once', await pref('display.accent'))
const shade = page.getByRole('slider', { name: 'Shade' })
const box = await shade.boundingBox()
await page.mouse.move(box.x + box.width * 0.2, box.y + box.height * 0.2)
await page.mouse.down()
await page.mouse.move(box.x + box.width * 0.9, box.y + box.height * 0.1, { steps: 5 })
await page.mouse.up()
const dragged = (await look()).accent
check(dragged !== '18,165,148', 'dragging the shade paints it', dragged)
const hue = page.getByRole('slider', { name: 'Hue' })
await hue.focus()
for (let i = 0; i < 3; i++) await page.keyboard.press('Shift+ArrowRight')
check(await until(async () => (await look()).accent !== dragged), 'the hue answers the keyboard')
for (const [hex, label] of [['#ffff00', 'yellow'], ['#000080', 'navy'], ['#7f7f7f', 'grey'], ['#00ff00', 'green'], ['#0a0a0a', 'near black'], ['#ffffff', 'white']]) {
  await hexField.fill(hex)
  await hexField.blur()
  await until(async () => (await pref('display.accent')) === hex)
  await sleep(300)
  const l = await look()
  check(l.button >= 4.5 && l.hover >= 4.5 && l.link >= 4.5 && l.muted >= 4.5 && l.mark >= 3 && l.fill >= 3,
    `a custom ${label} is readable`, `button ${l.button}, hover ${l.hover}, link ${l.link}, muted ${l.muted}, mark ${l.mark}, fill ${l.fill}`)
}
await hexField.fill('#0a0a0a')
await hexField.blur()
await until(async () => (await pref('display.accent')) === '#0a0a0a')
await picker.getByRole('button', { name: 'Done' }).click()
check(await until(async () => !(await picker.isVisible())), 'Done closes the picker')
const blackSwitch = page.getByRole('switch', { name: 'Pure black background' })
let sends = 0
let answers = 0
await page.route('**/api/prefs', async (route) => {
  if (route.request().method() !== 'POST') return route.continue()
  if (sends++ === 0) await sleep(1500)
  await route.fulfill({ response: await route.fetch() })
  answers++
})
await blackSwitch.click()
check(await until(async () => (await look()).page === '0,0,0'), 'pure black can join a custom colour')
const onBlack = await look()
check(onBlack.fill >= 3, 'a near-black colour still shows on pure black', `fill ${onBlack.fill}`)
await blackSwitch.click()
await until(async () => (await look()).page !== '0,0,0')
await until(() => answers === 2)
await sleep(500)
check(answers === 2 && (await pref('display.black')) !== 'true' && (await look()).page !== '0,0,0',
  'switched on and off again at once, the last choice is the one kept', `${answers} saved, ${await pref('display.black')}, page ${(await look()).page}`)
await page.unroute('**/api/prefs')
await group.getByRole('button', { name: /Change/ }).click()
check(await until(() => picker.isVisible()), 'Change opens the picker again')
await hexField.fill('#e91e63')
await hexField.blur()
check(await until(async () => (await pref('display.accent')) === '#e91e63'), 'the last colour is saved')
await sleep(300)
const warmPage = await look()
check(warmPage.tint <= 4 && warmPage.page !== '0,0,0', 'a warm colour keeps the page nearly neutral', `page ${warmPage.page}`)
if (SHOTS) await page.screenshot({ path: `${SHOTS}/theme-custom-picker.png` })
await page.keyboard.press('Escape')
check(await until(async () => !(await picker.isVisible())), 'Escape closes the picker')
if (SHOTS) await page.screenshot({ path: `${SHOTS}/theme-custom-language.png` })
const phone = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })
const small = await phone.newPage()
listen(small, 'phone')
await small.goto(`${BASE}/settings?tab=Language`, { waitUntil: 'domcontentloaded' })
await small.getByRole('button', { name: /Change/ }).click()
const sheet = small.getByRole('dialog', { name: 'Custom colour' })
check(await until(() => sheet.isVisible()), 'on a phone the picker slides up from the bottom')
await sleep(500)
const sheetBox = await sheet.boundingBox()
check(!!sheetBox && sheetBox.y + sheetBox.height >= 843 && sheetBox.width >= 389, 'as a full-width sheet', JSON.stringify(sheetBox))
check((await small.evaluate(() => document.documentElement.scrollWidth)) <= 390, 'nothing widens the phone page')
if (SHOTS) await small.screenshot({ path: `${SHOTS}/theme-custom-phone.png` })
await phone.close()

const SIZES = [
  ['small phone', { width: 320, height: 568 }, true],
  ['phone on its side', { width: 844, height: 390 }, true],
  ['tablet', { width: 768, height: 1024 }, true],
  ['short laptop', { width: 1366, height: 650 }, false],
  ['desktop', { width: 1920, height: 1080 }, false],
  ['big screen', { width: 2560, height: 1440 }, false],
]
for (const [name, viewport, touch] of SIZES) {
  const ctx = await browser.newContext({ viewport, hasTouch: touch, isMobile: touch })
  const p = await ctx.newPage()
  listen(p, name)
  await p.goto(`${BASE}/settings?tab=Language`, { waitUntil: 'domcontentloaded' })
  const change = p.getByRole('button', { name: /Change/ })
  await change.waitFor({ timeout: 20_000 })
  const tile = await change.evaluate((b) => {
    const words = b.parentElement.querySelector('label span:last-of-type')
    const a = words.getBoundingClientRect()
    const c = b.getBoundingClientRect()
    return { clipped: words.scrollWidth > words.clientWidth + 1, overlap: a.right > c.left + 1 }
  })
  check(!tile.clipped && !tile.overlap, `${name}: the Custom colour tile reads in full`, JSON.stringify(tile))
  await change.click()
  const dialog = p.getByRole('dialog', { name: 'Custom colour' })
  await until(() => dialog.isVisible())
  await sleep(500)
  const fit = await dialog.evaluate((d) => {
    const inside = (el) => {
      const r = el.getBoundingClientRect()
      return r.left >= -0.5 && r.top >= -0.5 && r.right <= innerWidth + 0.5 && r.bottom <= innerHeight + 0.5
    }
    const done = [...d.querySelectorAll('button')].find((b) => b.textContent.trim() === 'Done')
    const swatches = [...d.querySelectorAll('[aria-label="Ready-made colours"] button')].map((b) => b.getBoundingClientRect())
    const apart = swatches.every((a, i) => swatches.every((b, j) => i === j || a.right <= b.left + 0.5 || b.right <= a.left + 0.5 || a.bottom <= b.top + 0.5 || b.bottom <= a.top + 0.5))
    return {
      panel: inside(d),
      done: !!done && inside(done),
      apart,
      big: swatches.every((r) => r.width >= 43.5 && r.height >= 43.5),
      wide: document.documentElement.scrollWidth <= innerWidth,
    }
  })
  check(fit.panel && fit.done, `${name}: the picker and its Done button are on screen`, JSON.stringify(fit))
  check(fit.apart && fit.big, `${name}: the ready-made colours are full-size and apart`, JSON.stringify(fit))
  check(fit.wide, `${name}: nothing scrolls sideways`)
  if (SHOTS) await p.screenshot({ path: `${SHOTS}/theme-custom-${name.replaceAll(' ', '-')}.png` })
  await ctx.close()
}
await page.reload({ waitUntil: 'domcontentloaded' })
await group.waitFor({ timeout: 20_000 })
check(await until(async () => (await look()).accent === '233,30,99'), 'the custom colour comes back after a reload')
check((await setPref('display.accent', 'red')).status === 400, 'a colour that is not hex is refused')
await page.goto(`${BASE}/offline.html`, { waitUntil: 'domcontentloaded' })
const awayCustom = await page.evaluate(() => getComputedStyle(document.querySelector('button')).backgroundColor)
check(awayCustom === 'rgb(233, 30, 99)', 'the out-of-reach page has the custom colour', awayCustom)
await page.goto(`${BASE}/settings?tab=Language`, { waitUntil: 'domcontentloaded' })
await group.waitFor({ timeout: 20_000 })
await group.getByText('Blurple', { exact: true }).click()
check(await until(async () => (await look()).accent === '88,101,242'), 'leaving custom brings the theme back')
await group.getByText('Black and white', { exact: true }).click()
await until(async () => (await look()).theme === 'mono')
check(await until(async () => (await pref('display.theme')) === 'mono'), 'and two quick picks keep the last one', await pref('display.theme'))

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
listen(fresh, 'second device')
await fresh.goto(BASE, { waitUntil: 'domcontentloaded' })
check(await until(() => fresh.evaluate(() => document.documentElement.dataset.theme === 'moon'), 15_000), 'another device gets the theme')
await other.close()
await setPref('display.theme', '')
await setPref('display.black', '')
await setPref('display.accent', '')

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures ? `\n${failures} FAILED` : '\nall passed')
process.exit(failures ? 1 : 0)
