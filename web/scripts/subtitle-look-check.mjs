import { renameSync } from 'node:fs'
import { join } from 'node:path'
import { chromium } from 'playwright'
import { prepareLocalEpisode } from './harness-lib.mjs'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const ANIME = process.env.YORU_ANIME ?? '127230'
const SHOTS = process.env.SHOTS ?? '.'
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}

const LIB = process.env.YORU_LIB
renameSync(join(LIB, 'Yoru Test Show - 01.mkv'), join(LIB, '[E2E] Yoru Test Show - 01.mkv'))
check(await prepareLocalEpisode({ base: BASE, lib: LIB, anime: ANIME }), 'test episode ready')

const browser = await chromium.launch({ args: ['--autoplay-policy=no-user-gesture-required'] })
const page = await browser.newPage({ viewport: { width: 1280, height: 800 } })
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))

const video = () => page.locator('video')
async function waitPlaying() {
  for (let i = 0; i < 60; i++) {
    await sleep(1000)
    const s = await page.evaluate(() => {
      const v = document.querySelector('video')
      return v && { t: v.currentTime, paused: v.paused, ready: v.readyState }
    })
    if (s && s.t > 1 && !s.paused) return true
    if (s && s.paused && s.ready >= 3) await page.evaluate(() => document.querySelector('video')?.play().catch(() => {}))
  }
  return false
}

async function holdAt(t) {
  await page.evaluate((at) => {
    const v = document.querySelector('video')
    v.pause()
    v.currentTime = at
  }, t)
  await sleep(2500)
}

async function shot(name) {
  const box = await video().boundingBox()
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2)
  await sleep(600)
  const clip = { x: box.x, y: box.y + box.height * 0.66, width: box.width, height: box.height * 0.34 }
  return (await page.screenshot({ clip, path: `${SHOTS}/${name}.png` })).toString('base64')
}

function changed(a, b) {
  return page.evaluate(
    async ([a, b]) => {
      const read = async (data) => {
        const img = new Image()
        img.src = `data:image/png;base64,${data}`
        await img.decode()
        const c = document.createElement('canvas')
        c.width = img.width
        c.height = img.height
        const ctx = c.getContext('2d')
        ctx.drawImage(img, 0, 0)
        return ctx.getImageData(0, 0, c.width, c.height).data
      }
      const [pa, pb] = await Promise.all([read(a), read(b)])
      let n = 0
      for (let i = 0; i < pa.length; i += 4) {
        if (Math.abs(pa[i] - pb[i]) + Math.abs(pa[i + 1] - pb[i + 1]) + Math.abs(pa[i + 2] - pb[i + 2]) > 60) n++
      }
      return n
    },
    [a, b],
  )
}

function white(data) {
  return page.evaluate(async (b64) => {
    const img = new Image()
    img.src = `data:image/png;base64,${b64}`
    await img.decode()
    const c = document.createElement('canvas')
    c.width = img.width
    c.height = img.height
    const ctx = c.getContext('2d')
    ctx.drawImage(img, 0, 0)
    const d = ctx.getImageData(0, 0, c.width, c.height).data
    let n = 0
    for (let i = 0; i < d.length; i += 4) if (d[i] > 240 && d[i + 1] > 240 && d[i + 2] > 240) n++
    return n
  }, data)
}

const menu = page.getByRole('dialog', { name: 'Audio & subtitles' })
const sizes = menu.getByRole('radiogroup', { name: 'Size' })
const size = (name) => sizes.getByRole('radio', { name, exact: true })
const sizeIs = (name) =>
  sizes.getByRole('radio', { name, exact: true, checked: true }).waitFor({ timeout: 3000 }).then(() => true, () => false)
const openMenu = async () => {
  await page.getByRole('region', { name: 'Video player' }).getByRole('button', { name: 'Audio & subtitles' }).click()
  await menu.waitFor({ timeout: 5000 })
  await menu.getByRole('button', { name: /^Size, look and timing/ }).click()
}

await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
check(await waitPlaying(), 'playback started')
await sleep(3000)

await holdAt(8.5)
const normal = await shot('look-size-100')
await openMenu()
await size('Extra large').click()
check(await sizeIs('Extra large'), 'size reads Extra large')
await page.keyboard.press('Escape')
await sleep(1500)
const bigger = await shot('look-size-130')
const grown = await changed(normal, bigger)
check(grown > 1000, 'larger size redraws the dialogue', `${grown} px changed`)
const [smallText, largeText] = [await white(normal), await white(bigger)]
check(largeText > smallText + 200, 'and the letters are bigger, not smaller', `${smallText} → ${largeText} white px`)

await page.reload({ waitUntil: 'domcontentloaded' })
check(await waitPlaying(), 'playback restarted after reload')
await sleep(3000)
await holdAt(8.5)
const again = await shot('look-size-130-again')
const off = await changed(bigger, again)
check(off < grown / 2, 'after a reload the dialogue is drawn as large as before', `${off} px differ, ${grown} between the two sizes`)
await openMenu()
check(await sizeIs('Extra large'), 'size is remembered across loads')
await size('Medium').click()
check(await sizeIs('Medium'), 'Medium returns it to 100%')
await page.keyboard.press('Escape')
await sleep(1000)

await holdAt(6.5)
const gap = await shot('look-delay-0')
const steady = await changed(gap, await shot('look-delay-0-again'))
for (let i = 0; i < 10; i++) await page.keyboard.press('x')
const toast = page.getByText('Subtitle delay +1.0 s').and(page.locator(':not([role=status])'))
check(await toast.first().waitFor({ timeout: 3000 }).then(() => true, () => false), 'x shows the new delay')
await sleep(1500)
const plus = await shot('look-delay-plus1')
const delayed = await changed(gap, plus)
check(delayed > steady + 600, 'a +1 s delay shows the earlier cue in the gap', `${delayed} px changed (noise ${steady})`)
await openMenu()
await menu.getByRole('button', { name: 'Keep this delay for this show' }).click()
await page.keyboard.press('Escape')
let kept = ''
for (let i = 0; i < 20 && !kept; i++) {
  await sleep(250)
  kept = (await (await fetch(`${BASE}/api/prefs?anime=${ANIME}`)).json()).overrides?.['subtitle.delay'] ?? ''
}
check(kept === '{"group":"E2E","delay":1}', 'the delay can be kept for the show and release group', kept)
for (let i = 0; i < 10; i++) await page.keyboard.press('z')
await sleep(1500)
const back = await changed(gap, await shot('look-delay-back'))
check(back < 1000, 'z brings it back', `${back} px changed`)

await page.reload({ waitUntil: 'domcontentloaded' })
check(await waitPlaying(), 'playback restarted with a kept delay')
await sleep(3000)
await holdAt(6.5)
const reopened = await changed(plus, await shot('look-delay-kept'))
check(reopened < delayed / 2, 'opened again, the episode has the kept delay', `${reopened} px differ, ${delayed} without it`)

const lowest = () => page.evaluate(() => {
  const layer = [...document.querySelectorAll('canvas.JASSUB')].at(-1)
  const probe = document.createElement('canvas')
  probe.width = 320
  probe.height = 720
  const ctx = probe.getContext('2d')
  ctx.drawImage(layer, 0, 0, 320, 720)
  const d = ctx.getImageData(0, 0, 320, 720).data
  let last = d.length - 1
  while (last > 0 && d[last] < 60) last -= 4
  const box = layer.getBoundingClientRect()
  return {
    drawn: last > 0,
    text: Math.round(box.top + ((Math.floor(last / 1280) + 1) / 720) * box.height),
    bar: Math.round(document.querySelector('[data-control-bar]').getBoundingClientRect().top),
    height: box.height,
  }
})
await holdAt(8.5)
await shot('look-low')
const low = await lowest()
check(low.drawn && low.text <= low.bar + 2, "a line stays above the player's controls", JSON.stringify(low))
await openMenu()
await menu.getByRole('radiogroup', { name: 'Position' }).getByRole('radio', { name: 'Raised', exact: true }).click()
await page.keyboard.press('Escape')
await sleep(1500)
await shot('look-raised')
const raised = await lowest()
check(raised.drawn && raised.text < low.text - low.height * 0.05, 'Raised moves the line up', `${low.text} → ${raised.text} of ${Math.round(low.height)} px`)

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures ? `\n${failures} FAILED` : '\nall passed')
process.exit(failures ? 1 : 0)
