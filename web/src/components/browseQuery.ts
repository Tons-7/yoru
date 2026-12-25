import { useEffect } from 'react'
import { keepPreviousData, useQuery, useQueryClient } from '@tanstack/react-query'
import { api, ApiError, query, type DiscoverItem } from '../lib/api'
import { formatName } from '../lib/cards'
import { useDebounced } from '../lib/hooks'

export const PER_PAGE = 42

const MOST_LISTED = 5000

export const JAPANESE_ORDER = 'This list is too long to sort by English names, so it uses the Japanese ones. Add a filter to make it shorter.'

export const FILTER_KEYS = ['genres', 'tags', 'formats', 'statuses', 'studio', 'studioName', 'year', 'season']

const FORMATS = ['TV', 'TV_SHORT', 'MOVIE', 'SPECIAL', 'OVA', 'ONA', 'MUSIC']

export const FORMAT_LABELS: Record<string, string> = Object.fromEntries(FORMATS.map((f) => [f, formatName(f) || f]))

export const STATUS_LABELS: Record<string, string> = {
  RELEASING: 'Airing',
  NOT_YET_RELEASED: 'Upcoming',
  HIATUS: 'On hiatus',
}

export function choiceLabel(value: string, labels?: Record<string, string>) {
  return labels?.[value] ?? value.replace(/_/g, ' ').toLowerCase().replace(/^\w/, (c) => c.toUpperCase())
}

export interface FilterVocabulary {
  genres: string[]
  tags?: { name: string; category: string; isAdult: boolean }[]
  formats: string[]
  statuses: string[]
  seasons: string[]
  sorts: string[]
  years: number[]
}

const POPULAR_TAGS = [
  'Isekai',
  'Yuri',
  "Boys' Love",
  'Iyashikei',
  'Shounen',
  'Seinen',
  'Shoujo',
  'Josei',
  'School',
  'Reincarnation',
  'Super Power',
  'Time Manipulation',
  'Military',
  'Historical',
  'Female Protagonist',
  'Female Harem',
  'Male Harem',
  'Cute Girls Doing Cute Things',
  'Tragedy',
  'Survival',
  'Revenge',
  'Detective',
  'Martial Arts',
  'Video Games',
]

const choicesFor = new WeakMap<FilterVocabulary, ReturnType<typeof buildTagChoices>>()

export function tagChoices(vocab?: FilterVocabulary) {
  if (!vocab) return buildTagChoices(undefined)
  let made = choicesFor.get(vocab)
  if (!made) {
    made = buildTagChoices(vocab)
    choicesFor.set(vocab, made)
  }
  return made
}

function buildTagChoices(vocab?: FilterVocabulary) {
  const all = (vocab?.tags ?? [])
    .filter((t) => !t.isAdult)
    .map((t) => t.name)
    .toSorted((a, b) => a.localeCompare(b))
  return { all, popular: POPULAR_TAGS.filter((t) => all.includes(t)), labels: Object.fromEntries(all.map((t) => [t, t])) }
}

export function csv(value?: string): string[] {
  return value ? value.split(',').filter(Boolean) : []
}

interface BrowseCount {
  count: number
  capped: boolean
}

export function useBrowse(params: Record<string, string>, enabled = true, keep = false) {
  const page = Number(params.page ?? 1)
  const unpaged = Object.fromEntries(Object.entries(params).filter(([k]) => k !== 'page' && k !== 'sort'))

  const results = useQuery({
    queryKey: ['browse', params],
    queryFn: ({ signal }) =>
      api.get<{ items: DiscoverItem[]; total?: number; hasMore: boolean; japaneseOrder?: boolean }>(
        `/api/browse${query({ ...params, perPage: PER_PAGE })}`,
        signal,
      ),
    enabled,
    gcTime: 60 * 60_000,
    placeholderData: keep ? keepPreviousData : undefined,
  })

  const fresh = results.isPlaceholderData ? undefined : results.data
  const before = (page - 1) * PER_PAGE
  const pastEnd = !!fresh && page > 1 && fresh.items.length === 0
  const exact = fresh && !fresh.hasMore && !pastEnd && !params.studio ? before + fresh.items.length : undefined
  const outdated = (told: BrowseCount) =>
    !told.capped && (fresh?.hasMore ? told.count <= page * PER_PAGE : pastEnd && told.count > before)

  const unpagedKey = JSON.stringify(unpaged)
  const settled = useDebounced(unpagedKey, 800) === unpagedKey
  const counted = useQuery({
    queryKey: ['browse-count', unpaged],
    queryFn: ({ signal }) =>
      api.get<BrowseCount>(
        `/api/browse/count${query({ ...unpaged, page: fresh?.hasMore ? page : undefined, perPage: PER_PAGE })}`,
        signal,
      ),
    enabled: enabled && settled && (!!fresh?.hasMore || pastEnd) && !params.studio,
    staleTime: (q) => (q.state.data && outdated(q.state.data) ? 0 : 30 * 60_000),
    retry: (n, err) => err instanceof ApiError && err.status === 503 && n < 48,
    retryDelay: 5000,
  })

  const queryClient = useQueryClient()
  const shownAt = results.dataUpdatedAt
  useEffect(() => {
    if (exact === undefined) return
    const key = ['browse-count', JSON.parse(unpagedKey)]
    const kept = queryClient.getQueryState<BrowseCount>(key)
    if (kept?.data && kept.data.count !== exact && kept.dataUpdatedAt < shownAt)
      queryClient.setQueryData<BrowseCount>(key, { count: exact, capped: false })
  }, [exact, shownAt, unpagedKey, queryClient])

  const told = counted.data && !outdated(counted.data) ? counted.data : undefined
  const count = params.studio ? fresh?.total || undefined : (exact ?? told?.count)
  const lastPage = pastEnd
    ? undefined
    : fresh && !fresh.hasMore
      ? page
      : count === undefined
        ? undefined
        : Math.max(page, Math.ceil(count / PER_PAGE))

  return { results, page, count, capped: !!told?.capped || (count ?? 0) >= MOST_LISTED, lastPage }
}
