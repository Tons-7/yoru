import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const ANIME = Number(process.env.YORU_ANIME ?? 127230)

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}
const until = async (fn, ms = 20000) => {
  const end = Date.now() + ms
  while (Date.now() < end) {
    if (await fn().catch(() => false)) return true
    await new Promise((r) => setTimeout(r, 400))
  }
  return false
}
const post = (p, b) =>
  fetch(BASE + p, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(b) })

await post('/api/status', { animeId: ANIME, status: 'COMPLETED' })

const browser = await chromium.launch()
const page = await browser.newPage({ viewport: { width: 1440, height: 900 } })
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 160)))

const browse = await (await fetch(`${BASE}/api/browse?q=Chainsaw%20Man&perPage=10`)).json()
const item = (browse.items ?? []).find((i) => i.id === ANIME)
check(!!item, 'the show is in the browse results')
check(item?.onList === true, 'the API says it is on the list')
check(item?.listStatus === 'COMPLETED', 'the API says which list', String(item?.listStatus))

const trending = await (await fetch(`${BASE}/api/discover?sort=trending&perPage=20`)).json()
const pick = (trending.items ?? [])[0]
check(!!pick, 'the home rail returned something to tag')
if (pick) {
  await post('/api/status', { animeId: pick.id, status: 'PAUSED' })
  const again = await (await fetch(`${BASE}/api/discover?sort=trending&perPage=20`)).json()
  const tagged = (again.items ?? []).find((i) => i.id === pick.id)
  check(tagged?.onList === true, 'the home rail sees it on the list', pick.title)
  check(tagged?.listStatus === 'PAUSED', 'and carries which list', String(tagged?.listStatus))
}

await page.goto(`${BASE}/browse?q=${encodeURIComponent('Chainsaw Man')}`, { waitUntil: 'domcontentloaded' })
const row = page.locator(`a[href="/anime/${ANIME}"]`).first()
check(await until(() => row.isVisible()), 'the show is in the search results')
const listed = page
  .locator(`xpath=//a[@href="/anime/${ANIME}"]/ancestor::div[.//button[starts-with(@aria-label,"Listed as")]][1]`)
  .first()
  .getByRole('button', { name: /Listed as/ })
  .first()
check(await until(async () => (await listed.getAttribute('aria-label').catch(() => ''))?.startsWith('Listed as Completed: ')),
  'its card says it is completed', String(await listed.getAttribute('aria-label').catch(() => '')))

if (pick) {
  await page.goto(`${BASE}/browse?sort=trending`, { waitUntil: 'domcontentloaded' })
  const card = page.locator(`a[href="/anime/${pick.id}"]`).first()
  check(await until(() => card.isVisible()), 'a listed show is on the browse grid')
  await card.hover({ force: true })
  const bookmark = page
    .locator(
      `xpath=//a[@href="/anime/${pick.id}"]/ancestor::div[.//button[starts-with(@aria-label,"Listed as") or starts-with(@aria-label,"Add to list")]][1]`,
    )
    .first()
    .getByRole('button', { name: /Listed as|Add to list/ })
    .first()
  check(await until(() => bookmark.isVisible()), 'the bookmark shows on hover')
  const label = await bookmark.getAttribute('aria-label')
  check(!!label?.startsWith('Listed as On hold: '), 'the bookmark says which list it is on', String(label))
}

const lib = await (await fetch(`${BASE}/api/library?status=&perPage=50`)).json()
const known = (lib.items ?? []).find((i) => i.id === ANIME)
check(!!known, 'the show is in the library')
const ongoing = {
  ...known, episodes: null, status: 'CURRENT', progress: 3, airing: 'RELEASING',
  nextEpisode: 8, nextAiringAt: Math.floor(Date.now() / 1000) + 86_400,
}
await page.route(/\/api\/library\?/, (route) =>
  route.fulfill({ json: { items: [ongoing], total: 1, page: 1, perPage: 40, hasMore: false } }))
await page.goto(`${BASE}/library?status=CURRENT`, { waitUntil: 'domcontentloaded' })
const shelfCard = page.locator('div.group\\/card', { has: page.locator(`a[href="/anime/${ANIME}"]`) }).first()
check(await until(() => shelfCard.isVisible()), 'an airing show without an episode total is on its shelf')
const said = (await shelfCard.innerText().catch(() => '')).replace(/\s+/g, ' ')
check(/Ep 4 next · 4 new|Ep 4 next 4 new/.test(said), 'its card says where you are against what has aired', said.slice(0, 80))

await page.goto(`${BASE}/browse?q=${encodeURIComponent('Chainsaw Man')}`, { waitUntil: 'domcontentloaded' })
check(await until(() => listed.isVisible()), 'the listed show is found again')
const cardTitle = (await listed.getAttribute('aria-label')).replace(/^Listed as [^:]+: /, '')
const removals = []
page.on('request', (r) => r.method() === 'DELETE' && r.url().endsWith(`/api/status/${ANIME}`) && removals.push(r.url()))
await listed.click()
const statusMenu = page.getByRole('menu', { name: 'List status' })
await statusMenu.getByRole('menuitem', { name: 'Remove from list' }).click()
const confirmRemove = statusMenu.getByRole('button', { name: 'Remove', exact: true })
check((await until(() => confirmRemove.isVisible())) && removals.length === 0, 'Remove from list asks first')
await confirmRemove.click()
check(await until(() => page.getByRole('button', { name: `Add to list: ${cardTitle}`, exact: true }).first().isVisible()),
  'agreed, its bookmark turns into Add to list without a reload')
check(removals.length === 1 && !(await (await fetch(`${BASE}/api/anime/${ANIME}`)).json()).listStatus, 'and the show is off the list')

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures === 0 ? '\nall checks passed' : `\n${failures} check(s) failed`)
process.exit(failures === 0 ? 0 : 1)
