import { useEffect, useState } from 'react'
import {
  keepPreviousData,
  useMutation,
  useQuery,
  useQueryClient,
  type QueryClient,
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
import { toast } from './toast'

const tzOffset = () => -new Date().getTimezoneOffset()

const tzName = () => {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone ?? ''
  } catch {
    return ''
  }
}

export function useHome() {
  return useQuery({
    queryKey: ['continue'],
    queryFn: () => api.get<Page<LibraryItem>>('/api/continue?perPage=20'),
    refetchInterval: 2 * 60_000,
  })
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
        toast(`${title} won't be suggested again`, 'info', {
          label: 'Undo',
          run: () => void set(animeId, false).then(refresh, () => toast(`Couldn't bring back ${title}`, 'error')),
        })
      },
      (e: Error) => {
        for (const [key, data] of before) qc.setQueryData(key, data)
        toast(`Couldn't hide ${title}: ${e.message}`, 'error')
      },
    )
  }
}

export function useHiddenShows(enabled = true) {
  return useQuery({
    queryKey: ['hidden'],
    queryFn: () => api.get<{ items: { animeId: number; title: string; cover?: string }[] }>('/api/hidden'),
    enabled,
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
  queryKey: ['discover', sort, perPage],
  queryFn: () => api.get<{ items: DiscoverItem[] }>(`/api/discover${query({ sort, perPage })}`),
  staleTime: 10 * 60_000,
})

export function useDiscover(sort: string, perPage = 24, keep = false, enabled = true) {
  return useQuery({ ...discoverQuery(sort, perPage), enabled, placeholderData: keep ? keepPreviousData : undefined })
}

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
      qc.setQueryData<{ notify?: FollowState }>(['anime', animeId], (old) => (old ? { ...old, notify: state } : old))
      qc.setQueryData(['alert', animeId], state.on)
      void qc.invalidateQueries({ queryKey: ['alert-shows'], refetchType: 'none' })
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
    refetchInterval: 5 * 60_000,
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
  const start = Math.floor(now / 3_600_000) * 3600 - hours * 3600
  return useQuery({
    queryKey: ['aired', hours, start],
    placeholderData: keepPreviousData,
    queryFn: () =>
      api.get<{ items: ScheduleItem[] }>(
        `/api/schedule${query({ start, days: Math.min(28, Math.ceil(hours / 24) + 1) })}`,
      ),
    staleTime: 5 * 60_000,
    refetchInterval: 5 * 60_000,
  })
}

export interface Season {
  id: number
  ordinal: number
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
}

export interface RelatedEntry extends Season {
  kind: string
}

export function useFranchise(animeId?: number) {
  return useQuery({
    enabled: !!animeId,
    queryKey: ['franchise', animeId],
    queryFn: () =>
      api.get<{ rootId: number; seasons: Season[]; related: RelatedEntry[] }>(
        `/api/franchise?id=${animeId}`,
      ),
    staleTime: 30 * 60_000,
  })
}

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
  })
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
  drive?: string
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
  attempts?: number
  retryAt?: number
  torrent?: Download
}

function pollable(items: Queued[] = []): boolean {
  return items.some((q) => q.state !== 'failed' && !(q.retryAt && q.retryAt - Date.now() > 60_000))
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
    refetchInterval: (q) => (pollable(q.state.data?.items) ? 5000 : 15_000),
  })
}

export function useDownloads<T = { items: Download[]; count: number }>(
  select?: (data: { items: Download[]; count: number }) => T,
) {
  const qc = useQueryClient()
  const result = useQuery({
    select,
    queryKey: ['downloads'],
    queryFn: async () => {
      const before = qc.getQueryData<{ items: Download[] }>(['downloads'])
      const next = await api.get<{ items: Download[]; count: number }>('/api/downloads')
      if (before && finishedHashes(before.items) !== finishedHashes(next.items)) {
        void qc.invalidateQueries({ queryKey: ['episodes'] })
        void qc.invalidateQueries({ queryKey: ['download-episodes'] })
        void qc.invalidateQueries({ queryKey: ['cache'] })
      }
      return next
    },
    staleTime: 0,
    refetchInterval: (q) => {
      const moving = (q.state.data?.items ?? []).some((d) => !d.paused && d.percent < 100)
      const queued = pollable(qc.getQueryData<{ items: Queued[] }>(['download-queue'])?.items)
      return moving || queued ? 5000 : 15_000
    },
  })
  return result
}

const finishedHashes = (items: Download[]) =>
  items
    .filter((d) => d.percent >= 100)
    .map((d) => d.infoHash)
    .sort()
    .join()

export function refreshDownloads(qc: QueryClient) {
  for (const key of ['downloads', 'download-queue', 'cache', 'episodes', 'better-copies']) {
    void qc.invalidateQueries({ queryKey: [key] })
  }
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
      return untilNextAiring((data?.items ?? []).map((e) => e.airDate), q.state.dataUpdatedAt)
    },
  })
}

export const AIRED_RECHECK = 30_000

export function untilAiring(airingAt: number | null | undefined): number | false {
  if (!airingAt) return false
  return Math.min(Math.max(airingAt * 1000 - Date.now() + 15_000, 15_000), 12 * 3_600_000)
}

export function untilNextAiring(times: (number | null | undefined)[], fetchedAt: number): number | false {
  const now = Date.now()
  let soonest = Infinity
  for (const at of times) {
    if (!at) continue
    if (at * 1000 > now) soonest = Math.min(soonest, at)
    else if (at * 1000 >= fetchedAt) return 15_000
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
}

export function useAnimeExtra(animeId: number) {
  return useQuery({
    enabled: animeId > 0,
    queryKey: ['anime-extra', animeId],
    queryFn: () => api.get<AnimeExtra>(`/api/anime/${animeId}/extra`),
    staleTime: 12 * 60 * 60_000,
  })
}

export function useFilters() {
  return useQuery({
    queryKey: ['filters'],
    queryFn: () => api.get<Record<string, unknown>>('/api/filters'),
    staleTime: 24 * 60 * 60_000,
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

export function useSetPref() {
  const qc = useQueryClient()
  return useMutation({
    mutationKey: ['set-pref'],
    mutationFn: (v: { key: string; value: string; animeId?: number }) =>
      api.post('/api/prefs', v),
    onMutate: async (v) => {
      const key = ['prefs', v.animeId ?? 0]
      await qc.cancelQueries({ queryKey: key })
      type Prefs = { effective: Record<string, string>; defaults: Record<string, string>; overrides?: Record<string, string> }
      const before = qc.getQueryData<Prefs>(key)
      if (before) {
        const cleared = !!v.animeId && v.value === ''
        const global = qc.getQueryData<Prefs>(['prefs', 0])?.effective[v.key] ?? before.defaults[v.key] ?? ''
        const overrides = { ...before.overrides }
        if (cleared) delete overrides[v.key]
        else if (v.animeId) overrides[v.key] = v.value
        qc.setQueryData<Prefs>(key, {
          ...before,
          effective: { ...before.effective, [v.key]: cleared ? global : v.value },
          ...(v.animeId ? { overrides } : {}),
        })
      }
      return { key, before }
    },
    onError: (_e, _v, context) => {
      if (context?.before) qc.setQueryData(context.key, context.before)
    },
    onSettled: () => {
      if (qc.isMutating({ mutationKey: ['set-pref'] }) > 1) return
      void qc.invalidateQueries({ queryKey: ['prefs'] })
      void qc.invalidateQueries({ queryKey: ['settings'] })
    },
    onSuccess: (_res, v) => {
      if (v.key === 'display.titles') {
        void qc.invalidateQueries()
        return
      }
      if (v.key === 'home.adult_picks' || v.key === 'notify.enabled') {
        void qc.invalidateQueries({ queryKey: ['schedule'] })
        void qc.invalidateQueries({ queryKey: ['aired'] })
      }
      if (v.key === 'home.adult_picks') void qc.invalidateQueries({ queryKey: ['home'] })
      if (v.key === 'display.spoilers') {
        for (const key of ['episodes', 'download-episodes', 'upnext', 'upnext-after', 'continue']) void qc.invalidateQueries({ queryKey: [key] })
      }
    },
  })
}

export const LIST_STATE_KEYS = [
  'library', 'continue', 'discover', 'browse', 'schedule', 'anime', 'episodes', 'download-episodes', 'franchise',
  'recommend', 'aired', 'bookmarks', 'search', 'history', 'upnext', 'upnext-after', 'home',
  'person', 'character',
]

const fetchUpNext = () => api.get<{ items: UpNextItem[] }>('/api/upnext')

export function useUpNext() {
  return useQuery({
    queryKey: ['upnext'],
    queryFn: fetchUpNext,
    refetchInterval: 2 * 60_000,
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
      mutationFn: (v: { animeId: number; episode: number }) => api.post('/api/upnext', v),
      onMutate: (v) =>
        optimistic((items) => {
          const show = items.find((it) => it.animeId === v.animeId)
          if (!show) return items
          const added = [...items, { animeId: v.animeId, episode: v.episode, title: show.title, cover: show.cover, position: 0 }]
          const shows = [...new Set(added.map((it) => it.animeId))]
          return shows.flatMap((id) => added.filter((it) => it.animeId === id).sort((a, b) => a.episode - b.episode))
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

export function refreshListState(qc: QueryClient) {
  for (const key of LIST_STATE_KEYS) void qc.invalidateQueries({ queryKey: [key] })
  void qc.invalidateQueries({ queryKey: ['alert-shows'] })
}

export function useRemoveStatus() {
  const qc = useQueryClient()
  return useMutation({
    meta: { inline: true },
    mutationFn: (animeId: number) => api.del(`/api/status/${animeId}`),
    onSuccess: () => refreshListState(qc),
  })
}

export function useSetStatus({ inline = false }: { inline?: boolean } = {}) {
  const qc = useQueryClient()
  return useMutation({
    meta: { inline },
    mutationFn: (v: { animeId: number; status: ListStatus; score?: number }) =>
      api.post('/api/status', v),
    onSuccess: () => refreshListState(qc),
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
  payload?: { nowAt?: number; wasAt?: number }
}

export function notificationBody(n: Notification): string {
  if (n.kind === 'delay' && typeof n.payload?.nowAt === 'number') return `Now ${dayAndTime(n.payload.nowAt)}`
  return n.body
}

interface NotificationFeed {
  items: Notification[]
  unread: number
  checking?: boolean
  releases?: string
}

const RELEASE_STATE_KEYS = ['episodes', 'schedule', 'aired', 'upnext', 'upnext-after']

const FEED_TOP = 30

const feedTop = (f: NotificationFeed) =>
  `${f.unread} ${f.items
    .slice(0, FEED_TOP)
    .map((n) => (n.read ? `${n.id}r` : n.id))
    .join()}`

export function useNotifications(limit = FEED_TOP) {
  const qc = useQueryClient()
  return useQuery({
    queryKey: ['notifications', limit],
    queryFn: async () => {
      const before = qc.getQueryData<NotificationFeed>(['notifications', limit])
      const feed = await api.get<NotificationFeed>(`/api/notifications${query({ limit })}`)
      if (before?.releases && feed.releases && before.releases !== feed.releases) {
        for (const key of RELEASE_STATE_KEYS) void qc.invalidateQueries({ queryKey: [key] })
      }
      for (const [key, other] of qc.getQueriesData<NotificationFeed>({ queryKey: ['notifications'] })) {
        if (key[1] !== limit && other && feedTop(other) !== feedTop(feed)) {
          void qc.invalidateQueries({ queryKey: key, exact: true })
        }
      }
      return feed
    },
    staleTime: 10_000,
    refetchInterval: (q) => (q.state.data?.checking ? 3000 : 60_000),
    refetchIntervalInBackground: desktopNotifyWanted(),
    placeholderData: keepPreviousData,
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
}

export interface SetupState {
  components: SetupComponent[]
  ready: boolean
  encoder?: string
  toneMapper?: string
  formats?: string[] | null
  indexers: number
  badIndexers?: string[]
  defaultDataDir?: string
  configPath: string
  dataDir: string
  vlc?: string
  gpuVideo?: GPUVideo | null
  strayConfig?: string
  unknownConfig?: string[]
  temporary: boolean
  binDir: string
  cacheDir: string
  cacheBudget: number
  libraryPaths: string[]
  progress: SetupProgress[]
}

export function useSetup(options?: {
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
  away?: boolean
  proxy?: { seen: number; client: string; site: string }
}

export function useAccess() {
  return useQuery({ queryKey: ['access'], queryFn: () => api.get<AccessState>('/api/access') })
}

export interface AccessDevice {
  id: string
  name: string
  addr: string
  status: 'pending' | 'approved' | 'denied' | 'lapsed'
  requestedAt: number
  decidedAt: number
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
