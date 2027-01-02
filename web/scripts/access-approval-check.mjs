import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const PORT = new URL(BASE).port
const PHONE = `https://phone.test:${PORT}`
const SHOTS = process.env.SHOTS ?? '.'

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}
const host = (path, method = 'GET', body) =>
  fetch(`${BASE}${path}`, {
    method,
    headers: body ? { 'content-type': 'application/json' } : undefined,
    body: body ? JSON.stringify(body) : undefined,
  }).then((r) => r.json())

const access = await host('/api/access')
check(access.urls[0] === `${PHONE}/?token=${access.token}`, 'the pairing link uses https and the certificate name', access.urls[0])
check((await host('/api/access/approval', 'POST', { mode: 'once' })).mode === 'once', 'approval switched on')

const browser = await chromium.launch({ args: ['--host-resolver-rules=MAP phone.test 127.0.0.1'] })
const hostPage = await browser.newPage({ viewport: { width: 1280, height: 800 } })
const phone = await browser.newContext({
  viewport: { width: 420, height: 800 }, isMobile: true, hasTouch: true, ignoreHTTPSErrors: true,
  userAgent: 'Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0 Mobile Safari/537.36',
})
const phonePage = await phone.newPage()
const errors = []
hostPage.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))
phonePage.on('pageerror', (e) => errors.push(`phone: ${e.message.slice(0, 200)}`))

await hostPage.goto(`${BASE}/`, { waitUntil: 'domcontentloaded' })

const probe = await phone.newPage()
const opened0 = await probe.goto(`${PHONE}/manifest.webmanifest`)
check(opened0.ok(), 'the manifest is public over https', String(opened0.status()))
const phoneFetch = (path, init) =>
  probe.evaluate(async ([p, i]) => {
    const r = await fetch(p, i)
    return { status: r.status, type: r.headers.get('content-type') ?? '' }
  }, [path, init])

for (const path of ['/icon-192.png', '/icon-512.png', '/icon-maskable-512.png']) {
  const res = await phoneFetch(path, { credentials: 'omit' })
  check(res.status === 200 && res.type.includes('image/png'), `${path} is public`, `${res.status} ${res.type}`)
}
const manifest = await probe.evaluate(() => fetch('/manifest.webmanifest', { credentials: 'omit' }).then((r) => r.json()))
check(manifest.display === 'standalone' && manifest.icons.some((i) => i.sizes === '512x512' && i.purpose === 'maskable'), 'the manifest is installable (standalone, 192/512 PNGs, maskable)')

const refused = await phoneFetch('/api/health')
check(refused.status === 401, 'without the link the phone is refused', String(refused.status))

await phonePage.goto(`${PHONE}/?token=${access.token}`, { waitUntil: 'domcontentloaded' })
check(await phonePage.getByText('Waiting for the host').isVisible(), 'with the link the phone sees the waiting page')
await phonePage.screenshot({ path: `${SHOTS}/approval-waiting.png` })
check((await phoneFetch('/api/health')).status === 403, 'the app stays closed to it while it waits')

const prompt = hostPage.getByText('A device wants to use Yoru')
check(await prompt.waitFor({ timeout: 15000 }).then(() => true, () => false), 'the host is asked on whatever page it is on')
check(await hostPage.getByText('Chrome on Android').isVisible(), 'the request names the device')
await hostPage.screenshot({ path: `${SHOTS}/approval-prompt.png` })
await hostPage.waitForTimeout(700)
await hostPage.getByRole('button', { name: 'Accept' }).click()

const opened = await phonePage.locator('#root').waitFor({ state: 'attached', timeout: 15000 }).then(() => true, () => false)
check(opened, 'the phone opens Yoru by itself once accepted')
check((await phoneFetch('/api/health')).status === 200, 'and the app answers it')
check(await prompt.waitFor({ state: 'hidden', timeout: 10000 }).then(() => true, () => false), 'the prompt goes away')
check(await phonePage.evaluate(() => window.isSecureContext), 'the phone is on a secure context, which install needs')

const { devices } = await host('/api/access/devices')
check(devices.length === 1 && devices[0].status === 'approved', 'the device is listed as accepted', JSON.stringify(devices.map((d) => d.status)))
const selfApprove = await phoneFetch(`/api/access/devices/${devices[0].id}`, {
  method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ status: 'approved' }),
})
check(selfApprove.status === 403, 'a device cannot decide requests itself', String(selfApprove.status))

await host(`/api/access/devices/${devices[0].id}`, 'DELETE')
check((await phoneFetch('/api/health')).status === 403, 'removing the device shuts it out again')

check(await prompt.waitFor({ timeout: 15000 }).then(() => true, () => false), 'and the host is asked about it anew')
await hostPage.waitForTimeout(700)
await hostPage.getByRole('button', { name: 'Decline' }).click()
await hostPage.waitForTimeout(500)
const statuses = async () => (await host('/api/access/devices')).devices.map((d) => d.status).join(',')
check((await statuses()) === 'pending', 'Decline asks once more first', await statuses())
await hostPage.getByRole('button', { name: 'Decline' }).click()
check(await prompt.waitFor({ state: 'hidden', timeout: 10000 }).then(() => true, () => false), 'confirmed, the prompt goes away')
check((await statuses()) === 'denied', 'and the device is listed as declined', await statuses())
await phonePage.goto(`${PHONE}/`, { waitUntil: 'domcontentloaded' })
check(await phonePage.getByText('Access declined').isVisible(), 'the phone is told so')

await host('/api/access/approval', 'POST', { mode: 'off' })
check((await phoneFetch('/api/health')).status === 200, 'with approval off the link alone is enough')

const tv = await browser.newContext({ viewport: { width: 1280, height: 720 }, ignoreHTTPSErrors: true })
const tvPage = await tv.newPage()
tvPage.on('pageerror', (e) => errors.push(`tv: ${e.message.slice(0, 200)}`))
await tvPage.goto(`${PHONE}/`, { waitUntil: 'domcontentloaded' })
const code = await tvPage.locator('.code').innerText({ timeout: 5000 }).catch(() => '')
check(/^\S{3}-\S{3}$/.test(code), 'a device without the link shows a code', code)
const paired = await host('/api/pair', 'POST', { code })
check(!!paired.paired, 'the code pairs it', JSON.stringify(paired))
check(await tvPage.locator('#root').waitFor({ state: 'attached', timeout: 20000 }).then(() => true, () => false),
  'and its page opens Yoru by itself')

await phonePage.goto(`${PHONE}/?token=${access.token}`, { waitUntil: 'domcontentloaded' })
check(await phonePage.getByRole('link', { name: 'Open in the Yoru app' }).isVisible(), 'an accepted phone is offered the app')
await phonePage.getByRole('link', { name: 'Use the browser' }).click()
const schedule = phonePage.getByRole('navigation', { name: 'Main' }).getByRole('link', { name: 'Schedule', exact: true })
await schedule.waitFor({ timeout: 20_000 })
await host('/api/access/rotate', 'POST')
await phonePage.evaluate(() => document.dispatchEvent(new Event('visibilitychange')))
const signedOut = phonePage.getByRole('alertdialog', { name: 'This device needs pairing again' })
check(await signedOut.waitFor({ timeout: 20_000 }).then(() => true, () => false), 'a phone that is signed out is told to pair again')
await signedOut.getByRole('button', { name: 'Reload' }).click()
check(await phonePage.locator('.code').waitFor({ timeout: 20_000 }).then(() => true, () => false), 'Reload leads to a new code')
check((await phonePage.evaluate(() => localStorage.getItem('yoru.token'))) === null, 'and drops the old link')

check(errors.length === 0, 'no page errors', errors.join(' | '))
await browser.close()
console.log(failures ? `${failures} failed` : 'all passed')
process.exit(failures ? 1 : 0)
