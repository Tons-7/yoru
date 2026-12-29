import { Fragment, useEffect, useEffectEvent, useMemo, useRef, useState, type ButtonHTMLAttributes, type ReactNode, type Ref } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate, useParams } from 'react-router-dom'
import {
  api,
  LIST_STATUSES,
  passedOver,
  statusLabel,
  type Bookmark,
  type DiscoverItem,
  type Episode,
  type FollowState,
  type ListStatus,
} from '../lib/api'
import { bytes, clockTime, cx, relativeTime, scoreText, whenLabel, youtubeID } from '../lib/format'
import { ControlLabel, saveOnEnter } from '../lib/ui'
import { cannotSave, saveEpisodes, savedKey, useSaved } from '../lib/offline'
import { useDeviceWord } from '../lib/shelf'
import { byEpisode, sortDownloads } from '../lib/downloads'
import { isUnaired, notOutNumbers } from '../lib/episodes'
import { followSkipSetting, useNoFiller } from '../lib/noFiller'
import { toast } from '../lib/toast'
import {
  refreshDownloads,
  refreshListState,
  useAccess,
  useAlertsOff,
  useAnimeExtra,
  useDownloadQueue,
  useDownloads,
  useDriveRoom,
  useEpisodes,
  untilAiring,
  AIRED_RECHECK,
  applyFollow,
  useFranchise,
  useNow,
  usePrefs,
  newToYou,
  useRecommendations,
  useRemoveStatus,
  useSetNotify,
  useSetPref,
  useSetStatus,
  useTrackerNames,
  type Prefs,
  type RelatedEntry,
  type Season,
} from '../lib/queries'
import { CharacterRail } from '../components/CharacterRail'
import { ShowCredits } from '../components/ShowCredits'
import { EpisodeList } from '../components/EpisodeList'
import { inHand, notOutYet, timeLeft } from '../lib/libraryText'
import { PlayIcon, PosterCard } from '../components/PosterCard'
import { whyNoAlerts } from '../lib/alerts'
import { formatName, partName, toCard } from '../lib/cards'
import { Rail, RailFailed, RailItem } from '../components/Rail'
import { PopSheet } from '../components/PopSheet'
import { Sheet } from '../components/Sheet'
import { WaitSelect } from '../components/WaitSelect'
import { BetterCopyOffer } from '../components/BetterCopy'
import { useOffers } from '../components/betterOffers'
import { TrailerOverlay } from '../components/TrailerOverlay'
import {
  Badge,
  Button,
  ConfirmInline,
  ErrorState,
  inputClass,
  LinkButton,
  SaveHint,
  Skeleton,
  StarRating,
  Switch,
  SwitchTrack,
  TextInput,
} from '../components/ui'
import { RemoveNote, ScoreSync } from '../components/Rating'
import { useDocumentTitle, useMediaQuery, walkMenu } from '../lib/hooks'
import { useSmoothHeight, whenStill } from '../lib/motion'

interface AnimeDetail {
  id: number
  source: 'anilist' | 'myanimelist' | 'corpus'
  title: string
  partial?: boolean
  airingDue?: boolean
  listStatus?: string
  progress?: number
  episodeCount?: number
  repeat?: number
  score?: number
  bookmark?: Bookmark
  resume?: { episode: number; position: number; duration: number }
  sync?: { anilist: boolean; mal: boolean }
  delay?: { episode: number; wasAt: number; nowAt: number | null }
  notify?: FollowState
  malId?: number
  anime: Media
}

interface Media {
  trailer?: { id?: string; site?: string } | null
  title?: { romaji?: string; english?: string; native?: string }
  description?: string
  coverImage?: { extraLarge?: string; color?: string }
  bannerImage?: string
  episodes?: number
  format?: string
  status?: string
  genres?: string[]
  averageScore?: number
  season?: string
  seasonYear?: number
  studios?: { nodes?: { id: number; name: string }[] } | string[]
  source?: string
  duration?: number
  startDate?: FuzzyDate
  endDate?: FuzzyDate
  nextAiringEpisode?: { episode: number; airingAt: number } | null
  romaji?: string
  english?: string
  native?: string
  cover?: string
  Description?: string
}

interface FuzzyDate {
  year?: number | null
  month?: number | null
  day?: number | null
}

type Lead =
  | { kind: 'play'; label: string; done?: number }
  | { kind: 'rewatch' }
  | { kind: 'wait'; label: string }

const DAY = 86_400_000

function fuzzy(d?: FuzzyDate): string | null {
  if (!d?.year) return null
  if (!d.month) return String(d.year)
  return new Date(d.year, d.month - 1, d.day ?? 1).toLocaleDateString(undefined, {
    year: 'numeric',
    month: 'short',
    ...(d.day ? { day: 'numeric' } : {}),
  })
}

const STATUS: Record<string, { label: string; tone: string }> = {
  RELEASING: { label: 'Airing', tone: 'text-sky-300' },
  FINISHED: { label: 'Finished', tone: 'text-base-300' },
  NOT_YET_RELEASED: { label: 'Upcoming', tone: 'text-sky-300' },
  HIATUS: { label: 'On hiatus', tone: 'text-amber-300' },
  CANCELLED: { label: 'Cancelled', tone: 'text-base-400' },
}

const isFilm = (media: Media) => media.format?.toUpperCase() === 'MOVIE'

function sequelToPlay(id: number, seasons: Season[]): Season | undefined {
  const at = seasons.find((s) => s.id === id)?.ordinal
  if (at === undefined) return undefined
  const next = seasons
    .filter((s) => s.ordinal > at && s.status !== 'CANCELLED' && s.listStatus !== 'DROPPED')
    .toSorted((a, b) => a.ordinal - b.ordinal)[0]
  if (!next || (next.status !== 'RELEASING' && next.status !== 'FINISHED')) return undefined
  if (next.listStatus === 'COMPLETED' || (!!next.episodes && next.progress >= next.episodes)) return undefined
  return next
}

function seasonName(media: Media): string | null {
  if (media.season && media.seasonYear) {
    return `${media.season.charAt(0)}${media.season.slice(1).toLowerCase()} ${media.seasonYear}`
  }
  return media.seasonYear ? String(media.seasonYear) : null
}

function airLabel(unix: number, now: number): string {
  if (unix * 1000 - now < DAY) return relativeTime(unix, now)
  return new Date(unix * 1000).toLocaleDateString(undefined, { weekday: 'short', day: 'numeric', month: 'short' })
}

function resumeLabel(name: string, resume: { position: number; duration: number }): string {
  const left = resume.duration - resume.position
  return resume.duration > 0 && left > 0
    ? `${name} · ${timeLeft(resume.position, resume.duration)}`
    : `${name} · ${clockTime(resume.position)}`
}

function otherTitles(media: Media, title?: string): string[] {
  const names = [media.title?.native ?? media.native, media.title?.romaji ?? media.romaji, media.title?.english ?? media.english]
  return [...new Set(names.filter((n): n is string => !!n && n !== title))]
}

function startWords(media: Media): string | null {
  const next = media.nextAiringEpisode
  if (next?.episode !== 1) return fuzzy(media.startDate)
  return new Date(next.airingAt * 1000).toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' })
}

function airedWords(media: Media): string | null {
  const start = startWords(media)
  const end = fuzzy(media.endDate)
  if (!start) return null
  if (media.status === 'RELEASING') return `${start} to now`
  if (media.status === 'NOT_YET_RELEASED') return `Starts ${start}`
  return end && end !== start ? `${start} to ${end}` : start
}

function sourceName(source?: string): string | null {
  if (!source) return null
  const said = source.replace(/_/g, ' ').toLowerCase()
  if (said === 'other' || said === 'unknown') return null
  return said.charAt(0).toUpperCase() + said.slice(1)
}

function sourceWords(source?: string): string | null {
  const name = sourceName(source)
  if (!name) return null
  if (name === 'Original') return 'Original story'
  if (name === 'Anime') return 'From another anime'
  return `From the ${name.toLowerCase()}`
}

function studioList(studios: Media['studios']) {
  return Array.isArray(studios) ? studios.map((name) => ({ id: 0, name })) : (studios?.nodes ?? [])
}

function Studios({ studios }: { studios: Media['studios'] }) {
  return (
    <>
      {studioList(studios).map((s, i) => (
        <Fragment key={`${s.id}-${s.name}`}>
          {i > 0 && ', '}
          {s.id ? (
            <Link
              to={`/browse?studio=${s.id}&studioName=${encodeURIComponent(s.name)}`}
              className="tap relative text-base-200 underline decoration-base-600 underline-offset-2 transition-colors hover:text-white hover:decoration-accent-300"
              title={`More from ${s.name}`}
            >
              {s.name}
            </Link>
          ) : (
            s.name
          )}
        </Fragment>
      ))}
    </>
  )
}

function MetaLine({
  media,
  list,
  delay,
  repeat,
}: {
  media: Media
  list: Episode[]
  delay?: AnimeDetail['delay']
  repeat?: number
}) {
  const now = useNow()
  const status = media.status ? STATUS[media.status] : undefined
  const dated = media.status === 'RELEASING' ? list.filter((e) => !!e.airDate && !isUnaired(e, now)) : []
  const aired = media.nextAiringEpisode
    ? media.nextAiringEpisode.episode - 1
    : dated.length > 0
      ? Math.max(...dated.map((e) => e.number))
      : null
  const film = isFilm(media)
  const episodes = film
    ? null
    : media.status === 'RELEASING' && aired && media.episodes && aired < media.episodes
      ? `${aired} of ${media.episodes} out`
      : media.episodes
        ? `${media.episodes} ${media.episodes === 1 ? 'ep' : 'eps'}`
        : aired
          ? `${aired} out`
          : null
  const next = media.nextAiringEpisode && media.nextAiringEpisode.airingAt * 1000 > now ? media.nextAiringEpisode : null
  const season = seasonName(media)

  const facts: Array<[string, ReactNode]> = []
  if (media.averageScore) facts.push(['score', <span key="score" className="text-amber-300">★ {(media.averageScore / 10).toFixed(1)}</span>])
  if (media.format) facts.push(['format', formatName(media.format)])
  if (season) facts.push(['season', season])
  if (episodes) facts.push(['episodes', episodes])
  if (film && media.duration) facts.push(['duration', `${media.duration} min`])
  if (repeat) facts.push(['repeat', <span key="repeat" title="Completed rewatches, as counted on your list">Rewatched ×{repeat}</span>])
  if (status) {
    facts.push([
      'status',
      <span key="status" className={cx('inline-flex items-center gap-1.5', status.tone)}>
        {media.status === 'RELEASING' && <span aria-hidden className="size-1.5 rounded-full bg-sky-300" />}
        {status.label}
        {next ? ` · Ep ${next.episode} ${airLabel(next.airingAt, now)}` : ''}
      </span>,
    ])
  }
  if (delay) {
    facts.push([
      'delay',
      <span key="delay" className="text-amber-300" title={`Was due ${new Date(delay.wasAt * 1000).toLocaleString()}`}>
        Ep {delay.episode} delayed{delay.nowAt ? '' : ' · no new date yet'}
      </span>,
    ])
  }
  if (facts.length === 0) return null

  return (
    <p className="mt-2 flex flex-wrap items-center gap-x-2 gap-y-1 text-[15px] text-base-300 tabular-nums">
      {facts.map(([key, fact], i) => (
        <Fragment key={key}>
          {key === 'status' && i > 0 && <span aria-hidden className="-my-0.5 basis-full sm:hidden" />}
          {i > 0 && <span aria-hidden className={cx('text-base-600', key === 'status' && 'max-sm:hidden')}>·</span>}
          {fact}
        </Fragment>
      ))}
    </p>
  )
}

function FactsLine({ media }: { media: Media }) {
  const parts: Array<[string, ReactNode]> = []
  const source = sourceWords(media.source)
  if (source) parts.push(['source', source])
  if (studioList(media.studios).length > 0) parts.push(['studio', <Studios key="studio" studios={media.studios} />])
  const aired = airedWords(media)
  if (aired) parts.push(['aired', aired])
  if (media.duration && !isFilm(media)) parts.push(['length', `${media.duration} min episodes`])
  if (parts.length === 0) return null
  return (
    <p className="mt-3 max-w-[45rem] text-sm text-base-400">
      {parts.map(([key, part], i) => (
        <Fragment key={key}>
          {i > 0 && ' · '}
          {part}
        </Fragment>
      ))}
    </p>
  )
}

function FactList({ media }: { media: Media }) {
  const rows: Array<[string, ReactNode]> = []
  const upcoming = media.status === 'NOT_YET_RELEASED'
  const aired = upcoming ? startWords(media) : airedWords(media)
  if (aired) rows.push([upcoming ? 'Starts' : 'Aired', aired])
  const studios = studioList(media.studios)
  if (studios.length > 0) rows.push([studios.length > 1 ? 'Studios' : 'Studio', <Studios key="studio" studios={media.studios} />])
  const source = sourceName(media.source)
  if (source) rows.push(['Source', source])
  const season = seasonName(media)
  if (season) rows.push(['Season', season])
  if (media.duration) rows.push(['Length', isFilm(media) ? `${media.duration} min` : `${media.duration} min per episode`])
  if (rows.length === 0) return null
  return (
    <section>
      <h3 className="mb-2 text-sm font-semibold text-base-100">About</h3>
      <dl className="grid grid-cols-[5rem_minmax(0,1fr)] gap-x-3 gap-y-2 text-sm">
        {rows.map(([label, value]) => (
          <Fragment key={label}>
            <dt className="text-[13px] font-semibold text-base-400">{label}</dt>
            <dd className="min-w-0 text-base-100">{value}</dd>
          </Fragment>
        ))}
      </dl>
    </section>
  )
}

function Genres({ genres }: { genres: string[] }) {
  return (
    <div className="no-scrollbar -mx-4 mt-3 flex gap-2 overflow-x-auto px-4 py-1.5 sm:mx-0 sm:max-w-[45rem] sm:flex-wrap sm:overflow-visible sm:px-0">
      {genres.map((genre) => (
        <Link
          key={genre}
          to={`/browse?genres=${encodeURIComponent(genre)}`}
          className="tap relative flex h-8 shrink-0 items-center rounded-poster bg-base-800 px-3 text-[13px] font-medium text-base-200 transition-colors hover:bg-base-750 hover:text-white"
        >
          {genre}
        </Link>
      ))}
    </div>
  )
}

const parsed = { html: '', text: '' }

function plainText(html: string): string {
  if (html !== parsed.html) {
    parsed.html = html
    parsed.text = new DOMParser().parseFromString(html, 'text/html').body.textContent ?? ''
  }
  return parsed.text
}

function Synopsis({ text }: { text: string }) {
  const [open, setOpen] = useState(false)
  const [clamped, setClamped] = useState(false)
  const body = useRef<HTMLParagraphElement>(null)
  useSmoothHeight(body, open)

  useEffect(() => {
    const el = body.current
    if (!el || open) return
    let shut = true
    const check = () => whenStill(el, () => shut && setClamped(el.scrollHeight > el.clientHeight + 4))
    check()
    window.addEventListener('resize', check)
    return () => {
      shut = false
      window.removeEventListener('resize', check)
    }
  }, [text, open])

  return (
    <div className="mt-4 max-w-[45rem]">
      <p
        ref={body}
        onClick={() => clamped && setOpen(true)}
        className={cx(
          'text-[15px] leading-relaxed text-base-300 sm:text-sm',
          !open && 'line-clamp-3',
          clamped && !open && 'cursor-pointer',
        )}
      >
        {text}
      </p>
      {(clamped || open) && (
        <button
          type="button"
          onClick={() => setOpen((v) => !v)}
          className="tap relative mt-1 text-sm font-medium text-accent-300 hover:underline"
        >
          {open ? 'Show less' : 'Show more'}
        </button>
      )}
    </div>
  )
}

function TrailerButton({ videoId, otherId, className }: { videoId: string; otherId?: string; className?: string }) {
  const [showing, setShowing] = useState(false)
  return (
    <>
      <button
        type="button"
        onClick={() => setShowing(true)}
        className={cx(
          'press flex h-11 items-center gap-1.5 rounded-card bg-base-950/70 px-4 text-sm font-medium text-white ring-1 ring-white/6 backdrop-blur-sm transition-[background-color,transform] hover:bg-base-950/90',
          className,
        )}
      >
        <PlayIcon className="size-4" />
        Trailer
      </button>
      {showing && <TrailerOverlay videoId={videoId} otherId={otherId} onClose={() => setShowing(false)} />}
    </>
  )
}

const EPISODE_BYTES_GUESS = 1.5 * 1024 ** 3
const MANY_TO_SAVE = 24
const MANY_TO_DOWNLOAD = 26

export function Anime() {
  const { animeId } = useParams()
  const id = Number(animeId)

  const detail = useQuery({
    enabled: Number.isFinite(id) && id !== 0,
    queryKey: ['anime', id],
    queryFn: () => api.get<AnimeDetail>(`/api/anime/${id}`),
    refetchInterval: (q) =>
      q.state.data?.airingDue ? AIRED_RECHECK : untilAiring(q.state.data?.anime.nextAiringEpisode?.airingAt),
  })

  const episodes = useEpisodes(id)
  const extra = useAnimeExtra(id)
  const franchise = useFranchise(id !== 0 ? id : undefined)
  const recommended = useRecommendations(id > 0 ? id : undefined)
  const wide = useMediaQuery('(min-width: 80rem)')
  const prefs = usePrefs(id || undefined)

  const clock = useNow()
  const list = episodes.data?.items ?? []
  const progress = detail.data?.progress ?? 0
  const resume = detail.data?.resume
  const now = clock / 1000
  const following = list.find((e) => e.number > progress)
  const skipFiller = prefs.data?.effective['playback.skip_filler'] === 'true'
  const next = (skipFiller ? list.find((e) => e.number > progress && !passedOver(e)) : undefined) ?? following
  const status = detail.data?.anime.status
  const unreleased = status === 'NOT_YET_RELEASED'
  const premiered = (detail.data?.anime.nextAiringEpisode?.episode ?? 1) > 1
  const film = !!detail.data && isFilm(detail.data.anime) && list.length <= 1
  const known = detail.data?.episodeCount || detail.data?.anime.episodes || 0
  const total = known || (status === 'RELEASING' || status === 'HIATUS' ? 0 : list.length)
  const first = resume?.episode ?? next?.number ?? (Math.min(progress + 1, list.length || progress + 1) || 1)
  const firstLabel = list.find((e) => e.number === first)?.display ?? first
  const finished =
    !resume &&
    (detail.data?.listStatus === 'COMPLETED' || (progress > 0 && total > 0 && progress >= total && !next))
  const unaired = !resume && !finished && !!next?.airDate && next.airDate > now && !inHand(next)
  const notOut =
    !resume &&
    !finished &&
    !unaired &&
    progress === 0 &&
    unreleased &&
    !premiered &&
    (!next || notOutYet(next, clock, unreleased))
  const undated =
    !resume && !finished && !next && progress > 0 && list.length > 0 && (status === 'RELEASING' || status === 'HIATUS')
  const lead: Lead = resume
    ? {
        kind: 'play',
        label: resumeLabel(film ? 'Resume' : `Resume Ep ${firstLabel}`, resume),
        done: resume.duration > 0 ? Math.min(1, resume.position / resume.duration) : undefined,
      }
    : finished
      ? { kind: 'rewatch' }
      : unaired
        ? { kind: 'wait', label: `${film ? 'Out' : `Ep ${next.display} out`} ${whenLabel(next.airDate!, clock).replace('Tomorrow', 'tomorrow')}` }
        : notOut
          ? { kind: 'wait', label: 'Not out yet' }
          : undated
            ? { kind: 'wait', label: `No date for Ep ${progress + 1} yet` }
            : { kind: 'play', label: film ? 'Play' : `Play Ep ${firstLabel}` }
  const choosing = !resume && !!following && passedOver(following) && prefs.isPending
  const ready = !!detail.data && !episodes.isPending && !choosing
  const sequel = finished ? sequelToPlay(id, franchise.data?.seasons ?? []) : undefined
  const sequelAiring = !!sequel && sequel.progress > 0 && sequel.status !== 'FINISHED'
  const sequelList = useEpisodes(sequelAiring ? sequel?.id : undefined)
  const sequelNotOut = notOutNumbers(sequelList.data?.items ?? [], clock)
  const sequelFrom = (sequel?.progress ?? 0) + 1
  const goesOn =
    !!sequel && (!sequelAiring || !!sequelList.data?.items.some((e) => e.number === sequelFrom && !sequelNotOut.has(e.number)))
  const leadReady = ready && !(finished && ((franchise.isPending && franchise.failureCount === 0) || (sequelAiring && sequelList.isPending)))

  const navigate = useNavigate()
  useDocumentTitle(detail.data?.title)
  const rewatch = useSetStatus()
  const [confirmRewatch, setConfirmRewatch] = useState(false)
  const startRewatch = () => {
    if (!confirmRewatch) return setConfirmRewatch(true)
    rewatch.mutate(
      { animeId: id, status: 'REPEATING' },
      { onSuccess: () => navigate(`/watch/${id}/1`) },
    )
  }

  const qc = useQueryClient()
  const mal = detail.data?.malId
  useEffect(() => {
    if (!mal) return
    const cast = qc.getQueryData<{ items?: unknown[] }>(['characters', id])
    const more = qc.getQueryData<object>(['anime-extra', id])
    if (cast && !cast.items?.length) void qc.invalidateQueries({ queryKey: ['characters', id] })
    if (more && !Object.values(more).some(Boolean)) void qc.invalidateQueries({ queryKey: ['anime-extra', id] })
  }, [qc, id, mal])

  useEffect(() => {
    if (!ready || !Number.isFinite(id) || !id || !first || lead.kind !== 'play') return
    void api.post('/api/prepare', { animeId: id, episode: first }).catch(() => {})
  }, [ready, id, first, lead.kind])

  if (!Number.isFinite(id) || id === 0) {
    return <ErrorState error={new Error('Unknown anime')} />
  }
  if (detail.isError && !detail.data) {
    return <ErrorState error={detail.error} retry={() => detail.refetch()} />
  }

  const media = detail.data?.anime
  const cover = media?.coverImage?.extraLarge ?? media?.cover
  const banner = media?.bannerImage
  const art = banner ?? cover
  const roomy = !!art || detail.isPending
  const description = plainText(media?.description ?? media?.Description ?? '')
  const malTrailer = youtubeID(extra.data?.trailer)
  const trailer = (media?.trailer?.site?.toLowerCase() === 'youtube' ? media.trailer.id : undefined) ?? malTrailer
  const otherTrailer = malTrailer !== trailer ? malTrailer : undefined
  const anilist = detail.data?.source === 'anilist' ? id : undefined
  const others = media ? otherTitles(media, detail.data?.title) : []

  return (
    <div className="space-y-8">
      <section className={cx('relative -mx-4 -mt-4 sm:-mx-6', roomy && 'sm:min-h-[26rem]')}>
        {detail.isPending && <div aria-hidden className="aspect-video bg-base-900 sm:hidden" />}
        {art && (
          <div className="relative aspect-video overflow-hidden sm:absolute sm:top-0 sm:right-[calc(50%_-_min(50vw,1425px))] sm:left-[calc(50%_-_min(50vw,1425px))] sm:aspect-auto sm:h-[26rem] min-[1700px]:[mask-image:linear-gradient(to_right,transparent,black_6rem,black_calc(100%-6rem),transparent)]">
            <img
              src={art}
              alt=""
              className={cx(
                'size-full object-cover max-sm:[view-transition-name:show-art]',
                banner ? 'object-center' : 'object-[center_20%] sm:scale-125 sm:opacity-50 sm:blur-2xl',
              )}
            />
            <div className="absolute inset-0 bg-linear-to-t from-base-950 to-transparent to-40% sm:hidden" />
            <div className="absolute inset-0 hidden bg-linear-to-t from-base-950 via-base-950/80 to-base-950/30 sm:block" />
            <div className="absolute inset-0 hidden bg-linear-to-r from-base-950/70 to-transparent sm:block" />
            {trailer && <TrailerButton videoId={trailer} otherId={otherTrailer} className="absolute right-4 bottom-3 z-10 sm:hidden" />}
          </div>
        )}

        <div
          className={cx(
            'relative mx-auto flex max-w-[1600px] flex-col gap-6 px-4 sm:flex-row sm:p-6',
            roomy ? 'pt-1 sm:pt-28' : 'pt-4 sm:pt-8',
          )}
        >
          {art && trailer && <TrailerButton videoId={trailer} otherId={otherTrailer} className="absolute top-4 right-6 z-10 max-sm:hidden" />}
          {detail.isPending ? (
            <Skeleton className="hidden h-72 w-48 shrink-0 rounded-card sm:block" />
          ) : cover ? (
            <img
              src={cover}
              alt=""
              loading="lazy"
              className="hidden h-72 w-48 shrink-0 rounded-card object-cover shadow-lift ring-1 ring-white/6 sm:block sm:[view-transition-name:show-art]"
            />
          ) : null}

          <div className="min-w-0 flex-1 sm:pt-4">
            {detail.isPending ? (
              <Skeleton className="h-9 w-2/3" />
            ) : (
              <h1 className="max-w-4xl font-display text-[26px] leading-[30px] font-bold tracking-tight text-balance text-white sm:text-4xl sm:leading-[1.08] lg:text-5xl lg:leading-[1.05]">
                {detail.data?.title}
              </h1>
            )}
            {others.length > 0 && <p className="mt-1.5 max-w-4xl text-sm text-base-400">{others.join(' · ')}</p>}
            {media && <MetaLine media={media} list={list} delay={detail.data?.delay} repeat={detail.data?.repeat} />}
            {detail.data?.source === 'corpus' && (
              <p className="mt-2 flex flex-wrap items-center gap-2">
                <Badge tone="warning">Limited info: MyAnimeList unreachable</Badge>
                <Button size="sm" onClick={() => void detail.refetch()} disabled={detail.isFetching}>
                  {detail.isFetching ? 'Trying…' : 'Try again'}
                </Button>
              </p>
            )}

            <div className="mt-4 flex flex-col gap-3 sm:mt-5 sm:flex-row sm:flex-wrap sm:items-center sm:gap-2">
              {leadReady && goesOn && !confirmRewatch && (
                <LinkButton
                  to={`/watch/${sequel.id}/${sequelFrom}`}
                  variant="primary"
                  size="lg"
                  title={sequel.title || sequel.english || sequel.romaji}
                  className="font-semibold max-sm:w-full"
                >
                  <PlayIcon />
                  Play next {partName(sequel.format)}
                  {sequelFrom > 1 && ` · Ep ${sequelFrom}`}
                </LinkButton>
              )}
              {!leadReady ? (
                <Skeleton className="h-12 w-full rounded-card sm:h-11 sm:w-56" />
              ) : lead.kind === 'play' ? (
                <LinkButton
                  to={`/watch/${id}/${first}`}
                  variant="primary"
                  size="lg"
                  className="relative overflow-hidden font-semibold max-sm:w-full"
                >
                  <PlayIcon />
                  {lead.label}
                  {lead.done !== undefined && (
                    <span aria-hidden className="absolute inset-x-0 bottom-0 h-[3px] bg-black/25">
                      <span className="block h-full bg-white" style={{ width: `${lead.done * 100}%` }} />
                    </span>
                  )}
                </LinkButton>
              ) : lead.kind === 'rewatch' && confirmRewatch ? (
                <div className="flex flex-wrap items-center gap-2">
                  <ConfirmInline
                    label={rewatch.isPending ? 'Starting…' : film ? 'Start again' : 'Restart from Ep 1'}
                    note="Progress and ticks reset"
                    tone="accent"
                    size="lg"
                    pending={rewatch.isPending}
                    onConfirm={startRewatch}
                    onCancel={() => setConfirmRewatch(false)}
                  />
                </div>
              ) : lead.kind === 'rewatch' ? (
                <Button
                  onClick={startRewatch}
                  title="Marks the show as rewatching, which counts progress from the start again"
                  variant={goesOn ? 'secondary' : 'primary'}
                  size="lg"
                  className="font-semibold max-sm:w-full"
                >
                  <RewatchIcon />
                  {film ? 'Watch again' : 'Rewatch from Ep 1'}
                </Button>
              ) : (
                <p
                  title={progress > 0 ? 'You are caught up. The next episode has not aired yet.' : undefined}
                  className="flex min-h-11 items-center gap-2 text-[15px] font-medium text-sky-300 max-sm:justify-center"
                >
                  <ClockIcon />
                  {lead.label}
                </p>
              )}

              {ready && detail.data ? (
                <div className="grid grid-cols-4 gap-2 sm:flex sm:flex-wrap">
                  <ListAction animeId={id} current={detail.data.listStatus} />
                  <RateAction animeId={id} score={detail.data.score ?? 0} />
                  <FavouriteAction animeId={id} bookmark={detail.data.bookmark} />
                  <DownloadAction
                    animeId={id}
                    episodes={list}
                    unreleased={unreleased}
                    failed={episodes.isError && !episodes.data}
                    retry={() => void episodes.refetch()}
                  />
                </div>
              ) : (
                <div className="grid grid-cols-4 gap-2 sm:flex">
                  {Array.from({ length: 4 }, (_, i) => (
                    <Skeleton key={i} className="h-16 rounded-card sm:h-10 sm:w-28" />
                  ))}
                </div>
              )}
            </div>

            <ShowBetterCopy animeId={id} />
            {description && <Synopsis text={description} />}
            {media && !wide && <FactsLine media={media} />}
            {media?.genres && media.genres.length > 0 && <Genres genres={media.genres} />}
            {trailer && !art && <TrailerButton videoId={trailer} otherId={otherTrailer} className="mt-3 bg-base-800 ring-0 hover:bg-base-750" />}
            {detail.data && !wide && (
              <ThisShowRow
                animeId={id}
                notify={detail.data.notify}
                status={detail.data.listStatus}
                bookmark={detail.data.bookmark}
                sync={detail.data.sync}
              />
            )}
          </div>
        </div>
      </section>

      <div className="xl:grid xl:grid-cols-[minmax(0,1fr)_21.25rem] xl:items-start xl:gap-10">
        <div className="min-w-0 space-y-8">
          {id > 0 && franchise.isError && !franchise.data && (
            <section>
              <h2 className="mb-3 section-title">Seasons</h2>
              <p className="flex flex-wrap items-center gap-3 text-sm text-red-300">
                The seasons couldn't be loaded.
                <Button size="sm" onClick={() => void franchise.refetch()} disabled={franchise.isFetching}>
                  {franchise.isFetching ? 'Trying…' : 'Try again'}
                </Button>
              </p>
            </section>
          )}
          {(franchise.data?.seasons?.length ?? 0) > 1 && (
            <Rail title="Seasons">
              {franchise.data!.seasons.map((season) => (
                <SeasonChip key={season.id} season={season} current={season.id === id} />
              ))}
            </Rail>
          )}

          <RelatedRails entries={franchise.data?.related ?? []} />

          <section>
            <h2 className="mb-3 section-title">Episodes</h2>

            {episodes.isPending ? (
              <Skeleton className="h-80 w-full" />
            ) : episodes.isError && !episodes.data ? (
              <ErrorState error={episodes.error} retry={() => void episodes.refetch()} />
            ) : list.length === 0 ? (
              <div className="surface p-6 text-center">
                <p className="text-sm text-base-400">No episode list for this show yet.</p>
                <LinkButton to={`/watch/${id}/1`} className="mt-3">
                  Try episode 1 anyway
                </LinkButton>
              </div>
            ) : (
              <EpisodeList
                animeId={id}
                episodes={list}
                upNext={lead.kind === 'play' ? first : undefined}
                unreleased={unreleased}
                count={known}
                selectable
              />
            )}
          </section>

          <CharacterRail animeId={id} />
          <ShowCredits animeId={id} />

          {newToYou(recommended.data?.items ?? []).length > 0 && (
            <Rail title={recommended.data?.source === 'genre' ? 'Similar genres' : 'More like this'}>
              {newToYou(recommended.data?.items ?? []).map((anime: DiscoverItem) => (
                <RailItem key={anime.id}>
                  <PosterCard anime={toCard(anime)} />
                </RailItem>
              ))}
            </Rail>
          )}
          {recommended.isError && !recommended.data && (
            <RailFailed title="More like this" retry={() => void recommended.refetch()} />
          )}

          {!wide && (anilist || mal) && (
            <section className="space-y-3">
              <h2 className="section-title">Links</h2>
              <ShowLinks anilist={anilist} mal={mal} className="sm:max-w-xl" />
            </section>
          )}
        </div>

        {wide && detail.data && (
          <aside
            aria-label="This show"
            className="sticky top-[calc(var(--bar,4rem)+1rem)] max-h-[calc(100dvh-var(--bar,4rem)-2rem)] space-y-6 overflow-y-auto surface p-4 scrollbar-thin"
          >
            <section>
              <h2 className="text-base font-semibold text-base-100">This show</h2>
              <ShowSettings
                animeId={id}
                notify={detail.data.notify}
                status={detail.data.listStatus}
                bookmark={detail.data.bookmark}
                sync={detail.data.sync}
              />
            </section>
            <FactList media={detail.data.anime} />
            {(anilist || mal) && (
              <section>
                <h3 className="mb-2 text-sm font-semibold text-base-100">Links</h3>
                <ShowLinks anilist={anilist} mal={mal} tone="bg-base-800 hover:bg-base-750" />
              </section>
            )}
          </aside>
        )}
      </div>
    </div>
  )
}

const TILE =
  'press flex min-h-16 min-w-0 flex-col items-center justify-center gap-1 rounded-card bg-base-800 px-1 py-2 text-center text-[13px] leading-tight font-medium text-base-100 transition-[background-color,color,transform] hover:bg-base-750 focus:outline-hidden focus-visible:ring-2 focus-visible:ring-white focus-visible:ring-offset-2 focus-visible:ring-offset-base-950 disabled:opacity-50 sm:h-10 sm:min-h-0 sm:flex-row sm:gap-1.5 sm:px-4 sm:py-0 sm:text-sm sm:whitespace-nowrap sm:pointer-coarse:min-h-11'

function Tile({
  ref,
  icon,
  label,
  caption,
  wide,
  chevron,
  className,
  ...props
}: ButtonHTMLAttributes<HTMLButtonElement> & {
  ref?: Ref<HTMLButtonElement>
  icon: ReactNode
  label: ReactNode
  caption?: ReactNode
  wide?: ReactNode
  chevron?: boolean
}) {
  return (
    <button ref={ref} type="button" className={cx(TILE, className)} {...props}>
      {icon}
      <span className="max-w-full text-balance wrap-break-word max-[23.5rem]:text-xs sm:hidden">{label}</span>
      {caption && <span className="max-w-full truncate text-xs font-normal text-base-400 sm:hidden">{caption}</span>}
      <span className="hidden items-center gap-1.5 sm:flex">
        {wide ?? label}
        {chevron && <ChevronDown />}
      </span>
    </button>
  )
}

const CHOICE =
  'flex min-h-11 w-full items-center justify-between gap-3 rounded-lg px-3 text-left text-[15px] transition-colors hover:bg-base-700 disabled:opacity-50 sm:min-h-10 sm:text-sm'

function Confirming({ children }: { children: ReactNode }) {
  return (
    <div data-grow="row" className="mt-1 flex flex-wrap items-center gap-2 rounded-lg bg-base-800 px-3 py-2.5 **:data-confirm-note:basis-full **:data-confirm-note:text-[13px] **:data-confirm-note:text-base-300">
      {children}
    </div>
  )
}

function ListAction({ animeId, current }: { animeId: number; current?: string }) {
  const [open, setOpen] = useState(false)
  const trigger = useRef<HTMLButtonElement>(null)
  const setStatus = useSetStatus({ inline: true })
  const remove = useRemoveStatus()
  const [confirm, setConfirm] = useState<'rewatch' | 'remove' | null>(null)
  const active = LIST_STATUSES.find((s) => s.value === current)
  const close = () => {
    setOpen(false)
    setConfirm(null)
  }
  const choose = (status: ListStatus) => {
    if (status === 'REPEATING' && current !== 'REPEATING') return setConfirm('rewatch')
    setConfirm(null)
    remove.reset()
    setStatus.mutate({ animeId, status }, { onSuccess: close })
  }
  const error = setStatus.error ?? remove.error
  const failed = useEffectEvent((e: Error) => {
    if (!open) toast(`Couldn't change your list: ${e.message}`)
  })
  useEffect(() => {
    if (error) failed(error)
  }, [error])

  return (
    <>
      <Tile
        ref={trigger}
        icon={<BookmarkIcon filled={!!active} />}
        label={active?.label ?? 'Add to list'}
        chevron
        aria-label={active ? `Listed as ${active.label}` : 'Add to list'}
        aria-haspopup="dialog"
        aria-expanded={open}
        onClick={() => {
          setConfirm(null)
          setStatus.reset()
          remove.reset()
          setOpen(true)
        }}
      />
      <PopSheet open={open} onClose={close} title="Your list" anchor={trigger} width={256}>
        <div role="menu" aria-label="Your list" onKeyDown={walkMenu}>
          {LIST_STATUSES.map((status) => (
            <button
              key={status.value}
              type="button"
              role="menuitemradio"
              aria-checked={status.value === current}
              disabled={setStatus.isPending}
              onClick={() => choose(status.value)}
              className={cx(CHOICE, status.value === current ? 'text-accent-300' : 'text-base-100')}
            >
              {status.label}
              {status.value === current && <CheckIcon />}
            </button>
          ))}
        </div>
        {confirm === 'rewatch' && (
          <Confirming>
            <ConfirmInline
              note="Progress and ticks reset"
              label={setStatus.isPending ? 'Starting…' : 'Rewatch'}
              tone="accent"
              size="sm"
              pending={setStatus.isPending}
              onConfirm={() => {
                remove.reset()
                setStatus.mutate({ animeId, status: 'REPEATING' }, { onSuccess: close })
              }}
              onCancel={() => setConfirm(null)}
            />
          </Confirming>
        )}
        {current &&
          (confirm === 'remove' ? (
            <Confirming>
              <ConfirmInline
                note={<RemoveNote />}
                label={remove.isPending ? 'Removing…' : 'Remove'}
                size="sm"
                pending={remove.isPending}
                onConfirm={() => {
                  setStatus.reset()
                  remove.mutate(animeId, { onSuccess: close })
                }}
                onCancel={() => setConfirm(null)}
              />
            </Confirming>
          ) : (
            <button type="button" onClick={() => setConfirm('remove')} className={cx(CHOICE, 'mt-1 text-red-300 hover:bg-recap/15')}>
              Remove from list
            </button>
          ))}
        {error && (
          <p className="mt-1 flex flex-wrap items-center gap-2 px-3 py-2 text-sm text-red-300">
            {error.message}
            <Button
              size="sm"
              onClick={() =>
                setStatus.isError && setStatus.variables
                  ? setStatus.mutate(setStatus.variables, { onSuccess: close })
                  : remove.mutate(animeId, { onSuccess: close })
              }
            >
              Try again
            </Button>
          </p>
        )}
      </PopSheet>
    </>
  )
}

function RateAction({ animeId, score }: { animeId: number; score: number }) {
  const qc = useQueryClient()
  const [saved, setSaved] = useState(false)
  const sheet = useRef<HTMLDivElement>(null)
  const set = useMutation({
    meta: { inline: true },
    mutationFn: (value: number) => api.post('/api/score', { animeId, score: value }),
    onMutate: () => setSaved(false),
    onSuccess: () => {
      setSaved(true)
      refreshListState(qc)
    },
    onError: (e) => {
      if (!sheet.current) toast(`Couldn't save your score: ${e.message}`)
    },
  })
  const resetScore = set.reset
  const landed = set.isSuccess && set.variables === score
  useEffect(() => {
    if (landed) resetScore()
  }, [landed, resetScore])
  const shown = set.isError || set.variables === undefined ? score : set.variables
  const [open, setOpen] = useState(false)
  const trigger = useRef<HTMLButtonElement>(null)

  return (
    <>
      <Tile
        ref={trigger}
        icon={<StarIcon filled={shown > 0} />}
        label={shown > 0 ? `${scoreText(shown)}/10` : 'Rate'}
        aria-label={shown > 0 ? `Your score: ${scoreText(shown)} out of 10` : 'Rate, not rated yet'}
        aria-haspopup="dialog"
        aria-expanded={open}
        onClick={() => setOpen(true)}
      />
      <PopSheet open={open} onClose={() => setOpen(false)} title="Your score" anchor={trigger} width={340}>
        <div ref={sheet} className="sm:p-1">
          <StarRating
            value={shown}
            onChange={(n) => set.mutate(n)}
            size="lg"
            note={<ScoreSync score={shown} saving={set.isPending} saved={saved} failed={set.isError ? set.error.message : undefined} />}
          />
          <Button variant="primary" className="mt-3 w-full" onClick={() => setOpen(false)}>
            Done
          </Button>
        </div>
      </PopSheet>
    </>
  )
}

function useSetBookmark(animeId: number, shown?: () => boolean) {
  const qc = useQueryClient()
  return useMutation({
    meta: { inline: !!shown },
    mutationFn: (b: Partial<Bookmark>) => api.post('/api/bookmarks', { animeId, ...b }),
    onMutate: async (b) => {
      await qc.cancelQueries({ queryKey: ['anime', animeId] })
      const before = qc.getQueryData<{ bookmark?: Bookmark }>(['anime', animeId])
      if (before) qc.setQueryData(['anime', animeId], { ...before, bookmark: { ...before.bookmark, ...b } })
      return { before }
    },
    onError: (e, _b, context) => {
      if (context?.before) qc.setQueryData(['anime', animeId], context.before)
      if (shown && !shown()) toast(`Couldn't save your note: ${e.message}`)
    },
    onSettled: (_r, _e, b) => {
      void qc.invalidateQueries({ queryKey: ['anime', animeId] })
      void qc.invalidateQueries({ queryKey: ['library'] })
      void qc.invalidateQueries({ queryKey: ['hidden'] })
      if ('favourite' in b) void qc.invalidateQueries({ queryKey: ['home'] })
    },
  })
}

function FavouriteAction({ animeId, bookmark }: { animeId: number; bookmark?: Bookmark }) {
  const set = useSetBookmark(animeId)
  const on = !!bookmark?.favourite
  return (
    <Tile
      icon={<HeartIcon filled={on} />}
      label="Favourite"
      aria-pressed={on}
      title={on ? 'Remove from favourites' : 'Add to favourites'}
      disabled={set.isPending}
      onClick={() => set.mutate({ favourite: !on })}
    />
  )
}

const OPTION =
  'flex min-h-14 w-full items-center gap-3 rounded-lg px-3 py-2 text-left transition-colors hover:bg-base-700 disabled:opacity-50'

const lowerFirst = (words: string) => words.charAt(0).toLowerCase() + words.slice(1)

function DownloadAction({
  animeId,
  episodes,
  unreleased,
  failed,
  retry,
}: {
  animeId: number
  episodes: Episode[]
  unreleased: boolean
  failed: boolean
  retry: () => void
}) {
  const qc = useQueryClient()
  const clock = useNow()
  const queue = useDownloadQueue()
  const downloads = useDownloads()
  const room = useDriveRoom()
  const access = useAccess()
  const [open, setOpen] = useState(false)
  const [step, setStep] = useState<'choose' | 'space' | 'stop' | 'save'>('choose')
  const [note, setNote] = useState<string | null>(null)
  const trigger = useRef<HTMLButtonElement>(null)

  const waiting = queue.data?.waiting?.[String(animeId)] ?? 0
  const waitingFor = notOutNumbers(episodes, clock)
  const aired = episodes.filter((e) => !waitingFor.has(e.number) && !notOutYet(e, clock, unreleased))
  const inLine = new Set(
    (queue.data?.items ?? []).filter((q) => q.animeId === animeId && q.state !== 'failed').map((q) => q.episode),
  )
  const sections = useMemo(
    () => sortDownloads(downloads.data?.items ?? [], queue.data?.items ?? []),
    [downloads.data, queue.data],
  )
  const numbers = (rows: { animeId?: number; episodes: string[] }[]) =>
    rows.filter((d) => d.animeId === animeId).flatMap((d) => d.episodes.map(Number))
  const whole = new Set(numbers(sections.finished))
  const going = new Set(numbers([...sections.active, ...sections.held]).filter((n) => !whole.has(n)))
  const begun = new Set(
    [
      ...numbers(sections.ahead),
      ...sections.failed.filter((q) => q.animeId === animeId && q.torrent).map((q) => q.episode),
    ].filter((n) => !whole.has(n)),
  )
  const missing = aired.filter(
    (e) => !e.local && !inLine.has(e.number) && !going.has(e.number) && (!e.onDisk || begun.has(e.number)),
  )
  const unfinished = aired.filter((e) => !e.local && !inLine.has(e.number) && going.has(e.number)).length
  const unwatched = missing.filter((e) => !e.watched)
  const { on: noFiller, set: setNoFiller } = useNoFiller(animeId)
  const wanted = unwatched.length ? unwatched : missing
  const fillers = wanted.filter(passedOver)
  const canSkip = fillers.length > 0 && (noFiller || fillers.length < wanted.length)
  const toDownload = (noFiller ? wanted.filter((e) => !passedOver(e)) : wanted).map((e) => e.number)
  const onlyFiller = fillers.length > 0 && toDownload.length === 0
  const what =
    toDownload.length === 1
      ? '1 episode'
      : noFiller && fillers.length > 0
        ? `${toDownload.length} non-filler`
        : toDownload.length < missing.length
          ? `${toDownload.length} unwatched`
          : `all ${toDownload.length}`
  const sized = byEpisode(downloads.data?.items ?? []).filter(
    (d) => d.animeId === animeId && d.episodes.length > 0 && d.totalBytes > 0,
  )
  const perEpisode = sized.length
    ? sized.reduce((n, d) => n + d.totalBytes / d.episodes.length, 0) / sized.length
    : EPISODE_BYTES_GUESS
  const need = toDownload.length * perEpisode
  const free = room.data?.freeBytes
  const wontFit = free != null && need > free
  const asks = wontFit || toDownload.length > MANY_TO_DOWNLOAD || (canSkip && !noFiller)
  const guest = !!access.data && !access.data.host
  const hasStory = aired.some((e) => !passedOver(e))
  const savable = noFiller && hasStory ? aired.filter((e) => !passedOver(e)) : aired
  const unseen = savable.filter((e) => !e.watched)
  const { saved, jobs } = useSaved()
  const device = useDeviceWord()
  const here = new Set([...saved, ...jobs].map((e) => savedKey(e.animeId, e.episode)))
  const toSave = (unseen.length ? unseen : savable).map((e) => e.number).filter((n) => !here.has(savedKey(animeId, n)))
  const why = guest ? cannotSave() : null

  const close = () => {
    setOpen(false)
    setStep('choose')
  }
  const refresh = () => refreshDownloads(qc)
  const downloadAll = useMutation({
    meta: { inline: true },
    mutationFn: () => api.post<{ queued: number }>('/api/download/episodes', { animeId, episodes: toDownload }),
    onSuccess: refresh,
  })
  const cancelAll = useMutation({
    mutationFn: () => api.del(`/api/download/all/${animeId}`),
    onSuccess: refresh,
  })
  const queueAll = () =>
    downloadAll.mutate(undefined, {
      onSuccess: close,
      onError: () => {
        setStep('choose')
        setOpen(true)
      },
    })
  const saveAll = () => {
    saveEpisodes(toSave.map((episode) => ({ animeId, episode })))
    setNote(`Saving ${toSave.length} to this ${device}: see Downloads, This ${device}`)
    setStep('choose')
  }
  const start = () => (asks ? setStep('space') : queueAll())
  const back = () => (guest || waiting > 0 ? setStep('choose') : close())
  const press = () => {
    setNote(null)
    downloadAll.reset()
    if (!guest && waiting > 0) setStep('choose')
    else if (!guest && toDownload.length > 0) {
      if (!asks) return queueAll()
      setStep('space')
    } else setStep('choose')
    setOpen(true)
  }

  const idle = waiting === 0 && toDownload.length === 0
  const partly = idle && unfinished > 0
  const done = idle && aired.length > 0 && unfinished === 0 && !onlyFiller
  const wideLabel = downloadAll.isPending
    ? 'Queuing…'
    : waiting > 0
      ? `${waiting} queued`
      : toDownload.length > 0
        ? `Download ${what}`
        : partly
          ? `${unfinished} unfinished`
          : onlyFiller
            ? 'Only filler left'
            : done
              ? 'All on the PC'
              : failed
                ? "Couldn't load"
                : episodes.length > 0
                  ? 'Nothing out yet'
                  : 'No episodes yet'
  const caption = downloadAll.isPending ? (
    'Queuing…'
  ) : waiting > 0 ? (
    `${waiting} queued`
  ) : toDownload.length > 0 ? (
    what.charAt(0).toUpperCase() + what.slice(1)
  ) : partly ? (
    `${unfinished} unfinished`
  ) : onlyFiller ? (
    'Only filler'
  ) : done ? (
    <span className="text-emerald-300">All on PC</span>
  ) : failed ? (
    "Couldn't load"
  ) : episodes.length > 0 ? (
    'Not out yet'
  ) : (
    'No episodes'
  )
  const fillerSwitch = canSkip && (
    <button type="button" role="switch" aria-checked={noFiller} onClick={() => setNoFiller(!noFiller)} className={OPTION}>
      <span className="min-w-0 flex-1">
        <span className="block text-sm font-medium text-base-100">No filler</span>
        <span className="block text-[13px] text-base-400">
          {noFiller ? 'Leaves out' : 'Would leave out'} {fillers.length.toLocaleString()} episode{fillers.length === 1 ? '' : 's'}
        </span>
      </span>
      <SwitchTrack on={noFiller} />
    </button>
  )

  return (
    <>
      <Tile
        ref={trigger}
        icon={done ? <CheckIcon className="size-6 shrink-0 text-emerald-300 sm:size-4" /> : <DownloadIcon />}
        label={<span className={cx(idle && !done && 'text-base-400')}>Download</span>}
        caption={caption}
        wide={
          idle && !done ? (
            <>
              <span className="text-base-400">Download</span>
              <span className="font-normal text-base-400">{wideLabel}</span>
            </>
          ) : (
            wideLabel
          )
        }
        aria-label={wideLabel.startsWith('Download') ? wideLabel : `Download, ${lowerFirst(wideLabel)}`}
        aria-haspopup={guest || waiting > 0 || asks || idle ? 'dialog' : undefined}
        disabled={downloadAll.isPending}
        onClick={press}
      />
      <PopSheet open={open} onClose={close} title="Download" anchor={trigger} width={320}>
        {step === 'space' && toDownload.length > 0 ? (
          <div className="flex flex-wrap items-center gap-2 sm:p-1.5">
            {fillerSwitch}
            <ConfirmInline
              tone="accent"
              label={downloadAll.isPending ? 'Queuing…' : wontFit ? 'Download anyway' : `Download ${toDownload.length}`}
              note={`${toDownload.length === 1 ? 'It needs' : `These ${toDownload.length} need`} about ${bytes(need)}${free == null ? '' : `, and ${room.data?.drive || 'the drive'} has ${bytes(free)} free`}.`}
              pending={downloadAll.isPending}
              onConfirm={queueAll}
              onCancel={back}
            />
          </div>
        ) : step === 'save' ? (
          <div className="flex flex-wrap items-center gap-2 sm:p-1.5">
            <ConfirmInline
              tone="accent"
              label={`Save ${toSave.length}`}
              note={`About ${bytes(toSave.length * perEpisode)} at full quality. The PC downloads the ones it doesn't have.`}
              onConfirm={saveAll}
              onCancel={() => setStep('choose')}
            />
          </div>
        ) : step === 'stop' ? (
          <div className="flex flex-wrap items-center gap-2 sm:p-1.5">
            <ConfirmInline
              label={cancelAll.isPending ? 'Stopping…' : `Stop ${waiting === 1 ? 'the download' : `${waiting} downloads`}`}
              note="The one in progress too"
              pending={cancelAll.isPending}
              onConfirm={() => cancelAll.mutate(undefined, { onSettled: close })}
              onCancel={back}
            />
          </div>
        ) : (
          <div className="space-y-1">
            {waiting > 0 ? (
              <div className="space-y-2 px-3 py-2">
                <div className="flex items-center gap-3">
                  <DownloadIcon className="size-5 shrink-0 text-base-300" />
                  <span className="min-w-0 flex-1">
                    <span className="block text-sm font-medium text-base-100">{waiting} queued on the PC</span>
                    {queue.data?.paused && <span className="block text-[13px] text-amber-300">Downloads are paused</span>}
                  </span>
                </div>
                <div className="flex flex-wrap gap-2 pl-8">
                  <LinkButton to="/downloads" size="sm">
                    Open Downloads
                  </LinkButton>
                  <Button size="sm" onClick={() => setStep('stop')}>
                    Stop
                  </Button>
                </div>
              </div>
            ) : null}
            {fillerSwitch}
            {onlyFiller && !partly ? (
              waiting === 0 && <p className="px-3 py-2 text-sm text-base-400">Only filler isn't on the PC.</p>
            ) : waiting > 0 && toDownload.length === 0 ? null : toDownload.length > 0 ? (
              <button type="button" onClick={start} disabled={downloadAll.isPending} className={OPTION}>
                <DownloadIcon className="size-5 shrink-0 text-base-300" />
                <span className="min-w-0 flex-1">
                  <span className="block text-sm font-medium text-base-100">
                    {downloadAll.isPending ? 'Queuing…' : `Download ${what} to the PC`}
                  </span>
                  <span className="block text-[13px] text-base-400">About {bytes(need)}</span>
                </span>
              </button>
            ) : partly ? (
              <Link to="/downloads" className={OPTION}>
                <DownloadIcon className="size-5 shrink-0 text-base-300" />
                <span className="min-w-0 flex-1">
                  <span className="block text-sm font-medium text-base-100">
                    {unfinished === 1 ? '1 episode is' : `${unfinished} episodes are`} not finished yet
                  </span>
                  <span className="block text-[13px] text-base-400">Open Downloads</span>
                </span>
              </Link>
            ) : failed ? (
              <p className="flex flex-wrap items-center gap-2 px-3 py-2 text-sm text-base-400">
                Couldn't load the episodes.
                <Button size="sm" onClick={retry}>
                  Try again
                </Button>
              </p>
            ) : done ? (
              <Link to="/downloads" className={OPTION}>
                <CheckIcon className="size-5 shrink-0 text-emerald-300" />
                <span className="min-w-0 flex-1">
                  <span className="block text-sm font-medium text-base-100">Every episode out is on the PC</span>
                  <span className="block text-[13px] text-base-400">Open Downloads</span>
                </span>
              </Link>
            ) : (
              <p className="px-3 py-2 text-sm text-base-400">
                {episodes.length > 0
                  ? 'Nothing is out yet. Auto-download in This show gets each episode as it comes out.'
                  : 'Yoru has no episode list for this show yet.'}
              </p>
            )}

            {guest &&
              aired.length > 0 &&
              (why ? (
                <Link to="/saved" className={OPTION}>
                  <DeviceIcon className="size-5 shrink-0 text-base-400" />
                  <span className="min-w-0 flex-1">
                    <span className="block text-sm font-medium text-base-400">Save to this device</span>
                    <span className="block text-[13px] text-base-400">{why}</span>
                  </span>
                </Link>
              ) : toSave.length === 0 ? (
                <Link to="/saved" className={OPTION}>
                  <DeviceIcon className="size-5 shrink-0 text-base-300" />
                  <span className="min-w-0 flex-1">
                    <span className="block text-sm font-medium text-base-100">Saved or saving on this {device}</span>
                    <span className="block text-[13px] text-base-400">Open Downloads</span>
                  </span>
                </Link>
              ) : (
                <button
                  type="button"
                  className={OPTION}
                  onClick={() => (toSave.length > MANY_TO_SAVE ? setStep('save') : saveAll())}
                >
                  <DeviceIcon className="size-5 shrink-0 text-base-300" />
                  <span className="min-w-0 flex-1">
                    <span className="block text-sm font-medium text-base-100">
                      Save {toSave.length === 1 ? '1 episode' : toSave.length} to this device
                    </span>
                    <span className="block text-[13px] text-base-400">Watch with the PC off</span>
                  </span>
                </button>
              ))}

            {note && <p className="px-3 py-2 text-sm text-base-300">{note}</p>}
            {downloadAll.isError && (
              <p className="flex flex-wrap items-center gap-2 px-3 py-2 text-sm text-red-300">
                {downloadAll.error.message}
                <Button size="sm" onClick={start}>
                  Try again
                </Button>
              </p>
            )}
          </div>
        )}
      </PopSheet>
    </>
  )
}

function ShowLinks({
  anilist,
  mal,
  tone = 'bg-base-900 hover:bg-base-800',
  className,
}: {
  anilist?: number
  mal?: number
  tone?: string
  className?: string
}) {
  const links = [
    anilist ? { name: 'AniList', href: `https://anilist.co/anime/${anilist}` } : null,
    mal ? { name: 'MyAnimeList', href: `https://myanimelist.net/anime/${mal}` } : null,
  ].filter((l) => l !== null)
  if (links.length === 0) return null
  return (
    <ul className={cx('space-y-1.5', className)}>
      {links.map((l) => (
        <li key={l.name}>
          <a
            href={l.href}
            target="_blank"
            rel="noreferrer"
            className={cx(
              'flex min-h-11 items-center justify-between gap-3 rounded-card px-4 text-sm font-medium text-base-100 transition-colors',
              tone,
            )}
          >
            {l.name}
            <span aria-hidden className="text-base-400">
              ↗
            </span>
          </a>
        </li>
      ))}
    </ul>
  )
}

const BECAUSE: Record<string, string> = {
  watching: "On because it's on Watching",
  followed: 'On',
  auto: 'On with auto-download',
}

const autoDownloadOff = (notify?: FollowState, status?: string) =>
  !!notify && !notify.tracked && (status === 'COMPLETED' || status === 'DROPPED')

function autoDownloads(prefs?: Prefs, notify?: FollowState, status?: string) {
  const key = 'autodownload.enabled'
  if (prefs?.effective[key] !== 'true' || autoDownloadOff(notify, status)) return false
  return !notify || !!notify.tracked || prefs.overrides?.[key] === 'true'
}

function ThisShowRow({
  animeId,
  notify,
  status,
  bookmark,
  sync,
}: {
  animeId: number
  notify?: FollowState
  status?: string
  bookmark?: Bookmark
  sync?: AnimeDetail['sync']
}) {
  const prefs = usePrefs(animeId)
  const [open, setOpen] = useState(false)
  const allOff = useAlertsOff()
  const words = [
    notify && (allOff ? 'Alerts off in Settings' : notify.on ? 'Alerts on' : 'Alerts off'),
    prefs.data && (autoDownloads(prefs.data, notify, status) ? 'Auto-download on' : 'Auto-download off'),
    notify?.wanted ? `Ep ${notify.wanted} downloads when out` : null,
  ]
    .filter(Boolean)
    .join(' · ')

  return (
    <>
      <button
        type="button"
        aria-haspopup="dialog"
        onClick={() => setOpen(true)}
        className="press mt-4 flex min-h-14 w-full items-center gap-3 surface px-4 py-2.5 text-left transition-[background-color,transform] hover:bg-base-800 sm:max-w-xl"
      >
        <BellIcon on={!!notify?.on && !allOff} />
        <span className="min-w-0 flex-1">
          <span className="block text-[15px] font-medium text-base-100 sm:text-sm">This show</span>
          <span className="block text-[13px] text-base-400">{words || 'Alerts, auto-download, release groups, your note'}</span>
          {bookmark?.note && <span className="block truncate text-[13px] text-base-400">Note: {bookmark.note}</span>}
        </span>
        <span className="flex shrink-0 items-center gap-0.5 text-sm font-medium text-accent-300">
          Change
          <ChevronRight />
        </span>
      </button>
      <Sheet open={open} onClose={() => setOpen(false)} title="This show">
        <ShowSettings animeId={animeId} notify={notify} status={status} bookmark={bookmark} sync={sync} />
      </Sheet>
    </>
  )
}

function ShowSettings({
  animeId,
  notify,
  status,
  bookmark,
  sync,
}: {
  animeId: number
  notify?: FollowState
  status?: string
  bookmark?: Bookmark
  sync?: AnimeDetail['sync']
}) {
  const prefs = usePrefs(animeId)
  return (
    <>
      <div className="divide-y divide-line">
        {notify && <NotifyMe animeId={animeId} state={notify} />}
        <AutoDownload animeId={animeId} notify={notify} status={status} />
        <SkipFiller animeId={animeId} />
        <ShowGroups animeId={animeId} />
      </div>
      {prefs.isError && !prefs.data && (
        <p className="flex flex-wrap items-center gap-2 py-2 text-sm text-red-300">
          Couldn't load this show's settings.
          <Button size="sm" onClick={() => void prefs.refetch()}>
            Try again
          </Button>
        </p>
      )}
      <Note animeId={animeId} bookmark={bookmark} />
      <SyncNote sync={sync} />
    </>
  )
}

function ShowRow({ label, hint, control, children }: { label: string; hint?: ReactNode; control: ReactNode; children?: ReactNode }) {
  return (
    <div className="pb-1">
      <label className="flex min-h-14 cursor-pointer items-center justify-between gap-4 py-2">
        <span className="min-w-0">
          <span className="block text-[15px] text-base-100 sm:text-sm">{label}</span>
          {hint && <span className="mt-0.5 block text-[13px] text-base-400">{hint}</span>}
        </span>
        <ControlLabel value={label}>{control}</ControlLabel>
      </label>
      {children}
    </div>
  )
}

function ShowSubRow({ children }: { children: ReactNode }) {
  return (
    <div className="mb-2 flex flex-wrap items-center justify-between gap-x-4 gap-y-2 rounded-lg bg-base-800 px-3 py-2 text-sm text-base-300">
      {children}
    </div>
  )
}

function NotifyMe({ animeId, state }: { animeId: number; state: FollowState }) {
  const qc = useQueryClient()
  const set = useSetNotify(animeId)
  const unwant = useMutation({
    meta: { inline: true },
    mutationFn: () => api.post<FollowState>(`/api/anime/${animeId}/want`, { episode: 0 }),
    onSuccess: (next) => applyFollow(qc, animeId, next),
  })
  const allOff = useAlertsOff()
  const words = allOff
    ? 'Off for every show in Settings'
    : state.on
      ? (BECAUSE[state.because ?? ''] ?? 'On')
      : (whyNoAlerts('This show', state) ?? 'Off')
  const error = set.error ?? unwant.error

  return (
    <ShowRow
      label="Alert me about new episodes"
      hint={words}
      control={<Switch on={state.on} onChange={(on) => set.mutate(on)} busy={set.isPending} />}
    >
      {allOff && (
        <ShowSubRow>
          Alerts are off in Settings
          <LinkButton to="/settings?tab=Notifications" size="sm">
            Turn alerts on
          </LinkButton>
        </ShowSubRow>
      )}
      {state.wanted ? (
        <ShowSubRow>
          Episode {state.wanted} downloads when it's out
          <Button size="sm" onClick={() => unwant.mutate()} disabled={unwant.isPending}>
            Cancel
          </Button>
        </ShowSubRow>
      ) : null}
      {error && (
        <p className="mb-2 flex flex-wrap items-center gap-2 text-sm text-red-300">
          {error.message}
          <Button
            size="sm"
            onClick={() => (set.isError ? set.mutate(set.variables ?? !state.on) : unwant.mutate())}
          >
            Try again
          </Button>
        </p>
      )}
    </ShowRow>
  )
}

function ShowBetterCopy({ animeId }: { animeId: number }) {
  const offer = useOffers(animeId)[0]
  if (!offer) return null
  return <BetterCopyOffer offer={offer} showTitle={false} className="surface mt-4 p-3 sm:max-w-xl" />
}

function AutoDownload({ animeId, notify, status }: { animeId: number; notify?: FollowState; status?: string }) {
  const prefs = usePrefs(animeId)
  const everywhere = usePrefs().data?.effective
  const setPref = useSetPref()

  const on = autoDownloads(prefs.data, notify, status)
  const never = autoDownloadOff(notify, status)
  if (!prefs.data) return null

  return (
    <ShowRow
      label="Auto-download new episodes"
      hint={
        never
          ? `This show is marked ${statusLabel(status)}, so nothing is downloaded.`
          : "Each one is queued as soon as it's out."
      }
      control={
        <Switch
          on={on}
          onChange={(next) => setPref.mutate({ animeId, key: 'autodownload.enabled', value: String(next) })}
          disabled={never}
          busy={setPref.isPending}
        />
      }
    >
      {on && (
        <ShowSubRow>
          Wait for a better release
          <WaitSelect
            value={prefs.data.overrides?.['autodownload.wait_hours'] ?? ''}
            inherit={everywhere?.['autodownload.wait_hours'] ?? '0'}
            onChange={(value) => setPref.mutate({ animeId, key: 'autodownload.wait_hours', value })}
          />
        </ShowSubRow>
      )}
    </ShowRow>
  )
}

function SkipFiller({ animeId }: { animeId: number }) {
  const prefs = usePrefs(animeId)
  const episodes = useEpisodes(animeId)
  const setPref = useSetPref()
  if (!prefs.data || !episodes.data?.items.some(passedOver)) return null
  return (
    <ShowRow
      label="Skip filler and recaps"
      hint="In auto-download, download ahead and Next."
      control={
        <Switch
          on={prefs.data.effective['playback.skip_filler'] === 'true'}
          onChange={(next) => {
            followSkipSetting(animeId)
            setPref.mutate({ animeId, key: 'playback.skip_filler', value: String(next) })
          }}
          busy={setPref.isPending}
        />
      }
    />
  )
}

function parseGroups(raw: string | undefined): string[] {
  try {
    const parsed = JSON.parse(raw || '[]')
    return Array.isArray(parsed) ? parsed : []
  } catch {
    return []
  }
}

const SHOW_LISTS = [
  { key: 'release.prefer_groups', label: 'Prefer groups', short: 'Prefer', fallback: 'SubsPlease' },
  { key: 'release.avoid_groups', label: 'Avoid groups', short: 'Avoid', fallback: 'A group' },
  { key: 'release.exclude_terms', label: 'Exclude words', short: 'Exclude', fallback: 'x265 mini' },
] as const

function ShowGroups({ animeId }: { animeId: number }) {
  const prefs = usePrefs(animeId)
  const everywhere = usePrefs().data?.effective
  const [open, setOpen] = useState(false)
  if (!prefs.data) return null

  const set = SHOW_LISTS.map((l) => ({ ...l, own: parseGroups(prefs.data.overrides?.[l.key]) })).filter((l) => l.own.length > 0)
  const summary = set.length
    ? set.map((l) => `${l.short} ${l.own.join(', ')}`).join(' · ')
    : 'Your choices from Settings'
  return (
    <ShowRow
      label="Release groups"
      hint={summary}
      control={
        <Button size="sm" onClick={() => setOpen((v) => !v)} aria-expanded={open} aria-label="Edit release groups">
          {open ? 'Done' : 'Edit'}
        </Button>
      }
    >
      {open && (
        <div data-grow="row" className="mb-2 space-y-2">
          {SHOW_LISTS.map((l) => (
            <ShowList
              key={l.key}
              animeId={animeId}
              setting={l.key}
              label={l.label}
              own={parseGroups(prefs.data.overrides?.[l.key])}
              inherited={parseGroups(everywhere?.[l.key])}
              fallback={l.fallback}
            />
          ))}
        </div>
      )}
    </ShowRow>
  )
}

function ShowList({
  animeId,
  setting,
  label,
  own,
  inherited,
  fallback,
}: {
  animeId: number
  setting: string
  label: string
  own: string[]
  inherited: string[]
  fallback: string
}) {
  const setPref = useSetPref()
  const saved = own.join(', ')
  const [text, setText] = useState(saved)
  const [shown, setShown] = useState(saved)
  const [lost, setLost] = useState<string | null>(null)
  const [focused, setFocused] = useState(false)
  if (shown !== saved && !focused) {
    setShown(saved)
    setText(lost ?? saved)
  }

  const sent = useRef<string | null>(null)
  const forget = () => {
    sent.current = null
  }
  const save = () => {
    const items = text.split(',').map((g) => g.trim()).filter(Boolean)
    const value = items.join(',')
    if (value === own.join(',') || value === sent.current) return
    sent.current = value
    setLost(null)
    setPref.mutate(
      { animeId, key: setting, value: items.length > 0 ? JSON.stringify(items) : '' },
      {
        onSettled: forget,
        onError: () => {
          setLost(text)
          setText((now) => (now === saved ? text : now))
        },
      },
    )
  }
  const leave = useEffectEvent(save)
  useEffect(() => () => leave(), [])
  const id = `${setting}-${animeId}`

  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5 text-sm text-base-300">
      <label htmlFor={id} className="w-28 shrink-0">
        {label}
      </label>
      <TextInput
        id={id}
        value={text}
        onChange={(e) => {
          setText(e.target.value)
          setLost(null)
        }}
        onFocus={() => setFocused(true)}
        onBlur={() => {
          setFocused(false)
          save()
        }}
        onKeyDown={saveOnEnter}
        placeholder={inherited.length > 0 ? inherited.join(', ') : fallback}
        className="min-w-40 flex-1"
      />
      <SaveHint state={setPref} />
      {own.length > 0 && (
        <button
          type="button"
          onClick={() => {
            setText('')
            setLost(null)
            sent.current = ''
            setPref.mutate({ animeId, key: setting, value: '' }, { onSettled: forget })
          }}
          className="tap relative text-base-400 transition-colors hover:text-base-100"
        >
          Clear
        </button>
      )}
      {own.length > 0 && inherited.length > 0 && (
        <p className="basis-full text-[13px] text-base-400">Replaces your general list: {inherited.join(', ')}</p>
      )}
    </div>
  )
}

function Note({ animeId, bookmark }: { animeId: number; bookmark?: Bookmark }) {
  const box = useRef<HTMLDivElement>(null)
  const set = useSetBookmark(animeId, () => !!box.current)
  const saved = bookmark?.note ?? ''
  const [text, setText] = useState(saved)
  const [open, setOpen] = useState(!!saved)
  const [shown, setShown] = useState(saved)
  const [lost, setLost] = useState<string | null>(null)
  const [focused, setFocused] = useState(false)
  if (shown !== saved && !focused) {
    setShown(saved)
    setText(lost ?? saved)
  }

  const sent = useRef<string | null>(null)
  const save = () => {
    if (text === saved || text === sent.current || (!text.trim() && !saved)) return
    sent.current = text
    setLost(null)
    set.mutate(
      { note: text },
      {
        onSettled: () => {
          sent.current = null
        },
        onError: () => {
          setLost(text)
          setText((now) => (now === saved ? text : now))
        },
      },
    )
  }
  const leave = useEffectEvent(save)
  useEffect(() => () => leave(), [])
  const id = `note-${animeId}`
  const empty = !text.trim() && !saved
  const close = () => {
    setText(saved)
    setLost(null)
    if (!saved) setOpen(false)
  }

  if (!open && !saved) {
    return (
      <Button size="sm" className="mt-3" onClick={() => setOpen(true)}>
        <PencilIcon />
        Add a note
      </Button>
    )
  }
  return (
    <div ref={box} className="mt-3 space-y-1">
      <div className="flex items-center justify-between gap-2">
        <label htmlFor={id} className="block text-[13px] font-semibold text-base-400">
          Your note
        </label>
        {empty && (
          <button
            type="button"
            onMouseDown={(e) => e.preventDefault()}
            onClick={close}
            aria-label="Close the note"
            className="tap relative grid size-6 place-items-center rounded-full text-base-400 transition-colors hover:bg-base-800 hover:text-base-100"
          >
            <svg viewBox="0 0 24 24" className="size-4" aria-hidden>
              <path d="M6 6l12 12M18 6 6 18" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />
            </svg>
          </button>
        )}
      </div>
      <textarea
        id={id}
        autoFocus={!saved}
        value={text}
        onChange={(e) => {
          setText(e.target.value)
          setLost(null)
        }}
        onFocus={() => {
          setFocused(true)
          setOpen(true)
        }}
        onBlur={(e) => {
          setFocused(false)
          save()
          if (!text.trim() && !saved && document.activeElement !== e.currentTarget) setOpen(false)
        }}
        onKeyDown={(e) => {
          if (e.key !== 'Escape') return
          e.preventDefault()
          e.stopPropagation()
          e.currentTarget.blur()
        }}
        placeholder="Your note (stays in Yoru)"
        rows={2}
        className={cx(inputClass, 'block h-auto w-full py-2 pointer-coarse:h-auto')}
      />
      <SaveHint state={set} />
    </div>
  )
}

const KIND_LABELS: Record<string, string> = {
  SIDE_STORY: 'Side story',
  PARENT: 'Main story',
  SPIN_OFF: 'Spin-off',
  ALTERNATIVE: 'Alternative',
  SUMMARY: 'Recap',
}

const KIND_ORDER = [
  'Movie',
  'Special',
  'OVA',
  'ONA',
  'Side story',
  'Main story',
  'Spin-off',
  'Alternative',
  'Recap',
  'Related',
]

function rank(kind: string): number {
  const i = KIND_ORDER.indexOf(kind)
  return i === -1 ? KIND_ORDER.length : i
}

function RelatedRails({ entries }: { entries: RelatedEntry[] }) {
  const [only, setOnly] = useState<string | null>(null)
  const box = useRef<HTMLDivElement>(null)
  if (entries.length === 0) return null
  const pick = (kind: string | null) => {
    setOnly(kind)
    box.current?.querySelector('[data-rail-track]')?.scrollTo({ left: 0 })
  }

  const sorted = entries
    .map((e, i) => ({ e, i, kind: label(e) }))
    .toSorted((a, b) => rank(a.kind) - rank(b.kind) || a.i - b.i)
  const kinds = [...new Set(sorted.map((s) => s.kind))]
  const chosen = only && kinds.includes(only) ? only : null
  const shown = chosen ? sorted.filter((s) => s.kind === chosen) : sorted
  const count = (kind: string) => sorted.filter((s) => s.kind === kind).length

  const filters = kinds.length > 1 && (
    <span role="group" aria-label="Show only" className="flex flex-wrap gap-1.5">
      {[null, ...kinds].map((kind) => {
        const on = kind === chosen
        const n = kind ? count(kind) : sorted.length
        return (
          <button
            key={kind ?? 'all'}
            type="button"
            aria-pressed={on}
            onClick={() => pick(kind)}
            className={cx(
              'tap relative h-7 rounded-full px-2.5 text-xs font-medium whitespace-nowrap transition-colors',
              on ? 'bg-accent-500/20 text-accent-300' : 'bg-base-850 text-base-300 hover:bg-base-800 hover:text-white',
            )}
          >
            {kind ? (n > 1 ? plural(kind) : kind) : 'All'} <span className="tabular-nums opacity-70">{n}</span>
          </button>
        )
      })}
    </span>
  )

  return (
    <div ref={box}>
      <Rail title={kinds.length > 1 ? 'Related' : n1(kinds[0], sorted.length)} meta={filters || undefined}>
        {shown.map(({ e, kind }) => (
          <SeasonChip key={e.id} season={e} current={false} kind={kinds.length > 1 ? kind : undefined} />
        ))}
      </Rail>
    </div>
  )
}

function n1(kind: string, n: number): string {
  return n > 1 ? `${plural(kind)} · ${n}` : kind
}

function plural(kind: string): string {
  if (kind === 'Related') return 'Related'
  return kind.endsWith('story') ? kind.replace(/y$/, 'ies') : `${kind}s`
}

function label(e: RelatedEntry): string {
  if (e.format === 'MOVIE') return 'Movie'
  if (e.kind === 'SUMMARY') return 'Recap'
  if (e.format === 'OVA' || e.format === 'ONA' || e.format === 'SPECIAL') {
    return e.format === 'SPECIAL' ? 'Special' : e.format
  }
  return KIND_LABELS[e.kind] ?? 'Related'
}

function SeasonChip({
  season,
  current,
  kind,
}: {
  season: Season
  current: boolean
  kind?: string
}) {
  const name = season.title || season.english || season.romaji
  const tag = statusLabel(season.listStatus)
  const finished = !!season.episodes && season.progress >= season.episodes
  const watched = season.progress > 0 ? (finished ? 'Watched' : `${season.progress} watched`) : ''
  const done = season.listStatus === 'COMPLETED' || (!tag && finished)

  return (
    <Link
      to={`/anime/${season.id}`}
      aria-current={current ? 'page' : undefined}
      className={cx(
        'flex w-56 shrink-0 items-center gap-2.5 rounded-card p-2 transition-colors',
        current ? 'bg-accent-500/15' : 'bg-base-900 hover:bg-base-800',
      )}
    >
      {season.cover ? (
        <img src={season.cover} alt="" loading="lazy" className="h-14 w-10 shrink-0 rounded-md object-cover" />
      ) : (
        <div className="h-14 w-10 shrink-0 rounded-md bg-base-800" />
      )}
      <div className="min-w-0">
        {kind && <p className="text-xs font-semibold text-base-400">{kind}</p>}
        <p className="line-clamp-2 text-[13px] leading-snug text-base-100" title={name || undefined}>
          {name || `Anime ${season.id}`}
        </p>
        <p className="mt-0.5 text-xs text-base-500 tabular-nums">
          {season.year ?? 'TBA'}
          {season.episodes ? ` · ${season.episodes} ${season.episodes === 1 ? 'ep' : 'eps'}` : ''}
        </p>
        {(tag || watched) && (
          <p className={cx('text-xs', done ? 'text-emerald-300' : 'text-accent-300')}>{tag || watched}</p>
        )}
      </div>
    </Link>
  )
}

function SyncNote({ sync }: { sync?: { anilist: boolean; mal: boolean } }) {
  const connected = useTrackerNames()
  if (!sync || !connected) return null
  const targets = connected.filter((name) => (name === 'AniList' ? sync.anilist : sync.mal))
  return (
    <p className="mt-3 text-[13px] text-base-400">
      {connected.length === 0
        ? 'No account connected, so progress stays in Yoru.'
        : targets.length === 0
          ? `Not on ${connected.join(' or ')}, so progress stays in Yoru.`
          : `Syncs to ${targets.join(' and ')}${targets.length < connected.length ? ' only' : ''}.`}
    </p>
  )
}

const ICON = 'size-6 shrink-0 sm:size-4'

function BookmarkIcon({ filled }: { filled: boolean }) {
  return (
    <svg viewBox="0 0 24 24" className={ICON} aria-hidden>
      <path
        d="M6 4.5A1.5 1.5 0 0 1 7.5 3h9A1.5 1.5 0 0 1 18 4.5v16l-6-4-6 4v-16Z"
        fill={filled ? 'currentColor' : 'none'}
        stroke="currentColor"
        strokeWidth="1.6"
        strokeLinejoin="round"
      />
    </svg>
  )
}

function StarIcon({ filled }: { filled: boolean }) {
  return (
    <svg viewBox="0 0 24 24" className={ICON} aria-hidden>
      <path
        d="m12 3.5 2.6 5.3 5.9.9-4.3 4.1 1 5.8L12 16.9l-5.2 2.7 1-5.8-4.3-4.1 5.9-.9L12 3.5Z"
        fill={filled ? 'currentColor' : 'none'}
        stroke="currentColor"
        strokeWidth="1.6"
        strokeLinejoin="round"
      />
    </svg>
  )
}

function HeartIcon({ filled }: { filled: boolean }) {
  return (
    <svg viewBox="0 0 24 24" className={cx(ICON, filled && 'text-accent-300')} aria-hidden>
      <path
        d="M12 20s-7.5-4.6-7.5-10.1A4.4 4.4 0 0 1 12 7.2a4.4 4.4 0 0 1 7.5 2.7C19.5 15.4 12 20 12 20Z"
        fill={filled ? 'currentColor' : 'none'}
        stroke="currentColor"
        strokeWidth="1.6"
        strokeLinejoin="round"
      />
    </svg>
  )
}

function DownloadIcon({ className = ICON }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={className} aria-hidden>
      <path
        d="M12 4v11m0 0-4.5-4.5M12 15l4.5-4.5M5 19.5h14"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.8"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  )
}

function DeviceIcon({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={className} aria-hidden>
      <rect x="7" y="3" width="10" height="18" rx="2" fill="none" stroke="currentColor" strokeWidth="1.6" />
      <path d="M11 18h2" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
    </svg>
  )
}

function BellIcon({ on }: { on: boolean }) {
  return (
    <svg viewBox="0 0 24 24" className="size-5 shrink-0 text-base-300" aria-hidden>
      <path
        d="M6 16.5V11a6 6 0 1 1 12 0v5.5l1.5 1.5h-15L6 16.5ZM10 20.5a2 2 0 0 0 4 0"
        fill={on ? 'currentColor' : 'none'}
        stroke="currentColor"
        strokeWidth="1.6"
        strokeLinejoin="round"
      />
    </svg>
  )
}

function PencilIcon() {
  return (
    <svg viewBox="0 0 24 24" className="size-4 shrink-0" aria-hidden>
      <path
        d="M4.5 19.5h4l10-10a2.1 2.1 0 0 0-3-3l-10 10v3Z"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.6"
        strokeLinejoin="round"
      />
    </svg>
  )
}

function ChevronDown() {
  return (
    <svg viewBox="0 0 20 20" className="size-3.5 shrink-0 text-base-400" aria-hidden>
      <path d="M6 8l4 4 4-4" fill="none" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  )
}

function ChevronRight() {
  return (
    <svg viewBox="0 0 24 24" className="size-4 shrink-0" aria-hidden>
      <path d="m9 5 7 7-7 7" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  )
}

function CheckIcon({ className = 'size-4 shrink-0' }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={className} aria-hidden>
      <path d="m5 13 4 4L19 7" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  )
}

function RewatchIcon() {
  return (
    <svg viewBox="0 0 24 24" className="size-4" aria-hidden>
      <path
        d="M4 12a8 8 0 0 1 13.7-5.6L20 8.5M20 4v4.5h-4.5M20 12a8 8 0 0 1-13.7 5.6L4 15.5M4 20v-4.5h4.5"
        fill="none"
        stroke="currentColor"
        strokeWidth="2"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  )
}

function ClockIcon() {
  return (
    <svg viewBox="0 0 24 24" className="size-4" aria-hidden>
      <circle cx="12" cy="12" r="8.5" fill="none" stroke="currentColor" strokeWidth="1.8" />
      <path d="M12 7.5V12l3 2" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />
    </svg>
  )
}
