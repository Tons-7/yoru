import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}

const MB = 1 << 20
const items = [{
  infoHash: 'bbbb', animeId: 1, title: 'Princess Principal', name: '[AkihitoSubs] Princess Principal + Extras',
  episodes: ['6', '7'], episode: '6, 7', totalBytes: 800 * MB, bytesOnDisk: 120 * MB, percent: 15,
  pinned: false, kept: true, state: 'paused', paused: true, group: 'AkihitoSubs', resolution: '1080p', codec: 'HEVC',
  parts: [
    { epKey: '6', fileIndex: 11, size: 400 * MB, done: 100 * MB, complete: false, kept: true, pinned: false, paused: false },
    { epKey: '7', fileIndex: 12, size: 400 * MB, done: 20 * MB, complete: false, kept: true, pinned: false, paused: false },
  ],
}, {
  infoHash: 'cccc', animeId: 1, title: 'Princess Principal', name: '[Grp] Princess Principal - 12-13 [1080p]',
  episodes: ['12', '13'], episode: '12, 13', totalBytes: 600 * MB, bytesOnDisk: 60 * MB, percent: 10,
  pinned: false, kept: false, state: 'paused', paused: true, group: 'Grp', resolution: '1080p', codec: 'AVC',
}]
const q = (ep, state) => ({ animeId: 1, epKey: String(ep), episode: ep, state, title: 'Princess Principal' })
const queued = [q(9, 'pending'), q(6, 'paused'), q(10, 'paused'), q(7, 'pending'), q(11, 'pending'), q(12, 'pending'), q(13, 'paused')]

const browser = await chromium.launch()
const page = await browser.newPage({ viewport: { width: 1440, height: 900 } })
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))
const calls = []
await page.route('**/api/download/queue', (route) => route.fulfill({ json: { items: queued, waiting: {}, paused: false } }))
await page.route('**/api/downloads', (route) => route.fulfill({ json: { items, count: items.length } }))
await page.route('**/api/episodes/downloads', (route) => route.fulfill({ json: { shows: {} } }))
await page.route(/\/api\/download\/queue\/(arrange|now)$/, async (route) => {
  const body = route.request().postData()
  calls.push(`${route.request().url().split('/').pop()} ${body}`)
  const v = JSON.parse(body)
  if (v.action === 'before' || v.action === 'after') {
    await new Promise((r) => setTimeout(r, 1500))
    const moving = queued.find((q) => q.epKey === v.epKey)
    queued.splice(queued.indexOf(moving), 1)
    const at = queued.findIndex((q) => q.epKey === v.target.epKey)
    queued.splice(v.action === 'after' ? at + 1 : at, 0, moving)
  }
  return route.fulfill({ json: { done: true, moved: true } })
})
await page.route(/\/api\/downloads\/(bbbb|cccc)\/(files\/\d+\/)?(pause|resume)$/, (route) => {
  calls.push(`file ${route.request().url().split(/\/api\/downloads\/bbbb\//).pop()}`)
  return route.fulfill({ json: { paused: route.request().url().endsWith('pause') } })
})

await page.goto(`${BASE}/downloads`, { waitUntil: 'domcontentloaded' })
const main = page.locator('main')
await main.getByText('Waiting', { exact: true }).waitFor({ timeout: 10_000 })
await main.locator('li li').getByText('10', { exact: true }).waitFor({ timeout: 10_000 })
await page.waitForTimeout(300)

const waitingText = await main.innerText()
const at = (label) => waitingText.indexOf(label)
check(at('Episode 9') > 0 && at('Episode 9') < at('Episode 6') && at('Episode 6') < at('Episode 10') && at('Episode 10') < at('Episode 7') && at('Episode 7') < at('Episode 11'),
  'started and not-started episodes wait in one line, in queue order')
check((waitingText.match(/Princess Principal/g) ?? []).length === 1, 'one show waiting says its name once', String((waitingText.match(/Princess Principal/g) ?? []).length))

const rowOf = (ep) => main.locator('li li', { hasText: new RegExp(`Episode ${ep}(?!\\d)`) }).first()
check(/^\s*10\s+Episode 10\s+Paused\s*$/.test(await rowOf(10).innerText()), 'a paused episode that never started says so', (await rowOf(10).innerText()).replace(/\n/g, ' | '))
check(/3rd in line/.test(await rowOf(10).getByRole('button', { name: /^Drag to reorder/ }).getAttribute('aria-label')), 'its grip tells screen readers its place')
check(/Paused · 25%/.test(waitingText), 'a started episode paused in line keeps its progress')
await rowOf(9).getByRole('button', { name: /More for Princess Principal episode 9/ }).click()
check(await page.getByRole('menuitem', { name: 'Move up' }).isDisabled(), 'the first in line cannot move up')
await page.getByRole('menuitem', { name: 'Move down' }).click()
await page.waitForTimeout(200)
check(calls.some((c) => c.startsWith('arrange') && c.includes('"epKey":"9"') && c.includes('"down"')), 'move down asks the queue', calls.join(' | '))

const both = main.locator('li li', { hasText: /12, 13/ }).first()
await both.getByRole('button', { name: /More for Princess Principal episodes 12, 13/ }).click()
check(await page.getByRole('menuitem', { name: 'Move down' }).isDisabled(), 'the last in line cannot move down')
await page.keyboard.press('Escape')
await rowOf(11).getByRole('button', { name: /More for Princess Principal episode 11/ }).click()
await page.getByRole('menuitem', { name: 'Pause' }).click()
await page.waitForTimeout(200)
check(calls.some((c) => c.includes('"epKey":"11"') && c.includes('"pause"')), 'a waiting episode can be paused in place', calls.join(' | '))

const seven = rowOf(7)
check(/Waiting its turn · 5%/.test(await seven.innerText()), 'a started episode waiting in line says so', (await seven.innerText()).replace(/\n/g, ' | '))
check((await seven.getByRole('button', { name: 'Resume download' }).count()) === 0, 'and offers no resume, which would start it outside the line')
const holdIt = seven.getByRole('button', { name: 'Pause download' })
check(/keeps its place in line/.test((await holdIt.getAttribute('title')) ?? ''), 'it offers pause, which keeps its place', await holdIt.getAttribute('title'))
calls.length = 0
await holdIt.click()
await page.waitForTimeout(200)
check(calls.includes('file files/12/pause') && !calls.some((c) => c.endsWith('resume')), 'pressing it pauses that episode', calls.join(' | '))

const six = rowOf(6)
const resumeIt = six.getByRole('button', { name: 'Resume download' })
check(/goes back in line, in its place/.test((await resumeIt.getAttribute('title')) ?? ''), 'a paused episode resumes into its place in line', await resumeIt.getAttribute('title'))
await six.getByRole('button', { name: /More for Princess Principal episode 6/ }).click()
check((await page.getByRole('menuitem', { name: 'Download now' }).count()) === 0, 'on a wide screen download now is not repeated in the menu')
await page.keyboard.press('Escape')
calls.length = 0
await six.getByRole('button', { name: /^Download now: / }).click()
await page.waitForTimeout(200)
check(calls.some((c) => c.startsWith('now') && c.includes('"epKey":"6"')), 'a started, paused episode can be downloaded now from its row', calls.join(' | '))

const bothResume = both.getByRole('button', { name: 'Resume download' })
check((await bothResume.count()) === 1, 'a two-episode file paused by hand, with only one of them waiting, still offers resume')
check(/Paused · 10%/.test(await both.innerText()), 'and says it is paused, not waiting its turn', (await both.innerText()).replace(/\n/g, ' | '))
calls.length = 0
if (await bothResume.count()) await bothResume.click()
await page.waitForTimeout(200)
check(calls.some((c) => c.endsWith('cccc/resume')), 'and pressing it resumes that file', calls.join(' | '))

check((await main.getByRole('button', { name: /^Drag to reorder/ }).count()) === 6, 'every row in line has a drag handle')
const grip = await rowOf(11).getByRole('button', { name: /^Drag to reorder/ }).boundingBox()
const target = await rowOf(9).getByRole('button', { name: /^Drag to reorder/ }).boundingBox()
await page.mouse.move(grip.x + grip.width / 2, grip.y + grip.height / 2)
await page.mouse.down()
await page.mouse.move(grip.x + grip.width / 2, grip.y - 10, { steps: 5 })
await page.mouse.move(target.x + target.width / 2, target.y + 4, { steps: 20 })
await page.mouse.up()
await page.waitForTimeout(400)
check(calls.some((c) => c.includes('"epKey":"11"') && c.includes('"before"') && c.includes('"target":{"animeId":1,"epKey":"9"}')),
  'dragging episode 11 onto 9 puts it before 9', calls.filter((c) => c.includes('"11"')).join(' | '))
const after = await main.innerText()
check(after.indexOf('Episode 11') < after.indexOf('Episode 9'), 'the list moves at once, before the server answers')
await page.waitForTimeout(2500)
const settled = await main.innerText()
check(settled.indexOf('Episode 11') < settled.indexOf('Episode 9'), 'and stays there once the server has answered')

await page.setViewportSize({ width: 390, height: 844 })
await page.waitForTimeout(400)
check((await rowOf(6).getByRole('button', { name: /^Download now: / }).count()) === 0, 'on a phone a paused episode has no download now button')
await rowOf(6).getByRole('button', { name: /More for Princess Principal episode 6/ }).click()
check((await page.getByRole('menuitem', { name: 'Download now' }).count()) === 1, 'its menu has it instead')
await page.keyboard.press('Escape')

{
  const until = async (fn, ms = 20_000) => {
    for (const end = Date.now() + ms; Date.now() < end; await new Promise((r) => setTimeout(r, 100))) {
      if (await Promise.resolve().then(fn).catch(() => false)) return true
    }
    return false
  }
  const many = await browser.newPage({ viewport: { width: 1280, height: 900 } })
  many.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))
  await many.addInitScript(() => {
    const own = Object.getOwnPropertyDescriptor(MediaQueryList.prototype, 'matches').get
    window.__drawn = 0
    Object.defineProperty(MediaQueryList.prototype, 'matches', {
      configurable: true,
      get() {
        window.__drawn++
        return own.call(this)
      },
    })
  })
  let percent = 40
  let line = Array.from({ length: 60 }, (_, i) => ({ animeId: 100 + i, epKey: '1', episode: 1, state: 'pending', title: `Waiting Show ${i + 1}` }))
  const moving = () => ({
    infoHash: 'dddd', animeId: 99, title: 'Moving Show', name: '[Grp] Moving Show - 01 [1080p]', episodes: ['1'], episode: '1',
    totalBytes: 1000 * MB, bytesOnDisk: percent * 10 * MB, percent, pinned: false, kept: false, state: 'live', mbps: 8, peers: 4,
  })
  await many.route('**/api/download/queue', (route) => route.fulfill({ json: { items: line, waiting: {}, paused: false } }))
  await many.route('**/api/downloads', (route) => route.fulfill({ json: { items: [moving()], count: 1 } }))
  await many.route('**/api/episodes/downloads', (route) => route.fulfill({ json: { shows: {} } }))
  await many.goto(`${BASE}/downloads`, { waitUntil: 'domcontentloaded' })
  const list = many.locator('main')
  const says = (text) => list.innerText().then((t) => text.test(t))
  check(await until(() => says(/Waiting Show 60/)), 'sixty shows wait in line')
  await many.waitForTimeout(1500)
  percent = 57
  await many.evaluate(() => (window.__drawn = 0))
  check(await until(() => says(/Downloading · 57%/)), 'the one downloading moves on by itself')
  const drawn = await many.evaluate(() => window.__drawn)
  check(drawn < 60, 'without drawing the sixty waiting rows again', `${drawn} media queries read`)
  line = line.slice(1)
  const second = list.locator('li', { hasText: /Waiting Show 2(?!\d)/ }).first()
  check(await until(async () => /Next up/.test(await second.innerText())), 'when the first in line leaves, the second says Next up')
  check(/1st in line/.test(await second.getByRole('button', { name: /^Drag to reorder/ }).getAttribute('aria-label')), 'and its grip knows its new place')
  await second.getByRole('button', { name: /^More for Waiting Show 2 / }).click()
  check(await many.getByRole('menuitem', { name: 'Move up' }).isDisabled(), 'and it can no longer move up')
  await many.close()
}

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures === 0 ? 'all passed' : `${failures} failed`)
process.exit(failures === 0 ? 0 : 1)
