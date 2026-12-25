import { useState } from 'react'
import { useMutation, useQuery, useQueryClient, type QueryClient } from '@tanstack/react-query'
import { api, LIST_STATUSES, query, statusLabel, type LibraryItem, type ListStatus, type Page } from './api'
import { useMediaQuery } from './hooks'
import { libraryProgress, type LibraryProgress } from './libraryText'
import { libraryHeld, LIST_STATE_KEYS, refreshListState, rememberAlert, useNow, type LibraryCounts, type ListChange } from './queries'
import { readKey, writeKey } from './storage'
import { toast } from './toast'
import { hiddenKey, removeWithUndo } from './undo'

export function useProgress(item: LibraryItem): LibraryProgress {
  const now = useNow(60_000) / 1000
  return libraryProgress(item, now)
}

export const STATUS_ORDER: ListStatus[] = LIST_STATUSES.map((s) => s.value)

export const SORTS = [
  { value: 'watched', label: 'Last watched' },
  { value: 'new', label: 'New episodes first' },
  { value: 'added', label: 'Date added' },
  { value: 'title', label: 'Title A to Z' },
  { value: 'score', label: 'Your score' },
  { value: 'airing', label: 'Airing next' },
] as const

export const DEFAULT_SORT = 'watched'

const OTHER_SORTS: Record<string, string> = { progress: 'Progress', status: 'Status', updated: 'Recently updated' }

export function sortLabel(sort: string): string {
  return SORTS.find((s) => s.value === sort)?.label ?? OTHER_SORTS[sort] ?? 'Last watched'
}

export type Counts = LibraryCounts & { favouriteStatuses?: Record<string, number> }

export function countFor(counts: Counts | undefined, status: string, fav: boolean): number | undefined {
  if (!counts) return undefined
  if (fav) return status ? (counts.favouriteStatuses?.[status] ?? 0) : counts.favourites
  return status ? (counts.statuses[status] ?? 0) : counts.total
}

export type Layout = 'grid' | 'list'
const LAYOUT_KEY = 'yoru.library.layout'

export function useLayout(): [Layout, (layout: Layout) => void] {
  const [layout, setLayout] = useState<Layout>(() => (readKey(LAYOUT_KEY) === 'list' ? 'list' : 'grid'))
  const choose = (next: Layout) => {
    setLayout(next)
    writeKey(LAYOUT_KEY, next)
  }
  return [layout, choose]
}

export function useGridColumns(): number {
  const sm = useMediaQuery('(min-width: 40rem)')
  const md = useMediaQuery('(min-width: 48rem)')
  const lg = useMediaQuery('(min-width: 64rem)')
  const xl = useMediaQuery('(min-width: 80rem)')
  const xxl = useMediaQuery('(min-width: 1800px)')
  const huge = useMediaQuery('(min-width: 2200px)')
  return huge ? 10 : xxl ? 8 : xl ? 7 : lg ? 6 : md ? 5 : sm ? 4 : 3
}

export interface ListFilter {
  status: string
  q: string
  sort: string
  fav: boolean
  more?: MoreFilters
}

export interface MoreFilters {
  format: string
  season: string
  year: string
  genre: string
  airing: boolean
  disk: boolean
}

export const NO_MORE_FILTERS: MoreFilters = { format: '', season: '', year: '', genre: '', airing: false, disk: false }

export const moreFilterCount = (m: MoreFilters) =>
  [m.format, m.season, m.year, m.genre, m.airing, m.disk].filter(Boolean).length

export const moreFiltersOn = (m: MoreFilters) => moreFilterCount(m) > 0

export function useLibraryItems(f: ListFilter, page: number, perPage: number, enabled = true) {
  const m = f.more ?? NO_MORE_FILTERS
  return useQuery({
    enabled,
    queryKey: ['library', 'view', f.status, f.q, f.sort, f.fav, m, page, perPage],
    queryFn: ({ signal }) =>
      api.get<Page<LibraryItem>>(
        `/api/library${query({
          status: f.status,
          q: f.q,
          sort: f.sort,
          fav: f.fav ? 1 : undefined,
          format: m.format || undefined,
          season: m.season || undefined,
          year: m.year || undefined,
          genre: m.genre || undefined,
          airing: m.airing ? 1 : undefined,
          disk: m.disk ? 1 : undefined,
          page,
          perPage,
        })}`,
        signal,
      ),
    gcTime: 60 * 60_000,
    refetchInterval: 5 * 60_000,
    refetchOnWindowFocus: () => !libraryHeld(),
  })
}

export { hiddenKey }

type PageData = Page<LibraryItem>

export function patchFirst(qc: QueryClient, id: number, patch: Partial<LibraryItem>) {
  void qc.cancelQueries({ queryKey: ['library', 'view'], predicate: (q) => q.state.data !== undefined })
  patchItem(qc, id, patch)
}

export function patchItem(qc: QueryClient, id: number, patch: Partial<LibraryItem>) {
  qc.setQueriesData<PageData>({ queryKey: ['library'] }, (old) =>
    old && Array.isArray(old.items)
      ? { ...old, items: old.items.map((it) => (it.id === id ? { ...it, ...patch } : it)) }
      : old,
  )
}

const ELSEWHERE = LIST_STATE_KEYS.filter((key) => key !== 'library')

export function refreshElsewhere(qc: QueryClient) {
  for (const key of ELSEWHERE) void qc.invalidateQueries({ queryKey: [key] })
}

export function progressPatch(item: LibraryItem, target: number): Partial<LibraryItem> {
  const total = item.episodes ?? 0
  if (target > item.progress) {
    const status =
      total > 0 && target >= total && item.status !== 'COMPLETED'
        ? 'COMPLETED'
        : item.status === 'COMPLETED' || item.status === 'REPEATING'
          ? item.status
          : 'CURRENT'
    return { progress: target, status }
  }
  return { progress: target, status: item.status === 'COMPLETED' ? 'CURRENT' : item.status }
}

export function sendProgress(animeId: number, from: number, to: number) {
  if (to > from) return api.post('/api/watched', { animeId, episode: to, watched: true })
  if (to < from) return api.post('/api/watched', { animeId, episode: to + 1, watched: false })
  return Promise.resolve()
}

interface Marked {
  undo: { progress: number }
}

const sendMark = (animeId: number, episode: number) =>
  api.post<Marked>('/api/watched', { animeId, episode, watched: true, undoable: true })

const undoMark = (qc: QueryClient, v: { animeId: number; episode: number; title: string }, undo: Marked['undo'], what: string) =>
  void api.post('/api/watched', { animeId: v.animeId, episode: v.episode, undo }).then(
    () => refreshListState(qc),
    (e: Error) => {
      refreshListState(qc)
      toast(`Couldn't undo ${what} of ${v.title}: ${e.message}`)
    },
  )

export function useMarkWatched() {
  const qc = useQueryClient()
  return useMutation({
    meta: { inline: true },
    mutationFn: (v: { animeId: number; episode: number; title: string }) => sendMark(v.animeId, v.episode),
    onSuccess: ({ undo }, v) => {
      refreshListState(qc)
      const from = undo.progress + 1
      const what = from < v.episode ? `episodes ${from} to ${v.episode}` : `episode ${v.episode}`
      toast(`Marked ${what} of ${v.title} watched`, 'info', { label: 'Undo', run: () => undoMark(qc, v, undo, what) })
    },
    onError: (e: Error, v) => {
      refreshListState(qc)
      toast(`Couldn't mark episode ${v.episode} of ${v.title} watched: ${e.message}`)
    },
  })
}

let adding = 0

export function usePlusOne() {
  const qc = useQueryClient()
  const patch = (id: number, to: Partial<LibraryItem>) => patchFirst(qc, id, to)
  const settle = () => {
    adding--
    if (adding === 0) refreshListState(qc)
  }
  const plusOne = (item: LibraryItem) => {
    const episode = item.progress + 1
    const before: Partial<LibraryItem> = { progress: item.progress, status: item.status }
    adding++
    patch(item.id, progressPatch(item, episode))
    sendMark(item.id, episode).then(
      ({ undo }) => {
        settle()
        toast(`Episode ${episode} of ${item.title} watched`, 'info', {
          label: 'Undo',
          run: () => {
            patch(item.id, before)
            undoMark(qc, { animeId: item.id, episode, title: item.title }, undo, `episode ${episode}`)
          },
        })
      },
      (e: Error) => {
        patch(item.id, before)
        settle()
        toast(`Couldn't mark episode ${episode} of ${item.title} watched: ${e.message}`, 'error', {
          label: 'Try again',
          run: () => plusOne(item),
        })
      },
    )
  }
  return plusOne
}

export function useRemoveFromLibrary() {
  const qc = useQueryClient()
  return (item: LibraryItem) => {
    const listed = !!item.status
    removeWithUndo({
      keys: [hiddenKey(item.id)],
      message: !listed
        ? `Removed ${item.title} from favourites`
        : item.favourite
          ? `Removed ${item.title} from your list. It's still a favourite.`
          : `Removed ${item.title} from your list`,
      failed: listed ? `Couldn't remove ${item.title}` : `Couldn't take ${item.title} out of favourites`,
      run: () =>
        (listed
          ? api.del<ListChange>(`/api/status/${item.id}`).then((res) => rememberAlert(qc, item.id, res?.notify))
          : api.post('/api/bookmarks', { animeId: item.id, favourite: false })
        ).then(() => {
          refreshElsewhere(qc)
          return qc.invalidateQueries({ queryKey: ['library'] })
        }),
    })
  }
}

export function statusWord(status?: string | null): string {
  return statusLabel(status) || 'Not in a list'
}
