import { mkdirSync } from 'node:fs'
import { join } from 'node:path'
import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const SHOTS = process.env.LOOK_SHOTS ?? process.env.SHOTS ?? '.'
const STRICT = process.env.LOOK_ONLY !== '1'
mkdirSync(SHOTS, { recursive: true })

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok && STRICT) failures++
}
const until = async (fn, ms = 20_000) => {
  const end = Date.now() + ms
  while (Date.now() < end) {
    if (await Promise.resolve().then(fn).catch(() => false)) return true
    await new Promise((r) => setTimeout(r, 150))
  }
  return false
}

const SIZES = [
  { name: 'phone', width: 390, height: 844, touch: true },
  { name: 'tablet', width: 820, height: 1180, touch: true },
  { name: 'laptop', width: 1366, height: 768 },
  { name: 'desktop', width: 1920, height: 1080 },
  { name: 'wide', width: 2560, height: 1440 },
]
const RECENT = ['detective', 'kaisen', 'death', 'jujutsu', 'this monster']

const post = (p, b) => fetch(BASE + p, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(b) })
const listed = await (await fetch(`${BASE}/api/browse?perPage=20`)).json().catch(() => ({ items: [] }))
const hideIds = (listed.items ?? []).slice(0, 8).map((a) => a.id)
for (const id of hideIds) await post('/api/bookmarks', { animeId: id, hidden: true })
console.log(`hid ${hideIds.length} shows for the Not interested list`)

const browser = await chromium.launch()
for (const size of SIZES) {
  const page = await browser.newPage({
    viewport: { width: size.width, height: size.height },
    hasTouch: !!size.touch,
    isMobile: !!size.touch && size.width < 600,
  })
  const errors = []
  page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))
  await page.goto(`${BASE}/`, { waitUntil: 'domcontentloaded' })
  await page.evaluate((r) => localStorage.setItem('yoru.search.recent', JSON.stringify(r)), RECENT)
  await page.goto(`${BASE}/browse`, { waitUntil: 'domcontentloaded' })
  const cards = page.locator('main a[href^="/anime/"]')
  await until(() => cards.count().then((n) => n > 5), 60_000)
  await page.waitForTimeout(800)
  await page.screenshot({ path: join(SHOTS, `${size.name}-start.png`) })

  const field = page.locator('#yoru-page-search')
  const firstPoster = await cards.first().boundingBox()
  console.log(`${size.name}: first poster at ${Math.round(firstPoster?.y ?? -1)} px`)
  check((firstPoster?.y ?? 9999) < size.height * (size.width < 600 ? 0.62 : 0.5), `${size.name}: posters start in the top half`, String(Math.round(firstPoster?.y ?? -1)))
  const recent = page.getByRole('list', { name: 'Recent' })
  check((await recent.count()) === 0, `${size.name}: recent searches wait for the field`)
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)
  check(overflow <= 0, `${size.name}: nothing runs off the side`, String(overflow))

  if (size.width >= 640) {
    const box = await field.boundingBox()
    const sort = await page.getByRole('button', { name: /^(Most popular|Best match)/ }).first().boundingBox()
    const edge = sort ? Math.abs(box.x + box.width - (sort.x + sort.width)) : 999
    check(edge <= 2, `${size.name}: the field lines up with the sort menu`, `${Math.round(box.x + box.width)} vs ${Math.round((sort?.x ?? 0) + (sort?.width ?? 0))}`)
  }

  await field.click()
  check(await until(() => recent.isVisible(), 3000), `${size.name}: focusing the field shows recent searches`)
  await page.waitForTimeout(250)
  await page.screenshot({ path: join(SHOTS, `${size.name}-focus.png`) })
  if (await recent.isVisible().catch(() => false)) {
    const rows = await recent.getByRole('listitem').count()
    check(rows === RECENT.length, `${size.name}: all five are listed`, String(rows))
    const forget = await recent.getByRole('button', { name: /^Forget / }).first().boundingBox()
    if (size.touch) check((forget?.height ?? 0) >= 44 && (forget?.width ?? 0) >= 44, `${size.name}: forget is a 44 px target`, `${forget?.width}×${forget?.height}`)
    await page.keyboard.press('ArrowDown')
    check(await until(() => page.evaluate(() => document.activeElement?.hasAttribute('data-pick')), 2000), `${size.name}: arrow down moves into the list`)
    await page.keyboard.press('ArrowDown')
    await page.keyboard.press('ArrowUp')
    await page.keyboard.press('ArrowUp')
    check(await until(() => page.evaluate(() => document.activeElement?.id === 'yoru-page-search'), 2000) && (await recent.isVisible()), `${size.name}: arrow up from the top returns to the field, list still open`)
    await page.keyboard.press('Escape')
    check(await until(() => recent.isHidden(), 2000), `${size.name}: Escape closes it`)
  }

  await field.click()
  if (await until(() => recent.isVisible(), 3000)) {
    await recent.getByRole('button', { name: 'Forget death' }).click()
    check((await recent.getByRole('listitem').count()) === RECENT.length - 1, `${size.name}: forget drops just that one`)
    check(await page.evaluate(() => document.activeElement?.id === 'yoru-page-search'), `${size.name}: and the field keeps focus`)
  }
  await recent.getByRole('button', { name: 'kaisen', exact: true }).click().catch(() => {})
  check(await until(() => new URL(page.url()).searchParams.get('q') === 'kaisen', 5000), `${size.name}: picking one searches it`, page.url())
  await page.waitForTimeout(1500)
  await page.screenshot({ path: join(SHOTS, `${size.name}-typed.png`) })

  await page.goto(`${BASE}/browse?genres=Romance,Comedy&formats=TV`, { waitUntil: 'domcontentloaded' })
  await until(() => cards.count().then((n) => n > 0), 60_000)
  await page.waitForTimeout(800)
  await page.screenshot({ path: join(SHOTS, `${size.name}-filtered.png`) })

  await page.goto(`${BASE}/settings?tab=Language`, { waitUntil: 'domcontentloaded' })
  const row = page.locator('[data-row]', { hasText: 'Not interested' }).first()
  await row.waitFor({ timeout: 20_000 }).catch(() => {})
  await page.waitForTimeout(800)
  await row.scrollIntoViewIfNeeded().catch(() => {})
  await page.evaluate(() => window.scrollBy(0, 120))
  await page.waitForTimeout(400)
  await page.screenshot({ path: join(SHOTS, `${size.name}-hidden.png`) })
  const hiddenList = row.getByRole('list', { name: 'Hidden shows' })
  if (await hiddenList.count()) {
    check((await hiddenList.getByRole('listitem').count()) === Math.min(5, hideIds.length), `${size.name}: the hidden list starts with five`)
    const more = row.getByRole('button', { name: /^Show all / })
    check((await more.count()) === (hideIds.length > 5 ? 1 : 0), `${size.name}: and offers the rest`)
    if (await more.count()) {
      await more.click()
      check((await hiddenList.getByRole('listitem').count()) === hideIds.length, `${size.name}: Show all lists every one`)
    }
    const again = await hiddenList.getByRole('button', { name: /^Show .* again$/ }).first().boundingBox()
    if (size.touch) check((again?.height ?? 0) >= 44, `${size.name}: Show again is a 44 px target`, String(again?.height))
  } else check(!STRICT, `${size.name}: the hidden list is there`)

  await page.goto(`${BASE}/settings?tab=Downloads`, { waitUntil: 'domcontentloaded' })
  const groups = page.getByRole('textbox', { name: 'Preferred release groups' })
  if (await until(() => groups.isVisible(), 20_000)) {
    const w = (await groups.boundingBox())?.width ?? 0
    if (size.width < 640) check(w >= size.width - 100, `${size.name}: release group fields take the row`, String(Math.round(w)))
    else check(w <= 260, `${size.name}: release group fields keep their size beside the label`, String(Math.round(w)))
  } else check(false, `${size.name}: the release group field is there`)

  await page.goto(`${BASE}/library`, { waitUntil: 'domcontentloaded' })
  const tabs = page.getByRole('radiogroup', { name: 'Library status' })
  if (size.width >= 640) {
    check(await until(() => tabs.isVisible(), 20_000), `${size.name}: Library shows status tabs`)
    check((await tabs.getByRole('radio').count()) === 7, `${size.name}: every status tab is there, empty ones too`)
    const mine = await page.getByRole('radiogroup', { name: 'View' }).boundingBox()
    const title = await page.getByRole('heading', { name: 'Library', level: 1 }).boundingBox()
    const top = await tabs.boundingBox()
    check(
      !!mine && !!title && !!top && mine.y + mine.height <= top.y && mine.y < title.y + title.height,
      `${size.name}: My list and History sit on the title line, above the tabs`,
    )
    await tabs.getByRole('radio', { name: /^All/ }).focus()
    await page.keyboard.press('ArrowRight')
    check(await until(() => new URL(page.url()).searchParams.get('status') === 'CURRENT', 3000), `${size.name}: arrow keys move between status tabs`, page.url())
    const search = await page.getByRole('searchbox', { name: 'Filter library' }).boundingBox()
    const sortPill = await page.getByRole('button', { name: 'Last watched', exact: true }).boundingBox()
    if (size.width >= 1366) check(!!search && !!sortPill && Math.abs(search.y + search.height / 2 - (sortPill.y + sortPill.height / 2)) < 6, `${size.name}: search, filters and Sort share one row`)
    const favs = page.getByRole('button', { name: 'Favourites', exact: true })
    await favs.click()
    check(await until(() => new URL(page.url()).searchParams.get('fav') === '1', 3000), `${size.name}: Favourites is pressed and kept in the address`)
    await favs.click()
    const libOverflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)
    check(libOverflow <= 0, `${size.name}: Library runs off no side`, String(libOverflow))
    await page.screenshot({ path: join(SHOTS, `${size.name}-library.png`) })
  } else {
    await page.waitForTimeout(1500)
    check((await tabs.count()) === 0, `${size.name}: phones keep the compact status menu`)
  }

  await page.goto(`${BASE}/`, { waitUntil: 'domcontentloaded' })
  const anyFold = page.getByRole('button', { name: /^Fold / }).first()
  if (await until(() => anyFold.isVisible(), 30_000)) {
    await page.waitForLoadState('networkidle').catch(() => {})
    await page.waitForTimeout(2000)
    const name = (await anyFold.getAttribute('aria-label')).replace(/^Fold /, '')
    const fold = page.getByRole('button', { name: `Fold ${name}`, exact: true })
    await fold.scrollIntoViewIfNeeded()
    await page.waitForTimeout(500)
    check((await fold.innerText()).trim() === '', `${size.name}: Fold is an icon, not a word`)
    const fb = await fold.boundingBox()
    check((fb?.height ?? 0) >= (size.touch ? 44 : 36), `${size.name}: and big enough to tap`, String(fb?.height))
    await fold.click()
    const show = page.getByRole('button', { name: `Show ${name}`, exact: true })
    check(await until(() => show.isVisible(), 3000), `${size.name}: folding leaves a Show button`)
    await show.click()
    check(await until(() => page.getByRole('button', { name: `Fold ${name}`, exact: true }).isVisible(), 3000), `${size.name}: which brings the row back`)
  } else check(false, `${size.name}: Home rows can fold`)

  await page.goto(`${BASE}/downloads`, { waitUntil: 'domcontentloaded' })
  const legend = page.getByRole('list', { name: 'Bar colours' })
  if (await until(() => legend.isVisible(), 20_000)) {
    check((await legend.getByRole('listitem').count()) === 3, `${size.name}: the storage bar has a legend`)
  } else check(false, `${size.name}: the storage bar legend is there`)

  if (size.width < 640 && listed.items?.[10]) {
    await page.goto(`${BASE}/watch/${listed.items[10].id}/1`, { waitUntil: 'domcontentloaded' })
    const release = page.getByRole('button', { name: /^(Choose release|Release chosen|Release)$/ }).first()
    if (await until(() => release.isVisible(), 30_000)) {
      await page.waitForTimeout(800)
      const rows = await release.evaluate((b) => {
        const tiles = [...b.parentElement.children].map((c) => (c.matches('button,a,span') ? c : c.querySelector('button') ?? c).getBoundingClientRect())
        const byTop = {}
        for (const r of tiles) (byTop[Math.round(r.top)] ??= []).push(Math.round(r.height))
        return Object.values(byTop)
      })
      check(rows.every((hs) => new Set(hs).size === 1), `${size.name}: Watch buttons in a row are one height`, JSON.stringify(rows))
    } else check(false, `${size.name}: the Watch buttons are there`)
  }

  check(errors.length === 0, `${size.name}: no page errors`, errors.join(' | '))
  await page.close()
}
{
  const page = await browser.newPage({ viewport: { width: 1366, height: 768 } })
  const errors = []
  page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))
  const hidden = async () => ((await (await fetch(`${BASE}/api/hidden`)).json()).items ?? []).map((h) => h.animeId)
  const before = await hidden()
  await page.goto(`${BASE}/settings?tab=Language`, { waitUntil: 'domcontentloaded' })
  const first = page.getByRole('list', { name: 'Hidden shows' }).getByRole('listitem').first()
  check(await until(() => first.isVisible()), 'the hidden shows are listed')
  const id = Number(((await first.getByRole('link').first().getAttribute('href')) ?? '').split('/').pop())
  await first.getByRole('button', { name: /^Show .* again$/ }).click()
  check(await until(async () => (await page.getByRole('list', { name: 'Hidden shows' }).locator(`a[href="/anime/${id}"]`).count()) === 0),
    'Show again takes the show off the hidden list')
  const after = await hidden()
  check(before.includes(id) && !after.includes(id) && after.length === before.length - 1, 'and only that one is shown again', `${before.length} → ${after.length}`)
  check(errors.length === 0, 'no page errors there', errors.join(' | '))
  await page.close()
}
for (const id of hideIds) await post('/api/bookmarks', { animeId: id, hidden: false })
await browser.close()
console.log(failures ? `\n${failures} FAILED` : '\nall passed')
process.exit(failures ? 1 : 0)
