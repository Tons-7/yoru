import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from 'react-router-dom'
import { airedBy, formatName, toCard } from '../lib/cards'
import { cx, episodeCount, playLabel, readableTint, relativeTime } from '../lib/format'
import { focusRing } from '../lib/ui'
import { savedCard, useHalfWatched, useNow, useSeasonCount } from '../lib/queries'
import { ProgressBar } from './ui'

export interface HoverAnime {
  id: number
  title: string
  romaji?: string | null
  english?: string | null
  format?: string | null
  status?: string | null
  episodes?: number | null
  aired?: number | null
  seasonYear?: number | null
  score?: number | null
  genres?: string[] | null
  color?: string | null
  description?: string | null
  progress?: number
  play?: { episode: number; film?: boolean; started?: boolean }
  cover?: string | null
  coverLarge?: string | null
  banner?: string | null
  malId?: number | null
  nextEpisode?: number | null
  nextAiringAt?: number | null
  startDate?: string | null
  endDate?: string | null
  duration?: number | null
  studios?: { id: number; name: string }[] | null
  listStatus?: string | null
}

const PANEL_WIDTH = 340
const GAP = 12
const FILL_DELAY = 130
const OPEN_DELAY = 380
const CLOSE_DELAY = 140

export function HoverInfo({ anime, fill = false, children }: { anime: HoverAnime; fill?: boolean; children: ReactNode }) {
  const qc = useQueryClient()
  const anchor = useRef<HTMLDivElement>(null)
  const timer = useRef(0)
  const [box, setBox] = useState<{ top: number; left: number } | null>(null)

  const unscroll = useRef<(() => void) | null>(null)
  const placedAt = useRef<{ top: number; left: number } | null>(null)
  useEffect(
    () => () => {
      window.clearTimeout(timer.current)
      unscroll.current?.()
    },
    [],
  )

  const open = () => {
    if (!window.matchMedia('(hover: hover) and (pointer: fine)').matches) return
    window.clearTimeout(timer.current)
    if (!unscroll.current) {
      const hide = () => {
        window.clearTimeout(timer.current)
        placedAt.current = null
        setBox(null)
        unscroll.current?.()
      }
      const scrolled = () => {
        const el = anchor.current
        const was = placedAt.current
        if (!el || !was) return
        const now = el.getBoundingClientRect()
        if (Math.abs(now.top - was.top) < 4 && Math.abs(now.left - was.left) < 4) return
        hide()
      }
      const escaped = (e: KeyboardEvent) => {
        if (e.key === 'Escape' && placedAt.current) hide()
      }
      window.addEventListener('scroll', scrolled, { capture: true, passive: true })
      window.addEventListener('keydown', escaped)
      unscroll.current = () => {
        window.removeEventListener('scroll', scrolled, { capture: true })
        window.removeEventListener('keydown', escaped)
        unscroll.current = null
      }
    }
    const show = () => {
      const el = anchor.current
      if (!el) return
      const rect = el.getBoundingClientRect()
      const right = rect.right + GAP
      const left = right + PANEL_WIDTH < window.innerWidth ? right : rect.left - GAP - PANEL_WIDTH
      if (left < 0) return
      placedAt.current = { top: rect.top, left: rect.left }
      setBox({ top: rect.top + rect.height / 2 - 220, left: Math.max(GAP, left) })
    }
    timer.current = window.setTimeout(() => {
      if (fill) void qc.query(savedCard(anime.id)).catch(() => {})
      timer.current = window.setTimeout(show, OPEN_DELAY - FILL_DELAY)
    }, FILL_DELAY)
  }

  const close = () => {
    window.clearTimeout(timer.current)
    timer.current = window.setTimeout(() => {
      setBox(null)
      unscroll.current?.()
    }, CLOSE_DELAY)
  }

  return (
    <div ref={anchor} onMouseEnter={open} onMouseLeave={close}>
      {children}
      {box &&
        createPortal(
          <Panel anime={anime} fill={fill} top={box.top} left={box.left} onEnter={open} onLeave={close} />,
          document.body,
        )}
    </div>
  )
}

function useFilled(anime: HoverAnime, fill: boolean): HoverAnime {
  const { data } = useQuery({ ...savedCard(anime.id), enabled: fill })
  if (!fill || !data) return anime
  const { banner, coverLarge, score, duration, description, genres, studios, malId, seasonYear, startDate, endDate } = toCard(data)
  return { ...anime, banner, coverLarge, score, duration, description, genres, studios, malId, seasonYear, startDate, endDate }
}

function airingState(anime: HoverAnime): { label: string; tone: string; live?: boolean } | null {
  switch (anime.status) {
    case 'RELEASING':
      return { label: 'Airing', tone: 'text-sky-300', live: true }
    case 'FINISHED':
      return { label: 'Finished', tone: 'text-base-200' }
    case 'NOT_YET_RELEASED':
      return { label: 'Upcoming', tone: 'text-sky-300' }
    case 'HIATUS':
      return { label: 'On hiatus', tone: 'text-amber-300' }
    case 'CANCELLED':
      return { label: 'Cancelled', tone: 'text-base-400' }
    default:
      return null
  }
}

function day(date: string): string {
  const [y, m, d] = date.split('-').map(Number)
  if (!m) return String(y)
  return new Date(y, m - 1, d || 1).toLocaleDateString(undefined, {
    year: 'numeric',
    month: 'short',
    ...(d ? { day: 'numeric' } : {}),
  })
}

function run(anime: HoverAnime): string | null {
  const { startDate, endDate } = anime
  if (!startDate) return anime.seasonYear ? String(anime.seasonYear) : null
  const start = day(startDate)
  if (anime.status === 'RELEASING') return `${start} to now`
  if (endDate && endDate !== startDate) return `${start} to ${day(endDate)}`
  return start
}

function seasonWords(found: { season: number; total: number } | undefined, status?: string | null): string | null {
  if (!found?.total) return null
  if (found.total === 1) return status === 'NOT_YET_RELEASED' ? null : '1 season'
  return `Season ${found.season} of ${found.total}`
}

function Panel({
  anime: given,
  fill,
  top,
  left,
  onEnter,
  onLeave,
}: {
  anime: HoverAnime
  fill: boolean
  top: number
  left: number
  onEnter: () => void
  onLeave: () => void
}) {
  const now = useNow()
  const anime = useFilled(given, fill)
  const card = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    const el = card.current
    if (el) el.style.top = `${Math.max(GAP, Math.min(top, window.innerHeight - GAP - el.offsetHeight))}px`
  })
  const hue = readableTint(anime.color) ?? 'var(--color-accent-400)'
  const art = anime.banner ?? anime.coverLarge ?? anime.cover
  const state = airingState(anime)
  const aired = airedBy(anime, now / 1000)
  const count = episodeCount({ ...anime, aired })
  const seasons = seasonWords(useSeasonCount(anime.id).data, anime.status)
  const other = anime.romaji && anime.romaji !== anime.title ? anime.romaji : anime.english
  const synopsis = anime.description?.replace(/<[^>]*>/g, ' ').replace(/\s+/g, ' ').trim()
  const upcoming =
    anime.nextEpisode && anime.nextAiringAt && anime.nextAiringAt * 1000 > now
      ? `Ep ${anime.nextEpisode} ${relativeTime(anime.nextAiringAt)}`
      : null
  const total = anime.episodes ?? aired
  const { play } = anime
  const halfway = useHalfWatched(anime.id, play?.episode)
  const playWords = play && playLabel(play.episode, play.started ?? halfway, play.film)
  const rows = [
    { label: anime.status === 'NOT_YET_RELEASED' ? 'Starts' : 'Aired', value: run(anime) },
    { label: 'Studio', value: anime.studios?.map((s) => s.name).join(', ') },
    { label: 'Genres', value: anime.genres?.slice(0, 4).join(', ') },
  ].filter((r) => r.value)

  return (
    <div
      ref={card}
      onMouseEnter={onEnter}
      onMouseLeave={onLeave}
      style={{ left, width: PANEL_WIDTH }}
      className="fixed z-50 flex max-h-[calc(100dvh-1.5rem)] animate-rise flex-col overflow-hidden rounded-sheet bg-base-800 shadow-panel"
    >
      <div className="relative h-28 shrink-0 overflow-hidden bg-base-850 [@media(max-height:32rem)]:h-16">
        {art && (
          <img
            src={art}
            alt=""
            className={cx('size-full object-cover', !anime.banner && 'object-[center_22%]')}
          />
        )}
        <div className="absolute inset-0 bg-linear-to-t from-base-800 via-base-800/30 to-transparent" />
        <div className="absolute top-2.5 left-2.5 flex gap-1.5 text-xs font-semibold text-base-100">
          {anime.format && (
            <span className="rounded-md bg-base-950/85 px-2 py-0.5 backdrop-blur-sm">
              {formatName(anime.format)}
            </span>
          )}
          {seasons && (
            <span className="animate-fade-in rounded-md bg-base-950/85 px-2 py-0.5 backdrop-blur-sm">{seasons}</span>
          )}
        </div>
        {state && (
          <span
            className={cx(
              'absolute top-2.5 right-2.5 flex items-center gap-1.5 rounded-full bg-base-950/85 px-2 py-0.5 text-xs font-semibold backdrop-blur-sm',
              state.tone,
            )}
          >
            {state.live && (
              <span className="relative flex size-1.5">
                <span className="absolute inset-0 animate-ping rounded-full bg-sky-300 opacity-75 [animation-iteration-count:3]" />
                <span className="relative size-1.5 rounded-full bg-sky-300" />
              </span>
            )}
            {state.label}
          </span>
        )}
      </div>

      <div className="relative -mt-6 min-h-0 space-y-3 overflow-hidden px-4">
        <div>
          <p className="line-clamp-2 text-base leading-tight font-bold text-white">{anime.title}</p>
          {other && other !== anime.title && (
            <p className="mt-1 line-clamp-1 text-xs text-base-400">{other}</p>
          )}
        </div>

        <div className="flex flex-wrap gap-1.5 text-xs font-semibold">
          {anime.score ? (
            <span className="flex items-center gap-1 rounded-md bg-amber-400/10 px-2 py-1 text-amber-300">
              <StarIcon />
              {(anime.score / 10).toFixed(1)}
            </span>
          ) : null}
          {count && (
            <span
              className="flex items-center gap-1 rounded-md bg-base-750 px-2 py-1 text-base-100"
              title={
                anime.status === 'RELEASING' && aired
                  ? `${aired} out${anime.episodes ? ` of ${anime.episodes}` : ''}`
                  : undefined
              }
            >
              <LayersIcon />
              {count}
            </span>
          )}
          {anime.duration ? (
            <span className="rounded-md bg-base-750 px-2 py-1 text-base-300">{anime.duration} min</span>
          ) : null}
        </div>

        {upcoming && (
          <p className="flex items-center gap-1.5 text-xs font-medium text-sky-300">
            <ClockIcon />
            {upcoming}
          </p>
        )}

        {synopsis && (
          <p
            className="line-clamp-4 border-l-2 [@media(max-height:32rem)]:line-clamp-2 pl-3 text-[13px] leading-relaxed text-base-300"
            style={{ borderColor: hue }}
          >
            {synopsis}
          </p>
        )}

        {rows.length > 0 && (
          <dl className="grid grid-cols-[4.25rem_1fr] gap-x-2 gap-y-1 text-xs">
            {rows.map((r) => (
              <div key={r.label} className="contents">
                <dt className="font-semibold text-base-500">{r.label}</dt>
                <dd className="truncate font-medium text-base-200">{r.value}</dd>
              </div>
            ))}
          </dl>
        )}

        {!!anime.progress && anime.progress > 0 && (
          <div>
            <p className="mb-1 text-xs text-base-400">
              Watched {anime.progress}
              {total ? ` of ${total}${anime.episodes ? '' : ' out'}` : ''}
            </p>
            <ProgressBar value={total ? (anime.progress / total) * 100 : 0} label="Watched" />
          </div>
        )}

      </div>
      <div className="flex shrink-0 items-stretch gap-1.5 px-4 pt-4 pb-4">
        <div className="flex overflow-hidden rounded-lg bg-base-750">
          {anime.malId ? (
            <ExternalChip href={`https://myanimelist.net/anime/${anime.malId}`} label="MAL" />
          ) : null}
          {anime.id > 0 && <ExternalChip href={`https://anilist.co/anime/${anime.id}`} label="AL" />}
        </div>
        <Link
          to={`/anime/${anime.id}`}
          className="flex-1 rounded-lg bg-base-750 px-2 py-2 text-center text-xs font-semibold text-base-100 transition-colors hover:bg-base-700"
        >
          Details
        </Link>
        {play && (
          <Link
            to={`/watch/${anime.id}/${play.episode}`}
            title={playWords}
            aria-label={playWords}
            className={`flex items-center gap-1.5 rounded-lg bg-accent-500 px-3 text-xs font-semibold text-on-accent transition-colors hover:bg-accent-600 ${focusRing}`}
          >
            <PlayGlyph />
            {playWords}
          </Link>
        )}
      </div>
    </div>
  )
}

function ExternalChip({ href, label }: { href: string; label: string }) {
  return (
    <a
      href={href}
      target="_blank"
      rel="noreferrer"
      className="grid place-items-center px-2.5 text-xs font-semibold text-base-300 transition-colors not-last:border-r not-last:border-white/10 hover:bg-base-700 hover:text-white"
    >
      {label}
    </a>
  )
}

function StarIcon() {
  return (
    <svg viewBox="0 0 24 24" className="size-3" aria-hidden>
      <path d="m12 3 2.7 5.6 6.1.9-4.4 4.3 1 6.1L12 17l-5.4 2.9 1-6.1-4.4-4.3 6.1-.9L12 3Z" fill="currentColor" />
    </svg>
  )
}

function LayersIcon() {
  return (
    <svg viewBox="0 0 24 24" className="size-3" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden>
      <path d="m12 3 9 5-9 5-9-5 9-5Z" strokeLinejoin="round" />
      <path d="m3 13 9 5 9-5" strokeLinejoin="round" />
    </svg>
  )
}

function ClockIcon() {
  return (
    <svg viewBox="0 0 24 24" className="size-3" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden>
      <circle cx="12" cy="12" r="9" />
      <path d="M12 7v5l3 2" strokeLinecap="round" />
    </svg>
  )
}

function PlayGlyph() {
  return (
    <svg viewBox="0 0 24 24" className="size-3.5" aria-hidden>
      <path d="M8 5.5v13l11-6.5-11-6.5Z" fill="currentColor" />
    </svg>
  )
}
