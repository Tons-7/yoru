import { copyFileSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const LIB = process.env.YORU_LIB
const SHOTS = process.env.SHOTS ?? '.'
const ANIME = Number(process.env.YORU_ANIME ?? 127230)
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const until = async (fn, ms = 10_000) => {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(150)) {
    if (await Promise.resolve().then(fn).catch(() => false)) return true
  }
  return false
}
const api = async (path, body) =>
  (await fetch(`${BASE}${path}`, body ? { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) } : {})).json().catch(() => ({}))

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}

for (let i = 0; i < 60; i++) {
  try {
    if ((await fetch(`${BASE}/api/setup`)).ok) break
  } catch {}
  await sleep(1000)
}

await api('/api/local/paths', { paths: [LIB] })
for (let n = 2; n <= 5; n++) copyFileSync(join(LIB, 'Yoru Test Show - 01.mkv'), join(LIB, `copy-${n}.mkv`))
await api('/api/local/scan', {})
const files = async () => (await api('/api/local/files')).items ?? []
await until(async () => (await files()).filter((f) => /copy-\d|Test Show - 01/.test(f.path ?? '')).length >= 5, 40_000)
for (const f of await files()) {
  const n = /copy-(\d)/.exec(f.path ?? '')?.[1] ?? (/Test Show - 01/.test(f.path ?? '') ? '1' : null)
  if (n) await api('/api/local/assign', { id: f.id, animeId: ANIME, episode: Number(n) })
}
await api('/api/prefs', { key: 'playback.autoplay', value: 'true' })
await api('/api/prefs', { key: 'playback.autonext', value: 'true' })
await api('/api/prefs', { key: 'playback.still_watching', value: '2' })

const browser = await chromium.launch({ args: ['--autoplay-policy=no-user-gesture-required'] })
const page = await browser.newPage({ viewport: { width: 1280, height: 860 } })
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))
const video = page.locator('video')
const playing = () => until(() => video.evaluate((v) => !v.paused && v.currentTime > 0), 60_000)
const runOut = () =>
  video.evaluate((v) => {
    v.currentTime = v.duration - 0.6
    void v.play()
  })
const at = (ep, anime = ANIME) => until(() => page.url().endsWith(`/watch/${anime}/${ep}`), 30_000)

await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
await playing()
const log = () => (process.env.YORU_LOG ? readFileSync(process.env.YORU_LOG, 'utf8') : '')
check(await until(() => /next episode readied/.test(log()), 30_000), 'episode 2 is readied near the end of 1')
await runOut()
check(await at(2), 'auto next plays episode 2')
await playing()
await runOut()
check(await at(3), 'and episode 3')
await playing()
await runOut()
const still = page.getByRole('dialog', { name: 'Still watching?' })
check(await until(() => still.isVisible(), 20_000), 'after two untouched episodes it asks if anyone is still watching')
await sleep(7000)
check(page.url().endsWith(`/watch/${ANIME}/3`), 'and does not count down to the next')
check(await still.getByText('Paused after 2 episodes').isVisible(), 'saying how many', await still.innerText())
await page.screenshot({ path: `${SHOTS}/watching-still.png` })
const unmarked = page.waitForRequest((r) => r.url().endsWith('/api/watched') && r.postDataJSON()?.watched === false)
await still.getByRole('button', { name: /Unmark episodes 2–3/ }).click()
check((await unmarked).postDataJSON().episode === 2, 'Unmark takes back the run from its first episode')
check(await until(() => still.getByText('Unmarked').isVisible()), 'and says so')
await still.getByRole('button', { name: 'Keep watching' }).click()
check(await at(4), 'Keep watching plays on')
await playing()

const sleepButton = page.getByRole('button', { name: /^Player settings/ })
const sleepRow = page.getByRole('menuitem', { name: /^Sleep timer/ })
const pickSleep = async (name) => {
  await page.mouse.move(640, 400)
  await sleepButton.click()
  await sleepRow.click()
  await page.getByRole('menuitemradio', { name }).click()
}
await pickSleep('End of this episode')
check(await until(async () => /end of this episode/.test(await sleepButton.getAttribute('aria-label'))), 'the sleep timer is set')
await pickSleep('15 minutes')
check(await until(async () => /15 min left/.test(await sleepButton.getAttribute('aria-label'))), 'minutes left on its button')
await page.mouse.move(640, 400)
await sleepButton.click()
check(/15 min left/.test(await sleepRow.innerText()), 'and on its row in the menu', await sleepRow.innerText())
await page.screenshot({ path: `${SHOTS}/watching-menu.png` })
await page.keyboard.press('Escape')
await pickSleep('End of this episode')
await runOut()
const upNext = page.getByRole('region', { name: 'Up next' })
check(await until(() => upNext.getByText('The sleep timer stopped auto next.').isVisible(), 20_000), 'at the end the card says the timer stopped auto next')
const player = page.getByRole('region', { name: 'Video player' })
const endLayout = async () => {
  const shell = await player.boundingBox()
  const card = await upNext.boundingBox()
  return {
    shell,
    card,
    offCentre: Math.round(Math.abs(card.x + card.width / 2 - (shell.x + shell.width / 2))),
    inside: card.x >= shell.x && card.y >= shell.y && card.x + card.width <= shell.x + shell.width + 0.5 && card.y + card.height <= shell.y + shell.height + 0.5,
  }
}
const desk = await endLayout()
check(desk.offCentre <= 2 && desk.inside && desk.card.width >= 420, 'the next-episode card sits in the middle of the player, sized to it',
  JSON.stringify({ offCentre: desk.offCentre, inside: desk.inside, width: Math.round(desk.card.width) }))
const dim = await page.evaluate(() => {
  const layer = document.querySelector('[data-end-screen]')
  const bg = getComputedStyle(layer).backgroundColor
  const alpha = Number((/\/\s*([\d.]+)\s*\)$/.exec(bg) ?? /^rgba\(.*,\s*([\d.]+)\)$/.exec(bg))?.[1] ?? (bg.includes('none') || bg === 'transparent' ? 0 : 1))
  const bar = document.querySelector('[data-control-bar]').getBoundingClientRect()
  const hit = document.elementFromPoint(bar.x + bar.width / 2, bar.y + 4)
  return { bg, alpha, barOnTop: !!hit?.closest('[data-control-bar]') }
})
check(dim.alpha >= 0.6 && dim.alpha < 1 && dim.barOnTop, 'the picture behind is dimmed, and the seek bar stays usable on top', JSON.stringify(dim))
await page.mouse.click(desk.shell.x + 40, desk.shell.y + desk.shell.height / 2)
await sleep(500)
check(
  (await upNext.isVisible()) && (await page.evaluate(() => document.querySelector('video').paused)),
  'a tap on the dimmed picture leaves the card and does not replay',
)
await sleep(6500)
check(page.url().endsWith(`/watch/${ANIME}/4`), 'and stays on the episode')
await page.screenshot({ path: `${SHOTS}/watching-sleep.png` })
await page.setViewportSize({ width: 390, height: 844 })
await sleep(600)
const phone = await endLayout()
const playHeight = (await upNext.getByRole('button', { name: 'Play now' }).boundingBox())?.height ?? 0
check(phone.inside && phone.offCentre <= 2 && playHeight >= 44, 'on a phone the card fits inside the small player, buttons still 44px',
  JSON.stringify({ shell: Math.round(phone.shell.height), card: Math.round(phone.card.height), playHeight: Math.round(playHeight) }))
check((await upNext.locator('kbd').count()) === 0, 'and leaves out the keyboard keys')
await page.screenshot({ path: `${SHOTS}/watching-phone-end.png` })
await page.setViewportSize({ width: 1920, height: 1080 })
await page.mouse.move(150, 300)
await page.getByRole('button', { name: 'Full screen', exact: true }).click()
await until(() => page.evaluate(() => !!document.fullscreenElement))
await sleep(800)
const big = await endLayout()
const bigPlay = (await upNext.getByRole('button', { name: 'Play now' }).boundingBox()) ?? { height: 0 }
const bigTitle = await upNext.locator('p').first().evaluate((el) => parseFloat(getComputedStyle(el).fontSize))
const bigPicture = (await upNext.locator('.aspect-video').first().boundingBox()) ?? { width: 0 }
check(big.inside && big.offCentre <= 2 && big.card.width >= 960 && bigPlay.height >= 56 && bigTitle >= 30 && bigPicture.width >= 440,
  'on a big full screen the card, picture, title and buttons all grow',
  JSON.stringify({ card: Math.round(big.card.width), share: Math.round((big.card.width / big.shell.width) * 100), play: Math.round(bigPlay.height), title: bigTitle, picture: Math.round(bigPicture.width) }))
await page.screenshot({ path: `${SHOTS}/watching-upnext-big.png` })
await page.evaluate(() => document.exitFullscreen())
await until(() => page.evaluate(() => !document.fullscreenElement))
await page.setViewportSize({ width: 1280, height: 860 })
await sleep(600)
const keys = await upNext.locator('kbd').allInnerTexts()
check(keys.join(' ') === 'N Esc', 'on a computer its buttons show their keys', JSON.stringify(keys))
await page.mouse.move(150, 300)
await page.keyboard.press('n')
check(await at(5), 'N plays the next episode from the card')

const ep = (n, more = {}) => ({
  animeId: ANIME, epKey: String(n), number: n, display: n, titleEn: `Title ${n}`, overview: `What happens in ${n}`,
  still: 'data:image/gif;base64,R0lGODlhAQABAIAAAP///wAAACH5BAEAAAAALAAAAAABAAEAAAICRAEAOw==',
  recap: false, watched: false, onDisk: false, local: true, ...more,
})
const episodes = [ep(1, { watched: true }), ep(2), ep(3, { spoiler: true }), ep(4, { spoiler: true }), ep(5, { spoiler: true })]
await page.route(`**/api/episodes?id=${ANIME}`, (r) => r.fulfill({ json: { items: episodes, count: episodes.length } }))
await page.goto(`${BASE}/anime/${ANIME}`, { waitUntil: 'domcontentloaded' })
const row = (n) => page.locator('li', { has: page.getByRole('link', { name: new RegExp(`^Episode ${n}\\b`) }) })
check(await until(() => row(2).getByText('Title 2').isVisible(), 20_000), 'the next episode shows its title')
check(!(await page.getByText('Title 3').isVisible()) && (await row(3).getByText('Title hidden').isVisible()), 'a later one says its title is hidden')
check(!(await page.getByText('What happens in 4').isVisible()), 'and no synopsis')
await page.screenshot({ path: `${SHOTS}/watching-spoilers.png` })
await row(3).getByRole('button', { name: 'More for episode 3' }).click()
await page.getByRole('menuitem', { name: 'Show title and synopsis' }).click()
check(await until(() => page.getByText('Title 3').isVisible()), 'its menu shows that one')
check(!(await page.getByText('Title 4').isVisible()), 'and only that one')
await row(3).getByRole('button', { name: 'More for episode 3' }).click()
await page.getByRole('menuitem', { name: 'Hide title and synopsis' }).click()
check(await until(async () => !(await page.getByText('Title 3').isVisible())), 'and hides it again')
const showAll = page.waitForRequest((r) => r.url().endsWith('/api/prefs') && r.postDataJSON()?.key === 'display.spoilers')
await page.getByRole('button', { name: 'Show all titles' }).click()
const sent = (await showAll).postDataJSON()
check(sent.value === 'off' && sent.animeId === ANIME, 'Show all titles turns it off for this show alone', JSON.stringify(sent))
await page.unroute(`**/api/episodes?id=${ANIME}`)

const lastAired = [ep(4, { watched: true }), ep(5)]
await page.route(`**/api/episodes?id=${ANIME}`, (r) => r.fulfill({ json: { items: lastAired, count: 2 } }))
const season = (status) => ({ id: 990001, ordinal: 2, romaji: 'Show Season 2', english: null, year: 2027, status, progress: 0, onList: false })
let franchise = [{ id: ANIME, ordinal: 1, romaji: 'Show', progress: 4, onList: true, status: 'FINISHED' }, season('NOT_YET_RELEASED')]
await page.route('**/api/franchise?*', (r) => r.fulfill({ json: { rootId: ANIME, seasons: franchise, related: [] } }))
await page.route('**/api/score', (r) => r.fulfill({ json: { animeId: ANIME, score: 80 } }))
const real = await (await page.request.get(`${BASE}/api/anime/${ANIME}`)).json()
check(
  real.episodes > 0 && real.episodes === real.anime?.episodes && real.status === real.anime?.status && !!real.cover,
  'the show page names its episode count, status and cover where the player reads them',
  JSON.stringify({ episodes: real.episodes, status: real.status, cover: !!real.cover }),
)
await page.route(`**/api/anime/${ANIME}`, async (r) => {
  const res = await r.fetch()
  const body = await res.json()
  return r.fulfill({ response: res, json: { ...body, episodes: 5, anime: { ...body.anime, episodes: 5 } } })
})
await page.goto(`${BASE}/watch/${ANIME}/5`, { waitUntil: 'domcontentloaded' })
await playing()
await runOut()
const finale = page.getByRole('dialog', { name: 'Season finale' })
check(await until(() => finale.isVisible(), 20_000), 'the finale names the season to come')
check(await finale.getByText('Show Season 2 · coming 2027').isVisible(), 'with when', await finale.innerText().catch(() => ''))
check(await finale.getByRole('button', { name: 'Add to Plan to watch' }).isVisible(), 'offering Plan to watch')
check(await finale.getByRole('button', { name: 'Tell me when it starts' }).isVisible(), 'and an alert')
const rate = page.getByRole('dialog', { name: /^How was / })
const stars = rate.getByRole('slider', { name: 'Your score' })
check(await until(() => stars.isVisible()), 'a score question opens with ten stars')
check(await rate.getByText('You watched all 5 episodes').isVisible(), 'saying what was just finished', await rate.innerText().catch(() => ''))
const ring = () => stars.evaluate((el) => ({ focused: el.ownerDocument.activeElement === el, outline: getComputedStyle(el).outlineStyle }))
await until(async () => (await ring()).focused)
const opened = await ring()
check(opened.focused && opened.outline === 'none', 'the stars take the keyboard focus without a ring drawn around them', JSON.stringify(opened))
const hint = rate.locator('[data-star-hint]')
const hintBox = await hint.boundingBox()
const starsBox = await stars.boundingBox()
check(await hint.getByText('Click a star, its left half for .5').isVisible() && hintBox.y + hintBox.height <= starsBox.y
  && (await rate.getByText('Click a star, its left half for .5').count()) === 1,
  'before a pick the hint sits in the score\'s place above the stars, once, so no blank gap', JSON.stringify({ hint: hintBox, stars: starsBox }))
const quietBox = await rate.getByText("Don't ask again").boundingBox()
check(quietBox.y - (starsBox.y + starsBox.height) <= 32, 'and no empty line waits under the stars', String(Math.round(quietBox.y - (starsBox.y + starsBox.height))))
await page.keyboard.press('Tab')
await page.keyboard.press('Shift+Tab')
const tabbed = await ring()
check(tabbed.focused && tabbed.outline !== 'none', 'the ring shows once the keyboard moves to them', JSON.stringify(tabbed))
const view = page.viewportSize()
const centred = async () => {
  await sleep(400)
  const layer = await page.locator('[data-rate-layer]').boundingBox()
  const panel = await rate.boundingBox()
  return {
    across: Math.round(Math.abs(panel.x + panel.width / 2 - (layer.x + layer.width / 2))),
    down: Math.round(Math.abs(panel.y + panel.height / 2 - (layer.y + layer.height / 2))),
    layer: [Math.round(layer.x), Math.round(layer.y), Math.round(layer.width), Math.round(layer.height)],
    width: Math.round(panel.width),
    top: Math.round(panel.y),
    bottom: Math.round(panel.y + panel.height),
  }
}
const middle = await centred()
check(
  middle.across <= 1 && middle.down <= 1 && middle.width >= 560 && middle.top >= 0 && middle.bottom <= view.height &&
    middle.layer[0] === 0 && middle.layer[1] === 0 && middle.layer[2] >= view.width - 20 && middle.layer[3] === view.height,
  'in the middle of the whole screen, not inside the player, and big', JSON.stringify(middle))
await page.screenshot({ path: `${SHOTS}/watching-finale-ask.png` })
const starBox = await stars.boundingBox()
const overStar = (f) => [starBox.x + starBox.width * f, starBox.y + starBox.height / 2]
check(starBox.height >= 55 && starBox.width >= 480, 'the stars are a big target', JSON.stringify(starBox))
await page.mouse.move(...overStar(0.93))
check(await until(async () => (await stars.getAttribute('aria-valuenow')) === '9.5'), 'hovering previews the score before any click', await stars.getAttribute('aria-valuenow'))
const hoveredBox = await stars.boundingBox()
check(Math.abs(hoveredBox.y - starBox.y) < 1 && await rate.getByText('9.5', { exact: true }).isVisible() && !(await rate.locator('[data-star-hint]').isVisible()),
  'the number takes the hint\'s place without moving the stars', JSON.stringify({ before: starBox.y, after: hoveredBox.y }))
const topLine = await rate.getByText('9.5', { exact: true }).locator('xpath=../..').innerText()
check(/9\.5\s*\/10\s*\S+/.test(topLine), 'with its word beside it on the same line', topLine)
await page.mouse.move(...overStar(0.33))
check(await until(async () => (await stars.getAttribute('aria-valuenow')) === '3.5' && (await rate.getByText('3.5', { exact: true }).isVisible())),
  'and the number follows the pointer', await stars.getAttribute('aria-valuenow'))
let scored = page.waitForRequest((r) => r.url().endsWith('/api/score'))
await page.mouse.click(...overStar(0.73))
check((await scored).postDataJSON().score === 75, "a star's left half gives a half point: 7.5 saves as 75")
await page.mouse.move(starBox.x - 40, starBox.y - 60)
check(await until(async () => (await stars.getAttribute('aria-valuetext')) === '7.5 out of 10, Good'), 'and it stays 7.5 once the pointer leaves', await stars.getAttribute('aria-valuetext'))
check(await until(() => rate.getByText('Saved').isVisible()), 'saying it was saved')
check(await rate.getByRole('button', { name: 'Done' }).isVisible(), 'and its button turns into Done')
const gold = await stars.evaluate((el) => {
  const lit = el.lastElementChild
  const s = getComputedStyle(lit)
  const star = lit.firstElementChild.getBoundingClientRect()
  const r = lit.getBoundingClientRect()
  const moving = lit.getAnimations().map((a) => `${a.constructor.name} ${a.playState} ${Math.round(a.currentTime ?? -1)}`)
  return { clip: s.clipPath, inline: lit.getAttribute('style'), moving, color: s.color, opacity: s.opacity, w: Math.round(r.width), star: Math.round(star.width) }
})
check(gold.clip === 'inset(0px 25% 0px 0px)' && gold.opacity === '1' && gold.w > 200 && gold.star > 10 && /oklch\(0\.8/.test(gold.color), 'the stars fill gold up to 7½', JSON.stringify(gold))
await stars.screenshot({ path: `${SHOTS}/watching-stars.png` })
await page.screenshot({ path: `${SHOTS}/watching-rate.png` })
await page.setViewportSize({ width: 390, height: 844 })
await sleep(600)
const phoneRate = await rate.boundingBox()
const phoneStars = await stars.boundingBox()
check(phoneRate.x >= 0 && phoneRate.x + phoneRate.width <= 390 && phoneRate.width >= 340 && phoneStars.height >= 55,
  'on a phone it fills the width with the same tall stars', JSON.stringify({ width: Math.round(phoneRate.width), stars: Math.round(phoneStars.height) }))
const phoneLayer = await page.locator('[data-rate-layer]').boundingBox()
check(Math.abs(phoneRate.x - phoneLayer.x) <= 1 && Math.abs(phoneRate.width - phoneLayer.width) <= 1
  && Math.abs(phoneRate.y + phoneRate.height - (phoneLayer.y + phoneLayer.height)) <= 1
  && (await page.locator('[data-sheet-handle]').isVisible()),
  'as a sheet along the bottom with a handle, like phone apps ask', JSON.stringify({ sheet: phoneRate, layer: phoneLayer }))
await page.screenshot({ path: `${SHOTS}/watching-rate-phone.png` })
await page.setViewportSize({ width: 1280, height: 860 })
await sleep(600)
scored = page.waitForRequest((r) => r.url().endsWith('/api/score'))
await stars.focus()
await page.keyboard.press('ArrowLeft')
check((await scored).postDataJSON().score === 70, 'the left arrow takes half a star off from the keyboard')
check(await until(async () => (await stars.getAttribute('aria-valuenow')) === '7'), 'shown as 7')
check(!(await video.evaluate((v) => v.currentTime < v.duration - 3)), 'and the arrow key does not seek the episode back')
await page.route('**/api/score', (r) => r.fulfill({ status: 502, json: { error: "AniList didn't answer" } }), { times: 1 })
scored = page.waitForRequest((r) => r.url().endsWith('/api/score'))
await page.keyboard.press('ArrowLeft')
check((await scored).postDataJSON().score === 65, 'another half star off')
check(await until(() => rate.getByText("AniList didn't answer").isVisible()), 'a save that fails says why')
check(await until(async () => (await stars.getAttribute('aria-valuenow')) === '7'), 'and the stars go back to the 7 that was saved, not to nothing', await stars.getAttribute('aria-valuenow'))
scored = page.waitForRequest((r) => r.url().endsWith('/api/score'))
await page.keyboard.press('ArrowLeft')
check((await scored).postDataJSON().score === 65, 'trying again from there saves 6.5')
check(await until(() => rate.getByText('Saved').isVisible()), 'and says Saved')
scored = page.waitForRequest((r) => r.url().endsWith('/api/score'))
await rate.getByRole('button', { name: 'Remove' }).click()
check((await scored).postDataJSON().score === 0, 'Remove clears the score')
const quiet = page.waitForRequest((r) => r.url().endsWith('/api/prefs') && r.method() === 'POST')
await rate.getByText("Don't ask again").click()
const quietBody = (await quiet).postDataJSON()
check(quietBody.key === 'playback.ask_score' && quietBody.value === 'false', "Don't ask again turns the question off", JSON.stringify(quietBody))
check(await rate.getByText('Settings › Playback turns it back on.').isVisible(), 'says where to turn it back on')
check(await stars.isVisible(), 'and the stars stay for this time')
await page.screenshot({ path: `${SHOTS}/watching-finale-quiet.png` })
await rate.getByRole('button', { name: 'Not now' }).click()
check(await until(async () => !(await rate.isVisible())), 'Not now closes the question')
check(await finale.getByRole('button', { name: 'Add to Plan to watch' }).isVisible(), 'leaving the finale card in the player')
await page.screenshot({ path: `${SHOTS}/watching-finale.png` })
await api('/api/prefs', { key: 'playback.ask_score', value: 'true' })

franchise = [franchise[0], season('RELEASING')]
await page.goto(`${BASE}/watch/${ANIME}/5`, { waitUntil: 'domcontentloaded' })
await playing()
await page.mouse.move(150, 300)
await page.getByRole('button', { name: 'Full screen', exact: true }).click()
check(await until(() => page.evaluate(() => !!document.fullscreenElement)), 'in full screen')
await runOut()
check(await until(() => stars.isVisible(), 20_000), 'the score question opens there too')
const inFull = await rate.evaluate((el) => !!document.fullscreenElement?.contains(el))
const fullMiddle = await centred()
check(
  inFull && fullMiddle.across <= 1 && fullMiddle.down <= 1 && fullMiddle.top >= 0 && fullMiddle.bottom <= view.height &&
    fullMiddle.layer.join() === `0,0,${view.width},${view.height}`,
  'over the full-screen picture, edge to edge, in its middle', JSON.stringify({ inFull, ...fullMiddle }))
check(await upNext.getByText('Next season', { exact: true }).isVisible(), 'with the next season behind it')
await page.screenshot({ path: `${SHOTS}/watching-rate-full.png` })
check(!(await upNext.getByRole('timer').isVisible()), 'and no countdown while the question is open')
await sleep(6500)
check(page.url().endsWith(`/watch/${ANIME}/5`), 'so nobody is whisked away mid-score', page.url())
await rate.getByRole('button', { name: 'Not now' }).click()
check(await until(() => upNext.getByRole('timer').isVisible()), 'closing it starts the countdown')
await page.screenshot({ path: `${SHOTS}/watching-next-season.png` })
check(await at(1, 990001), 'into the next season')

await page.goto(`${BASE}/watch/${ANIME}/5`, { waitUntil: 'domcontentloaded' })
await playing()
await runOut()
check(await until(() => stars.isVisible(), 20_000), 'the question comes up again')
await page.keyboard.press('Escape')
check(await until(async () => !(await rate.isVisible())), 'Escape closes the question')
check(await upNext.getByText('Next season', { exact: true }).isVisible(), 'and only the question')
for (const [button, panel, what] of [
  [/^Audio & subtitles/, page.getByRole('dialog', { name: 'Audio & subtitles' }), 'the subtitles panel'],
  [/^Sound:/, page.getByRole('menu', { name: 'Sound' }), 'the sound menu'],
]) {
  await page.mouse.move(640, 700)
  await page.getByRole('button', { name: button }).first().click()
  check(await until(() => panel.isVisible()), `${what} opens over the end screen`)
  await page.keyboard.press('Escape')
  check(await until(async () => !(await panel.isVisible())), `Escape closes ${what}`)
  await sleep(300)
  check(await upNext.getByText('Next season', { exact: true }).isVisible(), 'and leaves the end screen up')
}
await page.keyboard.press('Escape')
check(await until(async () => !(await upNext.isVisible())), 'a second Escape puts the end screen away')
check(page.url().endsWith(`/watch/${ANIME}/5`), 'and stays on the episode')

franchise = [franchise[0], { ...season('RELEASING'), romaji: 'Show the Movie', format: 'MOVIE', episodes: 1, cover: lastAired[0].still }]
await page.goto(`${BASE}/watch/${ANIME}/5`, { waitUntil: 'domcontentloaded' })
await playing()
await runOut()
check(await until(() => upNext.getByText('Next film', { exact: true }).isVisible(), 20_000), 'a film after the finale is offered as the next film')
check(await upNext.getByText('Show the Movie', { exact: true }).isVisible(), 'named without an episode number')
await page.setViewportSize({ width: 390, height: 844 })
await sleep(600)
const handle = await page.locator('[data-sheet-handle]').boundingBox()
await page.mouse.move(handle.x + handle.width / 2, handle.y + handle.height / 2)
await page.mouse.down()
for (let y = 20; y <= 200; y += 20) await page.mouse.move(handle.x + handle.width / 2, handle.y + handle.height / 2 + y)
await page.mouse.up()
check(await until(async () => !(await rate.isVisible())), 'on a phone, swiping the sheet down puts the question away')
await page.setViewportSize({ width: 1280, height: 860 })
await sleep(600)
const posterBox = await upNext.locator('img').first().boundingBox()
check(!!posterBox && posterBox.height > posterBox.width * 1.4, 'its poster stands upright, not cropped into a wide frame', JSON.stringify(posterBox))
await page.screenshot({ path: `${SHOTS}/watching-next-film.png` })
await upNext.getByRole('button', { name: 'Cancel' }).click()
check(await until(async () => !(await upNext.isVisible())), 'Cancel puts it away')

franchise = [franchise[0]]
await page.route('**/api/recommend?*', (r) =>
  r.fulfill({ json: { source: 'anilist', items: [1, 2, 3, 4].map((i) => ({ id: 880000 + i, title: `Like ${i}`, romaji: `Like ${i}`, cover: lastAired[0].still })) } }))
await page.goto(`${BASE}/watch/${ANIME}/5`, { waitUntil: 'domcontentloaded' })
await playing()
await runOut()
const end = page.getByRole('dialog', { name: 'Season finale' })
check(await until(() => end.getByText("You've seen every episode.").isVisible(), 20_000), 'with nothing to come, the end')
check(await until(async () => (await end.getByText('More like this').isVisible()) && (await end.getByRole('link').count()) === 3, 10_000),
  'and three shows like it', String(await end.getByRole('link').count()))
await rate.getByRole('button', { name: 'Not now' }).click()
await page.screenshot({ path: `${SHOTS}/watching-the-end.png` })
await api('/api/prefs', { key: 'playback.ask_score', value: 'false' })
await page.goto(`${BASE}/watch/${ANIME}/5`, { waitUntil: 'domcontentloaded' })
await playing()
await runOut()
check(await until(() => end.getByText("You've seen every episode.").isVisible(), 20_000), 'with the score question turned off')
await sleep(800)
check(!(await rate.isVisible()) && !(await page.getByRole('slider', { name: 'Your score' }).isVisible()), 'nothing asks')
await api('/api/prefs', { key: 'playback.ask_score', value: 'true' })

const due = Math.floor(Date.now() / 1000) + 3 * 86400
await page.unroute(`**/api/episodes?id=${ANIME}`)
await page.route(`**/api/episodes?id=${ANIME}`, (r) => r.fulfill({ json: { items: [...lastAired, ep(6, { airDate: due, local: false })], count: 3 } }))
await page.goto(`${BASE}/watch/${ANIME}/5`, { waitUntil: 'domcontentloaded' })
await playing()
await runOut()
const later = page.getByRole('dialog', { name: 'Next episode' })
check(await until(() => later.getByText(/Episode 6 airs in/).isVisible(), 20_000), 'still airing, it says when the next one airs', await later.innerText().catch(() => ''))
const outButton = page.getByRole('button', { name: /^Episode 6 · out / })
check(await outButton.isVisible(), 'the page names the day episode 6 is out', await outButton.innerText().catch(() => ''))
await outButton.click({ timeout: 5000 }).catch(() => {})
const notOut = page.getByRole('dialog', { name: 'Not out yet' })
check(
  (await until(() => notOut.getByRole('button', { name: "Download it when it's out" }).isVisible())) &&
    ((await notOut.getByRole('button', { name: "Tell me when it's out" }).isVisible()) ||
      (await notOut.getByText('Alerts are on for this show.').isVisible())),
  'and its popover offers an alert and a download for when it is out',
  await notOut.innerText().catch(() => ''),
)
await page.close()

const viewer = async (path, prepare) => {
  const context = await browser.newContext({ viewport: { width: 1280, height: 860 } })
  if (prepare) await prepare(context)
  const on = await context.newPage()
  on.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))
  await on.goto(`${BASE}${path}`, { waitUntil: 'domcontentloaded' })
  const plays = () => until(() => on.locator('video').evaluate((v) => !v.paused && v.currentTime > 0), 60_000)
  const toEnd = () => on.locator('video').evaluate((v) => {
    v.currentTime = v.duration - 0.6
    void v.play()
  })
  const reaches = (n) => until(() => on.url().endsWith(`/watch/${ANIME}/${n}`), 30_000)
  return { context, on, plays, toEnd, reaches, asks: on.getByRole('dialog', { name: 'Still watching?' }) }
}

const there = await viewer(`/anime/${ANIME}`)
await there.on.locator(`a[href="/watch/${ANIME}/1"]`).first().click()
for (const n of [1, 2, 3]) {
  check((await there.reaches(n)) && (await there.plays()), `someone there watches episode ${n}`, there.on.url())
  await there.on.mouse.move(400 + 20 * n, 400)
  await there.on.mouse.move(420 + 20 * n, 410)
  await sleep(300)
  await there.toEnd()
}
check(await until(() => there.on.getByRole('region', { name: 'Up next' }).isVisible(), 20_000), 'at the end of the third they get the usual Up next card')
check((await there.asks.count()) === 0, 'and are not asked if they are still watching')
await there.on.goBack()
check(await until(() => there.on.url().endsWith(`/anime/${ANIME}`)), 'after three episodes one press of Back leaves the player', there.on.url())
await there.context.close()

const gone = await viewer(`/watch/${ANIME}/1`)
for (const n of [1, 2, 3]) {
  await gone.reaches(n)
  await gone.plays()
  await gone.toEnd()
}
check(await until(() => gone.asks.isVisible(), 20_000), 'left alone again, it asks')
await gone.asks.getByRole('button', { name: 'Stop here' }).click()
check(await until(async () => (await gone.asks.count()) === 0), 'Stop here puts the question away')
await sleep(7000)
check(gone.on.url().endsWith(`/watch/${ANIME}/3`), 'and stays on the episode', gone.on.url())
await gone.context.close()

const sleeper = await viewer(`/watch/${ANIME}/1`, (context) => context.clock.install())
await sleeper.plays()
const timerButton = sleeper.on.getByRole('button', { name: /^Player settings/ })
await sleeper.on.mouse.move(640, 400)
await timerButton.click()
await sleeper.on.getByRole('menuitem', { name: /^Sleep timer/ }).click()
await sleeper.on.getByRole('menuitemradio', { name: '15 minutes' }).click()
check(await until(async () => /15 min left/.test(await timerButton.getAttribute('aria-label'))), 'a timer of 15 minutes is set')
await sleeper.on.clock.fastForward('15:05')
const stopped = () => sleeper.on.locator('video').evaluate((v) => v.paused)
check(await until(stopped), 'when the 15 minutes are up the episode pauses')
check(await until(() => sleeper.on.getByText('Paused by the sleep timer').last().isVisible()), 'saying why')
await sleeper.on.keyboard.press('k')
check(await sleeper.plays(), 'and plays on when asked')
await sleep(1000)
check(!(await stopped()) && !(await sleeper.on.getByText('Paused by the sleep timer').isVisible()) && !/min left/.test(await timerButton.getAttribute('aria-label')),
  'with the timer cleared', await timerButton.getAttribute('aria-label'))
await sleeper.context.close()

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures === 0 ? '\nall passed' : `\n${failures} FAILED`)
process.exit(failures === 0 ? 0 : 1)
