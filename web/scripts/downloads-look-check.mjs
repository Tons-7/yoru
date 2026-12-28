import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const SHOTS = process.env.SHOTS ?? '.'

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}
const until = async (fn, ms = 5000) => {
  for (const end = Date.now() + ms; Date.now() < end; await new Promise((r) => setTimeout(r, 100))) {
    if (await fn().catch(() => false)) return true
  }
  return false
}

const GB = 1 << 30
const LONG = 'A Very Long Show Name That Goes On For Three Hundred Years And Then Some More'
const S2 = `${LONG} Season 2`
const download = (infoHash, animeId, title, ep, more = {}) => ({
  infoHash, animeId, title, name: `[Group] ${title} - ${ep} [1080p].mkv`, episode: String(ep), episodes: [String(ep)],
  totalBytes: GB, bytesOnDisk: GB, percent: 100, pinned: false, kept: true, state: 'paused',
  group: 'Group', resolution: '1080p', codec: 'H264', ...more,
})
const items = [
  download('s8', 1, S2, 8, { percent: 22, bytesOnDisk: GB * 0.22, state: 'live', mbps: 7.7, peers: 6 }),
  download('s1', 1, S2, 1),
  download('s2', 1, S2, 2),
  download('s3', 1, S2, 3),
  download('f1', 2, LONG, 1),
  download('f2', 2, LONG, 2),
  download('b1', 3, 'Bare Show', 1),
  download('b2', 3, 'Bare Show', 2),
]
const q = (animeId, title, ep, state = 'pending') => ({ animeId, epKey: String(ep), episode: ep, season: 0, state, title })
const queued = [
  q(1, S2, 8, 'active'), q(1, S2, 9), q(1, S2, 10), q(4, 'Between', 1), q(1, S2, 11), q(1, S2, 12),
]
const pixel = 'data:image/gif;base64,R0lGODlhAQABAIAAAMLCwgAAACH5BAAAAAAALAAAAAABAAEAAAICRAEAOw=='
const ep = (n, more = {}) => ({ number: n, titleEn: `Title of ${n}`, still: pixel, ...more })
let shows = {
  1: {
    stills: true,
    episodes: {
      1: ep(1, { watched: true }), 2: ep(2, { position: 340, duration: 1000 }), 3: ep(3, { still: undefined }), 8: ep(8),
      9: ep(9, { spoiler: true }), 10: ep(10, { spoiler: true }), 11: ep(11), 12: ep(12),
    },
  },
  2: { stills: true, episodes: { 1: ep(1), 2: ep(2, { spoiler: true }) } },
  3: { stills: false, episodes: { 1: { number: 1 }, 2: { number: 2 } } },
}

const browser = await chromium.launch()
const page = await browser.newPage({ viewport: { width: 1440, height: 1400 } })
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))
const arranged = []
await page.route('**/api/download/queue', (route) => route.fulfill({ json: { items: queued, waiting: {}, paused: false } }))
await page.route('**/api/downloads', (route) => route.fulfill({ json: { items, count: items.length } }))
await page.route('**/api/episodes/downloads', (route) => route.fulfill({ json: { shows } }))
await page.route('**/api/download/queue/arrange', (route) => {
  const v = JSON.parse(route.request().postData())
  arranged.push(v)
  if (v.target) {
    const moving = queued.find((x) => x.animeId === v.animeId && x.epKey === v.epKey)
    queued.splice(queued.indexOf(moving), 1)
    const to = queued.findIndex((x) => x.animeId === v.target.animeId && x.epKey === v.target.epKey)
    queued.splice(v.action === 'after' ? to + 1 : to, 0, moving)
  }
  return route.fulfill({ json: { moved: true } })
})

await page.goto(`${BASE}/downloads`, { waitUntil: 'domcontentloaded' })
const main = page.locator('main')
const list = main.locator('ul.space-y-2')
await main.getByText('Title of 8').waitFor({ timeout: 10_000 })

const active = list.locator('> li', { hasText: 'Downloading · 22%' })
check(/Episode 8 · Title of 8/.test(await active.innerText()), 'the episode has its own line', (await active.innerText()).replace(/\n/g, ' | '))
check(/225\.3 MB of 1\.0 GB · 7\.7 Mbps · 6 peers · 1080p · Group · H\.264/.test(await active.innerText()), 'and the release sits with the numbers')
const cut = await active.getByText('Episode 8').evaluate((el) => {
  const p = el.closest('p')
  return p.scrollWidth > p.clientWidth || p.scrollHeight > p.clientHeight + 1
})
check(!cut, 'it is never cut off')
const left = await active.evaluate((li) => {
  const first = li.querySelector('a, img, span')
  return Math.round(first.getBoundingClientRect().left - li.getBoundingClientRect().left)
})
check(left <= 14, 'no empty column before the picture', `${left}px`)
check((await active.getByRole('link', { name: /^Play / }).getAttribute('href')) === '/watch/1/8', 'its picture plays it')

const runs = list.locator('> li', { has: page.getByRole('list', { name: S2, exact: true }) })
check((await runs.count()) === 2, 'the show waits in two cards, split by the one between', String(await runs.count()))
check(((await runs.first().innerText()).match(/Season 2/g) ?? []).length === 1, 'each card says the show once')
check(/2 episodes/.test(await runs.first().innerText()), 'and how many wait')
check(!/in line|Next in line/.test(await list.innerText()), 'rows do not spell out their place in line')
const grips = list.getByRole('button', { name: /^Drag to reorder/ })
const places = await grips.evaluateAll((els) => els.map((e) => e.getAttribute('aria-label')?.match(/(\d+)\w\w in line/)?.[1]))
check(places.join(',') === '1,2,3,4,5', 'places run on across the cards, told to screen readers', places.join(','))
check((await grips.allInnerTexts()).every((t) => t.trim() === ''), 'no numbers drawn beside the rows')
const gripBox = await grips.first().boundingBox()
check(gripBox.width >= 44 && gripBox.height >= 44, 'the drag grip is a 44px target', JSON.stringify(gripBox))
check(((await list.innerText()).match(/Next up/g) ?? []).length === 1, 'only the first in line says Next up')

const nine = list.locator('li li', { hasText: 'Episode 9' })
check(/Title hidden/.test(await nine.innerText()) && !/Title of 9/.test(await nine.innerText()), 'a spoiler title is hidden')
check(/blur/.test((await nine.locator('img').getAttribute('class')) ?? ''), 'and its picture blurred')
await nine.getByRole('button', { name: /^Show the title and picture of / }).click()
check(await until(() => nine.innerText().then((t) => /Title of 9/.test(t))), 'clicking the picture shows both')
check(!/blur/.test((await nine.locator('img').getAttribute('class')) ?? ''), 'the picture sharp')
const ten = list.locator('li li', { hasText: 'Episode 10' })
await ten.getByRole('button', { name: 'Title hidden' }).click()
check(await until(() => ten.innerText().then((t) => /Title of 10/.test(t))), 'so does clicking the words')
await ten.getByRole('button', { name: /^More for / }).click()
await page.getByRole('menuitem', { name: 'Hide title and picture' }).click()
check(await until(() => ten.innerText().then((t) => /Title hidden/.test(t))), 'and the menu hides it again')

await list.getByRole('button', { name: `Show downloads of ${S2}`, exact: true }).click()
const card = list.locator('> li', { has: page.getByRole('button', { name: `Hide downloads of ${S2}`, exact: true }) })
check(/3 episodes · 3\.0 GB · 1 watched/.test(await card.innerText()), 'the show counts what is watched', (await card.innerText()).replace(/\n/g, ' | ').slice(0, 160))
const kept = (n) => card.locator('li', { hasText: `Episode ${n}` })
check(/Watched · 1080p/.test(await kept(1).innerText()), 'a watched episode says so')
check(/34% watched · 1080p/.test(await kept(2).innerText()), 'a started one says how far')
check((await kept(3).locator('img').count()) === 0 && /^\s*3\b/.test(await kept(3).innerText()), 'a missing picture shows the number')
check((await kept(1).getByRole('link', { name: /^Play / }).getAttribute('href')) === '/watch/1/1', 'the row plays it')
const widths = await card.locator('li .aspect-video').evaluateAll((els) => els.map((e) => Math.round(e.getBoundingClientRect().left)))
check(new Set(widths).size === 1, 'the pictures line up', widths.join(','))

await list.getByRole('button', { name: `Show downloads of ${LONG}`, exact: true }).click()
const other = list.locator('> li', { has: page.getByRole('button', { name: `Hide downloads of ${LONG}`, exact: true }) })
check((await other.getByRole('link', { name: /^Play .* episode 2$/ }).getAttribute('href')) === '/watch/2/2', 'a hidden episode on disk still plays from its picture')
await other.getByRole('button', { name: 'Title hidden' }).click()
check(await until(() => other.innerText().then((t) => /Title of 2/.test(t))), 'and shows its title when asked')

await list.getByRole('button', { name: 'Show downloads of Bare Show' }).click()
const bare = list.locator('> li', { has: page.getByRole('button', { name: 'Hide downloads of Bare Show' }) })
check((await bare.locator('.aspect-video').count()) === 0, 'a show with no pictures uses number tiles')
check(/^1\s+Episode 1\s/.test(await bare.locator('li').first().innerText()), 'with the number and the episode', (await bare.locator('li').first().innerText()).replace(/\n/g, ' | '))

const free = page.getByRole('region', { name: 'Free up space' })
const names = await free.locator('li p:first-child').evaluateAll((ps) => ps.filter((p) => p.scrollWidth > p.clientWidth).length)
check(names === 0 && (await free.innerText()).includes(S2), 'show names in Free up space are whole, so two seasons differ', String(names))
check((await page.getByRole('link', { name: 'More in Settings' }).getAttribute('href')) === '/settings?tab=Storage', 'More in Settings opens Settings')
const tidy = page.getByRole('region', { name: 'Auto tidy on the PC' })
const tidyRows = async () => Promise.all(['Auto-delete watched', 'Budget'].map((name) => tidy.getByRole('combobox', { name }).boundingBox()))
const rule = tidy.getByRole('combobox', { name: 'Auto-delete watched' })
const ring = () => rule.evaluate((el) => el.matches(':focus-visible'))
const [ruleBox, budgetBox] = await tidyRows()
const tidyBox = await tidy.boundingBox()
check(ruleBox.width === budgetBox.width && ruleBox.x === budgetBox.x && ruleBox.width > tidyBox.width - 40 && ruleBox.height >= 44,
  'both tidy settings are full-width rows of one size', JSON.stringify({ ruleBox, budgetBox }))
await rule.click()
await page.getByRole('option', { name: 'Right after watching' }).waitFor()
await page.mouse.click(5, 5)
check(await until(async () => (await page.getByRole('listbox').count()) === 0), 'a click elsewhere closes the choices')
check(!(await ring()), 'and leaves no outline on the row after a mouse')
await rule.focus()
await page.keyboard.press('ArrowDown')
await page.getByRole('option', { name: 'Right after watching' }).waitFor()
await page.keyboard.press('Escape')
check(await until(ring), 'with the keyboard the row gets its outline back')
await tidy.screenshot({ path: `${SHOTS}/downloads-tidy.png` })
await page.screenshot({ path: `${SHOTS}/downloads-look.png`, fullPage: true })

await page.getByRole('button', { name: 'Select', exact: true }).click()
await card.getByRole('checkbox', { name: new RegExp('episode 1$') }).click()
check(page.url().endsWith('/downloads'), 'picking a row in select mode does not play it')
check((await card.getByRole('link', { name: /^Play / }).count()) === 0, 'no play links while selecting')
await page.getByRole('button', { name: 'Done', exact: true }).click()

const grip = await list.locator('li li', { hasText: 'Episode 12' }).getByRole('button', { name: /^Drag/ }).boundingBox()
const target = await nine.getByRole('button', { name: /^Drag/ }).boundingBox()
await page.mouse.move(grip.x + grip.width / 2, grip.y + grip.height / 2)
await page.mouse.down()
await page.mouse.move(grip.x + grip.width / 2, grip.y - 10, { steps: 5 })
await page.mouse.move(target.x + target.width / 2, target.y + 4, { steps: 25 })
await page.screenshot({ path: `${SHOTS}/downloads-look-drag.png` })
await page.mouse.up()
check(await until(async () => arranged.length === 1), 'dragging across cards moves one episode', JSON.stringify(arranged))
check(arranged[0]?.epKey === '12' && arranged[0]?.target?.epKey === '9' && arranged[0]?.action === 'before', 'to where it was dropped', JSON.stringify(arranged[0]))
check(await until(() => runs.first().innerText().then((t) => /3 episodes/.test(t) && t.indexOf('Episode 12') < t.indexOf('Episode 9'))), 'and the cards regroup')

const fold = (show, section = 'waiting') => page.getByRole('button', { name: `Hide ${section} episodes of ${show}`, exact: true })
const unfold = (show, section = 'waiting') => page.getByRole('button', { name: `Show ${section} episodes of ${show}`, exact: true })
queued.splice(0, queued.length, q(1, S2, 8, 'active'), q(4, 'Between', 1), q(1, S2, 9), q(1, S2, 10), q(1, S2, 11), q(5, 'Last Show', 1), q(6, 'Broken', 1, 'failed'), q(6, 'Broken', 2, 'failed'))
await page.reload({ waitUntil: 'domcontentloaded' })
await fold(S2).waitFor({ timeout: 10_000 })
check((await fold('Broken', 'failed').count()) === 1, 'waiting and failed cards start open, with an arrow')
await fold(S2).focus()
await page.keyboard.press('Enter')
check(await until(() => unfold(S2).isVisible()), 'the arrow folds the card')
check(await unfold(S2).evaluate((el) => el === document.activeElement), 'and keeps the focus')
const folded = list.locator('> li', { has: unfold(S2) })
check(/3 episodes · 2 to 4 in line/.test(await folded.innerText()), 'folded, it says where it waits', (await folded.innerText()).replace(/\n/g, ' | '))
check(await until(async () => (await folded.locator('li').count()) === 0, 1000), 'and lists nothing')
check((await folded.getByRole('link').getAttribute('href')) === '/anime/1', 'its poster opens the show')
await page.screenshot({ path: `${SHOTS}/downloads-look-folded.png` })

const gripOf = (text) => list.locator('> li', { hasText: text }).getByRole('button', { name: /^Drag/ })
const dragOnto = async (text, place) => {
  await page.waitForTimeout(300)
  const at = await gripOf(text).boundingBox()
  const to = await folded.boundingBox()
  arranged.length = 0
  await page.mouse.move(at.x + at.width / 2, at.y + at.height / 2)
  await page.mouse.down()
  await page.mouse.move(at.x + at.width / 2, at.y + at.height / 2 + (to.y > at.y ? 12 : -12), { steps: 4 })
  await page.mouse.move(at.x + at.width / 2, to.y + to.height / 2, { steps: 20 })
  await page.mouse.up()
  await until(async () => arranged.length === 1)
  const got = arranged[0]
  check(got?.action === place.action && got?.target?.epKey === place.epKey && got?.target?.animeId === 1, place.label, JSON.stringify(got))
}
await dragOnto('Last Show', { action: 'before', epKey: '9', label: 'dropped on a folded card from below, it goes before all of it' })
check(await until(() => folded.innerText().then((t) => /3 to 5 in line/.test(t))), 'and the card says its new place', (await folded.innerText()).replace(/\n/g, ' | '))
await dragOnto('Between', { action: 'after', epKey: '11', label: 'from above, after all of it' })
check(await until(() => folded.innerText().then((t) => /2 to 4 in line/.test(t))), 'and the card moves up', (await folded.innerText()).replace(/\n/g, ' | '))
check((await folded.count()) === 1, 'it stays folded')
await folded.getByRole('button', { name: new RegExp('^' + S2) }).click()
check(await until(() => fold(S2).isVisible()), 'clicking the name opens it again')
check((await list.locator('li li', { hasText: 'Episode 11' }).count()) === 1, 'with its episodes')
await fold('Broken', 'failed').click()
check(await until(() => list.locator('> li', { has: unfold('Broken', 'failed') }).innerText().then((t) => /2 episodes/.test(t) && !/in line/.test(t))), 'a failed card folds too, without a place')

const again = async (...next) => {
  queued.splice(0, queued.length, ...next)
  await page.reload({ waitUntil: 'domcontentloaded' })
}
await again(q(1, S2, 8, 'active'), q(1, S2, 9), q(1, S2, 10), q(4, 'Between', 1), q(1, S2, 11), q(1, S2, 12), q(1, S2, 13))
await fold(S2).first().waitFor({ timeout: 10_000 })
await fold(S2).nth(1).click()
check(await until(() => unfold(S2).count().then((n) => n === 1)), 'the second card of a show folds on its own')
queued.splice(0, queued.length, q(1, S2, 8, 'active'), q(4, 'Between', 1), q(1, S2, 12), q(1, S2, 13))
check(await until(() => list.locator('> li', { has: unfold(S2) }).innerText().then((t) => /2 episodes · 2 to 3 in line/.test(t)), 20_000), 'and stays folded when the first is gone and its own first starts', await list.innerText().then((t) => t.slice(0, 300).replace(/\n/g, ' | ')))
queued.splice(0, queued.length, q(1, S2, 8, 'active'), q(1, S2, 10), q(1, S2, 12), q(1, S2, 13))
check(await until(() => fold(S2).isVisible(), 20_000), 'a card with an episode you did not fold opens')

queued.splice(0, queued.length, q(7, 'Net Trouble', 1, 'failed'))
queued[0].error = `search: Get "https://feed.example/json?q=${'Some+Very+Long+Show+Title+'.repeat(4)}Season+2+-+08": context deadline exceeded`
await page.reload({ waitUntil: 'domcontentloaded' })
await page.setViewportSize({ width: 390, height: 844 })
await list.getByText('context deadline exceeded').waitFor({ timeout: 10_000 })
check((await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)) <= 0, 'a long address in an error does not widen a phone')
const within = await list.getByText('context deadline exceeded').evaluate((el) => el.scrollWidth <= el.clientWidth)
check(within, 'it wraps')
await page.setViewportSize({ width: 1440, height: 1400 })

await again(q(1, S2, 8, 'active'), q(1, S2, 12), q(1, S2, 9), q(1, S2, 10), q(4, 'Between', 1), q(1, S2, 11))
await list.getByRole('button', { name: `Show downloads of ${S2}`, exact: true }).click()
await fold(S2).waitFor({ timeout: 10_000 })
await page.setViewportSize({ width: 390, height: 844 })
await page.waitForTimeout(400)
check((await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)) <= 0, 'no sideways scroll on a phone')
const cutNames = await list.locator('[class*="line-clamp"]').evaluateAll((els) => els.filter((e) => e.scrollHeight > e.clientHeight + 1 && /Season 2/.test(e.textContent)).length)
check(cutNames === 0, 'the season is never cut off a name on a phone', String(cutNames))
const head = list.locator('> li', { has: page.getByRole('button', { name: `Hide downloads of ${S2}`, exact: true }) })
check(!(await head.getByRole('button', { name: 'Keep all' }).isVisible()), 'a show header leaves room for its name')
await head.getByRole('button', { name: `More for ${S2}`, exact: true }).click()
check((await page.getByRole('menuitem').allInnerTexts()).includes('Stop keeping all'), 'and keeps that choice in its menu')
await page.keyboard.press('Escape')
const row = list.locator('li li', { hasText: 'Episode 12' })
check((await row.getByRole('button', { name: /^(Change release|Download now|Remove from queue)/ }).count()) === 0, 'a waiting row on a phone keeps its actions in one menu')
check((await row.boundingBox()).height <= 100, 'so it stays short', `${Math.round((await row.boundingBox()).height)}px`)
await row.getByRole('button', { name: /^More for / }).click()
const offered = await page.getByRole('menuitem').allInnerTexts()
check(['Change release', 'Download now', 'Pause', 'Remove from queue'].every((x) => offered.includes(x)), 'which has them all', offered.join(', '))
await page.keyboard.press('Escape')
await page.screenshot({ path: `${SHOTS}/downloads-look-phone.png`, fullPage: true })

const goesAt = Date.now() + 52 * 60_000
items.splice(0, items.length, download('r4', 5, 'Ready Show', 4, { percent: 2, bytesOnDisk: GB * 0.02, kept: false, paused: true, readiedUntil: goesAt }))
shows = { ...shows, 5: { stills: true, episodes: { 4: ep(4) } } }
queued.splice(0, queued.length)
await page.setViewportSize({ width: 1440, height: 1400 })
await page.reload({ waitUntil: 'domcontentloaded' })
const ready = list.locator('li', { hasText: 'Ready Show' }).first()
check(await until(() => ready.isVisible(), 10_000) && await list.getByText('Loaded ahead', { exact: true }).isVisible()
  && await list.getByText('Next episodes with their start loaded, so they play at once.').isVisible(),
  'a download Yoru added only for a fast start sits under Loaded ahead, saying why')
check(!(await list.getByText('Waiting', { exact: true }).isVisible()) && !(await page.getByText('1 waiting').isVisible()),
  'not in the waiting line or its count')
const when = new Date(goesAt).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })
const readyText = await ready.innerText()
check(readyText.includes(`Starts at once · removed at ${when} if not watched`) && !/paused/i.test(readyText),
  'and says when it goes if not watched, not just paused', readyText.replace(/\n/g, ' | '))
check(await ready.getByRole('button', { name: 'Resume download' }).isVisible() && await ready.getByRole('button', { name: 'Keep Ready Show' }).isVisible(),
  'and offers to download it in full or keep it')
await page.screenshot({ path: `${SHOTS}/downloads-loaded-ahead.png` })
await page.setViewportSize({ width: 390, height: 844 })
await page.waitForTimeout(400)
check(await list.getByText('Loaded ahead', { exact: true }).isVisible()
  && (await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)) <= 0,
  'on a phone too, without widening the page')
const phoneArt = await ready.getByRole('link', { name: /^Play / }).first().boundingBox()
const phoneStatus = await ready.locator('p:visible', { hasText: 'Starts at once' }).boundingBox()
const phoneTitle = await ready.getByText('Ready Show', { exact: true }).boundingBox()
check(!!phoneArt && !!phoneStatus && phoneStatus.y >= phoneArt.y + phoneArt.height - 1 && phoneStatus.x <= phoneArt.x + 1
  && phoneTitle.y >= phoneArt.y && phoneTitle.y + phoneTitle.height <= phoneArt.y + phoneArt.height,
  'on a phone the details run full width under the picture, leaving no gap beside it',
  JSON.stringify({ art: phoneArt, status: phoneStatus, title: phoneTitle }))
await page.screenshot({ path: `${SHOTS}/downloads-loaded-ahead-phone.png` })

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures ? `\n${failures} FAILED` : '\nall passed')
process.exit(failures ? 1 : 0)
