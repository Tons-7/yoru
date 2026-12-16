import { existsSync, mkdirSync, renameSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { chromium } from 'playwright'

const dir = join(process.env.YORU_COVER, 'web')
const base = process.env.YORU_URL ?? ''
mkdirSync(join(dir, 'scripts'), { recursive: true })
const watched = new Set()
let runs = 0

const place = (file, text) => {
  const temp = `${file}.${process.pid}.tmp`
  writeFileSync(temp, text)
  renameSync(temp, file)
}

const ours = (url) => {
  if (!base || !url.startsWith(base)) return ''
  const path = new URL(url).pathname
  return /^\/assets\/[^/]+\.js$/.test(path) ? path.slice('/assets/'.length) : ''
}

async function collect(pages) {
  await Promise.all(
    pages
      .filter((page) => watched.has(page) && !page.isClosed())
      .map(async (page) => {
        watched.delete(page)
        const entries = await page.coverage.stopJSCoverage().catch(() => [])
        const kept = []
        for (const entry of entries) {
          const name = ours(entry.url)
          if (!name) continue
          const file = join(dir, 'scripts', name)
          if (!existsSync(`${file}.map`) && entry.source) {
            const map = await fetch(`${entry.url}.map`).then((r) => (r.ok ? r.text() : ''), () => '')
            if (map) {
              place(file, entry.source)
              place(`${file}.map`, map)
            }
          }
          kept.push({ name, functions: entry.functions })
        }
        if (kept.length) writeFileSync(join(dir, `${process.pid}-${runs++}.json`), JSON.stringify(kept))
      }),
  )
}

const wrapped = new WeakSet()

function watch(page) {
  if (watched.has(page)) return
  watched.add(page)
  page.coverage.startJSCoverage({ resetOnNavigation: false }).catch(() => watched.delete(page))
  if (wrapped.has(page)) return
  wrapped.add(page)
  const close = page.close.bind(page)
  page.close = async (...args) => {
    await collect([page])
    return close(...args)
  }
  for (const method of ['goto', 'reload', 'goBack', 'goForward']) {
    const go = page[method].bind(page)
    page[method] = async (...args) => {
      await collect([page])
      watch(page)
      return go(...args)
    }
  }
}

function track(context) {
  context.on('page', watch)
  for (const page of context.pages()) watch(page)
  const close = context.close.bind(context)
  context.close = async (...args) => {
    await collect(context.pages())
    return close(...args)
  }
  return context
}

const launch = chromium.launch.bind(chromium)
chromium.launch = async (...args) => {
  const browser = await launch(...args)
  const newContext = browser.newContext.bind(browser)
  browser.newContext = async (...a) => track(await newContext(...a))
  const newPage = browser.newPage.bind(browser)
  browser.newPage = async (...a) => {
    const page = await newPage(...a)
    track(page.context())
    watch(page)
    return page
  }
  const close = browser.close.bind(browser)
  browser.close = async (...a) => {
    await collect(browser.contexts().flatMap((c) => c.pages()))
    return close(...a)
  }
  return browser
}
