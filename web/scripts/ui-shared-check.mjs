import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}
const until = async (fn, ms = 8000) => {
  for (const end = Date.now() + ms; Date.now() < end; await new Promise((r) => setTimeout(r, 100))) {
    if (await fn().catch(() => false)) return true
  }
  return false
}

const browser = await chromium.launch()
const page = await browser.newPage({ viewport: { width: 1400, height: 900 } })
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))
const tab = (name) => page.getByRole('navigation', { name: 'Settings sections' }).getByRole('button', { name, exact: true })

await page.goto(`${BASE}/settings`, { waitUntil: 'domcontentloaded' })
await tab('Downloads').click()
check(await until(async () => new URL(page.url()).searchParams.get('tab') === 'Downloads'), 'a picked tab is in the URL', page.url())
await page.reload({ waitUntil: 'domcontentloaded' })
check(await until(() => tab('Downloads').getAttribute('aria-current').then((v) => v === 'page')), 'a reload keeps the tab')
await page.goto(`${BASE}/settings?tab=About`, { waitUntil: 'domcontentloaded' })
await tab('Playback').click()
await page.evaluate(() => {
  history.pushState(null, '', '/settings?tab=About')
  dispatchEvent(new PopStateEvent('popstate'))
})
check(await until(() => tab('About').getAttribute('aria-current').then((v) => v === 'page')), 'the same ?tab= link again switches back')

let rotated = 0
await page.route('**/api/access', (route) =>
  route.fulfill({
    json: { reachable: true, host: true, canSwitch: false, listening: '0.0.0.0:4410', urls: ['http://192.168.1.20:4410/?t=x'] },
  }),
)
await page.route('**/api/access/rotate', (route) => {
  rotated++
  return route.fulfill({ json: {} })
})
await page.goto(`${BASE}/settings?tab=Devices`, { waitUntil: 'domcontentloaded' })
const signOut = page.getByRole('button', { name: 'Sign out all devices' })
if (await signOut.waitFor({ timeout: 8000 }).then(() => true, () => false)) {
  await signOut.click()
  const cancel = page.getByRole('button', { name: 'Cancel', exact: true })
  check(await until(() => page.getByRole('button', { name: 'Sign them out' }).isVisible()), 'the confirm names the act')
  check(await until(() => cancel.evaluate((el) => el === document.activeElement)), 'Cancel takes the focus, so a second Enter does no harm')
  await page.keyboard.press('Escape')
  check(await until(() => signOut.isVisible()), 'Escape backs out of the confirm')
  check(rotated === 0, 'backing out signs nobody out')
  await signOut.click()
  await page.getByRole('button', { name: 'Sign them out' }).click()
  check(await until(() => page.getByText(/^Every device was signed out/).isVisible()), 'agreeing signs them out and says so')
  check(rotated === 1, 'with one request', String(rotated))
} else {
  check(false, 'the Access tab offers to sign every device out')
}
await page.unroute('**/api/access')
await page.unroute('**/api/access/rotate')

await page.route('**/api/jobs/*', (route) =>
  route.request().method() === 'POST' ? route.fulfill({ status: 500, json: { error: 'job exploded' } }) : route.fallback(),
)
await tab('About').click()
const run = page.getByRole('button', { name: /^Run / }).first()
await run.waitFor({ timeout: 8000 })
await run.click()
check(await until(() => page.getByText("Didn't start: job exploded").isVisible()), 'a refused job run is said, not swallowed')
await page.unroute('**/api/jobs/*')

await tab('Library').click()
const folder = page.getByRole('textbox', { name: 'Folder to add' })
await folder.waitFor({ timeout: 8000 })
const bad = 'Z:\\no\\such\\folder\\yoru-check'
await folder.fill(bad)
await page.getByRole('button', { name: 'Add folder', exact: true }).click()
check(await until(() => page.getByText(`${bad}: this folder doesn't exist`).isVisible()), 'the refused folder is named with its reason')
check((await folder.inputValue()) === bad, 'the refused path stays in the box to fix')

const pageOf = (route) => Number(new URL(route.request().url()).searchParams.get('page') ?? 1)
const inLibrary = {
  id: 1, title: 'Library Page Show', romaji: 'Library Page Show', english: null, cover: null, color: null, episodes: 12,
  status: 'CURRENT', progress: 2, score: 0, nextEpisode: null, nextAiringAt: null, format: 'TV', airing: 'FINISHED',
}
const inHistory = {
  animeId: 1, title: 'History Page Show', epKey: '2', episode: 2, position: 0, duration: 1440, percent: 100, watched: true,
  finished: true, dismissed: false, playCount: 1, lastPlayed: Math.floor(Date.now() / 1000) - 3600, progress: 2,
}
await page.route(/\/api\/library\?/, (route) =>
  route.fulfill({ json: { items: pageOf(route) > 3 ? [] : [inLibrary], total: 130, page: pageOf(route), perPage: 60, hasMore: pageOf(route) < 3 } }))
await page.route(/\/api\/history\?/, (route) =>
  route.fulfill({ json: { items: pageOf(route) > 2 ? [] : [inHistory], total: 60, page: pageOf(route), perPage: 40, hasMore: pageOf(route) < 2 } }))
for (const [path, last, name] of [['/library?status=CURRENT&page=5', '3', inLibrary.title], ['/history?page=4', '2', inHistory.title]]) {
  await page.goto(`${BASE}${path}`, { waitUntil: 'domcontentloaded' })
  check(await until(async () => new URL(page.url()).searchParams.get('page') === last), `${path.split('?')[0]} steps back to its last page`, page.url())
  check(await until(() => page.getByText(name).first().isVisible()), 'which has something on it')
}
await page.unroute(/\/api\/library\?/)
await page.unroute(/\/api\/history\?/)

let deleted = 0
const now = Math.floor(Date.now() / 1000)
await page.route('**/api/notifications*', (route) => {
  if (route.request().method() === 'DELETE') {
    deleted++
    return route.fulfill({ json: { deleted: 2 } })
  }
  return route.fulfill({
    json: {
      unread: 1,
      items: [
        { id: 1, kind: 'episode', animeId: 1, episode: 3, title: 'Show One', body: 'Episode 3 is out', createdAt: now, read: false },
        { id: 2, kind: 'episode', animeId: 2, episode: 1, title: 'Show Two', body: 'Episode 1 is out', createdAt: now, read: true },
      ],
    },
  })
})
await page.goto(`${BASE}/notifications`, { waitUntil: 'domcontentloaded' })
await page.getByRole('button', { name: 'Clear', exact: true }).click()
check(await page.getByRole('button', { name: 'Mark all read' }).isVisible(), 'Mark all read stays while the clear is asked')
check(await page.getByRole('heading', { name: 'Notifications', level: 1 }).isVisible(), 'the page has the shared header')
await page.getByRole('button', { name: 'Clear all', exact: true }).click()
check(await until(async () => deleted === 1), 'Clear all deletes, once')

await page.goto(`${BASE}/`, { waitUntil: 'domcontentloaded' })
await page.getByRole('button', { name: /notifications/i }).first().click()
await page.getByRole('button', { name: 'Clear', exact: true }).click()
check(await page.getByRole('button', { name: 'Clear all', exact: true }).isVisible(), 'the panel asks before clearing')
await page.keyboard.press('Escape')
check(await until(() => page.getByRole('button', { name: 'Clear', exact: true }).isVisible()), 'Escape backs out, the panel stays open')
check(deleted === 1, 'backing out deletes nothing')
await page.unroute('**/api/notifications*')

const phone = await browser.newPage({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })
phone.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))
const longName = 'An Extraordinarily Long Show Name That Keeps Going Well Past the Edge of Any Phone Screen Season 2 Part 3'
await phone.route('**/api/notifications*', (route) => route.fulfill({ json: { unread: 1, items: [
  { id: 1, kind: 'release', animeId: 1, episode: 3, title: longName, show: longName, body: 'Episode 3 is out', createdAt: now, read: false },
  { id: 2, kind: 'release', animeId: 2, episode: 1, title: 'Show Two', show: 'Show Two', body: 'Episode 1 is out', createdAt: now, read: true },
] } }))
await phone.goto(`${BASE}/notifications`, { waitUntil: 'domcontentloaded' })
check(await until(() => phone.getByText(/Extraordinarily Long/).first().isVisible()), 'Notifications opens on a phone')
const past = await phone.evaluate(() => [...document.querySelectorAll('main a, main button, main p, main h1, main li')]
  .filter((el) => { const r = el.getBoundingClientRect(); return r.width > 1 && (r.right > innerWidth + 1 || r.left < -1) })
  .map((el) => el.textContent.trim().slice(0, 40)))
check(past.length === 0, 'and nothing on it runs off the side', past.join(' | '))
await phone.unroute('**/api/notifications*')
await phone.goto(`${BASE}/settings`, { waitUntil: 'domcontentloaded' })
const menu = phone.getByRole('navigation', { name: 'Settings sections' })
check(await menu.waitFor({ timeout: 8000 }).then(() => true, () => false), 'a phone gets a section menu')
check((await menu.getByRole('link').count()) === 11, 'every section is in it')
await menu.getByRole('link', { name: /^About/ }).click()
check(await until(async () => new URL(phone.url()).searchParams.get('tab') === 'About'), 'choosing a section switches to it', phone.url())
const width = await phone.evaluate(() => document.documentElement.scrollWidth)
check(width <= 390, 'nothing runs off the side', `${width}px`)

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures === 0 ? '\nall checks passed' : `\n${failures} check(s) failed`)
process.exit(failures === 0 ? 0 : 1)
