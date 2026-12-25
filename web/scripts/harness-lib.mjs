import { copyFileSync, cpSync, linkSync, mkdirSync, readFileSync, readdirSync, renameSync, rmSync, statSync, utimesSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

const WRITTEN_BY_YORU = new Set(['versions.json'])
const INSTALLED_BY_TESTS = new Set(['flyhigh'])

export function linkBin(from, to, only = null) {
  const exe = (n) => (process.platform === 'win32' ? `${n}.exe` : n)
  mkdirSync(to, { recursive: true })
  for (const entry of readdirSync(from, { withFileTypes: true })) {
    if (only && !only.some((n) => entry.name === exe(n) || entry.name === n)) continue
    if (INSTALLED_BY_TESTS.has(entry.name)) continue
    const src = join(from, entry.name)
    const dst = join(to, entry.name)
    if (entry.isDirectory()) {
      cpSync(src, dst, { recursive: true })
      continue
    }
    if (WRITTEN_BY_YORU.has(entry.name)) {
      let versions
      try {
        versions = JSON.parse(readFileSync(src, 'utf8').replace(/^﻿/, ''))
      } catch (err) {
        throw new Error(`cannot read ${src} to leave out what the tests install: ${err.message}`, { cause: err })
      }
      for (const name of INSTALLED_BY_TESTS) delete versions[name]
      writeFileSync(dst, JSON.stringify(versions, null, 4))
      continue
    }
    try {
      linkSync(src, dst)
    } catch {
      try {
        linkSync(keep(src, entry.name), dst)
      } catch (err) {
        console.log(`  copying ${entry.name}, no link to it could be made (${err.code ?? err.message})`)
        rmSync(dst, { force: true })
        copyFileSync(src, dst)
      }
    }
  }
}

const TOOLS = join(tmpdir(), 'yoru-e2e-bin', 'tools')

function keep(src, name) {
  const kept = join(TOOLS, name)
  const want = statSync(src)
  const has = statSync(kept, { throwIfNoEntry: false })
  if (has && has.size === want.size && Math.abs(has.mtimeMs - want.mtimeMs) < 2000) return kept
  mkdirSync(TOOLS, { recursive: true })
  const fresh = `${kept}.${process.pid}`
  try {
    copyFileSync(src, fresh)
    utimesSync(fresh, want.atime, want.mtime)
    renameSync(fresh, kept)
  } finally {
    rmSync(fresh, { force: true })
  }
  return kept
}

export function keepTools(from) {
  const probe = join(tmpdir(), `yoru-e2e-link-${process.pid}`)
  try {
    linkBin(from, probe)
  } finally {
    rmSync(probe, { recursive: true, force: true })
  }
}

export function subtitleInk(page) {
  return page.evaluate(async () => {
    const seen = []
    for (let i = 0; i < 6; i++) {
      await new Promise((r) => setTimeout(r, 900))
      const c = [...document.querySelectorAll('canvas.JASSUB')].at(-1)
      if (!c) {
        seen.push(-1)
        continue
      }
      const probe = document.createElement('canvas')
      probe.width = 320
      probe.height = 180
      const ctx = probe.getContext('2d', { willReadFrequently: true })
      ctx.drawImage(c, 0, 0, 320, 180)
      const d = ctx.getImageData(0, 0, 320, 180).data
      let inked = 0
      for (let p = 3; p < d.length; p += 4) if (d[p] > 20) inked++
      seen.push(inked)
    }
    return seen
  })
}

export async function sideways(page) {
  const width = page.viewportSize().width
  return page.evaluate((width) => {
    const style = document.createElement('style')
    style.textContent = 'html, body, #root { overflow-x: visible !important }'
    document.head.append(style)
    const over = document.documentElement.scrollWidth - width
    const scrolls = (el) => {
      for (let p = el.parentElement; p && p !== document.body; p = p.parentElement) {
        if (getComputedStyle(p).overflowX !== 'visible' && p.id !== 'root') return true
      }
      return false
    }
    const wide = []
    if (over > 1) {
      for (const el of document.querySelectorAll('body *')) {
        const box = el.getBoundingClientRect()
        if (!box.width || !box.height || box.right <= width + 1 || scrolls(el)) continue
        wide.push(`${el.tagName.toLowerCase()}.${(el.getAttribute('class') ?? '').split(' ').slice(0, 3).join('.')} to ${Math.round(box.right)}`)
      }
    }
    style.remove()
    return { over, wide: wide.slice(0, 5).join(', ') }
  }, width)
}

export async function prepareLocalEpisode({ base, lib, anime, autoplay = true }) {
  const post = (path, body) =>
    fetch(base + path, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(body),
    })

  let up = false
  for (let i = 0; i < 60 && !up; i++) {
    up = await fetch(`${base}/api/setup`).then((r) => r.ok, () => false)
    if (!up) await sleep(1000)
  }
  if (!up) return false
  const added = await post('/api/local/paths', { paths: [lib] })
  const scanned = await post('/api/local/scan', {})
  if (!added.ok || !scanned.ok) return false
  let file
  for (let i = 0; i < 30 && !file; i++) {
    await sleep(1000)
    const files = await (await fetch(`${base}/api/local/files`)).json()
    const shows = (files.items ?? []).filter((f) => String(f.path ?? '').includes('Yoru Test Show'))
    file = shows.find((f) => String(f.path).includes('Yoru Test Show - 01')) ?? shows[0]
  }
  if (!file) return false
  const assign = await post('/api/local/assign', { id: file.id, animeId: Number(anime), episode: 1 })
  if (autoplay) await post('/api/prefs', { key: 'playback.autoplay', value: 'true' })
  return assign.ok
}
