import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const until = async (fn, ms = 8000) => {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(150)) if (await Promise.resolve().then(fn).catch(() => false)) return true
  return false
}

let failures = 0
const check = (ok, label, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}

const browser = await chromium.launch()
const page = await browser.newPage({ viewport: { width: 1280, height: 900 } })
const errors = []
page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))

try {
  await page.route('**/api/access', (route) => route.fulfill({ json: {
    reachable: true, canSwitch: true, host: true, listening: '0.0.0.0:4410', urls: ['http://192.168.1.10:4410/?token=abc123'],
  } }))
  const asked = []
  let answer = { status: 404, json: { error: 'No device is showing that code. Check the letters, or start again on the other device for a new one.' } }
  await page.route('**/api/pair', (route) => {
    asked.push(route.request().postDataJSON())
    return route.fulfill(answer)
  })
  await page.goto(`${BASE}/settings?tab=Devices`, { waitUntil: 'domcontentloaded' })

  const field = page.getByRole('textbox', { name: 'The code the device shows' })
  const pair = page.getByRole('button', { name: 'Pair', exact: true })
  check(await until(() => field.isVisible(), 15_000), 'Devices has a field for the code a TV shows')
  check(await page.getByText('Type the code the Yoru app shows. A TV or console shows one at http://192.168.1.10:4410.').isVisible(),
    'naming the address to open there, without the token')
  await field.fill('k7q')
  check(await pair.isDisabled(), 'Pair waits for all six characters')
  await field.fill('k7q 2mx')
  check((await field.inputValue()) === 'K7Q 2MX' && (await pair.isEnabled()), 'typed in small letters, it reads in capitals',
    await field.inputValue())

  await pair.click()
  check(await until(() => page.getByText(/No device is showing that code/).isVisible()), 'a code nobody shows says so')
  check(asked[0]?.code === 'K7Q 2MX', 'the code goes as typed; the server reads it without the space', JSON.stringify(asked[0]))

  answer = { status: 200, json: { paired: 'Chrome on Android' } }
  await pair.click()
  check(await until(() => page.getByText('Paired Chrome on Android.').first().isVisible()), 'a right one names the device it let in')
  check((await field.inputValue()) === '', 'and the field is empty for the next')

  let https = { state: 'off' }
  const saves = []
  await page.route('**/api/access/https', (route) => {
    if (route.request().method() !== 'GET') {
      const body = route.request().postDataJSON()
      saves.push(body)
      https = body.domain ? { state: 'working', domain: 'myyoru.duckdns.org' } : { state: 'off' }
    }
    return route.fulfill({ json: https })
  })
  const rechecks = []
  await page.route('**/api/access/https/check', (route) => {
    rechecks.push(route.request().method())
    https = { ...https, atHome: true }
    return route.fulfill({ json: https })
  })
  const says = (text) => until(() => page.getByText(text).first().isVisible(), 15_000)
  await page.reload({ waitUntil: 'domcontentloaded' })
  const name = page.getByRole('textbox', { name: 'DuckDNS name' })
  const token = page.getByLabel('DuckDNS token')
  const save = page.locator('form', { has: name }).getByRole('button', { name: 'Save', exact: true })
  check(await says(/Phones install Yoru as an app only over HTTPS/), 'without HTTPS, Devices says what a phone needs')
  check(await save.isDisabled(), 'Save waits for a name')
  await name.fill('myyoru.duckdns.org')
  await token.fill('made-up-token')
  const typed = async () => (await name.inputValue()) === 'myyoru.duckdns.org' && (await token.inputValue()) === 'made-up-token'
  const heading = (text) => page.getByRole('heading', { name: text, exact: true, level: 1 })
  await page.setViewportSize({ width: 390, height: 844 })
  check(await until(() => heading('Phones and TVs').isVisible()) && (await typed()), 'what was typed stays when the window gets narrow')
  await page.setViewportSize({ width: 1280, height: 900 })
  check(await until(() => heading('Settings').isVisible()) && (await typed()), 'and when it gets wide again')
  await save.click()
  check(await says(/Getting a certificate for myyoru\.duckdns\.org/), 'saving starts on the certificate')
  check(JSON.stringify(saves[0]) === JSON.stringify({ domain: 'myyoru.duckdns.org', token: 'made-up-token' }), 'with the name and token typed',
    JSON.stringify(saves[0]))
  https = { state: 'ready', domain: 'myyoru.duckdns.org', atHome: false }
  check(await says(/Your router won't answer myyoru\.duckdns\.org/), 'a router that blocks the name is explained')
  await page.getByRole('button', { name: 'Check again', exact: true }).click()
  check(await says(/^Ready at https:\/\/myyoru\.duckdns\.org/), 'Check again finds it ready')
  check(rechecks.length === 1, 'asked once', String(rechecks.length))
  https = { state: 'error', domain: 'myyoru.duckdns.org', problem: 'DuckDNS refused the token' }
  await page.reload({ waitUntil: 'domcontentloaded' })
  check(await says(/Could not get a certificate yet: DuckDNS refused the token/), 'a certificate that failed says why')
  await page.getByRole('button', { name: 'Change', exact: true }).click()
  check((await name.inputValue()) === 'myyoru.duckdns.org' && (await token.inputValue()) === '', 'Change keeps the name and never shows the token')
  await save.click()
  check(await until(() => saves.length === 2) && saves[1].token === '', 'a blank token is allowed there', JSON.stringify(saves[1]))
  await says(/Getting a certificate/)
  await page.getByRole('button', { name: 'Turn off', exact: true }).click()
  const off = page.getByRole('button', { name: 'Turn off HTTPS', exact: true })
  check(await until(() => off.isVisible()) && saves.length === 2, 'Turn off asks first')
  await off.click()
  check(await until(() => saves.length === 3) && saves[2].domain === '' && saves[2].token === '', 'then turns it off', JSON.stringify(saves[2]))
  check(await until(() => name.isVisible()), 'and the form is back')

  await page.route('**/api/access', (route) => route.fulfill({ json: {
    reachable: false, canSwitch: true, host: true, listening: '127.0.0.1:4410', urls: ['http://192.168.1.10:4410/?token=abc123'],
    token: 'abc123', proxy: { seen: Math.floor(Date.now() / 1000), client: '', site: 'https://yoru.example' },
  } }))
  await page.reload({ waitUntil: 'domcontentloaded' })
  check(await says('Type the code the Yoru app shows. A TV or console shows one at https://yoru.example.') && (await field.isVisible()),
    'with other devices off, a TV that comes through a proxy can still be paired')
  check(errors.length === 0, 'no page errors', errors.join(' | '))
} finally {
  await browser.close()
}
console.log(failures ? `\n${failures} FAILED` : '\nall passed')
process.exit(failures ? 1 : 0)
