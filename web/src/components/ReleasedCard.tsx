import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Link } from 'react-router-dom'
import { api, type ScheduleItem } from '../lib/api'
import { cx, isFilm, playLabel, posterSet, whenLabel } from '../lib/format'
import { leftWords, releaseState, TONE_TEXT } from '../lib/aired'
import { useMarkWatched } from '../lib/library'
import { refreshListState, useNow, useUpNextEdit } from '../lib/queries'
import { toast } from '../lib/toast'
import { useInUpNext } from '../lib/upnext'
import { toCard } from '../lib/cards'
import { HoverInfo } from './HoverInfo'
import { MoreMenu, type MoreItem } from './MoreMenu'
import { Badge } from './ui'

function span(numbers: number[]) {
  const lo = numbers[0]
  const hi = numbers[numbers.length - 1]
  return numbers.length === 2 ? `Ep ${lo} and ${hi}` : `Ep ${lo} to ${hi}`
}

export function ReleasedCard({ item, episodes }: { item: ScheduleItem; episodes?: ScheduleItem[] }) {
  const all = episodes && episodes.length > 0 ? episodes.toSorted((a, b) => a.episode - b.episode) : [item]
  const newest = all[all.length - 1]
  const play = all.find((it) => !it.watched) ?? item
  const now = useNow() / 1000
  const watch = `/watch/${play.animeId}/${play.episode}`
  const left = leftWords(play)
  const film = isFilm({ format: play.format, episodes: play.show?.episodes })
  const state = releaseState(all.every((it) => it.watched) ? newest : play, now)
  const several = all.length > 1
  const unwatched = all.filter((it) => !it.watched)
  const fresh = several && unwatched.length > 0 ? `${unwatched.length} new` : null
  const line = several
    ? [span(all.map((it) => it.episode)), fresh].filter(Boolean).join(' · ')
    : [!film && `Ep ${play.episode}`, left ?? whenLabel(play.airingAt, now * 1000)].filter(Boolean).join(' · ')
  const badge = several ? fresh : play.behind > 0 && !play.watched ? `${play.behind} behind` : null
  const done = state?.tone === 'done'

  const qc = useQueryClient()
  const queued = useInUpNext(play.animeId)
  const inUpNext = all.filter((it) => queued.has(it.episode))
  const { add, remove } = useUpNextEdit()
  const lineUp = (list: ScheduleItem[], on: boolean) => {
    const what = list.length === 1 ? `episode ${list[0].episode}` : `${list.length} episodes`
    const change = (it: ScheduleItem) => {
      const { animeId, episode } = it
      return on ? add.mutateAsync({ animeId, episode, title: play.title, cover: play.cover }) : remove.mutateAsync({ animeId, episode })
    }
    void Promise.all(list.map(change)).then(
      () => toast(`${on ? 'Added' : 'Removed'} ${what} of ${play.title} ${on ? 'to' : 'from'} Up next`, 'info'),
      () => {},
    )
  }
  const unmark = useMutation({
    meta: { inline: true },
    mutationFn: (episode: number) => api.post('/api/watched', { animeId: play.animeId, episode, watched: false }),
    onSettled: () => refreshListState(qc),
    onError: (e) => toast(`Couldn't change ${play.title}: ${e.message}`, 'error'),
  })

  const markWatched = useMarkWatched()
  const from = (play.progress ?? 0) + 1
  const last = Math.max(newest.episode, play.progress ?? 0)

  const rest = unwatched.filter((it) => !queued.has(it.episode))
  const items: MoreItem[] = [
    { label: `Play episode ${play.episode}`, to: watch },
    ...(inUpNext.length > 0 && rest.length > 0
      ? [
          {
            label: 'Add the rest to Up next',
            note: rest.length > 1 ? span(rest.map((it) => it.episode)) : `Episode ${rest[0].episode}`,
            run: () => lineUp(rest, true),
          },
        ]
      : []),
    inUpNext.length > 0
      ? {
          label: 'Remove from Up next',
          run: () => lineUp(inUpNext, false),
        }
      : {
          label: 'Add to Up next',
          note: unwatched.length > 1 ? span(unwatched.map((it) => it.episode)) : undefined,
          run: () => lineUp(unwatched.length > 0 ? unwatched : [play], true),
        },
    { label: 'Go to show', to: `/anime/${play.animeId}` },
    done
      ? {
          label: 'Mark not watched',
          note: last > newest.episode ? `Episodes ${newest.episode} to ${last}` : `Episode ${newest.episode}`,
          run: () => unmark.mutate(newest.episode),
          disabled: unmark.isPending,
        }
      : {
          label: 'Mark watched',
          note: from < newest.episode ? `Episodes ${from} to ${newest.episode}` : undefined,
          run: () => markWatched.mutate({ animeId: play.animeId, episode: newest.episode, title: play.title }),
          disabled: markWatched.isPending,
        },
  ]

  return (
    <div className="group/released relative self-start">
      <HoverInfo
        anime={{
          ...(play.show ? toCard(play.show) : {}),
          status: play.show?.status ?? null,
          listStatus: play.show?.listStatus ?? null,
          id: play.animeId,
          title: play.title,
          romaji: play.romaji,
          english: play.english,
          format: play.format,
          color: play.colour,
          cover: play.cover,
          progress: play.progress,
          play: { episode: play.episode, film, started: !!left },
        }}
      >
        <Link
          to={watch}
          aria-label={`${playLabel(play.episode, !!left, film)}: ${play.title}`}
          className="block rounded-card focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-400"
        >
          <div className="relative aspect-video overflow-hidden rounded-card bg-base-850 shadow-card ring-1 ring-white/6 transition-[transform,box-shadow] duration-300 ease-enter group-hover/released:-translate-y-0.5 group-hover/released:shadow-lift">
            {play.cover && (
              <img
                src={play.cover}
                srcSet={posterSet(play.cover, play.coverLarge)}
                alt=""
                loading="lazy"
                className={cx(
                  'size-full object-cover object-[center_20%] transition-transform duration-300 group-hover/released:scale-105',
                  done && 'opacity-60',
                )}
              />
            )}
            {badge && (
              <span className="absolute top-1.5 right-1.5">
                <Badge tone="overlay">{badge}</Badge>
              </span>
            )}
            {left && play.duration && (
              <span className="absolute inset-x-0 bottom-0 h-[3px] bg-base-950/70">
                <span
                  className="block h-full bg-accent-500"
                  style={{ width: `${Math.min(100, ((play.position ?? 0) / play.duration) * 100)}%` }}
                />
              </span>
            )}
          </div>
        </Link>
        <Link
          to={`/anime/${play.animeId}`}
          className="mt-2 line-clamp-2 rounded text-[15px] leading-5 font-semibold text-base-100 transition-colors group-hover/released:text-white hover:underline focus-visible:outline-2 focus-visible:outline-accent-400"
        >
          {play.title}
        </Link>
        <div className="flex min-h-11 flex-col justify-center pr-11 text-[13px] leading-[18px] tabular-nums">
          <span className="text-base-400">{line}</span>
          {state && (
            <span className={TONE_TEXT[state.tone]}>
              {state.word}
              {state.checked && <span className="text-base-500"> · {state.checked}</span>}
            </span>
          )}
        </div>
      </HoverInfo>
      <div className="absolute right-0 bottom-0">
        <MoreMenu
          label={`More for ${play.title}`}
          title={play.title}
          detail={line}
          items={items}
          className="size-11 rounded-full"
        />
      </div>
    </div>
  )
}
