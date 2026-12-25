import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const ANIME = Number(process.env.YORU_ANIME ?? 127230)

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}
const until = async (fn, ms = 15_000) => {
  for (const end = Date.now() + ms; Date.now() < end; await new Promise((r) => setTimeout(r, 200))) {
    if (await Promise.resolve().then(fn).catch(() => false)) return true
  }
  return false
}
const post = (path, body) =>
  fetch(BASE + path, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) })
const saved = async () => (await (await fetch(`${BASE}/api/library?perPage=200`)).json()).items?.find((i) => i.id === ANIME)
const holds = (want) => until(async () => {
  const item = await saved()
  return Object.entries(want).every(([key, value]) => item?.[key] === value)
})
const now = async () => {
  const { status, progress, score, favourite } = (await saved()) ?? {}
  return JSON.stringify({ status, progress, score, favourite })
}

check(await until(async () => (await fetch(`${BASE}/api/anime/${ANIME}`)).ok, 60_000), 'the show is known')
check((await post('/api/status', { animeId: ANIME, status: 'CURRENT' })).ok, 'the show is on the list')
check(await holds({ status: 'CURRENT', progress: 0 }), 'with nothing watched yet', await now())

const browser = await chromium.launch()
const page = await browser.newPage({ viewport: { width: 1280, height: 900 } })
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))

const title = (await saved())?.title
{
  const list = await browser.newPage({ viewport: { width: 1280, height: 900 } })
  list.on('pageerror', (e) => errors.push(`list: ${e.message.slice(0, 200)}`))
  await list.addInitScript(() => localStorage.setItem('yoru.library.layout', 'list'))
  await list.goto(`${BASE}/library`, { waitUntil: 'domcontentloaded' })
  const row = list.getByRole('row').filter({ has: list.locator(`a[href="/anime/${ANIME}"]`) })
  check(await until(() => row.isVisible(), 30_000), 'the list view shows it in a table')
  await list.getByRole('columnheader', { name: 'Title' }).getByRole('button').click()
  check(await until(async () => list.url().includes('sort=title') &&
    (await list.getByRole('columnheader', { name: 'Title' }).getAttribute('aria-sort')) === 'ascending'), 'a column heading sorts it')
  await row.getByRole('button', { name: `Mark episode 1 of ${title} watched`, exact: true }).click()
  check(await holds({ status: 'CURRENT', progress: 1 }), '+1 marks the next episode', await now())
  await list.getByRole('button', { name: 'Undo' }).last().click()
  check(await holds({ status: 'CURRENT', progress: 0 }), 'and Undo takes it back', await now())
  await list.setViewportSize({ width: 390, height: 844 })
  const phoneRow = list.locator('main li').filter({ has: list.locator(`a[href="/anime/${ANIME}"]`) })
  check(await until(async () => (await phoneRow.getByRole('button', { name: `Mark episode 1 of ${title} watched`, exact: true }).isVisible()) &&
    (await list.getByRole('table').count()) === 0), 'on a phone the list is rows, with +1 on each')
  await list.close()
}

await page.goto(`${BASE}/library`, { waitUntil: 'domcontentloaded' })
const edit = page.getByRole('button', { name: `Edit ${title}`, exact: true }).first()
const sheet = page.getByRole('dialog', { name: title })
const open = async () => {
  await edit.click()
  await sheet.waitFor({ timeout: 5000 })
}
const close = async () => {
  await page.keyboard.press('Escape')
  await sheet.waitFor({ state: 'hidden', timeout: 5000 })
}
check(await until(() => edit.isVisible(), 30_000), 'its row in the Library has an Edit button')

{
  const facts = await (await fetch(`${BASE}/api/anime/${ANIME}/card`)).json()
  const hovering = await browser.newPage({ viewport: { width: 1500, height: 950 } })
  hovering.on('pageerror', (e) => errors.push(`hover: ${e.message.slice(0, 200)}`))
  await hovering.goto(`${BASE}/library`, { waitUntil: 'domcontentloaded' })
  const poster = hovering.locator(`a[href="/anime/${ANIME}"]`).filter({ has: hovering.locator('img') }).first()
  await poster.waitFor({ timeout: 30_000 })
  const asked = []
  hovering.on('request', (r) => r.url().includes('/card') && asked.push(r.url()))
  await hovering.mouse.move(0, 0)
  check(asked.length === 0, 'the Library asks for no hover details before you point at a poster')
  await poster.hover({ position: { x: 12, y: 60 } })
  const panel = hovering.locator('div.fixed.z-50.rounded-sheet')
  await panel.waitFor({ timeout: 5000 }).catch(() => {})
  const words = facts.description.replace(/<[^>]*>/g, ' ').replace(/\s+/g, ' ').trim().slice(0, 40)
  check(await until(async () => (await panel.innerText()).includes(words), 5000), 'the hover card in the Library has the description', words)
  const text = (await panel.innerText().catch(() => '')).replace(/\n/g, ' | ')
  check(text.includes((facts.score / 10).toFixed(1)) && text.includes(`${facts.duration} min`), 'the score and the length', text.slice(0, 200))
  check(/AIRED/i.test(text) && text.includes(facts.studios[0].name) && text.includes(facts.Genres[0]), 'when it aired, the studio and the genres')
  check((await panel.locator('a[href*="myanimelist.net/anime/"]').count()) === 1, 'and a MyAnimeList link')
  check(!facts.banner || (await panel.locator('img').first().getAttribute('src')) === facts.banner, 'with the wide picture on top')
  await panel.locator('img').first().evaluate((img) => img.complete || new Promise((r) => img.addEventListener('load', r, { once: true }))).catch(() => {})
  await hovering.waitForTimeout(400)
  await hovering.screenshot({ path: `${process.env.SHOTS ?? '.'}/library-hover.png` })
  await hovering.close()
}

await open()
const more = sheet.getByRole('button', { name: 'One episode more' })
await more.click()
await more.click()
await more.click()
await sheet.getByRole('button', { name: 'One episode fewer' }).click()
check(await holds({ progress: 2 }), 'episodes watched are saved', await now())
await more.click()
await close()
check(await holds({ progress: 3 }), 'also when the sheet closes right after the press', await now())

await open()
const typed = sheet.getByRole('textbox', { name: 'Episodes watched' })
await typed.fill('7')
await page.waitForTimeout(1500)
check((await saved())?.progress === 3, 'a number being typed is not saved yet', await now())
await typed.press('Escape')
check((await sheet.isVisible()) && (await typed.inputValue()) === '3', 'Escape puts the old number back')
await typed.fill('7')
await typed.press('Enter')
check(await holds({ progress: 7 }), 'Enter saves it', await now())
await typed.fill('')
await typed.blur()
await page.waitForTimeout(1500)
check((await typed.inputValue()) === '7' && (await saved())?.progress === 7, 'an empty box changes nothing', await now())
await typed.fill('3')
await page.mouse.click(5, 5)
await sheet.waitFor({ state: 'hidden', timeout: 5000 })
check(await holds({ progress: 3 }), 'a press outside the sheet saves the number too', await now())

await open()
await sheet.getByRole('slider', { name: 'Your score' }).click()
check(await until(async () => (await saved())?.score > 0), 'a score is saved', await now())
await sheet.getByRole('switch', { name: 'Favourite' }).click()
check(await holds({ favourite: true }), 'and Favourite', await now())
const status = sheet.getByRole('region', { name: 'Status' })
await status.getByRole('button', { name: 'On hold' }).click()
check(await holds({ status: 'PAUSED', progress: 3 }), 'a status is saved and keeps the count', await now())

await until(() => status.getByRole('button', { name: 'Rewatching' }).isEnabled())
await status.getByRole('button', { name: 'Rewatching' }).click()
const rewatch = status.getByRole('button', { name: 'Rewatch', exact: true })
check(await until(() => rewatch.isVisible()), 'Rewatching asks first')
check((await saved())?.status === 'PAUSED', 'and changes nothing until agreed', await now())
await rewatch.click()
check(await holds({ status: 'REPEATING', progress: 0 }), 'agreed, it starts over at 0', await now())
await close()

const removed = []
page.on('request', (r) => r.method() === 'DELETE' && r.url().endsWith(`/api/status/${ANIME}`) && removed.push(r.url()))
await open()
await sheet.getByRole('button', { name: /^Remove from list/ }).click()
check(await until(() => edit.isHidden()), 'Remove takes the row away')
await page.getByRole('button', { name: 'Undo' }).click()
check(await until(() => edit.isVisible()), 'Undo brings it back')
check(removed.length === 0 && (await saved())?.status === 'REPEATING', 'with nothing removed', await now())
await open()
await sheet.getByRole('button', { name: /^Remove from list/ }).click()
check(await until(async () => removed.length === 1 && !(await saved())?.status, 30_000), 'left alone, it is taken off the list', await now())

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures ? `\n${failures} FAILED` : '\nall passed')
process.exit(failures ? 1 : 0)
