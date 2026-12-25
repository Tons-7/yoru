import { useCallback, useEffect, useState } from 'react'
import {
  keepPreviousData,
  queryOptions,
  useMutation,
  useQuery,
  useQueryClient,
  type QueryClient,
  type QueryKey,
  type UseQueryOptions,
} from '@tanstack/react-query'
import {
  api,
  query,
  type DiscoverItem,
  type Episode,
  type FollowState,
  type LibraryItem,
  type ListStatus,
  type Page,
  type ScheduleDay,
  type ScheduleItem,
  type Tracker,
  type UpNextItem,
} from './api'
import { dayAndTime, type SpeedUnit } from './format'
import { desktopNotifyWanted } from './notifications'
import { freshenTitles } from './offline'
import { currentSeason } from './season'
import { toast } from './toast'
import { cancelRemoval, hiddenKey, useHiddenKeys } from './undo'

const tzOffset = () => -new Date().getTimezoneOffset()

const tzName = () => {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone ?? ''
  } catch {
    return ''
  }
}

export function useHome(enabled = true) {
  return useQuery({
    queryKey: ['continue'],
    queryFn: () => api.get<Page<LibraryItem>>('/api/continue?perPage=20'),
    refetchInterval: 2 * 60_000,
    enabled,
  })
}

export function useHalfWatched(animeId: number, episode?: number): boolean {
  const { data } = useHome(!!episode)
  const at = data?.items.find((item) => item.id === animeId)?.resume
  return !!at && at.episode === episode && at.position > 0 && !at.watched
}

export function useNotInterested() {
  const qc = useQueryClient()
  const set = (animeId: number, hidden: boolean) => api.post('/api/bookmarks', { animeId, hidden })
  const refresh = () => {
    void qc.invalidateQueries({ queryKey: ['home'] })
    void qc.invalidateQueries({ queryKey: ['hidden'] })
  }
  return (animeId: number, title: string) => {
    const before = qc.getQueriesData<{ items: DiscoverItem[] }>({ queryKey: ['home'] })
    qc.setQueriesData<{ items: DiscoverItem[] }>({ queryKey: ['home'] }, (old) =>
      old && Array.isArray(old.items) ? { ...old, items: old.items.filter((i) => i.id !== animeId) } : old,
    )
    set(animeId, true).then(
      () => {
        refresh()
        toast(`${title} is hidden from For you and Sequels`, 'info', {
          label: 'Undo',
          run: () => void set(animeId, false).then(refresh, () => toast(`Couldn't bring back ${title}`, 'error')),
        })
      },
      (e: Error) => {
        for (const [key, data] of before) qc.setQueryData(key, data)
        refresh()
        toast(`Couldn't hide ${title}: ${e.message}`, 'error')
      },
    )
  }
}

export function useHiddenShows() {
  return useQuery({
    queryKey: ['hidden'],
    queryFn: () => api.get<{ items: { animeId: number; title: string; cover?: string }[] }>('/api/hidden'),
  })
}

export function useHomePicks(kind: 'sequels' | 'for-you', enabled = true) {
  return useQuery({
    queryKey: ['home', kind],
    queryFn: () => api.get<{ items: DiscoverItem[] }>(`/api/home/${kind}`),
    staleTime: 30 * 60_000,
    enabled,
  })
}

export const discoverQuery = (sort: string, perPage = 24) => ({
  queryKey: ['discover', sort, perPage, ...(['season', 'upcoming'].includes(sort) ? [currentSeason().season] : [])],
  queryFn: () => api.get<{ items: DiscoverItem[] }>(`/api/discover${query({ sort, perPage })}`),
  staleTime: 10 * 60_000,
})

export function useDiscover(sort: string, perPage = 24, keep = false, enabled = true) {
  return useQuery({ ...discoverQuery(sort, perPage), enabled, placeholderData: keep ? keepPreviousData : undefined })
}

let alertSwitchedAt = 0

export function useSetNotify(animeId: number) {
  const qc = useQueryClient()
  type Week = { days: ScheduleDay[]; items: ScheduleItem[] }
  const mark = (on: boolean) => (item: ScheduleItem) => (item.animeId === animeId ? { ...item, alerts: on } : item)
  return useMutation({
    meta: { inline: true },
    mutationFn: (on: boolean) => api.post<FollowState>(`/api/anime/${animeId}/notify`, { on }),
    onMutate: async (on) => {
      await qc.cancelQueries({ queryKey: ['schedule'] })
      const before = qc.getQueriesData<Week>({ queryKey: ['schedule'] })
      qc.setQueriesData<Week>({ queryKey: ['schedule'] }, (old) =>
        old && { ...old, items: old.items.map(mark(on)), days: old.days.map((d) => ({ ...d, items: d.items.map(mark(on)) })) },
      )
      return { before }
    },
    onError: (_error, _on, context) => {
      for (const [key, data] of context?.before ?? []) qc.setQueryData(key, data)
    },
    onSuccess: (state) => {
      alertSwitchedAt = Date.now()
      rememberAlert(qc, animeId, state)
      void qc.invalidateQueries({ queryKey: ['alert-shows'], refetchType: 'none' })
      void qc.invalidateQueries({ queryKey: ['franchise'] })
    },
    onSettled: () => void qc.invalidateQueries({ queryKey: ['schedule'] }),
  })
}

export function useSchedule(days = 7, mine = false, back = 0, enabled = true) {
  return useQuery({
    enabled,
    queryKey: ['schedule', days, mine, back, tzName(), tzOffset()],
    queryFn: () =>
      api.get<{ days: ScheduleDay[]; items: ScheduleItem[]; partial?: boolean }>(
        `/api/schedule${query({
          tz: tzOffset(),
          zone: tzName() || undefined,
          days: days + back,
          mine: mine || undefined,
          start: back ? Math.floor(Date.now() / 1000) - back * 86_400 : undefined,
        })}`,
      ),
    staleTime: 5 * 60_000,
    refetchInterval: () => Math.min(5 * 60_000, new Date().setHours(24, 0, 2, 0) - Date.now()),
    placeholderData: keepPreviousData,
  })
}

export function useNow(every = 30_000) {
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    const tick = () => setNow(Date.now())
    const back = () => document.visibilityState === 'visible' && tick()
    const id = window.setInterval(tick, every)
    document.addEventListener('visibilitychange', back)
    window.addEventListener('pageshow', tick)
    window.addEventListener('focus', tick)
    return () => {
      window.clearInterval(id)
      document.removeEventListener('visibilitychange', back)
      window.removeEventListener('pageshow', tick)
      window.removeEventListener('focus', tick)
    }
  }, [every])
  return now
}

export function useAired(hours = 48) {
  const now = useNow(60_000)
  const since = now / 1000 - hours * 3600
  return useQuery({
    queryKey: ['aired', hours],
    placeholderData: keepPreviousData,
    queryFn: () => {
      const at = Date.now() / 1000
      const start = new Date((at - hours * 3600) * 1000).setHours(0, 0, 0, 0) / 1000
      return api.get<{ items: ScheduleItem[]; partial?: boolean }>(
        `/api/schedule${query({ start, days: Math.min(28, Math.floor((at - start) / 86_400) + 1) })}`,
      )
    },
    select: (data) => ({ items: data.items.filter((item) => item.airingAt >= since), partial: data.partial }),
    staleTime: 5 * 60_000,
    refetchInterval: (q) => (q.state.data?.partial ? 60_000 : 5 * 60_000),
  })
}

export interface Season {
  id: number
  ordinal: number
  title?: string
  romaji: string
  english?: string | null
  cover?: string | null
  episodes?: number | null
  year?: number | null
  format?: string | null
  status?: string | null
  listStatus?: string | null
  progress: number
  onList: boolean
  alerts?: boolean
}

export interface RelatedEntry extends Season {
  kind: string
}

export function useFranchise(animeId?: number) {
  return useQuery({
    enabled: !!animeId,
    queryKey: ['franchise', animeId],
    queryFn: () =>
      api.get<{ rootId: number; seasons: Season[]; related: RelatedEntry[]; incomplete?: boolean }>(
        `/api/franchise?id=${animeId}`,
      ),
    staleTime: (q) => (q.state.data?.incomplete ? 60_000 : 30 * 60_000),
    refetchInterval: (q) => (q.state.data?.incomplete && q.state.dataUpdateCount < 2 ? 60_000 : false),
  })
}

export function useSeasonCount(animeId: number) {
  return useQuery({
    enabled: animeId > 0,
    queryKey: ['seasons', animeId],
    queryFn: ({ signal }) => api.get<{ season: number; total: number }>(`/api/seasons?id=${animeId}`, signal),
    staleTime: 30 * 60_000,
    retry: false,
  })
}

export const savedCard = (animeId: number) =>
  queryOptions({
    queryKey: ['saved-card', animeId],
    queryFn: ({ signal }) => api.get<DiscoverItem>(`/api/anime/${animeId}/card`, signal),
    staleTime: 30 * 60_000,
    retry: false,
  })

export interface LibraryCounts {
  total: number
  statuses: Record<string, number>
  favourites: number
}

export function useLibraryCounts() {
  return useQuery({
    queryKey: ['library', 'counts'],
    queryFn: () => api.get<LibraryCounts>('/api/library/counts'),
    staleTime: 30_000,
  })
}

export function useTrackers() {
  return useQuery({
    queryKey: ['trackers'],
    queryFn: () => api.get<{ trackers: Tracker[] }>('/api/trackers'),
    staleTime: 60_000,
    refetchInterval: 5 * 60_000,
  })
}

export function useTrackerNames(): string[] | undefined {
  return useTrackers()
    .data?.trackers.filter((t) => t.connected)
    .map((t) => t.name)
}

export interface Download {
  infoHash: string
  name: string
  title?: string
  cover?: string
  animeId?: number
  episode?: string
  episodes: string[]
  totalBytes: number
  bytesOnDisk: number
  percent: number
  pinned: boolean
  kept: boolean
  readiedUntil?: number
  state: string
  paused?: boolean
  waiting?: boolean
  lead?: number
  checking?: boolean
  mbps?: number
  peers?: number
  warning?: string
  freeBytes?: number
  drive?: string
  group?: string
  resolution?: string
  codec?: string
  queued?: Queued
}

export interface DownloadEpisode {
  number: number
  titleEn?: string
  titleJa?: string
  still?: string
  watched?: boolean
  position?: number
  duration?: number
  spoiler?: boolean
}

export interface DownloadShow {
  stills: boolean
  episodes: Record<string, DownloadEpisode>
}

export function useDownloadEpisodes(listed: string) {
  return useQuery({
    enabled: listed !== '',
    queryKey: ['download-episodes', listed],
    queryFn: () => api.get<{ shows: Record<string, DownloadShow> }>('/api/episodes/downloads'),
    placeholderData: keepPreviousData,
    staleTime: 10_000,
    refetchInterval: 60_000,
  })
}

export interface ReleaseHold {
  animeId: number
  episode: number
  title: string
  cover?: string
  until: number
  wants: string
}

export function useReleaseHolds() {
  return useQuery({
    queryKey: ['release-holds'],
    queryFn: () => api.get<{ items: ReleaseHold[] }>('/api/releases/waiting'),
    staleTime: 0,
    refetchInterval: 60_000,
  })
}

export interface BetterCopy {
  animeId: number
  title: string
  cover?: string
  kept: string
  episodes: string[]
  size: number
  keptSize: number
  infoHash: string
  group: string
  resolution: string
  source?: string
  url?: string
  release: string
}

export function useBetterCopies(animeId?: number) {
  return useQuery({
    queryKey: ['better-copies', animeId ?? 0],
    queryFn: () => api.get<{ items: BetterCopy[] }>(`/api/better-copies${animeId ? `?anime=${animeId}` : ''}`),
    staleTime: 5 * 60_000,
  })
}

export interface DriveRoom {
  bytes?: number
  freeBytes?: number
  totalBytes?: number
  drive?: string
  away?: boolean
}

export function useDriveRoom() {
  return useQuery({
    queryKey: ['cache'],
    queryFn: () => api.get<DriveRoom>('/api/cache'),
    staleTime: 0,
    refetchInterval: 30_000,
  })
}

export interface Queued {
  animeId: number
  epKey: string
  episode: number
  state: string
  error?: string
  title?: string
  cover?: string
  infoHash?: string
  release?: string
  found?: string
  attempts?: number
  retryAt?: number
  torrent?: Download
}

function pollable(queue?: { items: Queued[]; paused?: boolean }): boolean {
  if (!queue || queue.paused) return false
  return queue.items.some(
    (q) => q.state !== 'failed' && q.state !== 'paused' && !(q.retryAt && q.retryAt - Date.now() > 60_000),
  )
}

export function useDownloadQueue() {
  return useQuery({
    queryKey: ['download-queue'],
    queryFn: () =>
      api.get<{
        items: Queued[]
        waiting: Record<string, number>
        paused?: boolean
        watching?: boolean
        short?: { freeBytes: number; drive: string; needBytes: number }
      }>('/api/download/queue'),
    staleTime: 0,
    refetchInterval: (q) => (pollable(q.state.data) ? 5000 : 15_000),
  })
}

export interface EngineWait {
  adapter?: string
}

export interface DownloadList {
  items: Download[]
  count: number
  engine?: EngineWait
}

export function useDownloads<T = DownloadList>(select?: (data: DownloadList) => T) {
  const qc = useQueryClient()
  const result = useQuery({
    select,
    queryKey: ['downloads'],
    queryFn: async () => {
      const before = qc.getQueryData<{ items: Download[] }>(['downloads'])
      const next = await api.get<DownloadList>('/api/downloads')
      if (before && finishedHashes(before.items) !== finishedHashes(next.items)) {
        for (const key of ['episodes', 'download-episodes', 'cache', 'upnext']) void qc.invalidateQueries({ queryKey: [key] })
        refreshLibraryView(qc)
      }
      return next
    },
    staleTime: 0,
    refetchInterval: (q) => {
      const moving = (q.state.data?.items ?? []).some((d) => !d.paused && d.percent < 100)
      const queued = pollable(qc.getQueryData<{ items: Queued[]; paused?: boolean }>(['download-queue']))
      return moving || queued || q.state.data?.engine ? 5000 : 15_000
    },
  })
  return result
}

const finishedHashes = (items: Download[]) =>
  items
    .flatMap((d) => {
      const parts = (d as Download & { parts?: { fileIndex: number; complete: boolean }[] }).parts ?? []
      return [
        ...(d.percent >= 100 ? [d.infoHash] : []),
        ...parts.filter((p) => p.complete).map((p) => `${d.infoHash}:${p.fileIndex}`),
      ]
    })
    .toSorted()
    .join()

const refreshLibraryView = (qc: QueryClient) =>
  void qc.invalidateQueries({ queryKey: ['library', 'view'], refetchType: libraryHeld() ? 'none' : 'active' })

export function refreshDownloads(qc: QueryClient) {
  for (const key of ['downloads', 'download-queue', 'cache', 'episodes', 'upnext', 'better-copies', 'release-holds']) {
    void qc.invalidateQueries({ queryKey: [key] })
  }
  refreshLibraryView(qc)
}

export function useEpisodes(animeId: number | undefined) {
  return useQuery({
    enabled: !!animeId,
    queryKey: ['episodes', animeId],
    queryFn: () =>
      api.get<{ items: Episode[]; count: number; titlesPending?: boolean; airingDue?: boolean; derivePending?: boolean }>(
        `/api/episodes${query({ id: animeId })}`,
      ),
    refetchInterval: (q) => {
      const data = q.state.data
      if (data?.titlesPending || data?.derivePending) return 3000
      if (data?.airingDue) return AIRED_RECHECK
      const items = data?.items ?? []
      const airing = untilNextAiring(items.map((e) => e.airDate), q.state.dataUpdatedAt)
      if (!items.some((e) => e.missing)) return airing
      return airing ? Math.min(airing, MISSING_RECHECK) : MISSING_RECHECK
    },
  })
}

const MISSING_RECHECK = 5 * 60_000

const CLOCK_DRIFT = 3 * 60_000

export const AIRED_RECHECK = 30_000

export function untilAiring(airingAt: number | null | undefined): number | false {
  if (!airingAt) return false
  return Math.min(Math.max(airingAt * 1000 - Date.now() + 15_000, 15_000), 3_600_000)
}

export function untilNextAiring(times: (number | null | undefined)[], fetchedAt: number): number | false {
  const now = Date.now()
  let soonest = Infinity
  for (const at of times) {
    if (!at) continue
    if (at * 1000 > now) soonest = Math.min(soonest, at)
    else if (at * 1000 >= Math.min(fetchedAt, now - CLOCK_DRIFT)) return 15_000
  }
  return Number.isFinite(soonest) ? untilAiring(soonest) : false
}

export function newToYou(items: DiscoverItem[], atLeast = 6): DiscoverItem[] {
  const fresh = items.filter((i) => !i.onList)
  if (fresh.length >= atLeast) return fresh
  return [...fresh, ...items.filter((i) => i.onList && i.listStatus !== 'COMPLETED' && i.listStatus !== 'DROPPED')]
}

export function useRecommendations(animeId: number | undefined) {
  return useQuery({
    enabled: !!animeId,
    queryKey: ['recommend', animeId],
    queryFn: ({ signal }) =>
      api.get<{ items: DiscoverItem[]; source: string }>(
        `/api/recommend${query({ anime: animeId, limit: 18 })}`,
        signal,
      ),
    staleTime: 60 * 60_000,
  })
}

export interface Theme {
  title: string
  artist?: string
  episodes?: string
}

export interface Credit {
  id?: number
  name: string
  role: string
  image?: string
}

export interface AnimeExtra {
  openings?: Theme[]
  endings?: Theme[]
  staff?: Credit[]
  trailer?: string
  staffMissing?: boolean
}

export function useAnimeExtra(animeId: number) {
  return useQuery({
    enabled: !!animeId,
    queryKey: ['anime-extra', animeId],
    queryFn: () => api.get<AnimeExtra>(`/api/anime/${animeId}/extra`),
    staleTime: (q) => (q.state.data?.staffMissing ? 10 * 60_000 : 12 * 60 * 60_000),
    refetchInterval: (q) => (q.state.data?.staffMissing ? 10 * 60_000 : false),
  })
}

export function useFilters() {
  return useQuery({
    queryKey: ['filters'],
    queryFn: () => api.get<Record<string, unknown>>('/api/filters'),
    staleTime: (query) => (query.state.data?.partial ? 0 : 24 * 60 * 60_000),
    refetchInterval: (query) => (query.state.data?.partial ? 60_000 : false),
  })
}

export interface ValueRange {
  min: number
  max: number
  off?: boolean
}

export function usePrefs(animeId?: number) {
  return useQuery({
    queryKey: ['prefs', animeId ?? 0],
    queryFn: () =>
      api.get<{
        effective: Record<string, string>
        defaults: Record<string, string>
        overrides?: Record<string, string>
        ranges?: Record<string, ValueRange>
      }>(`/api/prefs${query({ anime: animeId })}`),
  })
}

export function useSpeedUnit(): SpeedUnit {
  return usePrefs().data?.effective['display.speed'] === 'mbs' ? 'mbs' : 'mbps'
}

export function usePrefFlag(key: string): [boolean, (on: boolean) => void, boolean] {
  const prefs = usePrefs()
  const setPref = useSetPref()
  const settling = setPref.variables?.key === key && (setPref.isPending || (setPref.isSuccess && prefs.isFetching))
  const on = settling ? setPref.variables?.value === 'true' : prefs.data?.effective[key] === 'true'
  return [on, (next) => setPref.mutate({ key, value: String(next) }), !prefs.isPending]
}

export function useAlertsOff() {
  return usePrefs().data?.effective['notify.enabled'] === 'false'
}

export interface Prefs {
  effective: Record<string, string>
  defaults: Record<string, string>
  overrides?: Record<string, string>
}

export function useSetPref() {
  const qc = useQueryClient()
  return useMutation({
    mutationKey: ['set-pref'],
    scope: { id: 'set-pref' },
    mutationFn: (v: { key: string; value: string; animeId?: number }) =>
      api.post('/api/prefs', v),
    onMutate: async (v) => {
      const queryKey = v.animeId ? ['prefs', v.animeId] : ['prefs']
      await qc.cancelQueries({ queryKey })
      const before = qc.getQueriesData<Prefs>({ queryKey })
      const global = qc.getQueryData<Prefs>(['prefs', 0])?.effective[v.key]
      const written: { key: QueryKey; was: Prefs; now: string }[] = []
      for (const [key, prefs] of before) {
        if (!prefs || (!v.animeId && prefs.overrides?.[v.key] !== undefined)) continue
        const cleared = !!v.animeId && v.value === ''
        const overrides = { ...prefs.overrides }
        if (cleared) delete overrides[v.key]
        else if (v.animeId) overrides[v.key] = v.value
        const now = cleared ? (global ?? prefs.defaults[v.key] ?? '') : v.value
        qc.setQueryData<Prefs>(key, {
          ...prefs,
          effective: { ...prefs.effective, [v.key]: now },
          ...(v.animeId ? { overrides } : {}),
        })
        written.push({ key, was: prefs, now })
      }
      return { written }
    },
    onError: (_e, v, context) => {
      for (const { key, was, now } of context?.written ?? []) {
        qc.setQueryData<Prefs>(key, (old) => {
          if (!old || old.effective[v.key] !== now) return old
          const overrides = { ...old.overrides }
          const own = was.overrides?.[v.key]
          if (own === undefined) delete overrides[v.key]
          else overrides[v.key] = own
          return {
            ...old,
            effective: { ...old.effective, [v.key]: was.effective[v.key] ?? '' },
            ...(v.animeId ? { overrides } : {}),
          }
        })
      }
    },
    onSettled: () => {
      if (qc.isMutating({ mutationKey: ['set-pref'] }) > 1) return
      void qc.invalidateQueries({ queryKey: ['prefs'] })
    },
    onSuccess: (_res, v) => {
      if (v.key === 'display.titles') {
        void qc.invalidateQueries()
        void freshenTitles().catch(() => {})
        return
      }
      if (v.key.startsWith('quality.') || v.key === 'audio.prefer') void qc.invalidateQueries({ queryKey: ['better-copies'] })
      if (v.key === 'home.adult_picks' || v.key === 'notify.enabled') {
        void qc.invalidateQueries({ queryKey: ['schedule'] })
        void qc.invalidateQueries({ queryKey: ['aired'] })
      }
      if (v.key === 'autodownload.enabled') {
        void qc.invalidateQueries({ queryKey: v.animeId ? ['anime', v.animeId] : ['anime'] })
        void qc.invalidateQueries({ queryKey: v.animeId ? ['alert', v.animeId] : ['alert'] })
        for (const key of ['alert-shows', 'schedule']) void qc.invalidateQueries({ queryKey: [key] })
      }
      if (v.key === 'playback.skip_chapters' || v.key === 'skips.share') void qc.invalidateQueries({ queryKey: ['skips'] })
      if (v.key === 'home.adult_picks') {
        for (const key of ['home', 'recommend', 'franchise', 'browse', 'browse-count', 'search']) void qc.invalidateQueries({ queryKey: [key] })
      }
      if (v.key === 'display.spoilers') {
        for (const key of ['episodes', 'download-episodes', 'upnext', 'upnext-after', 'continue']) void qc.invalidateQueries({ queryKey: [key] })
      }
    },
  })
}

export const LIST_STATE_KEYS = [
  'library', 'continue', 'discover', 'browse', 'schedule', 'anime', 'episodes', 'download-episodes', 'franchise',
  'recommend', 'aired', 'search', 'history', 'upnext', 'upnext-after', 'home',
  'person', 'character', 'stats', 'watch-stats', 'alert-shows', 'hidden',
]

const fetchUpNext = () => api.get<{ items: UpNextItem[] }>('/api/upnext')

export function useUpNext(enabled = true) {
  return useQuery({
    queryKey: ['upnext'],
    queryFn: fetchUpNext,
    refetchInterval: 2 * 60_000,
    enabled,
  })
}

export function useUpNextQuiet() {
  return useQuery({ queryKey: ['upnext'], queryFn: fetchUpNext, staleTime: 60_000 })
}

function reorderShows(items: UpNextItem[], animeId: number, to: number): UpNextItem[] {
  const shows = [...new Set(items.map((it) => it.animeId))].filter((id) => id !== animeId)
  shows.splice(Math.min(Math.max(to, 0), shows.length), 0, animeId)
  return shows.flatMap((id) => items.filter((it) => it.animeId === id))
}

export function useUpNextEdit() {
  const qc = useQueryClient()
  const mutationKey = ['upnext-edit']
  const refresh = () => {
    if (qc.isMutating({ mutationKey }) > 1) return
    void qc.invalidateQueries({ queryKey: ['upnext'] })
    void qc.invalidateQueries({ queryKey: ['upnext-after'] })
  }
  const optimistic = async (change: (items: UpNextItem[]) => UpNextItem[]) => {
    await qc.cancelQueries({ queryKey: ['upnext'] })
    const before = qc.getQueryData<{ items: UpNextItem[] }>(['upnext'])
    if (before) qc.setQueryData(['upnext'], { items: change(before.items) })
    return { before }
  }
  const restore = (_e: unknown, _v: unknown, ctx?: { before?: { items: UpNextItem[] } }) => {
    if (qc.isMutating({ mutationKey }) > 1) {
      void qc.invalidateQueries({ queryKey: ['upnext'] })
      return
    }
    if (ctx?.before) qc.setQueryData(['upnext'], ctx.before)
  }
  return {
    add: useMutation({
      mutationKey,
      mutationFn: ({ animeId, episode }: { animeId: number; episode: number; title?: string; cover?: string | null }) =>
        api.post('/api/upnext', { animeId, episode }),
      onMutate: (v) =>
        optimistic((items) => {
          const show =
            items.find((it) => it.animeId === v.animeId) ?? (v.title ? { title: v.title, cover: v.cover ?? undefined } : undefined)
          if (!show || items.some((it) => it.animeId === v.animeId && it.episode === v.episode)) return items
          const added = [...items, { animeId: v.animeId, episode: v.episode, title: show.title, cover: show.cover, position: 0 }]
          const shows = [...new Set(added.map((it) => it.animeId))]
          return shows.flatMap((id) => added.filter((it) => it.animeId === id).toSorted((a, b) => a.episode - b.episode))
        }),
      onError: restore,
      onSettled: refresh,
    }),
    remove: useMutation({
      mutationKey,
      mutationFn: (v: { animeId: number; episode?: number }) =>
        api.del(`/api/upnext/${v.animeId}${v.episode ? query({ episode: v.episode }) : ''}`),
      onMutate: (v) =>
        optimistic((items) => items.filter((it) => it.animeId !== v.animeId || (!!v.episode && it.episode !== v.episode))),
      onError: restore,
      onSettled: refresh,
    }),
    move: useMutation({
      mutationKey,
      scope: { id: 'upnext-move' },
      mutationFn: (v: { animeId: number; to: number }) => api.post('/api/upnext/move', v),
      onMutate: (v) => optimistic((items) => reorderShows(items, v.animeId, v.to)),
      onError: restore,
      onSettled: refresh,
    }),
    fill: useMutation({
      mutationKey,
      mutationFn: () => api.post<{ added: number }>('/api/upnext/fill'),
      onSuccess: (r) => toast(r.added === 0 ? 'Nothing to add' : `Added ${r.added}`, 'info'),
      onSettled: refresh,
    }),
    clear: useMutation({
      mutationKey,
      mutationFn: () => api.del('/api/upnext'),
      onSettled: refresh,
    }),
  }
}

let libraryEditors = 0

export const libraryHeld = () => libraryEditors > 0

export function holdLibrary() {
  libraryEditors++
  return () => {
    libraryEditors--
  }
}

export interface ListChange {
  notify?: FollowState
}

export function rememberAlert(qc: QueryClient, animeId: number, notify?: FollowState) {
  if (!notify) return
  qc.setQueryData<{ notify?: FollowState }>(['anime', animeId], (old) => (old ? { ...old, notify } : old))
  qc.setQueryData(['alert', animeId], notify.on)
}

export function applyFollow(qc: QueryClient, animeId: number, state: FollowState) {
  rememberAlert(qc, animeId, state)
  for (const key of ['alert-shows', 'schedule', 'franchise']) void qc.invalidateQueries({ queryKey: [key] })
}

export function refreshListState(qc: QueryClient, library = true) {
  for (const key of LIST_STATE_KEYS) {
    void qc.invalidateQueries({ queryKey: [key], refetchType: key === 'library' && !library ? 'none' : 'active' })
  }
}

export function useRemoveStatus() {
  const qc = useQueryClient()
  return useMutation({
    meta: { inline: true },
    mutationFn: (animeId: number) => api.del<ListChange>(`/api/status/${animeId}`),
    onSuccess: (res, animeId) => rememberAlert(qc, animeId, res?.notify),
    onSettled: () => refreshListState(qc),
  })
}

export function useSetStatus({ inline = false }: { inline?: boolean } = {}) {
  const qc = useQueryClient()
  return useMutation({
    meta: { inline },
    mutationFn: (v: { animeId: number; status: ListStatus; score?: number }) =>
      api.post<ListChange>('/api/status', v),
    onMutate: (v) => cancelRemoval(hiddenKey(v.animeId)),
    onSuccess: (res, v) => rememberAlert(qc, v.animeId, res?.notify),
    onSettled: () => refreshListState(qc),
  })
}

export interface Notification {
  id: number
  kind: string
  animeId: number
  episode: number
  title: string
  body: string
  createdAt: number
  read: boolean
  payload?: { nowAt?: number; wasAt?: number; updated?: boolean; version?: string; through?: number }
}

export function notificationBody(n: Notification): string {
  const at = n.kind === 'delay' ? n.payload?.nowAt : undefined
  if (typeof at !== 'number') return n.body
  if (at * 1000 > Date.now()) return `Now ${dayAndTime(at)}`
  return `Moved to ${new Date(at * 1000).toLocaleDateString(undefined, { month: 'short', day: 'numeric' })}`
}

interface NotificationFeed {
  items: Notification[]
  unread: number
  last?: number
  checking?: boolean
  releases?: string
  list?: string
  files?: string
  alerts?: string
}

const RELEASE_STATE_KEYS = ['episodes', 'schedule', 'aired', 'upnext', 'upnext-after', 'anime']
const FILE_STATE_KEYS = ['local', 'localFiles', 'episodes', 'anime', 'schedule', 'aired', 'upnext', 'upnext-after']

export function refreshLocalFiles(qc: QueryClient) {
  for (const key of FILE_STATE_KEYS) void qc.invalidateQueries({ queryKey: [key] })
  refreshLibraryView(qc)
}

export const FEED_TOP = 30

const feedTop = (f: NotificationFeed) =>
  `${f.unread} ${f.items
    .slice(0, FEED_TOP)
    .map((n) => (n.read ? `${n.id}r` : n.id))
    .join()}`

export const alertKey = (id: number) => `alert:${id}`

export function useNotifications(limit = FEED_TOP) {
  const qc = useQueryClient()
  const hidden = useHiddenKeys()
  const select = useCallback(
    (feed: NotificationFeed) => {
      const removed = feed.items.filter((n) => hidden.has(alertKey(n.id)))
      return {
        ...feed,
        all: feed.items,
        items: feed.items.filter((n) => !removed.includes(n)),
        unread: Math.max(0, feed.unread - removed.filter((n) => !n.read).length),
      }
    },
    [hidden],
  )
  return useQuery({
    queryKey: ['notifications', limit],
    queryFn: async ({ signal }) => {
      const before = qc.getQueryData<NotificationFeed>(['notifications', limit])
      const feed = await api.get<NotificationFeed>(`/api/notifications${query({ limit })}`, signal)
      signal.throwIfAborted()
      const last = Math.max(0, ...(before?.items ?? []).map((n) => n.id))
      const moved = before ? feed.items.filter((n) => n.kind === 'delay' && n.id > last) : []
      for (const n of moved) {
        for (const key of ['anime', 'episodes']) void qc.invalidateQueries({ queryKey: [key, n.animeId] })
      }
      if (moved.length > 0) void qc.invalidateQueries({ queryKey: ['schedule'] })
      if (before?.releases && feed.releases && before.releases !== feed.releases) {
        for (const key of RELEASE_STATE_KEYS) void qc.invalidateQueries({ queryKey: [key] })
      }
      if (before?.list && feed.list && before.list !== feed.list) {
        refreshListState(qc, !libraryHeld())
        void qc.invalidateQueries({ queryKey: ['alert'] })
        if (libraryHeld()) void qc.invalidateQueries({ queryKey: ['library', 'counts'] })
      }
      if (before?.alerts && feed.alerts && before.alerts !== feed.alerts && Date.now() - alertSwitchedAt > 90_000) {
        for (const key of ['alert-shows', 'anime', 'alert', 'discover', 'browse', 'franchise', 'schedule']) void qc.invalidateQueries({ queryKey: [key] })
      }
      if (before?.files && feed.files && before.files !== feed.files) refreshLocalFiles(qc)
      for (const [key, other] of qc.getQueriesData<NotificationFeed>({ queryKey: ['notifications'] })) {
        if (key[1] !== limit && other && feedTop(other) !== feedTop(feed)) {
          void qc.invalidateQueries({ queryKey: key, exact: true })
        }
      }
      return feed
    },
    staleTime: 10_000,
    refetchInterval: (q) => (q.state.data?.checking ? 3000 : document.visibilityState === 'hidden' ? 60_000 : 30_000),
    refetchIntervalInBackground: desktopNotifyWanted(),
    placeholderData: keepPreviousData,
    select,
  })
}

export interface SetupComponent {
  name: string
  label: string
  purpose: string
  size: string
  required?: boolean
  role?: string
  present: boolean
  version?: string
  latest?: string
  needs?: string
  manual?: string
  system?: boolean
  problem?: string
}

export interface SetupProgress {
  component: string
  stage: 'resolving' | 'downloading' | 'extracting' | 'done' | 'failed'
  version?: string
  bytes: number
  total: number
  error?: string
  unchecked?: boolean
}

export interface GPUVideo {
  upscale: '' | 'nvidia' | 'intel'
  vlc: boolean
  rtx: boolean
  hdr: boolean
  upscaleOff?: boolean
  hdrOff?: boolean
  rtxSecond?: boolean
}

export interface SetupState {
  components: SetupComponent[]
  ready: boolean
  encoder?: string
  encoderResting?: boolean
  toneMapper?: string
  formats?: string[] | null
  indexers: number
  badIndexers?: string[]
  defaultDataDir?: string
  configPath: string
  dataDir: string
  vlc?: string
  vlcUpscale?: boolean
  vlcHDR?: boolean
  gpuVideo?: GPUVideo | null
  strayConfig?: string
  unknownConfig?: string[]
  temporary: boolean
  synced?: boolean
  tlsProblem?: string
  binDir: string
  cacheDir: string
  cacheBudget: number
  libraryPaths: string[]
  libraryFolders?: number
  progress: SetupProgress[]
}

export function useSetup(options?: {
  enabled?: boolean
  refetchInterval?: UseQueryOptions<SetupState>['refetchInterval']
}) {
  return useQuery({
    queryKey: ['setup'],
    queryFn: () => api.get<SetupState>('/api/setup'),
    staleTime: 30_000,
    ...options,
  })
}

export interface AccessState {
  listening: string
  reachable: boolean
  token: string
  urls: string[]
  canSwitch: boolean
  host: boolean
  approval?: boolean
  away?: boolean
  problem?: string
  proxy?: { seen: number; client: string; site: string }
}

export function useAccess(refetchInterval?: number) {
  return useQuery({ queryKey: ['access'], queryFn: () => api.get<AccessState>('/api/access'), refetchInterval })
}

export interface AccessDevice {
  id: string
  name: string
  addr: string
  status: 'pending' | 'approved' | 'denied' | 'lapsed'
  requestedAt: number
  decidedAt: number
  seenAt?: number
}

export type ApprovalMode = 'off' | 'once' | 'always'

export function useAccessDevices(host: boolean) {
  return useQuery({
    queryKey: ['access-devices'],
    queryFn: () =>
      api.get<{ mode: ApprovalMode; devices: AccessDevice[]; idleMinutes: number }>('/api/access/devices'),
    enabled: host,
    staleTime: 0,
    refetchInterval: (q) => (q.state.data && q.state.data.mode !== 'off' ? 4000 : false),
  })
}

export function useDecideDevice() {
  const qc = useQueryClient()
  return useMutation({
    meta: { inline: true },
    mutationFn: ({ id, status }: { id: string; status: 'approved' | 'denied' | 'removed' }) =>
      status === 'removed'
        ? api.del(`/api/access/devices/${id}`)
        : api.post(`/api/access/devices/${id}`, { status }),
    onSettled: () => qc.invalidateQueries({ queryKey: ['access-devices'] }),
  })
}
