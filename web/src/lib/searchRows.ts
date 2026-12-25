import type { DiscoverItem, LibraryItem } from './api'
import { formatName } from './cards'

export interface SearchRow {
  id: number
  title: string
  thumb: string | null
  color: string | null
  format: string | null
  year: number | null
  episodes: number | null
  airing: string | null
  listStatus: string | null
}

export function fromDiscover(item: DiscoverItem, listStatus?: string | null): SearchRow {
  const started = Number(item.startDate?.slice(0, 4))
  return {
    id: item.id,
    title: item.title,
    thumb: item.thumb ?? item.cover ?? null,
    color: item.color ?? null,
    format: item.format ?? null,
    year: item.seasonYear ?? (started || null),
    episodes: item.episodes ?? null,
    airing: item.status ?? null,
    listStatus: listStatus ?? item.listStatus ?? null,
  }
}

export function fromLocal(hit: LibraryItem): SearchRow {
  return {
    id: hit.id,
    title: hit.title,
    thumb: hit.cover,
    color: hit.color ?? null,
    format: hit.format ?? null,
    year: hit.seasonYear ?? null,
    episodes: hit.episodes,
    airing: hit.airing ?? null,
    listStatus: hit.status,
  }
}

export function rowFacts(row: SearchRow): { text: string; airing?: boolean }[] {
  const facts: { text: string; airing?: boolean }[] = []
  const format = formatName(row.format)
  if (format) facts.push({ text: format })
  if (row.year) facts.push({ text: String(row.year) })
  if (row.episodes) facts.push({ text: `${row.episodes.toLocaleString()} ${row.episodes === 1 ? 'ep' : 'eps'}` })
  else if (row.airing === 'RELEASING') facts.push({ text: 'Airing', airing: true })
  else if (row.airing === 'NOT_YET_RELEASED') facts.push({ text: 'Upcoming' })
  return facts
}

export function libraryFirst(items: DiscoverItem[], local: LibraryItem[] | undefined, page: number) {
  const byId = new Map(items.map((a) => [a.id, a]))
  const mine: SearchRow[] = []
  const seen = new Set<number>()
  if (page > 1) {
    const placed = new Set((local ?? []).filter((hit) => hit.status).map((hit) => hit.id))
    const others = items.filter((a) => !placed.has(a.id))
    return { mine, rest: (others.length > 0 ? others : items).map((a) => fromDiscover(a)) }
  }
  for (const hit of local ?? []) {
    if (!hit.status || seen.has(hit.id)) continue
    const known = byId.get(hit.id)
    mine.push(known ? fromDiscover(known, hit.status) : fromLocal(hit))
    seen.add(hit.id)
  }
  for (const a of items) {
    if (!a.listStatus || seen.has(a.id)) continue
    mine.push(fromDiscover(a))
    seen.add(a.id)
  }
  const rest = items.filter((a) => !seen.has(a.id)).map((a) => fromDiscover(a))
  return { mine, rest }
}
