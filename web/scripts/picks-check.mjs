import { chromium } from 'playwright'

const BASE = process.env.YORU_URL ?? 'http://127.0.0.1:4399'
const ANIME = Number(process.env.YORU_ANIME ?? 127230)
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const until = async (fn, ms = 20_000) => {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(200)) if (await fn().catch(() => false)) return true
  return false
}
const get = async (p) => (await fetch(BASE + p)).json()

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

const browser = await chromium.launch()
const errors = []
const fresh = async () => {
  const page = await browser.newPage({ viewport: { width: 1400, height: 950 } })
  page.on('pageerror', (e) => errors.push(e.message.slice(0, 200)))
  return page
}
const path = (page) => new URL(page.url()).pathname + new URL(page.url()).search

try {
  for (const kind of ['sequels', 'for-you']) {
    const res = await fetch(`${BASE}/api/home/${kind}`)
    const body = await res.json().catch(() => ({}))
    check(res.ok && Array.isArray(body.items), `/api/home/${kind} answers a list`, `${res.status} ${JSON.stringify(body).slice(0, 80)}`)
  }
  const shows = (await get('/api/discover?sort=upcoming&perPage=4')).items ?? []
  check(shows.length === 4, 'four shows to stand in for the picks', String(shows.length))

  let page = await fresh()
  let forYouFails = true
  const listed = {}
  await page.route('**/api/status', (route) => {
    const { animeId, status } = route.request().postDataJSON()
    listed[animeId] = status
    return route.fulfill({ json: { ok: true } })
  })
  await page.route('**/api/home/sequels', (route) =>
    route.fulfill({ json: { items: shows.slice(0, 2).map((s) => ({ ...s, listStatus: listed[s.id] ?? null })) } }))
  await page.route('**/api/home/for-you', (route) =>
    route.fulfill(forYouFails ? { status: 500, json: { error: 'down' } } : { json: { items: shows.slice(2) } }))
  await page.goto(`${BASE}/`, { waitUntil: 'domcontentloaded' })
  const rail = (title) => page.locator('section', { has: page.getByRole('heading', { name: title, exact: true }) }).first()
  const cards = (title) => rail(title).locator('a[href^="/anime/"]')
  check(await until(async () => (await cards('Sequels you missed').count()) >= 2), '"Sequels you missed" shows its shows')
  check(await cards('Sequels you missed').first().getAttribute('href') === `/anime/${shows[0]?.id}`, 'in the order given, each opening its show',
    await cards('Sequels you missed').first().getAttribute('href'))
  check(await until(() => rail('For you').getByText("Couldn't load this.").isVisible()), 'a "For you" that failed says so, with its heading')
  forYouFails = false
  await rail('For you').getByRole('button', { name: 'Try again' }).click()
  check(await until(async () => (await cards('For you').count()) >= 2), 'and Try again fills it')
  await page.getByRole('button', { name: 'Edit Home', exact: true }).click()
  const editor = page.getByRole('dialog', { name: 'Edit Home' })
  check(await until(() => editor.isVisible()), 'Edit Home opens its sheet')
  await editor.getByRole('button', { name: 'Move Sequels you missed', exact: true }).click()
  await page.getByRole('menuitem', { name: 'Fold to its heading' }).click()
  await editor.getByRole('button', { name: 'Close', exact: true }).click()
  const unfold = page.getByRole('button', { name: 'Show Sequels you missed', exact: true })
  check(await until(async () => (await unfold.isVisible()) && !(await cards('Sequels you missed').first().isVisible())),
    'a row folds to its heading')
  await page.reload({ waitUntil: 'domcontentloaded' })
  check(await until(() => unfold.isVisible()), 'and stays folded on this device')
  await unfold.click()
  check(await until(() => cards('Sequels you missed').first().isVisible()), 'Show opens it again')
  await rail('Sequels you missed').getByRole('button', { name: 'Add to list' }).first().click()
  await page.getByRole('menuitemradio', { name: 'Plan to watch' }).click()
  check(await until(() => rail('Sequels you missed').getByRole('button', { name: 'Listed as Plan to watch' }).first().isVisible()),
    "a sequel's bookmark fills once it's on the list")
  await page.close()

  page = await fresh()
  let forYouAsked = 0
  await page.route('**/api/home/for-you', (route) => {
    forYouAsked++
    return route.fulfill({ json: { items: shows.slice(2) } })
  })
  await page.goto(`${BASE}/settings?tab=Language`, { waitUntil: 'domcontentloaded' })
  const forYouSwitch = page.getByRole('switch', { name: 'For you', exact: true })
  check(await until(() => forYouSwitch.isVisible()), 'Settings lists the rows on Home')
  check((await page.getByRole('switch', { name: 'Adult titles', exact: true }).getAttribute('aria-checked')) === 'false',
    'adult titles in For you are off to begin with')
  await forYouSwitch.click()
  check(await until(async () => (await forYouSwitch.getAttribute('aria-checked')) === 'false'), 'For you switched off')
  forYouAsked = 0
  await page.goto(`${BASE}/`, { waitUntil: 'domcontentloaded' })
  check(await until(() => page.getByRole('heading', { name: 'Top 10', exact: true }).isVisible()), 'Home loads without it')
  check((await page.getByRole('heading', { name: 'For you', exact: true }).count()) === 0 && forYouAsked === 0,
    'and it leaves Home, nothing asked for it', `asked ${forYouAsked}`)
  const shownAgain = await fetch(`${BASE}/api/prefs`, { method: 'POST', body: JSON.stringify({ key: 'home.hidden', value: '[]' }) })
  check(shownAgain.ok, 'the hidden rows reset for the next step', String(shownAgain.status))
  await page.close()

  page = await fresh()
  await page.route('**/api/home/{sequels,for-you}', (route) => route.fulfill({ json: { items: [] } }))
  await page.goto(`${BASE}/`, { waitUntil: 'domcontentloaded' })
  check(await until(() => page.getByRole('heading', { name: 'Top 10', exact: true }).isVisible()), 'Home loads with no picks')
  check((await page.getByRole('heading', { name: /^(Sequels you missed|For you)$/ }).count()) === 0, 'with nothing to show, neither rail is there')
  await page.close()

  page = await fresh()
  const asked = []
  await page.route('**/api/anime/from-mal*', (route) => {
    const id = new URL(route.request().url()).searchParams.get('id')
    asked.push(id)
    return id === '99'
      ? route.fulfill({ json: { id: ANIME } })
      : route.fulfill({ status: 404, json: { error: "AniList doesn't know that MyAnimeList show." } })
  })
  await page.goto(`${BASE}/open?url=${encodeURIComponent(`https://anilist.co/anime/${ANIME}/Some-Show`)}`)
  check(await until(async () => path(page) === `/anime/${ANIME}`), 'an AniList link opens its show', path(page))
  await page.goto(`${BASE}/open?text=${encodeURIComponent('watch this https://myanimelist.net/anime/99/Show')}`)
  check(await until(async () => path(page) === `/anime/${ANIME}`), 'a shared MyAnimeList link, words and all, opens its show', path(page))
  check(asked[0] === '99', 'asking by its MyAnimeList id', asked.join(','))
  await page.goto(`${BASE}/open?url=${encodeURIComponent('https://myanimelist.net/anime/1/Unknown')}`)
  check(await until(async () => path(page) === '/anime/-1'), 'one AniList does not know opens its MyAnimeList page', path(page))
  await page.goto(`${BASE}/open?text=frieren`)
  check(await until(async () => path(page) === '/browse?q=frieren'), 'words without a link are searched for', path(page))

  const search = page.getByLabel('Search', { exact: true })
  await search.fill(`https://anilist.co/anime/${ANIME}`)
  check(await until(async () => path(page) === `/anime/${ANIME}`), 'a link pasted in the search box opens its show', path(page))
  await page.goto(`${BASE}/browse`)
  await search.pressSequentially(`https://anilist.co/anime/${ANIME}`, { delay: 5 })
  check(await until(() => page.getByRole('button', { name: /Open this AniList link/ }).isVisible()), 'one typed out offers to open it')
  await search.press('Enter')
  check(await until(async () => path(page) === `/anime/${ANIME}`), 'and Enter opens the show', path(page))
  await page.close()

  page = await fresh()
  const forum = 'https://myanimelist.net/forum/?topicid=1'
  await page.route('**/api/episodes?*', async (route) => {
    const res = await route.fetch()
    const body = await res.json()
    if (body.items?.[0]) Object.assign(body.items[0], { watched: true, score: 4.31, forumUrl: forum })
    if (body.items?.[1]) Object.assign(body.items[1], { watched: false, score: undefined, forumUrl: undefined })
    return route.fulfill({ response: res, json: body })
  })
  await page.goto(`${BASE}/anime/${ANIME}`, { waitUntil: 'domcontentloaded' })
  const moreFor = (n) => page.getByRole('button', { name: `More for episode ${n}`, exact: true })
  const discuss = page.getByRole('menuitem', { name: 'Discuss on MyAnimeList' })
  check(await until(() => moreFor(1).isVisible()), 'a watched episode has a More menu')
  await moreFor(1).click()
  check(await until(() => discuss.isVisible()), 'with Discuss on MyAnimeList in it')
  check((await discuss.getAttribute('href')) === forum && (await discuss.getAttribute('target')) === '_blank',
    'opening its MyAnimeList thread in a new tab', await discuss.getAttribute('href'))
  await page.keyboard.press('Escape')
  check(await page.getByText('★ 4.3').first().isVisible(), 'and its score, out of 5')
  check(await page.getByRole('link', { name: /^Episode 1\b.*rated 4\.3 of 5/ }).count() === 1, 'read out with the row')
  await moreFor(2).click()
  check(await until(() => page.getByRole('menu', { name: 'Episode 2', exact: true }).isVisible()), "an unwatched one's menu opens")
  check((await discuss.count()) === 0, 'and has no Discussion')
  await page.keyboard.press('Escape')
  await page.close()

  page = await fresh()
  let connected = false
  const tokenUrl = `${BASE}/anilist-authorize-stand-in`
  await page.route('**/api/trackers', async (route) => {
    const res = await route.fetch()
    const body = await res.json()
    const anilist = body.trackers.find((t) => t.provider === 'anilist')
    Object.assign(anilist, { configured: false, clientId: '', tokenUrl, connected, user: connected ? 'tony' : undefined })
    return route.fulfill({ response: res, json: body })
  })
  const sent = []
  await page.route('**/api/auth/token', (route) => {
    sent.push(route.request().postDataJSON())
    if (sent.length === 1) {
      return route.fulfill({ status: 400, json: { error: "AniList didn't accept that code. Ask for a new one and paste it again." } })
    }
    connected = true
    return route.fulfill({ json: { connected: true, user: 'tony' } })
  })
  await page.goto(`${BASE}/settings?tab=Accounts`, { waitUntil: 'domcontentloaded' })
  const card = page.locator('section', { has: page.getByRole('heading', { name: 'AniList', exact: true }) })
  const connect = card.getByRole('link', { name: 'Connect', exact: true })
  check(await until(() => connect.isVisible()), 'AniList offers Connect with no keys of your own')
  check(await card.getByText('Not connected', { exact: true }).isVisible(), 'saying it is not connected, not "not set up"')
  check((await card.getByLabel('Client ID').count()) === 0, 'the keys form stays closed')
  check(await card.getByRole('button', { name: 'Use my own client' }).isVisible(), 'own keys are still a choice')

  const [popup] = await Promise.all([page.waitForEvent('popup'), connect.click()])
  check(popup.url().startsWith(tokenUrl), "Connect opens AniList's page in a new tab", popup.url())
  await popup.close()
  const code = card.getByLabel('Code from AniList')
  check(await until(() => code.isVisible()), 'and asks for the code it shows')
  const send = card.getByRole('button', { name: 'Connect', exact: true })
  check(await send.isDisabled(), 'Connect waits for a code')
  await code.fill('nope')
  await send.click()
  check(await until(() => card.getByText(/AniList didn't accept that code/).isVisible()), 'a code AniList refuses says what to do')
  check(sent[0]?.token === 'nope', 'the code goes as pasted', JSON.stringify(sent[0]))
  await code.fill('eyJ.good.code')
  await send.click()
  check(await until(() => card.getByText('Connected as tony').isVisible()), 'a right one connects, naming the account')
  check((await card.getByLabel('Code from AniList').count()) === 0, 'and the field goes')
  check(await card.getByRole('link', { name: 'Reconnect', exact: true }).isVisible(), 'Reconnect takes its place')
  await card.getByRole('button', { name: 'Use my own client' }).click()
  check(await until(() => card.getByLabel('Client ID').isVisible()), 'Use my own client opens the keys form')

  const imports = []
  await page.route('**/api/sync?*', (route) => {
    imports.push(new URL(route.request().url()).searchParams.get('mode'))
    return route.fulfill({ json: { entries: 3, removed: imports.at(-1) === 'replace' ? 1 : 0 } })
  })
  await card.getByRole('button', { name: 'Merge list', exact: true }).click()
  check(await until(() => card.getByText('Imported 3 entries.').isVisible()), 'Merge list brings the list in and says how many')
  check(imports.join(',') === 'merge', 'as a merge', imports.join(','))
  await card.getByText('Replace', { exact: true }).click()
  await card.getByRole('button', { name: 'Replace list', exact: true }).click()
  const replace = card.getByRole('button', { name: 'Yes, replace', exact: true })
  check(await until(() => replace.isVisible()), 'Replace list asks first')
  check(imports.length === 1, 'and sends nothing yet', imports.join(','))
  await replace.click()
  check(await until(() => card.getByText('Imported 3 entries, removed 1.').isVisible()), 'then replaces, saying what went')
  check(imports.join(',') === 'merge,replace', 'as a replace', imports.join(','))
  await page.close()

  check(errors.length === 0, 'no page errors', errors.join(' | '))
} finally {
  await browser.close()
}
console.log(failures ? `\n${failures} FAILED` : '\nall passed')
process.exit(failures ? 1 : 0)
