import { chromium } from 'playwright'
import { prepareLocalEpisode } from './harness-lib.mjs'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const ANIME = Number(process.env.YORU_ANIME ?? 127230)
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}

check(await prepareLocalEpisode({ base: BASE, lib: process.env.YORU_LIB, anime: ANIME }), 'test episode ready')

const browser = await chromium.launch()
const page = await browser.newPage({ viewport: { width: 412, height: 700 }, isMobile: true, hasTouch: true })
await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
await page.locator('video').first().waitFor({ timeout: 30_000 })
await page.evaluate(() => document.querySelector('video')?.pause())
await page.getByRole('region', { name: 'Video player' }).getByRole('button', { name: /^More/ }).click()
await page.getByRole('menuitem', { name: /^Sharper picture/ }).click()
const dialog = page.getByRole('dialog', { name: 'Anime4K' })
await dialog.waitFor()

const scrolls = () => dialog.evaluate((d) => ({ dialog: d.scrollTop, page: window.scrollY, can: d.scrollHeight > d.clientHeight }))
const start = await scrolls()
check(start.can, 'the dialog is taller than the screen, so it can scroll')
check(start.dialog === 0, 'the dialog opens at its top', JSON.stringify(start))

const power = dialog.getByRole('switch', { name: 'Anime4K upscaling' })
for (const state of ['on', 'off', 'on']) {
  await power.click()
  await sleep(300)
  const now = await scrolls()
  check(now.dialog === 0 && now.page === start.page, `switching it ${state} leaves the dialog where it was`, JSON.stringify(now))
}

await dialog.getByRole('radio', { name: 'Full' }).scrollIntoViewIfNeeded()
await dialog.getByRole('radio', { name: 'Full' }).click()
await sleep(300)
await dialog.getByRole('button', { name: 'Close' }).click()
await dialog.waitFor({ state: 'hidden' })
await page.addStyleTag({ content: '[role="dialog"] [role="radiogroup"] { max-width: 120px !important }' })
await page.getByRole('region', { name: 'Video player' }).getByRole('button', { name: /^More/ }).click()
await page.getByRole('menuitem', { name: /^Sharper picture/ }).click()
await dialog.waitFor()
await sleep(300)
const placed = await dialog.getByRole('radio', { name: 'Full', checked: true }).evaluate((el) => {
  const tab = el.getBoundingClientRect()
  const strip = el.parentElement
  const box = strip.getBoundingClientRect()
  return { scrolls: strip.scrollWidth > strip.clientWidth, inside: tab.left >= box.left - 1 && tab.right <= box.right + 1 }
})
check(placed.scrolls && placed.inside, 'opened again in a strip too narrow for it, the selected choice is in view', JSON.stringify(placed))

await browser.close()
console.log(failures ? `${failures} failed` : 'all passed')
process.exit(failures ? 1 : 0)
