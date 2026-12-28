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
  for (const end = Date.now() + ms; Date.now() < end; await sleep(100)) if (await fn().catch(() => false)) return true
  return false
}

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}
if (SHOTS) mkdirSync(SHOTS, { recursive: true })
const shot = (page, name) => (SHOTS ? page.screenshot({ path: join(SHOTS, `${name}.png`) }).catch(() => {}) : undefined)

check(await prepareLocalEpisode({ base: BASE, lib: process.env.YORU_LIB, anime: ANIME }), 'test episode ready')
const browser = await chromium.launch({ args: ['--autoplay-policy=no-user-gesture-required'] })
const errors = []

async function viewer(name, options = {}) {
  const context = await browser.newContext({ viewport: { width: 1400, height: 1000 }, ...options })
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

const film = async (page, look, act, ms = 700) => {
  await page.evaluate(
    ([source, time]) => {
      const read = new Function(`return (${source})()`)
      const frames = []
      window.__film = new Promise((done) => {
        const from = performance.now()
        const step = () => {
          const value = read()
          frames.push(typeof value === 'number' ? Math.round(value * 100) / 100 : value)
          if (performance.now() - from < time) requestAnimationFrame(step)
          else done(frames)
        }
        requestAnimationFrame(step)
      })
    },
    [look.toString(), ms],
  )
  await act()
  return page.evaluate(() => window.__film)
}
const between = (frames) => {
  const start = frames[0]
  const end = frames.at(-1)
  const [low, high] = [Math.min(start, end), Math.max(start, end)]
  return new Set(frames.filter((v) => typeof v === 'number' && v > low + 0.02 && v < high - 0.02)).size
}
const say = (frames) => `${frames[0]} → ${frames.at(-1)}, ${between(frames)} steps between`
const smooth = (frames, label) => check(frames[0] !== frames.at(-1) && between(frames) >= 3, label, say(frames))
const fades = (frames, label) => {
  const seen = frames.filter((v) => typeof v === 'number' && v > 0.02 && v < 0.98)
  check(new Set(seen).size >= 3 && frames.at(-1) === null, label, `${new Set(seen).size} steps, then gone`)
}
const key = async (page, k) => {
  await page.evaluate(() => document.activeElement instanceof HTMLElement && document.activeElement.blur())
  await page.keyboard.press(k)
}

try {
  const host = await viewer('host')
  await host.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
  await host.locator('video').first().waitFor({ timeout: 30_000 })
  const opened = host.waitForResponse((r) => r.url().endsWith('/api/together') && r.request().method() === 'POST')
  await host.getByRole('button', { name: 'Watch together' }).click()
  await host.getByRole('textbox', { name: 'Your name' }).fill('Tons')
  await host.getByRole('button', { name: 'Open room' }).click()
  const room = await (await opened).json()
  const friend = await viewer('friend', { viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })
  await friend.goto(`${FRIEND}/open?url=${encodeURIComponent(room.link)}`, { waitUntil: 'domcontentloaded' })
  await friend.getByRole('textbox', { name: 'Your name' }).fill('Alex')
  await friend.getByRole('button', { name: 'Join', exact: true }).tap()
  check(await until(() => host.getByText('2 watching').first().isVisible()), 'two people in a room')
  const box = host.getByRole('textbox', { name: 'Message' })
  const send = async (text) => {
    await box.fill(text)
    await host.getByRole('button', { name: 'Send' }).click()
  }

  await host.getByRole('button', { name: 'React 😂' }).click()
  await send('😂')
  await send('😂😂 ❤️')
  await send('👍🏽')
  await send('so funny 😂')
  await until(() => host.locator('[aria-label="Room messages"]').getByText('so funny 😂').isVisible())
  const sizes = await host.locator('[aria-label="Room messages"]').evaluate((ol) =>
    Object.fromEntries(
      ['😂', '😂😂 ❤️', '👍🏽', 'so funny 😂'].map((text) => [
        text,
        [...ol.querySelectorAll('li span')].filter((s) => !s.children.length && s.textContent === text).map((s) => parseFloat(getComputedStyle(s).fontSize)),
      ]),
    ),
  )
  check(sizes['😂'].length === 2 && sizes['😂'].every((s) => s === 30) && sizes['😂😂 ❤️'][0] === 30 && sizes['👍🏽'][0] === 30,
    'an emoji is the same size tapped or typed', JSON.stringify(sizes))
  check(sizes['so funny 😂'][0] === 16, 'and stays text size inside a sentence')
  await sleep(500)
  await shot(host, 'emoji')

  const popped = (text) =>
    host.evaluate((want) => {
      const el = [...document.querySelectorAll('[aria-hidden] span.break-words')].find((s) => s.textContent === want)
      return el ? parseFloat(getComputedStyle(el).fontSize) : 0
    }, text)
  await sleep(5500)
  await host.getByRole('button', { name: 'React 🔥' }).click()
  await until(async () => (await popped('🔥')) > 0, 1500)
  const reacted = await popped('🔥')
  await send('😭')
  await until(async () => (await popped('😭')) > 0, 3000)
  const typed = await popped('😭')
  check(reacted === 24 && typed === 24, 'the pop-ups over the picture match too', `${reacted} and ${typed}`)
  await shot(host, 'pop-ups')

  const feedLast = () => document.querySelector('[aria-label="Room messages"] li:last-child')?.offsetHeight ?? 0
  const count = await host.locator('[aria-label="Room messages"] li').count()
  const line = await film(host, feedLast, () => send('a new line slides in'))
  const grew = line.slice(line.findIndex((h, i) => i > 0 && h < line[i - 1]))
  check(new Set(grew).size >= 4 && grew.at(-1) > 0, 'a new message grows into the chat', `${new Set(grew).size} heights, ${count} lines before`)
  check(await host.locator('[aria-label="Room messages"]').evaluate((ol) => ol.scrollHeight - ol.scrollTop - ol.clientHeight < 2), 'and the chat ends up at the bottom')

  const target = host.locator('[aria-label="Room messages"] li', { hasText: 'a new line slides in' })
  const height = () => [...document.querySelectorAll('[aria-label="Room messages"] li')].find((li) => li.textContent.includes('a new line slides in'))?.offsetHeight ?? 0
  await target.hover()
  const added = await film(host, height, () => target.getByRole('button', { name: 'Add 👍' }).click())
  smooth(added, 'adding a reaction opens room for it')
  await shot(host, 'reaction')
  const removed = await film(host, height, () => target.getByRole('button', { name: /^👍 1/ }).click())
  smooth(removed, 'and taking it back closes it again')
  await target.hover()
  await target.getByRole('button', { name: 'Add 👍' }).click()
  await sleep(400)
  await target.hover()
  await target.getByRole('button', { name: 'Add 😂' }).click()
  await sleep(400)
  const second = () => {
    const li = [...document.querySelectorAll('[aria-label="Room messages"] li')].find((el) => el.textContent.includes('a new line slides in'))
    const chip = [...(li?.querySelectorAll('button') ?? [])].find((b) => b.textContent.includes('😂') && b.className.includes('tabular-nums'))
    return chip ? chip.getBoundingClientRect().width : 0
  }
  smooth(await film(host, second, () => target.getByRole('button', { name: /^😂 1/ }).click()), 'one of two reactions shrinks away instead of vanishing')

  const menu = () => {
    const el = [...document.querySelectorAll('.animate-rise')].find((e) => e.textContent.includes('Hide chat'))
    return el ? Number(getComputedStyle(el).opacity) : null
  }
  await host.getByRole('button', { name: 'Room options', exact: true }).click()
  await sleep(400)
  fades(await film(host, menu, () => host.keyboard.press('Escape')), 'a menu fades out')
  check(await until(async () => (await host.locator('[data-gone]').count()) === 0, 2000), 'and leaves nothing behind')

  const slot = () => document.querySelector('h2#watch-episodes')?.getBoundingClientRect().top ?? 0
  await shot(host, 'page-open')
  const folding = film(host, slot, () => key(host, 'h'))
  if (SHOTS) await sleep(110).then(() => shot(host, 'page-folding'))
  smooth(await folding, 'hiding the chat on the page folds it')
  await until(() => host.getByRole('button', { name: /^Show chat/ }).isVisible())
  smooth(await film(host, slot, () => key(host, 'h')), 'and showing it unfolds it')
  const pinned = await host.locator('[aria-label="Room messages"]').evaluate((ol) => ol.scrollHeight - ol.scrollTop - ol.clientHeight)
  check(pinned < 2, 'with the newest message in view', `${pinned} px off`)

  const picture = () => document.querySelector('video').getBoundingClientRect().width
  const entered = await film(host, picture, () => key(host, 't'))
  smooth(entered, 'focus mode grows the picture into place')
  await until(() => host.getByRole('button', { name: 'Hide chat' }).isVisible())
  const hiding = film(host, picture, () => key(host, 'h'))
  if (SHOTS) await sleep(110).then(() => shot(host, 'focus-hiding'))
  smooth(await hiding, 'hiding the chat there eases the picture wider')
  await key(host, 'h')
  await sleep(500)
  const leaving = () => {
    const el = document.querySelector('[data-gone]')
    return el ? el.getBoundingClientRect().top : null
  }
  const tops = (await film(host, leaving, () => key(host, 'h'))).filter((v) => v !== null)
  check(tops.length > 3 && tops.every((v) => v === 0), 'with the chat leaving from where it was', [...new Set(tops)].join(', '))
  smooth(await film(host, picture, () => key(host, 'h')), 'and showing it eases it back')
  smooth(await film(host, picture, () => key(host, 't')), 'leaving focus mode shrinks it back')
  await sleep(400)
  const tall = await host.evaluate(() => [
    document.querySelector('section[aria-label="Watch together"]').getBoundingClientRect().height,
    document.querySelector('video').getBoundingClientRect().height,
  ])
  check(Math.abs(tall[0] - tall[1]) < 3, 'with the chat as tall as the player again', tall.join(' and '))

  for (let i = 1; i <= 14; i++) {
    await send(`line ${i}`)
    await until(() => host.locator('[aria-label="Room messages"]').getByText(`line ${i}`, { exact: true }).isVisible())
  }
  await sleep(500)
  const fromEnd = () => {
    const ol = document.querySelector('[aria-label="Room messages"]')
    return ol.scrollHeight - ol.scrollTop - ol.clientHeight
  }
  await host.locator('[aria-label="Room messages"]').hover()
  const pulled = await film(host, fromEnd, async () => {
    await host.getByRole('button', { name: 'React 👏' }).click()
    await host.locator('[aria-label="Room messages"]').hover()
    await host.mouse.wheel(0, -20)
  }, 500)
  check(pulled.filter((v) => v >= 10).length >= 5, 'a small scroll up is not pulled back down', `${pulled.filter((v) => v >= 10).length} frames away from the end`)
  await host.locator('[aria-label="Room messages"]').evaluate((ol) => ol.scrollTo({ top: ol.scrollHeight, behavior: 'instant' }))
  await sleep(500)
  const paged = await film(host, fromEnd, async () => {
    await host.getByRole('button', { name: 'React 🔥' }).click()
    await host.locator('[aria-label="Room messages"] [data-react-more]').last().evaluate((el) => el.focus({ preventScroll: true }))
    await host.keyboard.press('PageUp')
  }, 900)
  check(paged.at(-1) > 24, 'Page Up scrolls the chat while reactions come in', `${paged.at(-1)} px from the end`)
  await host.locator('[aria-label="Room messages"]').evaluate((ol) => ol.scrollTo({ top: ol.scrollHeight, behavior: 'instant' }))
  await sleep(500)
  const ghostScroll =() => document.querySelector('[data-gone] ol')?.scrollTop ?? null
  const kept = (await film(host, ghostScroll, () => key(host, 'h'))).filter((v) => v !== null)
  check(kept.length > 3 && kept.every((v) => v > 100), 'a long chat keeps its place while it closes', `${Math.min(...kept)} to ${Math.max(...kept)}`)
  await key(host, 'h')
  await sleep(500)

  await host.getByRole('link', { name: 'Home', exact: true }).first().click()
  const pictureTop = () => document.querySelector('video').getBoundingClientRect().top
  const foldTop = host.getByRole('button', { name: /^Fold / }).first()
  await foldTop.waitFor({ timeout: 30_000 })
  await sleep(800)
  const wideRow = () =>
    [...document.querySelectorAll('[data-rail-track]')].findIndex((t) => t.scrollWidth - t.clientWidth > 600 && t.closest('section').querySelector('button[aria-label^="Fold "]'))
  check(await until(async () => (await host.evaluate(wideRow)) >= 0, 30_000), 'Home has a row that scrolls')
  const scrolls = await host.evaluate(async (at) => {
    const wait = (ms) => new Promise((r) => setTimeout(r, ms))
    const row = document.querySelectorAll('[data-rail-track]')[at]
    const press = () => row.closest('section').querySelector('button[aria-label^="Fold "], button[aria-label^="Show "]').click()
    for (let i = 0; i < 4; i++) {
      press()
      await wait(60)
    }
    await wait(800)
    row.scrollTo({ left: 300, behavior: 'instant' })
    const after = { overflow: row.style.overflow, left: row.scrollLeft }
    press()
    await wait(600)
    press()
    await wait(40)
    row.scrollTo({ left: 0, behavior: 'instant' })
    row.scrollTo({ left: 500, behavior: 'instant' })
    return { ...after, opening: row.scrollLeft, moving: row.getAnimations().length }
  }, await host.evaluate(wideRow))
  check(scrolls.overflow === '' && scrolls.left > 0, 'a Home row folded and unfolded fast still scrolls', JSON.stringify(scrolls))
  check(scrolls.moving > 0 && scrolls.opening > 0, 'and can be scrolled to a spot while it opens')
  const refold = await host.evaluate(async (at) => {
    const wait = (ms) => new Promise((r) => setTimeout(r, ms))
    const row = document.querySelectorAll('[data-rail-track]')[at]
    const press = () => row.closest('section').querySelector('button[aria-label^="Fold "], button[aria-label^="Show "]').click()
    await wait(400)
    row.scrollTo({ left: 500, behavior: 'instant' })
    await wait(300)
    const before = row.scrollLeft
    const heights = [row.offsetHeight]
    press()
    for (const end = performance.now() + 400; performance.now() < end; await new Promise(requestAnimationFrame)) heights.push(row.offsetHeight)
    const cards = row.children.length
    press()
    await wait(500)
    return { before, after: row.scrollLeft, heights, cards }
  }, await host.evaluate(wideRow))
  smooth(refold.heights, 'folding a Home row shrinks it with its cards still in it')
  check(refold.cards === 0, 'and drops them once it is closed', String(refold.cards))
  check(refold.before > 0 && Math.abs(refold.after - refold.before) < 2, 'and it opens again where it was scrolled to', `${refold.before} then ${refold.after}`)

  await host.evaluate(() => window.scrollTo({ top: 900, behavior: 'instant' }))
  await sleep(300)
  const scrolledTo = await host.evaluate(() => window.scrollY)
  const grown = await film(host, pictureTop, () => host.getByRole('button', { name: 'Expand the player' }).first().click(), 1200)
  smooth(grown, 'the mini player grows into the page')
  const inside = (tops) => Math.max(...tops) <= Math.max(tops[0], tops.at(-1)) + 5 && Math.min(...tops) >= Math.min(tops[0], tops.at(-1)) - 5
  const span = (tops) => `began at ${tops[0]}, ended at ${tops.at(-1)}, between ${Math.min(...tops)} and ${Math.max(...tops)}`
  check(scrolledTo > 300 && inside(grown), 'from where it was, even on a scrolled page', `scrolled ${scrolledTo}, ${span(grown)}`)
  await sleep(500)

  await friend.locator('video').first().tap()
  await friend.getByRole('button', { name: 'Minimize', exact: true }).evaluate((el) => el.click())
  await friend.getByRole('link', { name: 'Home', exact: true }).last().tap()
  const small = friend.getByRole('button', { name: 'Expand the player' }).or(friend.locator('.fixed', { has: friend.locator('video') }).getByRole('button', { name: /Episode 1\b/ })).filter({ visible: true }).first()
  await small.waitFor({ timeout: 15_000 })
  await friend.getByRole('button', { name: /^Fold / }).first().waitFor({ state: 'attached', timeout: 30_000 })
  await sleep(500)
  await friend.evaluate(() => window.scrollTo({ top: 600, behavior: 'instant' }))
  await sleep(300)
  const phoneScroll = await friend.evaluate(() => window.scrollY)
  const phoneGrown = await film(friend, pictureTop, () => small.tap(), 1200)
  smooth(phoneGrown, 'on a phone the mini player grows into the page too')
  check(phoneScroll > 300 && inside(phoneGrown), 'without leaving the screen on the way', `scrolled ${phoneScroll}, ${span(phoneGrown)}`)
  await sleep(500)

  await host.goto(`${BASE}/anime/${ANIME}`, { waitUntil: 'domcontentloaded' })
  await host.getByRole('button', { name: 'Show more', exact: true }).first().click()
  await sleep(400)
  await host.setViewportSize({ width: 700, height: 1000 })
  await sleep(300)
  const words = () => document.querySelector('div > p + button.tap')?.previousElementSibling.offsetHeight ?? 0
  const shrunk = await film(host, words, () => host.getByRole('button', { name: 'Show less', exact: true }).first().click())
  check(Math.max(...shrunk) <= shrunk[0] + 1 && shrunk.at(-1) < shrunk[0], 'Show less shrinks from the height on screen after a resize', span(shrunk))
  await host.setViewportSize({ width: 1400, height: 1000 })
  await sleep(500)
  check(await host.getByRole('button', { name: 'Show more', exact: true }).first().isVisible(), 'Show less leaves a Show more button')
  check((await host.evaluate(() => document.activeElement.textContent)) === 'Show more', 'which keeps the focus')

  await host.getByRole('button', { name: /Add to list/ }).first().click()
  await host.getByRole('dialog').getByText(/^Plan/).first().click()
  await sleep(1000)
  if (!(await host.getByText('Remove from list').isVisible())) await host.getByRole('button', { name: /Plan/ }).first().click()
  const remove = host.getByRole('button', { name: 'Remove from list', exact: true })
  await remove.focus()
  await host.evaluate(() => {
    const list = document.activeElement.closest('[role="dialog"]')
    list.style.maxHeight = `${list.scrollHeight - 30}px`
  })
  await host.keyboard.press('Enter')
  await sleep(500)
  const asked = await host.evaluate(() => {
    const list = document.activeElement.closest('[role="dialog"]')
    return { on: document.activeElement.textContent, under: document.activeElement.getBoundingClientRect().bottom - list.getBoundingClientRect().bottom, hidden: list.scrollHeight - list.clientHeight }
  })
  check(asked.on === 'Cancel' && asked.hidden > 20 && asked.under <= 0, 'in a short menu the question opens with its buttons in view', JSON.stringify(asked))
  await host.getByRole('button', { name: 'Cancel', exact: true }).focus()
  await host.keyboard.press('Enter')
  await sleep(400)
  const focused = await host.evaluate(() => `${document.activeElement.closest('[role="dialog"]') ? 'in the menu' : 'outside'}: ${document.activeElement.textContent.slice(0, 40)}`)
  check(focused.startsWith('in the menu'), 'backing out of a question by keyboard keeps the focus nearby', focused)
  await host.goto(`${BASE}/watch/${ANIME}/1?together=${encodeURIComponent(room.link)}`, { waitUntil: 'domcontentloaded' })
  await host.locator('video').first().waitFor({ timeout: 30_000 })
  await until(() => host.getByRole('button', { name: 'Invite' }).isVisible())
  await sleep(1000)

  await host.setViewportSize({ width: 1280, height: 720 })
  await key(host, 'f')
  await until(() => host.evaluate(() => !!document.fullscreenElement))
  await sleep(700)
  const showing = film(host, picture, () => key(host, 'h'))
  if (SHOTS) await sleep(130).then(() => shot(host, 'full-showing'))
  smooth(await showing, 'in full screen the picture eases aside for the chat')
  const panel = () => document.fullscreenElement.querySelector('section[aria-label="Watch together"]').getBoundingClientRect().left
  smooth(await film(host, panel, () => key(host, 'h')), 'and the chat slides away')
  check((await host.evaluate(picture)) === 1280, 'and the picture has the whole screen again', String(await host.evaluate(picture)))
  const bar = () => {
    const form = document.fullscreenElement.querySelector('form.animate-rise')
    return form ? Number(getComputedStyle(form).opacity) : null
  }
  await key(host, 'y')
  await sleep(500)
  fades(await film(host, bar, () => host.keyboard.press('Escape')), 'the Say something bar fades out')
  if (await host.evaluate(() => !!document.fullscreenElement)) await host.evaluate(() => document.exitFullscreen())
  await until(() => host.evaluate(() => !document.fullscreenElement))
  await host.setViewportSize({ width: 1400, height: 1000 })
  await sleep(500)

  await friend.getByRole('button', { name: /^Open chat/ }).waitFor()
  const sheet = () => [...document.querySelectorAll('.animate-sheet')].at(-1)?.getBoundingClientRect().top ?? innerHeight
  const rising = await film(friend, sheet, () => friend.getByRole('button', { name: /^Open chat/ }).tap())
  smooth(rising, 'on a phone the chat slides up')
  await shot(friend, 'phone-chat')
  smooth(await film(friend, sheet, () => friend.getByRole('button', { name: 'Hide chat' }).tap()), 'and back down')

  await host.goto(`${BASE}/settings?tab=Playback`, { waitUntil: 'domcontentloaded' })
  await host.locator('main [role="combobox"]').first().click()
  await host.getByRole('option').first().waitFor()
  await sleep(300)
  const list = () => {
    const el = document.querySelector('.animate-rise:not(.contents)')
    return el ? Number(getComputedStyle(el).opacity) : null
  }
  fades(await film(host, list, () => host.keyboard.press('Escape')), 'a Settings list fades out')

  const calm = await viewer('calm', { reducedMotion: 'reduce' })
  await calm.goto(`${BASE}/settings?tab=Playback`, { waitUntil: 'domcontentloaded' })
  await calm.locator('main [role="combobox"]').first().click()
  await calm.getByRole('option').first().waitFor()
  const quiet = await film(calm, list, () => calm.keyboard.press('Escape'))
  check(quiet.every((v) => v === null || v === 1) && quiet.at(-1) === null, 'with reduced motion asked for, it just closes')
  check(errors.length === 0, 'no page errors', errors.join(' | '))
} finally {
  await browser.close()
}
console.log(failures ? `\n${failures} FAILED` : '\nall passed')
process.exit(failures ? 1 : 0)
