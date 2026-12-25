import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const SHOTS = process.env.SHOTS ?? '.'

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}
const until = async (fn, ms = 30000) => {
  const end = Date.now() + ms
  while (Date.now() < end) {
    if (await fn().catch(() => false)) return true
    await new Promise((r) => setTimeout(r, 300))
  }
  return false
}

const browser = await chromium.launch()
const page = await browser.newPage({ viewport: { width: 1440, height: 900 } })
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 160)))

const live = await fetch(`${BASE}/api/browse?sort=popular&perPage=42`)
check(live.headers.get('x-yoru-live') === '1', 'a live answer is marked live')
const first = (await live.json()).items?.[0]
check(!!first, 'browse returned shows', first?.title)
const saved = await until(async () => {
  const hits = await (await fetch(`${BASE}/api/search/local?q=${encodeURIComponent(first.title.slice(0, 12))}`)).json()
  return (hits.results ?? []).some((r) => r.id === first.id)
}, 15000)
check(saved, 'a browsed show is saved and found by the local search')

const dayAgo = Math.floor(Date.now() / 1000) - 24 * 3600 - 60
await page.route('**/api/discover**', async (route) => {
  const res = await route.fetch()
  const headers = { ...res.headers(), 'x-yoru-saved': String(dayAgo) }
  delete headers['x-yoru-live']
  await route.fulfill({ response: res, headers })
})
await page.goto(`${BASE}/`, { waitUntil: 'domcontentloaded' })
const banner = page.getByRole('status').filter({ hasText: 'saved copy' }).locator('xpath=../..')
check(await until(() => banner.isVisible()), 'the banner shows while answers are saved copies')
check(/1d ago/.test(await banner.innerText().catch(() => '')), 'and says how old', await banner.innerText().catch(() => ''))
await page.screenshot({ path: `${SHOTS}/saved-copy-banner.png` })

await page.route('**/api/anilist/recheck', (route) =>
  route.fulfill({ status: 200, contentType: 'application/json', body: '{"live":false,"cause":"certificate"}' }),
)
await banner.getByRole('button', { name: 'Try now' }).click()
check(
  await until(() => banner.getByRole('button', { name: /Still down/ }).isVisible()),
  'a recheck that fails says Still down',
)
check(/Wi-Fi sign-in/.test(await banner.innerText().catch(() => '')), 'and points at the network when that is the cause')
await page.unroute('**/api/anilist/recheck')

await page.unrouteAll({ behavior: 'ignoreErrors' })
await banner.getByRole('button', { name: /Try again|Try now/ }).click()
check(await until(async () => !(await banner.isVisible())), 'a live answer clears the banner')

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures ? `\n${failures} FAILED` : '\nall passed')
process.exit(failures ? 1 : 0)
