import { chromium, devices } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const SHOTS = process.env.SHOTS ?? ''
const ANIME = Number(process.env.YORU_ANIME ?? '127230')

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}

const MB = 1 << 20
const part = (epKey, fileIndex, more = {}) => ({
  epKey, fileIndex, size: 354 * MB, done: 354 * MB, complete: true, kept: true, pinned: false, paused: false, ...more,
})
const parts = [
  part('219', 1),
  part('212', 2, { also: ['213'] }),
  part('217', 3, { also: ['218'] }),
  part('222', 4, { also: ['223', '224'] }),
  part('230', 5, { also: ['231'], done: 90 * MB, complete: false }),
]
const items = [
  {
    infoHash: 'aaaa', animeId: 1, title: 'Long Show', name: '[Group] Long Show', group: 'Group', state: 'live',
    episodes: parts.flatMap((p) => [p.epKey, ...(p.also ?? [])]), episode: '',
    totalBytes: 5 * 354 * MB, bytesOnDisk: 4 * 354 * MB, percent: 85, kept: true, pinned: false, mbps: 5, peers: 7, files: 9, parts,
  },
  {
    infoHash: 'bbbb', animeId: 2, title: 'Other Show', name: 'Other Show 01-02.mkv', group: 'Group', state: 'live',
    episodes: ['1', '2'], episode: '1, 2', totalBytes: 354 * MB, bytesOnDisk: 354 * MB, percent: 100, kept: true, pinned: false,
    files: 1, parts: [part('1', 0, { also: ['2'] })],
  },
]
const still = 'data:image/gif;base64,R0lGODlhAQABAIAAAMLCwgAAACH5BAAAAAAALAAAAAABAAEAAAICRAEAOw=='
const ep = (number, titleEn, more = {}) => [number, { number, titleEn, still, ...more }]
const shows = {
  1: {
    stills: true,
    episodes: Object.fromEntries([
      ep(219, 'A Gathering'),
      ep(212, 'Mushrooms and Bears (Part 1)', { watched: true }), ep(213, 'Mushrooms and Bears (Part 2)'),
      ep(217, 'A Locked Secret (Part 1)', { watched: true }), ep(218, 'A Locked Secret (Part 2)', { watched: true }),
      ep(222, 'No Mermaids (Part 1: The First)'), ep(223, 'No Mermaids (Part 2: The Second)'), ep(224, 'No Mermaids (Part 3: The Third)'),
      ep(230, 'One Tale'), ep(231, 'Another Tale'),
    ]),
  },
  2: { stills: true, episodes: Object.fromEntries([ep(1, 'Start'), ep(2, 'What Happens', { spoiler: true })]) },
}

const browser = await chromium.launch()
const errors = []
const open = async (options) => {
  const page = await browser.newPage(options)
  page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))
  await page.route('**/api/download/queue', (route) => route.fulfill({ json: { items: [], waiting: {}, paused: false } }))
  await page.route('**/api/episodes/downloads', (route) => route.fulfill({ json: { shows } }))
  return page
}

for (const [size, options] of [['wide', { viewport: { width: 1440, height: 1200 } }], ['phone', devices['iPhone 13']]]) {
  const page = await open(options)
  await page.route('**/api/downloads', (route) => route.fulfill({ json: { items, count: items.length } }))
  await page.goto(`${BASE}/downloads`, { waitUntil: 'domcontentloaded' })
  const main = page.locator('main')
  await main.getByText('Long Show').first().waitFor({ timeout: 15_000 })
  const group = page.getByRole('button', { name: /downloads of Long Show$/ })
  if (await group.count()) await group.first().click()
  const row = (text) => main.locator('li', { hasText: text }).last()
  await row('Episodes 212–213').waitFor({ timeout: 10_000 })
  const words = async (text) => (await row(text).innerText()).replace(/\s+/g, ' ')

  const two = await words('Episodes 212–213')
  check(/Episodes 212–213 · Mushrooms and Bears(?! \()/.test(two), `${size}: two parts share one title`, two)
  check(/1 of 2 watched · Both in one video/.test(two), `${size}: it says how much is watched and that it is one video`)
  check((await row('Episodes 212–213').locator('img').count()) === 1, `${size}: the row has its picture`)
  const link = row('Episodes 212–213').getByRole('link', { name: /^Play/ }).first()
  check((await link.getAttribute('href')) === '/watch/1/213', `${size}: play opens the episode not watched yet`)
  const seen = await words('Episodes 217–218')
  check(/Watched · Both in one video/.test(seen), `${size}: watched only when both are`, seen)
  const three = await words('Episodes 222–224')
  check(/No Mermaids · ?.*All 3 in one video|No Mermaids All 3 in one video/.test(three), `${size}: three episodes in one`, three)
  check(!/one video/.test(await words('Episode 219')), `${size}: an ordinary episode says nothing about it`)
  const coming = await words('Episodes 230–231')
  check(/One Tale \+ Another Tale/.test(coming) && /Both in one video/.test(coming), `${size}: one still downloading says it too`, coming)
  const other = await words('Episodes 1–2')
  check(/Start/.test(other) && !/What Happens/.test(other), `${size}: a hidden title stays hidden`, other)
  const over = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)
  check(over <= 0, `${size}: nothing is wider than the screen`)
  if (SHOTS) await page.screenshot({ path: `${SHOTS}/one-video-${size}.png`, fullPage: true })
  await page.close()
}

const watched = [
  [2, 'This video also holds episode 3.'],
  [3, 'In one video with episode 2, which plays first.'],
]
for (const [number, note] of watched) {
  const page = await open({ viewport: { width: 1440, height: 1200 } })
  await page.route('**/api/downloads', (route) =>
    route.fulfill({
      json: { items: [{ ...items[1], infoHash: 'vvvv', animeId: ANIME, parts: [part('2', 0, { also: ['3'] })] }], count: 1 },
    }),
  )
  await page.route('**/api/upnext/after**', (route) => route.fulfill({ json: { fromList: false } }))
  await page.route(/\/api\/play(\?|$)/, (route) =>
    route.fulfill({ json: { infoHash: 'vvvv', fileIndex: 0, source: 'torrent', title: 'Other Show 01-02.mkv', url: '' } }),
  )
  await page.goto(`${BASE}/watch/${ANIME}/${number}`, { waitUntil: 'domcontentloaded' })
  const said = await page.getByText(note).waitFor({ timeout: 15_000 }).then(() => true, () => false)
  check(said, `the page of episode ${number} says: ${note}`)
  const goes = (name) => page.getByRole('button', { name }).first().waitFor({ timeout: 10_000 }).then(() => true, () => false)
  check(await goes(/Next: Episode 4/), `after episode ${number} comes the next video`)
  check(await goes(/Episode 1$/), `before episode ${number} comes the video before`)
  if (SHOTS) await page.screenshot({ path: `${SHOTS}/one-video-watch-${number}.png` })
  await page.close()
}

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures === 0 ? 'all passed' : `${failures} failed`)
process.exit(failures === 0 ? 0 : 1)
