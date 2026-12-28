import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const SHOTS = process.env.SHOTS ?? '.'

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}

const settled = (what, wait) =>
  wait.then(
    () => true,
    (e) => {
      console.log(`     ${what} never came: ${e.message.split('\n')[0]}`)
      return false
    },
  )

const GB = 1 << 30
const download = (infoHash, animeId, title, episodes, more = {}) => ({
  infoHash, animeId, title, name: `[Group] ${title} - ${episodes.join('-')} [1080p].mkv`,
  episode: episodes.join(', '), episodes, totalBytes: GB, bytesOnDisk: GB, percent: 100,
  pinned: false, kept: false, state: 'paused', ...more,
})
let items = [
  download('a3', 1, 'Show One', ['3']),
  download('b1', 2, 'Show One Season 2', ['1'], { kept: true }),
  download('a1', 1, 'Show One', ['1'], { kept: true }),
  download('c1', 3, 'Lone Film', ['1']),
  download('a2', 1, 'Show One', ['2'], { pinned: true }),
  download('b2', 2, 'Show One Season 2', ['2', '3'], { kept: true }),
  download('d5', 4, 'Still Coming', ['5'], { percent: 40, bytesOnDisk: GB * 0.4, state: 'live' }),
  download('d6', 4, 'Still Coming', ['6'], { percent: 10, bytesOnDisk: GB * 0.1, state: 'live' }),
  download('e7', 5, 'Dead Swarm', ['7'], { percent: 87, bytesOnDisk: GB * 0.87, paused: true }),
  download('e8', 5, 'Dead Swarm', ['8'], { percent: 30, bytesOnDisk: GB * 0.3, paused: true }),
]

const browser = await chromium.launch()
const page = await browser.newPage({ viewport: { width: 1440, height: 900 } })
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))

const calls = []
let paused = false
const queued = [
  { animeId: 9, epKey: '2', episode: 2, state: 'pending', title: 'Queued Show' },
  { animeId: 9, epKey: '3', episode: 3, state: 'failed', title: 'Queued Show', error: 'no release found' },
  { animeId: 5, epKey: '7', episode: 7, state: 'failed', title: 'Dead Swarm', attempts: 2,
    error: 'gave up after 3 tries: no peers sent anything for 10 minutes; 87% is on disk' },
  { animeId: 5, epKey: '8', episode: 8, state: 'pending', title: 'Dead Swarm', attempts: 1,
    error: 'the seeders never answered', retryAt: Date.now() + 5 * 60_000 },
  { animeId: 6, epKey: '4', episode: 4, state: 'active', title: 'Started Again', attempts: 1,
    error: 'no peers sent anything for 7 minutes', retryAt: Date.now() - 10 * 60_000 },
  { animeId: 7, epKey: '5', episode: 5, state: 'pending', title: 'Retry Due', attempts: 1,
    error: 'no peers sent anything for 7 minutes', retryAt: Date.now() - 60_000 },
]
const queueCalls = []
await page.route('**/api/download', (route) => {
  queueCalls.push(`retry ${route.request().postData()}`)
  return route.fulfill({ json: { queued: 1 } })
})
await page.route(/\/api\/download\/all\/\d+/, (route) => {
  const u = new URL(route.request().url())
  queueCalls.push(`cancel ${u.pathname.split('/').pop()} ${u.searchParams.getAll('episode').join(',')}`)
  return route.fulfill({ json: { cancelled: 1 } })
})
await page.route('**/api/download/queue', (route) => route.fulfill({ json: { items: queued, waiting: {}, paused } }))
await page.route(/\/api\/download\/queue\/(pause|resume|now)$/, (route) => {
  const verb = route.request().url().split('/').pop()
  queueCalls.push(`${verb}${verb === 'now' ? ` ${route.request().postData()}` : ''}`)
  if (verb !== 'now') paused = verb === 'pause'
  return route.fulfill({ json: { paused, moved: true } })
})
await page.route('**/api/downloads', (route) => route.fulfill({ json: { items, count: items.length } }))
await page.route(/\/api\/downloads\/[a-z0-9]+(\/(keep|unkeep))?$/, (route) => {
  const [, hash, verb] = route.request().url().match(/downloads\/([a-z0-9]+)(?:\/(keep|unkeep))?$/)
  const method = route.request().method()
  calls.push(`${method} ${hash}${verb ? ` ${verb}` : ''}`)
  if (method === 'DELETE') items = items.filter((d) => d.infoHash !== hash)
  else items = items.map((d) => (d.infoHash === hash ? { ...d, kept: verb === 'keep' } : d))
  return route.fulfill({ json: { infoHash: hash, kept: verb === 'keep' } })
})

await page.goto(`${BASE}/downloads`, { waitUntil: 'domcontentloaded' })
const toggle = (title) => page.getByRole('button', { name: new RegExp(`downloads of ${title}$`) })
const rowOf = (title) => toggle(title).locator('xpath=ancestor::li')
const list = page.locator('main ul.space-y-2')
const heading = (name) => list.getByRole('heading', { name, exact: true })
await toggle('Show One').waitFor({ timeout: 10_000 })

check((await heading('Kept').count()) === 1 && (await heading('Not kept').count()) === 1, 'finished downloads are in two labelled sections')
const sectionOf = (title) => sectionAbove(rowOf(title))
const sectionAbove = (row) =>
  row.evaluate((li) => {
    for (let el = li.previousElementSibling; el; el = el.previousElementSibling) {
      const h = el.querySelector('h2')
      if (h) return h.textContent
    }
    return ''
  })
check((await toggle('Show One').count()) === 1, 'the two downloads of a show not kept are one group')
check((await sectionOf('Show One')) === 'Not kept', 'under Not kept')
check((await toggle('Show One Season 2').count()) === 1 && (await sectionOf('Show One Season 2')) === 'Kept', 'its kept second season is a group of its own, under Kept')
check((await list.locator('li', { hasText: /^Show One\s*Episode 1/ }).count()) === 1, 'the kept episode of the first season is a plain row under Kept')
check((await toggle('Lone Film').count()) === 0, 'a show with one download stays a plain row')
check((await toggle('Still Coming').count()) === 0, 'unfinished downloads are not grouped')
check((await list.locator('li', { hasText: 'Still Coming' }).count()) === 2, 'each unfinished download keeps its own row')

check(/2 episodes · 2(\.0)? GB/i.test(await rowOf('Show One').innerText()), 'a group counts its episodes and size', (await rowOf('Show One').innerText()).replace(/\n/g, ' | '))
check(/3 episodes/.test(await rowOf('Show One Season 2').innerText()), 'a pack counts every episode it holds')
check((await rowOf('Show One Season 2').getByRole('button', { name: 'Keep all' }).getAttribute('aria-pressed')) === 'true', 'a kept group shows its Keep all pressed')
check(!/Downloaded|Cached/.test(await list.innerText()), 'no Downloaded or Cached words: the sections say it')

const inShowOne = () => rowOf('Show One').getByText(/^Episode \d/)
check((await inShowOne().count()) === 0, 'groups start collapsed')
await toggle('Show One').click()
const listed = await inShowOne().allInnerTexts()
check(listed.join(',') === 'Episode 2,Episode 3', 'an opened group lists its episodes in order', listed.join(','))
await page.screenshot({ path: `${SHOTS}/downloads-groups.png` })
await toggle('Show One').click()
check(await settled('the closed group', page.waitForFunction(() => !document.querySelector('[data-gone]'), null, { timeout: 1000 })) && (await inShowOne().count()) === 0, 'and closes again')

await rowOf('Show One').getByRole('button', { name: 'Keep all' }).click()
await settled('the Kept message', page.getByText(/^Kept 2 episodes\./).waitFor({ timeout: 8000 }))
check(calls.toSorted().join(' | ') === 'POST a2 keep | POST a3 keep', 'keep all keeps the rest', calls.join(' | '))
check(await page.getByRole('button', { name: 'Undo' }).isVisible(), 'keeping says so, with Undo')
await settled('the group of three', page.waitForFunction(() => /3 episodes/.test(document.querySelector('[aria-label$="downloads of Show One"]')?.closest('li')?.textContent ?? ''), null, { timeout: 8000 }))
check(/3 episodes/.test(await rowOf('Show One').innerText()) && (await sectionOf('Show One')) === 'Kept', 'the whole show is then one group under Kept')

calls.length = 0
await rowOf('Show One').getByRole('button', { name: 'More for Show One' }).click()
await page.getByRole('menuitem', { name: 'Remove 2 episodes' }).click()
check(calls.length === 0, 'removing a group asks first')
const confirm = rowOf('Show One').getByRole('button', { name: /^Remove 2 episodes · 2(\.0)? GB/i })
check((await confirm.count()) === 1, 'the confirmation states what it frees, without the one playing')
await confirm.click()
await settled('the plain row', page.waitForFunction(() => !document.querySelector('[aria-label^="Show downloads of Show One"]:not([aria-label$="Season 2"])'), null, { timeout: 8000 }))
check(calls.length === 0 && (await page.getByRole('button', { name: 'Undo' }).last().isVisible()), 'removing a show can be undone first', calls.join(' | '))
for (let i = 0; i < 80 && calls.length < 2; i++) await page.waitForTimeout(200)
check(calls.toSorted().join(' | ') === 'DELETE a1 | DELETE a3', 'only the ones not playing are deleted', calls.join(' | '))
check((await toggle('Show One').count()) === 0, 'one download left: the show is a plain row again')
check((await toggle('Show One Season 2').count()) === 1, 'the other season is untouched')

calls.length = 0
await page.getByRole('button', { name: 'More for Lone Film episode 1' }).click()
await page.getByRole('menuitem', { name: 'Remove', exact: true }).click()
check((await page.getByRole('button', { name: 'More for Lone Film episode 1' }).count()) === 0 && calls.length === 0, 'a removed episode hides at once, nothing deleted yet')
await page.getByRole('button', { name: 'Undo' }).last().click()
check(await page.getByRole('button', { name: 'More for Lone Film episode 1' }).isVisible(), 'Undo puts it back')
await page.waitForTimeout(11_000)
check(calls.length === 0, 'and nothing is deleted', calls.join(' | '))

await page.getByRole('button', { name: 'Select', exact: true }).click()
await page.getByRole('checkbox', { name: 'Select Lone Film episode 1' }).click()
const bar = page.getByRole('toolbar', { name: 'Selected episodes' })
check(/Remove 1 episode · 1(\.0)? GB/.test(await bar.innerText()), 'the bar says what goes', (await bar.innerText()).replace(/\n/g, ' | '))
await page.getByRole('checkbox', { name: 'Select every download of Show One Season 2' }).click()
await bar.getByRole('button', { name: /^Remove 4 episodes · / }).click()
check(await bar.getByRole('button', { name: 'Remove 4 episodes', exact: true }).isVisible() && calls.length === 0, 'a whole show in the selection asks first')
await bar.getByRole('button', { name: 'Keep' }).click()
await bar.getByRole('button', { name: 'Cancel' }).click()
check((await page.getByRole('checkbox').count()) === 0, 'Cancel leaves select mode')

const notice = page.locator('main').getByRole('status')
check((await notice.count()) === 0, 'no paused notice while the queue runs')
await page.getByRole('button', { name: 'Pause all' }).click()
check(await notice.waitFor({ timeout: 8000 }).then(() => true, () => false), 'pause all says downloads are paused')
check(queueCalls.join(' | ') === 'pause', 'pause all pauses the queue, not one download', queueCalls.join(' | '))
check((await page.getByRole('button', { name: 'Resume downloads' }).count()) === 2, 'the button turns into resume, and the notice offers the same')
await page.screenshot({ path: `${SHOTS}/downloads-paused.png` })
await notice.getByRole('button', { name: 'Resume downloads' }).click()
await settled('the end of the paused notice', notice.waitFor({ state: 'detached', timeout: 8000 }))
check(queueCalls.join(' | ') === 'pause | resume' && (await notice.count()) === 0, 'resume starts it again', queueCalls.join(' | '))

queueCalls.length = 0
await page.locator('li', { hasText: 'Queued Show' }).getByRole('button', { name: 'Download now' }).click()
await page.waitForTimeout(500)
check(queueCalls.length === 1 && /^now .*"animeId":9.*"epKey":"2"/.test(queueCalls[0]), 'download now asks for that episode', queueCalls.join(' | '))
queueCalls.length = 0
const failed = page.locator('li', { hasText: 'no release found' })
check((await failed.count()) === 1, 'a failed episode shows its error')
await failed.getByRole('button', { name: 'Try again' }).click()
await page.waitForTimeout(500)
check(queueCalls.length === 1 && /^retry .*"animeId":9.*"episode":3/.test(queueCalls[0]), 'try again queues that episode again', queueCalls.join(' | '))

const dead7 = page.locator('li', { hasText: /Dead Swarm\s*Episode 7/ })
check((await dead7.count()) === 1, 'a failed download is one row', `${await dead7.count()} rows`)
const dead7Text = (await dead7.first().innerText()).replace(/\n/g, ' | ')
check(/87%/.test(dead7Text) && /gave up after 3 tries/.test(dead7Text) && !/Paused/.test(dead7Text), 'it shows what it got and why it stopped', dead7Text)
check((await dead7.getByRole('button', { name: 'Try again' }).count()) === 1, 'and offers to try again')
check((await dead7.getByRole('progressbar').first().getAttribute('aria-valuenow').catch(() => null)) === '87', 'with its progress bar at 87%')
queueCalls.length = 0
calls.length = 0
await dead7.getByRole('button', { name: 'Remove from queue' }).click()
check(queueCalls.length === 0 && calls.length === 0, 'removing it asks first')
await dead7.getByRole('button', { name: /^Delete / }).click()
await page.waitForTimeout(500)
check(queueCalls.join(' | ') === 'cancel 5 7' && calls.join(' | ') === 'DELETE e7', 'then takes the entry and the bytes', `${queueCalls.join(' | ')} / ${calls.join(' | ')}`)

const dead8 = page.locator('li', { hasText: /Dead Swarm\s*Episode 8/ })
const dead8Text = (await dead8.first().innerText()).replace(/\n/g, ' | ')
check((await dead8.count()) === 1 && /tries again at \d/.test(dead8Text) && /the seeders never answered/.test(dead8Text) && !/Paused/.test(dead8Text),
  'a download waiting for a later try says when and why', dead8Text)
const againText = (await page.locator('li', { hasText: /Started Again\s*Episode 4/ }).first().innerText()).replace(/\n/g, ' | ')
check(!/tries again/.test(againText) && !/no peers sent anything/.test(againText),
  'a download that started again keeps no old retry time', againText)
const dueText = (await page.locator('li', { hasText: /Retry Due\s*Episode 5/ }).first().innerText()).replace(/\n/g, ' | ')
check(/tries again when a download slot frees up/.test(dueText) && !/tries again at/.test(dueText),
  'a retry whose time has passed never shows a time in the past', dueText)

const cards = await page.locator('ul.space-y-2 > li').evaluateAll((rows) =>
  rows
    .filter((li) => getComputedStyle(li).backgroundColor !== 'rgba(0, 0, 0, 0)')
    .map((li) => ({ top: li.getBoundingClientRect().top, bottom: li.getBoundingClientRect().bottom })),
)
const gaps = cards.slice(1).map((c, i) => Math.round(c.top - cards[i].bottom))
check(cards.length >= 4 && gaps.every((g) => g >= 6), 'downloads are separate cards with space between', `${cards.length} cards, gaps ${gaps.join(',')}`)

await toggle('Show One Season 2').click()
const words = await page.locator('ul.space-y-2 button').evaluateAll((buttons) =>
  buttons.map((b) => b.textContent?.trim()).filter((t) => /^(✓ Kept|Keep|Keep all|Change release|Download now|Try again)$/.test(t ?? '')),
)
check(words.length === 0, 'no row action is spelled out as text', words.join(','))
const unnamed = await page.locator('ul.space-y-2 button').evaluateAll((buttons) =>
  buttons.filter((b) => !(b.getAttribute('aria-label') || b.textContent?.trim())).length,
)
check(unnamed === 0, 'every control in the list has a name', `${unnamed} unnamed`)
const rail = await page.locator('ul.space-y-2 button[aria-label^="Keep "], ul.space-y-2 button[aria-label^="Change release"]').evaluateAll((buttons) =>
  buttons.map((b) => b.getBoundingClientRect()).map((r) => `${Math.round(r.width)}x${Math.round(r.height)}`),
)
check(rail.length >= 4 && rail.every((s) => s === '28x28'), 'icons are 28 px squares, the same on every row', [...new Set(rail)].join(','))
await page.setViewportSize({ width: 390, height: 800 })
await page.waitForTimeout(300)
const phone = await page.evaluate(() => ({
  overflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
  keep: [...document.querySelectorAll('ul.space-y-2 button[aria-label^="Keep "]:not([aria-label="Keep all"])')].map((b) => {
    const r = b.getBoundingClientRect()
    return r.width > 0 && r.right <= innerWidth && r.left >= 0
  }),
}))
check(phone.overflow <= 0, 'no horizontal scroll at phone width', `${phone.overflow}px over`)
check(phone.keep.length > 0 && phone.keep.every(Boolean), 'the rail is on screen at phone width, without hover')
await page.screenshot({ path: `${SHOTS}/downloads-phone.png` })

await page.setViewportSize({ width: 1400, height: 900 })
await page.goto(`${BASE}/downloads`, { waitUntil: 'domcontentloaded' })
const lone = page.getByRole('button', { name: 'More for Lone Film episode 1' })
await lone.waitFor({ timeout: 15000 })
await page.evaluate(() => {
  const real = window.fetch
  window.fetch = (input, init) => {
    if (init?.method === 'DELETE') {
      sessionStorage.setItem('yoru.test.sent', JSON.stringify({ url: String(input), keepalive: !!init.keepalive }))
    }
    return real(input, init)
  }
})
await lone.click()
await page.getByRole('menuitem', { name: 'Remove', exact: true }).click()
await page.reload({ waitUntil: 'domcontentloaded' })
const sent = JSON.parse((await page.evaluate(() => sessionStorage.getItem('yoru.test.sent'))) ?? 'null')
check(
  !!sent && sent.url.endsWith('/api/downloads/c1') && sent.keepalive,
  'a removal still waiting on Undo is sent, as a request that outlives the page, when it reloads',
  JSON.stringify(sent),
)

const waits = (animeId, title, episode, more = {}) => ({ animeId, epKey: String(episode), episode, state: 'pending', title, ...more })
items = [
  download('w1', 20, 'Wrong Season', ['1'], { percent: 25, bytesOnDisk: GB / 4, paused: true }),
  download('half', undefined, undefined, [], { name: '[Group] Left Over - 04.mkv', percent: 30, bytesOnDisk: GB * 0.3, paused: true }),
  ...Array.from({ length: 6 }, (_, i) => download(`m${i}`, 30 + i, `Shelf Show ${i + 1}`, ['1'])),
]
queued.splice(
  0,
  queued.length,
  ...[1, 2, 3].map((n) => waits(20, 'Wrong Season', n)),
  waits(21, 'Right Show', 1),
  waits(20, 'Wrong Season', 4, { state: 'failed', error: 'no release found' }),
)
await page.setViewportSize({ width: 390, height: 800 })
await page.reload({ waitUntil: 'domcontentloaded' })
const half = list.locator('> li', { hasText: 'Left Over' })
await settled('the half download', half.waitFor({ timeout: 10_000 }))
check((await sectionAbove(half)) === 'Half downloads', 'a half download of no episode is listed apart, not in the waiting line')

const search = page.getByRole('searchbox', { name: 'Search downloads' })
check(await search.isVisible(), 'a list of many shows can be searched')
await search.fill('wrong sea')
await settled('the narrowed list', list.getByText('Right Show').first().waitFor({ state: 'detached', timeout: 8000 }))
const narrowed = await list.innerText()
check(/Wrong Season/.test(narrowed) && !/Shelf Show|Left Over|Not kept/.test(narrowed), 'which leaves only what matches', narrowed.replace(/\n/g, ' | '))

queueCalls.length = 0
calls.length = 0
await list.getByRole('button', { name: 'More for the waiting episodes of Wrong Season' }).click()
await page.getByRole('menuitem', { name: 'Remove 3 episodes from queue' }).click()
check(queueCalls.length === 0 && calls.length === 0, 'removing a waiting season asks first')
await page.screenshot({ path: `${SHOTS}/downloads-remove-season-phone.png` })
await list.getByRole('button', { name: /^Remove 3 episodes · / }).click()
for (let i = 0; i < 25 && calls.length < 1; i++) await page.waitForTimeout(200)
check(queueCalls.join(' | ') === 'cancel 20 1,2,3' && calls.join(' | ') === 'DELETE w1',
  'then takes its waiting episodes at once with what they got, not the failed one', `${queueCalls.join(' | ')} / ${calls.join(' | ')}`)

await search.fill('zzz')
check(await settled('the empty search', page.getByText('No match in your downloads').waitFor({ timeout: 8000 })), 'a search without a match says so')
await page.getByRole('button', { name: 'Show all' }).click()
check(await settled('the whole list', list.getByText('Right Show').first().waitFor({ timeout: 8000 })), 'Show all brings the list back')

calls.length = 0
await half.getByRole('button', { name: /^Remove / }).click()
check(await settled('the removed row', half.waitFor({ state: 'detached', timeout: 1000 })) && calls.length === 0, 'a half download has a Remove button, with Undo')
for (let i = 0; i < 80 && calls.length < 1; i++) await page.waitForTimeout(200)
check(calls.join(' | ') === 'DELETE half', 'and is then deleted', calls.join(' | '))

await page.setViewportSize({ width: 1280, height: 900 })
items = [
  download('g1', 10, 'Better Copy Show', ['6'], { kept: true }),
  download('g2', 10, 'Better Copy Show', ['6'], { percent: 20, bytesOnDisk: GB * 0.2, paused: true }),
]
queued.splice(0, queued.length, {
  animeId: 10, epKey: '6', episode: 6, state: 'failed', title: 'Better Copy Show', infoHash: 'g2', error: 'gave up after 3 tries',
})
await page.goto(`${BASE}/downloads`, { waitUntil: 'domcontentloaded' })
const both = page.locator('li', { hasText: /Better Copy Show\s*Episode 6/ })
await both.first().waitFor({ timeout: 15_000 })
const bothText = (await both.allInnerTexts()).map((t) => t.replace(/\n/g, ' | '))
check(bothText.length === 2 && bothText.filter((t) => /gave up after 3 tries/.test(t)).length === 1,
  'a better copy that failed leaves the finished one in the list', bothText.join(' // '))

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures ? `\n${failures} FAILED` : '\nall passed')
process.exit(failures ? 1 : 0)
