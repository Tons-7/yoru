import { bytes, speed, type SpeedUnit } from './format'
import { savedKey, type Job, type SaveStatus } from './offline'
import type { Download, EngineWait, Queued } from './queries'

export const PACES = [
  { value: '1', label: 'One at a time' },
  { value: '2', label: 'Up to 2 at a time' },
  { value: '3', label: 'Up to 3 at a time' },
  { value: '5', label: 'Up to 5 at a time' },
] as const

export interface DownloadPart {
  animeId?: number
  title?: string
  cover?: string
  epKey: string
  also?: string[]
  fileIndex: number
  size: number
  done: number
  complete: boolean
  kept: boolean
  pinned: boolean
  paused: boolean
  readiedUntil?: number
}

export interface EpisodeRow extends Download {
  key: string
  bitDepth?: number
  files?: number
  part?: DownloadPart
  after?: string
  oneVideo?: boolean
}

export function episodeSpan(keys: string[]): string {
  const run = keys.length > 1 && keys.every((k, i) => Number(k) === Number(keys[0]) + i)
  return run ? `${keys[0]}–${keys.at(-1)}` : keys.join(', ')
}

const PART_WORDS = /\s*[([]?\s*\bpart\s+(\d+|[ivx]+|one|two|three|four)\b.*$/i

export function sharedTitle(titles: (string | undefined)[]): string | undefined {
  const names = titles.filter((t): t is string => !!t)
  if (names.length < titles.length) return names[0]
  const stems = new Set(names.map((t) => t.replace(PART_WORDS, '') || t))
  return [...stems].join(' + ') || undefined
}

export interface DownloadSections {
  active: EpisodeRow[]
  held: EpisodeRow[]
  ahead: EpisodeRow[]
  loose: EpisodeRow[]
  finished: EpisodeRow[]
  searching: Queued[]
  waitingQueue: Queued[]
  failed: Queued[]
  line: ({ d: EpisodeRow; q?: Queued } | { q: Queued; d?: undefined })[]
}

const STILL_MS = 10_000
const partGrew = new Map<string, { done: number; at: number }>()

function receiving(key: string, done: number, now: number) {
  const seen = partGrew.get(key)
  if (!seen) partGrew.set(key, { done, at: done > 0 ? now : 0 })
  else if (done !== seen.done) partGrew.set(key, { done, at: done > seen.done ? now : seen.at })
  return now - (partGrew.get(key)?.at ?? 0) < STILL_MS
}

export function byEpisode(items: Download[]): EpisodeRow[] {
  const now = Date.now()
  return items.flatMap((d): EpisodeRow[] => {
    const { parts: inside, ...one } = d as Download & { parts?: DownloadPart[] }
    const parts = inside ?? []
    const own = (p?: DownloadPart) =>
      p?.animeId ? { animeId: p.animeId, title: p.title ?? d.title, cover: p.cover ?? d.cover } : {}
    const pack = parts.length > 1 || (parts.length === 1 && ((d as EpisodeRow).files ?? 0) > 1)
    if (!pack) return [{ ...one, ...own(parts[0]), key: d.infoHash, oneVideo: !!parts[0]?.also?.length }]
    const going = parts.filter((p) => !p.complete && !p.paused).toSorted((a, b) => a.fileIndex - b.fileIndex)
    const lead = going.find((p) => p.fileIndex === d.lead)
    const order = lead ? [lead, ...going.filter((p) => p !== lead)] : going
    return parts.map((p) => {
      const key = `${d.infoHash}:${p.fileIndex}`
      const still = !receiving(key, p.done, now)
      const ahead = !d.paused && still ? order[order.indexOf(p) - 1] : undefined
      return {
        ...one,
        ...own(p),
        key,
        episodes: [p.epKey, ...(p.also ?? [])],
        episode: [p.epKey, ...(p.also ?? [])].join(', '),
        totalBytes: p.size,
        bytesOnDisk: p.done,
        percent: p.complete ? 100 : p.size > 0 ? Math.min(99.9, (p.done / p.size) * 100) : 0,
        kept: p.kept,
        pinned: p.pinned,
        paused: !!d.paused || p.paused,
        readiedUntil: p.readiedUntil ?? d.readiedUntil,
        part: p,
        oneVideo: !!p.also?.length,
        ...(lead && p !== lead && { mbps: 0 }),
        ...((p.paused || p.complete) && { mbps: 0, peers: 0 }),
        ...(ahead && { after: ahead.epKey, mbps: 0, peers: 0 }),
      }
    })
  })
}

export const rowKey = (d: EpisodeRow) => `pc:${d.key}`

export function sortDownloads(items: Download[], allQueued: Queued[], hidden?: ReadonlySet<string>): DownloadSections {
  const all = byEpisode(items)
  const going = new Set(
    all
      .filter((d) => hidden?.has(rowKey(d)))
      .flatMap((d) => d.episodes.flatMap((e) => ['', d.infoHash.toLowerCase()].map((hash) => `${d.animeId}-${e}-${hash}`))),
  )
  const queued = going.size
    ? allQueued.filter((q) => !going.has(`${q.animeId}-${q.epKey}-${q.infoHash?.toLowerCase() ?? ''}`))
    : allQueued
  const entries = new Map(queued.map((q) => [`${q.animeId}-${q.epKey}`, q]))
  const rows = all.filter((d) => !hidden?.has(rowKey(d)))
  const paired = rows.map((d) => {
    const q = d.episodes.map((e) => entries.get(`${d.animeId}-${e}`)).find(Boolean)
    return q ? { ...d, queued: q } : d
  })
  const absorbed = (d: Download) => d.percent < 100 && !!d.paused && d.queued?.state === 'failed'
  const otherRelease = (d: Download, q?: Queued) => !!q?.infoHash && q.infoHash.toLowerCase() !== d.infoHash.toLowerCase()
  const superseded = (d: Download) => d.percent < 100 && d.queued?.state === 'active' && otherRelease(d, d.queued)
  const current = paired.filter((d) => !superseded(d))
  const covered = (ds: EpisodeRow[]) =>
    new Set(
      ds.flatMap((d) =>
        d.episodes.map((e) => `${d.animeId}-${e}`).filter((key) => d.percent < 100 || !otherRelease(d, entries.get(key))),
      ),
    )
  const started = covered(current.filter((d) => !absorbed(d)))
  const onDisk = covered(paired.filter((d) => d.percent >= 100))
  const unstarted = (q: Queued) => !started.has(`${q.animeId}-${q.epKey}`)
  const loadedAhead = (d: EpisodeRow) => !!d.readiedUntil && !d.queued && d.percent < 100 && !!d.paused
  const loose = (d: EpisodeRow) => !d.animeId && d.episodes.length === 0 && d.percent < 100 && !!d.paused && !loadedAhead(d)
  const held = current.filter((d) => d.percent < 100 && d.paused && !absorbed(d) && !loadedAhead(d) && !loose(d))
  const waitingQueue = queued.filter((q) => (q.state === 'pending' || q.state === 'paused') && unstarted(q))
  const interrupted = held.filter((d) => d.waiting && d.queued?.state === 'active')
  const placed = new Set<EpisodeRow>(interrupted)
  const line: DownloadSections['line'] = interrupted.map((d) => ({ d }))
  const heldBy = new Map<string, EpisodeRow[]>()
  for (const d of held) {
    for (const e of d.episodes) {
      const key = `${d.animeId}-${e}`
      const same = heldBy.get(key)
      if (same) same.push(d)
      else heldBy.set(key, [d])
    }
  }
  for (const q of queued) {
    if (q.state !== 'pending' && q.state !== 'paused') continue
    const d = heldBy.get(`${q.animeId}-${q.epKey}`)?.find((h) => !placed.has(h))
    if (d) {
      placed.add(d)
      line.push({ d, q })
    } else if (unstarted(q)) {
      line.push({ q })
    }
  }
  for (const d of held) if (!placed.has(d)) line.push({ d })
  const stopped = new Map(paired.filter(absorbed).toReversed().map((d) => [d.queued, d]))
  return {
    line,
    active: current.filter((d) => d.percent < 100 && !d.paused),
    held,
    ahead: current.filter(loadedAhead),
    loose: current.filter(loose),
    finished: paired.filter((d) => d.percent >= 100),
    searching: queued.filter((q) => q.state === 'active' && unstarted(q)),
    waitingQueue,
    failed: queued
      .filter((q) => q.state === 'failed')
      .map((q) => {
        const torrent = stopped.get(q)
        return torrent ? { ...q, torrent } : q
      })
      .filter((q) => q.torrent || !onDisk.has(`${q.animeId}-${q.epKey}`)),
  }
}

export function totalSpeed(rows: Download[]): number {
  const seen = new Map<string, number>()
  for (const d of rows) seen.set(d.infoHash, Math.max(seen.get(d.infoHash) ?? 0, d.mbps ?? 0))
  return [...seen.values()].reduce((n, v) => n + v, 0)
}

export function retryNote(q: Queued | undefined, stopped = false, now = Date.now()): string {
  if (!q?.retryAt || q.state !== 'pending') return ''
  if (stopped) return 'tries again once downloads carry on'
  if (q.retryAt <= now) return 'tries again when a download slot frees up'
  return `tries again at ${new Date(q.retryAt).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}`
}

export function savingPlaces(jobs: Job[], status: Map<string, SaveStatus>): Map<string, number> {
  let place = 0
  return new Map(
    jobs.map((j) => {
      const key = savedKey(j.animeId, j.episode)
      const s = status.get(key)
      const counted = !j.paused && !j.failed && (!s || s.phase === 'queued')
      return [key, counted ? ++place : 0]
    }),
  )
}

export const unanswered = (d: EpisodeRow | Download) =>
  d.percent < 100 && !d.paused && !d.checking && !d.warning && !('after' in d && d.after) && !d.mbps && !d.peers

export const NETWORK_SETTING = `/settings?q=${encodeURIComponent('network for torrents')}`

export const waitsForEngine = (d: Download) => !!d.waiting && d.percent < 100 && d.queued?.state !== 'paused'

export function engineWords({ adapter }: EngineWait, paused: boolean): string {
  const [what, then] = adapter
    ? [`Waiting for ${adapter} to connect.`, 'Downloads carry on by themselves.']
    : ['The download engine is starting or not answering.', "Downloads carry on once it's ready."]
  return paused ? what : `${what} ${then}`
}

export function readiedNote(until: number, loaded: number, now = Date.now()): string {
  const when = until <= now ? 'soon' : `at ${new Date(until).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}`
  return `${loaded >= 4 * 1024 * 1024 ? 'starts at once' : 'its start has not loaded yet'} · removed ${when} if not watched`
}

export const wholePercent = (percent: number) => (percent >= 100 ? 100 : Math.min(99, Math.round(percent)))

export function downloadLabel(d: Download): string {
  if (!d.title) return d.name
  return d.episodes.length > 0 ? `${d.title} episode${d.episodes.length > 1 ? 's' : ''} ${d.episode}` : d.title
}

export function downloadProgress(d: EpisodeRow | Download, unit?: SpeedUnit): string {
  const after = 'after' in d ? d.after : undefined
  const waits = waitsForEngine(d)
  const readied = d.queued || waits ? undefined : d.readiedUntil
  return [
    after ? `next in this pack, after episode ${after}` : '',
    `${wholePercent(d.percent)}%`,
    `${bytes(d.bytesOnDisk)} of ${bytes(d.totalBytes)}`,
    !d.paused && d.mbps ? speed(d.mbps, unit) : '',
    !d.paused && d.peers ? `${d.peers} ${d.peers === 1 ? 'peer' : 'peers'}` : '',
    unanswered(d) ? 'no one is sending right now' : '',
    d.paused && !readied ? (waits || d.queued?.state === 'pending' ? 'waiting' : 'paused') : '',
    readied ? readiedNote(readied, d.bytesOnDisk) : '',
    d.checking ? 'checking file' : '',
  ]
    .filter(Boolean)
    .join(' · ')
}

export function downloadsReport(s: DownloadSections, unit?: SpeedUnit, stopped = false): string {
  const waiting = (q: Queued | undefined) => {
    const note = retryNote(q, stopped)
    return note ? ` · ${note}: ${q?.error}` : ''
  }
  const queuedLine = (q: Queued) =>
    `- ${q.title ?? `Anime ${q.animeId}`} episode ${q.episode}` +
    `${q.torrent ? ` · ${wholePercent(q.torrent.percent)}% on disk` : ''}${q.state === 'paused' ? ' · paused' : ''}` +
    (waiting(q) || (q.error ? ` · ${q.error}` : ''))
  const downloadLine = (d: Download) =>
    `- ${downloadLabel(d)} · ${downloadProgress(d, unit)}${d.pinned ? ' · playing' : ''}${d.kept ? ' · kept' : ''}${waiting(d.queued)}` +
    (d.title ? `\n  ${d.name}` : '')
  const section = (name: string, lines: string[]) => (lines.length ? [`${name} (${lines.length})`, ...lines, ''] : [])

  return [
    `Yoru downloads at ${new Date().toLocaleTimeString()}`,
    '',
    ...section('Downloading', [...s.searching.map((q) => `${queuedLine(q)} · ${q.found ? `waiting for people sharing ${q.found}` : 'finding a release'}`), ...s.active.map(downloadLine)]),
    ...section('Waiting', [...s.held.map(downloadLine), ...s.waitingQueue.map(queuedLine)]),
    ...section('Loaded ahead', s.ahead.map(downloadLine)),
    ...section('Failed', s.failed.map(queuedLine)),
    ...section('Half downloads', s.loose.map(downloadLine)),
    ...section('On disk', s.finished.map((d) => `- ${downloadLabel(d)} · ${bytes(d.bytesOnDisk)}${d.kept ? ' · kept' : ''}`)),
  ]
    .join('\n')
    .trim()
}

export async function copyText(text: string, within: HTMLElement = document.body): Promise<boolean> {
  if (navigator.clipboard && window.isSecureContext) {
    const written = await navigator.clipboard.writeText(text).then(
      () => true,
      () => false,
    )
    if (written) return true
  }
  const area = document.createElement('textarea')
  area.value = text
  area.setAttribute('readonly', '')
  area.style.cssText = 'position:fixed;top:0;left:0;opacity:0'
  within.appendChild(area)
  area.select()
  let ok = false
  try {
    ok = document.execCommand('copy')
  } catch {
    ok = false
  }
  area.remove()
  return ok
}
