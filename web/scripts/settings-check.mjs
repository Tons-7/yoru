import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const SHOTS = process.env.SHOTS ?? '.'
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const until = async (fn, ms = 8000) => {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(150)) if (await fn().catch(() => false)) return true
  return false
}
const prefs = async () => (await (await fetch(`${BASE}/api/prefs`)).json()).effective ?? {}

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

const browser = await chromium.launch()
const page = await browser.newPage({ viewport: { width: 1280, height: 900 } })
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))
const visible = (text) => page.getByText(text, { exact: true }).first().isVisible()

await page.goto(`${BASE}/settings`, { waitUntil: 'domcontentloaded' })
const tabs = page.getByRole('navigation', { name: 'Settings sections' }).getByRole('group').getByRole('button')
await tabs.first().waitFor({ timeout: 15_000 })
const names = await tabs.allInnerTexts()
check(names.join('|') ===
  'Playback|Language and display|Sound and picture|Accounts|Library|Notifications|Downloads|Storage|Phones and TVs|This computer|About',
  'eleven tabs, in order', names.join(' | '))
check(await until(() => visible('Auto next episode')), 'Playback opens first, with the automatic options')
check(!(await visible('Download ahead while watching')), 'download ahead is not under Playback')
check(!(await visible('Show names in')) && !(await visible('Open Yoru')), 'nor language or how Yoru runs')

const rowOf = (label) => page.locator('[data-row]', { has: page.getByText(label, { exact: true }) })
const leftOf = (label) => rowOf(label).locator('p').first().evaluate((p) => Math.round(p.getBoundingClientRect().left))
const lineUnder = (label) => rowOf(label).evaluate((row) => parseFloat(getComputedStyle(row).borderBottomWidth))
check((await leftOf('Ask if still watching')) === (await leftOf('Auto next episode')), 'a setting that depends on another starts where it does')
check((await lineUnder('Auto next episode')) === 0 && (await lineUnder('Auto play')) > 0 && (await lineUnder('Ask if still watching')) > 0,
  'with no line between the two')

const section = (title) => page.locator('section', { has: page.getByRole('heading', { name: title, exact: true }) })
check(await section('Casting').getByText('Draw subtitles into the picture', { exact: true }).isVisible(),
  'Casting holds its subtitles choice')
check(await section('Casting').getByText(/Cast button in the player's bar/).isVisible(), 'and says where casting starts')
await page.screenshot({ path: `${SHOTS}/settings-playback.png`, fullPage: true })
await page.getByRole('navigation', { name: 'Settings sections' }).getByRole('button', { name: 'This computer' }).click()
check(await until(() => section('This computer').getByText('Open Yoru', { exact: true }).isVisible()),
  'This computer holds how Yoru opens')
if (process.platform === 'win32') {
  check(await section('This computer').getByText('When the window closes', { exact: true }).isVisible(), 'and what closing it does')
}
check(await section('This computer').getByText('Stay awake while downloading', { exact: true }).isVisible(), 'and staying awake')
await page.getByRole('navigation', { name: 'Settings sections' }).getByRole('button', { name: 'Language and display' }).click()
check(await until(() => visible('Show names in')) && (await visible('Hide spoilers')), 'Language and display holds titles and spoilers')

const stacked = page.locator('[data-row]', { has: page.getByText('Subtitle languages', { exact: true }) })
const gap = await stacked.evaluate((row) =>
  Math.round(row.lastElementChild.getBoundingClientRect().top - row.firstElementChild.lastElementChild.getBoundingClientRect().bottom))
check(gap >= 0 && gap <= 16, 'a stacked row keeps its control under its words', `${gap}px apart`)
await stacked.screenshot({ path: `${SHOTS}/settings-stacked-row.png` })

await page.goto(`${BASE}/settings?tab=Quality`, { waitUntil: 'domcontentloaded' })
check(await until(() => page.locator('nav[aria-label="Settings sections"] button[aria-current="page"]', { hasText: 'Downloads' }).isVisible()), 'an old Quality link opens Downloads')
check(await until(() => visible('Download ahead while watching')) && (await visible('Download queue while watching')),
  'both download-while-watching choices sit together there')

const quality = page.getByRole('combobox', { name: 'Preferred quality' })
check(await until(() => quality.isVisible()), 'Downloads offers a preferred quality')
await quality.click()
await page.getByRole('option', { name: 'Up to 720p', exact: true }).click()
check(await until(async () => (await prefs())['quality.prefer'] === '720p'), 'up to 720p is saved')
check(await until(() => page.getByText(/a bigger one only when nothing smaller exists/).isVisible()), 'and says what it means')
await quality.click()
await page.getByRole('option', { name: 'Best available', exact: true }).click()
check(await until(async () => (await prefs())['quality.prefer'] === 'best'), 'best available is saved back')
await page.screenshot({ path: `${SHOTS}/settings-downloads.png` })

const search = page.getByRole('searchbox', { name: 'Search settings' })
await search.fill('speed')
check(await until(() => visible('Download speed limit')), '"speed" finds the speed limit')
check(await visible('Show speeds in'), 'and the speed units')
check(!(await visible('Budget')) && !(await visible('Auto next episode')), 'and nothing unrelated')
check(await page.getByRole('button', { name: /^Downloads ›$/ }).isVisible(), 'under the tab they live in')
check(!(await page.getByRole('button', { name: /^Storage ›$/ }).isVisible()), 'a tab with no match drops out')
await page.screenshot({ path: `${SHOTS}/settings-search.png` })
await search.fill('vpn')
check(await until(() => visible('Network for torrents')), '"vpn" finds the network for torrents, by a keyword')
await search.fill('chromecast')
check(await until(() => visible('Draw subtitles into the picture')), '"chromecast" finds the Casting section')
await search.fill('tray')
check(process.platform !== 'win32' || (await until(() => visible('When the window closes'))), '"tray" finds what closing the window does')
await search.fill('sound')
const soundRows = ['Voice boost', 'Night mode', 'Headphones', 'Mono', 'Volume boost']
check(await until(async () => (await Promise.all(soundRows.map(visible))).every(Boolean)), '"sound" shows the whole Sound section')
await search.fill('zzzz no such thing')
check(await until(() => page.getByText(/No setting matches/).isVisible()), 'no match says so')
await page.getByRole('main').getByRole('button', { name: 'Clear search' }).last().click()
check(await until(async () => (await search.inputValue()) === '' && (await tabs.first().isVisible())), 'Clear search brings the tabs back')
const x = search.locator('xpath=..').getByRole('button', { name: 'Clear search' })
check((await x.count()) === 0, 'an empty search box shows no X')
await search.fill('speed')
check(await until(() => x.isVisible()), 'typing shows an X in the box')
await x.click()
check(await until(async () => (await search.inputValue()) === '' && (await tabs.first().isVisible())), 'the X empties it and brings the tabs back')
check(await search.evaluate((el) => el === document.activeElement), 'with the cursor still in the box')
await search.fill('speed')
await search.press('Escape')
check(await until(async () => (await search.inputValue()) === ''), 'Escape empties it too')

await search.fill('speed')
await page.getByRole('button', { name: /^Downloads ›$/ }).click()
check(await until(async () => new URL(page.url()).searchParams.get('tab') === 'Downloads' && !new URL(page.url()).searchParams.get('q')),
  'a result heading opens its tab', page.url())

await page.goto(`${BASE}/settings?q=download%20queue`, { waitUntil: 'domcontentloaded' })
check(await until(() => visible('Download queue while watching')), 'a ?q= link opens on the setting it names')
check(!(await visible('Download ahead while watching')), 'and only that one')

await search.press('Escape')
check(await until(async () => !new URL(page.url()).searchParams.get('q')), 'Escape clears the search')

await page.setViewportSize({ width: 390, height: 844 })
await page.goto(`${BASE}/settings`, { waitUntil: 'domcontentloaded' })
const sections = page.getByRole('navigation', { name: 'Settings sections' })
check(await until(() => sections.getByRole('link', { name: /^Downloads/ }).isVisible()), 'a phone gets the tabs as a menu')
await page.goto(`${BASE}/settings?tab=Downloads`, { waitUntil: 'domcontentloaded' })
check(await until(() => visible('Preferred quality')), 'open on the tab the link names')
const over = () => page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)
check((await over()) <= 0, 'no sideways scroll on a phone', `${await over()}px over`)
await page.screenshot({ path: `${SHOTS}/settings-phone.png`, fullPage: true })
await page.goto(`${BASE}/settings`, { waitUntil: 'domcontentloaded' })
await search.fill('budget')
check(await until(() => visible('Budget')), 'searching works on a phone too')
check((await over()) <= 0, 'and its results fit the width', `${await over()}px over`)
await page.screenshot({ path: `${SHOTS}/settings-phone-search.png` })

const phone = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })
const onPhone = await phone.newPage()
await onPhone.goto(`${BASE}/settings?tab=Sound`, { waitUntil: 'domcontentloaded' })
check(await until(() => onPhone.getByText("For computers. To use it on this phone, open Sharper picture in the player's menu.").isVisible()),
  'on a phone, Anime4K says it is for computers')
check(await onPhone.getByText("For computers. To use it on this phone, open Smooth motion in the player's menu.").isVisible(),
  'and so does Smooth motion')
await phone.close()

await page.setViewportSize({ width: 1280, height: 900 })
await page.goto(`${BASE}/settings?tab=Storage`, { waitUntil: 'domcontentloaded' })
const cleared = page.waitForRequest((r) => r.url().includes('/api/downloads/clear?scope=completed'))
check(await until(() => page.getByText(/ kept · .+ not kept$/).isVisible()), 'space in use is split as Downloads splits it')
await page.getByRole('button', { name: 'Clear episodes not kept' }).click()
check(await page.getByText("Kept episodes, and what's playing or downloading, stay").isVisible(),
  'Clear episodes not kept asks first, saying what stays')
await page.getByRole('button', { name: 'Clear episodes not kept' }).click()
await cleared
check(await until(() => page.getByText(/^Nothing to clear: /).first().isVisible()), 'and says what it cleared')
const hint = page.locator('[data-row]', { hasText: 'In use' }).locator('p').nth(1)
await hint.evaluate((el) => {
  window.__hints = []
  new MutationObserver(() => window.__hints.push(el.textContent)).observe(el, { childList: true, characterData: true, subtree: true })
})
const again = page.waitForResponse((r) => r.url().includes('/api/downloads/clear'))
await page.getByRole('button', { name: 'Clear episodes not kept' }).click()
await page.getByRole('button', { name: 'Clear episodes not kept' }).click()
await again
await sleep(500)
const seen = await page.evaluate(() => window.__hints)
check(seen.every((t) => t.startsWith('Nothing to clear: ')), 'pressed again, it never blinks back', JSON.stringify(seen))

const customValue = async (tab, row, typed, bad) => {
  await page.goto(`${BASE}/settings?tab=${tab}`, { waitUntil: 'domcontentloaded' })
  const menu = page.getByRole('combobox', { name: row })
  await menu.waitFor({ timeout: 10_000 })
  await menu.click()
  await page.getByRole('option', { name: 'Custom…' }).click()
  const field = page.getByRole('textbox', { name: /^Custom value in / })
  await field.fill(bad)
  const refused = await page.getByRole('button', { name: 'Save' }).isDisabled()
  await field.fill(typed)
  await page.getByRole('button', { name: 'Save' }).click()
  return { refused, menu }
}
{
  const { refused, menu } = await customValue('Storage', 'Budget', '30', '0.5')
  check(refused, 'a budget under 1 GB cannot be saved')
  check(await until(async () => (await prefs())['cache.budget_bytes'] === String(30 * 1024 ** 3)), 'a custom 30 GB budget is saved')
  check(await until(async () => (await menu.innerText()).includes('30 GB')), 'and the menu shows it')
  await page.screenshot({ path: `${SHOTS}/settings-custom-budget.png` })

  const budget = async () => Number((await prefs())['cache.budget_bytes']) / 1024 ** 3
  const asked = []
  await page.route('**/api/cache/over?*', (route) => {
    asked.push(new URL(route.request().url()).searchParams.get('budget'))
    return route.fulfill({ json: { episodes: 3, bytes: 4 * 1024 ** 3 } })
  })
  const smaller = async () => {
    await menu.click()
    await page.getByRole('option', { name: '20 GB' }).click()
  }
  const ask = page.getByRole('group', { name: 'Smaller budget' })
  await smaller()
  check(await until(() => ask.getByText('Staying under 20.0 GB deletes 3 episodes (4.0 GB).').isVisible()), 'a smaller budget says what it deletes', await ask.innerText().catch(() => ''))
  check(asked.join() === String(20 * 1024 ** 3) && (await budget()) === 30, 'and nothing is saved yet', `${asked} / ${await budget()}`)
  await page.screenshot({ path: `${SHOTS}/settings-smaller-budget.png` })
  await ask.getByRole('button', { name: 'Cancel' }).click()
  check(await until(() => ask.isHidden()) && (await budget()) === 30, 'Cancel keeps the old budget', String(await budget()))
  await smaller()
  await ask.getByRole('button', { name: 'Delete 3 episodes' }).click()
  check(await until(async () => (await budget()) === 20), 'agreeing saves the smaller one', String(await budget()))
  await menu.click()
  await page.getByRole('option', { name: '40 GB' }).click()
  check(await until(async () => (await budget()) === 40) && asked.length === 2, 'a bigger one is saved without asking', String(asked.length))
  await page.unroute('**/api/cache/over?*')
}
{
  const unit = (await prefs())['display.speed']
  await fetch(`${BASE}/api/prefs`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ key: 'display.speed', value: 'mbps' }) })
  const { refused } = await customValue('Downloads', 'Download speed limit', '25', '0.2')
  check(refused, 'a speed limit under 1 Mbps cannot be saved')
  check(await until(async () => (await prefs())['downloads.limit_bytes'] === '3125000'), 'a custom 25 Mbps limit is saved')
  await fetch(`${BASE}/api/prefs`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ key: 'downloads.limit_bytes', value: '0' }) })
  await fetch(`${BASE}/api/prefs`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ key: 'display.speed', value: unit }) })
}

await page.route('**/api/corpus', (route) => route.fulfill({ json: { anime: 1, newData: { seadex: Date.UTC(2026, 3, 18, 12) / 1000 } } }))
await page.goto(`${BASE}/settings?tab=About`, { waitUntil: 'domcontentloaded' })
const seadexDay = new Date(Date.UTC(2026, 3, 18, 12)).toLocaleDateString('en-US', { year: 'numeric', month: 'short', day: 'numeric' })
check(await until(() => rowOf('SeaDex').getByText(`Last new data: ${seadexDay}`).isVisible()), 'a source says when it last had new data')
check(await rowOf('TRaSH Guides').getByText('Last new data: not known yet').isVisible(), 'and says when that is not known yet')
await page.unroute('**/api/corpus')

let passwordFields = 0
let secrets = 0
let masked = 0
for (const tab of ['Playback', 'Language', 'Sound', 'Accounts', 'Library', 'Notifications', 'Downloads', 'Storage', 'Devices', 'Computer', 'About', 'New']) {
  await page.goto(`${BASE}/settings?tab=${tab}`, { waitUntil: 'domcontentloaded' })
  await sleep(700)
  passwordFields += await page.locator('input[type="password"]').count()
  const [all, hidden] = await page.locator('input[data-secret]').evaluateAll((els) => [els.length, els.filter((el) => getComputedStyle(el).webkitTextSecurity === 'disc').length])
  secrets += all
  masked += hidden
}
check(passwordFields === 0, 'no Settings tab has a password-type field for a password manager to fill', `${passwordFields} found`)
const box = page.getByRole('searchbox', { name: 'Search settings' })
check((await box.getAttribute('autocomplete')) === 'off' && (await box.inputValue()) === '', 'and the Settings search box takes no saved entries', await box.inputValue())
check(secrets > 0 && masked === secrets, 'every field for a secret shows dots', `${masked} of ${secrets}`)

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures ? `\n${failures} FAILED` : '\nall passed')
process.exit(failures ? 1 : 0)
