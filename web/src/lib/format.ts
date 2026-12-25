export function clockTime(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds < 0) return '0:00'
  const total = Math.floor(seconds)
  const h = Math.floor(total / 3600)
  const m = Math.floor((total % 3600) / 60)
  const s = total % 60
  const pad = (n: number) => String(n).padStart(2, '0')
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${m}:${pad(s)}`
}

export const sentence = (text: string) => text.replace(/^(?!mpv\b)[a-z]/, (c) => c.toUpperCase())

export function bytes(n: number): string {
  if (!n || !Number.isFinite(n) || n < 1) return '0 B'
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  const i = Math.max(0, Math.min(Math.floor(Math.log(n) / Math.log(1024)), units.length - 1))
  return `${(n / 1024 ** i).toFixed(i === 0 ? 0 : 1)} ${units[i]}`
}

export function waitLabel(hours: string): string {
  return hours === '1' ? '1 hour' : `${hours || '0'} hours`
}

export const WAITS: ReadonlyArray<{ value: string; label: string }> = [
  { value: '0', label: "Don't wait" },
  { value: '1', label: 'Up to 1 hour' },
  { value: '3', label: 'Up to 3 hours' },
  { value: '6', label: 'Up to 6 hours' },
  { value: '12', label: 'Up to 12 hours' },
]

export type SpeedUnit = 'mbps' | 'mbs'

export function speed(mbps: number, unit: SpeedUnit = 'mbps'): string {
  if (unit !== 'mbs') return `${mbps.toFixed(1)} Mbps`
  const perSecond = mbps * 125_000
  const kb = Math.round(perSecond / 1024)
  return kb < 1000 ? `${kb} KB/s` : `${(perSecond / 1024 ** 2).toFixed(1)} MB/s`
}

export function speedLimit(bytesPerSecond: number, unit: SpeedUnit = 'mbps'): string {
  return unit === 'mbs'
    ? `${+(bytesPerSecond / 1024 ** 2).toFixed(1)} MB/s`
    : `${+((bytesPerSecond * 8) / 1_000_000).toFixed(1)} Mbps`
}

const DAY_MS = 86_400_000

export function relativeTime(unix: number, now = Date.now()): string {
  const delta = unix * 1000 - now
  const mins = Math.max(1, Math.round(Math.abs(delta) / 60_000))
  const text =
    mins < 60
      ? `${mins}m`
      : Math.abs(delta) < DAY_MS
        ? `${Math.min(23, Math.round(mins / 60))}h`
        : `${Math.max(1, Math.abs(daysBetween(now, unix * 1000)))}d`
  return delta >= 0 ? `in ${text}` : `${text} ago`
}

export function sinceLabel(unix: number, now = Date.now()): string {
  return now - unix * 1000 < 60_000 ? 'just now' : relativeTime(unix, now)
}

const startOfDay = (ms: number) => new Date(ms).setHours(0, 0, 0, 0)
const daysBetween = (from: number, to: number) => Math.round((startOfDay(to) - startOfDay(from)) / DAY_MS)

export function airDay(unix: number, now = Date.now()): string {
  const days = daysBetween(now, unix * 1000)
  if (days === 0) return 'Today'
  if (days === 1) return 'Tomorrow'
  if (days === -1) return 'Yesterday'
  const date = new Date(unix * 1000)
  return Math.abs(days) < 7
    ? date.toLocaleDateString(undefined, { weekday: 'short' })
    : date.toLocaleDateString(undefined, { month: 'short', day: 'numeric' })
}

export function whenLabel(unix: number, now = Date.now()): string {
  return Math.abs(unix * 1000 - now) < DAY_MS ? relativeTime(unix, now) : airDay(unix, now)
}

export function whenPast(unix: number, now = Date.now()): string {
  return now - unix * 1000 < 60_000 ? 'just now' : whenLabel(unix, now)
}

export function dayAndTime(unix: number, now = Date.now()): string {
  return `${airDay(unix, now)} ${airTime(unix)}`
}

export function starts(date?: string | null): string | null {
  const m = date?.match(/^(\d{4})(?:-(\d{2}))?(?:-(\d{2}))?$/)
  const [year, month, day] = [Number(m?.[1] ?? 0), Number(m?.[2] ?? 0), Number(m?.[3] ?? 0)]
  if (!year) return null
  const over = day ? new Date(year, month - 1, day + 1) : new Date(year, month || 12, 1)
  const word = over.getTime() <= Date.now() ? 'Was due' : 'Starts'
  if (!month) return `${word} ${year}`
  const when = new Date(year, month - 1, day || 1)
  const near = Math.abs(when.getTime() - Date.now()) < 330 * 86_400_000
  return `${word} ${when.toLocaleDateString(undefined, day && near ? { month: 'short', day: 'numeric' } : { month: 'short', year: 'numeric' })}`
}

export function episodeCount(anime: {
  status?: string | null
  episodes?: number | null
  aired?: number | null
}): string | null {
  const { episodes, aired } = anime
  if (anime.status === 'RELEASING' && aired && episodes && aired < episodes) return `${aired}/${episodes} eps`
  if (episodes) return `${episodes} ${episodes === 1 ? 'ep' : 'eps'}`
  if (aired) return `${aired} ${aired === 1 ? 'ep' : 'eps'}`
  return null
}

export function airTime(unix: number): string {
  return new Date(unix * 1000).toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' })
}

export function dayName(date: string, weekday: string, today: string | undefined, short = false): string {
  const from = today ? Math.round((Date.parse(`${date}T00:00Z`) - Date.parse(`${today}T00:00Z`)) / 86_400_000) : NaN
  if (from === 0) return 'Today'
  if (short) return weekday.slice(0, 3)
  return from === -1 ? 'Yesterday' : from === 1 ? 'Tomorrow' : weekday
}

export function personName(name: string): string {
  const parts = name.split(', ')
  return parts.length === 2 && parts[0] && parts[1] ? `${parts[1]} ${parts[0]}` : name
}

export function dayDate(date: string): string {
  return new Date(`${date}T00:00`).toLocaleDateString(undefined, { month: 'short', day: 'numeric' })
}

export function posterSet(cover?: string | null, large?: string | null): string | undefined {
  return cover && large && large !== cover ? `${cover} 1x, ${large} 2x` : undefined
}

export function tint(color?: string | null, alpha = 1): string | undefined {
  if (!color || !/^#[0-9a-f]{6}$/i.test(color)) return undefined
  if (alpha >= 1) return color
  const n = parseInt(color.slice(1), 16)
  return `rgba(${(n >> 16) & 255}, ${(n >> 8) & 255}, ${n & 255}, ${alpha})`
}

export function readableTint(color?: string | null): string | undefined {
  if (!color || !/^#[0-9a-f]{6}$/i.test(color)) return undefined
  const n = parseInt(color.slice(1), 16)
  let [r, g, b] = [(n >> 16) & 255, (n >> 8) & 255, n & 255]
  const luminance = () => (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255
  for (let i = 0; i < 8 && luminance() < 0.6; i++) {
    r += (255 - r) * 0.25
    g += (255 - g) * 0.25
    b += (255 - b) * 0.25
  }
  return `rgb(${Math.round(r)}, ${Math.round(g)}, ${Math.round(b)})`
}

export function groupByDay<T>(items: T[], at: (item: T) => number, now = Date.now()): Array<[string, T[]]> {
  const today = new Date(now)
  today.setHours(0, 0, 0, 0)
  const groups = new Map<string, T[]>()
  for (const item of items) {
    const day = new Date(at(item) * 1000)
    day.setHours(0, 0, 0, 0)
    const back = Math.round((today.getTime() - day.getTime()) / 86_400_000)
    const label =
      back <= 0
        ? 'Today'
        : back === 1
          ? 'Yesterday'
          : day.toLocaleDateString(undefined, { weekday: 'long', month: 'short', day: 'numeric' })
    groups.set(label, [...(groups.get(label) ?? []), item])
  }
  return [...groups]
}

export function episodeSpan(numbers: number[]): string {
  const sorted = [...new Set(numbers)].toSorted((a, b) => a - b)
  if (sorted.length === 1) return `Episode ${sorted[0]}`
  const runs: string[] = []
  for (let i = 0; i < sorted.length; ) {
    let j = i
    while (j + 1 < sorted.length && sorted[j + 1] === sorted[j] + 1) j++
    runs.push(j > i ? `${sorted[i]}–${sorted[j]}` : String(sorted[i]))
    i = j + 1
  }
  return runs.length > 4 ? `${sorted.length} episodes` : `Episodes ${runs.join(', ')}`
}

export function cx(...parts: Array<string | false | null | undefined>): string {
  return parts.filter(Boolean).join(' ')
}

export function scoreText(score: number): string {
  const tens = score / 10
  return Number.isInteger(tens) ? String(tens) : tens.toFixed(1)
}

const SCORE_WORDS = ['Appalling', 'Horrible', 'Very bad', 'Bad', 'Average', 'Fine', 'Good', 'Very good', 'Great', 'Masterpiece']

export function scoreWord(score: number): string {
  if (score <= 0) return ''
  return SCORE_WORDS[Math.min(9, Math.max(0, Math.floor(score / 10) - 1))]
}

const BIBLIOGRAPHIC: Record<string, string> = {
  ger: 'de', fre: 'fr', dut: 'nl', gre: 'el', chi: 'zh', cze: 'cs',
  ice: 'is', mac: 'mk', mao: 'mi', may: 'ms', per: 'fa', rum: 'ro',
  slo: 'sk', tib: 'bo', wel: 'cy', arm: 'hy', baq: 'eu', bur: 'my', geo: 'ka',
}

export function languageName(code?: string | null): string | undefined {
  const raw = code?.trim().toLowerCase()
  if (!raw || raw === 'und') return undefined

  const tag = BIBLIOGRAPHIC[raw] ?? raw
  try {
    languages ??= new Intl.DisplayNames(['en'], { type: 'language' })
    const name = languages.of(tag)
    if (name && name.toLowerCase() !== tag) return name
  } catch {
  }
  return raw.toUpperCase()
}

let languages: Intl.DisplayNames | undefined

export function youtubeID(url?: string | null): string | undefined {
  if (!url) return undefined
  const m = url.match(/(?:youtu\.be\/|[?&]v=|\/embed\/)([\w-]{6,})/)
  return m?.[1]
}

export const isFilm = (show: { format?: string | null; episodes?: number | null }) =>
  show.format?.toUpperCase() === 'MOVIE' && (show.episodes ?? 1) <= 1

export function playLabel(episode: number | string, started: boolean, film = false): string {
  const verb = started ? 'Resume' : 'Play'
  return film ? verb : `${verb} Ep ${episode}`
}

export function motion(): ScrollBehavior {
  return typeof window !== 'undefined' && window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth'
}
