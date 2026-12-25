import { readFileSync } from 'node:fs'
import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const until = async (fn, ms = 10_000) => {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(200)) if (await fn().catch(() => false)) return true
  return false
}
const prefs = async () => (await (await fetch(`${BASE}/api/prefs`)).json()).effective ?? {}
const alive = () => fetch(`${BASE}/api/health`).then((r) => r.ok, () => false)

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}

const browser = await chromium.launch()
const context = await browser.newContext({
  viewport: { width: 1280, height: 900 },
  acceptDownloads: true,
  permissions: ['clipboard-read', 'clipboard-write'],
})
const page = await context.newPage()
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))

await page.goto(`${BASE}/settings?tab=About`, { waitUntil: 'domcontentloaded' })
const save = page.getByRole('link', { name: 'Save log' })
check(await until(() => save.isVisible(), 20_000), 'About offers the log')
check(await page.getByRole('button', { name: 'Show in folder' }).isVisible(), 'and shows it in its folder')
const [download] = await Promise.all([page.waitForEvent('download'), save.click()])
const saved = readFileSync(await download.path(), 'utf8')
check(/^yoru-log-.+\.txt$/.test(download.suggestedFilename()), 'Save log names a text file', download.suggestedFilename())
check(saved.includes('==== This run') && saved.includes('msg='), 'holding this run\'s log', saved.slice(0, 120))
await page.getByRole('button', { name: 'Copy log' }).click()
check(await until(() => page.getByRole('button', { name: 'Copied' }).isVisible()), 'Copy log copies it')
const clip = await page.evaluate(() => navigator.clipboard.readText()).catch(() => '')
check(clip.includes('==== This run'), 'the log is on the clipboard', clip.slice(0, 80))

await page.goto(`${BASE}/settings?tab=Computer`, { waitUntil: 'domcontentloaded' })
const closing = page.locator('[data-row]', { has: page.getByText('When the window closes', { exact: true }) })
const closes = async (tray) => {
  check(await until(() => closing.isVisible(), 15_000), 'This computer says what closing the window does')
  check(await until(() => closing.getByText(/stop (with it|when you quit)/).isVisible(), 5000), 'by default Yoru exits with it')
  await closing.getByRole('combobox').click()
  await page.getByRole('option', { name: tray ? 'Keep running in the tray' : 'Keep running', exact: true }).click()
  check(await until(async () => (await prefs())['window.on_close'] === 'tray'), 'keeping it running is saved')
  check(await until(() => closing.getByText(tray ? /tray icon, .*opens or exits Yoru/ : /Open Yoru again to get back to it/).isVisible()), 'and says where Yoru then is')
  await closing.getByRole('combobox').click()
  await page.getByRole('option', { name: 'Exit Yoru', exact: true }).click()
  check(await until(async () => (await prefs())['window.on_close'] === 'exit'), 'back to exiting')
}
await closes(process.platform === 'win32')
if (process.platform === 'win32') {
  await page.route('**/api/app/startup', async (route) => {
    const now = await (await route.fetch()).json()
    return route.fulfill({ json: { ...now, tray: false, startMenu: { on: false, other: 'C:/Other/yoru.exe' } } })
  })
  const menuAsks = []
  await page.route('**/api/app/start-menu', (route) => {
    menuAsks.push(route.request().postDataJSON().on)
    return route.fulfill({ json: { on: false, tray: false, startMenu: { on: true, other: '' } } })
  })
  await page.reload({ waitUntil: 'domcontentloaded' })
  const inMenu = page.locator('[data-row]', { has: page.getByText('Yoru in the Start menu', { exact: true }) })
  check(await until(() => inMenu.getByText(/Another copy of Yoru is there: .*Other/).isVisible(), 15_000), 'the Start menu switch is here too, naming the copy that is there')
  await inMenu.getByRole('switch').click()
  check(await until(() => inMenu.getByText('Open the Start menu and type Yoru.').isVisible()) && menuAsks.join() === 'true',
    'and turning it on says how to find this one', menuAsks.join())
}
check(await until(() => page.getByText('Start Yoru when I sign in, in the background', { exact: true }).isVisible(), 15_000),
  'where there is no tray, Yoru starts in the background')
await closes(false)
await page.unroute('**/api/app/startup')

const openMenu = () => page.getByRole('button', { name: 'Profile and settings' }).click()
const exitItem = page.getByRole('menuitem', { name: /^Exit Yoru/ })

await page.route('**/api/app/activity', (route) =>
  route.fulfill({ json: { watching: [{ device: 'Chrome on Android', title: 'Frieren', episode: 5 }] } }))
await page.goto(`${BASE}/`, { waitUntil: 'domcontentloaded' })
await openMenu()
check(await until(() => exitItem.isVisible()), 'the profile menu offers Exit Yoru')
check(await until(() => exitItem.getByText('Chrome on Android is watching').isVisible()), 'saying what runs, before a click')
await exitItem.click()
const dialog = page.getByRole('alertdialog', { name: 'Exit Yoru?' })
check(await until(() => dialog.isVisible()), 'something would stop, so it asks, in the middle of the screen')
check(await dialog.getByText('Chrome on Android is watching Frieren, episode 5').isVisible(), 'naming what stops')
check(await dialog.getByRole('button', { name: 'Cancel' }).evaluate((b) => b === document.activeElement),
  'with Cancel, the safe answer, focused')
check(await until(async () => Math.round((await dialog.boundingBox())?.width ?? 0) === 384), 'as wide as the other questions')
await page.screenshot({ path: `${process.env.SHOTS ?? '.'}/exit-dialog.png` })
await dialog.getByRole('button', { name: 'Cancel' }).click()
check(await until(async () => !(await dialog.isVisible())) && (await alive()), 'Cancel leaves Yoru running')

await page.unroute('**/api/app/activity')
await page.goto(`${BASE}/`, { waitUntil: 'domcontentloaded' })
await openMenu()
check(await until(() => exitItem.isVisible()), 'the menu again')
check(!(await exitItem.getByText(/watching|downloading/).isVisible()), 'with nothing running, nothing said')
await exitItem.click()
check(!(await dialog.isVisible()), 'and no question asked')
check(await until(() => page.getByText('Yoru is closed', { exact: true }).isVisible()), 'it says Yoru is closed')
check(await until(async () => !(await alive()), 20_000), 'and Yoru stops')

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures ? `\n${failures} FAILED` : '\nall passed')
process.exit(failures ? 1 : 0)
