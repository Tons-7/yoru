import { useMutation, useQueryClient } from '@tanstack/react-query'
import { memo, useCallback, useDeferredValue, useEffect, useId, useMemo, useRef, useState, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { Link, NavigationType, useNavigationType } from 'react-router-dom'
import { api, hasFiller, type Episode } from '../lib/api'
import { airTime, clockTime, cx, motion, relativeTime, sinceLabel } from '../lib/format'
import {
  refreshDownloads,
  refreshListState,
  useAccess,
  useDownloadQueue,
  useDownloads,
  useNow,
  usePrefs,
  useSetPref,
  useUpNextEdit,
} from '../lib/queries'
import { inHand, notOutYet } from '../lib/libraryText'
import { sortDownloads, type EpisodeRow as EpisodeDownload } from '../lib/downloads'
import { cannotSave, retrySave, saveEpisodes, savedKey, useSaved } from '../lib/offline'
import { useDeviceWord } from '../lib/shelf'
import { buttonClass } from '../lib/ui'
import { readKey, writeKey } from '../lib/storage'
import { toast } from '../lib/toast'
import { Badge, Button, CloseButton, ConfirmInline, SearchInput, Segmented } from './ui'
import { MoreMenu, type MoreItem } from './MoreMenu'
import { useInUpNext } from '../lib/upnext'
import { conceal, reveal, useRevealed } from '../lib/spoilers'
import { useAnchorBox, useDismiss, useFocusBack, useModalFocus, walkOptions } from '../lib/hooks'

const PAGE_SIZE = 50
const DAY = 86_400_000

function EpisodeKind({ episode }: { episode: Episode }) {
  const filler = hasFiller(episode)
  if (!filler && !episode.recap) return null

  return (
    <span className="inline-flex gap-1 align-middle">
      {filler && <Badge tone="filler">{episode.filler === 'mixed' ? 'Mixed' : 'Filler'}</Badge>}
      {episode.recap && <Badge tone="recap">Recap</Badge>}
    </span>
  )
}

function hides(episode: Episode) {
  return !!episode.spoiler && !!(episode.titleEn || episode.titleJa || episode.overview || episode.still)
}

function isHere(episode: Episode, pulling: Map<number, Pull>, failed: Set<number>) {
  return !!episode.local || (episode.onDisk && !pulling.has(episode.number) && !failed.has(episode.number))
}

function airDay(unix: number) {
  const date = new Date(unix * 1000)
  return date.toLocaleDateString(undefined, {
    day: 'numeric',
    month: 'short',
    year: date.getFullYear() === new Date().getFullYear() ? undefined : 'numeric',
  })
}

function outWhen(unix: number | undefined, now: number, withTime = true) {
  if (!unix) return 'Not out yet'
  if (unix * 1000 - now < DAY) return `Out ${relativeTime(unix, now)}`
  const day = new Date(unix * 1000).toLocaleDateString(undefined, { weekday: 'short', day: 'numeric', month: 'short' })
  return withTime ? `Out ${day}, ${airTime(unix)}` : `Out ${day}`
}

type Show = 'all' | 'unwatched' | 'downloaded'
type Art = 'still' | 'tile'
type Pull = { word: string; percent: number }
type Here = 'saved' | 'saving' | 'paused' | 'failed'

const HERE_WORDS: Record<Here, string> = {
  saved: 'On this device',
  saving: 'Saving to this device',
  paused: 'Save paused',
  failed: "Couldn't save",
}

const arriving = (pull?: Pull) => !!pull && pull.word !== 'Queued for download'

const views = new Map<string, { term: string; show: Show; page: number; placedFor?: string; place?: number; at: number }>()

export function EpisodeList({
  animeId,
  episodes,
  current,
  compact,
  selectable,
  upNext,
  unreleased = false,
  count = 0,
}: {
  animeId: number
  episodes: Episode[]
  current?: number
  compact?: boolean
  selectable?: boolean
  upNext?: number
  unreleased?: boolean
  count?: number
}) {
  const now = useNow()
  const device = useDeviceWord()
  const viewKey = `${animeId} ${compact ? 'player' : 'page'}`
  const place = current ?? upNext
  const cameBack = useNavigationType() === NavigationType.Pop
  const [kept] = useState(() => {
    const v = views.get(viewKey)
    if (!v || Date.now() - v.at < 2000) return v
    if (!cameBack) return undefined
    return v.place === place ? v : { ...v, placedFor: undefined }
  })
  const [term, setTerm] = useState(kept?.term ?? '')
  const [show, setShow] = useState<Show>(kept?.show ?? 'all')
  const [page, setPage] = useState(kept?.page ?? 0)
  const view = useRef({ term, show, page, placedFor: kept?.placedFor, place })

  const root = useRef<HTMLDivElement>(null)
  const byKey = useRef(false)
  const [selecting, setSelecting] = useState(false)
  const [picked, setPicked] = useState<Set<number>>(() => new Set())
  const [unsaved, setUnsaved] = useState<string | null>(null)
  const [why, setWhy] = useState(false)
  const [confirmAll, setConfirmAll] = useState(false)
  const qc = useQueryClient()
  const queue = useDownloadQueue()
  const downloads = useDownloads()
  const access = useAccess()
  const guest = !!access.data && !access.data.host
  const { saved, jobs, status } = useSaved()
  const savedHere = useMemo(() => new Set(saved.map((e) => e.key)), [saved])
  const savingHere = useMemo(() => new Map(jobs.map((j) => [savedKey(j.animeId, j.episode), j])), [jobs])
  const hereOf = (key: string): Here | undefined => {
    if (savedHere.has(key)) return 'saved'
    const job = savingHere.get(key)
    if (!job) return undefined
    const phase = status.get(key)?.phase
    if (phase === 'failed' || job.failed) return 'failed'
    return phase === 'paused' || (job.paused && !phase) ? 'paused' : 'saving'
  }
  const prefs = usePrefs()
  const sorted = useMemo(() => sortDownloads(downloads.data?.items ?? [], queue.data?.items ?? []), [queue.data, downloads.data])
  const pulling = useMemo(() => {
    const map = new Map<number, Pull>()
    const s = sorted
    const put = (rows: EpisodeDownload[], word: (d: EpisodeDownload) => string) => {
      for (const d of rows) {
        if (d.animeId === animeId) for (const e of d.episodes) map.set(Number(e), { word: word(d), percent: Math.floor(d.percent) })
      }
    }
    put(s.ahead, () => 'Loaded ahead')
    put(s.held, (d) => (d.queued?.state === 'pending' ? 'Queued for download' : 'Download paused'))
    put(s.active, (d) => (d.after ? 'Queued for download' : 'Downloading'))
    for (const d of s.finished) if (d.animeId === animeId) for (const e of d.episodes) map.delete(Number(e))
    return map
  }, [sorted, animeId])
  const finished = useMemo(() => sorted.finished.filter((d) => d.animeId === animeId), [sorted, animeId])
  const busy = useMemo(() => {
    const set = new Set([...pulling].filter(([, pull]) => pull.word !== 'Loaded ahead').map(([episode]) => episode))
    for (const q of queue.data?.items ?? []) if (q.animeId === animeId && q.state !== 'failed') set.add(q.episode)
    return set
  }, [queue.data, pulling, animeId])
  const failedEps = useMemo(() => {
    const got = new Set(finished.flatMap((d) => d.episodes.map(Number)))
    const failed = (queue.data?.items ?? []).filter((q) => q.animeId === animeId && q.state === 'failed' && !got.has(q.episode))
    return new Set(failed.map((q) => q.episode))
  }, [queue.data, finished, animeId])
  const showPrefs = usePrefs(animeId)
  const tidy = showPrefs.data?.effective ?? prefs.data?.effective
  const deleteMode = tidy?.['cache.autodelete'] ?? 'off'
  const staying = useMemo(() => {
    if (tidy?.['cache.autodelete_downloads'] === 'true') return new Set<number>()
    const going = new Set(finished.filter((d) => !d.kept).flatMap((d) => d.episodes.map(Number)))
    return new Set(finished.flatMap((d) => d.episodes.map(Number)).filter((n) => !going.has(n)))
  }, [finished, tidy])
  const setPref = useSetPref()
  const showsAll = showPrefs.data?.overrides?.['display.spoilers'] === 'off'
  const anyHidden = episodes.some(hides)
  const setSpoilers = (value: string) =>
    setPref.mutate(
      { key: 'display.spoilers', value, animeId },
      {
        onSuccess: () => {
          void qc.invalidateQueries({ queryKey: ['episodes', animeId] })
          void qc.invalidateQueries({ queryKey: ['upnext'] })
        },
      },
    )
  const listed = useInUpNext(animeId)
  const { add, remove } = useUpNextEdit()
  const addUpNext = add.mutate
  const removeUpNext = remove.mutate
  const toggleUpNext = useCallback(
    (episode: number, on: boolean) => {
      if (on) return removeUpNext({ animeId, episode })
      const shown = qc.getQueryData<{ title?: string; anime?: { cover?: string; coverImage?: { extraLarge?: string } } }>(['anime', animeId])
      const cover = shown?.anime?.cover ?? shown?.anime?.coverImage?.extraLarge
      addUpNext({ animeId, episode, title: shown?.title, cover })
    },
    [animeId, qc, addUpNext, removeUpNext],
  )

  const download = useMutation({
    meta: { inline: true },
    mutationFn: (numbers: number[]) =>
      api.post<{ queued: number }>('/api/download/episodes', { animeId, episodes: numbers }),
    onSuccess: (res, numbers) => {
      refreshDownloads(qc)
      toast(
        res.queued === 0
          ? 'Already queued or downloaded'
          : `Queued ${res.queued} of ${numbers.length} episode${numbers.length === 1 ? '' : 's'}${queue.data?.paused ? '. Downloads are paused.' : ''}`,
        'info',
      )
      const left = [...picked].filter((n) => !numbers.includes(n))
      if (left.length === 0) return stopSelecting()
      setPicked(new Set(left))
      setConfirmMany(false)
    },
  })
  const lineUp = useMutation({
    meta: { inline: true },
    mutationFn: (numbers: number[]) => api.post<{ added: number }>('/api/upnext', { animeId, episodes: numbers }),
    onSuccess: ({ added }) => {
      for (const queryKey of [['upnext'], ['upnext-after']]) void qc.invalidateQueries({ queryKey })
      toast(added === 0 ? 'Already in Up next' : `Added ${added} episode${added === 1 ? '' : 's'} to Up next`, 'info')
      stopSelecting()
    },
  })
  const markAll = useMutation({
    meta: { inline: true },
    mutationFn: (episode: number) => api.post('/api/watched', { animeId, episode, watched: true }),
    onSettled: () => {
      setConfirmAll(false)
      refreshListState(qc)
    },
  })
  const [confirmMany, setConfirmMany] = useState(false)
  const noteKeyboard = () => {
    byKey.current = !!root.current?.querySelector('[data-select-episodes]:focus-visible, [role="toolbar"] :focus-visible')
  }
  const stopSelecting = () => {
    noteKeyboard()
    setSelecting(false)
    setPicked(new Set())
    setConfirmMany(false)
  }
  useEffect(() => {
    if (!byKey.current) return
    byKey.current = false
    const next = selecting ? '[aria-label="Stop selecting"]' : '[data-select-episodes]'
    root.current?.querySelector<HTMLElement>(next)?.focus({ preventScroll: true })
  }, [selecting])
  const toggle = useCallback(
    (number: number) =>
      setPicked((prev) => {
        const next = new Set(prev)
        if (next.has(number)) next.delete(number)
        else next.add(number)
        return next
      }),
    [],
  )

  const { aired, later } = useMemo(() => {
    const out: Episode[] = []
    const notOut = new Set<number>()
    for (const e of episodes) {
      if (notOutYet(e, now, unreleased) || (notOut.size > 0 && !e.airDate && !inHand(e) && !e.watched && !e.found)) {
        notOut.add(e.number)
        if (notOut.size > 1) continue
      }
      out.push(e)
    }
    return { aired: out, later: notOut }
  }, [episodes, now, unreleased])

  const released = aired.filter((e) => !later.has(e.number))
  const watchedCount = released.filter((e) => e.watched).length
  const downloadedCount = released.filter((e) => isHere(e, pulling, failedEps)).length
  const art: Art = aired.some((e) => e.still) ? 'still' : 'tile'
  const allPlanned = released.length > 0 && released.every((e) => e.planned)
  const planned = released.some((e) => e.planned)

  const long = aired.length > PAGE_SIZE
  const [, reorder] = useState(0)
  const newest = long && readKey(`yoru.episodes.newest.${animeId}`) === '1'

  const q = useDeferredValue(term).trim().toLowerCase()
  const byNumber = Number.isInteger(Number(q)) && Number(q) > 0
  const byWords = q !== '' && !byNumber
  const isRevealed = useRevealed()
  const secret = (e: Episode) => hides(e) && e.number !== current && !isRevealed(animeId, e.number)
  const secrets = byWords ? aired.filter(secret).map((e) => e.number).join() : ''
  const words = useMemo(() => {
    if (!byWords) return null
    const skipped = new Set(secrets.split(','))
    return new Map(
      aired
        .filter((e) => !skipped.has(String(e.number)))
        .map((e) => [e.number, `${e.titleEn ?? ''} ${e.titleJa ?? ''} ${e.overview ?? ''}`.toLowerCase()]),
    )
  }, [aired, byWords, secrets])
  const filtered = useMemo(() => {
    let list = aired
    if (show === 'unwatched') list = list.filter((e) => !e.watched)
    if (show === 'downloaded') list = list.filter((e) => isHere(e, pulling, failedEps))
    if (words) list = list.filter((e) => words.get(e.number)?.includes(q))
    else if (q) list = list.filter((e) => String(e.display || e.number).includes(q))
    if (newest) list = list.toReversed()
    if (!q || words) return list
    const exact = list.findIndex((e) => String(e.display || e.number) === q)
    return exact > 0 ? [list[exact], ...list.toSpliced(exact, 1)] : list
  }, [aired, q, words, show, newest, pulling, failedEps])

  const firstUnwatched = useMemo(() => aired.find((e) => !e.watched && !later.has(e.number)), [aired, later])
  const marking = (from: number, to: number) => {
    const goes = (e: Episode) => e.onDisk && !staying.has(e.number)
    if (deleteMode === 'now') return aired.some((e) => goes(e) && !e.watched && e.number >= from && e.number <= to)
    if (deleteMode === 'keep2') return aired.some((e) => goes(e) && e.number <= to - 2)
    return false
  }
  const lastWatched = useMemo(() => aired.findLast((e) => e.watched), [aired])
  const lastOut = released[released.length - 1]
  const canMarkAll = !!lastOut && !lastOut.watched && !!firstUnwatched && firstUnwatched.number < lastOut.number
  const allFrom = firstUnwatched ? firstUnwatched.display || firstUnwatched.number : 0
  const allTo = lastOut ? lastOut.display || lastOut.number : 0

  const pages = Math.ceil(filtered.length / PAGE_SIZE)
  const at = Math.min(page, Math.max(0, pages - 1))
  const paged = pages > 1 ? filtered.slice(at * PAGE_SIZE, (at + 1) * PAGE_SIZE) : filtered
  const selectableAll = filtered.filter((e) => !later.has(e.number)).map((e) => e.number)
  const pageNumbers = paged.filter((e) => !later.has(e.number)).map((e) => e.number)
  const pickedInOrder = () => [...picked].toSorted((a, b) => a - b)
  const listedNumbers = new Set(selectableAll)
  const notShown = [...picked].filter((n) => !listedNumbers.has(n)).length
  const pick = (numbers: number[], on: boolean) =>
    setPicked((prev) => {
      const next = new Set(prev)
      for (const n of numbers) {
        if (on) next.add(n)
        else next.delete(n)
      }
      return next
    })

  const [placedFor, setPlacedFor] = useState<string | undefined>(kept?.placedFor)
  useEffect(() => {
    view.current = { term, show, page, placedFor, place }
  })
  useEffect(
    () => () => {
      views.set(viewKey, { ...view.current, at: Date.now() })
    },
    [viewKey],
  )
  const placeKey = current != null ? `${animeId} playing ${current}` : `${animeId} next`
  if (place && placedFor !== placeKey) {
    const index = filtered.findIndex((e) => e.number === place)
    if (index >= 0) {
      setPlacedFor(placeKey)
      setPage(Math.floor(index / PAGE_SIZE))
    }
  }
  const setOrder = (toNewest: boolean) => {
    if (toNewest === newest) return
    writeKey(`yoru.episodes.newest.${animeId}`, toNewest ? '1' : null)
    const index = place ? filtered.findIndex((e) => e.number === place) : -1
    setPage(index >= 0 ? Math.floor((filtered.length - 1 - index) / PAGE_SIZE) : 0)
    reorder((n) => n + 1)
  }
  const search = (value: string) => {
    setTerm(value)
    setPage(0)
  }
  const filterBy = (value: Show) => {
    setShow(value)
    setPage(0)
  }

  const top = useRef<HTMLElement>(null)
  const list = useRef<HTMLUListElement>(null)
  const turn = (n: number, below: boolean) => {
    setPage(n)
    if (compact) list.current?.scrollTo({ top: 0 })
    if (below) top.current?.scrollIntoView({ block: 'start', behavior: motion() })
  }
  const pager = (below: boolean, inline = false) => (
    <nav
      ref={below ? undefined : top}
      className={cx('flex scroll-mt-24 items-center gap-1.5', !inline && 'justify-center')}
      aria-label={below ? 'Episode pages, below the list' : 'Episode pages'}
    >
      <Button size="sm" disabled={at === 0} onClick={() => turn(at - 1, below)}>
        Previous
      </Button>
      <RangeMenu
        page={at}
        pages={pages}
        total={filtered.length}
        rangeFor={(n) => {
          const slice = filtered.slice(n * PAGE_SIZE, (n + 1) * PAGE_SIZE)
          const first = slice[0]
          const last = slice[slice.length - 1]
          return first && last ? `${first.display} to ${last.display}` : ''
        }}
        onPick={(n) => turn(n, below)}
      />
      <Button size="sm" disabled={at >= pages - 1} onClick={() => turn(at + 1, below)}>
        Next
      </Button>
    </nav>
  )

  const searchable = episodes.length > 12
  const more = Math.max(episodes.length, count) > released.length
  const done = released.length > 0 && watchedCount === released.length
  const filterOptions: { value: Show; label: string; hidden?: boolean }[] = [
    { value: 'all', label: 'All' },
    { value: 'unwatched', label: 'Unwatched', hidden: watchedCount === 0 && show !== 'unwatched' },
    { value: 'downloaded', label: 'Downloaded', hidden: downloadedCount === 0 && show !== 'downloaded' },
  ]
  const filterCount = filterOptions.filter((o) => !o.hidden).length
  const spoilerSwitch =
    anyHidden || (showsAll && prefs.data?.effective['display.spoilers'] !== 'off' && episodes.some((e) => !e.watched))
  const unsearched = secrets && (
    <p className="text-[13px] text-base-500">Hidden titles aren't searched.</p>
  )
  const tools = filterCount > 1 || spoilerSwitch || (canMarkAll && !selecting) || searchable || pages > 1

  const progress = (
    <p className="min-w-0 text-sm text-base-400">
      {released.length === 0 ? (
        'None out yet'
      ) : done ? (
        <span className="font-medium text-emerald-300">
          {released.length === 1 ? 'Watched' : `All ${released.length} watched`}
        </span>
      ) : (
        <>
          <span className="font-semibold text-base-100 tabular-nums">{watchedCount}</span> of{' '}
          <span className="tabular-nums">{released.length}</span>
          {more ? ' out' : ''} watched
        </>
      )}
      {count > released.length && <span className="text-base-500"> · {count} in total</span>}
      {downloadedCount > 0 && <span className="text-base-500"> · {downloadedCount} downloaded</span>}
    </p>
  )

  return (
    <div ref={root} className="space-y-3">
      {!compact && (
        <div className="space-y-2.5">
          <div className="flex min-h-11 items-center justify-between gap-3">
            {progress}
            {selectable && !selecting && (
              <Button
                size="sm"
                data-select-episodes
                onClick={() => {
                  noteKeyboard()
                  setUnsaved(null)
                  download.reset()
                  setConfirmAll(false)
                  setSelecting(true)
                }}
              >
                Select<span className="sr-only"> episodes…</span>
              </Button>
            )}
          </div>
          {released.length > 0 && (
            <div aria-hidden className="h-1 overflow-hidden rounded-full bg-base-800">
              <div
                className={cx(
                  'h-full rounded-full transition-[width] duration-500',
                  done ? 'bg-emerald-400' : 'bg-accent-500',
                )}
                style={{ width: `${(watchedCount / released.length) * 100}%` }}
              />
            </div>
          )}

          {tools && (
            <div className="flex flex-wrap items-center gap-2">
              {filterCount > 1 && <Filters value={show} onChange={filterBy} options={filterOptions} />}
              {spoilerSwitch && (
                <Button variant="ghost" size="sm" onClick={() => setSpoilers(showsAll ? '' : 'off')} disabled={setPref.isPending}>
                  {showsAll ? 'Hide spoilers again' : 'Show all titles'}
                </Button>
              )}
              {canMarkAll && !selecting && (
                <Button variant="ghost" size="sm" onClick={() => setConfirmAll(true)} disabled={confirmAll || markAll.isPending}>
                  Mark all watched
                </Button>
              )}
              {(searchable || pages > 1) && (
                <div className="flex w-full flex-wrap items-center gap-2 sm:ml-auto sm:w-auto">
                  {long && (
                    <Segmented
                      label="Episode order"
                      size="sm"
                      value={newest ? 'newest' : 'oldest'}
                      onChange={(v) => setOrder(v === 'newest')}
                      options={[
                        { value: 'oldest', label: 'Oldest' },
                        { value: 'newest', label: 'Newest' },
                      ]}
                    />
                  )}
                  {searchable && (
                    <SearchInput
                      value={term}
                      onChange={(e) => search(e.target.value)}
                      onClear={() => search('')}
                      placeholder="Find an episode"
                      aria-label="Search episodes"
                      className="w-full sm:w-56"
                    />
                  )}
                  {pages > 1 && pager(false, true)}
                </div>
              )}
            </div>
          )}

          {confirmAll && canMarkAll && (
            <div data-grow="row" className="flex flex-wrap items-center justify-end gap-2 surface p-2.5">
              <span className="mr-auto text-[13px] text-base-300">
                Mark {allFrom} to {allTo} watched?
              </span>
              <ConfirmInline
                tone="accent"
                size="sm"
                label={`Mark ${allFrom}–${allTo}`}
                note={marking(firstUnwatched?.number ?? 1, lastOut.number) ? 'Deletes their files' : undefined}
                onConfirm={() => markAll.mutate(lastOut.number)}
                onCancel={() => setConfirmAll(false)}
                pending={markAll.isPending}
              />
            </div>
          )}
          {markAll.isError && !confirmAll && (
            <Failure
              what="Couldn't mark them"
              error={markAll.error}
              pending={markAll.isPending}
              onRetry={() => markAll.mutate(markAll.variables ?? lastOut.number)}
            />
          )}
        </div>
      )}

      {compact && searchable && (
        <SearchInput
          value={term}
          onChange={(e) => search(e.target.value)}
          onClear={() => search('')}
          placeholder={`Search ${episodes.length} episodes`}
          aria-label="Search episodes"
        />
      )}
      {unsearched}

      {planned && (
        <div className="text-[13px] leading-5 text-base-500">
          <p>
            No episode details yet, so numbers may not match every release.{' '}
            <button
              type="button"
              aria-expanded={why}
              onClick={() => setWhy((v) => !v)}
              className="tap relative font-medium text-accent-300 hover:underline"
            >
              Why
            </button>
          </p>
          {why && (
            <p data-grow="row" className="mt-1 text-base-400">
              Yoru knows only how many episodes the show has, so it numbers them itself, and a release may count them
              differently.
              {!allPlanned && ' Episodes Yoru hasn\'t matched to a release yet say "Not found yet".'}
            </p>
          )}
        </div>
      )}

      {pages > 1 && compact && pager(false)}

      <ul
        ref={list}
        className={cx('space-y-1.5', compact && 'max-h-[70vh] overflow-y-auto scrollbar-thin sm:overscroll-contain')}
      >
        {paged.map((episode) => (
          <EpisodeRow
            key={episode.number}
            animeId={animeId}
            episode={episode}
            art={art}
            unaired={later.has(episode.number)}
            out={later.has(episode.number) ? outWhen(episode.airDate, now) : ''}
            outDay={later.has(episode.number) ? outWhen(episode.airDate, now, false) : ''}
            watched={episode.watched}
            marksFrom={
              firstUnwatched && firstUnwatched.number < episode.number && !later.has(episode.number)
                ? firstUnwatched.display || firstUnwatched.number
                : undefined
            }
            unmarksTo={
              lastWatched && lastWatched.number > episode.number ? lastWatched.display || lastWatched.number : undefined
            }
            active={episode.number === current}
            upNext={episode.number === upNext}
            compact={compact}
            selected={picked.has(episode.number)}
            onToggle={selecting ? toggle : undefined}
            queued={busy.has(episode.number)}
            failed={failedEps.has(episode.number)}
            listed={listed.has(episode.number)}
            onUpNext={toggleUpNext}
            pullWord={pulling.get(episode.number)?.word}
            pullPercent={pulling.get(episode.number)?.percent}
            notFound={
              (episode.missing && episode.number !== current && !arriving(pulling.get(episode.number))) ||
              (!allPlanned && !!episode.planned && !episode.found && !episode.onDisk && !episode.local && !episode.watched)
                ? ['Not found yet', episode.checkedAt && `checked ${sinceLabel(episode.checkedAt, now)}`].filter(Boolean).join(' · ')
                : ''
            }
            guest={guest}
            here={
              hereOf(savedKey(animeId, episode.number))
            }
            autoDeletes={
              !episode.watched &&
              marking(
                firstUnwatched && firstUnwatched.number < episode.number && !later.has(episode.number)
                  ? firstUnwatched.number
                  : episode.number,
                episode.number,
              )
            }
          />
        ))}
        {paged.length === 0 && (
          <li className="surface p-6 text-center text-sm text-base-500">
            {term.trim() || show === 'all'
              ? 'No episode matches that.'
              : show === 'unwatched'
                ? 'All caught up.'
                : 'Nothing downloaded yet.'}
          </li>
        )}
      </ul>

      {pages > 1 && pager(true)}

      {!compact && selecting && (
        <EpisodeSelectBar
          count={picked.size}
          total={released.length}
          notShown={notShown}
          guest={guest}
          paged={pages > 1}
          pageChosen={pageNumbers.length > 0 && pageNumbers.every((n) => picked.has(n))}
          allChosen={selectableAll.length > 0 && selectableAll.every((n) => picked.has(n))}
          noneListed={selectableAll.length === 0}
          onPage={(on) => pick(pageNumbers, on)}
          onAll={(on) => {
            setConfirmMany(false)
            if (on) pick(selectableAll, true)
            else setPicked(new Set())
          }}
          onClose={stopSelecting}
          confirming={confirmMany}
          pending={download.isPending}
          onDownload={() => {
            setUnsaved(null)
            lineUp.reset()
            if (picked.size > 24) setConfirmMany(true)
            else download.mutate(pickedInOrder())
          }}
          onConfirm={() => download.mutate(pickedInOrder(), { onSettled: () => setConfirmMany(false) })}
          onBack={() => setConfirmMany(false)}
          adding={lineUp.isPending}
          onUpNext={() => {
            setUnsaved(null)
            download.reset()
            lineUp.mutate(pickedInOrder())
          }}
          onSave={
            guest
              ? () => {
                  const reason = cannotSave()
                  if (reason) return setUnsaved(reason)
                  saveEpisodes(pickedInOrder().map((episode) => ({ animeId, episode })))
                  toast(`Saving ${picked.size} to this ${device}: see Downloads, This ${device}`, 'info')
                  stopSelecting()
                }
              : undefined
          }
          problem={
            unsaved ? (
              <p role="alert" className="text-[13px] text-red-300">
                {unsaved}
              </p>
            ) : download.isError ? (
              <Failure
                what="Couldn't queue them"
                error={download.error}
                pending={download.isPending}
                onRetry={() => download.mutate(download.variables ?? [])}
              />
            ) : lineUp.isError ? (
              <Failure
                what="Couldn't add them to Up next"
                error={lineUp.error}
                pending={lineUp.isPending}
                onRetry={() => lineUp.mutate(lineUp.variables ?? [])}
              />
            ) : undefined
          }
        />
      )}
    </div>
  )
}

function EpisodeSelectBar({
  count,
  total,
  notShown,
  guest,
  paged,
  pageChosen,
  allChosen,
  noneListed,
  onPage,
  onAll,
  onClose,
  confirming,
  pending,
  onDownload,
  onConfirm,
  onBack,
  adding,
  onUpNext,
  onSave,
  problem,
}: {
  count: number
  total: number
  notShown: number
  guest: boolean
  paged: boolean
  pageChosen: boolean
  allChosen: boolean
  noneListed: boolean
  onPage: (on: boolean) => void
  onAll: (on: boolean) => void
  onClose: () => void
  confirming: boolean
  pending: boolean
  onDownload: () => void
  onConfirm: () => void
  onBack: () => void
  adding: boolean
  onUpNext: () => void
  onSave?: () => void
  problem?: ReactNode
}) {
  const opener = useFocusBack(confirming)
  return (
    <div data-grow="row" className="sticky bottom-[calc(4.5rem+env(safe-area-inset-bottom))] z-30 sm:bottom-4">
      <div
        role="toolbar"
        aria-label="Selected episodes"
        onKeyDown={(e) => {
          if (e.key !== 'Escape' || !confirming || pending) return
          e.preventDefault()
          e.stopPropagation()
          onBack()
        }}
        className="flex flex-wrap items-center gap-x-2 gap-y-1 rounded-card bg-base-750 p-2 shadow-panel"
      >
        {problem && <div className="basis-full px-2 py-1">{problem}</div>}
        {confirming ? (
          <>
            <p className="min-w-0 flex-1 pl-2 text-sm text-base-100 tabular-nums">
              Download {count.toLocaleString()} episodes?
            </p>
            <Button variant="primary" onClick={onConfirm} disabled={pending}>
              {pending ? 'Queuing…' : `Download ${count.toLocaleString()}`}
            </Button>
            <Button variant="ghost" onClick={onBack} disabled={pending} autoFocus>
              Back
            </Button>
          </>
        ) : (
          <>
            <CloseButton onClick={onClose} label="Stop selecting" />
            <p aria-live="polite" className="mr-1 text-sm whitespace-nowrap text-base-200 tabular-nums">
              <span className="font-semibold text-white">{count.toLocaleString()}</span> of {total.toLocaleString()} selected
              {notShown > 0 && ` · ${notShown.toLocaleString()} not shown`}
            </p>
            {paged && (
              <Button variant="ghost" size="sm" onClick={() => onPage(!pageChosen)}>
                {pageChosen ? 'Clear page' : 'Select page'}
              </Button>
            )}
            <Button variant="ghost" size="sm" onClick={() => onAll(!allChosen)} disabled={noneListed}>
              {allChosen ? 'Clear all' : 'Select all'}
            </Button>
            <span className="ml-auto flex flex-wrap items-center justify-end gap-2">
              <Button onClick={onUpNext} disabled={count === 0 || adding}>
                {adding ? 'Adding…' : 'Add to Up next'}
              </Button>
              {onSave && (
                <Button onClick={onSave} disabled={count === 0}>
                  Save here
                </Button>
              )}
              <Button ref={opener} variant="primary" onClick={onDownload} disabled={count === 0 || pending} className="tabular-nums">
                {pending
                  ? 'Queuing…'
                  : ['Download', count > 0 && count.toLocaleString(), guest && 'to the PC'].filter(Boolean).join(' ')}
              </Button>
            </span>
          </>
        )}
      </div>
    </div>
  )
}

function Filters({
  value,
  onChange,
  options,
}: {
  value: Show
  onChange: (v: Show) => void
  options: { value: Show; label: string; hidden?: boolean }[]
}) {
  return (
    <Segmented
      label="Show episodes"
      value={value}
      onChange={onChange}
      options={options.filter((o) => !o.hidden).map(({ value: v, label }) => ({ value: v, label }))}
    />
  )
}

function RangeMenu({
  page,
  pages,
  total,
  rangeFor,
  onPick,
}: {
  page: number
  pages: number
  total: number
  rangeFor: (page: number) => string
  onPick: (page: number) => void
}) {
  const [open, setOpen] = useState(false)
  const close = useCallback(() => setOpen(false), [])
  const ref = useDismiss<HTMLDivElement>(close, open, true)
  const trigger = useRef<HTMLButtonElement>(null)

  const box = useAnchorBox(trigger, open)
  const listRef = useRef<HTMLDivElement>(null)
  useModalFocus(listRef, open)

  return (
    <div className="relative" ref={ref}>
      <button
        ref={trigger}
        type="button"
        aria-haspopup="listbox"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
        className={cx(buttonClass('ghost', 'sm'), 'min-w-36 tabular-nums')}
      >
        {rangeFor(page)}
        <span className="text-base-500">of {total}</span>
        <svg viewBox="0 0 24 24" className="size-3 opacity-70" aria-hidden>
          <path d="m6 9 6 6 6-6" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" />
        </svg>
      </button>

      {open && box &&
        createPortal(
          <div
            ref={listRef}
            role="listbox"
            aria-label="Episode pages"
            onKeyDown={walkOptions}
            data-portal-menu
            style={{
              top: Math.min(box.bottom + 6, window.innerHeight - 300),
              left: Math.max(8, Math.min(box.left, window.innerWidth - 184)),
            }}
            className="fixed z-50 max-h-72 w-44 animate-rise overflow-y-auto rounded-card bg-base-750 p-1 shadow-panel scrollbar-thin"
          >
            {Array.from({ length: pages }, (_, n) => (
              <button
                key={n}
                role="option"
                aria-selected={n === page}
                autoFocus={n === page}
                onClick={() => {
                  onPick(n)
                  setOpen(false)
                }}
                className={cx(
                  'w-full rounded-lg px-3 py-2 text-left text-sm tabular-nums transition-colors pointer-coarse:min-h-11',
                  n === page ? 'bg-accent-500 text-on-accent' : 'text-base-100 hover:bg-base-700',
                )}
              >
                {rangeFor(n)}
              </button>
            ))}
          </div>,
          document.body,
        )}
    </div>
  )
}

const ICON = {
  play: 'M7 4.8v14.4a.8.8 0 0 0 1.2.7l11.5-7.2a.8.8 0 0 0 0-1.4L8.2 4.1a.8.8 0 0 0-1.2.7Z',
  check: 'm5 12.5 4.5 4.5L19 7',
  undo: 'M9 14 4 9l5-5M4 9h10.5a5.5 5.5 0 0 1 0 11H11',
  listAdd: 'M4 7h11M4 12h11M4 17h7M18 14v6m-3-3h6',
  listRemove: 'M4 7h11M4 12h11M4 17h7m4 0h6',
  download: 'M12 4v11m-4.5-4.5L12 15l4.5-4.5M5 20h14',
  clock: 'M12 7.5V12l3 2M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0Z',
  phone: 'M8.5 3h7A1.5 1.5 0 0 1 17 4.5v15a1.5 1.5 0 0 1-1.5 1.5h-7A1.5 1.5 0 0 1 7 19.5v-15A1.5 1.5 0 0 1 8.5 3ZM11 18h2',
  folder: 'M3.5 7.5A1.5 1.5 0 0 1 5 6h4l2 2h8a1.5 1.5 0 0 1 1.5 1.5v8A1.5 1.5 0 0 1 19 19H5a1.5 1.5 0 0 1-1.5-1.5Z',
  eye: 'M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12ZM12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6Z',
  eyeOff:
    'M3 3l18 18M10.6 5.6c.5-.1.9-.1 1.4-.1 6 0 9.5 6.5 9.5 6.5a17 17 0 0 1-2.7 3.5M6.6 6.6C3.9 8.4 2.5 12 2.5 12S6 18.5 12 18.5c1.6 0 3.1-.4 4.4-1.1M9.9 9.9a3 3 0 0 0 4.2 4.2',
  chat: 'M20 12a8 8 0 0 1-11.8 7L4 20l1-4.2A8 8 0 1 1 20 12Z',
}

function Glyph({ d, className }: { d: string; className?: string }) {
  return (
    <svg
      viewBox="0 0 24 24"
      className={className}
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
    >
      <path d={d} />
    </svg>
  )
}

const EpisodeRow = memo(function EpisodeRow({
  animeId,
  episode,
  art,
  watched,
  marksFrom,
  unmarksTo,
  active,
  upNext,
  compact,
  selected,
  onToggle,
  queued,
  pullWord,
  pullPercent = 0,
  failed,
  unaired,
  out,
  outDay,
  listed,
  onUpNext,
  notFound,
  guest,
  here,
  autoDeletes,
}: {
  animeId: number
  episode: Episode
  art: Art
  watched: boolean
  listed: boolean
  onUpNext: (episode: number, listed: boolean) => void
  unaired: boolean
  out: string
  outDay: string
  marksFrom?: number
  unmarksTo?: number
  active: boolean
  upNext?: boolean
  compact?: boolean
  selected?: boolean
  onToggle?: (episode: number) => void
  queued?: boolean
  pullWord?: string
  pullPercent?: number
  failed?: boolean
  notFound: string
  guest: boolean
  here?: Here
  autoDeletes: boolean
}) {
  const row = useRef<HTMLLIElement>(null)
  const synopsis = useId()
  const pull: Pull | undefined = pullWord ? { word: pullWord, percent: pullPercent } : undefined

  useEffect(() => {
    if (!active || !compact) return

    const id = requestAnimationFrame(() => {
      const el = row.current
      const list = el?.closest('ul')
      if (!el || !list) return
      const delta = el.getBoundingClientRect().top - list.getBoundingClientRect().top
      list.scrollTop += delta - list.clientHeight / 2 + el.clientHeight / 2
    })
    return () => cancelAnimationFrame(id)
  }, [active, compact])

  const number = episode.display || episode.number
  const isRevealed = useRevealed()
  const hidden = hides(episode) && !active && !isRevealed(animeId, episode.number)
  const named = !!(episode.titleEn || episode.titleJa)
  const secret = named ? 'title and synopsis' : episode.overview ? 'synopsis' : 'picture'
  const title = hidden && named ? 'Title hidden' : episode.titleEn || episode.titleJa || `Episode ${number}`
  const resumeAt = episode.resumable && typeof episode.position === 'number' && !unaired ? episode.position : undefined
  const played =
    resumeAt !== undefined && episode.duration ? Math.min(100, (resumeAt / episode.duration) * 100) : watched ? 100 : 0
  const pill = !compact

  const qc = useQueryClient()
  const fetch = useMutation({
    meta: { inline: true },
    mutationFn: () => api.post<{ queued: boolean }>('/api/download', { animeId, episode: episode.number }),
    onSuccess: () => refreshDownloads(qc),
  })
  const resetFetch = fetch.reset
  const wasQueued = useRef(queued)
  useEffect(() => {
    if (failed || (wasQueued.current && !queued)) resetFetch()
    wasQueued.current = queued
  }, [failed, queued, resetFetch])
  const isQueued = (fetch.isSuccess && !failed) || queued
  const canDownload = !episode.local && (!episode.onDisk || !!failed || pull?.word === 'Loaded ahead')

  const [confirming, setConfirming] = useState(false)
  const mark = useMutation({
    meta: { inline: true },
    mutationFn: (next: boolean) =>
      api.post('/api/watched', { animeId, episode: episode.number, watched: next }),
    onSettled: () => {
      setConfirming(false)
      refreshListState(qc)
      return qc.invalidateQueries({ queryKey: ['episodes', animeId] }, { cancelRefetch: false })
    },
  })
  const ticked = mark.isPending ? mark.variables : watched

  const spans = watched ? unmarksTo !== undefined : marksFrom !== undefined
  const deletes = autoDeletes
  const tickLabel = watched
    ? unmarksTo !== undefined
      ? `Mark ${number} to ${unmarksTo} not watched`
      : 'Mark not watched'
    : marksFrom !== undefined
      ? `Mark ${marksFrom} to ${number} watched`
      : 'Mark watched'
  const tickName = spans ? tickLabel : `Mark episode ${number} ${watched ? 'not watched' : 'watched'}`

  const digits = String(number).length
  const picture =
    art === 'tile' ? (
      <span
        className={cx(
          'relative grid size-11 shrink-0 place-items-center overflow-hidden rounded-poster font-bold tabular-nums',
          digits <= 2 ? 'text-xl' : digits === 3 ? 'text-base' : 'text-sm',
          active
            ? 'bg-accent-500/20 text-accent-300'
            : watched
              ? 'bg-emerald-400/15 text-emerald-300'
              : unaired
                ? 'bg-base-800 text-base-500'
                : 'bg-base-800 text-base-300',
        )}
      >
        {active ? <PlayingGlyph /> : number}
        {played > 0 && played < 100 && (
          <span className="absolute inset-x-0 bottom-0 h-0.5 bg-base-950/60">
            <span className="block h-full bg-accent-500" style={{ width: `${played}%` }} />
          </span>
        )}
      </span>
    ) : (
      <span
        className={cx(
          'relative aspect-video shrink-0 overflow-hidden rounded-poster bg-base-800',
          compact ? 'w-24' : 'w-28 sm:w-40',
        )}
      >
        {episode.still ? (
          <img
            src={episode.still}
            alt=""
            loading="lazy"
            decoding="async"
            className={cx(
              'size-full object-cover',
              hidden && 'scale-125 blur-xl',
              watched && !active && 'opacity-60',
            )}
          />
        ) : (
          <span
            className={cx(
              'grid size-full place-items-center font-bold tabular-nums',
              digits <= 2 ? 'text-xl' : 'text-base',
              watched ? 'text-emerald-300' : 'text-base-400',
            )}
          >
            {number}
          </span>
        )}
        {active ? (
          <span className="absolute inset-0 grid place-items-center bg-base-950/60 text-accent-300">
            <PlayingGlyph />
          </span>
        ) : (
          !unaired &&
          !onToggle && (
            <span className="absolute inset-0 grid place-items-center">
              <span className="grid size-7 place-items-center rounded-full bg-base-950/70 text-white">
                <PlayGlyph />
              </span>
            </span>
          )
        )}
        {played > 0 && played < 100 && (
          <span className="absolute inset-x-0 bottom-0 h-1 bg-base-950/60">
            <span className="block h-full bg-accent-500" style={{ width: `${played}%` }} />
          </span>
        )}
      </span>
    )

  const state: { node: ReactNode; className?: string } | null = unaired
    ? { node: out, className: 'font-medium text-sky-300' }
    : active
      ? { node: 'Now playing', className: 'font-medium text-accent-300' }
      : resumeAt !== undefined
        ? { node: `Resume ${clockTime(resumeAt)}`, className: 'font-medium text-accent-300' }
        : upNext && !listed
          ? { node: 'Next', className: 'font-medium text-accent-300' }
          : watched && !listed && !compact
            ? { node: 'Watched', className: cx('font-medium text-emerald-300', pill && 'sm:hidden') }
            : null

  const facts: { node: ReactNode; className?: string }[] = []
  if (state) facts.push(state)
  if (listed) facts.push({ node: 'In Up next', className: 'font-medium text-accent-300' })
  if (hasFiller(episode) || episode.recap) facts.push({ node: <EpisodeKind episode={episode} /> })
  if (!unaired && notFound) facts.push({ node: notFound })
  if (!unaired) {
    if (pull && !episode.local) {
      facts.push({
        node: (
          <>
            <Fact icon={pull.word === 'Downloading' ? ICON.download : ICON.clock} word={pull.word} compact={compact} />
            {pull.percent > 0 && pull.word !== 'Loaded ahead' && <span className="text-base-400 tabular-nums"> {pull.percent}%</span>}
          </>
        ),
      })
    } else if (failed && !episode.local) facts.push({ node: 'Download failed', className: 'text-red-300' })
    else if (episode.onDisk) facts.push({ node: <Fact icon={ICON.download} word="Downloaded" compact={compact} done /> })
    else if (episode.local) facts.push({ node: <Fact icon={ICON.folder} word="Local file" compact={compact} done /> })
    else if (isQueued) facts.push({ node: <Fact icon={ICON.clock} word="Queued for download" compact={compact} /> })
    if (here === 'failed') facts.push({ node: HERE_WORDS.failed, className: 'text-red-300' })
    else if (here) {
      facts.push({ node: <Fact icon={ICON.phone} word={HERE_WORDS[here]} compact={compact} done={here === 'saved'} /> })
    }
    if (episode.runtime) facts.push({ node: `${episode.runtime} min` })
    if (!compact && episode.airDate) facts.push({ node: airDay(episode.airDate) })
    if (episode.score) {
      facts.push({
        node: (
          <span title="MyAnimeList members' rating, out of 5" className="text-amber-300">
            ★ {episode.score.toFixed(1)}/5
          </span>
        ),
      })
    }
  }

  const text = (
    <span className="block min-w-0 flex-1">
      <span
        className={cx(
          'text-sm font-medium',
          art === 'still' ? 'line-clamp-2' : 'line-clamp-1',
          unaired || hidden ? 'text-base-400' : watched && !active ? 'text-base-100/70' : 'text-base-100',
        )}
      >
        {art === 'still' && named && <span className="tabular-nums">{number}. </span>}
        {title}
      </span>
      {facts.length > 0 && (
        <span className={cx('mt-0.5 block text-[13px] text-base-500', compact ? 'line-clamp-2' : 'truncate')}>
          {facts.map((fact, i) => (
            <span key={i} className={fact.className}>
              {fact.node}
              {i < facts.length - 1 && <span className="font-normal text-base-500"> · </span>}
            </span>
          ))}
        </span>
      )}
      {!compact &&
        episode.overview &&
        (hidden ? (
          <span className="mt-0.5 hidden text-[13px] text-base-500 sm:block">
            {named ? 'Title and synopsis' : 'Synopsis'} hidden to avoid spoilers
          </span>
        ) : (
          <span
            id={synopsis}
            className={cx(
              'mt-0.5 hidden text-[13px] leading-5 text-base-400',
              art === 'still' ? 'sm:line-clamp-2' : 'sm:line-clamp-1',
            )}
          >
            {episode.overview}
          </span>
        ))}
    </span>
  )

  const stateWords = [
    active ? 'playing' : upNext ? 'next' : '',
    watched ? 'watched' : '',
    resumeAt !== undefined ? `resume at ${clockTime(resumeAt)}` : '',
    pull && !episode.local
      ? `${pull.word.toLowerCase()}${pull.percent > 0 && pull.word !== 'Loaded ahead' ? ` ${pull.percent}%` : ''}`
      : failed && !episode.local
        ? 'download failed'
        : episode.onDisk
          ? 'downloaded'
          : episode.local
            ? 'local file'
            : isQueued
              ? 'queued for download'
              : '',
    here ? HERE_WORDS[here].toLowerCase() : '',
    listed ? 'in Up next' : '',
    episode.runtime ? `${episode.runtime} minutes` : '',
    episode.score ? `rated ${episode.score.toFixed(1)} of 5` : '',
    notFound.toLowerCase(),
    hasFiller(episode) ? (episode.filler === 'mixed' ? 'part filler' : 'filler') : '',
    episode.recap ? 'recap' : '',
  ].filter(Boolean)

  const markFromMenu = () => (spans || deletes ? setConfirming(true) : mark.mutate(!watched))
  const saveReason = cannotSave()
  const groups: (MoreItem | false)[][] = onToggle
    ? []
    : [
        [
          !active && {
            label: 'Play',
            to: `/watch/${animeId}/${episode.number}`,
            replace: compact,
            icon: <Glyph d={ICON.play} />,
            disabled: unaired,
            note: unaired ? <span className="text-sky-300">{outDay}</span> : undefined,
          },
        ],
        [
          {
            label: tickLabel,
            run: markFromMenu,
            icon: <Glyph d={watched ? ICON.undo : ICON.check} />,
            disabled: unaired || mark.isPending,
          },
        ],
        [
          {
            label: listed ? 'Remove from Up next' : 'Add to Up next',
            run: () => onUpNext(episode.number, listed),
            icon: <Glyph d={listed ? ICON.listRemove : ICON.listAdd} />,
            disabled: unaired && !listed,
          },
          canDownload && {
            label: isQueued ? 'Queued for download' : fetch.isPending ? 'Queuing…' : guest ? 'Download to the PC' : 'Download',
            run: () => fetch.mutate(),
            icon: <Glyph d={isQueued ? ICON.clock : ICON.download} />,
            disabled: unaired || fetch.isPending || isQueued,
            note: unaired ? <span className="text-sky-300">{outDay}</span> : undefined,
          },
          guest &&
            (here
              ? {
                  label: here === 'failed' ? `${HERE_WORDS.failed} · Try again` : HERE_WORDS[here],
                  ...(here === 'failed' ? { run: () => retrySave(savedKey(animeId, episode.number)) } : { to: '/saved' }),
                  icon: <Glyph d={ICON.phone} />,
                }
              : {
                  label: 'Save to this device',
                  run: () => saveEpisodes([{ animeId, episode: episode.number }]),
                  icon: <Glyph d={ICON.phone} />,
                  disabled: unaired || !!saveReason,
                  note: unaired ? undefined : saveReason,
                }),
        ],
        [
          hides(episode) &&
            !active && {
              label: `${hidden ? 'Show' : 'Hide'} ${secret}`,
              run: () => (hidden ? reveal : conceal)(animeId, episode.number),
              icon: <Glyph d={hidden ? ICON.eye : ICON.eyeOff} />,
            },
          !!episode.forumUrl && {
            label: 'Discuss on MyAnimeList',
            href: episode.forumUrl,
            icon: <Glyph d={ICON.chat} />,
          },
        ],
      ]
  const more = groups.flatMap((group) =>
    group.filter((item): item is MoreItem => !!item).map((item, i) => (i === 0 ? { ...item, divider: true } : item)),
  )
  const menu = more.length > 0 && (
    <MoreMenu
      label={`More for episode ${number}`}
      menuLabel={`Episode ${number}`}
      title={`Episode ${number}`}
      detail={unaired ? out : named && !hidden ? title : undefined}
      items={more}
      className="size-11 rounded-full sm:size-10"
    />
  )

  const toggleButton = !onToggle && (
    <button
      type="button"
      onClick={() => {
        if (mark.isPending) return
        if (confirming) setConfirming(false)
        else if (spans || deletes) setConfirming(true)
        else mark.mutate(!watched)
      }}
      disabled={unaired}
      aria-disabled={mark.isPending || undefined}
      aria-label={tickName}
      title={unaired ? out : tickLabel}
      className={cx(
        'tap press relative flex h-11 min-w-11 shrink-0 items-center justify-center gap-1.5 rounded-full transition-[background-color,color,transform] sm:h-10 sm:min-w-10',
        ticked
          ? cx('text-emerald-400 hover:bg-emerald-400/10', pill && 'sm:bg-emerald-400/15 sm:pr-3.5 sm:pl-2.5 sm:hover:bg-emerald-400/25')
          : 'text-base-500 hover:bg-base-800 hover:text-base-200 disabled:text-base-600 disabled:hover:bg-transparent',
      )}
    >
      {ticked ? <DoneGlyph /> : <RingGlyph />}
      {pill && ticked && <span className="hidden text-[13px] font-medium text-emerald-300 sm:inline">Watched</span>}
    </button>
  )

  const controls = !onToggle && (
    <span className="flex shrink-0 items-center">
      {toggleButton}
      {menu}
    </span>
  )

  const pad = art === 'tile' ? (compact ? 'py-1.5' : 'py-2.5 sm:py-1.5') : 'py-2'
  const lead = 'flex min-w-0 flex-1 items-center gap-3 pr-2 pl-3'

  const markFailed = mark.isError && !confirming && mark.variables !== watched
  const failures = !onToggle && (confirming || markFailed || fetch.isError) && (
    <div data-grow="row" className="space-y-2 px-3 pb-2.5">
      {confirming && (
        <div className="flex flex-wrap items-center justify-end gap-2">
          <span className="mr-auto text-[13px] text-base-300">{tickLabel}?</span>
          <ConfirmInline
            tone="accent"
            size="sm"
            label={
              watched
                ? unmarksTo !== undefined
                  ? `Unmark ${number}–${unmarksTo}`
                  : `Unmark ${number}`
                : marksFrom !== undefined
                  ? `Mark ${marksFrom}–${number}`
                  : `Mark ${number}`
            }
            note={deletes ? (spans ? 'Deletes files' : 'Deletes a file') : undefined}
            onConfirm={() => mark.mutate(!watched)}
            onCancel={() => setConfirming(false)}
            pending={mark.isPending}
          />
        </div>
      )}
      {markFailed && (
        <Failure
          what="Couldn't mark"
          error={mark.error}
          pending={mark.isPending}
          onRetry={() => mark.mutate(mark.variables ?? !watched)}
        />
      )}
      {fetch.isError && (
        <Failure what="Couldn't queue" error={fetch.error} pending={fetch.isPending} onRetry={() => fetch.mutate()} />
      )}
    </div>
  )

  return (
    <li
      ref={row}
      className={cx(
        'relative overflow-hidden rounded-card transition-colors',
        active
          ? 'bg-base-900 bg-[linear-gradient(var(--tint),var(--tint))] shadow-[inset_3px_0_0_var(--color-accent-500)]'
          : onToggle && selected
            ? 'bg-base-900 bg-[linear-gradient(var(--tint),var(--tint))]'
            : upNext && !unaired
              ? 'bg-base-850'
              : unaired
                ? 'bg-base-900/60'
                : 'bg-base-900 hover:bg-base-850',
      )}
    >
      {unaired ? (
        <div className="flex items-center pr-1 sm:pr-2">
          <div className={cx(lead, pad)}>
            {picture}
            {text}
          </div>
          {controls}
        </div>
      ) : onToggle ? (
        <button
          type="button"
          onClick={() => onToggle(episode.number)}
          aria-pressed={selected}
          className={cx('flex w-full items-center gap-3 px-3 text-left', pad)}
        >
          <span
            aria-hidden
            className={cx(
              'grid size-6 shrink-0 place-items-center rounded-md border-2 text-on-accent',
              selected ? 'border-accent-500 bg-accent-500' : 'border-base-500',
            )}
          >
            {selected && <Glyph d={ICON.check} className="size-4" />}
          </span>
          {picture}
          {text}
        </button>
      ) : (
        <div className="flex items-center pr-1 sm:pr-2">
          <Link
            to={`/watch/${animeId}/${episode.number}`}
            replace={compact}
            aria-current={active ? 'true' : undefined}
            aria-label={[hidden ? `Episode ${number}` : `Episode ${number}: ${title}`, ...stateWords].join(', ')}
            aria-describedby={!compact && !hidden && episode.overview ? synopsis : undefined}
            className={cx(
              lead,
              pad,
              'rounded-lg outline-none focus-visible:ring-2 focus-visible:ring-accent-400 focus-visible:ring-inset',
            )}
          >
            {picture}
            {text}
          </Link>
          {controls}
        </div>
      )}
      {failures}
    </li>
  )
})

function Fact({ icon, word, compact, done }: { icon: string; word: string; compact?: boolean; done?: boolean }) {
  return (
    <span className={cx('inline-flex items-center gap-1 align-bottom', done ? 'font-medium text-emerald-300' : 'text-base-400')}>
      <Glyph d={icon} className="size-3.5" />
      <span className={compact ? 'sr-only' : 'max-sm:sr-only'}>{word}</span>
    </span>
  )
}

function Failure({
  what,
  error,
  pending,
  onRetry,
}: {
  what: string
  error: unknown
  pending: boolean
  onRetry: () => void
}) {
  return (
    <div className="flex items-center justify-end gap-2">
      <p role="alert" className="mr-auto min-w-0 text-[13px] text-red-300">
        {what}: {(error as Error).message}
      </p>
      <Button size="sm" onClick={onRetry} disabled={pending} aria-label={`${what}. Try again`}>
        Try again
      </Button>
    </div>
  )
}

function RingGlyph() {
  return (
    <svg viewBox="0 0 24 24" className="size-6 shrink-0" aria-hidden>
      <circle cx="12" cy="12" r="9.25" fill="none" stroke="currentColor" strokeWidth="1.75" />
    </svg>
  )
}

function DoneGlyph() {
  return (
    <svg viewBox="0 0 24 24" className="size-6 shrink-0" aria-hidden>
      <circle cx="12" cy="12" r="10" fill="currentColor" />
      <path
        d="m7.5 12.5 3 3 6-6.5"
        fill="none"
        stroke="var(--color-base-950)"
        strokeWidth="2.4"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  )
}

function PlayGlyph() {
  return (
    <svg viewBox="0 0 24 24" className="size-3.5 translate-x-px" aria-hidden>
      <path d="M8 5.5v13l11-6.5-11-6.5Z" fill="currentColor" />
    </svg>
  )
}

function PlayingGlyph() {
  return (
    <svg viewBox="0 0 24 24" className="size-5" fill="currentColor" aria-hidden>
      <rect x="5" y="10" width="3" height="9" rx="1" />
      <rect x="10.5" y="5" width="3" height="14" rx="1" />
      <rect x="16" y="12" width="3" height="7" rx="1" />
    </svg>
  )
}
