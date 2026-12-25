import type { DiscoverItem, LibraryItem } from './api'

export interface CardAnime {
  id: number
  title: string
  cover?: string | null
  coverLarge?: string | null
  color?: string | null
  episodes?: number | null
  aired?: number | null
  format?: string | null
  score?: number | null
  progress?: number
  status?: string | null
  badge?: string
  percent?: number
  myScore?: number
  romaji?: string | null
  english?: string | null
  seasonYear?: number | null
  genres?: string[] | null
  description?: string | null
  airing?: string | null
  banner?: string | null
  malId?: number | null
  nextEpisode?: number | null
  nextAiringAt?: number | null
  startDate?: string | null
  endDate?: string | null
  duration?: number | null
  studios?: { id: number; name: string }[] | null
  alertOn?: boolean | null
}

const FORMATS: Record<string, string> = {
  TV_SHORT: 'TV short',
  MOVIE: 'Movie',
  SPECIAL: 'Special',
  MUSIC: 'Music',
}

export const formatName = (format?: string | null) => format && (FORMATS[format] ?? format.replace(/_/g, ' '))

export function partName(format?: string | null): string {
  if (format === 'MOVIE') return 'film'
  if (!format || format === 'TV' || format === 'TV_SHORT') return 'season'
  return 'part'
}

type Airing = Pick<CardAnime, 'aired' | 'nextEpisode' | 'nextAiringAt'>

export function airedBy(anime: Airing, now: number): number | null {
  if (anime.nextEpisode && anime.nextAiringAt && anime.nextAiringAt <= now) return anime.nextEpisode
  return anime.aired ?? (anime.nextEpisode ? anime.nextEpisode - 1 : null)
}

export function startDay(item: Pick<DiscoverItem, 'startDate' | 'nextEpisode' | 'nextAiringAt'>): string | null {
  if (item.nextEpisode !== 1 || !item.nextAiringAt) return item.startDate ?? null
  const day = new Date(item.nextAiringAt * 1000)
  return [day.getFullYear(), day.getMonth() + 1, day.getDate()].map((n) => String(n).padStart(2, '0')).join('-')
}

export function toCard(item: DiscoverItem | LibraryItem): CardAnime {
  const discover = item as DiscoverItem
  const library = item as LibraryItem
  const fromDiscover = 'onList' in item
  const nextEpisode = (fromDiscover ? discover.nextEpisode : library.nextEpisode) ?? null
  return {
    id: item.id,
    title: item.title,
    cover: item.cover ?? null,
    coverLarge: discover.coverLarge ?? null,
    color: (discover.color ?? library.color) ?? null,
    episodes: item.episodes ?? null,
    aired: nextEpisode ? nextEpisode - 1 : null,
    format: discover.format ?? null,
    score: fromDiscover ? (discover.score ?? null) : null,
    myScore: fromDiscover ? undefined : library.score || undefined,
    progress: item.progress,
    status: fromDiscover ? (discover.listStatus ?? null) : (library.status ?? null),
    romaji: discover.romaji ?? null,
    english: discover.english ?? null,
    seasonYear: discover.seasonYear ?? null,
    genres: discover.Genres ?? null,
    description: discover.description ?? null,
    airing: (fromDiscover ? discover.status : library.airing) ?? null,
    banner: discover.banner ?? null,
    malId: discover.malId ?? null,
    nextEpisode,
    nextAiringAt: (fromDiscover ? discover.nextAiringAt : library.nextAiringAt) ?? null,
    startDate: startDay(discover),
    endDate: discover.endDate ?? null,
    duration: discover.duration ?? null,
    studios: discover.studios ?? null,
    alertOn: discover.alertOn ?? null,
  }
}
