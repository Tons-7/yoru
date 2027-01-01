import { chromium } from 'playwright'
import { prepareLocalEpisode } from './harness-lib.mjs'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const ANIME = Number(process.env.YORU_ANIME ?? 127230)
const SHOTS = process.env.SHOTS ?? '.'
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const until = async (fn, ms = 8000) => {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(150)) if (await fn()) return true
  return false
}

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}

check(await prepareLocalEpisode({ base: BASE, lib: process.env.YORU_LIB, anime: ANIME }), 'test episode ready')

const GB = 1 << 30
const download = (infoHash, name, more = {}) => ({
  infoHash, name, episodes: [], totalBytes: GB, bytesOnDisk: GB * 0.4, percent: 40,
  pinned: false, kept: false, state: 'live', mbps: 1.2, peers: 2, ...more,
})
const cover = 'data:image/svg+xml,' + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" width="4" height="6"><rect width="4" height="6" fill="#88f"/></svg>')
const items = [
  download('a3', '[Group] Show One - 03 [1080p].mkv', { animeId: 1, title: 'Show One', episode: '3', episodes: ['3'], pinned: true, cover }),
  download('a4', '[Group] Show One - 04 [1080p].mkv', { animeId: 1, title: 'Show One', episode: '4', episodes: ['4'], percent: 20, bytesOnDisk: GB * 0.2, cover }),
  download('a9', '[Group] Show One - 09 [1080p].mkv', { animeId: 1, title: 'Show One', episode: '9', episodes: ['9'], percent: 87, bytesOnDisk: GB * 0.87, paused: true, cover }),
  download('x1', '[Stray] Other Show - 01 [1080p].mkv', { percent: 5, bytesOnDisk: GB * 0.05, mbps: 0 }),
  download('b1', '[Group] Show Two - 01 [1080p].mkv', { animeId: 2, title: 'Show Two', episode: '1', episodes: ['1'], percent: 100, bytesOnDisk: GB }),
]
const queued = [
  { animeId: 3, epKey: '7', episode: 7, state: 'failed', error: 'no release found', title: 'Show Three' },
  { animeId: 1, epKey: '5', episode: 5, state: 'pending', title: 'Show One', cover },
  { animeId: 1, epKey: '9', episode: 9, state: 'failed', title: 'Show One', cover, error: 'no peers sent anything for 10 minutes; 87% is on disk' },
  ...Array.from({ length: 22 }, (_, i) => ({ animeId: 4, epKey: String(i + 1), episode: i + 1, state: 'pending', title: 'Show Four' })),
]

const browser = await chromium.launch()
const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, permissions: ['clipboard-read', 'clipboard-write'] })
const page = await context.newPage()
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))
let proceeded = 0
let pausedAll = 0
await page.route('**/api/download/queue', (route) => route.fulfill({ json: { items: queued, waiting: {}, watching: proceeded === 0 } }))
await page.route('**/api/download/queue/pause', (route) => {
  pausedAll++
  return route.fulfill({ json: { paused: true } })
})
await page.route('**/api/download/queue/proceed', (route) => {
  proceeded++
  return route.fulfill({ json: { watching: false } })
})
await page.route('**/api/downloads', (route) => route.fulfill({ json: { items, count: items.length } }))
await page.route('**/api/episode/skips**', (route) => route.fulfill({ json: { ranges: [{ kind: 'op', start: 0, end: 90 }] } }))

await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
const video = page.locator('video').first()
await video.waitFor({ timeout: 30_000 })
await page.waitForFunction(() => (document.querySelector('video')?.readyState ?? 0) >= 2, null, { timeout: 30_000 }).catch(() => {})
const state = () => video.evaluate((v) => ({ paused: v.paused, time: v.currentTime, duration: v.duration }))
await page.locator('body').click({ position: { x: 5, y: 400 } })

const panel = page.getByRole('dialog', { name: 'Downloads' })
check((await panel.count()) === 0, 'the downloads panel starts closed')
const before = await state()
await page.keyboard.press('d')
check(await panel.waitFor({ timeout: 3000 }).then(() => true, () => false), 'D opens the downloads over the player')
await page.keyboard.press(' ')
await sleep(400)
check((await state()).paused !== before.paused && pausedAll === 0, 'Space still plays or pauses the video with the panel up',
  `paused all ${pausedAll}x`)
await page.keyboard.press(' ')
await sleep(300)
const text = (await panel.innerText().catch(() => '')).replace(/\n/g, ' | ')
check(/Show One[ |]+Episode 3[ |]+playing[ |]+40%/.test(text) && /1\.2 Mbps/.test(text) && /2 peers/.test(text), 'a download shows its show, episode, progress, speed and peers', text)
check((text.match(/Show One/g) ?? []).length === 1 && /Episode 4[ |]+20%/.test(text), 'two episodes of one show share its card')
check(/Episode 4[ |]+20%[^|]*\|[ |]*Episode 5[ |]+waiting/.test(text), 'the one waiting its turn is a line of the same card, marked waiting', text)
check(!/DOWNLOADING|WAITING|FAILED/.test(text), 'shows are the only grouping: no downloading, waiting or failed headings')
check((await panel.locator('img[src^="data:"]').count()) === 1, 'the card carries the show poster, once')
check(/\[Stray\] Other Show - 01/.test(text), 'a download under no show is listed by its release name')
check(/Show Three[ |]+Episode 7[ |]+no release found/.test(text), 'a failed one says why')
check((text.match(/Episode 9/g) ?? []).length === 1 && /Episode 9[ |]+87% on disk[ |]+no peers sent anything/.test(text),
  'a failed download is one line with what it got, not that and a paused one', text)
check(!/Show Two/.test(text) && /1 on disk/.test(text), 'finished ones are counted, not listed')
check(/Show Four[ |]+Episodes 1–22[ |]+waiting/.test(text) && !/Episode 15\b/.test(text),
  'a season waiting its turn is one line, not twenty-two', text)
check(/Waiting until the episode being watched has downloaded/.test(text), 'it says the queue waits for the episode on screen')
await panel.getByRole('button', { name: 'Download anyway' }).click()
check(await until(() => proceeded > 0), 'Download anyway asks the queue to carry on')
check(await until(() => panel.getByText(/Waiting until the episode/).isHidden()), 'and the note goes once it does')
check(page.url().includes('/watch/'), 'the episode page is still open')
check((await state()).paused === before.paused, 'opening it does not pause or start the video')
await sleep(600)
await page.screenshot({ path: `${SHOTS}/shortcuts-downloads.png` })

await page.keyboard.press('k')
await sleep(400)
check((await state()).paused !== before.paused, 'K still plays or pauses with the panel open')
await page.keyboard.press('k')

await panel.getByRole('button', { name: 'Copy details' }).click()
await sleep(300)
const copied = await page.evaluate(() => navigator.clipboard.readText()).catch((e) => `unreadable: ${e}`)
check(/Downloading \(3\)/.test(copied) && /Show One episode 3 · 40%/.test(copied) && /\[Stray\] Other Show/.test(copied) && /Failed \(2\)/.test(copied) && /episode 9 · 87% on disk · no peers/.test(copied) && /On disk \(1\)/.test(copied),
  'copy details puts the whole list on the clipboard as text', copied.replace(/\n/g, ' | ').slice(0, 300))

await page.keyboard.press('d')
await sleep(300)
check((await panel.count()) === 0, 'D closes it again')
await page.keyboard.press('d')
check(await panel.waitFor({ timeout: 3000 }).then(() => true, () => false), 'D opens it again')
await page.keyboard.press('Tab')
await sleep(200)
check(await panel.evaluate((el) => el.contains(document.activeElement)).catch(() => false), 'Tab goes into the panel')
await page.keyboard.press('Escape')
await sleep(300)
check((await panel.count()) === 0, 'Escape closes it too')

await page.locator('#yoru-search').fill('d')
await page.locator('#yoru-search').press('d')
await sleep(300)
check((await panel.count()) === 0, 'typing in search does not open it')
await page.locator('#yoru-search').fill('')
await page.locator('body').click({ position: { x: 5, y: 400 } })

const skip = page.getByRole('button', { name: /^Skip opening/ })
check(await skip.waitFor({ timeout: 8000 }).then(() => true, () => false), 'the skip button shows during the opening')
await video.evaluate((v) => (v.currentTime = 1))
await page.keyboard.press('s')
await sleep(800)
const after = await state()
check(after.time >= Math.min(90, after.duration - 1) - 1, 'S jumps to the end of the opening', JSON.stringify(after))

await page.keyboard.press('?')
const help = page.getByRole('dialog', { name: 'Keyboard shortcuts' })
check(await help.waitFor({ timeout: 3000 }).then(() => true, () => false), '? opens the list of shortcuts')
const listed = await help.innerText().catch(() => '')
check(/Play or pause/.test(listed) && /Skip the opening/.test(listed) && /Show or hide downloads/.test(listed) && /Subtitles earlier/.test(listed), 'it lists the player keys and the new ones')
check(/Next episode/.test(listed) && /Playback info/.test(listed) && /Mark where the opening or ending starts/.test(listed), 'and N, I, and the marking keys')
check(/Watch together\s+Say something to the room\s+Y\s+Show or hide the chat\s+H\s+Send more than one reaction\s+Shift\s+\+ click/i.test(listed),
  'and the watch together keys, Y, H and Shift-click for more than one reaction, under their own heading', listed.slice(-400))
await sleep(600)
await page.screenshot({ path: `${SHOTS}/shortcuts-list.png` })

const status = help.getByRole('status')
const keyButton = (name) => help.getByRole('button', { name: new RegExp(`^${name}: `) })
await keyButton('Mute').click()
check(/Press the new key for mute/.test(await status.innerText()), 'choosing a key asks for the new one')
await page.keyboard.press('?')
check((await help.count()) === 1 && /kept for this list/.test(await status.innerText()), '? while choosing is refused, and the list stays open', await status.innerText())
await page.keyboard.press('Escape')
check((await help.count()) === 1 && /Mute keeps M/.test(await status.innerText()), 'Esc while choosing keeps the old key, and the list stays open', await status.innerText())
await keyButton('Mute').click()
await page.keyboard.press('d')
check(/D is kept for Downloads/.test(await status.innerText()), 'a key the page uses is refused', await status.innerText())
await page.keyboard.press('b')
check(/Mute: B/.test(await status.innerText()), 'a free key is taken at once', await status.innerText())
await keyButton('Full screen').click()
await page.keyboard.press('b')
check(/Full screen: B\. Mute took F in its place/.test(await status.innerText()), 'a key another action holds swaps the two', await status.innerText())
await page.keyboard.press('Escape')
await sleep(300)
check((await help.count()) === 0, 'Escape closes the list')
check(/\(F\)/.test((await page.getByRole('button', { name: /^(Mute|Unmute)$/ }).first().getAttribute('title')) ?? ''), "the mute button's tooltip names its new key")
const mutedBefore = await video.evaluate((v) => v.muted)
await page.keyboard.press('f')
await sleep(300)
check((await video.evaluate((v) => v.muted)) !== mutedBefore && !(await page.evaluate(() => !!document.fullscreenElement)), 'the swapped key mutes, and no longer goes fullscreen')
await page.keyboard.press('f')

await page.keyboard.press('?')
await help.getByRole('radio', { name: 'In the player only' }).click()
await page.keyboard.press('Escape')
await page.locator('body').click({ position: { x: 5, y: 400 } })
const pausedOutside = (await state()).paused
await page.keyboard.press('k')
await sleep(300)
check((await state()).paused === pausedOutside, 'kept to the player, K outside it does nothing')
await video.click()
await sleep(800)
const pausedInside = (await state()).paused
await page.keyboard.press('k')
await sleep(300)
check((await state()).paused !== pausedInside, 'once the player is clicked, K answers')
await page.keyboard.press('?')
await help.getByRole('radio', { name: 'Anywhere on the page' }).click()
await help.getByRole('button', { name: 'Reset keys' }).click()
check(/back to how it came/.test(await status.innerText()) && (await help.getByRole('button', { name: 'Keys are as they came' }).isDisabled()),
  'Reset puts every key back, and says so')
await page.keyboard.press('Escape')
await page.locator('body').click({ position: { x: 5, y: 400 } })

const tip = (name) => page.getByRole('button', { name, exact: true }).first().getAttribute('title').catch(() => null)
const tips = [await tip(/^(Play|Pause)$/), await tip('Back 5 seconds'), await tip('Forward 5 seconds'), await tip(/^(Mute|Unmute)$/), await tip('Full screen')]
check(tips.join(' | ') && /\(K\)/.test(tips[0]) && /\(←\)/.test(tips[1]) && /\(→\)/.test(tips[2]) && /\(M\)/.test(tips[3]) && /\(F\)/.test(tips[4]),
  'player buttons name their key in the tooltip', tips.join(' | '))
check(/\(N\)/.test((await tip(/^Next: Episode/)) ?? ''), 'the Next button names N', await tip(/^Next: Episode/))
await page.locator('video').first().hover()
await page.getByRole('button', { name: /^Player settings/ }).click()
await page.getByRole('menuitem', { name: /^Keyboard shortcuts/ }).click()
check(await help.waitFor({ timeout: 3000 }).then(() => true, () => false), "the player's settings menu opens the list")
await page.keyboard.press('Escape')
await sleep(300)

await page.getByRole('button', { name: 'Profile and settings' }).click()
await page.getByRole('menuitem', { name: /Keyboard shortcuts/ }).click()
check(await help.waitFor({ timeout: 3000 }).then(() => true, () => false), 'the profile menu opens the list as well')
await page.keyboard.press('Escape')

await page.locator('body').click({ position: { x: 5, y: 400 } })
await page.keyboard.press('f')
const full = await page.waitForFunction(() => !!document.fullscreenElement, null, { timeout: 4000 }).then(() => true, () => false)
check(full, 'F goes full screen after the keys are reset')
if (full) {
  await page.keyboard.press('d')
  await panel.waitFor({ timeout: 3000 }).catch(() => {})
  const inside = await page.evaluate(() => !!document.fullscreenElement?.querySelector('[role=dialog][aria-label=Downloads]'))
  check(inside, 'in fullscreen the panel is drawn inside the player')
  await sleep(600)
  await page.screenshot({ path: `${SHOTS}/shortcuts-fullscreen.png` })
  await page.keyboard.press('d')
}

const setSpeed = (value) => fetch(`${BASE}/api/prefs`, {
  method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ key: 'display.speed', value }),
})
await setSpeed('mbs')
await page.reload({ waitUntil: 'domcontentloaded' })
await video.waitFor({ timeout: 30_000 })
await page.locator('body').click({ position: { x: 5, y: 400 } })
await page.keyboard.press('d')
await panel.waitFor({ timeout: 3000 }).catch(() => {})
const inBytes = (await panel.innerText().catch(() => '')).replace(/\n/g, ' | ')
check(/146 KB\/s/.test(inBytes) && !/Mbps/.test(inBytes), 'with MB/s chosen the panel shows speeds in them', inBytes.slice(0, 200))
await setSpeed('mbps')
await page.keyboard.press('d')
await sleep(300)

const searchBox = page.getByRole('combobox', { name: 'Search anime' })
await searchBox.click()
await page.keyboard.press('n')
await sleep(500)
check(page.url().endsWith(`/watch/${ANIME}/1`), 'N typed in the search box stays a letter', page.url())
await page.keyboard.press('Escape')
await page.locator('body').click({ position: { x: 5, y: 400 } })

await video.evaluate((v) => {
  v.pause()
  v.currentTime = 60
})
await until(() => video.evaluate((v) => !v.seeking && v.readyState >= 2))
await sleep(1300)
const bar = page.getByRole('slider', { name: 'Seek', exact: true })
const pill = bar.locator('> [aria-hidden=true]')
const beside = page.getByRole('region', { name: 'Video player' }).getByText(/^[+−]\d+$/)
const totals = []
for (const key of ['ArrowRight', 'ArrowRight', 'ArrowLeft', 'ArrowRight', 'ArrowRight']) {
  await page.keyboard.press(key)
  totals.push(await pill.innerText({ timeout: 1000 }).catch(() => 'nothing'))
}
check(totals.join(' ') === '+5 +10 +5 +10 +15' && Math.round((await state()).time) === 75, 'the arrows move five seconds and add up both ways on the bar',
  `${totals.join(' ')}, at ${(await state()).time}`)
check((await beside.count()) === 1 && !/\d:\d/.test(await bar.innerText()), 'once only, with no time or picture over the bar', await bar.innerText())
check(await until(async () => (await pill.count()) === 0, 3000), 'and the total goes by itself')
await page.keyboard.press('j')
check((await pill.innerText({ timeout: 1000 }).catch(() => 'nothing')) === '−10' && Math.round((await state()).time) === 65, 'J still moves ten, counted afresh', `at ${(await state()).time}`)

await video.evaluate((v) => {
  v.muted = false
  v.volume = 0.5
})
const volume = () => video.evaluate((v) => Math.round(v.volume * 100))
await page.keyboard.press('ArrowUp')
check(await until(async () => (await volume()) === 60), 'arrow up turns the sound up', `${await volume()}%`)
await page.keyboard.press('ArrowDown')
await page.keyboard.press('ArrowDown')
check(await until(async () => (await volume()) === 40), 'arrow down turns it down', `${await volume()}%`)
const sizeNotice = (name) => until(() => page.getByText(`Subtitle size: ${name}`, { exact: true }).first().isVisible(), 5000)
await page.keyboard.press('+')
check(await sizeNotice('Large'), '+ makes the subtitles bigger')
await page.keyboard.press('-')
check(await sizeNotice('Medium'), '- makes them smaller again')

const local = (await (await fetch(`${BASE}/api/local/files`)).json()).items ?? []
const second = local.find((f) => String(f.path ?? '').includes('Yoru Test Show - 03'))
const readied = !!second && (await fetch(`${BASE}/api/local/assign`, {
  method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ id: second.id, animeId: ANIME, episode: 2 }),
})).ok
check(readied, 'episode 2 has a file')
await page.keyboard.press('n')
check(await until(() => page.url().endsWith(`/watch/${ANIME}/2`)), 'N goes to the next episode', page.url())
await page.locator('button[aria-label^="Previous episode"]').first().waitFor({ state: 'attached', timeout: 30_000 }).catch(() => {})
await until(() => video.evaluate((v) => v.readyState >= 1).catch(() => false), 30_000)
await page.keyboard.press('Shift+P')
check(await until(() => page.url().endsWith(`/watch/${ANIME}/1`)), 'Shift and P go back to the one before', page.url())

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures ? `\n${failures} FAILED` : '\nall passed')
process.exit(failures ? 1 : 0)
