import { useEffect, useEffectEvent, useMemo, useRef, useState } from 'react'
import { Link, NavigationType, useLocation, useNavigate, useNavigationType, useParams } from 'react-router-dom'
import { useQuery } from '@tanstack/react-query'
import { Centered, Empty, LinkButton, Spinner } from '../components/ui'
import { api, query } from '../lib/api'
import { bytes, cx } from '../lib/format'
import { useDocumentTitle, useEscapeLayer } from '../lib/hooks'
import { asSubLook } from '../player/subLook'
import { skipMode } from '../player/skipMode'
import {
  episodeWords,
  finishedAt,
  freshenPrefs,
  hidesTitle,
  noteWatched,
  resumeAt,
  saveNextAfter,
  sendWatched,
  useSaved,
  useWatched,
  type SavedEpisode,
} from '../lib/offline'
import { usePrefs } from '../lib/queries'
import { reach } from '../lib/reach'
import { getSleep, noteAutoStart, noteInput, setSleep, unattendedRun, useNoteInput, useSleep } from '../lib/watching'
import { Player } from '../player/Player'

const PLACE_WAIT = 1500

const nextWords = (next: SavedEpisode, gap: boolean) =>
  episodeWords(next, hidesTitle(next) && (gap || next.prefs['display.spoilers'] === 'unwatched'))

interface Place {
  position?: number
  ago?: number
}

const placeOf = (e: SavedEpisode) =>
  Promise.race([
    api.get<Place>(`/api/saved/place${query({ anime: e.animeId, episode: e.episode })}`),
    new Promise<never>((_, reject) => setTimeout(() => reject(new Error('The PC took too long')), PLACE_WAIT)),
  ])

export function SavedWatch({ offline = false }: { offline?: boolean }) {
  const { key } = useParams()
  const navigate = useNavigate()
  const { saved, loaded } = useSaved()
  const watched = useWatched()
  const e = saved.find((s) => s.key === key)
  const suffix = offline ? '?offline=1' : ''
  useDocumentTitle(e && `${e.title} · ${episodeWords(e)}`)
  const [start, setStart] = useState<{ key: string; at: number } | null>(null)
  const [coming, setComing] = useState<{ key: string; at: number } | null>(null)
  const [ended, setEnded] = useState<string | null>(null)
  const [asked, setAsked] = useState(false)
  const place = useQuery({
    enabled: !offline && !!e && !start,
    queryKey: ['saved-place', key],
    queryFn: () => placeOf(e!),
    retry: false,
    gcTime: 0,
  })
  const startFor = (to: SavedEpisode, there?: Place, asOf = 0) =>
    there?.ago !== undefined && asOf - there.ago > (watched[to.key]?.at ?? 0) ? (there.position ?? 0) : resumeAt(to, watched)
  if (e && start?.key !== e.key && !place.isLoading) {
    const at = start ? undefined : startFor(e, place.data, place.dataUpdatedAt)
    setStart({ key: e.key, at: at ?? (coming?.key === e.key ? coming.at : resumeAt(e, watched)) })
    setEnded(null)
    setAsked(false)
  }
  const going = useRef<string | null>(null)
  useEffect(() => {
    going.current = null
    return () => {
      going.current = 'left'
    }
  }, [key])
  useNoteInput()
  useEffect(() => {
    const page = document.documentElement.style
    const was = page.overscrollBehaviorY
    page.overscrollBehaviorY = 'contain'
    return () => {
      page.overscrollBehaviorY = was
    }
  }, [])

  const later = saved.filter((s) => s.animeId === e?.animeId && s.episode !== e?.episode)
  const next = later.filter((s) => s.episode > (e?.episode ?? 0)).toSorted((a, b) => a.episode - b.episode)[0]
  const previous = later.filter((s) => s.episode < (e?.episode ?? 0)).toSorted((a, b) => b.episode - a.episode)[0]

  const look = useMemo(() => (e ? lookFrom(e) : null), [e])
  const sleep = useSleep()
  const { state } = useLocation()
  const carriedOn = useNavigationType() !== NavigationType.Pop && !!(state as { play?: boolean } | null)?.play
  const go = async (to: SavedEpisode, by?: 'countdown') => {
    if (going.current) return
    if (by === 'countdown') noteAutoStart({ animeId: to.animeId, episode: to.episode })
    else noteInput()
    if (!offline && !reach.gone()) {
      going.current = to.key
      const there = await placeOf(to).catch(() => undefined)
      if (going.current !== to.key) return
      setComing({ key: to.key, at: startFor(to, there, Date.now()) })
    } else setComing(null)
    setEnded(null)
    navigate(`/saved/${to.key}${suffix}`, { replace: true, state: { play: true } })
  }

  if (!loaded || (e && !start)) {
    return (
      <Centered>
        <Spinner />
      </Centered>
    )
  }
  if (!e || !look || !start) {
    return (
      <Empty
        title="This episode isn't saved on this device"
        action={
          <LinkButton to={`/saved${suffix}`} variant="primary">
            Downloads
          </LinkButton>
        }
      />
    )
  }

  const gap = !!next && next.episode !== e.episode + 1
  const counts = look.autoNext && !gap && sleep.kind !== 'episode' && sleep.kind !== 'fired'
  const nextShown = ended !== e.key || !next ? null : asked && counts ? 'asked' : counts ? 'counting' : 'waiting'
  const stay = () => {
    going.current = null
    setEnded(null)
    setAsked(false)
  }

  return (
    <div className={cx('mx-auto w-full max-w-[1600px] px-0 sm:max-w-[min(1600px,max(28rem,calc((100dvh_-_8rem)_*_16_/_9_+_3rem)))] sm:px-6 sm:py-4', offline && 'max-sm:pt-[env(safe-area-inset-top)]')}>
      <div className="relative bg-black sm:rounded-xl">
        <Player
          stream={e.stream}
          startAt={start.at}
          skips={e.skips}
          autoSkip={look.autoSkip}
          skipOff={look.skipOff}
          autoPlay={look.autoPlay || carriedOn}
          subLanguages={look.subLanguages}
          withDub={look.withDub}
          subLook={look.subLook}
          subRaised={look.subRaised}
          title={e.title}
          subtitle={episodeWords(e)}
          artwork={e.cover ?? later.find((s) => s.cover)?.cover}
          onProgress={(position, duration, played, final, _paused, still) => {
            if (!still) noteWatched(e, position, duration, played, final)
            else if (final) void sendWatched()
            if (!offline && final && finishedAt(e, position, duration)) void saveNextAfter(e.animeId, e.episode)
          }}
          onEnded={() => {
            setEnded(e.key)
            setAsked(look.autoNext && look.stillLimit > 0 && unattendedRun().length >= look.stillLimit)
            if (getSleep().kind === 'episode') setSleep({ kind: 'fired' })
            if (!offline) void saveNextAfter(e.animeId, e.episode)
          }}
          onResume={stay}
          onNext={next ? () => void go(next) : undefined}
          onPrevious={previous ? () => void go(previous) : undefined}
          says={
            !nextShown
              ? ''
              : nextShown === 'asked'
                ? 'Still watching?'
                : `Next: ${nextWords(next, gap)}.${nextShown === 'counting' ? ' Plays in 5 seconds.' : ''}`
          }
          endScreen={
            nextShown ? (
              <NextUp
                next={next}
                missing={gap ? e.episode + 1 : undefined}
                auto={nextShown === 'counting'}
                asked={nextShown === 'asked'}
                onGo={(by) => void go(next, by)}
                onCancel={stay}
              />
            ) : undefined
          }
        />
      </div>
      {!offline && <FreshPrefs key={e.animeId} animeId={e.animeId} />}
      <div className="space-y-1 px-3 py-3 sm:px-0">
        <Link
          to={`/saved${suffix}`}
          className={cx(
            'tap relative text-sm text-accent-300 underline-offset-2 hover:underline',
            offline ? 'inline-flex min-h-11 items-center' : 'max-sm:hidden',
          )}
        >
          ‹ Downloads
        </Link>
        <h1 className="text-lg font-semibold text-white">
          {offline ? (
            e.title
          ) : (
            <Link to={`/anime/${e.animeId}`} className="hover:underline">
              {e.title}
            </Link>
          )}
        </h1>
        <p className="text-sm text-base-300">{episodeWords(e)}</p>
        <p className="text-xs text-base-500">
          Saved on this device · {bytes(e.bytes)} · {e.quality === '720' ? '720p' : 'Original quality'}
        </p>
      </div>
    </div>
  )
}

function lookFrom(e: SavedEpisode) {
  const p = e.prefs
  const flag = (k: string) => p[k] === 'true'
  let subLanguages = ['en']
  try {
    const parsed = JSON.parse(p['subtitle.languages'] || '["en"]') as unknown
    if (Array.isArray(parsed) && parsed.length > 0) subLanguages = parsed as string[]
  } catch {
  }
  return {
    subLanguages,
    withDub: (['signs', 'off', 'same'] as const).find((v) => v === p['subtitle.with_dub']) ?? 'signs',
    subLook: asSubLook(p['subtitle.look']),
    subRaised: flag('subtitle.raise'),
    autoPlay: flag('playback.autoplay'),
    autoNext: flag('playback.autonext'),
    stillLimit: Number(p['playback.still_watching'] ?? '3'),
    skipOff: { op: skipMode(p['playback.autoskip_op']) === 'off', ed: skipMode(p['playback.autoskip_ed']) === 'off' },
    autoSkip: {
      op: skipMode(p['playback.autoskip_op']) === 'auto' && !(e.bookend && p['playback.skip_keep_bookends'] !== 'false'),
      ed: skipMode(p['playback.autoskip_ed']) === 'auto' && !(e.bookend && p['playback.skip_keep_bookends'] !== 'false'),
      recap: flag('playback.autoskip_recap'),
      preview: flag('playback.autoskip_preview'),
    },
  }
}

function FreshPrefs({ animeId }: { animeId: number }) {
  const effective = usePrefs(animeId).data?.effective
  useEffect(() => {
    if (effective) void freshenPrefs(animeId, effective).catch(() => {})
  }, [animeId, effective])
  return null
}

function NextUp({
  next,
  missing,
  auto,
  asked,
  onGo,
  onCancel,
}: {
  next: SavedEpisode
  missing?: number
  auto: boolean
  asked: boolean
  onGo: (by?: 'countdown') => void
  onCancel: () => void
}) {
  useEscapeLayer(true, onCancel, () => !!document.querySelector('[role="menu"], [role="listbox"], [data-portal-menu]'))
  const [left, setLeft] = useState(5)
  const words = nextWords(next, missing != null)
  const go = useEffectEvent(onGo)
  useEffect(() => {
    if (!auto) return
    const deadline = Date.now() + 5000
    let fired = false
    const id = window.setInterval(() => {
      const remaining = Math.max(0, Math.ceil((deadline - Date.now()) / 1000))
      setLeft(remaining)
      if (remaining === 0 && !fired) {
        fired = true
        window.clearInterval(id)
        go('countdown')
      }
    }, 250)
    return () => window.clearInterval(id)
  }, [auto])
  return (
    <div
      data-end-screen
      className="absolute inset-0 animate-fade-in overflow-y-auto overscroll-contain bg-black/70 scrollbar-thin @max-[44rem]/player:z-20"
    >
      <div className="grid min-h-full place-items-center p-3 sm:p-4 @min-[44rem]/player:pb-24">
        <div
          role="region"
          aria-label={asked ? 'Still watching?' : 'Next episode'}
          className="flex w-full max-w-[24rem] animate-rise items-center gap-5 rounded-sheet bg-base-950/90 p-4 shadow-2xl shadow-black/60 ring-1 ring-white/10 @min-[44rem]/player:max-w-[34rem] @min-[44rem]/player:p-5"
        >
          {next.cover && (
            <img
              src={next.cover}
              alt=""
              className="hidden aspect-2/3 h-[135px] shrink-0 rounded-xl bg-base-800 object-cover @min-[44rem]/player:block"
            />
          )}
          <div className="min-w-0 flex-1">
            <p className="line-clamp-3 font-semibold text-white @min-[44rem]/player:text-xl">
              {asked ? 'Still watching?' : auto ? words : `Next: ${words}`}
            </p>
            {missing != null && <p className="mt-1 text-sm text-base-300">{`Episode ${missing} isn't saved here.`}</p>}
            {auto && <p aria-hidden className="mt-1 text-sm text-base-300 tabular-nums">{`Plays in ${left} s`}</p>}
            <div className="mt-4 flex gap-2">
              <button
                type="button"
                onClick={() => onGo()}
                className={cx(endButton, 'bg-white font-semibold text-base-950 hover:bg-base-100')}
              >
                {asked ? 'Keep watching' : 'Play now'}
              </button>
              <button type="button" onClick={onCancel} className={cx(endButton, 'bg-white/10 font-medium text-white hover:bg-white/20')}>
                {asked ? 'Stop here' : auto ? 'Cancel' : 'Dismiss'}
              </button>
            </div>
          </div>
        </div>
      </div>
    </div>
  )
}

const endButton = 'min-h-11 flex-1 rounded-xl px-4 text-sm transition-colors'
