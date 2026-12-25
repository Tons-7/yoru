import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const until = async (fn, ms = 6000) => {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(100)) {
    if (await Promise.resolve().then(fn).catch(() => false)) return true
  }
  return false
}

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}

const browser = await chromium.launch({ channel: 'chromium' })
const context = await browser.newContext({ viewport: { width: 1280, height: 900 } })
await context.grantPermissions(['notifications'], { origin: BASE })
const page = await context.newPage()
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))

const start = Date.now()
const note = (id, episode, read = false) => ({
  id, kind: 'release', animeId: 9, episode, title: `Episode ${episode} is available`, body: 'x', show: 'Test Show', read,
  createdAt: Math.floor(start / 1000) - 120,
})
let items = [note(1, 1)]
let shows = []
let airingDue = false
let checking = false
let feedCalls = 0
let alertCalls = 0
const feed = (limit) => ({ items: items.slice(0, limit), unread: items.filter((n) => !n.read).length, checking })
const deleted = []
await context.route(/\/api\/notifications(\?|$)/, (route) => {
  if (route.request().method() === 'DELETE') {
    const ids = (new URL(route.request().url()).searchParams.get('id') ?? '').split(',').map(Number)
    deleted.push(...ids)
    items = items.filter((n) => !ids.includes(n.id))
    return route.fulfill({ json: { removed: ids.length } })
  }
  feedCalls++
  return route.fulfill({ json: feed(Number(new URL(route.request().url()).searchParams.get('limit') ?? 50)) })
})
await context.route('**/api/alerts', (route) => {
  alertCalls++
  return route.fulfill({ json: { enabled: true, shows, airingDue } })
})

await page.clock.install({ time: start })
await page.goto(`${BASE}/library`, { waitUntil: 'domcontentloaded' })
const bell = (n) => page.getByRole('button', { name: n ? `${n} unread notifications` : 'Notifications', exact: true })
const go = (path) =>
  page.evaluate((p) => {
    window.history.pushState({}, '', p)
    window.dispatchEvent(new PopStateEvent('popstate'))
  }, path)
check(await until(() => bell(1).isVisible(), 15_000), 'the bell shows one unread')

items = [note(2, 2), ...items]
await page.clock.runFor(61_000)
check(await until(() => bell(2).isVisible()), 'a new one reaches the bell within a minute')

checking = true
const askedBefore = feedCalls
await page.clock.runFor(61_000)
check(await until(() => feedCalls > askedBefore), 'the minute refresh asks again')
await sleep(300)
check(await bell(2).isVisible(), 'with nothing new, the bell stays as it was')
items = [note(3, 3), ...items]
await sleep(200)
await page.clock.runFor(3_100)
check(await until(() => bell(3).isVisible()), 'while Yoru looks for new releases, the bell follows within seconds')
checking = false
items = items.slice(1)
await page.clock.runFor(3_100)
await until(() => bell(2).isVisible())

items = [note(3, 3), ...items]
await page.clock.runFor(1_000)
await bell(2).click()
check(await until(() => bell(3).isVisible()), 'opening the bell checks at once')
const panel = page.getByRole('dialog', { name: 'Notifications' })
check(await until(() => panel.getByText('Test Show · Ep 1 to 3 are out').isVisible()), 'and lists it')
const before = await panel.locator('li').first().innerText()
await page.clock.runFor(180_000)
const after = await panel.locator('li').first().innerText()
check(before !== after, 'how long ago keeps counting while it is open', `${before.replace(/\n/g, ' | ')} -> ${after.replace(/\n/g, ' | ')}`)
await page.keyboard.press('Escape')

await go('/notifications')
check(await until(() => page.getByText('3 new').isVisible()), 'the page agrees with the bell')
items = [note(4, 4), ...items]
await go('/library')
await page.clock.runFor(15_000)
await go('/notifications')
check(await until(() => page.getByText('4 new').isVisible()), 'coming back to the page shows a new one')
check(await until(() => bell(4).isVisible()), 'and the bell with it')
await sleep(500)
const quiet = feedCalls
await sleep(2000)
check(feedCalls === quiet, 'the two lists do not chase each other', `${feedCalls - quiet} more requests`)

items = [{ ...note(6, 1), animeId: 12, show: 'Twin Show', title: 'Episodes 1 and 2 are available', payload: { through: 2 } }, ...items]
await page.clock.runFor(61_000)
const twin = page.getByRole('main').locator('li', { hasText: 'Twin Show' })
check(await until(() => twin.getByText('Ep 1 and 2 are out').isVisible()), 'two episodes out together are one alert')
check((await twin.getByRole('link', { name: 'Play episode 1 of Twin Show' }).getAttribute('href')) === '/watch/12/1', 'that opens the first')
const removeTwin = async () => {
  await twin.getByRole('button', { name: /^More for Twin Show/ }).click()
  await page.getByRole('menuitem', { name: 'Remove', exact: true }).click()
}
await removeTwin()
check(await until(async () => (await twin.count()) === 0), 'Remove takes an alert away at once')
check(await until(() => bell(4).isVisible()), 'and off the bell')
await page.getByRole('button', { name: 'Undo', exact: true }).click()
check(await until(() => twin.isVisible()) && deleted.length === 0, 'Undo brings it back, nothing was deleted', deleted.join())
check(await until(() => bell(5).isVisible()), 'and back on the bell')
await removeTwin()
await until(async () => (await twin.count()) === 0)
await page.clock.runFor(11_000)
check(await until(() => deleted.join() === '6'), 'left alone, it is deleted for good', deleted.join())
await sleep(500)
const settledAt = feedCalls
await sleep(1500)
check(feedCalls - settledAt < 5, 'and the two lists settle down afterwards', `${feedCalls - settledAt} more requests`)

items = items.map((n) => ({ ...n, read: true }))
await page.clock.runFor(61_000)
check(await until(() => bell(0).isVisible()), 'reading them on another device clears the bell')
check(await until(async () => (await page.getByText(/^\d+ new$/).count()) === 0), 'and the page')

const nowOf = () => page.evaluate(() => Date.now())
const airsAt = Math.floor((await nowOf()) / 1000) + 30
shows = [
  { animeId: 9, title: 'Airing Show', status: 'RELEASING', nextEpisode: 5, nextAiringAt: airsAt, because: 'watching' },
  { animeId: 10, title: 'Later Show', status: 'RELEASING', nextEpisode: 2, nextAiringAt: airsAt + 5 * 86_400, because: 'followed' },
]
await go('/library')
await page.clock.runFor(61_000)
shows[0].nextAiringAt = Math.floor((await nowOf()) / 1000) + 30
await go('/notifications')
check(await until(() => page.getByText('Airing Show · Ep 5').isVisible()), 'the next alert is listed')
airingDue = true
const asked = alertCalls
for (let i = 0; i < 12; i++) {
  await page.clock.runFor(5_000)
  await sleep(60)
}
check(alertCalls > asked, 'once it airs the alert list asks again', `${alertCalls - asked} requests in a minute`)
shows[0] = { ...shows[0], nextEpisode: 6, nextAiringAt: Math.floor((await nowOf()) / 1000) + 7 * 86_400 }
airingDue = false
for (let i = 0; i < 8; i++) {
  await page.clock.runFor(5_000)
  await sleep(60)
}
check(await until(() => page.getByText(/^Ep 6 · /).isVisible()), 'and moves on to the next episode without a reload')
check((await page.getByText('No date yet').count()) === 0, 'with no date missing')

await page.evaluate(async () => {
  await navigator.serviceWorker.register('/sw.js')
  await navigator.serviceWorker.ready
})
const cdp = await context.newCDPSession(page)
let registrationId
cdp.on('ServiceWorker.workerRegistrationUpdated', (e) => {
  for (const reg of e.registrations) if (!reg.isDeleted) registrationId = reg.registrationId
})
await cdp.send('ServiceWorker.enable')
await until(() => !!registrationId)
items = [note(5, 5), ...items]
await cdp.send('ServiceWorker.deliverPushMessage', {
  origin: new URL(BASE).origin, registrationId,
  data: JSON.stringify({ web_push: 8030, notification: { title: 'Test Show', body: 'Episode 5', tag: 'yoru-5', navigate: `${BASE}/watch/9/5` } }),
})
check(await until(() => bell(1).isVisible()), 'a push alert reaches the bell of an open window at once')

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures ? `\n${failures} FAILED` : '\nall passed')
process.exit(failures ? 1 : 0)
