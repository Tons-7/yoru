import { useRef, useState, type KeyboardEvent, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, Navigate, useLocation, useSearchParams } from 'react-router-dom'
import { api } from '../lib/api'
import { cx, dayDate, groupByDay } from '../lib/format'
import { Button, Empty, ErrorState, LinkButton, Pager, RefreshFailed, Skeleton } from '../components/ui'
import { SwitchHeader } from '../components/ViewSwitch'
import { MoreMenu } from '../components/MoreMenu'
import { PlayIcon } from '../components/PosterCard'
import { useClampPage, useDismiss, useModalFocus } from '../lib/hooks'
import { historyUpNext, outDay, timeLeft, type UpNext } from '../lib/libraryText'
import { useMarkWatched } from '../lib/library'
import { useFold } from '../lib/motion'
import { refreshListState, useNow } from '../lib/queries'
import { episodeCount } from '../lib/shelf'
import { buttonClass, confirmPanel, confirmTitle, focusRing } from '../lib/ui'
import { removeWithUndo, useHiddenKeys } from '../lib/undo'

interface HistoryEntry {
  animeId: number
  title: string
  cover?: string
  thumb?: string
  epKey: string
  episode: number
  position: number
  duration?: number
  percent: number
  watched: boolean
  finished: boolean
  dismissed: boolean
  playCount: number
  lastPlayed: number
  progress: number
  listStatus?: string
  episodes?: number
  airing?: string
  nextEpisode?: number
  nextAiringAt?: number
}

interface HistoryPage {
  items: HistoryEntry[]
  total: number
  page: number
  hasMore: boolean
}

const PER_PAGE = 40
const FORGET_REFRESHES = [
  'history', 'continue', 'watch-stats', 'stats', 'episodes', 'anime', 'upnext', 'upnext-after', 'library', 'schedule', 'aired',
  'download-episodes',
]

const entryKey = (e: HistoryEntry) => `history:${e.animeId}-${e.epKey}`
const showKey = (animeId: number) => `history:${animeId}-*`

export function History() {
  const { search } = useLocation()
  const params = new URLSearchParams(search)
  params.set('view', 'history')
  return <Navigate to={`/library?${params}`} replace />
}

export function HistoryView({ switcher }: { switcher: ReactNode }) {
  const [params, setParams] = useSearchParams()
  const page = Math.max(1, Math.floor(Number(params.get('page') ?? 1)) || 1)
  const qc = useQueryClient()
  const now = useNow()
  const [confirmClear, setConfirmClear] = useState(false)

  const { data, isPending, isError, error, refetch } = useQuery({
    queryKey: ['history', page],
    queryFn: () => api.get<HistoryPage>(`/api/history?page=${page}&perPage=${PER_PAGE}`),
  })

  const refresh = () => Promise.all(FORGET_REFRESHES.map((key) => qc.invalidateQueries({ queryKey: [key] })))

  const hidden = useHiddenKeys()
  const forget = (key: string, body: { animeId: number; epKey?: string }, what: string) =>
    removeWithUndo({
      keys: [key],
      message: `Removed ${what} from history`,
      failed: `Couldn't remove ${what} from history`,
      run: () => api.post('/api/history/forget', body).then(refresh),
    })
  const forgetEpisode = (e: HistoryEntry) =>
    forget(entryKey(e), { animeId: e.animeId, epKey: e.epKey }, `episode ${e.episode} of ${e.title}`)
  const forgetShow = (e: HistoryEntry) => forget(showKey(e.animeId), { animeId: e.animeId }, e.title)

  const items = (data?.items ?? []).filter((e) => !hidden.has(entryKey(e)) && !hidden.has(showKey(e.animeId)))
  const goTo = (n: number, replace = false) => {
    const next = new URLSearchParams(params)
    next.set('page', String(n))
    setParams(next, { replace })
  }
  useClampPage(data?.items.length === 0, page, data?.total, PER_PAGE, (n) => goTo(n, true))

  const days = groupByDay(items, (e) => e.lastPlayed, now)
  const byAnime = new Map<number, HistoryEntry[]>()
  for (const e of items) byAnime.set(e.animeId, [...(byAnime.get(e.animeId) ?? []), e])
  const led = new Set<number>()

  return (
    <div className="space-y-5">
      <SwitchHeader
        title="Library"
        meta={data?.total ? episodeCount(data.total) : undefined}
        switcher={switcher}
        actions={
          data && (
            <MoreMenu
              label="History options"
              className="size-11 rounded-full"
              items={[
                {
                  label: 'Clear watch history',
                  danger: true,
                  disabled: !data.total,
                  note: data.total ? undefined : 'Nothing to clear',
                  run: () => setConfirmClear(true),
                },
              ]}
            />
          )
        }
      />

      <div className="space-y-5 xl:grid xl:grid-cols-[minmax(0,1fr)_22rem] xl:items-start xl:gap-6 xl:space-y-0">
        <div className="xl:sticky xl:top-[calc(var(--bar,4rem)+1rem)] xl:order-2">
          <Stats />
        </div>

        <div className="min-w-0 space-y-5">
          {isError && data && <RefreshFailed retry={() => refetch()} />}
          {isError && !data ? (
            <ErrorState error={error} retry={() => refetch()} />
          ) : isPending ? (
            <div className="space-y-2">
              {Array.from({ length: 6 }, (_, i) => (
                <Skeleton key={i} className="h-28 w-full" />
              ))}
            </div>
          ) : data.items.length === 0 ? (
            <Empty
              title="Nothing watched yet"
              hint="Episodes you play show up here, with where you left off."
              action={<LinkButton to="/schedule?view=out">See what just aired</LinkButton>}
            />
          ) : (
            <>
              {items.length === 0 && <p className="px-1 text-sm text-base-400">Everything on this page was removed.</p>}
              <div className="space-y-6">
                {days.map(([label, group]) => (
                  <section key={label}>
                    <h2 className="mb-2 px-1 text-[13px] font-semibold text-base-400">{label}</h2>
                    <ul className="space-y-2">
                      {byShow(group).map((entries) => {
                        const id = entries[0].animeId
                        const lead = !led.has(id)
                        led.add(id)
                        return (
                          <ShowGroup
                            key={id}
                            entries={entries}
                            upNext={lead ? historyUpNext(byAnime.get(id) ?? entries, now / 1000) : null}
                            onForget={forgetEpisode}
                            onForgetShow={forgetShow}
                          />
                        )
                      })}
                    </ul>
                  </section>
                ))}
              </div>

              <Pager
                page={page}
                hasMore={data.hasMore}
                last={Math.max(page, Math.ceil(data.total / PER_PAGE))}
                onPage={goTo}
              />
            </>
          )}
        </div>
      </div>

      {confirmClear && (
        <ClearDialog
          episodes={data?.total ?? 0}
          onClose={() => setConfirmClear(false)}
          onCleared={() => {
            setConfirmClear(false)
            refreshListState(qc)
          }}
        />
      )}
    </div>
  )
}

function ClearDialog({ episodes, onClose, onCleared }: { episodes: number; onClose: () => void; onCleared: () => void }) {
  const panel = useDismiss<HTMLDivElement>(onClose)
  useModalFocus(panel)
  const clear = useMutation({
    meta: { inline: true },
    mutationFn: () => api.post('/api/history/forget', { all: true }),
    onSuccess: onCleared,
  })
  return createPortal(
    <div className="fixed inset-0 z-60 flex items-center justify-center p-4">
      <div aria-hidden className="absolute inset-0 animate-fade-in bg-black/70 backdrop-blur-sm" />
      <div
        ref={panel}
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="clear-history-title"
        aria-describedby="clear-history-what"
        className={confirmPanel}
      >
        <h2 id="clear-history-title" className={confirmTitle}>
          Clear all watch history?
        </h2>
        <div id="clear-history-what" className="mt-2 space-y-2 text-sm text-base-300">
          <p>
            {episodeCount(episodes)} will be removed from History, with the place you stopped in each.
          </p>
          <p className="text-base-400">
            Your list progress here, on AniList and on MyAnimeList stays, and so does your watch time.
          </p>
          <p className="text-base-400">Finished episodes, genres, studios and seasons in Statistics start over.</p>
        </div>
        {clear.isError && (
          <p className="mt-3 text-[13px] text-red-300">Couldn't clear it: {clear.error.message}</p>
        )}
        <div className="mt-5 flex flex-wrap justify-end gap-2">
          <button type="button" onClick={onClose} className={buttonClass('secondary')}>
            Keep history
          </button>
          <button
            type="button"
            onClick={() => clear.mutate()}
            disabled={clear.isPending}
            className={buttonClass('danger')}
          >
            {clear.isPending ? 'Clearing…' : 'Clear history'}
          </button>
        </div>
      </div>
    </div>,
    document.body,
  )
}

interface WatchStats {
  weekSeconds: number
  monthSeconds: number
  totalSeconds: number
  episodes: number
  completed: number
  days: Array<{ day: string; seconds: number }>
}

function hours(seconds: number) {
  const h = seconds / 3600
  return h >= 10 ? `${Math.round(h)} h` : h >= 1 ? `${h.toFixed(1)} h` : `${Math.round(seconds / 60)} min`
}

function Stats() {
  const [open, setOpen] = useState(false)
  const [picked, setPicked] = useState<string | null>(null)
  const stats = useRef<HTMLElement>(null)
  useFold(stats, open, 'block')
  const now = useNow()
  const { data, isError, isFetching, refetch } = useQuery({
    queryKey: ['watch-stats'],
    queryFn: () => api.get<WatchStats>('/api/history/stats'),
    staleTime: 60_000,
    refetchInterval: 5 * 60_000,
  })
  if (isError && !data) {
    return (
      <p className="surface flex flex-wrap items-center gap-2 p-4 text-sm text-base-400">
        Couldn't load your watch time.
        <Button size="sm" onClick={() => void refetch()} disabled={isFetching}>
          {isFetching ? 'Trying…' : 'Try again'}
        </Button>
      </p>
    )
  }
  if (!data || data.totalSeconds === 0) return null
  const peak = Math.max(1, ...data.days.map((d) => d.seconds))
  const today = data.days.length - 1
  const lastDay = dayDate(data.days[today].day)
  const here = new Date(now).toLocaleDateString(undefined, { month: 'short', day: 'numeric' })
  const at = data.days.findIndex((d) => d.day === picked)
  const shownDay = data.days[at]
  const stop = at < 0 ? today : at
  const walk = (e: KeyboardEvent<HTMLElement>) => {
    const moves: Record<string, number | undefined> = { ArrowLeft: stop - 1, ArrowRight: stop + 1, Home: 0, End: today }
    const to = moves[e.key]
    if (to === undefined) return
    e.preventDefault()
    const next = Math.min(today, Math.max(0, to))
    setPicked(data.days[next].day)
    e.currentTarget.querySelectorAll('button')[next]?.focus()
  }

  return (
    <div className="space-y-2">
      <button
        type="button"
        aria-expanded={open}
        aria-controls="watch-stats"
        onClick={() => setOpen(!open)}
        className="surface flex min-h-14 w-full items-center gap-3 px-4 text-left text-sm font-medium text-base-100 transition-colors hover:bg-base-800 sm:hidden"
      >
        <span className="min-w-0 flex-1 tabular-nums">
          Last 7 days: {hours(data.weekSeconds)} · {episodeCount(data.episodes)} finished
        </span>
        <svg
          viewBox="0 0 24 24"
          className={cx('size-4 shrink-0 text-base-400 transition-transform', open && 'rotate-90')}
          aria-hidden
        >
          <path d="m9 6 6 6-6 6" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      </button>
      <section ref={stats} id="watch-stats" className={cx('surface p-4', !open && 'max-sm:hidden')} aria-label="Watch stats">
        <div className="grid grid-cols-2 gap-4 sm:grid-cols-5 xl:grid-cols-2">
          <Stat label="Last 7 days" value={hours(data.weekSeconds)} />
          <Stat label="Last 30 days" value={hours(data.monthSeconds)} />
          <Stat label="All time" value={hours(data.totalSeconds)} />
          <Stat label="Episodes finished" value={String(data.episodes)} />
          <Stat label="Shows completed" value={String(data.completed)} />
        </div>
        <div role="group" aria-label="Watch time, last 30 days" onKeyDown={walk} className="mt-4 flex h-11">
          {data.days.map((d, i) => (
            <button
              key={d.day}
              type="button"
              title={`${dayDate(d.day)}: ${hours(d.seconds)}`}
              aria-label={`${dayDate(d.day)}: ${hours(d.seconds)}`}
              aria-pressed={picked === d.day}
              tabIndex={i === stop ? 0 : -1}
              onClick={() => setPicked(picked === d.day ? null : d.day)}
              className={cx('flex h-full min-w-0 flex-1 items-end rounded-sm px-px', focusRing)}
            >
              <span
                aria-hidden
                className={cx(
                  'block w-full rounded-sm',
                  d.seconds === 0 ? 'bg-base-800' : i === today ? 'bg-accent-400' : 'bg-accent-500/70',
                  picked === d.day && 'ring-2 ring-white',
                )}
                style={{ height: `${Math.max(8, (d.seconds / peak) * 100)}%` }}
              />
            </button>
          ))}
        </div>
        <div className="mt-1 flex justify-between text-xs text-base-500">
          <span>30 days ago</span>
          {shownDay && (
            <span className="text-base-200 tabular-nums">
              {dayDate(shownDay.day)}: {hours(shownDay.seconds)}
            </span>
          )}
          <span>{lastDay === here ? 'Today' : lastDay}</span>
        </div>
        <Link
          to="/stats"
          className="tap relative mt-3 inline-flex min-h-11 items-center text-sm font-medium text-accent-300 hover:text-accent-200 sm:min-h-0"
        >
          All statistics ›
        </Link>
      </section>
    </div>
  )
}

function Stat({ label, value }: { label: string; value: string }) {
  return (
    <div>
      <p className="text-[13px] text-base-400">{label}</p>
      <p className="text-lg font-semibold text-white tabular-nums">{value}</p>
    </div>
  )
}

function byShow(group: HistoryEntry[]) {
  const shows = new Map<number, HistoryEntry[]>()
  for (const e of group) {
    let list = shows.get(e.animeId)
    if (!list) shows.set(e.animeId, (list = []))
    list.push(e)
  }
  return [...shows.values()]
}

function ShowGroup({
  entries,
  upNext,
  onForget,
  onForgetShow,
}: {
  entries: HistoryEntry[]
  upNext: UpNext | null
  onForget: (entry: HistoryEntry) => void
  onForgetShow: (entry: HistoryEntry) => void
}) {
  const latest = entries[0]
  const art = latest.thumb ?? latest.cover
  const sharp = latest.thumb && latest.cover ? `${latest.thumb} 2x, ${latest.cover} 3x` : undefined
  const episodes = entries.toSorted((a, b) => b.episode - a.episode)
  const show = `/anime/${latest.animeId}`

  return (
    <li data-grow="row" className="surface overflow-hidden">
      <div className="flex items-center gap-3 p-3">
        <Link to={show} tabIndex={-1} aria-hidden className="shrink-0">
          {art ? (
            <img src={art} srcSet={sharp} alt="" loading="lazy" className="aspect-2/3 w-12 rounded-md object-cover" />
          ) : (
            <div className="aspect-2/3 w-12 rounded-md bg-base-850" />
          )}
        </Link>
        <div className="min-w-0 flex-1">
          <Link to={show} className="line-clamp-2 text-[15px] leading-5 font-semibold text-base-100 hover:text-white">
            {latest.title}
          </Link>
          {upNext && <UpNextLine upNext={upNext} total={latest.episodes} />}
        </div>
        {upNext && upNext.kind !== 'done' && <PlayNext upNext={upNext} entry={latest} />}
      </div>
      <ul>
        {episodes.map((e) => (
          <EpisodeRow
            key={e.epKey}
            entry={e}
            onForget={() => onForget(e)}
            onForgetShow={() => onForgetShow(e)}
          />
        ))}
      </ul>
    </li>
  )
}

function UpNextLine({ upNext, total }: { upNext: UpNext; total?: number }) {
  const now = useNow(60_000) / 1000
  if (upNext.kind === 'done') {
    return <p className="mt-0.5 text-[13px] text-emerald-400">Done{total && total > 1 ? ` · ${total} eps` : ''}</p>
  }
  if (upNext.kind === 'waiting') {
    return (
      <p className="mt-0.5 text-[13px] text-base-400">
        Up next: Episode {upNext.episode} · {upNext.at ? `out ${outDay(upNext.at, now)}` : 'not out yet'}
      </p>
    )
  }
  return (
    <p className="mt-0.5 text-[13px] text-accent-300">
      Up next: Episode {upNext.episode}
      {upNext.resume && <span className="text-base-400"> · {timeLeft(upNext.resume.position, upNext.resume.duration)}</span>}
    </p>
  )
}

function PlayNext({ upNext, entry }: { upNext: Exclude<UpNext, { kind: 'done' }>; entry: HistoryEntry }) {
  const label = `Play episode ${upNext.episode} of ${entry.title}`
  const look = `grid size-11 shrink-0 place-items-center rounded-full ${focusRing}`
  if (upNext.kind === 'waiting') {
    return (
      <button
        type="button"
        disabled
        aria-label={`Episode ${upNext.episode} of ${entry.title} isn't out yet`}
        className={cx(look, 'bg-base-800 text-base-600')}
      >
        <PlayIcon />
      </button>
    )
  }
  return (
    <Link
      to={`/watch/${entry.animeId}/${upNext.episode}`}
      aria-label={label}
      title={label}
      className={cx(look, 'press bg-accent-500 text-on-accent transition-colors hover:bg-accent-600')}
    >
      <PlayIcon />
    </Link>
  )
}

function EpisodeRow({
  entry,
  onForget,
  onForgetShow,
}: {
  entry: HistoryEntry
  onForget: () => void
  onForgetShow: () => void
}) {
  const ticked = entry.progress >= entry.episode
  const done =
    entry.finished || (entry.position === 0 && entry.playCount > 0 && (ticked || entry.listStatus === 'REPEATING'))
  const left = !done && entry.position === 0 ? 'Not marked watched' : timeLeft(entry.position, entry.duration)
  const mark = useMarkWatched()
  const time = new Date(entry.lastPlayed * 1000).toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' })
  const said = [
    `${done || entry.position === 0 ? 'Play' : 'Resume'} episode ${entry.episode} of ${entry.title}`,
    done ? (entry.playCount > 1 ? `watched ${entry.playCount} times` : 'watched') : left.toLowerCase(),
    `last played at ${time}`,
  ].join(', ')

  return (
    <li data-grow="row" className="flex items-center border-t border-base-800/60">
      <Link
        to={`/watch/${entry.animeId}/${entry.episode}`}
        aria-label={said}
        className="group/row flex min-h-14 min-w-0 flex-1 flex-col justify-center gap-1.5 py-2 pr-1 pl-3 transition-colors hover:bg-base-850"
      >
        <span className="flex items-baseline gap-3">
          <span className="min-w-0 flex-1 truncate text-[15px] font-semibold text-base-100 group-hover/row:text-white">
            Episode {entry.episode}
          </span>
          <span className="shrink-0 text-[13px] text-base-500 tabular-nums">{time}</span>
        </span>
        <span className="flex items-center gap-2.5 text-[13px]">
          <span aria-hidden className="h-[3px] min-w-12 flex-1 overflow-hidden rounded-full bg-base-800">
            <span
              className={cx('block h-full rounded-full', done ? 'bg-emerald-400' : 'bg-accent-400')}
              style={{ width: `${done ? 100 : Math.min(100, Math.max(0, entry.percent))}%` }}
            />
          </span>
          {done ? (
            <span className="flex shrink-0 items-center gap-1 text-emerald-400">
              <svg viewBox="0 0 24 24" className="size-3.5" aria-hidden>
                <path d="m5 13 4 4L19 7" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round" />
              </svg>
              Watched{entry.playCount > 1 && ` · ${entry.playCount}×`}
            </span>
          ) : (
            <span className="shrink-0 text-base-300">{left}</span>
          )}
        </span>
      </Link>
      <MoreMenu
        label={`More for episode ${entry.episode} of ${entry.title}`}
        title={`Episode ${entry.episode}`}
        detail={entry.title}
        className="mr-1 size-11 rounded-full"
        items={[
          {
            label: 'Mark watched',
            disabled: ticked || mark.isPending,
            note: ticked ? 'Already counted on your list' : undefined,
            run: () => mark.mutate({ animeId: entry.animeId, episode: entry.episode, title: entry.title }),
          },
          { label: 'Go to show', to: `/anime/${entry.animeId}` },
          { label: 'Remove from history', danger: true, run: onForget, divider: true },
          { label: 'Remove the whole show', note: 'Every episode of it in History', danger: true, run: onForgetShow },
        ]}
      />
    </li>
  )
}
