import { useState, type ReactNode } from 'react'
import { useMutation, useQueryClient, type UseQueryResult } from '@tanstack/react-query'
import { useNavigate, useSearchParams } from 'react-router-dom'
import { api, type DiscoverItem, type LibraryItem } from '../lib/api'
import { toCard } from '../lib/cards'
import { isFilm } from '../lib/format'
import { useMarkWatched } from '../lib/library'
import { browseSeason, currentSeason, nextSeason } from '../lib/season'
import {
  useAired,
  useAlertsOff,
  useDiscover,
  useHome,
  useHomePicks,
  useNotInterested,
  useNow,
  useUpNext,
  useUpNextEdit,
} from '../lib/queries'
import { toast } from '../lib/toast'
import { AiringToday } from '../components/AiringToday'
import { EditHomeSheet } from '../components/EditHome'
import { Hero } from '../components/Hero'
import { heroSlides } from '../components/heroSlides'
import { RailFold, useHomeLayout, type HomeRowId } from '../components/homeLayout'
import { MoreMenu } from '../components/MoreMenu'
import { PosterCard } from '../components/PosterCard'
import { Rail, RailFailed, RailItem, RailSkeleton } from '../components/Rail'
import { ReleasedCard } from '../components/ReleasedCard'
import { ResumeCard } from '../components/ResumeCard'
import { TopTen } from '../components/TopTen'
import { soonestFirst } from '../components/upcoming'
import { Button, LinkButton } from '../components/ui'
import { UpNextRail, UpNextSheet } from '../components/UpNext'

export function Home() {
  const layout = useHomeLayout()
  const [params, setParams] = useSearchParams()
  const editingHome = params.get('edit') === 'home'
  const setEditingHome = (open: boolean) => {
    if (window.location.pathname !== '/') return
    const next = new URLSearchParams(params)
    if (open) next.set('edit', 'home')
    else next.delete('edit')
    setParams(next, { replace: true })
  }

  const trending = useDiscover('trending', 20)
  const seasonal = useDiscover('season', 20, false, layout.shown('season'))
  const upcoming = useDiscover('upcoming', 20, false, layout.shown('upcoming'))
  const continuing = useHome(layout.shown('upnext'))
  const sequels = useHomePicks('sequels', layout.wanted('sequels'))
  const forYou = useHomePicks('for-you', layout.wanted('foryou'))
  const upNext = useUpNext(layout.shown('upnext'))
  const alertsOff = useAlertsOff()
  const [editingList, setEditingList] = useState(false)
  const now = useNow(600_000) / 1000

  const queued = new Set((upNext.data?.items ?? []).map((it) => it.animeId))
  const queuedEpisodes = new Set((upNext.data?.items ?? []).map((it) => `${it.animeId}-${it.episode}`))
  const resuming = (continuing.data?.items ?? []).filter(
    (item) => !queued.has(item.id) || (!!item.resume && !queuedEpisodes.has(`${item.id}-${item.resume.episode}`)),
  )

  const seen = new Map<number, number>()
  const mark = (id: number) => seen.set(id, (seen.get(id) ?? 0) + 1)
  const topTen = layout.shown('trending') ? (trending.data?.items ?? []).filter((a) => a.cover).slice(0, 10) : []
  const slides = heroSlides(trending.data?.items, now).map((s) => s.anime)
  for (const id of new Set([...slides, ...topTen].map((a) => a.id))) mark(id)
  if (layout.shown('upnext')) {
    for (const id of new Set([...queued, ...resuming.map((item) => item.id)])) mark(id)
  }
  const fresh = (items: DiscoverItem[], most: number) => {
    const out = items.filter((a) => (seen.get(a.id) ?? 0) < most)
    for (const a of out) mark(a.id)
    return out
  }
  const picked: Partial<Record<HomeRowId, DiscoverItem[]>> = {}
  for (const id of layout.order) {
    if (!layout.shown(id)) continue
    if (id === 'foryou') picked.foryou = fresh(forYou.data?.items ?? [], 1)
    else if (id === 'sequels') picked.sequels = fresh(sequels.data?.items ?? [], 2)
    else if (id === 'season') picked.season = fresh(seasonal.data?.items ?? [], 2)
    else if (id === 'upcoming') picked.upcoming = fresh(soonestFirst(upcoming.data?.items ?? []), 2)
  }

  const upNextSettled = !continuing.isPending && !upNext.isPending
  const upNextFailed = upNextSettled ? [continuing, upNext].filter((q) => q.isError && !q.data) : []

  const row = (id: HomeRowId): ReactNode => {
    const fold = { folded: layout.folded(id), onUnfold: layout.unfold(id) }
    switch (id) {
      case 'upnext':
        if (resuming.length === 0 && !upNext.data?.items.length && upNextFailed.length > 0) {
          return fold.folded ? (
            <Rail title="Up next" {...fold}>{null}</Rail>
          ) : (
            <RailFailed title="Up next" retry={() => upNextFailed.forEach((q) => void q.refetch())} />
          )
        }
        return (
          <UpNextRail
            onEdit={() => setEditingList(true)}
            after={resuming.map((item) => ({ key: `resume-${item.id}`, node: <ContinueCard item={item} /> }))}
            {...fold}
          />
        )
      case 'airing':
        return <AiringToday {...fold} />
      case 'trending':
        return <TopTen {...fold} />
      case 'foryou':
        return <ShowsRail title="For you" result={forYou} items={picked.foryou ?? []} quiet dismissable {...fold} />
      case 'sequels':
        return <ShowsRail title="Sequels you missed" result={sequels} items={picked.sequels ?? []} quiet dismissable {...fold} />
      case 'season':
        return (
          <ShowsRail
            title="This season"
            to={browseSeason(currentSeason())}
            result={seasonal}
            items={picked.season ?? []}
            {...fold}
          />
        )
      case 'released':
        return <ReleasedRail {...fold} />
      case 'upcoming':
        return (
          <ShowsRail
            title="Upcoming"
            to={browseSeason(nextSeason())}
            result={upcoming}
            items={picked.upcoming ?? []}
            alert={!alertsOff}
            meta={alertsOff ? 'Alerts are off for every show' : undefined}
            action={
              alertsOff && (
                <LinkButton to="/settings?tab=Notifications" size="sm">
                  Turn alerts on
                </LinkButton>
              )
            }
            {...fold}
          />
        )
    }
  }

  return (
    <div className="space-y-8">
      <Hero items={trending.data?.items} loading={trending.isPending} />
      {layout.order.map(
        (id) =>
          layout.shown(id) && (
            <RailFold key={id} value={() => layout.setFold(id, true)}>
              {row(id)}
            </RailFold>
          ),
      )}
      <div className="flex justify-center pt-2">
        <Button size="lg" className="w-full sm:w-auto" onClick={() => setEditingHome(true)}>
          <SlidersGlyph />
          Edit Home
        </Button>
      </div>
      {editingList && <UpNextSheet open onClose={() => setEditingList(false)} />}
      <EditHomeSheet open={editingHome} onClose={() => setEditingHome(false)} layout={layout} />
    </div>
  )
}

interface Fold {
  folded: boolean
  onUnfold: () => void
}

function ShowsRail({
  title,
  to,
  result,
  items,
  quiet = false,
  alert,
  meta,
  action,
  folded,
  onUnfold,
  dismissable = false,
}: Fold & {
  title: string
  to?: string
  result: UseQueryResult
  items: DiscoverItem[]
  quiet?: boolean
  alert?: boolean
  meta?: ReactNode
  action?: ReactNode
  dismissable?: boolean
}) {
  const notInterested = useNotInterested()
  if (folded && result.isError && !result.data) return <Rail title={title} to={to} folded onUnfold={onUnfold}>{null}</Rail>
  if (result.isError && !result.data) return <RailFailed title={title} to={to} retry={() => void result.refetch()} />
  if (result.isPending) {
    if (quiet) return null
    if (!folded) return <RailSkeleton title={title} to={to} />
  } else if (items.length === 0) return null
  if (folded) return <Rail title={title} to={to} folded onUnfold={onUnfold}>{null}</Rail>
  return (
    <Rail title={title} to={to} meta={meta} action={action}>
      {items.map((anime) => (
        <RailItem key={anime.id}>
          <PosterCard
            anime={toCard(anime)}
            alert={alert}
            onNotInterested={dismissable ? () => notInterested(anime.id, toCard(anime).title) : undefined}
          />
        </RailItem>
      ))}
    </Rail>
  )
}

function ReleasedRail({ folded, onUnfold }: Fold) {
  const title = 'Recently released'
  const to = '/schedule?view=out'
  const result = useAired(48)
  const now = useNow() / 1000
  const items = (result.data?.items ?? [])
    .filter((item) => item.airingAt <= now)
    .toSorted((a, b) => b.airingAt - a.airingAt)
    .slice(0, 20)
  if (folded && result.isError && !result.data) return <Rail title={title} to={to} folded onUnfold={onUnfold}>{null}</Rail>
  if (result.isError && !result.data) return <RailFailed title={title} to={to} retry={() => void result.refetch()} />
  if (result.isPending) return folded ? null : <RailSkeleton title={title} to={to} size="still" />
  if (items.length === 0) return null
  if (folded) return <Rail title={title} to={to} folded onUnfold={onUnfold}>{null}</Rail>
  return (
    <Rail title={title} to={to}>
      {items.map((item) => (
        <RailItem key={`${item.animeId}-${item.episode}`} size="still">
          <ReleasedCard item={item} />
        </RailItem>
      ))}
    </Rail>
  )
}

function ContinueCard({ item }: { item: LibraryItem }) {
  const resume = item.resume
  const episode = resume?.episode ?? item.progress + 1
  const qc = useQueryClient()
  const navigate = useNavigate()
  const { add } = useUpNextEdit()
  const lineUp = () =>
    void add.mutateAsync({ animeId: item.id, episode, title: item.title, cover: item.cover }).then(
      () => toast(`Added episode ${episode} of ${item.title} to Up next`, 'info'),
      () => {},
    )
  const dismiss = useMutation({
    mutationFn: (v: { episode: number; undo: boolean }) => api.post('/api/continue/dismiss', { animeId: item.id, ...v }),
    onSuccess: (_res, { episode: hidden, undo }) => {
      void qc.invalidateQueries({ queryKey: ['continue'] })
      if (undo) return
      toast(`Episode ${hidden} of ${item.title} hidden from Up next`, 'info', {
        label: 'Undo',
        run: () => dismiss.mutate({ episode: hidden, undo: true }),
      })
    },
  })
  const watched = useMarkWatched()

  return (
    <ResumeCard
      animeId={item.id}
      title={item.title}
      cover={item.cover}
      episode={episode}
      position={resume?.position}
      duration={resume?.duration}
      fallback={isFilm(item) ? 'Film' : 'Next episode'}
      film={isFilm(item)}
      menu={
        <MoreMenu
          label={`More for ${item.title}`}
          menuLabel={`${item.title} in Up next`}
          className="size-11 rounded-full"
          items={[
            { label: 'Go to show', run: () => navigate(`/anime/${item.id}`) },
            { label: 'Add to your Up next list', note: `Episode ${episode}`, run: lineUp, disabled: add.isPending },
            {
              label: 'Mark watched',
              run: () => watched.mutate({ animeId: item.id, episode, title: item.title }),
              disabled: watched.isPending,
            },
            { label: 'Hide from Up next', note: 'Progress stays', run: () => dismiss.mutate({ episode, undo: false }), danger: true },
          ]}
        />
      }
    />
  )
}

function SlidersGlyph() {
  return (
    <svg viewBox="0 0 24 24" className="size-4" aria-hidden>
      <path
        d="M4 7h9m4 0h3M4 17h3m4 0h9M15 5v4M9 15v4"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.8"
        strokeLinecap="round"
      />
    </svg>
  )
}
