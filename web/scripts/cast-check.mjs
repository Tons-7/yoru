import { chromium } from 'playwright'
import { prepareLocalEpisode } from './harness-lib.mjs'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const ANIME = Number(process.env.YORU_ANIME ?? 127230)
const SHOTS = process.env.SHOTS ?? '.'
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const until = async (fn, ms = 8000) => {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(150)) if (await fn().catch(() => false)) return true
  return false
}

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}

check(await prepareLocalEpisode({ base: BASE, lib: process.env.YORU_LIB, anime: ANIME }), 'test episode ready')

const fakeSdk = `(() => {
  const listeners = {}
  const on = (t, f) => (listeners[t] ??= []).push(f)
  const off = (t, f) => (listeners[t] = (listeners[t] ?? []).filter((g) => g !== f))
  const fire = (t) => (listeners[t] ?? []).forEach((f) => f())
  let state = window.__castNoTV ? 'NO_DEVICES_AVAILABLE' : 'NOT_CONNECTED'
  window.__castFound = () => { state = 'NOT_CONNECTED'; fire('caststatechanged') }
  window.__castLost = () => { state = 'NO_DEVICES_AVAILABLE'; fire('caststatechanged') }
  const player = { currentTime: 0, duration: 0, isPaused: true, isConnected: false }
  const session = {
    getCastDevice: () => ({ friendlyName: 'Living Room TV' }),
    loadMedia: async (req) => {
      window.__castLoaded = JSON.parse(JSON.stringify(req))
      Object.assign(player, { currentTime: req.currentTime, duration: 180, isPaused: false, isConnected: true,
        mediaInfo: { contentId: req.media.contentId } })
      fire('anyChanged')
    },
    getSessionObj: () => ({
      queueLoad: (req, done) => {
        window.__castQueued = JSON.parse(JSON.stringify(req))
        const first = req.items[req.startIndex ?? 0]
        Object.assign(player, { currentTime: first.startTime, duration: 180, isPaused: false, isConnected: true,
          mediaInfo: { contentId: first.media.contentId } })
        let at = req.startIndex ?? 0
        window.__castNextItem = () => {
          at++
          Object.assign(player, { currentTime: 0, mediaInfo: { contentId: req.items[at].media.contentId } })
          fire('anyChanged')
        }
        fire('anyChanged')
        done()
      },
    }),
  }
  window.__castTVAt = (currentTime, duration) => {
    Object.assign(player, { currentTime, duration: duration ?? player.duration })
    fire('anyChanged')
  }
  window.__castTVEnds = () => {
    Object.assign(player, { currentTime: 0, isPaused: false, mediaInfo: null })
    fire('anyChanged')
  }
  window.__castTVPaused = () => player.isPaused
  window.__castOther = () => {
    Object.assign(player, { currentTime: 999, duration: 1400, mediaInfo: { contentId: 'http://elsewhere/other.m3u8' } })
    fire('anyChanged')
  }
  const ctx = {
    setOptions: (o) => (window.__castOptions = o),
    getCastState: () => state,
    getCurrentSession: () => (state === 'CONNECTED' ? session : null),
    requestSession: async () => {
      if (window.__castCancel) {
        window.__castClosed = true
        throw new Error('cancel')
      }
      state = 'CONNECTED'
      fire('caststatechanged')
    },
    endCurrentSession: () => { state = 'NOT_CONNECTED'; player.isConnected = false; fire('caststatechanged') },
    addEventListener: on, removeEventListener: off,
  }
  class Obj { constructor(...a) { this.args = a } }
  window.cast = { framework: {
    CastContext: { getInstance: () => ctx },
    CastContextEventType: { CAST_STATE_CHANGED: 'caststatechanged' },
    RemotePlayer: function () { return player },
    RemotePlayerController: function () {
      return { playOrPause: () => { player.isPaused = !player.isPaused; fire('anyChanged') },
        seek: () => fire('anyChanged'), addEventListener: on, removeEventListener: off }
    },
    RemotePlayerEventType: { ANY_CHANGE: 'anyChanged' },
  } }
  class MediaInfo { constructor(contentId, contentType) { this.contentId = contentId; this.contentType = contentType } }
  class LoadRequest { constructor(media) { this.media = media } }
  class Track { constructor(trackId, type) { this.trackId = trackId; this.type = type } }
  class QueueItem { constructor(media) { this.media = media } }
  class QueueLoadRequest { constructor(items) { this.items = items } }
  window.chrome = window.chrome || {}
  window.chrome.cast = {
    AutoJoinPolicy: { ORIGIN_SCOPED: 'origin_scoped' },
    Image: class { constructor(url) { this.url = url } },
    media: {
      DEFAULT_MEDIA_RECEIVER_APP_ID: 'CC1AD845', MediaInfo, GenericMediaMetadata: Obj, LoadRequest, Track, TextTrackStyle: Obj,
      QueueItem, QueueLoadRequest,
      TrackType: { TEXT: 'TEXT' }, TextTrackType: { SUBTITLES: 'SUBTITLES' }, StreamType: { BUFFERED: 'BUFFERED' },
      HlsSegmentFormat: { FMP4: 'fmp4' }, HlsVideoSegmentFormat: { FMP4: 'fmp4' },
    },
  }
  setTimeout(() => window.__onGCastApiAvailable?.(true), 50)
})()`

const browser = await chromium.launch({ channel: 'chromium' })
const page = await browser.newPage({ viewport: { width: 1280, height: 800 } })
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))
await page.route('https://www.gstatic.com/cv/js/sender/**', (route) => route.fulfill({ contentType: 'text/javascript', body: fakeSdk }))

try {
  await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
  const video = page.locator('video').first()
  await video.waitFor({ timeout: 30_000 })
  await page.waitForFunction(() => (document.querySelector('video')?.readyState ?? 0) >= 2, null, { timeout: 30_000 }).catch(() => {})
  await video.evaluate((v) => (v.currentTime = 42))
  await video.hover()

  const castButton = page.getByRole('button', { name: 'Cast to a TV' })
  check(await until(() => castButton.isVisible(), 15_000), 'the player offers a Cast button where a device is about')

  await castButton.click()
  const needs = page.getByRole('dialog', { name: 'Cast to a TV' })
  check(await until(() => needs.isVisible()), 'with Yoru unreachable from the TV, Cast lists what casting needs')
  const need = (label) => needs.locator('li', { has: page.getByText(label, { exact: true }) })
  check(await need('Access from other devices').getByLabel('Missing').isVisible(), 'naming access from other devices as missing')
  check(await need('Access from other devices').getByRole('button', { name: 'Turn on' }).isVisible(), 'with Turn on right there')
  check(await need('A browser that can cast').getByLabel('Done').isVisible() && await need('A secure address').getByLabel('Done').isVisible(),
    'and what is already met as done')
  await page.keyboard.press('Escape')
  check(await until(async () => !(await needs.isVisible())), 'Escape closes it')

  await page.route('**/api/access', (route) => route.fulfill({ json: { reachable: true, urls: [], canSwitch: true, host: true } }))
  await page.route('**/api/stream/*/cast*', (route) => route.fulfill({ json: {
    url: `${BASE}/c/signed/playlist.m3u8`, subtitles: [{ index: 2, language: 'eng', url: `${BASE}/c/signed/sub-2.vtt` }],
  } }))
  await page.reload({ waitUntil: 'domcontentloaded' })
  await video.waitFor({ timeout: 30_000 })
  await page.waitForFunction(() => (document.querySelector('video')?.readyState ?? 0) >= 2, null, { timeout: 30_000 }).catch(() => {})
  await video.evaluate((v) => (v.currentTime = 42))
  await video.hover()
  await castButton.click()
  const loaded = await until(() => page.evaluate(() => !!window.__castLoaded), 8000) && await page.evaluate(() => window.__castLoaded)
  const media = loaded?.media ?? {}
  check(media.contentId === `${BASE}/c/signed/playlist.m3u8` && media.contentType === 'application/x-mpegURL',
    "the TV is sent Yoru's signed playlist", JSON.stringify(media).slice(0, 200))
  check(media.hlsSegmentFormat === 'fmp4' && media.hlsVideoSegmentFormat === 'fmp4', 'told the segments are fragmented MP4')
  check(Math.abs((loaded?.currentTime ?? 0) - 42) < 2, 'it starts where the episode had got to', String(loaded?.currentTime))
  check(media.tracks?.length === 1 && media.tracks[0].trackContentType === 'text/vtt', 'with the subtitles as WebVTT')

  const panel = page.getByText('Playing on')
  check(await until(() => panel.isVisible()), 'the player becomes the TV’s remote')
  check(await page.getByText('Living Room TV', { exact: true }).isVisible(), 'naming the TV')
  check(await video.evaluate((v) => v.paused), 'the video here waits')
  await page.screenshot({ path: `${SHOTS}/cast-panel.png` })
  await page.getByRole('button', { name: 'Pause on the TV' }).click()
  check(await until(() => page.getByRole('button', { name: 'Play on the TV' }).isVisible()), 'pause reaches the TV')

  await page.getByRole('button', { name: 'Stop casting', exact: true }).click()
  check(await until(async () => !(await panel.isVisible())), 'Stop casting hands back to this device')

  await video.hover()
  await castButton.click()
  check(await until(() => panel.isVisible()), 'cast again')
  await page.evaluate(() => window.__castOther())
  check(await until(async () => !(await panel.isVisible())), 'another stream on the TV hands this player back')
  check(await video.evaluate((v) => v.currentTime < 900), "the video here doesn't take the other stream's time",
    String(await video.evaluate((v) => v.currentTime)))
  await page.evaluate(() => window.cast.framework.CastContext.getInstance().endCurrentSession(true))

  await page.unroute('**/api/stream/*/cast*')
  const queued = (n) => ({
    key: `${ANIME}-${n}`, url: `${BASE}/c/next${n}/playlist.m3u8`, title: 'Show', subtitle: `Episode ${n}`,
    subtitles: [{ index: 0, language: 'eng', url: `${BASE}/c/next${n}/sub-auto.vtt` }],
  })
  let castAsked = ''
  await page.route('**/api/stream/*/cast*', (route) => {
    castAsked = route.request().url()
    return route.fulfill({ json: {
      url: `${BASE}/c/signed/playlist.m3u8`, subtitles: [{ index: 2, language: 'eng', url: `${BASE}/c/signed/sub-2.vtt` }],
      queue: [queued(2), queued(3)],
    } })
  })
  await video.evaluate((v) => (v.currentTime = 42))
  await video.hover()
  await castButton.click()
  const queue = await until(() => page.evaluate(() => !!window.__castQueued), 8000) && await page.evaluate(() => window.__castQueued)
  const items = queue?.items ?? []
  check(/[?&]sub=eng/.test(castAsked), "the shown subtitles' language is asked for, for the queued episodes to follow", castAsked)
  check(items.length === 3 && items[1].media.contentId === `${BASE}/c/next2/playlist.m3u8`,
    'the TV is given this episode and the two after', JSON.stringify(items.map((i) => i.media.contentId)))
  check(Math.abs((items[0]?.startTime ?? 0) - 42) < 2 && items[1]?.startTime === 0, 'the first from where it got to, the next from the start')
  check(items.every((i) => i.autoplay === true && i.preloadTime > 0), 'each plays on its own, loaded a little before')
  check(items[1]?.media.tracks?.[0]?.trackContentId?.endsWith('/sub-auto.vtt') && items[1]?.activeTrackIds?.[0] === 1,
    "with subtitles in this episode's language shown", JSON.stringify(items[1]?.media.tracks ?? []))
  check(await until(() => panel.isVisible()), 'the player is the remote for it')
  const reports = []
  await page.route('**/api/progress', (route) => {
    reports.push(route.request().postDataJSON())
    return route.continue()
  })
  await page.evaluate(() => window.__castTVAt(150))
  await sleep(300)
  await page.evaluate(() => window.__castTVAt(1, 1300))
  await sleep(300)
  await page.evaluate(() => window.__castNextItem())
  check(await until(async () => page.url().endsWith(`/watch/${ANIME}/2`), 10_000), 'the TV going on to episode 2 takes this page there',
    page.url())
  check(await page.evaluate(() => [...document.querySelectorAll('video')].every((v) => v.paused)), "and nothing plays here while the TV does")
  const ones = reports.filter((r) => r.episode === 1)
  check(ones.length > 0 && ones.every((r) => Math.abs(r.position - 150) < 1 && Math.abs(r.duration - 180) < 1),
    "episode 1's last reports are where the TV left it, not the next one's place or where casting began", JSON.stringify(reports))
  await page.unroute('**/api/progress')
  await page.evaluate(() => window.cast.framework.CastContext.getInstance().endCurrentSession(true))
  await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
  await video.waitFor({ timeout: 30_000 })
  await page.waitForFunction(() => (document.querySelector('video')?.readyState ?? 0) >= 2, null, { timeout: 30_000 }).catch(() => {})

  await page.route('**/api/play', (route) => route.continue({ postData: JSON.stringify({ ...route.request().postDataJSON(), episode: 1 }) }))
  const player = page.getByRole('region', { name: 'Video player' })
  const nextButton = player.getByRole('button', { name: /^(Next|Up next)/ })
  const sentToTV = async (n) =>
    (await until(() => page.evaluate(() => !!window.__castQueued), 30_000)) && new RegExp(`/api/stream/${ANIME}-${n}[^/]*/cast`).test(castAsked)
  const silent = () => page.evaluate(() => [...document.querySelectorAll('video')].every((v) => v.paused))
  await video.hover()
  await castButton.click()
  check(await until(() => panel.isVisible()), 'casting episode 1 again')
  await page.evaluate(() => (window.__castQueued = undefined))
  await nextButton.first().click({ timeout: 5000 }).catch(() => {})
  check(await until(async () => page.url().endsWith(`/watch/${ANIME}/2`)), 'Next can be pressed while the TV plays', page.url())
  check(await sentToTV(2), 'and sends episode 2 to the TV', castAsked)
  check((await until(() => panel.isVisible())) && (await silent()), 'the page stays its remote and plays nothing here')
  await page.evaluate(() => {
    window.__castQueued = undefined
    window.__castTVEnds()
  })
  check(await until(async () => !(await panel.isVisible())), 'an episode over on the TV closes the remote')
  await player.hover()
  await nextButton.first().click({ timeout: 5000 }).catch(() => {})
  check((await sentToTV(3)) && (await until(() => panel.isVisible())) && (await silent()), 'Next after it still goes to the TV', castAsked)

  await page.setViewportSize({ width: 390, height: 844 })
  const minimize = player.getByRole('button', { name: 'Minimize' })
  check(await until(() => minimize.isVisible()), 'on a phone the cast screen keeps Minimize')
  await sleep(400)
  await page.screenshot({ path: `${SHOTS}/cast-panel-phone.png` })
  for (const width of [390, 360]) {
    await page.setViewportSize({ width, height: 844 })
    await sleep(300)
    const frame = await player.boundingBox()
    const spots = {
      Minimize: await minimize.boundingBox(),
      'Audio & subtitles': await player.getByRole('button', { name: 'Audio & subtitles' }).boundingBox(),
      More: await player.getByRole('button', { name: /^More/ }).boundingBox(),
      'Back 10': await page.getByRole('button', { name: 'Back 10 seconds on the TV' }).boundingBox(),
      Pause: await page.getByRole('button', { name: 'Pause on the TV' }).boundingBox(),
      Next: await nextButton.last().boundingBox(),
      'Stop casting': await page.getByRole('button', { name: 'Stop casting', exact: true }).boundingBox(),
    }
    const names = Object.keys(spots)
    const wrong = names.filter((n) => {
      const b = spots[n]
      return !b || b.width < 40 || b.height < 40 || b.x < frame.x || b.x + b.width > frame.x + frame.width || b.y < frame.y || b.y + b.height > frame.y + frame.height + 1
    })
    const cross = names.flatMap((a, i) => names.slice(i + 1).filter((b) => {
      const [p, q] = [spots[a], spots[b]]
      return p && q && p.x < q.x + q.width - 1 && q.x < p.x + p.width - 1 && p.y < q.y + q.height - 1 && q.y < p.y + p.height - 1
    }).map((b) => `${a} on ${b}`))
    check(wrong.length === 0 && cross.length === 0, `at ${width}px every button of the cast screen fits and none covers another`, [...wrong, ...cross].join(', '))
  }
  await page.setViewportSize({ width: 390, height: 844 })
  await player.getByRole('button', { name: 'Audio & subtitles' }).click({ timeout: 5000 }).catch(() => {})
  const tracks = page.getByRole('dialog', { name: 'Audio & subtitles' })
  check(await until(() => tracks.isVisible()), 'Audio & subtitles opens over it')
  await tracks.getByText('Off', { exact: true }).first().click({ timeout: 5000 }).catch(() => {})
  check(await until(() => page.getByText('The TV keeps its subtitles until you cast again').first().isVisible()), 'and says the TV keeps its subtitles')
  await tracks.getByRole('button', { name: 'Done' }).click({ timeout: 5000 }).catch(() => {})
  await player.getByRole('button', { name: /^More/ }).click({ timeout: 5000 }).catch(() => {})
  check(await until(() => page.getByRole('menu', { name: 'Player settings' }).isVisible()), 'and so does More')
  await page.keyboard.press('Escape')
  await minimize.click({ timeout: 5000 }).catch(() => {})
  check(await until(async () => !page.url().includes('/watch/')), 'Minimize leaves the page', page.url())
  await page.getByRole('button', { name: 'Pause', exact: true }).last().click({ timeout: 5000 }).catch(() => {})
  check((await until(() => page.evaluate(() => window.__castTVPaused()))) && (await silent()), "the small player's Pause pauses the TV, and nothing plays here")
  await page.getByRole('button', { name: 'Expand the player' }).first().click({ timeout: 5000 }).catch(() => {})
  check(await until(() => panel.isVisible()), 'opened again, it is the remote')
  await page.unroute('**/api/play')
  await page.evaluate(() => window.cast.framework.CastContext.getInstance().endCurrentSession(true))
  await page.setViewportSize({ width: 1280, height: 800 })
  await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
  await video.waitFor({ timeout: 30_000 })
  await page.waitForFunction(() => (document.querySelector('video')?.readyState ?? 0) >= 2, null, { timeout: 30_000 }).catch(() => {})

  await fetch(`${BASE}/api/prefs`, {
    method: 'POST', headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ key: 'cast.burn_subtitles', value: 'true' }),
  })
  let asked = ''
  await page.unroute('**/api/stream/*/cast*')
  await page.route('**/api/stream/*/cast*', (route) => {
    asked = route.request().url()
    return route.fulfill({ json: { url: `${BASE}/c/burned/playlist.m3u8`, subtitles: [], burned: true } })
  })
  await page.evaluate(() => (window.__castLoaded = undefined))
  await page.reload({ waitUntil: 'domcontentloaded' })
  await video.waitFor({ timeout: 30_000 })
  await page.waitForFunction(() => (document.querySelector('video')?.readyState ?? 0) >= 2, null, { timeout: 30_000 }).catch(() => {})
  await video.hover()
  await page.getByRole('button', { name: 'Cast to a TV' }).click()
  const burned = await until(() => page.evaluate(() => !!window.__castLoaded), 8000) && await page.evaluate(() => window.__castLoaded)
  check(/[?&]burn=\d+&delay=/.test(asked), 'with the setting on, the shown track is asked for drawn in, with its delay', asked)
  check(burned?.media?.contentId === `${BASE}/c/burned/playlist.m3u8` && (burned?.media?.tracks ?? []).length === 0,
    'and the TV gets the picture with them, no text track beside', JSON.stringify(burned?.media ?? {}).slice(0, 160))
  await page.getByRole('button', { name: 'Stop casting', exact: true }).click()
  check(await until(async () => !(await panel.isVisible())), 'Stop casting hands the drawn-in cast back')

  await page.addInitScript(() => (window.__castNoTV = true))
  await page.reload({ waitUntil: 'domcontentloaded' })
  await video.waitFor({ timeout: 30_000 })
  await video.hover()
  check(await until(() => castButton.isVisible(), 15_000), 'with no TV found, the Cast button is still there')
  await castButton.click()
  check(await until(() => need('A TV on this Wi-Fi').getByText(/None found yet/).isVisible()), 'saying no TV is found yet, and what kind')
  await sleep(400)
  await page.screenshot({ path: `${SHOTS}/cast-needs.png` })
  await page.setViewportSize({ width: 390, height: 844 })
  await sleep(400)
  let box = await needs.boundingBox()
  check(!!box && box.y >= 0, 'turned to a phone with the list open, it stays on screen', JSON.stringify(box))
  await page.keyboard.press('Escape')
  await video.hover()
  await castButton.click()
  await sleep(400)
  await page.screenshot({ path: `${SHOTS}/cast-needs-phone.png` })
  box = await needs.boundingBox()
  check(!!box && box.x >= 0 && box.x + box.width <= 390 && box.y >= 0, 'on a phone the list fits the screen', JSON.stringify(box))
  for (const width of [390, 360]) {
    await page.setViewportSize({ width, height: 844 })
    let fs = null
    for (let i = 0; i < 15; i++) {
      await sleep(200)
      fs = await page.getByRole('region', { name: 'Video player' }).getByRole('button', { name: 'Full screen', exact: true }).boundingBox()
      if (fs && fs.x + fs.width <= width) break
    }
    check(!!fs && fs.x + fs.width <= width, `at ${width}px Full screen is still in the bar`, JSON.stringify(fs))
  }
  await page.setViewportSize({ width: 1280, height: 800 })
  await page.evaluate(() => window.__castFound())
  check(await until(() => needs.getByRole('button', { name: 'Choose a TV' }).isVisible()), 'a TV turning up makes it ready to cast')

  await page.evaluate(() => window.__castLost())
  asked = ''
  await page.evaluate(() => {
    window.__castLoaded = null
    window.__castClosed = false
    window.__castCancel = true
  })
  const look = () => need('A TV on this Wi-Fi').getByRole('button', { name: 'Look for TVs' })
  check(await until(() => look().isVisible()), 'with none found, the list offers to look for TVs')
  await look().click()
  check(await until(() => page.evaluate(() => window.__castClosed), 5000), "Look for TVs opens Chrome's list")
  const sentAnyway = await until(async () => asked !== '', 1500)
  check(!sentAnyway && (await page.evaluate(() => !window.__castLoaded)), "closing Chrome's list without a TV sends nothing", asked)
  await page.evaluate(() => (window.__castCancel = false))
  await castButton.click()
  await look().click()
  check(await until(() => page.evaluate(() => !!window.__castLoaded), 8000), 'a TV picked from that list gets the episode')
  await page.getByRole('button', { name: 'Stop casting', exact: true }).click()
  check(await until(async () => !(await panel.isVisible())), 'and Stop casting hands it back')

  const setPref = (key, value) => fetch(`${BASE}/api/prefs`, { method: 'POST', body: JSON.stringify({ key, value, animeId: ANIME }) })
  const audioWas = (await (await fetch(`${BASE}/api/prefs?anime=${ANIME}`)).json()).effective?.['audio.prefer'] ?? 'sub'
  await setPref('audio.prefer', 'either')
  await page.route('**/api/play', async (route) => {
    const body = route.request().postDataJSON()
    delete body.infoHash
    const res = await route.fetch({ postData: JSON.stringify(body) })
    await route.fulfill({ response: res, json: { ...(await res.json()), infoHash: 'ab'.repeat(20), source: 'torrent' } })
  })
  await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
  await video.waitFor({ timeout: 30_000 })
  await page.waitForFunction(() => (document.querySelector('video')?.readyState ?? 0) >= 2, null, { timeout: 30_000 }).catch(() => {})
  await until(() => page.evaluate(() => !!window.__castOptions))
  await page.evaluate(() => window.__castFound())
  await sleep(500)
  await video.hover()
  await castButton.click()
  check(await until(() => panel.isVisible()), 'an episode is on the TV before a room opens', (await needs.innerText().catch(() => '')).replace(/\n/g, ' | '))
  await page.evaluate(() => window.__castTVAt(90))
  const opens = []
  page.on('request', (r) => {
    if (r.method() === 'POST' && /\/api\/(play|stream\/open)(\?|$)/.test(r.url())) opens.push(new URL(r.url()).pathname)
  })
  const roomAsked = page.waitForRequest((r) => r.url().endsWith('/api/together') && r.method() === 'POST')
  await page.getByRole('button', { name: 'Watch together' }).click()
  await page.getByRole('button', { name: 'Open room' }).click()
  const roomStart = (await roomAsked).postDataJSON()
  check(Math.abs(roomStart.position - 90) < 2, 'the room starts where the TV had got to', String(roomStart.position))
  check(await until(async () => !(await panel.isVisible())), 'and the TV lets go of the episode')
  check(await until(() => page.getByText(/^Casting stopped\. It isn't possible in a room yet\.$/).first().isVisible()), 'saying why')
  await sleep(3000)
  check(opens.length === 0, 'with "Whichever is ready first", opening the room loads nothing again', opens.join(', '))
  await page.evaluate(() => { window.__castLoaded = null; const v = document.querySelector('video'); v.muted = true; return v.play().catch(() => {}) })
  await video.hover()
  await castButton.click()
  check(await until(() => page.getByText(/^Casting isn't possible in a room yet\. Leave the room to cast\.$/).first().isVisible()), 'Cast in a room says it is not possible yet')
  await sleep(1000)
  check(await page.evaluate(() => !window.__castLoaded && !document.querySelector('video').paused), 'and the room plays on')
  await setPref('audio.prefer', audioWas)
  await page.unroute('**/api/play')
  await page.evaluate(() => sessionStorage.clear())
  await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })

  await page.unroute('https://www.gstatic.com/cv/js/sender/**')
  await page.route('https://www.gstatic.com/cv/js/sender/**', (route) =>
    route.fulfill({ contentType: 'text/javascript', body: 'setTimeout(() => window.__onGCastApiAvailable?.(false), 50)' }))
  await page.reload({ waitUntil: 'domcontentloaded' })
  await video.waitFor({ timeout: 30_000 })
  await video.hover()
  await castButton.click()
  check(await until(() => need('A browser that can cast').getByText(/Turn on Media Router/).isVisible()), 'with casting off, it names the switch')
  check(await need('A TV on this Wi-Fi').getByLabel('Not known yet').isVisible(), 'and cannot say yet whether a TV is about')
  check(errors.length === 0, 'no page errors', errors.join(' | '))
} finally {
  await browser.close()
}
console.log(failures === 0 ? '\nall checks passed' : `\n${failures} check(s) failed`)
process.exit(failures === 0 ? 0 : 1)
