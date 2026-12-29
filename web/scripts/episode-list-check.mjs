import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const SHOTS = process.env.SHOTS ?? '.'
const LONG = 993
const SHORT = 994
const MIXED = 995
const COUNT = 1180
const RULED = 996
const FILLER = new Set([160, 161, 165, 169, 175, 179, 180, 181, 182, 183, 184, 185, 186, 187, 196, 197, 198])

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}
const until = async (fn, ms = 8000) => {
  const end = Date.now() + ms
  while (Date.now() < end) {
    if (await Promise.resolve().then(fn).catch(() => false)) return true
    await new Promise((r) => setTimeout(r, 100))
  }
  return false
}
const attempt = async (label, fn) => {
  try {
    await fn()
  } catch (err) {
    check(false, label, String(err.message).split('\n')[0])
  }
}

const episode = (animeId, number, watched) => ({
  animeId, epKey: String(number), number, display: number, titleEn: `Case ${String.fromCharCode(97 + (number % 26))} number`,
  airDate: 900_000_000 + number * 604_800, runtime: 24, recap: false, watched, onDisk: number === 170, found: true,
})
const withFiller = (id) => Array.from({ length: 240 }, (_, i) => ({
  ...episode(id, i + 1, true),
  filler: FILLER.has(i + 1) ? 'filler' : i + 1 === 172 ? 'mixed' : 'manga-canon',
  recap: i + 1 === 173,
}))
const shows = {
  [LONG]: Array.from({ length: COUNT }, (_, i) => episode(LONG, i + 1, true)),
  [SHORT]: Array.from({ length: 10 }, (_, i) => episode(SHORT, i + 1, i < 3)),
  [MIXED]: withFiller(MIXED),
  [RULED]: withFiller(RULED),
}

const browser = await chromium.launch()
const errors = []
async function open(id, viewport, touch = false) {
  const context = await browser.newContext({ viewport, hasTouch: touch, isMobile: touch, deviceScaleFactor: touch ? 2 : 1 })
  const page = await context.newPage()
  page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))
  const sent = []
  const items = shows[id]
  const progress = items.filter((e) => e.watched).length
  await page.route(`**/api/anime/${id}`, (route) => route.fulfill({ json: {
    anime: { id, title: { romaji: 'Long Show' }, format: 'TV', status: 'FINISHED', episodes: items.length, genres: [] },
    title: 'Long Show', episodeCount: items.length, progress, listStatus: 'CURRENT',
  } }))
  await page.route(`**/api/episodes?id=${id}`, (route) => route.fulfill({ json: { count: items.length, items } }))
  await page.route(`**/api/franchise?id=${id}`, (route) => route.fulfill({ json: { rootId: id, related: [], seasons: [] } }))
  await page.route('**/api/download/episodes', (route) => {
    sent.push(JSON.parse(route.request().postData() ?? '{}'))
    return route.fulfill({ json: { queued: sent.at(-1).episodes.length } })
  })
  await page.route('**/api/download', (route) => {
    sent.push(JSON.parse(route.request().postData() ?? '{}'))
    return route.fulfill({ json: { queued: true } })
  })
  await page.goto(`${BASE}/anime/${id}`, { waitUntil: 'domcontentloaded' })
  const row = (n) => page.locator(`li[data-episode="${n}"]`)
  await until(() => row(1).isVisible(), 20_000)
  const search = page.getByRole('searchbox', { name: 'Search episodes' }).or(page.getByRole('textbox', { name: 'Search episodes' })).first()
  const seen = (locator) =>
    locator.evaluate((el) => {
      const box = el.getBoundingClientRect()
      const at = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2)
      return box.top >= 0 && box.bottom <= innerHeight && (el === at || el.contains(at))
    })
  const still = async () => {
    let last = -1
    await until(async () => {
      const y = await page.evaluate(() => scrollY)
      const same = y === last
      last = y
      return same
    })
  }
  return {
    page, context, sent, row, search, seen, still,
    select: page.locator('[data-select-episodes]'),
    bar: page.getByRole('toolbar', { name: 'Selected episodes' }),
    wheel: async (y) => {
      await page.evaluate((by) => window.scrollBy(0, by), y)
      await still()
    },
  }
}

async function wide() {
  const { page, context, sent, row, search, seen, still, select, bar, wheel } = await open(LONG, { width: 1440, height: 900 })
  const pager = page.getByRole('navigation', { name: 'Episode pages', exact: true })

  await attempt('the bar follows the list', async () => {
    await wheel(2500)
    check(await seen(select), 'far down the list, Select is still on screen')
    check(await seen(search), 'and so is the search')
    check((await pager.isVisible()) && (await seen(pager)), 'and so is the page picker')
  })

  await attempt('typing 167', async () => {
    await search.fill('167')
    check(await until(async () => (await row(167).isVisible()) && (await seen(row(167)))), 'typing 167 goes to episode 167')
    await still()
    check((await row(151).count()) === 1 && (await row(200).count()) === 1, 'in its own page, 151 to 200')
    const [box, page1] = [await row(167).boundingBox(), await pager.innerText()]
    check(box.y > 100 && box.y < 700, 'near the middle of the window', String(box.y))
    check(/151 to 200/.test(page1), 'and the page picker says so', page1.replace(/\s+/g, ' '))
    check((await row(167).evaluate((el) => getComputedStyle(el).outlineStyle)) !== 'none', 'the episode is marked')
    check(await search.evaluate((el) => el === document.activeElement), 'the search keeps the keyboard')
    await page.screenshot({ path: `${SHOTS}/episodes-found.png` })
    await search.fill('')
    await still()
    check((await row(167).count()) === 1, 'clearing the search stays on that page')
  })

  await attempt('typing 166-185', async () => {
    await search.fill('166-185')
    const pick = page.locator('[data-episode-bar]').getByRole('button', { name: 'Select 20' })
    check(await until(() => pick.isVisible()), 'typing 166-185 finds those twenty')
    check((await page.locator('li[data-episode]').count()) === 20, 'and lists only them')
    check(await until(() => seen(row(166))), 'from the first one')
    await page.waitForTimeout(500)
    await page.screenshot({ path: `${SHOTS}/episodes-range.png` })
    const before = (await row(166).boundingBox()).y
    await pick.click()
    const go = bar.getByRole('button', { name: 'Download 20' })
    check(await until(() => go.isVisible()), 'one press selects them')
    await page.waitForTimeout(400)
    check(Math.abs((await row(166).boundingBox()).y - before) < 2, 'and the list stays where it was')
    await page.screenshot({ path: `${SHOTS}/episodes-range-picked.png` })
    await go.click()
    check(await until(() => sent.length === 1), 'one more downloads them')
    const got = sent[0]?.episodes ?? []
    check(got.length === 20 && got[0] === 166 && got[19] === 185, 'the right ones, in order', got.join())
    check(await until(async () => !(await bar.isVisible())), 'and the selection ends')
    await search.fill('')
  })

  await attempt('messages', async () => {
    await search.fill('9999')
    check(await until(() => page.getByText('There is no episode 9999.').isVisible()), 'a number the show lacks says so')
    await search.fill('case b')
    check(await until(() => page.getByText(/\d+ episodes found/).isVisible()), 'a title search says how many it found')
    await search.fill('')
    await page.locator('[role="radiogroup"][aria-label="Show episodes"]').getByRole('radio', { name: 'Downloaded' }).click()
    await search.fill('167')
    check(await until(() => page.getByText("Episode 167 isn't in Downloaded.").isVisible()), 'an episode the filter leaves out says so')
    await page.getByRole('button', { name: 'Show all', exact: true }).click()
    check(await until(async () => (await row(167).isVisible()) && (await seen(row(167)))), 'and Show all goes to it')
  })

  await attempt('selecting from a row', async () => {
    await search.fill('')
    await still()
    await page.getByRole('button', { name: 'More for episode 168', exact: true }).click()
    const before = (await row(168).boundingBox()).y
    await page.getByRole('menuitem', { name: 'Select', exact: true }).click()
    const go = (n) => bar.getByRole('button', { name: `Download ${n}`, exact: true })
    check(await until(() => go(1).isVisible()), "an episode's menu starts a selection with it")
    check(Math.abs((await row(168).boundingBox()).y - before) < 2, 'without moving the list')
    await bar.getByRole('button', { name: 'Pick 12 episodes from 168' }).click()
    check(await until(() => go(12).isVisible()), '12 picks the next twelve')
    await bar.getByRole('button', { name: 'Pick 5 episodes from 168' }).click()
    check(await until(() => go(5).isVisible()), '5 changes it to five')
    await page.keyboard.press('Escape')
    check(await until(async () => !(await bar.isVisible())), 'Escape ends the selection')

    const tabs = context.pages().length
    await row(168).getByRole('link').click({ modifiers: ['Control'] })
    check(await until(() => go(1).isVisible()), 'Ctrl+click starts a selection')
    await row(170).getByRole('button').click({ modifiers: ['Control'] })
    check(await until(() => go(2).isVisible()), 'and adds to it')
    check(context.pages().length === tabs && page.url().endsWith(`/anime/${LONG}`), 'without opening anything')
    await page.keyboard.press('Escape')
    await until(async () => !(await bar.isVisible()))

    await select.click()
    await row(167).getByRole('button').click()
    await row(172).getByRole('button').click({ modifiers: ['Shift'] })
    check(await until(() => go(6).isVisible()), 'Shift+click picks everything between')
    await select.click()
    check(await until(async () => !(await bar.isVisible())), 'Cancel ends it from the same place as Select')
  })

  await attempt('one-press download', async () => {
    const count = sent.length
    await row(171).getByRole('button', { name: 'Download, episode 171' }).click()
    check(await until(() => sent.length === count + 1 && sent.at(-1).episode === 171), 'a row downloads in one press')
    check((await row(170).getByRole('button', { name: /^Download/ }).count()) === 0, 'an episode on disk offers none')
  })

  await attempt('turning pages', async () => {
    await wheel(1500)
    await pager.getByRole('button', { name: 'Next' }).click()
    check(await until(async () => (await row(201).isVisible()) && (await seen(row(201)))), 'Next from mid list starts at the top of the new page')
  })
  await context.close()
}

async function phone() {
  const { page, context, sent, row, search, seen, still, select, bar, wheel } = await open(LONG, { width: 390, height: 844 }, true)
  await attempt('phone', async () => {
    await wheel(3000)
    check((await seen(select)) && (await seen(search)), 'on a phone the search and Select stay on screen')
    const small = await page.locator('[data-episode-bar] button:visible, [data-episode-bar] input').evaluateAll((els) =>
      els.filter((el) => el.getAttribute('aria-label') !== 'Clear search' && el.getBoundingClientRect().height < 40).map((el) => el.textContent))
    check(small.length === 0, 'and are big enough to tap', small.join())
    await search.fill('167')
    check(await until(async () => (await row(167).isVisible()) && (await seen(row(167)))), '167 goes to its episode')
    await still()
    await page.screenshot({ path: `${SHOTS}/episodes-phone-found.png` })
    await select.tap()
    await row(167).getByRole('button').tap()
    await row(170).getByRole('button').tap()
    const all = bar.getByRole('button', { name: 'All 167–170' })
    check(await until(() => all.isVisible()), 'two taps offer everything between')
    await page.waitForTimeout(300)
    await page.screenshot({ path: `${SHOTS}/episodes-phone-picked.png` })
    const cut = await bar.locator('button:visible').evaluateAll((els) =>
      els.filter((el) => el.getBoundingClientRect().right > el.closest('[role="toolbar"]').getBoundingClientRect().right).map((el) => el.textContent))
    check(cut.length === 0, 'with every button inside the bar', cut.join())
    await all.tap()
    await bar.getByRole('button', { name: 'Download 4', exact: true }).tap()
    check(await until(() => sent.at(-1)?.episodes?.join() === '167,168,169,170'), 'and download it', JSON.stringify(sent.at(-1)))
    const over = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)
    check(over <= 0, 'nothing runs off the side', String(over))
  })
  await context.close()
}

async function small() {
  const { page, context, row, select, bar } = await open(SHORT, { width: 1280, height: 800 })
  await attempt('short show', async () => {
    check((await page.getByRole('textbox', { name: 'Search episodes' }).count()) === 0, 'a short show has no search')
    check(await page.locator('[data-episode-bar]').getByText('of 10 watched').isVisible(), 'its Select shares a row with what is watched')
    await page.screenshot({ path: `${SHOTS}/episodes-short.png` })
    await select.click()
    check(await until(() => bar.getByText('From 4:').isVisible()), 'selecting offers a run from the next episode')
    await row(2).getByRole('button').click()
    check(await until(() => bar.getByRole('button', { name: 'Download 1', exact: true }).isVisible()), 'and single episodes')
  })
  await context.close()
}

async function filler() {
  const { page, context, sent, row, search, seen, still, select, bar, wheel } = await open(MIXED, { width: 1280, height: 800 })
  const top = page.locator('[data-episode-bar]')
  const chip = page.getByRole('button', { name: 'No filler', exact: true })
  const canon = shows[MIXED].filter((e) => e.filler !== 'filler' && !e.recap).map((e) => e.number)
  const within = (from, to) => canon.filter((n) => n >= from && n <= to).join()

  await attempt('a range without filler', async () => {
    await search.fill('166-185')
    const pick = top.getByRole('button', { name: 'Select 10 non-filler' })
    check(await until(() => pick.isVisible()), 'a range offers only its non-filler episodes')
    await pick.click()
    await bar.getByRole('button', { name: 'Download 10', exact: true }).click()
    check(await until(() => sent.length === 1) && sent[0].episodes.join() === within(166, 185), 'and downloads just those', sent[0]?.episodes.join())
    await search.fill('')
  })

  await attempt('the switch in the selection bar', async () => {
    await search.fill('168')
    await until(() => seen(row(168)))
    await still()
    await page.waitForTimeout(500)
    await still()
    await page.getByRole('button', { name: 'More for episode 168', exact: true }).click()
    await page.getByRole('menuitem', { name: 'Select', exact: true }).click()
    await row(169).getByRole('button').click()
    await page.waitForTimeout(500)
    const before = (await row(163).boundingBox()).y
    const flip = await bar.getByRole('button', { name: 'No filler', exact: true }).boundingBox()
    await page.mouse.click(flip.x + flip.width / 2, flip.y + flip.height / 2)
    check(await until(async () => (await row(169).count()) === 0), 'No filler hides the filler')
    await page.waitForTimeout(400)
    const after = (await row(163).boundingBox())?.y
    const first = 120 + 62
    check(after > 0 && Math.abs(after - before) < first, 'without losing the place in the list', `${before} to ${after}`)
    check((await row(172).count()) === 1 && (await row(173).count()) === 0, 'part-filler episodes stay, recaps go')
    check(await bar.getByRole('button', { name: 'Download 1', exact: true }).isVisible(), 'a filler picked before is dropped')
    await row(168).getByRole('button').click()
    await row(168).getByRole('button').click()
    await bar.getByRole('button', { name: 'Pick 12 episodes from 168' }).click()
    await page.screenshot({ path: `${SHOTS}/episodes-no-filler.png` })
    await bar.getByRole('button', { name: 'Download 12', exact: true }).click()
    const want = canon.slice(canon.indexOf(168), canon.indexOf(168) + 12).join()
    check(await until(() => sent.length === 2) && sent[1].episodes.join() === want, '12 picks the next twelve that are not filler', sent[1]?.episodes.join())
  })

  await attempt('a filler number', async () => {
    await search.fill('169')
    check(await until(() => page.getByText('Episode 169 is filler.').isVisible()), 'typing a left-out number says it is filler')
    await top.getByRole('button', { name: 'Show all', exact: true }).click()
    check(await until(async () => (await row(169).isVisible()) && (await seen(row(169)))), 'and Show all goes to it')
    await search.fill('')
  })

  await attempt('Download all without filler', async () => {
    await page.evaluate(() => scrollTo(0, 0))
    await page.getByRole('button', { name: 'Download all 239', exact: true }).click()
    const flip = page.getByRole('switch', { name: /^No filler/ })
    check(await until(() => flip.isVisible()), 'Download all offers No filler')
    await flip.click()
    const left = canon.filter((n) => n !== 170).length
    const go = page.getByRole('button', { name: new RegExp(`^(Download ${left}|Download anyway)$`) })
    check(await until(() => go.isVisible()), 'and counts again')
    await page.waitForTimeout(300)
    await page.screenshot({ path: `${SHOTS}/episodes-download-no-filler.png` })
    const count = sent.length
    await go.click()
    check(await until(() => sent.length === count + 1) && sent.at(-1).episodes.join() === canon.filter((n) => n !== 170).join(), 'it queues only those')
    check(await until(() => page.getByRole('button', { name: `Download ${left} non-filler`, exact: true }).isVisible()), 'and the button says so')
    check((await chip.first().getAttribute('aria-pressed')) === 'true', 'the list follows the same switch')
  })

  await attempt('remembered', async () => {
    await page.reload({ waitUntil: 'domcontentloaded' })
    await until(() => row(1).isVisible(), 20_000)
    check((await chip.first().getAttribute('aria-pressed')) === 'true', 'it is remembered for the show')
    await search.fill('179-187')
    check(await until(() => page.getByText('Only filler here.').isVisible()), 'a range of only filler says so')
    await search.fill('')
    await wheel(400)
    await select.click()
    await page.keyboard.press('Escape')
  })
  await context.close()
}

async function ruled() {
  const { page, context, row } = await open(RULED, { width: 1280, height: 800 })
  await attempt("the show's setting", async () => {
    const chip = page.locator('[role="radiogroup"][aria-label="Show episodes"] ~ button', { hasText: 'No filler' })
    const rule = page.getByRole('switch', { name: /Skip filler and recaps/ })
    const pressed = async () => (await chip.getAttribute('aria-pressed')) === 'true'
    check(await until(() => rule.isVisible()), 'This show offers Skip filler and recaps')
    check(!(await pressed()), 'the list shows filler while it is off')
    await rule.click()
    check(await until(pressed), 'turning it on leaves filler out of the list too')
    await page.waitForTimeout(400)
    await page.screenshot({ path: `${SHOTS}/episodes-skip-rule.png` })
    await page.reload({ waitUntil: 'domcontentloaded' })
    await until(() => row(1).isVisible(), 20_000)
    check(await until(async () => (await rule.isChecked()) && (await pressed())), 'and it is saved in Yoru')
    await chip.click()
    check(await until(async () => !(await pressed())) && (await rule.isChecked()), 'the list alone can still show filler')
    await rule.click()
    await until(async () => !(await rule.isChecked()))
  })
  await context.close()
}

async function fillerPhone() {
  const { page, context, row, search, seen, bar, select } = await open(MIXED, { width: 390, height: 844 }, true)
  await attempt('filler on a phone', async () => {
    await search.fill('166-185')
    await until(() => page.getByRole('button', { name: 'Select 10 non-filler' }).isVisible())
    await page.waitForTimeout(400)
    await page.screenshot({ path: `${SHOTS}/episodes-phone-filler-range.png` })
    const note = page.locator('[data-episode-bar] button', { hasText: /^Select \d+/ })
    const tops = await note.evaluateAll((els) => els.map((el) => Math.round(el.getBoundingClientRect().top)))
    check(tops.length === 2 && tops[0] === tops[1], 'both choices fit on one line of a phone', tops.join())
    await search.fill('168')
    await until(async () => (await row(168).isVisible()) && (await seen(row(168))))
    await page.waitForTimeout(600)
    await select.tap()
    await row(168).getByRole('button').tap()
    await row(171).getByRole('button').tap()
    await page.waitForTimeout(400)
    await page.screenshot({ path: `${SHOTS}/episodes-phone-no-filler.png` })
    const cut = await bar.locator('button:visible').evaluateAll((els) =>
      els.filter((el) => el.getBoundingClientRect().right > el.closest('[role="toolbar"]').getBoundingClientRect().right).map((el) => el.textContent))
    check(cut.length === 0, 'the selection bar still fits', cut.join())
    const over = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)
    check(over <= 0, 'and nothing runs off the side', String(over))
  })
  await context.close()
}

await Promise.all([wide(), phone(), small(), filler(), fillerPhone(), ruled()])
check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures ? `\n${failures} FAILED` : '\nall passed')
process.exit(failures ? 1 : 0)
