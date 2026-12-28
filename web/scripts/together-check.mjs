import { mkdirSync } from 'node:fs'
import { join } from 'node:path'
import { chromium } from 'playwright'
import { prepareLocalEpisode } from './harness-lib.mjs'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const ANIME = Number(process.env.YORU_ANIME ?? 127230)
const HASH = 'ab'.repeat(20)
const FRIEND = BASE.replace('127.0.0.1', 'localhost')
const SHOTS = process.env.SHOTS
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const until = async (fn, ms = 15_000) => {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(200)) if (await fn().catch(() => false)) return true
  return false
}

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}

if (SHOTS) mkdirSync(SHOTS, { recursive: true })
const shot = async (page, name) => {
  if (!SHOTS) return
  const panel = page.locator('section[aria-label="Watch together"], section[aria-label="Open a room"], section[aria-label="Join the room"]').first()
  await panel.scrollIntoViewIfNeeded().catch(() => {})
  await sleep(300)
  await panel.screenshot({ path: join(SHOTS, `${name}.png`) }).catch((e) => console.log(`shot ${name}: ${e.message.split('\n')[0]}`))
}

check(await prepareLocalEpisode({ base: BASE, lib: process.env.YORU_LIB, anime: ANIME }), 'test episode ready')
const PICTURE = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg=='
const pictured = await fetch(`${BASE}/api/profile/avatar`, {
  method: 'PUT',
  headers: { 'content-type': 'application/json' },
  body: JSON.stringify({ image: PICTURE }),
})
check(pictured.ok, 'the profile takes a picture', String(pictured.status))
const loaded = (page, selector) =>
  until(() => page.locator(selector).first().evaluate((img) => img.complete && img.naturalWidth > 0))
const browser = await chromium.launch({ args: ['--autoplay-policy=no-user-gesture-required'] })
const errors = []

async function viewer(name, width = 1400, touch = false) {
  const context = await browser.newContext({ viewport: { width, height: 1000 }, hasTouch: touch, isMobile: touch })
  const page = await context.newPage()
  page.on('pageerror', (e) => errors.push(`${name}: ${e.message.slice(0, 160)}`))
  await page.route('**/api/play', async (route) => {
    const body = route.request().postDataJSON()
    delete body.infoHash
    const res = await route.fetch({ postData: JSON.stringify(body) })
    await route.fulfill({ response: res, json: { ...(await res.json()), infoHash: HASH, source: 'torrent' } })
  })
  return page
}
const video = (page) => page.locator('video').first()
const at = (page) => page.evaluate(() => document.querySelector('video')?.currentTime ?? -1)
const paused = (page) => page.evaluate(() => document.querySelector('video')?.paused ?? true)
const subtitleSpot = (page) =>
  page.evaluate(async () => {
    const v = document.querySelector('video')
    const canvas = document.querySelector('canvas.JASSUB')
    if (!v || !canvas || !v.videoWidth) return null
    const shown = (el) => {
      if (!el) return null
      for (let n = el; n; n = n.parentElement) if (getComputedStyle(n).opacity === '0') return null
      const r = el.getBoundingClientRect()
      return r.height > 0 ? r : null
    }
    const box = v.getBoundingClientRect()
    const picture = Math.min(box.height, (box.width * v.videoHeight) / v.videoWidth)
    const bar = shown(document.querySelector('[data-control-bar]'))
    const say = shown(document.querySelector('form[data-covers-subtitles]'))
    const probe = document.createElement('canvas')
    probe.width = 320
    probe.height = 180
    const ctx = probe.getContext('2d', { willReadFrequently: true })
    let cue = null
    for (let i = 0; i < 40 && cue === null; i++) {
      ctx.clearRect(0, 0, probe.width, probe.height)
      ctx.drawImage(canvas, 0, 0, probe.width, probe.height)
      const d = ctx.getImageData(0, 0, probe.width, probe.height).data
      for (let y = probe.height - 1; y >= 0 && cue === null; y--) {
        for (let x = 0; x < probe.width; x++) {
          if (d[(y * probe.width + x) * 4 + 3] > 40) {
            const r = canvas.getBoundingClientRect()
            cue = Math.round(r.top + ((y + 1) / probe.height) * r.height)
            break
          }
        }
      }
      if (cue === null) await new Promise((r) => setTimeout(r, 100))
    }
    return {
      cue,
      controls: bar ? Math.round(bar.top) : null,
      say: say ? { top: Math.round(say.top), bottom: Math.round(say.bottom) } : null,
      bottom: Math.round(box.top + (box.height + picture) / 2),
      picture: Math.round(picture),
      height: innerHeight,
    }
  })
const afterHiding = async (page) => {
  await until(() =>
    page.evaluate(() => {
      let n = document.querySelector('[data-control-bar]')
      while (n && getComputedStyle(n).opacity !== '0') n = n.parentElement
      return !!n && !document.querySelector('form[data-covers-subtitles]')
    }), 8000)
  await sleep(400)
  return subtitleSpot(page)
}
const openPeople = async (page) => {
  const pop = page.getByRole('dialog', { name: 'People in the room' })
  if (!(await pop.isVisible().catch(() => false))) await page.getByRole('button', { name: /^People in the room/ }).click()
  return pop
}
const inPeople = (page, fn, ms) => until(async () => fn(await openPeople(page)), ms)
const closePop = async (page) => {
  const open = page.locator('[role="dialog"][aria-label="People in the room"], [role="menu"][aria-label="Room options"], [role="dialog"][aria-label="Invite friends"]')
  if (await open.count()) await page.keyboard.press('Escape')
}
const menuItem = async (page, name) => {
  await closePop(page)
  const options = page.getByRole('button', { name: 'Room options', exact: true })
  await until(async () => (await options.count()) === 1)
  await options.click()
  return page.getByRole('menuitem', { name })
}
const inSettings = async (page, fn) => {
  await (await menuItem(page, /settings…$/i)).click()
  const done = await fn()
  await page.getByRole('dialog', { name: /Settings$/i }).getByRole('button', { name: 'Done' }).click()
  return done
}

try {
  const host = await viewer('host')
  await host.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
  await video(host).waitFor({ timeout: 30_000 })
  await host.evaluate(() => { const v = document.querySelector('video'); v.muted = true; v.play().catch(() => {}) })
  await until(async () => (await at(host)) > 1, 30_000)

  const opened = host.waitForResponse((r) => r.url().endsWith('/api/together') && r.request().method() === 'POST')
  await host.getByRole('button', { name: 'Watch together' }).click()
  check(await until(() => host.getByText(/Left empty, you're Host/).isVisible()), 'opening a room asks the host\'s name first')
  await shot(host, 'host-name')
  const nameBox = host.getByRole('textbox', { name: 'Your name' })
  check((await nameBox.getAttribute('autocomplete')) === 'off', "the name box keeps the browser's old entries out")
  await nameBox.fill('Tons')
  await host.getByRole('button', { name: 'Open room' }).click()
  const room = await (await opened).json()
  check(await until(async () => (await (await fetch(`${BASE}/api/profile`)).json()).name === 'Tons'), 'the name given is remembered as the Yoru name')

  check(typeof room.link === 'string' && room.link.includes('/together/'), 'the host opens a room with a link to share', room.link)
  if (process.env.YORU_TOGETHER_LOCAL === 'room') {
    const door = new URL(room.link).origin
    check(door !== BASE && (await fetch(`${door}/api/prefs`)).status === 404, 'on a port that serves the room alone', door)
  }
  check(await until(() => host.getByRole('button', { name: 'Invite' }).isVisible()), 'the room shows, with the invite')
  await host.getByRole('button', { name: 'Invite' }).click()
  check(await until(() => host.getByRole('button', { name: 'Copy link' }).isVisible()), 'which opens the link to copy')
  check((await host.getByRole('button', { name: 'Share link' }).count()) === 0, 'with no Share button on a PC')
  await shot(host, 'host-alone')
  await closePop(host)

  await host.reload({ waitUntil: 'domcontentloaded' })
  check(await until(() => host.getByRole('button', { name: 'Invite' }).isVisible()), 'a reload keeps the room')
  await video(host).waitFor({ timeout: 30_000 })
  await host.evaluate(() => { const v = document.querySelector('video'); v.muted = true; v.play().catch(() => {}) })
  await until(async () => !(await paused(host)) && (await at(host)) > 2, 30_000)
  await sleep(1000)
  const autoplayWas = (await (await fetch(`${BASE}/api/prefs`)).json()).effective?.['playback.autoplay'] ?? 'false'
  const setAutoplay = (value) => fetch(`${BASE}/api/prefs`, { method: 'POST', body: JSON.stringify({ key: 'playback.autoplay', value }) })
  await setAutoplay('true')
  await host.evaluate(() => document.querySelector('video').pause())
  check(await until(() => paused(host)), 'the host pauses before anyone joins')

  const friend = await viewer('friend')
  await friend.goto(`${FRIEND}/`, { waitUntil: 'domcontentloaded' })
  const search = friend.getByRole('combobox', { name: 'Search anime' })
  await search.fill(room.link)
  check(await until(() => friend.getByRole('option', { name: 'Join this watch-together room' }).isVisible()),
    'a room link in search offers to join it')
  await search.press('Enter')
  check(await until(async () => new URL(friend.url()).pathname === `/watch/${ANIME}/1`), 'it opens the room\'s episode', friend.url())
  check(new URL(friend.url()).searchParams.get('hash') === HASH, 'with the release the room plays')
  const name = friend.getByRole('textbox', { name: 'Your name' })
  check(await until(() => name.isVisible()), 'and asks the friend\'s name')
  await shot(friend, 'friend-name')
  await name.fill('Alex')
  await friend.getByRole('button', { name: 'Join', exact: true }).click()
  check(await until(() => friend.getByText('2 watching').isVisible()), 'the friend is in')
  check(await inPeople(host, (pop) => pop.getByText('Alex', { exact: true }).isVisible()), 'and the host sees them')
  check(await inPeople(friend, (pop) => pop.getByText('Tons', { exact: true }).isVisible()), 'and they see the host by the name given')
  check(await loaded(friend, 'section[aria-label="Watch together"] img'), "with the host's picture")
  await closePop(host)
  await closePop(friend)
  check(await loaded(host, 'header img[src^="/api/profile/avatar"]'), "which is in the host's own top bar too")
  await video(friend).waitFor({ timeout: 30_000 })
  await until(() => friend.locator('video').evaluate((v) => v.readyState >= 2), 30_000)
  await sleep(3000)
  check((await paused(friend)) && (await paused(host)), 'a guest with autoplay on joins a paused room and nothing starts',
    `friend paused ${await paused(friend)}, host paused ${await paused(host)}, feed: ${(await friend.locator('[aria-label="Room messages"]').innerText().catch(() => '')).replace(/\n/g, ' | ').slice(-160)}`)
  await setAutoplay(autoplayWas)
  await host.evaluate(() => document.querySelector('video').play().catch(() => {}))

  check(await until(async () => !(await paused(friend)), 20_000), "the host's play starts the friend's video")
  const friendPlayed = !(await paused(friend))
  await host.evaluate(() => document.querySelector('video').pause())
  check(friendPlayed && (await until(() => paused(friend))), "the host's pause pauses the friend")
  check(await until(() => friend.locator('[aria-label="Room messages"]').getByText(/paused/).isVisible()), 'with who paused, in the feed')
  const key = async (page, k) => {
    await page.evaluate(() => document.activeElement instanceof HTMLElement && document.activeElement.blur())
    await page.keyboard.press(k)
  }
  await key(host, '2')
  check(await until(async () => Math.abs((await at(friend)) - 36) < 1), "the host's jump moves the friend", String(await at(friend)))
  await friend.evaluate(() => (document.querySelector('video').currentTime = 100))
  await sleep(2000)
  check(Math.abs((await at(host)) - 36) < 1, "a player moving by itself does not move the room", `host at ${(await at(host)).toFixed(1)}`)
  check(await until(async () => Math.abs((await at(friend)) - 36) < 1.5), 'and it comes back to the room', `friend at ${(await at(friend)).toFixed(1)}`)
  check(!(await host.locator('[aria-label="Room messages"]').getByText('Alex jumped').count()), 'with no "jumped" line for it')
  await friend.evaluate(() => { const v = document.querySelector('video'); v.muted = true; v.play().catch(() => {}) })
  check(await until(async () => !(await paused(host))), "the friend's play plays the host's too")
  await sleep(3000)
  const drift = Math.abs((await at(host)) - (await at(friend)))
  check(drift < 1, 'and they stay together', `${drift.toFixed(2)} s apart`)

  await friend.evaluate(() => {
    const real = window.setTimeout
    window.setTimeout = (run, ms, ...rest) => real(run, ms > 600_000 ? 500 : ms, ...rest)
  })
  await video(friend).hover()
  await friend.getByRole('button', { name: /^Player settings/ }).click()
  await friend.getByRole('menuitem', { name: /^Sleep timer/ }).click()
  await friend.getByRole('menuitemradio', { name: '15 minutes' }).click()
  check(await until(() => paused(friend)), "a friend's sleep timer pauses them")
  await sleep(2000)
  check(!(await paused(host)), 'and nobody else')
  await key(host, '2')
  await sleep(2000)
  check((await paused(friend)) && !(await paused(host)), 'a jump by the host does not wake them')
  await friend.keyboard.press('Escape')
  await key(friend, 'k')
  check(await until(async () => !(await paused(friend)) && Math.abs((await at(host)) - (await at(friend))) < 1.5), 'and Play brings them back to the room',
    `host ${(await at(host)).toFixed(1)}, friend ${(await at(friend)).toFixed(1)}`)

  const statusOf = async (page, who) =>
    (await openPeople(page)).locator('li', { hasText: who }).first().locator('[data-status]').textContent()
  const turns = async (page, who, word, ms = 4000) => {
    const from = Date.now()
    return (await until(async () => (await statusOf(page, who)) === word, ms)) ? Date.now() - from : -1
  }
  let took = await turns(host, 'Alex', 'Ready')
  check(took >= 0, 'the host sees the friend as Ready while both play', `${took} ms`)
  await friend.evaluate(async () => {
    const v = document.querySelector('video')
    const end = performance.now() + 10_000
    for (let steady = 0; steady < 10 && performance.now() < end; await new Promise((r) => setTimeout(r, 100))) {
      steady = !v.seeking && !v.paused && v.readyState >= 3 ? steady + 1 : 0
    }
    v.dispatchEvent(new Event('waiting'))
  })
  took = await turns(host, 'Alex', 'Loading')
  check(took >= 0 && took < 1500, 'a friend who stalls turns to Loading for the host at once', `${took} ms`)
  await friend.evaluate(() => document.querySelector('video').dispatchEvent(new Event('canplay')))
  took = await turns(host, 'Alex', 'Ready')
  check(took >= 0 && took < 1500, 'and back to Ready once they can play', `${took} ms`)
  check(await until(async () => !(await paused(host)) && !(await paused(friend)), 8000), 'and the room plays on')
  await closePop(host)
  await friend.evaluate(() => document.querySelector('video').dispatchEvent(new Event('waiting')))
  check(await until(() => host.getByText('Waiting for Alex to load…').isVisible()), 'the host is told who the room waits for')
  await host.getByRole('button', { name: 'Start anyway' }).click()
  check(await until(async () => !(await paused(host)), 8000), 'and Start anyway plays without them')
  await friend.evaluate(() => document.querySelector('video').dispatchEvent(new Event('canplay')))
  check(await until(async () => !(await paused(friend)), 8000), 'and they join in once loaded')
  await key(host, '4')
  check(await until(async () => (await at(friend)) >= 72 && (await at(host)) >= 72), 'a jump while playing moves everyone, and is not snapped back', `host ${(await at(host)).toFixed(1)}, friend ${(await at(friend)).toFixed(1)}`)
  took = await turns(friend, 'Tons', 'Ready', 8000)
  const both = await turns(host, 'Alex', 'Ready', 8000)
  check(took >= 0 && both >= 0, 'after a jump, both show Ready again on both screens', `${took} ms, ${both} ms`)
  await closePop(host)
  await closePop(friend)
  await friend.getByRole('textbox', { name: 'Message' }).fill('this opening')
  await friend.getByRole('button', { name: 'Send' }).click()
  check(await until(() => host.locator('[aria-label="Room messages"]').getByText('this opening').isVisible()), 'chat reaches the host')
  if (process.env.MESSAGE_SHOT) await host.screenshot({ path: process.env.MESSAGE_SHOT }).catch(() => {})
  await friend.getByRole('button', { name: 'React 😂' }).click()
  check(await until(() => host.locator('[aria-label="Room messages"] span:text-is("😂")').first().isVisible()), 'and reactions')
  await friend.getByRole('button', { name: 'React 🔥' }).click()
  check(await until(() => host.locator('[aria-label="Room messages"]').getByText('🔥', { exact: true }).isVisible()), 'every reaction button reaches the room, 🔥 too')
  await friend.getByRole('button', { name: 'React 👍' }).click()
  check(await until(() => host.locator('[aria-label="Room messages"] span:text-is("👍")').first().isVisible()), 'and a thumbs up')
  const reactRow = await friend.getByRole('group', { name: 'Reactions' }).evaluate((g) => {
    const row = g.getBoundingClientRect()
    return [...g.children].every((b) => b.getBoundingClientRect().right <= row.right + 0.5)
  })
  check(reactRow, 'all eight reactions fit the chat width')
  const friendBox = friend.getByRole('textbox', { name: 'Message' })
  await friendBox.fill('so good ')
  await friend.getByRole('button', { name: 'Emoji', exact: true }).click()
  await shot(friend, 'friend-emoji')
  await friend.getByRole('dialog', { name: 'Emoji' }).getByRole('button', { name: '🔥', exact: true }).click()
  check((await friendBox.inputValue()) === 'so good 🔥', 'the emoji button puts an emoji into the message', await friendBox.inputValue())
  await friend.keyboard.press('Escape')
  check(await until(async () => !(await friend.getByRole('dialog', { name: 'Emoji' }).isVisible())), 'and Escape closes the emoji grid')
  const arrow = await friend.getByRole('button', { name: 'Send' }).evaluate((b) => {
    const r = b.querySelector('path').getBoundingClientRect()
    return { w: Math.round(r.width), h: Math.round(r.height), box: Math.round(b.getBoundingClientRect().height) }
  })
  check(arrow.h >= 0.37 * arrow.box && arrow.w >= 13, 'the send arrow fills its button, not squeezed or shrunk', JSON.stringify(arrow))
  await shot(friend, 'friend-send')
  await friend.getByRole('button', { name: 'Send' }).click()
  check(await until(() => host.locator('[aria-label="Room messages"]').getByText('so good 🔥').isVisible()), 'and it reaches the room')
  await shot(friend, 'friend-room')

  const hostFeed = host.locator('[aria-label="Room messages"]')
  const friendFeedTop = friend.locator('[aria-label="Room messages"]')
  const good = (feed) => feed.locator('li', { hasText: 'so good 🔥' }).last()
  const pill = (feed, emoji) => good(feed).getByRole('button', { name: new RegExp(`^${emoji} \\d`) })
  const label = (loc) => loc.getAttribute('aria-label', { timeout: 2000 }).catch(() => '')
  await good(hostFeed).hover()
  check(await until(() => good(hostFeed).getByRole('button', { name: 'Add 👍' }).isVisible()), 'hovering a message shows quick reactions beside it')
  await good(hostFeed).getByRole('button', { name: 'Add 👍' }).click()
  check(await until(async () => /^👍 1,/.test(await label(pill(friendFeedTop, '👍')))), 'a reaction shows under the message for everyone', await label(pill(friendFeedTop, '👍')))
  check((await pill(hostFeed, '👍').getAttribute('aria-pressed')) === 'true', "and is marked as the reactor's own")
  await pill(friendFeedTop, '👍').click()
  check(await until(async () => /^👍 2,/.test(await label(pill(hostFeed, '👍')))), 'tapping the pill adds yours to it', await label(pill(hostFeed, '👍')))
  await pill(friendFeedTop, '👍').click()
  check(await until(async () => /^👍 1,/.test(await label(pill(hostFeed, '👍')))), 'and tapping again takes it back', await label(pill(hostFeed, '👍')))
  await good(hostFeed).click({ button: 'right' })
  const hostSheet = host.getByRole('dialog', { name: /^React to / })
  check(await until(() => hostSheet.isVisible()), 'right-clicking a message opens the reaction sheet')
  if (SHOTS) await host.locator('section[aria-label="Watch together"]').screenshot({ path: join(SHOTS, 'host-react-sheet.png') }).catch(() => {})
  await hostSheet.getByRole('group', { name: 'More emoji' }).getByRole('button', { name: '🍿', exact: true }).click()
  check(await until(async () => !(await hostSheet.isVisible())), 'picking an emoji closes it')
  check(await until(() => pill(friendFeedTop, '🍿').isVisible()), 'and the friend sees one from the full grid')
  await good(friendFeedTop).evaluate((li) =>
    li.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, pointerType: 'touch', isPrimary: true, clientX: 20, clientY: 20 })))
  await sleep(700)
  await good(friendFeedTop).evaluate((li) => li.dispatchEvent(new PointerEvent('pointerup', { bubbles: true, pointerType: 'touch', isPrimary: true })))
  const friendSheet = friend.getByRole('dialog', { name: /^React to / })
  check(await until(() => friendSheet.isVisible()), 'holding a message on a touch screen opens the same sheet')
  const who = await friendSheet.getByRole('list', { name: 'Who reacted' }).innerText().catch(() => '')
  check(/👍/.test(who) && /🍿/.test(who), 'which says who reacted with what, no hovering needed', who.replace(/\s+/g, ' '))
  if (SHOTS) await friend.locator('section[aria-label="Watch together"]').screenshot({ path: join(SHOTS, 'friend-react-sheet.png') }).catch(() => {})
  await friendSheet.getByRole('button', { name: 'Close' }).click()
  check(await until(async () => !(await friendSheet.isVisible())), 'and Close shuts it')
  await shot(host, 'host-reacts')

  await host.setViewportSize({ width: 1280, height: 720 })
  await key(host, 'f')
  check(await until(() => host.evaluate(() => !!document.fullscreenElement)), 'the host goes full screen')
  await host.mouse.move(400, 400)
  const say = host.locator(':fullscreen').getByRole('button', { name: 'Say something' })
  check(await until(() => say.isVisible()), 'with a Say something button in the controls')
  await sleep(700)
  const over = await subtitleSpot(host)
  check(!!over?.cue && !!over.controls, 'subtitles show with the controls up', JSON.stringify(over))
  check(!!over?.cue && over.cue <= over.controls + 2 && over.cue >= over.controls - 0.06 * over.picture,
    'and sit just above the controls instead of under them', JSON.stringify(over))
  await say.click()
  await sleep(700)
  const saying = await subtitleSpot(host)
  check(!!saying?.say && !saying.controls && saying.say.bottom >= saying.height - 40,
    'the Say something bar takes the controls\' place at the bottom', JSON.stringify(saying))
  check(!!saying?.cue && saying.cue <= saying.say.top + 2 && saying.cue >= saying.say.top - 0.06 * saying.picture,
    'with the subtitles just above it, not behind it', JSON.stringify(saying))
  const clickedAt = await at(host)
  await host.keyboard.type('from full screen 1 4 6', { delay: 250 })
  const typedAt = await at(host)
  const typed = await host.getByRole('textbox', { name: 'Say something to the room' }).inputValue().catch(() => '(closed)')
  check(typed === 'from full screen 1 4 6' && Math.abs(typedAt - clickedAt) < 10,
    'typing slowly after clicking Say something, numbers and all, stays in the message and leaves the picture where it was',
    `${JSON.stringify(typed)}, ${clickedAt.toFixed(1)} → ${typedAt.toFixed(1)} s`)
  if (SHOTS) await host.screenshot({ path: join(SHOTS, 'full-say.png') }).catch(() => {})
  await host.keyboard.press('Enter')
  check(await until(() => friend.locator('[aria-label="Room messages"]').getByText('from full screen 1 4 6').isVisible()), 'a quick message from full screen reaches the room')
  check(await until(async () => !(await host.getByRole('textbox', { name: 'Say something to the room' }).isVisible())), 'and the bar closes after sending')
  const free = await afterHiding(host)
  check(!!free?.cue && free.cue > over.cue + 20 && free.cue >= free.bottom - 0.05 * free.picture,
    'with the bar and the controls gone, the subtitles drop back to the bottom', `${JSON.stringify(free)}, ${over.cue} with the controls up`)
  await key(host, 'y')
  const sayBox = host.getByRole('textbox', { name: 'Say something to the room' })
  check(await until(() => sayBox.evaluate((el) => el === document.activeElement).catch(() => false)), 'Y opens the Say something bar, ready to type')
  const hostWas = await at(host)
  await host.keyboard.type('by key 2 3 7')
  await sleep(400)
  const hostNow = await at(host)
  check((await sayBox.inputValue()) === 'by key 2 3 7', 'without typing the y into it', await sayBox.inputValue())
  check(Math.abs(hostNow - hostWas) < 3, 'numbers typed into it stay in the message and leave the picture where it was', `${hostWas.toFixed(1)} → ${hostNow.toFixed(1)} s`)
  await host.keyboard.press('Enter')
  check(await until(() => friend.locator('[aria-label="Room messages"]').getByText('by key 2 3 7', { exact: true }).isVisible()), 'and it reaches the room')
  await until(async () => !(await sayBox.isVisible()))
  const friendFeed = friend.locator('[aria-label="Room messages"]')
  const wows = () => friendFeed.getByText('😮', { exact: true }).count()
  const wowsBefore = await wows()
  await key(host, 'y')
  check(await until(() => sayBox.isVisible()), 'Y opens the bar again')
  const sayBar = host.locator('form[data-covers-subtitles]')
  await host.keyboard.down('Shift')
  await sayBar.getByRole('button', { name: 'React 😮' }).click()
  await sayBar.getByRole('button', { name: 'React 😮' }).click()
  await host.keyboard.up('Shift')
  check(await until(async () => (await wows()) === wowsBefore + 2), 'Shift-clicking a reaction twice sends both', `${wowsBefore} → ${await wows()}`)
  check((await sayBox.isVisible()) && (await sayBox.evaluate((el) => el === document.activeElement)), 'and keeps the bar open, ready to type')
  const claps = await friendFeed.getByText('👏', { exact: true }).count()
  await sayBar.getByRole('button', { name: 'React 👏' }).click()
  check(await until(async () => (await friendFeed.getByText('👏', { exact: true }).count()) === claps + 1), 'a plain click still sends one')
  check(await until(async () => !(await sayBox.isVisible())), 'and closes the bar')
  await key(host, 'y')
  check(await until(() => sayBox.isVisible()), 'Y opens it once more')
  const closeBox = await sayBar.getByRole('button', { name: 'Close' }).evaluate((el) => ({ width: el.offsetWidth, height: el.offsetHeight }))
  check(closeBox.width >= 44 && closeBox.height >= 44, 'the bar has its own Close button, a full-size target', JSON.stringify(closeBox))
  await sayBar.getByRole('button', { name: 'Close' }).click()
  check(await until(async () => !(await sayBox.isVisible())), 'which closes it')
  await key(host, 'y')
  await until(() => sayBox.isVisible())
  const wasPaused = await paused(host)
  await host.mouse.click(700, 350)
  check(await until(async () => !(await sayBox.isVisible())), 'clicking the picture with the bar open closes the bar')
  await sleep(600)
  check((await paused(host)) === wasPaused, 'without pausing or playing the episode', `paused ${wasPaused} → ${await paused(host)}`)
  await host.mouse.click(700, 350)
  check(await until(async () => (await paused(host)) !== wasPaused), 'and the next click on the picture still pauses or plays it')
  await sleep(500)
  await host.mouse.click(700, 350)
  check(await until(async () => (await paused(host)) === wasPaused), 'and a click more puts it back', `paused ${await paused(host)}`)
  const width = () => host.evaluate(() => Math.round(document.querySelector('[role="region"][aria-label="Video player"]').getBoundingClientRect().width))
  const before = await width()
  await host.mouse.move(420, 420)
  const stage = host.locator(':fullscreen')
  await stage.getByRole('button', { name: /^Show chat/ }).click()
  check(await until(() => stage.getByRole('textbox', { name: 'Message' }).isVisible()), 'the chat button opens the chat beside the picture')
  check(await until(async () => (await width()) < before - 200), 'and the picture moves aside for it', `${before} → ${await width()} px`)
  if (SHOTS) await host.screenshot({ path: join(SHOTS, 'full-chat.png') }).catch(() => {})
  await stage.getByRole('button', { name: 'Hide chat' }).first().click()
  check(await until(async () => (await width()) === before), 'hiding it gives the picture back its width')
  await key(host, 'h')
  check(await until(async () => (await width()) < before - 200), 'H shows the chat in full screen')
  await key(host, 'y')
  check(await until(() => stage.getByRole('textbox', { name: 'Message' }).evaluate((el) => el === document.activeElement).catch(() => false)),
    'with the chat open, Y types into it')
  check(!(await host.getByRole('textbox', { name: 'Say something to the room' }).isVisible()), 'instead of opening a second box over the picture')
  await key(host, 'h')
  check(await until(async () => (await width()) === before), 'and H hides it again')
  const overlay = stage.locator('div[aria-hidden].pointer-events-none.absolute.right-3')
  await friend.getByRole('textbox', { name: 'Message' }).fill('over the picture')
  await friend.getByRole('button', { name: 'Send' }).click()
  check(await until(() => overlay.getByText('over the picture', { exact: true }).isVisible()), 'with the chat hidden, a message pops up over the picture')
  await friend.getByRole('button', { name: 'React 👏' }).click()
  check(await until(() => overlay.getByText('👏', { exact: true }).isVisible()), 'and so does a reaction')
  await host.evaluate(() => document.exitFullscreen())
  check(await until(() => host.evaluate(() => !document.fullscreenElement)), 'and full screen ends as before')
  await host.setViewportSize({ width: 390, height: 844 })
  await sleep(1200)
  const small = await video(host).boundingBox()
  await host.mouse.move(small.x + small.width / 2, small.y + small.height / 2)
  await host.mouse.move(small.x + small.width / 2 + 12, small.y + small.height / 2, { steps: 3 })
  await sleep(700)
  const phoneOver = await subtitleSpot(host)
  check(!!phoneOver?.cue && !!phoneOver.controls && phoneOver.cue <= phoneOver.controls + 2 && phoneOver.cue >= phoneOver.controls - 0.06 * phoneOver.picture,
    'on a phone-sized screen the subtitles sit just above the controls too', JSON.stringify(phoneOver))
  const phoneFree = await afterHiding(host)
  check(!!phoneFree?.cue && !!phoneOver?.cue && phoneFree.cue > phoneOver.cue + 10 && phoneFree.cue >= phoneFree.bottom - 0.05 * phoneFree.picture,
    'and drop back to the bottom once the controls hide', `${JSON.stringify(phoneFree)}, ${phoneOver?.cue} with the controls up`)
  await host.setViewportSize({ width: 1400, height: 1000 })
  await inSettings(host, () => host.getByRole('switch', { name: 'Messages on the video' }).click())
  await key(host, 'f')
  await until(() => host.evaluate(() => !!document.fullscreenElement))
  await friend.getByRole('textbox', { name: 'Message' }).fill('keep this off the picture')
  await friend.getByRole('button', { name: 'Send' }).click()
  const quiet = host.locator('[aria-label="Room messages"]').getByText('keep this off the picture')
  check(await until(async () => (await quiet.count()) > 0), 'with Messages on the video off, a message still reaches the chat')
  await sleep(700)
  check((await overlay.count()) > 0 && !(await overlay.getByText('keep this off the picture').isVisible()), 'but not the picture')
  await host.evaluate(() => document.exitFullscreen())
  await until(() => host.evaluate(() => !document.fullscreenElement))
  await inSettings(host, () => host.getByRole('switch', { name: 'Messages on the video' }).click())

  const hostPanel = host.locator('section[aria-label="Watch together"]')
  const friendPanel = friend.locator('section[aria-label="Watch together"]')
  check(await inPeople(host, (pop) => pop.getByText(/Episode 1 · Japanese audio/).isVisible()), 'the room says what is playing, and in which audio')
  check(await until(async () => (await menuItem(host, 'Change what we watch')).isVisible()), 'the host may change what the room watches')
  check(await until(async () => (await menuItem(friend, 'Suggest something')).isVisible()), 'a friend may suggest instead')
  await closePop(host)
  await closePop(friend)

  await friend.getByRole('link', { name: /^Episode 2\b/ }).first().click()
  check(await until(() => friend.getByRole('heading', { name: "You're in a room" }).isVisible()), "a friend opening another episode is told they're in a room")
  check(new URL(friend.url()).pathname === `/watch/${ANIME}/2` && (await at(host)) > 0, 'without moving the room')
  await friend.screenshot({ path: SHOTS ? join(SHOTS, 'friend-stray.png') : undefined }).catch(() => {})
  await friend.getByRole('button', { name: /^Suggest this/ }).click()
  check(await until(async () => new URL(friend.url()).pathname === `/watch/${ANIME}/1`), 'suggesting it brings them back to the room', friend.url())
  check(await until(() => hostPanel.getByText(/Suggested by Alex/).isVisible()), 'and the host sees the suggestion')
  check(await until(() => hostPanel.getByRole('button', { name: 'Play for everyone' }).isVisible()), 'with a way to play it for everyone')
  check(await until(() => host.locator('[aria-label="Room messages"]').getByText(/Alex suggests .*episode 2/).isVisible()), 'and it is in the feed')
  check(await until(() => friendPanel.getByRole('button', { name: 'Take back' }).isVisible()), 'the friend can take it back')
  await shot(host, 'host-suggestion')
  await hostPanel.getByRole('button', { name: 'Dismiss' }).click()
  check(await until(async () => !(await friendPanel.getByText(/Suggested by/).isVisible())), 'dismissed by the host, it goes for everyone')

  await inSettings(host, () => host.getByRole('switch', { name: "Anyone can change what's playing" }).click())
  check(await until(async () => (await menuItem(friend, 'Change what we watch')).isVisible()), 'with anyone allowed, the friend may change it too')
  await inSettings(host, () => host.getByRole('switch', { name: "Anyone can change what's playing" }).click())
  check(await until(async () => (await menuItem(friend, 'Suggest something')).isVisible()), 'and not once it is off again')
  await closePop(friend)

  await key(friend, 't')
  check(await until(() => friend.getByRole('button', { name: 'Hide chat' }).isVisible()), 'focus mode keeps the chat docked beside the picture')
  if (SHOTS) await friend.screenshot({ path: join(SHOTS, 'focus.png') }).catch(() => {})
  await friend.getByRole('button', { name: 'Hide chat' }).click()
  check(await until(() => friend.getByRole('button', { name: /^Show chat/ }).isVisible()), 'and folds it to a Chat button')
  await friend.getByRole('button', { name: /^Show chat/ }).click()
  check(await until(() => friend.getByRole('button', { name: 'Hide chat' }).isVisible()), 'which docks it again')
  await key(friend, 'h')
  check(await until(() => friend.getByRole('button', { name: /^Show chat/ }).isVisible()), 'H folds the docked chat')
  await key(friend, 'y')
  const typing = () => friend.evaluate(() => document.activeElement?.matches('input[data-composer]') && document.activeElement.checkVisibility())
  check(await until(() => friend.getByRole('button', { name: 'Hide chat' }).isVisible()) && (await until(typing)), 'and Y brings it back, ready to type')
  const stray = await friend.evaluate(() => document.activeElement?.value)
  check(stray === '', 'with no stray y in it', stray)
  const friendWas = await at(friend)
  await friend.keyboard.type('5 8 9')
  await sleep(400)
  const friendNow = await at(friend)
  check(Math.abs(friendNow - friendWas) < 3, 'numbers typed into the docked chat leave the picture where it was', `${friendWas.toFixed(1)} → ${friendNow.toFixed(1)} s`)
  await friend.keyboard.press('Enter')
  await key(friend, 't')

  await key(friend, 't')
  await host.getByRole('textbox', { name: 'Message' }).fill('read in focus mode')
  await host.getByRole('button', { name: 'Send' }).click()
  await sleep(1500)
  await key(friend, 't')
  await friend.getByRole('link', { name: 'Home', exact: true }).first().click()
  const bubble = friend.getByRole('button', { name: /^Watch together room/ })
  check(await until(() => bubble.isVisible()), 'leaving the episode page, a room bubble stays on screen')
  const place = async () => {
    const b = await bubble.boundingBox()
    const view = friend.viewportSize()
    return `${b.y + b.height / 2 < view.height / 2 ? 't' : 'b'}${b.x + b.width / 2 < view.width / 2 ? 'l' : 'r'}`
  }
  check((await place()) === 'tl', 'at the top left to begin with', await place())
  const mini = friend.getByRole('button', { name: 'Close the player' })
  if (await until(() => mini.isVisible(), 4000)) await mini.click()
  check(await until(async () => !(await friend.locator('video').count())), 'closing the miniplayer closes the video')
  check(await bubble.isVisible(), 'and keeps the room')
  check(await inPeople(host, (pop) => pop.getByText('Browsing', { exact: true }).isVisible()), 'the host sees the friend as browsing')
  await closePop(host)

  await hostPanel.getByRole('textbox', { name: 'Message' }).fill('still there?')
  await hostPanel.getByRole('button', { name: 'Send' }).click()
  const popped = friend.getByText('still there?')
  check(await until(() => popped.isVisible()), 'a message pops up next to the bubble')
  const beside = await until(async () => {
    const b = await bubble.boundingBox()
    const m = await popped.boundingBox()
    return m.x > b.x + b.width - 4 && Math.abs(m.y - b.y) < 80
  })
  check(beside, 'to its right, level with it')
  check(await until(async () => /1 new message$/.test((await bubble.getAttribute('aria-label')) ?? '')), 'and the bubble counts it as unread', (await bubble.getAttribute('aria-label')) ?? '')
  if (process.env.BUBBLE_SHOT) await friend.screenshot({ path: process.env.BUBBLE_SHOT }).catch(() => {})

  await bubble.click()
  check(await until(async () => /watching$/.test((await bubble.getAttribute('aria-label')) ?? '')), 'opening the card clears the count')
  const card = friend.getByRole('region', { name: 'Watch together room' })
  check(await until(() => card.getByRole('button', { name: 'Back to the room' }).isVisible()), 'the bubble opens a small room card')
  await card.getByRole('textbox', { name: 'Message' }).fill('browsing, back soon')
  await card.getByRole('button', { name: 'Send' }).click()
  check(await until(() => host.locator('[aria-label="Room messages"]').getByText('browsing, back soon').isVisible()), 'chat from the card reaches the room')
  if (process.env.BUBBLE_SHOT) await friend.screenshot({ path: process.env.BUBBLE_SHOT.replace('.png', '-card.png') }).catch(() => {})
  await friend.keyboard.press('Escape')

  const from = await bubble.boundingBox()
  await friend.mouse.move(from.x + from.width / 2, from.y + from.height / 2)
  await friend.mouse.down()
  await friend.mouse.move(120, friend.viewportSize().height - 160, { steps: 8 })
  await friend.mouse.up()
  check(await until(async () => (await place()) === 'bl'), 'dragged, it settles in the nearest corner', await place())
  await friend.reload({ waitUntil: 'domcontentloaded' })
  check(await until(() => bubble.isVisible()), 'a reload keeps the room and its bubble')
  check(await until(async () => (await place()) === 'bl'), 'where it was put', await place())

  await bubble.click()
  await card.getByRole('button', { name: 'Back to the room' }).click()
  check(await until(async () => new URL(friend.url()).pathname === `/watch/${ANIME}/1`), 'its button goes back to the episode', friend.url())
  check(await until(() => friendPanel.getByText('3 watching').or(friendPanel.getByText('2 watching')).first().isVisible()), 'with the full room panel')
  check(await until(async () => !(await bubble.isVisible())), 'where the bubble steps aside')
  check(await inPeople(host, async (pop) => (await pop.getByText('Alex', { exact: true }).isVisible()) && !(await pop.getByText('Browsing', { exact: true }).isVisible())), 'and the friend is no longer browsing')
  await closePop(host)

  const files = (await (await fetch(`${BASE}/api/local/files`)).json()).items ?? []
  const other = files.find((f) => / - 03\./.test(String(f.path ?? '')))
  const assigned =
    !!other &&
    (
      await fetch(`${BASE}/api/local/assign`, {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ id: other.id, animeId: ANIME, episode: 3 }),
      })
    ).ok
  check(assigned, 'a second episode is ready')
  await friend.goto(`${FRIEND}/watch/${ANIME}/3`, { waitUntil: 'domcontentloaded' })
  check(
    await until(() => friend.getByRole('heading', { name: "You're in a room" }).isVisible()),
    "a friend opening another episode from a fresh page is told they're in a room",
  )
  await sleep(2500)
  check(new URL(friend.url()).pathname === `/watch/${ANIME}/3`, 'and is not pulled back to the room', friend.url())
  await friend.getByRole('button', { name: 'Back to the room' }).click()
  check(await until(async () => new URL(friend.url()).pathname === `/watch/${ANIME}/1`), 'Back to the room returns them', friend.url())
  await video(friend).waitFor({ timeout: 30_000 })

  await friend.goto(`${FRIEND}/watch/${ANIME}/3`, { waitUntil: 'domcontentloaded' })
  await friend.getByRole('button', { name: /^Suggest this/ }).click({ timeout: 20_000 })
  await until(async () => new URL(friend.url()).pathname === `/watch/${ANIME}/1`)
  await hostPanel.getByRole('button', { name: 'Play for everyone' }).click({ timeout: 15_000 })
  check(await until(async () => new URL(host.url()).pathname === `/watch/${ANIME}/3`, 20_000), 'Play for everyone opens the suggestion for the host', host.url())
  check(await until(async () => new URL(friend.url()).pathname === `/watch/${ANIME}/3`, 20_000), 'and for the friend who suggested it', friend.url())
  check(await until(async () => !(await hostPanel.getByText(/Suggested by/).isVisible())), 'and the suggestion is gone')
  await video(host).waitFor({ timeout: 30_000 })
  await host.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
  check(await until(async () => new URL(friend.url()).pathname === `/watch/${ANIME}/1`, 40_000), 'the host takes the room back to episode 1', friend.url())
  await video(friend).waitFor({ timeout: 30_000 })
  const switched = friend.locator('[aria-label="Room messages"]').getByText(/Tons switched to episode 3/)
  const switchedBefore = await switched.count()

  await host.goto(`${BASE}/watch/${ANIME}/3`, { waitUntil: 'domcontentloaded' })
  check(
    await inPeople(host, (pop) => pop.getByText(/Episode 3 ·/).isVisible(), 40_000),
    'the host opening another episode from a fresh page moves the room to it',
  )
  await closePop(host)
  check(new URL(host.url()).pathname === `/watch/${ANIME}/3`, 'and the host stays on it', host.url())
  check(await until(async () => new URL(friend.url()).pathname === `/watch/${ANIME}/3`, 20_000), 'and the friend follows', friend.url())
  check(await until(async () => (await switched.count()) > switchedBefore), 'with who switched, in the feed')
  await video(friend).waitFor({ timeout: 30_000 })

  const ownFile = async (route) => {
    const res = await route.fetch()
    await route.fulfill({ response: res, json: { ...(await res.json()), infoHash: '', source: 'local' } })
  }
  await host.route('**/api/play', ownFile)
  await host.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
  check(await until(() => hostPanel.getByText("This episode is a file of yours, so the room can't follow.").isVisible(), 40_000),
    'the host opening a file of their own is told the room cannot follow')
  await hostPanel.getByRole('button', { name: 'Choose a release' }).click()
  const releases = host.getByRole('dialog', { name: 'Choose a release' })
  check(await until(() => releases.isVisible()), 'with a button that opens the releases')
  await host.keyboard.press('Escape')
  await until(async () => !(await releases.isVisible()))
  await sleep(2000)
  check(new URL(friend.url()).pathname === `/watch/${ANIME}/3`, 'and the friend stays where the room is', friend.url())
  await host.unroute('**/api/play', ownFile)
  await host.goto(`${BASE}/watch/${ANIME}/3`, { waitUntil: 'domcontentloaded' })
  await video(host).waitFor({ timeout: 30_000 })

  await inSettings(host, () => host.getByRole('switch', { name: 'Ask before someone joins' }).click())
  const third = await viewer('third', 390, true)
  await third.goto(`${FRIEND}/open?url=${encodeURIComponent(room.link)}`, { waitUntil: 'domcontentloaded' })
  const thirdName = third.getByRole('textbox', { name: 'Your name' })
  await thirdName.waitFor()
  check(await until(async () => (await thirdName.inputValue()) === 'Alex'), 'the name box starts with the name used last time on that Yoru', await thirdName.inputValue())
  await thirdName.fill('')
  await third.getByRole('button', { name: 'Join', exact: true }).click()
  check(await until(() => third.getByText(/Waiting for the host to let you in/).isVisible()), 'with asking on, a third waits')
  check(await until(() => host.getByText('Friend wants to join').first().isVisible()), 'and the host is asked, a blank name as Friend')
  check(await until(() => host.locator('[aria-label="Room messages"]').getByText('Friend wants to join').isVisible()), 'with the request in the feed too')
  await third.getByRole('button', { name: 'Cancel', exact: true }).tap()
  check(await until(async () => !(await host.getByRole('button', { name: 'Let in' }).isVisible())), 'a friend who stops waiting leaves nothing to answer')
  await third.goto(`${FRIEND}/open?url=${encodeURIComponent(room.link)}`, { waitUntil: 'domcontentloaded' })
  await thirdName.waitFor()
  await thirdName.fill('')
  await third.getByRole('button', { name: 'Join', exact: true }).tap()
  await host.getByRole('button', { name: 'Not now', exact: true }).click({ timeout: 15_000 })
  check(await until(() => third.getByText("The host didn't let you in this time.").isVisible()), 'turned away, they are told so')
  check(await until(async () => !(await host.getByRole('button', { name: 'Let in' }).isVisible())), 'and the host is left alone')
  await third.getByRole('button', { name: 'Ask again' }).tap()
  check(await until(() => third.getByText(/Waiting for the host to let you in/).isVisible()), 'Ask again puts them back in line')
  check(await until(() => host.getByRole('button', { name: 'Let in' }).isVisible()), 'and the host is asked once more')
  await host.getByRole('button', { name: 'Not now', exact: true }).click()
  check(await until(() => third.getByRole('button', { name: 'Ask again' }).isVisible()), 'turned away again, they can still ask')
  await third.goto(`${FRIEND}/open?url=${encodeURIComponent(room.link)}`, { waitUntil: 'domcontentloaded' })
  await thirdName.waitFor()
  await thirdName.fill('')
  await third.getByRole('button', { name: 'Join', exact: true }).tap()
  check(await until(() => host.getByRole('button', { name: 'Let in' }).isVisible()), 'and asks again when they come back')
  await shot(host, 'host-knock')
  check((await third.getByText(/no longer in the room/).count()) === 0, 'without being told they left a room they were never in')
  await host.getByRole('button', { name: 'Let in' }).click()
  check(await until(() => third.getByText('3 watching').isVisible()), 'let in, they join')
  await shot(host, 'host-room')
  await shot(third, 'phone-room')
  check(await third.evaluate(() => matchMedia('(pointer: coarse)').matches), 'the third friend is on a touch screen')
  const openChat = third.getByRole('button', { name: /^Open chat/ })
  await openChat.waitFor()
  const covered = await openChat.evaluate((row) =>
    [...document.querySelectorAll('a[href], button')]
      .filter((el) => {
        const r = el.getBoundingClientRect()
        return el !== row && r.width > 0 && row.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2))
      })
      .map((el) => el.getAttribute('aria-label') ?? el.textContent.trim().slice(0, 40)),
  )
  check(covered.length === 0, 'the room row covers no other button on the page', covered.join(', '))
  await openChat.tap()
  const phoneBox = third.getByRole('textbox', { name: 'Message' })
  check(await until(() => phoneBox.isVisible()), 'on a phone the room row opens the chat below the picture')
  if (SHOTS) await third.screenshot({ path: join(SHOTS, 'phone-sheet.png') }).catch(() => {})
  await sleep(400)
  const missed = (within) =>
    within.evaluate((box) =>
      [...box.querySelectorAll('button, input')]
        .filter((el) => {
          const r = el.getBoundingClientRect()
          const b = box.getBoundingClientRect()
          const x = r.left + r.width / 2
          const y = r.top + r.height / 2
          return r.width > 0 && y > b.top && y < b.bottom && !el.contains(document.elementFromPoint(x, y))
        })
        .map((el) => el.getAttribute('aria-label') ?? el.textContent.trim()))
  const phoneChat = third.locator('section[aria-label="Watch together"]', { has: phoneBox })
  const wrong = await missed(phoneChat)
  check(wrong.length === 0, 'every button and the message box in the chat gets its own taps', wrong.join(', '))
  await phoneBox.tap()
  await phoneBox.fill('from a phone')
  await third.getByRole('button', { name: 'Send' }).tap()
  check(await until(() => host.locator('[aria-label="Room messages"]').getByText('from a phone').isVisible()), 'a message typed and sent by touch reaches the room')
  await third.getByRole('button', { name: 'Emoji', exact: true }).tap()
  const phoneEmoji = third.getByRole('dialog', { name: 'Emoji' })
  await phoneEmoji.waitFor()
  await sleep(400)
  const wrongEmoji = await missed(phoneEmoji)
  check(wrongEmoji.length === 0, 'every emoji in the list gets its own taps', wrongEmoji.join(' '))
  await phoneEmoji.getByRole('button', { name: '👌', exact: true }).tap()
  check((await phoneBox.inputValue()) === '👌', 'the emoji tapped is the one that goes in', await phoneBox.inputValue())
  await third.getByRole('button', { name: 'Emoji', exact: true }).tap()
  await phoneBox.fill('')
  await third.getByRole('button', { name: 'Room options', exact: true }).tap()
  const phoneMenu = third.getByRole('menu', { name: 'Room options' })
  await phoneMenu.waitFor()
  await sleep(400)
  const wrongRow = await missed(phoneMenu)
  check(wrongRow.length === 0, 'every row of the room menu gets its own taps', wrongRow.join(', '))
  await phoneMenu.getByRole('menuitem', { name: /settings…$/i }).tap()
  const phoneSettings = third.getByRole('dialog', { name: /Settings$/i })
  check(await until(() => phoneSettings.isVisible()), 'tapping Settings opens the settings and does not leave the room')
  await phoneSettings.getByRole('button', { name: 'Done' }).tap()

  for (const page of [host, third]) {
    await (await menuItem(page, /settings…$/i)).click()
    await page.getByRole('dialog', { name: /Settings$/i }).waitFor()
    const rows = await page.evaluate(() =>
      [...document.querySelectorAll('section[aria-label="Watch together"] [role="switch"]')].map((s) => {
        const sw = s.getBoundingClientRect()
        const label = [...document.querySelectorAll('section[aria-label="Watch together"] span')].find(
          (el) => el.textContent === s.getAttribute('aria-label') && el.children.length === 0,
        )
        const l = label?.getBoundingClientRect()
        return { name: s.getAttribute('aria-label'), top: sw.top, bottom: sw.bottom, labelMid: l ? (l.top + l.bottom) / 2 : -1, labelRight: l?.right ?? -1, left: sw.left }
      }),
    )
    const alone = rows.every((r, i) => rows.every((o, j) => i === j || r.bottom <= o.top || o.bottom <= r.top))
    const own = rows.every((r) => r.labelMid >= r.top - 12 && r.labelMid <= r.bottom + 12 && r.labelRight <= r.left)
    check(rows.length > 0 && alone && own, `each switch sits on its own row beside its own label (${page === host ? 'host' : 'phone'})`, JSON.stringify(rows.map((r) => r.name)))
    await page.getByRole('dialog', { name: /Settings$/i }).getByRole('button', { name: 'Done' }).click()
  }

  const appInFront = (page, front) =>
    page.evaluate((shown) => {
      Object.defineProperty(document, 'visibilityState', { configurable: true, get: () => (shown ? 'visible' : 'hidden') })
      document.dispatchEvent(new Event('visibilitychange'))
    }, front)
  const bothPlay = async () => !(await paused(host)) && !(await paused(third))
  if (await paused(host)) await host.evaluate(() => document.querySelector('video').play().catch(() => {}))
  check(await until(bothPlay, 20_000), 'the host and the phone play together')
  await sleep(500)
  await appInFront(third, false)
  await third.evaluate(() => document.querySelector('video').pause())
  await sleep(2000)
  check(!(await paused(host)), 'a phone that is locked and stops its video leaves the room playing')
  await appInFront(third, true)
  check(await until(async () => (await bothPlay()) && Math.abs((await at(host)) - (await at(third))) < 1.5, 10_000), 'and catches up when it is opened again',
    `host ${(await at(host)).toFixed(1)}, phone ${(await at(third)).toFixed(1)}`)
  await sleep(1500)
  await appInFront(third, false)
  await third.evaluate(() => document.querySelector('video').pause())
  await sleep(500)
  await key(host, 'k')
  check(await until(() => paused(host)), 'the host pauses while the phone is locked')
  await sleep(1000)
  await appInFront(third, true)
  await third.evaluate(() => document.querySelector('video').play().catch(() => {}))
  await sleep(1500)
  check((await paused(host)) && (await paused(third)), 'a phone starting its video again by itself does not start the room')
  await key(host, 'k')
  check(await until(bothPlay, 20_000), 'and the host starts it for both')

  let cut = false
  const lines = []
  await friend.routeWebSocket(/\/api\/together\/[^/]+\/socket/, (socket) => {
    if (cut) return void socket.close()
    const server = socket.connectToServer()
    lines.push(() => Promise.all([socket.close(), server.close()]))
  })
  await friend.reload({ waitUntil: 'domcontentloaded' })
  await video(friend).waitFor({ timeout: 30_000 })
  check(await until(() => friend.getByText('3 watching').isVisible()), 'a friend is in the room before their connection drops')
  const info = /\/api\/together\/[^/?]+\?/
  const refuse = (route) => route.abort('internetdisconnected')
  await friend.route(info, refuse)
  cut = true
  for (const drop of lines.splice(0)) await drop()
  const reconnecting = friend.getByText('Reconnecting to the room…').first()
  check(await until(() => reconnecting.isVisible()), 'cut off, the friend is told Yoru is reconnecting')
  await sleep(3000)
  cut = false
  await friend.unroute(info, refuse)
  check(await until(async () => !(await reconnecting.isVisible()) && (await friend.getByText('3 watching').isVisible()), 30_000), 'and is back by itself')
  await closePop(host)
  await host.getByRole('textbox', { name: 'Message' }).fill('welcome back')
  await host.getByRole('button', { name: 'Send' }).click()
  check(await until(() => friend.locator('[aria-label="Room messages"]').getByText('welcome back').isVisible()), 'new messages reach them again')
  check(await until(async () => Math.abs((await at(host)) - (await at(friend))) < 1.5, 20_000), 'and the video lines up with the room',
    `host ${(await at(host)).toFixed(1)}, friend ${(await at(friend)).toFixed(1)}`)

  await (await menuItem(host, 'Leave room…')).click()
  check(await until(() => hostPanel.getByRole('heading', { name: 'Leave the room?' }).isVisible()), 'the host is asked before leaving')
  check(await hostPanel.getByText(/^(Alex|Friend) hosts after you leave\.$/).isVisible(), 'and told who hosts next')
  await hostPanel.getByRole('button', { name: 'Stay', exact: true }).click()
  check(await until(async () => (await hostPanel.getByRole('heading', { name: 'Leave the room?' }).count()) === 0) && (await host.getByText('3 watching').isVisible()), 'Stay keeps them in the room')

  const hostEnd = await video(host).evaluate((v) => v.duration)
  await host.getByRole('slider', { name: 'Seek' }).focus()
  await host.keyboard.press('End')
  check(await until(async () => (await at(host)) > hostEnd - 3), 'End takes the room to the last second', `${(await at(host)).toFixed(1)} of ${hostEnd.toFixed(1)}`)
  if (await paused(host)) await key(host, 'k')
  check(await until(() => video(host).evaluate((v) => v.ended), 20_000), 'the episode plays to its end', `${(await at(host)).toFixed(1)} of ${hostEnd.toFixed(1)}`)
  await host.evaluate(() => {
    const v = document.querySelector('video')
    window.__restarts = 0
    v.addEventListener('play', () => window.__restarts++)
  })
  await (await menuItem(friend, 'Leave room')).click()
  check(await until(() => host.getByText('2 watching').isVisible()), 'someone leaving leaves the rest watching')
  await sleep(4000)
  const afterEnd = await host.evaluate(() => {
    const v = document.querySelector('video')
    return { restarts: window.__restarts, ended: v.ended, at: v.currentTime }
  })
  check(afterEnd.restarts === 0 && afterEnd.ended && afterEnd.at > hostEnd - 1,
    'with the room still running past the end, someone leaving does not start the episode over', JSON.stringify(afterEnd))
  const gone = Date.now()
  await third.close()
  check(await until(async () => (await statusOf(host, 'Friend')) === 'Away', 5000), 'a closed tab shows as Away for the host', `${Date.now() - gone} ms`)
  const again = await third.context().newPage()
  await again.goto(`${FRIEND}/open?url=${encodeURIComponent(room.link)}`, { waitUntil: 'domcontentloaded' })
  check(await until(async () => (await statusOf(host, 'Friend')) !== 'Away', 15_000), 'opening the link again puts them back in their own place')
  const seats = await (await openPeople(host)).locator('li', { hasText: 'Friend' }).count()
  check(seats === 1, 'not in as a second friend', `${seats} listed`)
  await (await menuItem(host, 'Leave room…')).click()
  await hostPanel.getByRole('button', { name: 'Leave', exact: true }).click()
  check(await until(async () => (await hostPanel.count()) === 0 && (await host.getByRole('button', { name: 'Watch together' }).isVisible())), 'Leave takes the host out of the room')
  check(errors.length === 0, 'no page errors', errors.join(' | '))
} finally {
  await browser.close()
}
console.log(failures ? `\n${failures} FAILED` : '\nall passed')
process.exit(failures ? 1 : 0)
