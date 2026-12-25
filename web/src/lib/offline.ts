import { useSyncExternalStore } from 'react'
import { deviceCaps } from '../player/decode'
import { cellular } from '../player/network'
import { api, ApiError, fetchAuthed, query, type Episode, type PlaySession, type SkipRange, type StreamInfo, type SubtitleTrack } from './api'
import { byEpisode } from './downloads'
import { isUnaired } from './episodes'
import { bytes } from './format'
import { runningInstalled } from './install'
import { currentVideo } from './miniplayer'
import { registerWorker } from './push'
import type { Download, Queued } from './queries'
import { aboutLeft, ordinal } from './shelf'

const SAVED_CACHE = 'yoru-saved'
const SHELL_PREFIX = 'yoru-shell-'
const JOBS_KEY = 'yoru.saving'
const WATCH_KEY = 'yoru.saved.watch'
const QUALITY_KEY = 'yoru.saved.quality'
const REMOVING_KEY = 'yoru.saved.removing'
const TITLES_KEY = 'yoru.saved.titles'
const RULE_KEYS = { next: 'yoru.saved.next', tidy: 'yoru.saved.tidy', wifi: 'yoru.saved.wifi' } as const
const DAY = 86_400_000

export type SaveQuality = 'original' | '720'

export interface SaveRules {
  next: boolean
  tidy: boolean
  wifi: boolean
}

export interface SavedEpisode {
  key: string
  animeId: number
  episode: number
  title: string
  label: string
  name?: string
  spoiler?: boolean
  cover?: string
  quality: SaveQuality
  stream: StreamInfo
  skips: SkipRange[]
  prefs: Record<string, string>
  bookend: boolean
  startAt: number
  bytes: number
  savedAt: number
}

export interface Job {
  animeId: number
  episode: number
  quality: SaveQuality
  id?: number
  title?: string
  asked?: boolean
  paused?: boolean
  auto?: boolean
  failed?: string
  reached?: { done: number; total: number; bytes: number }
}

export interface SaveStatus {
  phase: 'queued' | 'waiting' | 'preparing' | 'saving' | 'stopped' | 'failed' | 'paused'
  done: number
  total: number
  bytes: number
  percent?: number
  message?: string
  rate?: number
  finishing?: boolean
}

export const savedKey = (animeId: number, episode: number) => `${animeId}-${episode}`
const keyOf = (j: { animeId: number; episode: number }) => savedKey(j.animeId, j.episode)
const savedBase = (key: string) => `/api/stream/saved-${key}`

export function cannotSave(): string | null {
  if (!window.isSecureContext) return "Saving needs Yoru's secure address (HTTPS)"
  if (!('caches' in window) || !('serviceWorker' in navigator)) return "This browser can't keep episodes"
  return null
}

function read<T>(key: string, fallback: T): T {
  try {
    return (JSON.parse(localStorage.getItem(key) ?? 'null') as T | null) ?? fallback
  } catch {
    return fallback
  }
}

function write(key: string, value: unknown) {
  try {
    localStorage.setItem(key, JSON.stringify(value))
  } catch {
  }
}

function saveQuality(): SaveQuality {
  return read<SaveQuality>(QUALITY_KEY, 'original') === '720' ? '720' : 'original'
}

export function setSaveQuality(q: SaveQuality) {
  write(QUALITY_KEY, q)
  emit()
}

function saveRules(): SaveRules {
  return {
    next: read<unknown>(RULE_KEYS.next, false) === true,
    tidy: read<unknown>(RULE_KEYS.tidy, false) === true,
    wifi: read<unknown>(RULE_KEYS.wifi, false) === true,
  }
}

export function setSaveRule(rule: keyof SaveRules, on: boolean) {
  write(RULE_KEYS[rule], on)
  emit()
  if (rule === 'tidy' && on) void tidySaved()
  if (rule === 'wifi') wakeForWifi()
}

function wakeForWifi() {
  for (const [key, s] of status) if (s.phase === 'stopped' && s.message === WIFI_WAIT) retryAt.delete(key)
  if (started && (saved ?? []).length > 0 && !onMobileData()) void keepApp().catch(() => {})
  void pump()
}

const WIFI_WAIT = 'Waits for Wi-Fi'
const ELSEWHERE = 'Saving in another window'
const LET_IN_WAIT = 'Waiting until this device is let in again'

export const knowsNetwork = () => cellular() !== null

const onMobileData = () => saveRules().wifi && cellular() === true

let keptJobs: { raw: string | null; jobs: Job[] } = { raw: null, jobs: [] }

function readJobs(): Job[] {
  try {
    const raw = localStorage.getItem(JOBS_KEY)
    if (raw !== keptJobs.raw) keptJobs = { raw, jobs: (JSON.parse(raw ?? 'null') as Job[] | null) ?? [] }
  } catch {
    return []
  }
  return keptJobs.jobs
}

let saved: SavedEpisode[] | null = null
const status = new Map<string, SaveStatus>()
const listeners = new Set<() => void>()
const current = () => ({
  saved: saved ?? [],
  jobs: readJobs(),
  status: new Map(status),
  loaded: saved !== null,
  quality: saveQuality(),
  rules: saveRules(),
})
let snapshot = current()

function emit() {
  snapshot = current()
  listeners.forEach((l) => l())
}

let emitTimer = 0

function setStatus(key: string, s: SaveStatus | null) {
  const was = status.get(key)
  if (s) status.set(key, s)
  else status.delete(key)
  if (s?.phase === 'saving' && was?.phase === 'saving') {
    if (!emitTimer) {
      emitTimer = window.setTimeout(() => {
        emitTimer = 0
        emit()
      }, 250)
    }
    return
  }
  window.clearTimeout(emitTimer)
  emitTimer = 0
  emit()
}

let firstScan: Promise<void> | null = null

const subscribeSaved = (l: () => void) => {
  listeners.add(l)
  if (saved === null) firstScan ??= refreshSaved()
  return () => {
    listeners.delete(l)
  }
}
const savedSnapshot = () => snapshot

export function useSaved() {
  return useSyncExternalStore(subscribeSaved, savedSnapshot)
}

export function useSavedLists() {
  const saved = useSyncExternalStore(subscribeSaved, () => snapshot.saved)
  const jobs = useSyncExternalStore(subscribeSaved, () => snapshot.jobs)
  const loaded = useSyncExternalStore(subscribeSaved, () => snapshot.loaded)
  return { saved, jobs, loaded }
}

export function useSavedTitle(animeId: number) {
  return useSyncExternalStore(subscribeSaved, () => snapshot.saved.find((e) => e.animeId === animeId)?.title)
}

const removingHere = new Set<string>()
let endRemoving: (() => void) | null = null

export function markRemoving(keys: string[], on: boolean) {
  const others = read<string[]>(REMOVING_KEY, []).filter((k) => !keys.includes(k))
  write(REMOVING_KEY, on ? [...others, ...keys] : others)
  for (const k of keys) {
    if (on) removingHere.add(k)
    else removingHere.delete(k)
  }
  if (removingHere.size === 0) {
    endRemoving?.()
    endRemoving = null
  } else if (!endRemoving) {
    const held = new Promise<void>((done) => {
      endRemoving = done
    })
    void navigator.locks?.request('yoru-removing', { mode: 'shared' }, () => held)
  }
}

async function finishRemoving() {
  await navigator.locks?.request('yoru-removing', { ifAvailable: true }, async (lock) => {
    const left = read<string[]>(REMOVING_KEY, [])
    if (!lock || left.length === 0) return
    await removeFilesMany(left)
    markRemoving(left, false)
  })
}

export async function freshenPrefs(animeId: number, prefs: Record<string, string>) {
  const names = Object.keys(prefs)
  const old = (saved ?? []).filter((e) => e.animeId === animeId && names.some((k) => e.prefs[k] !== prefs[k]))
  if (old.length === 0) return
  const cache = await caches.open(SAVED_CACHE)
  for (const e of old) await changeSaved(cache, e, { prefs })
  emit()
}

async function changeSaved(cache: Cache, e: SavedEpisode, change: Partial<SavedEpisode>) {
  const at = `${savedBase(e.key)}/info.json`
  if (!(saved ?? []).includes(e) || !(await cache.match(at))) return
  const next = { ...e, ...change }
  await keepJSON(cache, at, next)
  saved = (saved ?? []).map((s) => (s === e ? next : s))
}

export async function freshenTitles() {
  if (!saved?.length) {
    if (saved) write(TITLES_KEY, '')
    return
  }
  const mode = (await api.get<{ effective: Record<string, string> }>('/api/prefs')).effective['display.titles']
  if (!mode || read<string>(TITLES_KEY, '') === mode) return
  write(TITLES_KEY, '')
  const cache = await caches.open(SAVED_CACHE)
  let missed = false
  for (const animeId of new Set(saved.map((e) => e.animeId))) {
    const title = await api.get<ShowCard>(`/api/anime/${animeId}`).then(
      (show) => show.title,
      (err: unknown) => {
        if (!(err instanceof ApiError && err.status === 404)) missed = true
      },
    )
    if (!title) continue
    for (const e of saved.filter((s) => s.animeId === animeId && s.title !== title)) await changeSaved(cache, e, { title })
  }
  saved = saved.toSorted(byTitle)
  emit()
  if (!missed) write(TITLES_KEY, mode)
}

const byTitle = (a: SavedEpisode, b: SavedEpisode) => a.title.localeCompare(b.title) || a.episode - b.episode

async function refreshSaved() {
  try {
    if (cannotSave()) throw new Error()
    if (saved === null) await finishRemoving()
    const cache = await caches.open(SAVED_CACHE)
    const infos = (await cache.keys()).filter((r) => r.url.endsWith('/info.json'))
    const found = await Promise.all(infos.map((r) => cache.match(r).then((res) => res?.json() as Promise<SavedEpisode> | undefined)))
    const known = new Map((saved ?? []).map((e) => [e.key, e]))
    saved = found
      .filter((e): e is SavedEpisode => !!e)
      .map((e) => (known.get(e.key)?.savedAt === e.savedAt ? known.get(e.key)! : e))
      .toSorted(byTitle)
  } catch {
    saved ??= []
  }
  emit()
}

const retryAt = new Map<string, number>()
const restarts = new Map<string, number>()
const halted = new Set<string>()
let pumping = false
let timer = 0

class SaveFailed extends Error {}
class StartAgain extends Error {}
class Cancelled extends Error {}
class Held extends Error {}
class Paused extends Error {}

export function saveEpisodes(episodes: Array<{ animeId: number; episode: number }>, quality = saveQuality(), auto = false) {
  if (saved === null) {
    void (firstScan ??= refreshSaved()).then(() => saveEpisodes(episodes, quality, auto))
    return
  }
  const jobs = [...readJobs()]
  const have = new Set([...jobs.map(keyOf), ...(saved ?? []).map((e) => e.key)])
  const added: string[] = []
  for (const e of episodes) {
    const key = keyOf(e)
    if (have.has(key)) continue
    have.add(key)
    added.push(key)
    jobs.push({ animeId: e.animeId, episode: e.episode, quality, id: Date.now(), ...(auto && { auto }) })
  }
  write(JOBS_KEY, jobs)
  for (const key of added) {
    restarts.delete(key)
    setStatus(key, { phase: 'queued', done: 0, total: 0, bytes: 0 })
  }
  void navigator.storage?.persist?.().catch(() => false)
  void registerWorker()?.catch(() => {})
  void nameJobs([...new Set(jobs.filter((j) => !j.title).map((j) => j.animeId))])
  void pump()
}

function keepTitle(animeId: number, title: string) {
  write(JOBS_KEY, readJobs().map((j) => (j.animeId === animeId ? { ...j, title } : j)))
  emit()
}

async function nameJobs(shows: number[]) {
  for (const id of shows) {
    const show = await api.get<ShowCard>(`/api/anime/${id}`).catch(() => null)
    if (show?.title) keepTitle(id, show.title)
  }
}

function patchJob(key: string, change: Partial<Job>) {
  write(JOBS_KEY, readJobs().map((j) => (keyOf(j) === key ? { ...j, ...change } : j)))
}

function noteReached(key: string) {
  const s = status.get(key)
  if (s?.bytes) patchJob(key, { reached: { done: s.done, total: s.total, bytes: s.bytes } })
}

export function retrySave(key: string) {
  patchJob(key, { failed: undefined, asked: undefined })
  retryAt.delete(key)
  restarts.delete(key)
  setStatus(key, { ...(status.get(key) ?? { done: 0, total: 0, bytes: 0 }), phase: 'queued', message: undefined })
  void pump()
}

function markJob(key: string, paused: boolean) {
  write(JOBS_KEY, readJobs().map((j) => (keyOf(j) === key ? { ...j, paused, reached: undefined } : j)))
}

export function pauseSave(key: string) {
  const was = status.get(key) ?? { done: 0, total: 0, bytes: 0 }
  const reached = was.bytes ? { done: was.done, total: was.total, bytes: was.bytes } : undefined
  write(JOBS_KEY, readJobs().map((j) => (keyOf(j) === key ? { ...j, paused: true, reached: reached ?? j.reached } : j)))
  halted.add(key)
  retryAt.delete(key)
  setStatus(key, { ...was, phase: 'paused', message: undefined })
}

export function resumeSave(key: string) {
  markJob(key, false)
  halted.delete(key)
  retryAt.delete(key)
  setStatus(key, { ...(status.get(key) ?? { done: 0, total: 0, bytes: 0 }), phase: 'queued', message: undefined })
  void pump()
}

export async function saveNextAfter(animeId: number, episode: number, following?: number | null) {
  if (following === null || !saveRules().next || cannotSave()) return
  const finished = (saved ?? []).find((e) => e.animeId === animeId && e.episode === episode)
  if (!finished) return
  const next = following ?? (await episodeAfter(finished))
  if (next) saveEpisodes([{ animeId, episode: next }], finished.quality, true)
}

async function episodeAfter(e: SavedEpisode): Promise<number | undefined> {
  if (e.prefs['playback.skip_filler'] !== 'true') return e.episode + 1
  const list = await api.get<{ items: Episode[] }>(`/api/episodes${query({ id: e.animeId })}`).catch(() => null)
  const later = list?.items.filter((x) => x.number > e.episode) ?? []
  return later.length === 0 ? e.episode + 1 : later.find((x) => x.filler !== 'filler' && !x.recap)?.number
}

export async function tidySaved() {
  if (!saveRules().tidy || cannotSave()) return
  const watched = read<Record<string, Watched>>(WATCH_KEY, {})
  const now = Date.now()
  const old = (saved ?? []).filter((e) => {
    const w = sinceSaved(e, watched)
    return !!w && watchedHere(e, watched) && now - w.at >= DAY
  })
  await removeSavedMany(old.map((e) => e.key))
}

function dropJob(key: string) {
  write(JOBS_KEY, readJobs().filter((j) => keyOf(j) !== key))
  retryAt.delete(key)
  halted.delete(key)
}

export async function removeSaved(key: string) {
  await removeSavedMany([key])
}

export async function removeSavedMany(keys: string[]) {
  if (keys.length === 0) return
  for (const key of keys) {
    dropJob(key)
    setStatus(key, null)
  }
  await removeFilesMany(keys)
  markRemoving(keys, false)
  await refreshSaved()
  if ((saved ?? []).length === 0 && readJobs().length === 0) {
    await keepingApp?.catch(() => {})
    for (const name of (await caches.keys()).filter((k) => k.startsWith(SHELL_PREFIX))) await caches.delete(name)
  }
}

async function removeFiles(key: string) {
  await removeFilesMany([key])
}

async function removeFilesMany(keys: string[]) {
  const cache = await caches.open(SAVED_CACHE)
  const prefixes = keys.map((key) => `${location.origin}${savedBase(key)}/`)
  const doomed = (await cache.keys()).filter((req) => prefixes.some((p) => req.url.startsWith(p)))
  await Promise.all(doomed.map((req) => cache.delete(req)))
}

let started = false
let running = ''
let onWatchedSent = () => {}

function followOtherWindow() {
  const left = new Set(status.keys())
  for (const j of readJobs()) {
    const key = keyOf(j)
    left.delete(key)
    if (j.paused) halted.add(key)
    else halted.delete(key)
    if (key === running) continue
    const was = status.get(key)
    const reached = j.reached ?? { done: 0, total: 0, bytes: 0 }
    if (j.failed) {
      if (was?.phase === 'failed') continue
      retryAt.set(key, Infinity)
      status.set(key, { ...reached, phase: 'failed', message: j.failed })
    } else if (j.paused) {
      if (was?.phase !== 'paused' || was.done !== reached.done) status.set(key, { ...reached, phase: 'paused' })
    } else if (!was || was.phase === 'failed' || was.phase === 'paused') {
      retryAt.delete(key)
      status.set(key, { ...reached, phase: 'queued' })
    } else if (!pumping && reached.done > was.done) {
      status.set(key, { ...reached, phase: 'stopped', message: ELSEWHERE })
    }
  }
  left.delete(running)
  for (const key of left) {
    status.delete(key)
    retryAt.delete(key)
    halted.delete(key)
  }
  emit()
  if (left.size > 0) void refreshSaved()
  if (started) void pump()
}

window.addEventListener('storage', (e) => {
  if (e.key === JOBS_KEY || e.key === null) followOtherWindow()
  if (e.key === WATCH_KEY || e.key === null) showWatched(read<Record<string, Watched>>(WATCH_KEY, {}))
})

export function resumeSaving(watchedSent: () => void) {
  if (started || cannotSave()) return
  started = true
  onWatchedSent = watchedSent
  window.addEventListener('online', () => void sendWatched())
  window.setInterval(() => void sendWatched(), 30_000)
  window.setInterval(() => void tidySaved(), 60 * 60_000)
  ;(navigator as Navigator & { connection?: EventTarget }).connection?.addEventListener('change', wakeForWifi)
  for (const job of readJobs()) {
    if (!job.paused) continue
    halted.add(keyOf(job))
    setStatus(keyOf(job), { phase: 'paused', ...(job.reached ?? { done: 0, total: 0, bytes: 0 }) })
  }
  const begin = () =>
    api.get('/api/access').then(
      () => {
        void refreshSaved().then(() => {
          if ((saved ?? []).length === 0) return
          void registerWorker()?.catch(() => {})
          if (runningInstalled()) void navigator.storage?.persist?.().catch(() => false)
          if (!onMobileData()) void keepApp().catch(() => {})
          void tidySaved()
          void fillIn()
            .then(freshenTitles)
            .catch(() => {})
        })
        for (const job of readJobs()) {
          if (status.has(keyOf(job))) continue
          const reached = job.reached ?? { done: 0, total: 0, bytes: 0 }
          if (job.failed) {
            retryAt.set(keyOf(job), Infinity)
            setStatus(keyOf(job), { ...reached, phase: 'failed', message: job.failed })
          } else setStatus(keyOf(job), { ...reached, phase: 'queued' })
        }
        void pump()
        void sendWatched()
      },
      () => window.setTimeout(() => void begin(), 30_000),
    )
  void begin()
}

async function pump() {
  if (pumping) return
  if (!navigator.locks) return drain()
  let ran = false
  await navigator.locks
    .request('yoru-saving', { ifAvailable: true }, async (lock) => {
      if (!lock) return
      ran = true
      await drain()
    })
    .catch(() => {})
  if (!ran && !pumping) {
    window.clearTimeout(timer)
    timer = window.setTimeout(() => void pump(), 30_000)
  }
}

async function drain() {
  if (pumping) return
  pumping = true
  let awake: WakeLockSentinel | null = null
  let saving = false
  const stayAwake = async () => {
    saving = true
    awake ??= (await navigator.wakeLock?.request('screen').catch(() => null)) ?? null
  }
  const relock = () => {
    if (!saving || document.visibilityState !== 'visible' || (awake && !awake.released)) return
    void navigator.wakeLock
      ?.request('screen')
      .then((lock) => {
        awake = lock
      })
      .catch(() => {})
  }
  document.addEventListener('visibilitychange', relock)
  try {
    for (;;) {
      const now = Date.now()
      const ready = readJobs().filter((j) => !j.paused && (retryAt.get(keyOf(j)) ?? 0) <= now)
      if (ready.length === 0) break
      if (onMobileData()) {
        for (const j of ready) {
          retryAt.set(keyOf(j), now + 60_000)
          setStatus(keyOf(j), { ...(status.get(keyOf(j)) ?? { done: 0, total: 0, bytes: 0 }), phase: 'stopped', message: WIFI_WAIT })
        }
        break
      }
      const job = ready.toSorted((a, b) => (retryAt.get(keyOf(a)) ?? 0) - (retryAt.get(keyOf(b)) ?? 0))[0]
      running = keyOf(job)
      await run(job, stayAwake)
    }
  } finally {
    pumping = false
    running = ''
    document.removeEventListener('visibilitychange', relock)
    void (awake as WakeLockSentinel | null)?.release().catch(() => {})
    const next = Math.min(
      ...readJobs()
        .filter((j) => !j.paused)
        .map((j) => retryAt.get(keyOf(j)) ?? Infinity),
    )
    window.clearTimeout(timer)
    if (Number.isFinite(next)) timer = window.setTimeout(() => void pump(), Math.max(1000, next - Date.now()))
  }
}

interface ShowCard {
  title: string
  status?: string
  episodes?: number
  cover?: string
  anime?: { nextAiringEpisode?: { episode: number; airingAt: number } | null }
}

const HOUR = 3_600_000

function airsAt(ep: Episode, show: ShowCard): number | null {
  if (ep.airDate) return ep.airDate * 1000
  if (!ep.planned || ep.found || ep.onDisk || ep.local || show.status === 'FINISHED') return 0
  const next = show.anime?.nextAiringEpisode
  if (!next || ep.number > next.episode) return null
  return ep.number === next.episode ? next.airingAt * 1000 : 0
}

async function keepCover(cache: Cache, at: string, art?: string): Promise<string | undefined> {
  if (!art) return undefined
  try {
    const res = await fetch(art, { mode: 'cors', signal: AbortSignal.timeout(10_000) })
    if (!res.ok) return undefined
    await keep(cache, `${at}/cover`, await res.blob(), res.headers.get('Content-Type') ?? 'image/jpeg')
    return `${at}/cover`
  } catch {
    return undefined
  }
}

async function fillIn() {
  const lacking = (saved ?? []).filter((e) => !e.cover || e.spoiler === undefined)
  if (lacking.length === 0) return
  const cache = await caches.open(SAVED_CACHE)
  for (const animeId of new Set(lacking.map((e) => e.animeId))) {
    const mine = lacking.filter((e) => e.animeId === animeId)
    const show = mine.some((e) => !e.cover) ? await api.get<ShowCard>(`/api/anime/${animeId}`).catch(() => null) : null
    const list = mine.some((e) => e.spoiler === undefined)
      ? await api.get<{ items: Episode[] }>(`/api/episodes${query({ id: animeId })}`).catch(() => null)
      : null
    for (const e of mine) {
      const at = savedBase(e.key)
      const cover = e.cover ?? (await keepCover(cache, at, show?.cover))
      const ep = e.spoiler === undefined ? list?.items.find((x) => x.number === e.episode) : undefined
      if (cover === e.cover && !ep) continue
      const name = ep?.titleEn || ep?.titleJa
      const named = ep && name ? { label: `Episode ${ep.display}`, name, spoiler: !!ep.spoiler } : ep && { spoiler: false }
      const present = await cache.match(`${at}/info.json`)
      const now = saved?.find((s) => s.key === e.key)
      if (now && present) await keepJSON(cache, `${at}/info.json`, { ...now, ...named, cover })
      if (!saved?.some((s) => s.key === e.key)) {
        await removeFiles(e.key)
        continue
      }
      saved = saved.map((s) => (s.key === e.key ? { ...s, ...named, cover } : s))
      emit()
    }
  }
}

const SPARE_SECONDS = 15
const ROOM_WAIT = 30

function streaming(): HTMLVideoElement | null {
  const video = currentVideo()
  return video && !video.paused && !video.ended && !location.pathname.startsWith('/saved/') ? video : null
}

function secondsAhead(video: HTMLVideoElement): number {
  const at = video.currentTime
  for (let i = 0; i < video.buffered.length; i++) {
    if (video.buffered.start(i) <= at + 0.5 && video.buffered.end(i) >= at) return video.buffered.end(i) - at
  }
  return 0
}

async function makeRoom(first: boolean, stop: () => boolean) {
  for (let waited = 0; !stop(); waited++) {
    const video = streaming()
    if (!video || (first && (waited >= ROOM_WAIT || secondsAhead(video) >= SPARE_SECONDS))) return
    await new Promise((r) => setTimeout(r, 1000))
  }
}

async function run(job: Job, stayAwake: () => Promise<void>) {
  const key = keyOf(job)
  const at = savedBase(key)
  const gone = () => !readJobs().some((j) => keyOf(j) === key && j.id === job.id)
  const held = () => status.get(key) ?? { done: 0, total: 0, bytes: 0 }
  let streamId: string | undefined
  let pendingExtras: Promise<unknown> | undefined
  let stored = false
  if (!status.has(key)) setStatus(key, { ...held(), phase: 'queued' })
  try {
    const [episodes, ready, named] = await Promise.all([
      api.get<{ items: Episode[] }>(`/api/episodes${query({ id: job.animeId })}`),
      api.get<{ ready: boolean; downloading?: boolean }>(`/api/saved/ready${query({ anime: job.animeId, episode: job.episode })}`),
      job.title && !job.auto ? null : api.get<ShowCard>(`/api/anime/${job.animeId}`).catch(() => null),
    ])
    if (gone()) throw new Cancelled()
    if (named && named.title !== job.title) keepTitle(job.animeId, named.title)
    const ep = episodes.items.find((e) => e.number === job.episode)
    if (halted.has(key)) throw new Paused()
    if (job.auto && !ready.ready) {
      const due = ep ? airsAt(ep, named ?? (await api.get<ShowCard>(`/api/anime/${job.animeId}`))) : null
      if (due === null) {
        dropJob(key)
        setStatus(key, null)
        return
      }
      const now = Date.now()
      if (due > now || (ep?.missing && !job.asked)) {
        retryAt.set(key, due > now ? Math.min(due, now + 6 * HOUR) : now + HOUR / 2)
        restarts.delete(key)
        setStatus(key, { ...held(), phase: 'stopped', message: due > now ? 'Waiting for it to air' : 'Waiting for a release' })
        return
      }
    }
    if (!ep || !ready.ready) return await waitForPC(job, false, !!ready.downloading, !!ep && isUnaired(ep, Date.now()))
    await stayAwake()
    setStatus(key, { ...held(), phase: 'preparing', message: undefined })
    const [show, prefs] = await Promise.all([
      named ?? api.get<ShowCard>(`/api/anime/${job.animeId}`),
      api.get<{ effective: Record<string, string> }>(`/api/prefs${query({ anime: job.animeId })}`),
    ])

    const effective = prefs.effective
    const play = await api.post<PlaySession>('/api/play', { animeId: job.animeId, episode: job.episode, keep: true })
    const stream = await api.post<StreamInfo>(
      `/api/stream/open${query({
        id: job.animeId, episode: job.episode, source: play.streamUrl, audio: effective['audio.prefer'] || 'sub',
        caps: await deviceCaps(false), keep: 1, quality: job.quality === '720' ? '720' : undefined,
        voice: effective['playback.voice'] || 'off', night: effective['playback.night'] === 'true',
        headphones: effective['playback.headphones'] === 'true', mono: effective['playback.mono'] === 'true',
        boost: effective['playback.boost'] || 'off',
      })}`,
    )
    streamId = stream.id
    if (!stream.complete) return await waitForPC(job, true, true)
    void keepApp().catch(() => {})

    const cache = await caches.open(SAVED_CACHE)
    const shape = JSON.stringify([stream.plan, stream.duration, stream.audioTrack, job.quality])
    const begun = await cache.match(`${at}/shape`)
    if (begun && (await begun.text()) !== shape) await removeFiles(key)
    await cache.put(`${at}/shape`, new Response(shape))

    const from = `/api/stream/${stream.id}`
    const playlist = await (await fetchOk(stream.playlist)).text()
    const pieces = ['init.mp4', ...[...playlist.matchAll(/^(\d+\.mp4)$/gm)].map((m) => m[1])]
    await cache.put(`${at}/playlist.m3u8`, new Response(playlist, { headers: { 'Content-Type': 'application/vnd.apple.mpegurl' } }))
    const extras = keepExtras(cache, key, stream, gone).then((ok) => ({ ok }), (err: unknown) => ({ err }))
    pendingExtras = extras
    void api.get(`${from}/thumbnails`).catch(() => {})
    const askSkips = () =>
      api.get<{ ranges: SkipRange[]; finding?: boolean }>(
        `/api/episode/skips${query({ anime: job.animeId, episode: job.episode, duration: Math.round(stream.duration) })}`,
      )
    void askSkips().catch(() => {})

    let size = 0
    let done = 0
    let next = 0
    let fresh = 0
    let freshBytes = 0
    const failures: unknown[] = []
    const began = Date.now()
    const rate = () => (fresh >= 3 && Date.now() > began ? freshBytes / ((Date.now() - began) / 1000) : undefined)
    const over = () => next >= pieces.length || failures.length > 0 || gone() || halted.has(key)
    const worker = async (n: number) => {
      try {
        while (next < pieces.length && failures.length === 0) {
          await makeRoom(n === 0, over)
          if (next >= pieces.length || failures.length > 0) break
          if (gone()) throw new Cancelled()
          if (halted.has(key)) throw new Paused()
          if (onMobileData()) throw new Held()
          const piece = pieces[next++]
          const url = `${at}/${piece}`
          const have = await cache.match(url)
          if (have) {
            size += Number(have.headers.get('Content-Length')) || 0
          } else {
            const blob = await (await fetchOk(`${from}/${piece}`)).blob()
            if (gone()) throw new Cancelled()
            await keep(cache, url, blob, 'video/mp4')
            size += blob.size
            fresh++
            freshBytes += blob.size
            restarts.delete(key)
            if (fresh % 8 === 4) {
              noteReached(key)
              await checkRoom((freshBytes / fresh) * (pieces.length - done - 1))
            }
          }
          done++
          if (failures.length === 0 && !halted.has(key)) setStatus(key, { phase: 'saving', done, total: pieces.length, bytes: size, rate: rate() })
        }
      } catch (e) {
        failures.push(e)
      }
    }
    await Promise.all([0, 1, 2, 3].map(worker))
    if (failures.length > 0) throw failures[0]
    if (!halted.has(key) && !gone()) setStatus(key, { phase: 'saving', done, total: pieces.length, bytes: size, finishing: true })
    const extra = await extras
    if ('err' in extra) throw extra.err
    const { subtitles } = extra.ok
    size += extra.ok.size

    await keepJSON(cache, `${at}/loaded`, { complete: true, ranges: [[0, stream.duration]] })
    for (let i = 0; i < 5; i++) {
      const thumbs = await api.get<{ ready?: boolean; partial?: boolean }>(`${from}/thumbnails`).catch(() => null)
      if (thumbs?.ready && !thumbs.partial) {
        await keep(cache, `${at}/thumbs.jpg`, await (await fetchOk(`${from}/thumbs.jpg`)).blob(), 'image/jpeg')
        await keepJSON(cache, `${at}/thumbnails`, thumbs)
        break
      }
      await new Promise((r) => setTimeout(r, 2000))
    }
    let marks = await askSkips().catch(() => null)
    for (let i = 0; i < 6 && marks?.finding && !gone(); i++) {
      await new Promise((r) => setTimeout(r, 5000))
      marks = (await askSkips().catch(() => null)) ?? marks
    }
    const skips = marks?.ranges ?? []
    const cover = await keepCover(cache, at, show.cover)
    const own = await keepOwnSubtitle(cache, job, at)

    const info: SavedEpisode = {
      key, animeId: job.animeId, episode: job.episode, title: show.title,
      label: `Episode ${ep.display}`, name: ep.titleEn || ep.titleJa || undefined, spoiler: !!ep.spoiler,
      cover, quality: job.quality, skips, prefs: effective, startAt: play.startAt, bytes: size, savedAt: Date.now(),
      bookend: job.episode === 1 || (show.status === 'FINISHED' && !!show.episodes && job.episode === show.episodes),
      stream: {
        ...stream, id: `saved-${key}`, playlist: `${at}/playlist.m3u8`, subtitles, fonts: [], airplay: undefined, saved: true, own,
        fontsUrl: stream.fontsUrl ? `${at}/fonts` : undefined,
      },
    }
    await keepApp().catch(async (err: unknown) => {
      if ((err instanceof ApiError && err.status === 404) || (await appKept())) return
      if (outOfRoom(err)) throw err
      if ((restarts.get(key) ?? 0) < 3) throw new StartAgain()
    })
    const there = new Set((await cache.keys()).map((r) => new URL(r.url).pathname))
    if (!pieces.every((p) => there.has(`${at}/${p}`))) throw new StartAgain('Parts of it went missing on this device')
    if (gone()) throw new Cancelled()
    await keepJSON(cache, `${at}/info.json`, info)
    if (gone()) throw new Cancelled()
    stored = true
    dropJob(key)
    restarts.delete(key)
    setStatus(key, null)
    await refreshSaved()
  } catch (e) {
    if (stored) return
    if (e instanceof Cancelled || gone()) {
      if (!readJobs().some((j) => keyOf(j) === key)) setStatus(key, null)
      await pendingExtras
      return await removeFiles(key)
    }
    noteReached(key)
    const was = held()
    if (e instanceof Paused || e instanceof Held) {
      if (halted.has(key)) return setStatus(key, { ...was, phase: 'paused', message: undefined })
      if (e instanceof Paused) return setStatus(key, { ...was, phase: 'queued', message: undefined })
      retryAt.set(key, Date.now() + 60_000)
      return setStatus(key, { ...was, phase: 'stopped', message: WIFI_WAIT })
    }
    if (e instanceof ApiError && (e.status === 401 || e.status === 403)) {
      const until = Date.now() + 60_000
      for (const j of readJobs()) {
        const k = keyOf(j)
        if (j.paused || (retryAt.get(k) ?? 0) > until) continue
        retryAt.set(k, until)
        setStatus(k, { ...(status.get(k) ?? { done: 0, total: 0, bytes: 0 }), phase: 'stopped', message: LET_IN_WAIT })
      }
      return
    }
    const tries = restarts.get(key) ?? 0
    if (canPass(e) && tries < 3) {
      restarts.set(key, tries + 1)
      retryAt.set(key, Date.now() + 5000 * 6 ** tries)
      setStatus(key, { ...was, phase: 'stopped', message: 'Starting again' })
      return
    }
    if (e instanceof SaveFailed || e instanceof StartAgain || e instanceof ApiError || outOfRoom(e)) {
      retryAt.set(key, Infinity)
      const message = outOfRoom(e) ? 'This device ran out of room for it' : e.message
      patchJob(key, { failed: message })
      setStatus(key, { ...was, phase: 'failed', message })
      return
    }
    retryAt.set(key, Date.now() + 30_000)
    setStatus(key, { ...was, phase: 'stopped', message: "Can't reach Yoru" })
  } finally {
    if (streamId) void api.del(`/api/stream/${streamId}`).catch(() => {})
  }
}

const outOfRoom = (e: unknown): e is DOMException => e instanceof DOMException && e.name === 'QuotaExceededError'

function canPass(e: unknown): boolean {
  if (e instanceof StartAgain) return true
  if (!(e instanceof ApiError) || (e.body as { code?: string } | undefined)?.code === 'no-transcoder') return false
  return e.status === 404 || e.status === 409 || e.status === 424 || e.status >= 500
}

async function waitForPC(job: Job, whole: boolean, downloading: boolean, unaired = false) {
  const key = keyOf(job)
  const [downloads, queue] = await Promise.all([
    api.get<{ items: Download[] }>('/api/downloads'),
    api.get<{ items: Queued[] }>('/api/download/queue'),
  ])
  const item = byEpisode(downloads.items).find((d) => d.animeId === job.animeId && d.episodes.includes(String(job.episode)))
  const queued = queue.items.find((q) => q.animeId === job.animeId && q.episode === job.episode)
  if (halted.has(key)) throw new Paused()
  if (!whole) {
    const failed = queued?.state === 'failed'
    if (failed && job.asked) throw new SaveFailed(`The PC couldn't download it: ${queued.error ?? 'no release found'}`)
    if (job.asked && !queued && !item && !downloading) throw new SaveFailed("It's no longer in the PC's downloads")
    if (!job.asked) {
      if (!queued || failed) await api.post('/api/download', { animeId: job.animeId, episode: job.episode })
      patchJob(key, { asked: true })
    }
  }
  const waiting = readJobs().filter((j) => !j.paused && !j.failed).length
  const held = queued ? queued.state === 'paused' : !!job.asked && !!item?.paused && !item.waiting && item.percent < 100
  retryAt.set(key, Date.now() + (unaired ? 5 * 60_000 : Math.max(20_000, waiting * 2000)))
  restarts.delete(key)
  setStatus(key, {
    ...(status.get(key) ?? { done: 0, total: 0, bytes: 0 }),
    phase: halted.has(key) ? 'paused' : 'waiting',
    percent: item?.percent,
    message: held ? 'Paused on the PC' : undefined,
  })
}

async function keepOwnSubtitle(cache: Cache, job: Job, at: string): Promise<StreamInfo['own']> {
  const kept = await api
    .get<{ name: string; ass: string } | undefined>(`/api/own-subtitle/${job.animeId}/${job.episode}`)
    .catch(() => undefined)
  if (!kept?.ass) return undefined
  await keep(cache, `${at}/own`, new Blob([kept.ass]), 'text/plain; charset=utf-8')
  return { name: kept.name, url: `${at}/own` }
}

async function keepExtras(cache: Cache, key: string, stream: StreamInfo, gone: () => boolean) {
  const at = savedBase(key)
  let size = 0
  const kept = new Map<number, SubtitleTrack>()
  const queue = [...stream.subtitles]
  await Promise.all(
    [0, 1].map(async (n) => {
      while (queue.length > 0) {
        await makeRoom(n === 0, () => queue.length === 0 || gone())
        const track = queue.shift()
        if (!track) return
        if (gone()) throw new Cancelled()
        const path = `${at}/${track.pictures ? 'pgs' : 'subtitle'}/${track.index}`
        const first = await fetchOk(track.url).catch((e: unknown) => {
          if (e instanceof ApiError && (e.body as { code?: string } | undefined)?.code === 'bad-subtitle-file') return null
          throw e
        })
        if (!first) continue
        let res = first
        let blob = await res.blob()
        for (let i = 0; i < 2 && !track.pictures && res.headers.get('X-Yoru-Complete') !== 'true'; i++) {
          await new Promise((r) => setTimeout(r, 5000))
          if (gone()) throw new Cancelled()
          res = await fetchOk(track.url)
          blob = await res.blob()
        }
        await keep(cache, path, blob, track.pictures ? 'application/octet-stream' : 'text/plain; charset=utf-8')
        size += blob.size
        kept.set(track.index, { ...track, url: path, whole: true })
      }
    }),
  )
  const fonts: Array<{ url: string }> = []
  for (const font of stream.fontsUrl ? await extractedFonts(stream.fontsUrl, gone) : []) {
    if (gone()) throw new Cancelled()
    const path = `${at}/font/${font.split('/').pop()}`
    const blob = await (await fetchOk(font)).blob()
    await keep(cache, path, blob, 'font/ttf')
    size += blob.size
    fonts.push({ url: path })
  }
  if (gone()) throw new Cancelled()
  await keepJSON(cache, `${at}/fonts`, { ready: true, fonts })
  return { subtitles: stream.subtitles.flatMap((t) => kept.get(t.index) ?? []), size }
}

async function fetchOk(path: string): Promise<Response> {
  for (let attempt = 1; ; attempt++) {
    const res = await fetchAuthed(path)
    if (res.ok) return res
    if (attempt >= 3 || res.status < 500) {
      const body = (await res.json().catch(() => ({}))) as { error?: string }
      throw new ApiError(res.status, body.error ?? `The PC answered ${res.status}`, body)
    }
    await new Promise((r) => setTimeout(r, 1000 * attempt))
  }
}

async function extractedFonts(url: string, gone: () => boolean): Promise<string[]> {
  for (let i = 0; i < 60; i++) {
    if (gone()) throw new Cancelled()
    const body = await api.get<{ ready: boolean; fonts: Array<{ url: string }> }>(url).catch(() => null)
    if (body?.ready) return body.fonts.map((f) => f.url)
    await new Promise((r) => setTimeout(r, 1000))
  }
  return []
}

async function checkRoom(more: number) {
  const est = await navigator.storage?.estimate?.().catch(() => undefined)
  if (!est?.quota) return
  const free = est.quota - (est.usage ?? 0)
  if (more > free) throw new SaveFailed(`Needs about ${bytes(more)} more; Yoru has ${bytes(free)} left on this device`)
}

const keep = (cache: Cache, url: string, blob: Blob, type: string) =>
  cache.put(url, new Response(blob, { headers: { 'Content-Type': type, 'Content-Length': String(blob.size) } }))

const keepJSON = (cache: Cache, url: string, value: unknown) =>
  cache.put(url, new Response(JSON.stringify(value), { headers: { 'Content-Type': 'application/json' } }))

let keepingApp: Promise<void> | null = null

function keepApp() {
  keepingApp ??= storeApp().finally(() => {
    keepingApp = null
  })
  return keepingApp
}

async function storeApp() {
  const { version, files } = await api.get<{ version: string; files: string[] }>('/api/app/files')
  const name = SHELL_PREFIX + version
  const others = (await caches.keys()).filter((k) => k.startsWith(SHELL_PREFIX) && k !== name)
  const cache = await caches.open(name)
  if (!(await cache.match('/__ready'))) {
    const missing = [...files]
    const load = async () => {
      for (let file = missing.shift(); file; file = missing.shift()) if (!(await cache.match(file))) await cache.add(file)
    }
    await Promise.all([load(), load(), load(), load()])
    await cache.put('/__ready', new Response(version))
  }
  for (const old of others) await caches.delete(old)
}

async function appKept(): Promise<boolean> {
  for (const name of (await caches.keys()).filter((k) => k.startsWith(SHELL_PREFIX))) {
    if (await (await caches.open(name)).match('/__ready')) return true
  }
  return false
}

interface Watched {
  animeId: number
  episode: number
  position: number
  duration: number
  played: number
  ending?: number
  at: number
  dirty: boolean
}

const watchedListeners = new Set<() => void>()
let watchedSnapshot = read<Record<string, Watched>>(WATCH_KEY, {})

function showWatched(all: Record<string, Watched>) {
  watchedSnapshot = all
  watchedListeners.forEach((l) => l())
}

function writeWatched(all: Record<string, Watched>) {
  write(WATCH_KEY, all)
  showWatched(all)
}

const subscribeWatched = (l: () => void) => {
  watchedListeners.add(l)
  return () => {
    watchedListeners.delete(l)
  }
}
const currentWatched = () => watchedSnapshot

export function useWatched() {
  return useSyncExternalStore(subscribeWatched, currentWatched)
}

export function noteWatched(e: SavedEpisode, position: number, duration: number, played: number, final: boolean) {
  const all = { ...read<Record<string, Watched>>(WATCH_KEY, {}) }
  const was = all[e.key]
  const ending = e.skips.find((r) => /^(mixed-)?ed$/i.test(r.kind))?.start
  all[e.key] = { animeId: e.animeId, episode: e.episode, position, duration, played: (was?.played ?? 0) + played, ending, at: Date.now(), dirty: true }
  writeWatched(all)
  if (final) void sendWatched()
}

export function noteFinished(animeId: number, episode: number, position: number, duration: number) {
  const key = savedKey(animeId, episode)
  const e = (saved ?? []).find((s) => s.key === key)
  if (!e || !finishedAt(e, position, duration)) return
  const all = { ...read<Record<string, Watched>>(WATCH_KEY, {}) }
  const was = all[key]
  all[key] = { animeId, episode, position: duration, duration, played: was?.played ?? 0, at: Date.now(), dirty: was?.dirty ?? false }
  writeWatched(all)
}

let sending = false
let firstSend = true

export async function sendWatched() {
  const all = read<Record<string, Watched>>(WATCH_KEY, {})
  const items = Object.entries(all).filter(([, w]) => w.dirty)
  if (sending || items.length === 0) return
  sending = true
  try {
    const res = await api.post<{ watched?: unknown[]; failed?: Array<{ animeId: number; episode: number }> }>('/api/saved/progress', {
      now: Date.now(),
      items: items.map(([, w]) => w),
    })
    const again = new Set((res.failed ?? []).map((f) => savedKey(f.animeId, f.episode)))
    const now = { ...read<Record<string, Watched>>(WATCH_KEY, {}) }
    for (const [key, w] of items) {
      const cur = now[key]
      if (!cur || again.has(key)) continue
      now[key] = cur.at === w.at ? { ...cur, played: 0, dirty: false } : { ...cur, played: Math.max(0, cur.played - w.played) }
    }
    if (saved !== null) {
      const here = new Set(saved.map((e) => e.key))
      for (const [key, w] of Object.entries(now)) if (!w.dirty && !here.has(key)) delete now[key]
    }
    writeWatched(now)
    if (firstSend || res.watched?.length) onWatchedSent()
    firstSend = false
  } catch {
  } finally {
    sending = false
  }
}

const sinceSaved = (e: SavedEpisode, watched: Record<string, Watched>) => {
  const w = watched[e.key]
  return w && w.at >= (e.savedAt ?? 0) ? w : undefined
}

export function resumeAt(e: SavedEpisode, watched: Record<string, Watched>): number {
  const w = sinceSaved(e, watched)
  if (!w) return e.startAt
  return finishedAt(e, w.position, w.duration) ? 0 : w.position
}

export function finishedAt(e: SavedEpisode, position: number, duration: number): boolean {
  if (duration <= 0) return false
  const share = Number(e.prefs['sync.progress_at'])
  if (share > 0 && share <= 1) return position / duration >= share
  const ending = Math.min(...e.skips.filter((s) => s.kind === 'ed' || s.kind === 'mixed-ed').map((s) => s.start))
  const known = e.prefs['sync.progress_at'] === 'ed' && ending >= duration * 0.7 && ending < duration
  return position >= (known ? ending : duration * 0.9)
}

export function watchedHere(e: SavedEpisode, watched: Record<string, Watched>): boolean {
  const w = sinceSaved(e, watched)
  return !!w && finishedAt(e, w.position, w.duration)
}

export const episodeWords = (e: SavedEpisode, hidden = false) => [e.label, !hidden && e.name].filter(Boolean).join(' · ')

export function hidesTitle(e: SavedEpisode, through = 0): boolean {
  return !!e.name && !!e.spoiler && (e.prefs['display.spoilers'] === 'unwatched' ? through < 0.9 : through === 0)
}

export function watchedThrough(e: SavedEpisode, watched: Record<string, Watched>): number {
  const w = sinceSaved(e, watched)
  return w && w.duration > 0 ? Math.min(1, w.position / w.duration) : 0
}

export const savedShare = (s?: SaveStatus) => (s?.total ? s.done / s.total : 0)

const savedPercent = (s: SaveStatus) => (s.done > 0 ? `${Math.floor(savedShare(s) * 100)}%` : '')

export function saveEta(s?: SaveStatus): string {
  if (s?.phase !== 'saving' || !s.rate || !s.done || !s.total) return ''
  return aboutLeft(((s.bytes / s.done) * (s.total - s.done)) / s.rate)
}

export function saveWords(s: SaveStatus | undefined, place: number): string {
  switch (s?.phase) {
    case 'saving':
      return s.finishing ? 'Finishing up' : `Saving · ${Math.floor(savedShare(s) * 100)}%`
    case 'preparing':
      return 'Getting it ready on the PC'
    case 'waiting':
      return `${s.message ?? 'Waiting for the PC to download it'}${s.percent != null ? ` · ${Math.floor(s.percent)}%` : ''}`
    case 'paused':
      return savedPercent(s) ? `Paused at ${savedPercent(s)}` : 'Paused'
    case 'stopped':
      if (s.message === "Can't reach Yoru") return "Can't reach the PC · carries on when it answers"
      return [s.message === WIFI_WAIT ? 'Waiting for Wi-Fi' : (s.message ?? 'Stopped for now'), savedPercent(s) && `${savedPercent(s)} saved`]
        .filter(Boolean)
        .join(' · ')
    case 'failed':
      return `Couldn't save: ${s.message ?? 'something went wrong'}`
    default:
      return place > 1 ? `Waiting · ${ordinal(place)} in line` : 'Next in line'
  }
}
