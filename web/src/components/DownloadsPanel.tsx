import { useCallback, useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { Link, useLocation } from 'react-router-dom'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { activityWords, deviceActivity, joinActivity, pcActivity, useDoneFlash } from '../lib/activity'
import { api } from '../lib/api'
import {
  copyText,
  downloadProgress,
  downloadsReport,
  engineWords,
  NETWORK_SETTING,
  retryNote,
  savingPlaces,
  sortDownloads,
  wholePercent,
  type EpisodeRow,
} from '../lib/downloads'
import { bytes, cx, episodeSpan } from '../lib/format'
import { savedKey, useSaved } from '../lib/offline'
import { refreshDownloads, useAccess, useDownloadQueue, useDownloads, useSpeedUnit, type Download, type Queued } from '../lib/queries'
import { ActivityMark } from './ActivityRing'
import { SavingJob } from './SavingJob'
import { Badge, Button, ProgressBar } from './ui'
import { useAnchorBox, useDismiss, useModalFocus } from '../lib/hooks'
import { useHiddenKeys } from '../lib/undo'
import { plainKey, usePortalHome } from './keys'

export function DownloadsPanel() {
  const [open, setOpen] = useState(false)
  const [glance, setGlance] = useState(false)
  const [copied, setCopied] = useState('')
  const close = useCallback(() => setOpen(false), [])
  const ref = useDismiss<HTMLDivElement>(close, open)
  const trigger = useRef<HTMLButtonElement>(null)
  const home = usePortalHome()

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (plainKey(e) !== 'd' || e.repeat || document.querySelector('[aria-modal="true"]')) return
      setGlance(true)
      setOpen((v) => !v)
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])

  const downloads = useDownloads()
  const queue = useDownloadQueue()
  const missing = !downloads.data ? downloads : !queue.data ? queue : null
  const unit = useSpeedUnit()
  const hidden = useHiddenKeys()
  const sections = sortDownloads(downloads.data?.items ?? [], queue.data?.items ?? [], hidden)
  const { active, held, finished, searching, waitingQueue, failed } = sections
  const busy = active.length + searching.length
  const access = useAccess()
  const device = useSaved()
  const elsewhere = !!access.data && !access.data.host
  const jobs = elsewhere ? device.jobs : []
  const places = savingPlaces(jobs, device.status)
  const activity = joinActivity(pcActivity(sections), deviceActivity(jobs, device.status, elsewhere ? (device.saved?.length ?? 0) : 0))
  const done = useDoneFlash(activity)
  const words = activityWords(activity, done)
  const { pathname } = useLocation()
  const here = pathname.startsWith('/downloads') || pathname.startsWith('/saved')

  const qc = useQueryClient()
  const paused = queue.data?.paused ?? false
  const pauseAll = useMutation({
    mutationFn: (pause: boolean) => api.post(`/api/download/queue/${pause ? 'pause' : 'resume'}`),
    onSuccess: () => refreshDownloads(qc),
  })
  const engine = downloads.data?.engine
  const short = paused || engine ? undefined : queue.data?.short
  const watching = !paused && !engine && (queue.data?.watching ?? false) && sections.line.some((x) => x.q?.state === 'pending')
  const stopped = paused || !!short || !!queue.data?.watching
  const proceed = useMutation({
    mutationFn: () => api.post('/api/download/queue/proceed'),
    onSuccess: () => refreshDownloads(qc),
  })

  const copiedTimer = useRef(0)
  useEffect(() => () => window.clearTimeout(copiedTimer.current), [])
  const copy = async () => {
    setCopied((await copyText(downloadsReport(sections, unit, stopped), home)) ? 'Copied' : "Couldn't copy")
    window.clearTimeout(copiedTimer.current)
    copiedTimer.current = window.setTimeout(() => setCopied(''), 2000)
  }

  const anchored = useAnchorBox(trigger, open)
  const measured = home === document.body ? anchored : undefined
  const box = measured && measured.width > 0 ? measured : undefined
  const panel = useRef<HTMLDivElement>(null)
  const tabbed = useRef(false)
  useModalFocus(panel, open && !glance, tabbed)
  useEffect(() => {
    tabbed.current = false
    if (!open || !glance) return
    const onTab = (e: KeyboardEvent) => {
      if (e.key !== 'Tab' || e.shiftKey || e.defaultPrevented || document.querySelector('[aria-modal="true"]')) return
      if (!panel.current?.contains(document.activeElement)) e.preventDefault()
      tabbed.current = true
      setGlance(false)
    }
    document.addEventListener('keydown', onTab)
    return () => document.removeEventListener('keydown', onTab)
  }, [open, glance])

  return (
    <div className="relative shrink-0" ref={ref}>
      <button
        ref={trigger}
        type="button"
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-current={here ? 'page' : undefined}
        aria-label={words ? `Downloads, ${words}` : 'Downloads'}
        title="Downloads (D)"
        onClick={() => {
          setGlance(false)
          setOpen((v) => !v)
        }}
        className={cx(
          'tap relative grid size-9 place-items-center rounded-full transition-colors hover:bg-base-800 hover:text-white',
          here ? 'bg-base-800 text-accent-300' : 'text-base-300',
        )}
      >
        <ActivityMark activity={activity} done={done}>
          <ArrowIcon />
        </ActivityMark>
      </button>
      <p aria-live="polite" className="sr-only">
        {open && glance && `Downloads open${words && `, ${words}`}. Press Tab to go there.`}
      </p>

      {open &&
        createPortal(
          <div
            ref={panel}
            role="dialog"
            aria-label="Downloads"
            data-portal-menu
            style={{
              top: box ? box.bottom + 8 : 16,
              right: box ? Math.max(8, window.innerWidth - box.right) : 16,
            }}
            className="fixed z-50 w-96 max-w-[calc(100vw-1rem)] animate-rise overflow-hidden rounded-sheet bg-base-750 shadow-panel"
          >
            <div className="flex items-center justify-between gap-2 border-b border-line px-3 py-2">
              <p className="text-sm font-medium text-base-100">
                Downloads
                {paused && (
                  <span className="ml-1.5">
                    <Badge tone="warning">Paused</Badge>
                  </span>
                )}
              </p>
              <div className="flex items-center gap-1">
                {(paused || busy + held.length + waitingQueue.length > 0) && (
                  <button
                    onClick={() => pauseAll.mutate(!paused)}
                    disabled={pauseAll.isPending}
                    title={paused ? 'Start downloading again' : 'Stop every download until you resume'}
                    className="rounded px-1.5 py-0.5 text-xs text-base-300 transition-colors hover:bg-base-800 hover:text-white pointer-coarse:min-h-11 pointer-coarse:px-3"
                  >
                    {paused ? 'Resume' : 'Pause all'}
                  </button>
                )}
                <button
                  onClick={copy}
                  title="Copy this list as text, to paste into a report"
                  className="rounded px-1.5 py-0.5 text-xs text-base-400 transition-colors hover:bg-base-800 hover:text-white pointer-coarse:min-h-11 pointer-coarse:px-3"
                >
                  <span aria-live="polite">{copied || 'Copy details'}</span>
                </button>
              </div>
            </div>

            {engine && (
              <div className="flex items-center justify-between gap-3 border-b border-line px-3 py-2 text-xs text-base-300">
                <p role="status">{engineWords(engine, paused)}</p>
                {engine.adapter && access.data?.host && (
                  <Link
                    to={NETWORK_SETTING}
                    onClick={close}
                    className="tap relative shrink-0 font-medium text-accent-300 hover:underline"
                  >
                    Network setting
                  </Link>
                )}
              </div>
            )}

            {watching && (
              <div className="flex items-center justify-between gap-3 border-b border-line px-3 py-2 text-xs text-base-300">
                <p>Waiting until the episode being watched has downloaded.</p>
                <button
                  onClick={() => proceed.mutate()}
                  disabled={proceed.isPending}
                  className="shrink-0 rounded bg-base-800 px-2 py-1 text-xs font-medium text-base-100 transition-colors hover:bg-base-750 pointer-coarse:min-h-11"
                >
                  Download anyway
                </button>
              </div>
            )}

            {short && (
              <div className="flex items-center justify-between gap-3 border-b border-line px-3 py-2 text-xs text-base-300">
                <p>
                  Downloads wait for room: {access.data?.host ? short.drive : 'the PC'} has {bytes(short.freeBytes)} free, and they need{' '}
                  {bytes(short.needBytes)}.
                </p>
                <Link
                  to="/downloads?on=pc&free=1"
                  onClick={close}
                  className="tap relative shrink-0 font-medium text-accent-300 hover:underline"
                >
                  Free space
                </Link>
              </div>
            )}

            <div className="max-h-[60vh] overflow-y-auto scrollbar-thin">
              {jobs.length > 0 && (
                <div className="border-b border-base-700 px-3 pt-2">
                  <p className="text-xs font-medium text-base-200">Saving to this device</p>
                  <ul className="divide-y divide-line">
                    {jobs.map((j) => {
                      const key = savedKey(j.animeId, j.episode)
                      return <SavingJob key={key} job={j} status={device.status.get(key)} place={places.get(key) ?? 0} compact />
                    })}
                  </ul>
                </div>
              )}

              {missing && missing.isError && !missing.isFetching ? (
                <div role="status" className="flex items-center justify-center gap-3 px-3 py-6 text-xs text-base-400">
                  Couldn't load downloads.
                  <Button size="sm" onClick={() => refreshDownloads(qc)}>
                    Try again
                  </Button>
                </div>
              ) : missing ? (
                <p className="px-3 py-6 text-center text-xs text-base-500">Loading…</p>
              ) : busy + held.length + waitingQueue.length + failed.length === 0 ? (
                <p className="px-3 py-6 text-center text-xs text-base-500">
                  {jobs.length > 0 ? 'Nothing is downloading on the PC.' : 'Nothing is downloading.'}
                </p>
              ) : (
                <ul className="space-y-2.5 p-2.5">
                  {byShow([
                    ...searching.map((q) => ({ q, note: q.found ? 'Waiting for people sharing it' : 'Finding a release…' })),
                    ...active.map((d) => ({ d })),
                    ...held.map((d) => ({ d })),
                    ...waitingQueue.map((q) => ({ q, note: q.state === 'paused' ? 'paused' : 'waiting' })),
                    ...failed.map((q) => ({ q, note: q.error ?? 'failed', failed: true })),
                  ]).map((g) => (
                    <ShowCard key={g.key} group={g} stopped={stopped} />
                  ))}
                </ul>
              )}
            </div>

            <Link
              to="/downloads"
              onClick={close}
              className="block border-t border-base-700 px-3 py-2.5 text-center text-sm font-medium text-accent-300 transition-colors hover:bg-base-800"
            >
              {finished.length > 0 ? `${finished.length} on disk · See all downloads` : 'See all downloads'}
            </Link>
          </div>,
          home,
        )}
    </div>
  )
}

const row = 'rounded-lg bg-base-800 px-3 py-2.5'

interface Entry {
  d?: EpisodeRow
  q?: Queued
  note?: string
  failed?: boolean
}

interface ShowGroup {
  key: string
  title: string
  cover?: string
  entries: Entry[]
}

function byShow(entries: Entry[]): ShowGroup[] {
  const groups: ShowGroup[] = []
  const index = new Map<string, ShowGroup>()
  for (const e of entries) {
    const animeId = e.d?.animeId ?? e.q?.animeId
    const stray = !animeId || (e.d && !e.d.title)
    const key = stray ? `t-${e.d?.infoHash ?? `${e.q?.animeId}-${e.q?.epKey}`}` : `a-${animeId}`
    let g = index.get(key)
    if (!g) {
      const title = e.d?.title ?? e.q?.title ?? (e.d ? e.d.name : `Anime ${animeId}`)
      g = { key, title, cover: e.d?.cover ?? e.q?.cover ?? undefined, entries: [] }
      index.set(key, g)
      groups.push(g)
    }
    g.entries.push(e)
  }
  return groups
}

const justWaiting = (e: Entry) => !!e.q && e.note === 'waiting' && !e.q.torrent && !e.q.error

function ShowCard({ group, stopped }: { group: ShowGroup; stopped: boolean }) {
  const waiting = group.entries.filter(justWaiting).map((e) => e.q!.episode)
  const first = group.entries.findIndex(justWaiting)
  return (
    <li data-grow="row" className={row}>
      <div className="flex items-center gap-2">
        {group.cover && <img src={group.cover} alt="" loading="lazy" className="h-9 w-6 shrink-0 rounded object-cover" />}
        <p className="truncate text-xs font-medium text-base-100">{group.title}</p>
      </div>
      <ul className="mt-2.5 space-y-2.5">
        {group.entries.map((e, i) =>
          i === first ? (
            <li key="waiting">
              <p className="flex items-baseline gap-2 text-xs">
                <span className="shrink-0 font-medium text-base-200">{episodeSpan(waiting)}</span>
                <span className="text-base-500">waiting</span>
              </p>
            </li>
          ) : justWaiting(e) ? null : e.d ? (
            <EpisodeLine key={e.d.key} d={e.d} stopped={stopped} />
          ) : (
            <QueuedLine key={`${e.q!.animeId}-${e.q!.epKey}`} {...e} stopped={stopped} />
          ),
        )}
      </ul>
    </li>
  )
}

function EpisodeLine({ d, stopped }: { d: Download; stopped: boolean }) {
  const label = d.title && d.episodes.length > 0 ? `Episode${d.episodes.length > 1 ? 's' : ''} ${d.episode}` : ''
  const retry = retryNote(d.queued, stopped)
  const unit = useSpeedUnit()
  return (
    <li data-grow="row" title={d.name}>
      <p className="flex items-baseline gap-2 text-xs">
        {label && <span className="shrink-0 font-medium text-base-200">{label}</span>}
        {d.pinned && <span className="shrink-0 text-accent-300">playing</span>}
        <span className="min-w-0 truncate text-base-500">{downloadProgress(d, unit)}</span>
      </p>
      {retry && <p className="text-xs [overflow-wrap:anywhere] text-amber-300">{retry} · {d.queued?.error}</p>}
      <ProgressBar value={d.percent} label="Downloaded" className="mt-1.5" />
    </li>
  )
}

function QueuedLine({ q, note, failed, stopped }: Entry & { stopped: boolean }) {
  const got = q!.torrent
  const again = retryNote(q, stopped)
  const qc = useQueryClient()
  const retry = useMutation({
    mutationFn: () => api.post('/api/download', { animeId: q!.animeId, episode: q!.episode }),
    onSuccess: () => refreshDownloads(qc),
  })
  return (
    <li data-grow="row">
      <p className="flex flex-wrap items-baseline gap-x-2 text-xs">
        <span className="shrink-0 font-medium text-base-200">Episode {q!.episode}</span>
        {got && <span className="shrink-0 text-base-500">{wholePercent(got.percent)}% on disk</span>}
        {note && !again && (
          <span className={failed ? 'order-last basis-full [overflow-wrap:anywhere] text-red-300' : 'text-base-500'}>{note}</span>
        )}
        {failed && (
          <button
            onClick={() => retry.mutate()}
            disabled={retry.isPending}
            className="tap relative ml-auto shrink-0 rounded px-1.5 text-xs font-medium text-accent-300 hover:text-accent-200 pointer-coarse:min-h-11"
          >
            {retry.isPending ? 'Trying…' : 'Try again'}
          </button>
        )}
      </p>
      {again && (
        <p className="text-xs [overflow-wrap:anywhere] text-amber-300">
          {again} · {q!.error}
        </p>
      )}
      {got && <ProgressBar value={got.percent} label="Downloaded" className="mt-1.5" />}
    </li>
  )
}

function ArrowIcon() {
  return (
    <svg viewBox="0 0 24 24" className="size-5" aria-hidden>
      <path
        d="M12 4v10m0 0 4-4m-4 4-4-4M5 18h14"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.6"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  )
}
