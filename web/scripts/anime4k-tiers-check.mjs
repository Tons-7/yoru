import { chromium } from 'playwright'
import { prepareLocalEpisode } from './harness-lib.mjs'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const ANIME = Number(process.env.YORU_ANIME ?? 127230)
const SHOTS = process.env.SHOTS ?? '.'
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}
const post = (path, body) =>
  fetch(BASE + path, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) })

check(await prepareLocalEpisode({ base: BASE, lib: process.env.YORU_LIB, anime: ANIME }), 'test episode ready')
await post('/api/prefs', { key: 'playback.anime4k', value: 'true' })

const browser = await chromium.launch({
  headless: process.env.HEADLESS === '1',
  ...(process.env.HEADLESS === '1' ? { channel: 'chromium' } : {}),
  args: ['--autoplay-policy=no-user-gesture-required', '--enable-unsafe-webgpu', '--enable-features=Vulkan'],
})

const playing = async (page) => {
  const video = page.locator('video')
  await video.waitFor({ timeout: 60000 })
  for (let i = 0; i < 40; i++) {
    if (await video.evaluate((v) => !v.paused && v.currentTime > 1).catch(() => false)) break
    await video.evaluate((v) => v.play().catch(() => {})).catch(() => {})
    await sleep(1000)
  }
}

const upscaled = async (page) => {
  for (let i = 0; i < 20; i++) {
    const size = await page.evaluate(() => {
      const canvas = document.querySelector('video')?.previousElementSibling
      return canvas instanceof HTMLCanvasElement && getComputedStyle(canvas).opacity === '1'
        ? `${canvas.width}x${canvas.height}`
        : ''
    })
    if (size) return size
    await sleep(500)
  }
  return ''
}

async function watch(choice, contextOptions = {}, setup) {
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, ...contextOptions })
  if (choice) await context.addInitScript((c) => localStorage.setItem('yoru.anime4k', c), choice)
  if (setup) await setup(context)
  const page = await context.newPage()
  const errors = []
  page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))
  page.on('console', (m) => m.type() === 'warning' && m.text().includes('anime4k') && errors.push(m.text().slice(0, 200)))
  await page.goto(`${BASE}/watch/${ANIME}/1`, { waitUntil: 'domcontentloaded' })
  await playing(page)
  return { context, page, size: await upscaled(page), errors }
}

const gpu = await (async () => {
  const { context, page } = await watch('off')
  const has = await page.evaluate(async () => !!(navigator.gpu && (await navigator.gpu.requestAdapter())))
  await context.close()
  return has
})()
check(gpu, 'this browser has WebGPU (needed for every tier below)')

if (gpu) {
  for (const tier of ['light', 'balanced', 'full']) {
    const run = await watch(tier)
    check(!!run.size, `${tier}: the upscaled picture is shown`, run.size)
    await sleep(2500)
    await run.page.screenshot({ path: `${SHOTS}/anime4k-${tier}.png` })
    const moving = await run.page.locator('video').evaluate(async (v) => {
      const t = v.currentTime
      await new Promise((r) => setTimeout(r, 1500))
      return v.currentTime - t > 0.5
    })
    check(moving, `${tier}: playback keeps going`)
    const frame = () => run.page.locator('video').screenshot()
    const before = await frame()
    await sleep(1200)
    check(!before.equals(await frame()), `${tier}: the picture keeps updating`)
    check(run.errors.length === 0, `${tier}: no errors`, run.errors.join(' | '))
    await run.context.close()
  }

  const auto = await watch(null)
  check(!!auto.size, 'auto on a computer follows Settings (on)', auto.size)
  await auto.context.close()

  const busy = await watch(null, {}, async (context) => {
    await context.clock.install()
    await context.addInitScript(() => {
      if (!sessionStorage.getItem('seeded')) {
        localStorage.setItem('yoru.anime4k.auto', 'off')
        sessionStorage.setItem('seeded', '1')
      }
      window.__busy = false
      const proto = window.GPUQueue?.prototype
      if (!proto) return
      const done = proto.onSubmittedWorkDone
      proto.onSubmittedWorkDone = function () {
        return done.call(this).then((v) => (window.__busy ? new Promise((r) => setTimeout(() => r(v), 50)) : v))
      }
    })
  })
  const { page } = busy
  const saved = () => page.evaluate(() => localStorage.getItem('yoru.anime4k.auto'))
  const dropped = () => page.getByText('Anime4K is on balanced for now').count()
  const until = async (test, ms) => {
    for (const end = Date.now() + ms; Date.now() < end; await sleep(200)) if (await test()) return true
    return false
  }
  const slowDown = async () => {
    await page.locator('video').evaluate((v) => v.play().catch(() => {}))
    await page.evaluate(() => (window.__busy = true))
    const seen = await until(async () => (await dropped()) > 0, 20000)
    await page.evaluate(() => (window.__busy = false))
    await page.locator('video').evaluate((v) => v.pause())
    return seen
  }
  check(!!busy.size && (await saved()) === null, 'a step-down saved by an older Yoru is cleared: Auto starts at the top', busy.size)

  check(await slowDown(), 'a busy GPU makes Auto drop one tier and say so')
  check((await saved()) === null, 'the step-down is not saved for the device')
  await page.clock.fastForward('04:00')
  await sleep(1000)
  check((await dropped()) > 0, 'Auto stays lower for a while')
  await page.clock.fastForward('01:30')
  check(await until(async () => (await dropped()) === 0, 15000), 'after five quiet minutes Auto climbs back to the top')

  check(await slowDown(), 'still busy right after the climb: Auto drops again')
  await page.clock.fastForward('06:00')
  await sleep(1000)
  check((await dropped()) > 0, 'a failed climb doubles the wait')
  await page.clock.fastForward('04:30')
  check(await until(async () => (await dropped()) === 0, 15000), 'after ten minutes it climbs back')

  check(await slowDown(), 'drops once more before a restart')
  await page.reload({ waitUntil: 'domcontentloaded' })
  await playing(page)
  check(!!(await upscaled(page)) && (await dropped()) === 0, 'after a restart Auto starts at the top again')
  check(busy.errors.length === 0, 'busy GPU: no errors', busy.errors.join(' | '))
  await busy.context.close()
}

const off = await watch('off')
check(!off.size, 'off: no upscaled picture')
await off.context.close()

const phone = await watch(null, { viewport: { width: 412, height: 915 }, isMobile: true, hasTouch: true })
check(!phone.size, 'auto on a phone stays off even with Settings on')
await phone.context.close()

await post('/api/prefs', { key: 'playback.anime4k', value: 'false' })
await browser.close()
console.log(failures ? `${failures} failed` : 'all passed')
process.exit(failures ? 1 : 0)
