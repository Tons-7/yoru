import { bytes, speed, type SpeedUnit } from './format'
import type { Download, Queued } from './queries'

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
  fileIndex: number
  size: number
  done: number
  complete: boolean
  kept: boolean
  pinned: boolean
  paused: boolean
}

export interface EpisodeRow extends Download {
  key: string
  bitDepth?: number
  files?: number
  part?: DownloadPart
  whole?: Download
  after?: string
}

export interface DownloadSections {
  active: EpisodeRow[]
  held: EpisodeRow[]
  ahead: EpisodeRow[]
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
  else if (done > seen.done) partGrew.set(key, { done, at: now })
  return now - (partGrew.get(key)?.at ?? 0) < STILL_MS
}

function byEpisode(items: Download[]): EpisodeRow[] {
  const now = Date.now()
  return items.flatMap((d): EpisodeRow[] => {
    const parts = (d as Download & { parts?: DownloadPart[] }).parts ?? []
    const own = (p?: DownloadPart) =>
      p?.animeId ? { animeId: p.animeId, title: p.title ?? d.title, cover: p.cover ?? d.cover } : {}
    const pack = parts.length > 1 || (parts.length === 1 && ((d as EpisodeRow).files ?? 0) > 1)
    if (!pack) return [{ ...d, ...own(parts[0]), key: d.infoHash }]
    const going = parts.filter((p) => !p.complete && !p.paused).sort((a, b) => a.fileIndex - b.fileIndex)
    return parts.map((p) => {
      const key = `${d.infoHash}:${p.fileIndex}`
      const waiting = !d.paused && !p.complete && !p.paused && !receiving(key, p.done, now)
      const ahead = waiting ? going.findLast((g) => g.fileIndex < p.fileIndex) : undefined
      return {
        ...d,
        ...own(p),
        key,
        episodes: [p.epKey],
        episode: p.epKey,
        totalBytes: p.size,
        bytesOnDisk: p.done,
        percent: p.complete ? 100 : p.size > 0 ? Math.min(99.9, (p.done / p.size) * 100) : 0,
        kept: p.kept,
        pinned: p.pinned,
        paused: !!d.paused || p.paused,
        part: p,
        whole: d,
        ...(ahead && { after: ahead.epKey, mbps: 0, peers: 0 }),
      }
    })
  })
}

export const rowKey = (d: EpisodeRow) => `pc:${d.key}`

export function sortDownloads(items: Download[], allQueued: Queued[], hidden?: ReadonlySet<string>): DownloadSections {
  const all = byEpisode(items)
  const going = new Set(
    all.filter((d) => hidden?.has(rowKey(d))).flatMap((d) => d.episodes.map((e) => `${d.animeId}-${e}`)),
  )
  const queued = going.size ? allQueued.filter((q) => !going.has(`${q.animeId}-${q.epKey}`)) : allQueued
  const entries = new Map(queued.map((q) => [`${q.animeId}-${q.epKey}`, q]))
  const rows = all.filter((d) => !hidden?.has(rowKey(d)))
  const paired = rows.map((d) => {
    const q = d.episodes.map((e) => entries.get(`${d.animeId}-${e}`)).find(Boolean)
    return q ? { ...d, queued: q } : d
  })
  const absorbed = (d: Download) => d.percent < 100 && !!d.paused && d.queued?.state === 'failed'
  const superseded = (d: Download) =>
    d.percent < 100 &&
    d.queued?.state === 'active' &&
    !!d.queued.infoHash &&
    d.queued.infoHash.toLowerCase() !== d.infoHash.toLowerCase()
  const current = paired.filter((d) => !superseded(d))
  const started = new Set(current.filter((d) => !absorbed(d)).flatMap((d) => d.episodes.map((e) => `${d.animeId}-${e}`)))
  const unstarted = (q: Queued) => !started.has(`${q.animeId}-${q.epKey}`)
  const loadedAhead = (d: EpisodeRow) => !!d.readiedUntil && !d.queued && d.percent < 100 && !!d.paused
  const held = current.filter((d) => d.percent < 100 && d.paused && !absorbed(d) && !loadedAhead(d))
  const waitingQueue = queued.filter((q) => (q.state === 'pending' || q.state === 'paused') && unstarted(q))
  const placed = new Set<EpisodeRow>()
  const line: DownloadSections['line'] = []
  for (const q of queued) {
    if (q.state !== 'pending' && q.state !== 'paused') continue
    const d = held.find((h) => !placed.has(h) && h.animeId === q.animeId && h.episodes.includes(q.epKey))
    if (d) {
      placed.add(d)
      line.push({ d, q })
    } else if (waitingQueue.includes(q)) {
      line.push({ q })
    }
  }
  for (const d of held) if (!placed.has(d)) line.push({ d })
  return {
    line,
    active: current.filter((d) => d.percent < 100 && !d.paused),
    held,
    ahead: current.filter(loadedAhead),
    finished: paired.filter((d) => d.percent >= 100),
    searching: queued.filter((q) => q.state === 'active' && unstarted(q)),
    waitingQueue,
    failed: queued
      .filter((q) => q.state === 'failed')
      .map((q) => {
        const torrent = paired.find((d) => absorbed(d) && d.queued === q)
        return torrent ? { ...q, torrent } : q
      }),
  }
}

export function totalSpeed(rows: Download[]): number {
  const seen = new Map<string, number>()
  for (const d of rows) seen.set(d.infoHash, Math.max(seen.get(d.infoHash) ?? 0, d.mbps ?? 0))
  return [...seen.values()].reduce((n, v) => n + v, 0)
}

export function retryNote(q: Queued | undefined, now = Date.now()): string {
  if (!q?.retryAt || q.state !== 'pending') return ''
  if (q.retryAt <= now) return 'tries again when a download slot frees up'
  return `tries again at ${new Date(q.retryAt).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}`
}

export function readiedNote(until: number): string {
  return `starts at once · removed at ${new Date(until).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })} if not watched`
}

export function downloadLabel(d: Download): string {
  if (!d.title) return d.name
  return d.episodes.length > 0 ? `${d.title} episode${d.episodes.length > 1 ? 's' : ''} ${d.episode}` : d.title
}

export function downloadProgress(d: EpisodeRow | Download, unit?: SpeedUnit): string {
  const after = 'after' in d ? d.after : undefined
  return [
    after ? `next in this pack, after episode ${after}` : '',
    `${Math.round(d.percent)}%`,
    `${bytes(d.bytesOnDisk)} of ${bytes(d.totalBytes)}`,
    !d.paused && d.mbps ? speed(d.mbps, unit) : '',
    !d.paused && d.peers ? `${d.peers} ${d.peers === 1 ? 'peer' : 'peers'}` : '',
    d.paused && !d.readiedUntil ? 'paused' : '',
    d.readiedUntil ? readiedNote(d.readiedUntil) : '',
    d.checking ? 'checking file' : '',
  ]
    .filter(Boolean)
    .join(' · ')
}

export function downloadsReport(s: DownloadSections, unit?: SpeedUnit): string {
  const waiting = (q: Queued | undefined) => {
    const note = retryNote(q)
    return note ? ` · ${note}: ${q?.error}` : ''
  }
  const queuedLine = (q: Queued) =>
    `- ${q.title ?? `Anime ${q.animeId}`} episode ${q.episode}` +
    `${q.torrent ? ` · ${Math.round(q.torrent.percent)}% on disk` : ''}${q.error ? ` · ${q.error}` : ''}${waiting(q)}`
  const downloadLine = (d: Download) =>
    `- ${downloadLabel(d)} · ${downloadProgress(d, unit)}${d.pinned ? ' · playing' : ''}${d.kept ? ' · kept' : ''}${waiting(d.queued)}` +
    (d.title ? `\n  ${d.name}` : '')
  const section = (name: string, lines: string[]) => (lines.length ? [`${name} (${lines.length})`, ...lines, ''] : [])

  return [
    `Yoru downloads at ${new Date().toLocaleTimeString()}`,
    '',
    ...section('Downloading', [...s.searching.map((q) => `${queuedLine(q)} · finding a release`), ...s.active.map(downloadLine)]),
    ...section('Waiting', [...s.held.map(downloadLine), ...s.waitingQueue.map(queuedLine)]),
    ...section('Loaded ahead', s.ahead.map(downloadLine)),
    ...section('Failed', s.failed.map(queuedLine)),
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
