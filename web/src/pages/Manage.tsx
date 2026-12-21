import { Fragment, useEffect, useRef, useState, type CSSProperties, type HTMLAttributes, type ReactNode } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { DndContext, KeyboardSensor, PointerSensor, closestCenter, useSensor, useSensors, type DragEndEvent } from '@dnd-kit/core'
import { SortableContext, arrayMove, sortableKeyboardCoordinates, useSortable, verticalListSortingStrategy } from '@dnd-kit/sortable'
import { CSS } from '@dnd-kit/utilities'
import { Link, useNavigate, useSearchParams } from 'react-router-dom'
import { api, ApiError, fetchAuthed, type DownloadFile, type Page } from '../lib/api'
import { downloadLabel, PACES, readiedNote, retryNote, rowKey, sortDownloads, type DownloadPart, type DownloadSections, type EpisodeRow } from '../lib/downloads'
import { bytes, cx, playLabel, relativeTime, speed } from '../lib/format'
import {
  refreshDownloads,
  useAccess,
  useDownloadEpisodes,
  useDownloadQueue,
  useDownloads,
  useBetterCopies,
  useDriveRoom,
  useReleaseHolds,
  useNow,
  usePrefs,
  useSetPref,
  useSpeedUnit,
  type Download,
  type DriveRoom,
  type Queued,
  type ReleaseHold,
  type BetterCopy,
} from '../lib/queries'
import { BetterCopyOffer } from '../components/BetterCopy'
import { BottomSheet } from '../components/BottomSheet'
import {
  CheckBox,
  ChevronGlyph,
  CrossGlyph,
  DownloadIcon,
  EpisodeArt,
  type EpisodeLook,
  FreeRow,
  iconButton,
  PanelCard,
  PauseGlyph,
  PlayGlyph,
  Poster,
  RetryGlyph,
  SelectBar,
  ShelfTools,
  StorageCard,
} from '../components/DownloadsBits'
import { MoreMenu, type MoreItem } from '../components/MoreMenu'
import { ValueMenu } from '../components/ValueMenu'
import { cannotSave, saveEpisodes, savedKey, sendWatched, useSaved, useWatched } from '../lib/offline'
import {
  Badge,
  Button,
  Empty,
  ErrorState,
  FilterToggle,
  LinkButton,
  ConfirmInline,
  PageHeader,
  Pager,
  ProgressBar,
  RefreshFailed,
  Segmented,
  Skeleton,
  TextInput,
} from '../components/ui'
import { useClampPage, useDebounced, useMediaQuery } from '../lib/hooks'
import { buttonClass } from '../lib/ui'
import { toast } from '../lib/toast'
import { AutoDeleteAsk } from '../components/AutoDeleteChoice'
import { useAutoDeleteChoice } from '../lib/autoDelete'
import { ReleasePicker } from '../components/ReleasePicker'
import {
  aboutLeft,
  episodeCount,
  lastSide,
  LOW_BYTES,
  LOW_SHARE,
  ordinal,
  rememberSide,
  sortShelf,
  useDeviceWord,
  useSort,
  type Side,
} from '../lib/shelf'
import { conceal, reveal, useRevealed } from '../lib/spoilers'
import { removeWithUndo, useHiddenKeys, type Removal } from '../lib/undo'
import { DeviceFreeUp, DeviceList, DeviceSettings, DeviceStorage } from './Saved'
import { NotificationsView } from '../components/NotificationsView'

export function Notifications() {
  return <NotificationsView />
}

function FolderIcon() {
  return (
    <svg viewBox="0 0 24 24" className="size-6" aria-hidden>
      <path
        d="M4 7.5A1.5 1.5 0 0 1 5.5 6h3.4a1.5 1.5 0 0 1 1.2.6l.9 1.2h7.5A1.5 1.5 0 0 1 20 9.3v8.2a1.5 1.5 0 0 1-1.5 1.5h-13A1.5 1.5 0 0 1 4 17.5v-10Z"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.6"
        strokeLinejoin="round"
      />
    </svg>
  )
}

function KeepGlyph({ filled }: { filled: boolean }) {
  return (
    <svg viewBox="0 0 24 24" className="size-4" aria-hidden>
      <path d="M9 3.5h6l-1 6 3.5 3.5v1.5h-11V13L10 9.5l-1-6Z" fill={filled ? 'currentColor' : 'none'} {...stroke} />
      <path d="M12 14.5V21" fill="none" {...stroke} />
    </svg>
  )
}

const stroke = { stroke: 'currentColor', strokeWidth: 2, strokeLinecap: 'round', strokeLinejoin: 'round' } as const

function FrontGlyph() {
  return (
    <svg viewBox="0 0 24 24" className="size-4" aria-hidden>
      <path d="M5 5h14M12 20V9m-5 5 5-5 5 5" fill="none" {...stroke} />
    </svg>
  )
}

function SwapGlyph() {
  return (
    <svg viewBox="0 0 24 24" className="size-4" aria-hidden>
      <path d="M4 8h13m0 0-3-3m3 3-3 3M20 16H7m0 0 3-3m-3 3 3 3" fill="none" {...stroke} />
    </svg>
  )
}

function GripGlyph() {
  return (
    <svg viewBox="0 0 24 24" className="size-3.5" aria-hidden fill="currentColor">
      {[6, 12, 18].flatMap((y) => [9, 15].map((x) => <circle key={`${x}-${y}`} cx={x} cy={y} r={1.6} />))}
    </svg>
  )
}

interface Sortable {
  ref: (el: HTMLElement | null) => void
  style: CSSProperties
  handle: HTMLAttributes<HTMLElement>
  dragging: boolean
}

const lineId = (q: Pick<Queued, 'animeId' | 'epKey'>) => `q-${q.animeId}-${q.epKey}`


function inDroppedOrder(line: DownloadSections['line'], order: string[]): DownloadSections['line'] {
  const rank = new Map(order.map((id, i) => [id, i]))
  const at = (x: DownloadSections['line'][number], i: number) => (x.q && rank.get(lineId(x.q))) ?? order.length + i
  return line
    .map((x, i) => ({ x, r: at(x, i) }))
    .sort((a, b) => a.r - b.r)
    .map(({ x }) => x)
}

function LineSlot({ id, still = false, children }: { id: string; still?: boolean; children: (s: Sortable) => ReactNode }) {
  const { setNodeRef, attributes, listeners, transform, transition, isDragging } = useSortable({
    id,
    disabled: { draggable: still, droppable: still },
  })
  return children({
    ref: setNodeRef,
    style: { transform: CSS.Transform.toString(transform), transition, position: 'relative', zIndex: isDragging ? 10 : undefined },
    handle: { ...attributes, ...listeners },
    dragging: isDragging,
  })
}

function Handle({ sortable, position }: { sortable: Sortable; position?: number }) {
  return (
    <button
      type="button"
      {...sortable.handle}
      aria-label={`Drag to reorder${position ? `, ${ordinal(position)} in line` : ''}`}
      title="Drag to change its place in line"
      className="tap relative -mx-2 flex size-11 shrink-0 cursor-grab touch-none items-center justify-center self-center rounded-md text-base-500 transition-colors hover:text-base-200 active:cursor-grabbing"
    >
      <GripGlyph />
    </button>
  )
}

function PackEpisodes({ hash }: { hash: string }) {
  const qc = useQueryClient()
  const [open, setOpen] = useState(false)
  const files = useQuery({
    enabled: open,
    queryKey: ['download-files', hash],
    queryFn: () => api.get<{ items: DownloadFile[] }>(`/api/downloads/${hash}/files`),
  })
  const keep = useMutation({
    mutationFn: (f: DownloadFile) =>
      api.post(`/api/downloads/${hash}/files/${f.fileIndex}/${f.kept ? 'unkeep' : 'keep'}`),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ['download-files', hash] })
      refreshDownloads(qc)
    },
  })

  return (
    <div className="mt-2">
      <button
        onClick={() => setOpen((o) => !o)}
        aria-expanded={open}
        className="tap relative py-1 text-xs text-base-400 hover:text-base-200"
      >
        {open ? 'Hide episodes' : 'Keep episodes one by one…'}
      </button>
      {open && files.isPending && <Skeleton className="mt-1 h-16 w-full" />}
      {open && files.isError && (
        <p className="mt-1 flex flex-wrap items-center gap-2 text-xs text-red-300">
          {(files.error as Error).message}
          <Button size="sm" onClick={() => void files.refetch()}>
            Try again
          </Button>
        </p>
      )}
      {open && files.isSuccess && (
        <ul className="mt-1 grid gap-1 sm:grid-cols-2">
          {(files.data?.items ?? []).map((f) => (
            <li
              key={f.fileIndex}
              className="flex items-center justify-between rounded-md bg-base-800 px-2 py-1 text-xs"
            >
              <span className="text-base-300">
                Episode {f.epKey}
                {!f.complete && <span className="text-base-500"> · downloading</span>}
              </span>
              <button
                onClick={() => keep.mutate(f)}
                disabled={keep.isPending}
                aria-pressed={f.kept}
                aria-label={`Keep episode ${f.epKey}`}
                title={f.kept ? 'Kept. Click to stop keeping it.' : 'Keep: stays until you remove it.'}
                className={keepButton(f.kept)}
              >
                <KeepGlyph filled={f.kept} />
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}

const pcKey = (hash: string) => `pc:${hash}`
const episodesIn = (ds: Download[]) => ds.reduce((n, d) => n + Math.max(d.episodes.length, 1), 0)
const sizeOf = (ds: Download[]) => ds.reduce((n, d) => n + d.bytesOnDisk, 0)

interface CacheRoom extends DriveRoom {
  totalBytes?: number
}

function setKept(qc: ReturnType<typeof useQueryClient>, infoHash: string, kept: boolean, fileIndex?: number) {
  qc.setQueryData<{ items: (Download & { parts?: DownloadPart[] })[]; count: number }>(['downloads'], (old) =>
    old
      ? {
          ...old,
          items: old.items.map((d) => {
            if (d.infoHash !== infoHash) return d
            if (fileIndex == null) return { ...d, kept, parts: d.parts?.map((p) => ({ ...p, kept })) }
            const parts = d.parts?.map((p) => (p.fileIndex === fileIndex ? { ...p, kept } : p))
            return { ...d, parts, kept: !!parts?.some((p) => p.kept) }
          }),
        }
      : old,
  )
}

const sorted: {
  from?: [unknown, unknown, unknown]
  items: Download[]
  sections?: ReturnType<typeof sortDownloads>
} = { items: [] }

function useVisibleDownloads() {
  const downloads = useDownloads()
  const queue = useDownloadQueue()
  const hidden = useHiddenKeys()
  const from = sorted.from
  if (!sorted.sections || !from || from[0] !== downloads.data || from[1] !== queue.data || from[2] !== hidden) {
    sorted.items = (downloads.data?.items ?? []).filter((d) => !hidden.has(pcKey(d.infoHash)))
    sorted.sections = sortDownloads(sorted.items, queue.data?.items ?? [], hidden)
    sorted.from = [downloads.data, queue.data, hidden]
  }
  return { downloads, queue, items: sorted.items, sections: sorted.sections }
}

const removedWords = (ds: Download[]) =>
  ds.length === 1 ? `Removed ${downloadLabel(ds[0])}` : `Removed ${episodeCount(episodesIn(ds))}`

const removeOne = (d: EpisodeRow) =>
  api.del(d.part ? `/api/downloads/${d.infoHash}/files/${d.part.fileIndex}` : `/api/downloads/${d.infoHash}`)

function useRemoveLater() {
  const qc = useQueryClient()
  return (ds: EpisodeRow[]) => {
    let left = ds.filter((d) => !d.pinned)
    if (left.length === 0) {
      if (ds.length > 0) {
        toast(ds.length === 1 ? `Can't remove ${downloadLabel(ds[0])} while it plays` : "Can't remove these while they play", 'info')
      }
      return
    }
    const removal: Removal = {
      keys: left.map(rowKey),
      message: removedWords(left),
      failed: "Couldn't delete",
      run: async () => {
        try {
          const failures: { d: EpisodeRow; err: unknown }[] = []
          for (const d of left) {
            try {
              await removeOne(d)
            } catch (err) {
              if (!(err instanceof ApiError && err.status === 404)) failures.push({ d, err })
            }
          }
          if (failures.length === 0) return
          left = failures.map((f) => f.d)
          removal.keys = left.map(rowKey)
          removal.message = removedWords(left)
          throw failures[0].err
        } finally {
          await qc.invalidateQueries({ queryKey: ['downloads'] })
          refreshDownloads(qc)
        }
      },
    }
    removeWithUndo(removal)
  }
}

export function Downloads({ phone = false, offline = false }: { phone?: boolean; offline?: boolean }) {
  return offline ? <OfflineDownloads /> : <OnlineDownloads phone={phone} />
}

function OnlineDownloads({ phone }: { phone: boolean }) {
  const access = useAccess()
  const here = useSaved()
  const word = useDeviceWord()
  const navigate = useNavigate()
  const [params, setParams] = useSearchParams()
  const { sections } = useVisibleDownloads()
  const hidden = useHiddenKeys()
  const host = access.data?.host === true
  const asked = phone ? 'phone' : params.get('on')
  const chosen = asked === 'phone' || asked === 'pc' ? asked : null
  const phoneCount =
    here.saved.filter((e) => !hidden.has(`saved:${e.key}`)).length +
    here.jobs.filter((j) => !hidden.has(`saved:${savedKey(j.animeId, j.episode)}`)).length
  const [settled, setSettled] = useState<Side | null>(null)
  const ready = !!(access.data || access.isError) && (host || !!chosen || here.loaded)
  if (ready && !host && !chosen && settled === null) {
    setSettled(phoneCount > 0 ? 'phone' : (lastSide() ?? (cannotSave() ? 'pc' : 'phone')))
  }

  if (!access.data && !access.isError) return <Skeleton className="mx-auto h-64 w-full max-w-[1120px]" />
  if (!host && !chosen && !here.loaded) return <Skeleton className="mx-auto h-64 w-full max-w-[1120px]" />

  const side: Side = host
    ? 'pc'
    : (chosen ?? settled ?? (phoneCount > 0 ? 'phone' : (lastSide() ?? (cannotSave() ? 'pc' : 'phone'))))
  const choose = (next: Side) => {
    rememberSide(next)
    if (phone) navigate(next === 'pc' ? '/downloads?on=pc' : '/saved', { replace: true })
    else setParams({ on: next }, { replace: true })
  }

  return (
    <div className="mx-auto w-full max-w-[1120px] space-y-4">
      <PageHeader
        title="Downloads"
        meta={side === 'pc' ? <PcMeta /> : undefined}
        actions={side === 'pc' ? <PcActions /> : undefined}
      />
      {!host && (
        <SideSwitch
          side={side}
          onChange={choose}
          word={word}
          phoneCount={phoneCount}
          pcCount={episodesIn(sections.finished)}
        />
      )}
      {host && phone && (
        <p className="surface p-4 text-sm text-base-300">
          This is the PC Yoru runs on, so every download is here already. Saving is for phones and laptops, to watch
          away from it.
        </p>
      )}
      {side === 'pc' ? (
        <Columns
          list={<PcList host={host} />}
          top={<PcStorage host={host} />}
          rest={
            <>
              <PcSettings />
              <PcFreeUp />
            </>
          }
        />
      ) : (
        <Columns
          list={<DeviceList />}
          top={<DeviceStorage />}
          rest={
            <>
              <DeviceSettings />
              <DeviceFreeUp />
            </>
          }
        />
      )}
    </div>
  )
}

function SideSwitch({
  side,
  onChange,
  word,
  phoneCount,
  pcCount,
}: {
  side: Side
  onChange: (side: Side) => void
  word: 'phone' | 'device'
  phoneCount: number
  pcCount?: number
}) {
  return (
    <Segmented<Side>
      label="Downloads on"
      options={[
        { value: 'phone', label: word === 'phone' ? 'This phone' : 'This device', count: phoneCount },
        { value: 'pc', label: 'On the PC', count: pcCount },
      ]}
      value={side}
      onChange={onChange}
      full
      className="sm:w-[22.5rem]"
    />
  )
}

function Columns({ list, top, rest }: { list: ReactNode; top: ReactNode; rest: ReactNode }) {
  return (
    <div className="flex flex-col gap-4 lg:grid lg:grid-cols-[minmax(0,1fr)_20rem] lg:items-start lg:gap-8">
      <div className="order-2 min-w-0 lg:order-none">{list}</div>
      <div className="contents lg:sticky lg:top-22 lg:block lg:max-h-[calc(100dvh-6.5rem)] lg:space-y-4 lg:overflow-y-auto scrollbar-thin">
        <div className="order-1 empty:hidden lg:order-none">{top}</div>
        <div className="order-3 space-y-4 empty:hidden lg:order-none">{rest}</div>
      </div>
    </div>
  )
}

function useReachable() {
  const [back, setBack] = useState(false)
  const [checking, setChecking] = useState(false)
  const check = async () => {
    setChecking(true)
    const ok = await fetchAuthed('/api/access', { cache: 'no-store', signal: AbortSignal.timeout(4000) }).then(
      (r) => r.ok,
      () => false,
    )
    setChecking(false)
    setBack(ok)
    if (ok) void sendWatched()
  }
  useEffect(() => {
    if (back) return
    const first = window.setTimeout(() => void check(), 0)
    const id = window.setInterval(() => void check(), 15_000)
    return () => {
      window.clearTimeout(first)
      window.clearInterval(id)
    }
  }, [back])
  return { back, checking, check: () => void check() }
}

function OfflineDownloads() {
  const [side, setSide] = useState<Side>('phone')
  const here = useSaved()
  const watched = useWatched()
  const word = useDeviceWord()
  const reach = useReachable()
  const unsent = Object.values(watched).filter((w) => w.dirty).length

  return (
    <div className="mx-auto w-full max-w-[1120px] space-y-4 px-4 pt-[max(1.5rem,env(safe-area-inset-top))] pb-16 sm:px-6">
      <PageHeader title="Downloads" />
      <div
        role="status"
        className="surface flex min-h-10 flex-wrap items-center justify-between gap-x-3 gap-y-2 py-2 pr-2 pl-4"
      >
        <div className="min-w-0 text-sm">
          <p className="text-base-100">{reach.back ? 'Back online' : "Can't reach the PC. Saved episodes still play."}</p>
          {(reach.back || unsent > 0) && (
            <p className="text-[13px] text-base-400">
              {reach.back ? 'Everything else is back.' : 'What you watch is sent to Yoru once it answers.'}
            </p>
          )}
        </div>
        {reach.back ? (
          <Button variant="primary" onClick={() => window.location.assign('/')}>
            Open Yoru
          </Button>
        ) : (
          <Button onClick={reach.check} disabled={reach.checking}>
            {reach.checking ? 'Trying…' : 'Retry'}
          </Button>
        )}
      </div>
      <SideSwitch side={side} onChange={setSide} word={word} phoneCount={here.saved.length + here.jobs.length} />
      {side === 'pc' ? (
        <section className="surface flex flex-col items-center gap-4 px-6 py-8 text-center">
          <p className="max-w-sm text-[15px] text-balance text-base-300">
            The PC is off or out of reach. Its list comes back when it's on.
          </p>
          <Button onClick={reach.check} disabled={reach.checking}>
            {reach.checking ? 'Trying…' : 'Retry'}
          </Button>
        </section>
      ) : (
        <Columns
          list={<DeviceList offline />}
          top={<DeviceStorage />}
          rest={
            <>
              <DeviceSettings />
              <DeviceFreeUp />
            </>
          }
        />
      )}
    </div>
  )
}

function PcMeta() {
  const { sections: s } = useVisibleDownloads()
  const busy = s.active.length + s.searching.length
  const waiting = s.held.length + s.waitingQueue.length
  const words = [busy > 0 && `${busy} downloading`, waiting > 0 && `${waiting} waiting`, s.failed.length > 0 && `${s.failed.length} failed`]
    .filter(Boolean)
    .join(' · ')
  return words ? <span className="tabular-nums">{words}</span> : null
}

function PcActions() {
  const qc = useQueryClient()
  const { queue, sections: s } = useVisibleDownloads()
  const paused = queue.data?.paused ?? false
  const pauseAll = useMutation({
    mutationFn: (pause: boolean) => api.post(`/api/download/queue/${pause ? 'pause' : 'resume'}`),
    onSuccess: () => refreshDownloads(qc),
  })
  if (!paused && s.active.length + s.searching.length + s.held.length + s.waitingQueue.length === 0) return null
  return (
    <Button
      onClick={() => pauseAll.mutate(!paused)}
      disabled={pauseAll.isPending}
      title={
        paused
          ? 'Start downloading again'
          : 'Stop every download. Pausing a single one lets the next in line start.'
      }
    >
      {paused ? 'Resume downloads' : 'Pause all'}
    </Button>
  )
}

function tidyRule(mode: string) {
  if (mode === 'now') return 'Deleted right after watching'
  if (mode === 'keep2') return 'Deleted once two more are watched, or when space runs low'
  return 'Cleared when space runs low'
}

function PcList({ host }: { host: boolean }) {
  const qc = useQueryClient()
  const navigate = useNavigate()
  const word = useDeviceWord()
  const [openShows, setOpenShows] = useState<ReadonlySet<string>>(new Set())
  const toggleShow = (key: string) =>
    setOpenShows((open) => {
      const next = new Set(open)
      if (!next.delete(key)) next.add(key)
      return next
    })
  const [folded, setFolded] = useState<ReadonlySet<string>>(new Set())
  const [sort, setSort] = useSort()
  const [selecting, setSelecting] = useState(false)
  const [picked, setPicked] = useState<ReadonlySet<string>>(new Set())
  const [confirmPicked, setConfirmPicked] = useState(false)

  const { downloads, queue, items: visible, sections } = useVisibleDownloads()
  const { data, isPending, isError, error, refetch } = downloads
  const access = useAccess()
  const here = useSaved()
  const elsewhere = !!access.data && !access.data.host
  const onDevice = new Set(here.saved.map((e) => e.key))
  const savingHere = new Set(here.jobs.map((j) => savedKey(j.animeId, j.episode)))
  const holds = useReleaseHolds()
  const facts = useDownloadEpisodes(
    [
      ...new Set([
        ...[...sections.active, ...sections.held, ...sections.ahead, ...sections.finished].flatMap((d) => d.episodes.map((e) => `${d.animeId}-${e}`)),
        ...(queue.data?.items ?? []).map((q) => `${q.animeId}-${q.epKey}`),
        ...(holds.data?.items ?? []).map((h) => `${h.animeId}-${h.episode}`),
      ]),
    ]
      .sort()
      .join(),
  )
  const isRevealed = useRevealed()
  const better = useBetterCopies()
  const removeLater = useRemoveLater()
  const takeNow = useMutation({
    mutationFn: (h: ReleaseHold) => api.post(`/api/releases/waiting/${h.animeId}/${h.episode}`),
    onSettled: () => {
      void qc.invalidateQueries({ queryKey: ['release-holds'] })
      refreshDownloads(qc)
    },
  })
  const prefs = usePrefs()
  const setPref = useSetPref()
  const atOnce = Math.max(1, Number(prefs.data?.effective['downloads.parallel'] ?? '1') || 1)
  const mode = prefs.data?.effective['cache.autodelete'] ?? 'off'
  const keptGo = mode !== 'off' && prefs.data?.effective['cache.autodelete_downloads'] === 'true'

  const done = () => refreshDownloads(qc)

  const waitingKeys = new Set(
    (queue.data?.items ?? [])
      .filter((q) => q.state === 'pending')
      .map((q) => `${q.animeId}-${q.epKey}`),
  )

  const dequeue = useMutation({
    mutationFn: (q: Queued) =>
      api.del(`/api/download/all/${q.animeId}?episode=${encodeURIComponent(q.epKey)}`),
    onSuccess: (_, q) => {
      done()
      if (q.torrent) return
      toast(`Removed ${q.title ?? 'it'} episode ${q.episode} from the queue`, 'info', {
        label: 'Undo',
        run: () => requeue.mutate(q),
      })
    },
  })

  const [picking, setPicking] = useState<{ animeId: number; episode: number; current?: string } | null>(null)
  const changeRelease = useMutation({
    mutationFn: (pick: { animeId: number; episode: number; infoHash: string; title: string }) =>
      api.post('/api/download/release', pick),
    onSuccess: done,
  })

  const requeue = useMutation({
    mutationFn: (q: Queued) =>
      api.post('/api/download', { animeId: q.animeId, episode: q.episode }),
    onSuccess: done,
  })

  const now = useMutation({
    mutationFn: (q: Pick<Queued, 'animeId' | 'epKey'>) =>
      api.post('/api/download/queue/now', { animeId: q.animeId, epKey: q.epKey }),
    onSuccess: done,
  })
  const [dropped, setDropped] = useState<string[] | null>(null)
  const drops = useRef(0)
  const arrange = useMutation({
    mutationFn: (v: { animeId: number; epKey: string; action: string; target?: { animeId: number; epKey: string }; drop?: number }) =>
      api.post('/api/download/queue/arrange', { animeId: v.animeId, epKey: v.epKey, action: v.action, target: v.target }),
    onSettled: async (_data, _err, v) => {
      refreshDownloads(qc)
      await Promise.all(
        ['downloads', 'download-queue'].map((key) => qc.refetchQueries({ queryKey: [key] }, { cancelRefetch: false })),
      )
      if (v.drop != null && v.drop === drops.current) setDropped(null)
    },
  })
  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 4 } }),
    useSensor(KeyboardSensor, { coordinateGetter: sortableKeyboardCoordinates }),
  )

  const queuePaused = queue.data?.paused ?? false
  const pauseAll = useMutation({
    mutationFn: (paused: boolean) => api.post(`/api/download/queue/${paused ? 'pause' : 'resume'}`),
    onSuccess: done,
  })
  const proceed = useMutation({
    mutationFn: () => api.post('/api/download/queue/proceed'),
    onSuccess: done,
  })

  const remove = useMutation({
    meta: { inline: true },
    mutationFn: async (rows: EpisodeRow[]) => {
      const failed: { row: EpisodeRow; err: unknown }[] = []
      for (const row of rows) {
        try {
          await removeOne(row)
        } catch (err) {
          if (!(err instanceof ApiError && err.status === 404)) failed.push({ row, err })
        }
      }
      if (failed.length === 0) return
      const first = failed[0].err
      throw Object.assign(new Error(first instanceof Error ? first.message : String(first)), {
        rows: failed.map((f) => f.row),
      })
    },
    onError: (err, rows) => {
      const left = (err as { rows?: EpisodeRow[] }).rows ?? rows
      toast(`Couldn't delete: ${(err as Error).message}`, 'error', {
        label: 'Try again',
        run: () => remove.mutate(left),
      })
    },
    onSettled: () => {
      setConfirmRemove(null)
      done()
    },
  })
  const [confirmRemove, setConfirmRemove] = useState<string | null>(null)

  const pauseResume = useMutation({
    mutationFn: async ({ d, paused }: { d: EpisodeRow; paused: boolean }) => {
      const verb = paused ? 'pause' : 'resume'
      if (!d.part || !d.whole) return api.post(`/api/downloads/${d.infoHash}/${verb}`)
      await api.post(`/api/downloads/${d.infoHash}/files/${d.part.fileIndex}/${verb}`)
      if (!paused && d.whole.paused) {
        const parts = (d.whole as Download & { parts?: DownloadPart[] }).parts ?? []
        for (const p of parts) {
          if (p.fileIndex !== d.part.fileIndex && !p.complete && !p.paused) {
            await api.post(`/api/downloads/${d.infoHash}/files/${p.fileIndex}/pause`)
          }
        }
        await api.post(`/api/downloads/${d.infoHash}/resume`)
      }
    },
    onSettled: done,
  })
  const keep = useMutation({
    meta: { inline: true },
    mutationFn: (ds: EpisodeRow[]) =>
      Promise.all(
        ds.map((d) =>
          api.post<{ infoHash: string; kept: boolean; fileIndex?: number }>(
            d.part
              ? `/api/downloads/${d.infoHash}/files/${d.part.fileIndex}/${d.kept ? 'unkeep' : 'keep'}`
              : `/api/downloads/${d.infoHash}/${d.kept ? 'unkeep' : 'keep'}`,
          ),
        ),
      ),
    onMutate: async (ds: EpisodeRow[]) => {
      await qc.cancelQueries({ queryKey: ['downloads'] })
      for (const d of ds) setKept(qc, d.infoHash, !d.kept, d.part?.fileIndex)
    },
    onError: (err, ds) => {
      for (const d of ds) setKept(qc, d.infoHash, d.kept, d.part?.fileIndex)
      toast(`Couldn't change what is kept: ${(err as Error).message}`, 'error', {
        label: 'Try again',
        run: () => keep.mutate(ds),
      })
    },
    onSuccess: (res) => res.forEach((r) => setKept(qc, r.infoHash, r.kept, r.fileIndex)),
    onSettled: done,
  })
  const keepNow = (ds: EpisodeRow[]) => {
    if (ds.length === 0) return
    const one = ds.length === 1 ? ds[0] : null
    const what = one ? downloadLabel(one) : episodeCount(episodesIn(ds))
    const said = () => {
      if (ds.some((d) => d.kept)) {
        toast(`Stopped keeping ${what}. Auto tidy can delete ${one ? 'it' : 'them'} once watched.`, 'info', {
          label: 'Undo',
          run: () => keep.mutate(ds.map((d) => ({ ...d, kept: false }))),
        })
        return
      }
      toast(
        one ? `Kept ${what}. It stays until you remove it.` : `Kept ${what}. They stay until you remove them.`,
        'info',
        { label: 'Undo', run: () => keep.mutate(ds.map((d) => ({ ...d, kept: true }))) },
      )
    }
    keep.mutate(ds, { onSuccess: said })
  }

  if (isError && !data) return <ErrorState error={error} retry={() => refetch()} />

  const queued = queue.data?.items ?? []
  const holdItems = holds.data?.items ?? []
  const offers = better.data?.items ?? []

  const { active, ahead, finished, searching, failed } = sections
  const line = dropped ? inDroppedOrder(sections.line, dropped) : sections.line
  const waiting = line.length
  const lineIds = line.flatMap((x) => (x.q ? [lineId(x.q)] : []))
  const waitingRows = inRuns(
    line.map((x, i): LineRow => (x.d ? { d: x.d, entry: x.q, position: i + 1 } : { q: x.q, position: i + 1 })),
    'waiting',
  )
  const failedRows = inRuns(
    failed.map((q) => ({ q })),
    'failed',
  )
  const isFolded = (r: Run) => r.rows.every((x) => folded.has(foldKey(r.section, x)))
  const toggleRun = (r: Run) => {
    const shut = isFolded(r)
    const here = [...waitingRows, ...failedRows].flatMap((x) => ('run' in x ? x.rows.map((y) => foldKey(x.section, y)) : []))
    const next = new Set(here.filter((key) => folded.has(key)))
    for (const x of r.rows) {
      if (shut) next.delete(foldKey(r.section, x))
      else next.add(foldKey(r.section, x))
    }
    setFolded(next)
  }
  const dropRuns = new Map<string, string[]>()
  const dropIds = waitingRows.flatMap((r) => {
    const ids = rowLineIds('run' in r ? r.rows : [r])
    if (!('run' in r) || !isFolded(r) || ids.length === 0) return ids
    dropRuns.set(r.run, ids)
    return [r.run]
  })
  const onDragEnd = ({ active: dragged, over }: DragEndEvent) => {
    if (!over || dragged.id === over.id) return
    const fromAt = lineIds.indexOf(String(dragged.id))
    const onto = dropRuns.get(String(over.id)) ?? [String(over.id)]
    const after = lineIds.indexOf(onto[0]) > fromAt
    const target = after ? onto[onto.length - 1] : onto[0]
    const toAt = lineIds.indexOf(target)
    const from = line.find((x) => x.q && lineId(x.q) === dragged.id)?.q
    const to = line.find((x) => x.q && lineId(x.q) === target)?.q
    if (!from || !to) return
    const drop = ++drops.current
    setDropped(arrayMove(lineIds, fromAt, toAt))
    arrange.mutate({
      animeId: from.animeId,
      epKey: from.epKey,
      action: after ? 'after' : 'before',
      target: { animeId: to.animeId, epKey: to.epKey },
      drop,
    })
  }
  const kept = finished.filter((d) => d.kept)
  const passing = finished.filter((d) => !d.kept)
  const order = new Map(visible.map((d, i) => [d.infoHash, i]))
  const shelf = (list: EpisodeRow[], section: string): Row[] =>
    sortShelf(byShow(list), sort, (x) => {
      const ds = 'items' in x ? x.items : [x]
      return {
        recent: -Math.min(...ds.map((d) => order.get(d.infoHash) ?? 0)),
        size: sizeOf(ds),
        name: (('items' in x ? x.title : x.title) ?? ('items' in x ? '' : x.name)).toLowerCase(),
      }
    }).map((x) => ('items' in x ? { show: x, section } : { d: x }))

  const running = active.filter((d) => d.queued?.state === 'active').length + searching.length
  const busy = active.length + searching.length > 0
  const rows: Row[] = [
    ...(busy
      ? [{ group: 'Downloading', meta: running > atOnce ? `plus ${running - atOnce} alongside` : undefined, pace: true as const }]
      : []),
    ...searching.map((q) => ({ q })),
    ...active.map((d) => ({ d })),
    ...(waiting > 0 ? [{ group: 'Waiting', meta: String(waiting), ...(!busy && { pace: true as const }) }] : []),
    ...waitingRows,
    ...(holdItems.length > 0 ? [{ group: 'Held for a better release', meta: String(holdItems.length) }] : []),
    ...holdItems.map((hold) => ({ hold })),
    ...(ahead.length > 0
      ? [{ group: 'Loaded ahead', meta: String(ahead.length), note: 'Next episodes with their start loaded, so they play at once.' }]
      : []),
    ...ahead.map((d) => ({ d })),
    ...(failed.length > 0 ? [{ group: 'Failed' }] : []),
    ...failedRows,
    ...(offers.length > 0 ? [{ group: 'Better copies', meta: "SeaDex's best for what you kept" }] : []),
    ...offers.map((offer) => ({ offer })),
    ...(finished.length > 0 ? [{ tools: true as const }] : []),
    ...(kept.length > 0
      ? [
          {
            group: 'Kept',
            meta: `${episodeCount(episodesIn(kept))} · ${bytes(sizeOf(kept))}`,
            note: keptGo ? 'Kept episodes are deleted too, once watched.' : 'They stay until you remove them.',
            change: keptGo ? '/settings?tab=Storage' : undefined,
          },
        ]
      : []),
    ...shelf(kept, 'kept'),
    ...(passing.length > 0
      ? [
          {
            group: 'Not kept',
            meta: `${episodeCount(episodesIn(passing))} · ${bytes(sizeOf(passing))}`,
            note: tidyRule(mode),
          },
        ]
      : []),
    ...shelf(passing, 'passing'),
  ]

  const choosable = finished.filter((d) => !d.pinned)
  const chosen = choosable.filter((d) => picked.has(d.key))
  const toggle = (ds: EpisodeRow[], on: boolean) =>
    setPicked((was) => {
      const next = new Set(was)
      for (const d of ds) {
        if (on) next.add(d.key)
        else next.delete(d.key)
      }
      return next
    })
  const stopSelecting = () => {
    setSelecting(false)
    setPicked(new Set())
    setConfirmPicked(false)
  }
  const removeChosen = () => {
    const shows = byShow(finished).filter((x): x is Show => 'items' in x)
    const wholeShow = shows.some(
      (s) => s.items.some((d) => picked.has(d.key)) && s.items.every((d) => d.pinned || picked.has(d.key)),
    )
    if (!confirmPicked && (episodesIn(chosen) > 5 || wholeShow)) return setConfirmPicked(true)
    removeLater(chosen)
    stopSelecting()
  }

  const actions: RowActions = {
    host,
    word,
    arrange: (animeId, epKey, action) =>
      action === 'now' ? now.mutate({ animeId, epKey }) : arrange.mutate({ animeId, epKey, action }),
    lineLength: line.reduce((n, x, i) => (x.q || x.d?.queued ? i + 1 : n), 0),
    look: (animeId, epKey) => {
      if (!animeId || !epKey) return undefined
      const show = facts.data?.shows[animeId]
      const e = show?.episodes[epKey]
      const number = e?.number ?? Number(epKey)
      const title = e?.titleEn || e?.titleJa
      const spoiler = !!e?.spoiler && !!(title || e.still)
      const hidden = spoiler && !isRevealed(animeId, number)
      return {
        number,
        loading: facts.isPending || (facts.isPlaceholderData && !show),
        stills: !!show?.stills,
        still: e?.still,
        title: hidden ? undefined : title,
        hidden,
        spoiler,
        watched: !!e?.watched,
        percent: e?.position && e.duration && !e.watched ? (e.position / e.duration) * 100 : 0,
      }
    },
    selecting: selecting ? { picked, toggle } : undefined,
    queueHeld: (d) => d.episodes.length > 0 && d.episodes.every((e) => waitingKeys.has(`${d.animeId}-${e}`)),
    changeRelease: (animeId, episode, current) => setPicking({ animeId, episode, current }),
    chosenFor: (d) =>
      queued.find(
        (q) =>
          q.animeId === d.animeId &&
          d.episodes.includes(q.epKey) &&
          !!q.release &&
          q.infoHash?.toLowerCase() !== d.infoHash.toLowerCase(),
      ),
    confirming: confirmRemove,
    confirm: setConfirmRemove,
    removing: remove.isPending,
    toggling: (d) => pauseResume.isPending && pauseResume.variables?.d.key === d.key,
    keep: keepNow,
    remove: (rows) => remove.mutate(rows),
    removeLater,
    pauseResume: (d, paused = !d.paused) => pauseResume.mutate({ d, paused }),
    toDevice: elsewhere
      ? {
          state: (d) => {
            const keys = d.episodes.map((e) => savedKey(d.animeId ?? 0, Number(e)))
            if (keys.every((k) => onDevice.has(k))) return 'saved'
            return keys.some((k) => savingHere.has(k)) ? 'saving' : 'none'
          },
          save: (ds) => {
            if (cannotSave()) navigate('/saved')
            else
              saveEpisodes(
                ds.flatMap((d) => d.episodes.map((e) => ({ animeId: d.animeId!, episode: Number(e) }))).filter((e) => e.episode > 0),
              )
          },
        }
      : undefined,
  }
  const notice = cx(card, 'flex items-center justify-between gap-3 px-4 py-3 text-sm text-base-200')

  const episodeRow = (r: LineRow, nested = false) => {
    if ('d' in r) {
      const { d, entry, position } = r
      const row = (sortable?: Sortable) => (
        <DownloadRow d={d} position={position} actions={actions} nested={nested} sortable={sortable} />
      )
      return entry ? (
        <LineSlot key={d.key} id={lineId(entry)}>
          {row}
        </LineSlot>
      ) : (
        <Fragment key={d.key}>{row()}</Fragment>
      )
    }
    const { q, position } = r
    const row = (sortable?: Sortable) => (
      <QueueRow
        q={q}
        position={position}
        actions={actions}
        nested={nested}
        onNow={() => now.mutate(q)}
        onRetry={() => requeue.mutate(q)}
        onRemove={() => dequeue.mutate(q)}
        onChangeRelease={() => actions.changeRelease(q.animeId, q.episode, q.infoHash)}
        sortable={sortable}
      />
    )
    return position != null && lineIds.includes(lineId(q)) ? (
      <LineSlot key={lineId(q)} id={lineId(q)}>
        {row}
      </LineSlot>
    ) : (
      <Fragment key={lineId(q)}>{row()}</Fragment>
    )
  }

  return (
    <div className="space-y-4">
      {isError && data && <RefreshFailed retry={() => refetch()} />}

      {!queuePaused && queue.data?.short && (
        <p role="status" className={notice}>
          {`Downloads wait for room: ${host ? queue.data.short.drive : 'the PC'} has ${bytes(queue.data.short.freeBytes)} free, and they need ${bytes(queue.data.short.needBytes)}. They carry on once there's space.`}
          <Link to="/downloads?on=pc&free=1" className="tap relative shrink-0 text-[13px] font-medium text-accent-300 hover:underline">
            Free space
          </Link>
        </p>
      )}
      {queuePaused && (
        <p role="status" className={notice}>
          Downloads are paused. Nothing starts until you resume.
          <Button size="sm" variant="primary" onClick={() => pauseAll.mutate(false)} disabled={pauseAll.isPending}>
            Resume
          </Button>
        </p>
      )}
      {!queuePaused && queue.data?.watching && sections.waitingQueue.length > 0 && (
        <p role="status" className={notice}>
          Waiting until the episode you're watching has downloaded, so it gets the whole connection.
          <span className="flex shrink-0 items-center gap-1">
            <LinkButton to={`/settings?q=${encodeURIComponent('download queue')}`} size="sm" variant="ghost">
              Change
            </LinkButton>
            <Button size="sm" variant="primary" onClick={() => proceed.mutate()} disabled={proceed.isPending}>
              Download anyway
            </Button>
          </span>
        </p>
      )}

      {isPending ? (
        <Skeleton className="h-64 w-full" />
      ) : rows.length === 0 ? (
        <Empty
          card
          icon={<DownloadIcon />}
          title="Nothing downloaded"
          hint={
            keptGo
              ? 'Episodes you watch stay here for a while. Downloads are deleted once watched too.'
              : 'Episodes you watch stay here for a while. Episodes you download stay until you remove them.'
          }
          action={
            <>
              <LinkButton to="/schedule?view=out" variant="primary">
                Find something to watch
              </LinkButton>
              <LinkButton to="/library">Open Library</LinkButton>
            </>
          }
        />
      ) : (
        <DndContext
          sensors={sensors}
          collisionDetection={closestCenter}
          onDragEnd={onDragEnd}
          accessibility={{ container: document.body }}
        >
        <SortableContext items={dropIds} strategy={verticalListSortingStrategy}>
        <ul className="space-y-2">
          {rows.map((r) => {
            if ('tools' in r)
              return (
                <li key="tools" className="pt-3 first:pt-0">
                  <ShelfTools
                    sort={sort}
                    onSort={setSort}
                    selecting={selecting}
                    onSelecting={(on) => (on ? setSelecting(true) : stopSelecting())}
                  />
                </li>
              )
            if ('group' in r)
              return (
                <Group
                  key={r.group}
                  label={r.group}
                  meta={r.meta}
                  note={r.note}
                  change={r.change}
                  control={
                    r.pace && (
                      <ValueMenu
                        aria-label="Downloads at once"
                        value={String(atOnce)}
                        onChange={(v) => setPref.mutate({ key: 'downloads.parallel', value: v })}
                        options={PACES}
                      />
                    )
                  }
                />
              )
            if ('offer' in r)
              return (
                <li key={`offer-${r.offer.animeId}`} className={cx(card, 'flex items-center gap-3 p-3')}>
                  <Poster src={r.offer.cover} />
                  <BetterCopyOffer offer={r.offer} className="min-w-0 flex-1" />
                </li>
              )
            if ('hold' in r)
              return (
                <HoldRow
                  key={`hold-${r.hold.animeId}-${r.hold.episode}`}
                  hold={r.hold}
                  actions={actions}
                  pending={takeNow.isPending && takeNow.variables?.animeId === r.hold.animeId && takeNow.variables?.episode === r.hold.episode}
                  onNow={() => takeNow.mutate(r.hold)}
                />
              )
            if ('run' in r) {
              const open = !isFolded(r)
              return (
                <LineSlot key={r.run} id={r.run} still={open || !dropRuns.has(r.run)}>
                  {(sortable) => (
                    <RunCard run={r} open={open} onToggle={() => toggleRun(r)} sortable={sortable}>
                      {r.rows.map((x) => episodeRow(x, true))}
                    </RunCard>
                  )}
                </LineSlot>
              )
            }
            if ('show' in r) {
              const key = `${r.section}-${r.show.animeId}`
              return (
                <ShowRows
                  key={key}
                  show={r.show}
                  confirmKey={`show-${key}`}
                  open={openShows.has(key)}
                  onToggle={() => toggleShow(key)}
                  actions={actions}
                />
              )
            }
            return episodeRow(r)
          })}
        </ul>
        </SortableContext>
        </DndContext>
      )}

      {selecting && (
        <SelectBar
          count={episodesIn(chosen)}
          size={sizeOf(chosen)}
          confirming={confirmPicked}
          onRemove={removeChosen}
          onConfirm={() => {
            removeLater(chosen)
            stopSelecting()
          }}
          onKeep={() => setConfirmPicked(false)}
          onCancel={stopSelecting}
        />
      )}

      {picking && (
        <ReleasePicker
          animeId={picking.animeId}
          episode={picking.episode}
          current={picking.current}
          purpose="download"
          onClose={() => setPicking(null)}
          onPick={(infoHash, title) => {
            changeRelease.mutate({ animeId: picking.animeId, episode: picking.episode, infoHash, title })
            setPicking(null)
          }}
        />
      )}
    </div>
  )
}

type LineRow = { d: EpisodeRow; entry?: Queued; position?: number } | { q: Queued; position?: number }

type Row =
  | { tools: true }
  | { group: string; meta?: string; note?: string; change?: string; pace?: true }
  | LineRow
  | Run
  | { show: Show; section: string }
  | { hold: ReleaseHold }
  | { offer: BetterCopy }

interface Run {
  run: string
  section: 'waiting' | 'failed'
  animeId: number
  title?: string
  cover?: string | null
  rows: LineRow[]
}

const rowShow = (r: LineRow) => ('d' in r ? r.d : r.q)

const rowLineIds = (rows: LineRow[]) =>
  rows.flatMap((r) => {
    const q = 'q' in r ? r.q : r.entry
    return q ? [lineId(q)] : []
  })

const foldKey = (section: Run['section'], r: LineRow) =>
  'q' in r ? `${section}:${r.q.animeId}-${r.q.epKey}` : `${section}:${r.d.animeId}-${r.d.episodes[0] ?? r.d.key}`

function inRuns(rows: LineRow[], section: Run['section']): (LineRow | Run)[] {
  const runs: LineRow[][] = []
  for (const r of rows) {
    const last = runs.at(-1)
    const id = rowShow(r).animeId
    if (last && id && rowShow(last[0]).animeId === id) last.push(r)
    else runs.push([r])
  }
  const seen = new Map<number, number>()
  return runs.flatMap((run): (LineRow | Run)[] => {
    const { animeId, title, cover } = rowShow(run[0])
    if (!animeId || run.length < 2) return run
    const nth = (seen.get(animeId) ?? 0) + 1
    seen.set(animeId, nth)
    return [{ run: `${section}-${animeId}-${nth}`, section, animeId, title, cover, rows: run }]
  })
}

function RunCard({
  run: { section, animeId, title, cover, rows },
  open,
  onToggle,
  sortable,
  children,
}: {
  run: Run
  open: boolean
  onToggle: () => void
  sortable?: Sortable
  children: ReactNode
}) {
  const name = title ?? `Anime ${animeId}`
  const from = rows[0].position
  const to = rows[rows.length - 1].position
  const place = !open && from != null && to != null ? ` · ${from} to ${to} in line` : ''
  return (
    <li ref={sortable?.ref} style={sortable?.style} className={card}>
      <div className="flex items-center gap-3 p-3">
        <Link to={`/anime/${animeId}`} aria-label={name} className="shrink-0">
          <Poster src={cover} />
        </Link>
        <button type="button" onClick={onToggle} aria-expanded={open} className="min-w-0 flex-1 text-left">
          <span className="line-clamp-6 font-semibold text-base-100 max-sm:text-sm sm:line-clamp-3">{name}</span>
          <span className="mt-0.5 block text-sm text-base-400 tabular-nums">
            {episodeCount(rows.length)}
            {place}
          </span>
        </button>
        <button
          type="button"
          onClick={onToggle}
          aria-expanded={open}
          aria-label={`${open ? 'Hide' : 'Show'} ${section} episodes of ${name}`}
          className={iconButton}
        >
          <ChevronGlyph open={open} />
        </button>
      </div>
      {open && <ul aria-label={name}>{children}</ul>}
    </li>
  )
}

function ShowName({ animeId, children }: { animeId?: number; children: ReactNode }) {
  const look = 'line-clamp-6 text-sm font-semibold text-base-100 sm:line-clamp-3'
  return animeId ? (
    <Link to={`/anime/${animeId}`} className={cx(look, 'hover:underline')}>
      {children}
    </Link>
  ) : (
    <p className={look}>{children}</p>
  )
}

function EpisodeName({ label, animeId, look }: { label: string; animeId?: number; look?: EpisodeLook }) {
  return (
    <p className={cx('text-sm text-base-100', !look?.hidden && 'line-clamp-2')}>
      {look?.title || look?.hidden ? <span className="font-medium">{label}</span> : label}
      {look?.title && <span className="text-base-300"> · {look.title}</span>}
      {look?.hidden && animeId && (
        <>
          <span className="text-base-400"> · </span>
          <button
            type="button"
            onClick={() => reveal(animeId, look.number)}
            title="Show the title and picture"
            className="tap relative text-base-400 underline decoration-dotted underline-offset-2 hover:text-base-100"
          >
            Title hidden
          </button>
        </>
      )}
    </p>
  )
}

function RowArt({
  animeId,
  epKey,
  look,
  cover,
  nested = false,
  big = false,
  play,
  name,
}: {
  animeId?: number
  epKey?: string
  look?: EpisodeLook
  cover?: string | null
  nested?: boolean
  big?: boolean
  play?: string
  name: string
}) {
  if (!animeId || !epKey || !look) return <Poster src={cover} />
  const art = <EpisodeArt number={epKey} look={look} cover={cover} nested={nested} big={big} playable={!!play} />
  if (play)
    return (
      <Link
        to={play}
        aria-label={`Play ${name}`}
        className="shrink-0 rounded-poster outline-none focus-visible:ring-2 focus-visible:ring-accent-400"
      >
        {art}
      </Link>
    )
  if (look.hidden && look.still)
    return (
      <button
        type="button"
        onClick={() => reveal(animeId, look.number)}
        aria-label={`Show the title and picture of ${name}`}
        title="Show the title and picture"
        className="shrink-0 rounded-poster outline-none focus-visible:ring-2 focus-visible:ring-accent-400"
      >
        {art}
      </button>
    )
  return art
}

function spoilerItem(animeId: number | undefined, look: EpisodeLook | undefined): MoreItem | null {
  if (!animeId || !look?.spoiler) return null
  return look.hidden
    ? { label: 'Show title and picture', run: () => reveal(animeId, look.number) }
    : { label: 'Hide title and picture', run: () => conceal(animeId, look.number) }
}

function HoldRow({
  hold,
  actions,
  pending,
  onNow,
}: {
  hold: ReleaseHold
  actions: RowActions
  pending: boolean
  onNow: () => void
}) {
  const now = useNow()
  const look = actions.look(hold.animeId, String(hold.episode))
  const title = hold.title || `Anime ${hold.animeId}`
  return (
    <li className={cx(card, 'p-3')}>
      <div className="flex items-center gap-3 max-sm:flex-wrap">
        <RowArt
          animeId={hold.animeId}
          epKey={String(hold.episode)}
          look={look}
          cover={hold.cover}
          name={`${title} episode ${hold.episode}`}
        />
        <div className="min-w-0 flex-1">
          <ShowName animeId={hold.animeId}>{title}</ShowName>
          <EpisodeName label={`Episode ${hold.episode}`} animeId={hold.animeId} look={look} />
          <p className="text-[13px] text-base-400">
            Waiting for {hold.wants} · takes the best there is{' '}
            {hold.until * 1000 > now ? relativeTime(hold.until) : 'at the next check'}
          </p>
        </div>
        <div className={rail}>
          <button
            onClick={onNow}
            disabled={pending}
            aria-label={`Download episode ${hold.episode} now`}
            title="Download now: take the best release there is"
            className={iconButton}
          >
            <FrontGlyph />
          </button>
        </div>
      </div>
    </li>
  )
}

interface Show {
  animeId: number
  title?: string
  cover?: string
  items: EpisodeRow[]
}

function byShow(finished: EpisodeRow[]): (EpisodeRow | Show)[] {
  const shows = new Map<number, EpisodeRow[]>()
  for (const d of finished) {
    if (d.animeId) shows.set(d.animeId, [...(shows.get(d.animeId) ?? []), d])
  }
  const placed = new Set<number>()
  return finished.flatMap((d): (EpisodeRow | Show)[] => {
    const items = d.animeId ? shows.get(d.animeId)! : [d]
    if (!d.animeId || items.length < 2) return [d]
    if (placed.has(d.animeId)) return []
    placed.add(d.animeId)
    const first = (x: EpisodeRow) => Number(x.episodes[0]) || 0
    return [{ animeId: d.animeId, title: d.title, cover: d.cover, items: items.toSorted((a, b) => first(a) - first(b)) }]
  })
}

interface RowActions {
  host: boolean
  word: 'phone' | 'device'
  selecting?: { picked: ReadonlySet<string>; toggle: (ds: EpisodeRow[], on: boolean) => void }
  queueHeld: (d: Download) => boolean
  changeRelease: (animeId: number, episode: number, current?: string) => void
  chosenFor: (d: Download) => Queued | undefined
  confirming: string | null
  confirm: (key: string | null) => void
  removing: boolean
  toggling: (d: EpisodeRow) => boolean
  keep: (ds: EpisodeRow[]) => void
  remove: (rows: EpisodeRow[]) => void
  removeLater: (ds: EpisodeRow[]) => void
  pauseResume: (d: EpisodeRow, paused?: boolean) => void
  arrange: (animeId: number, epKey: string, action: 'now' | 'up' | 'down' | 'bottom' | 'pause' | 'resume') => void
  lineLength: number
  look: (animeId: number | undefined, epKey: string | undefined) => EpisodeLook | undefined
  toDevice?: { state: (d: Download) => 'none' | 'saving' | 'saved'; save: (ds: Download[]) => void }
}

function lineItems(animeId: number, epKey: string, position: number | undefined, actions: RowActions, withNow = false): MoreItem[] {
  if (position == null) return []
  const last = position >= actions.lineLength
  return [
    ...(withNow ? [{ label: 'Download now', divider: true, run: () => actions.arrange(animeId, epKey, 'now') }] : []),
    { label: 'Move up', disabled: position <= 1, divider: !withNow, run: () => actions.arrange(animeId, epKey, 'up') },
    { label: 'Move down', disabled: last, run: () => actions.arrange(animeId, epKey, 'down') },
    { label: 'Move to bottom', disabled: last, run: () => actions.arrange(animeId, epKey, 'bottom') },
  ]
}

function ConfirmDelete({ label, actions, onDelete }: { label: string; actions: RowActions; onDelete: () => void }) {
  return (
    <span className="flex flex-wrap items-center justify-end gap-1">
      <ConfirmInline
        label={label}
        onConfirm={onDelete}
        onCancel={() => actions.confirm(null)}
        pending={actions.removing}
        size="sm"
      />
    </span>
  )
}

const keepButton = (kept: boolean) =>
  cx(iconButton, kept && 'bg-accent-500/15 text-accent-300 hover:bg-accent-500/25 hover:text-accent-200')

const deleteButton =
  'tap relative grid size-7 place-items-center rounded-md text-base-500 transition-colors hover:bg-base-800 hover:text-red-300 pointer-coarse:size-11'

const rail = 'flex shrink-0 items-center gap-1.5 max-sm:w-full max-sm:justify-end'

const inlineRail = 'flex shrink-0 items-center gap-1.5 self-center'

const card = 'surface'

const menuClass = iconButton

function deviceItem(ds: Download[], actions: RowActions): MoreItem | null {
  const to = actions.toDevice
  const ready = ds.filter((d) => d.percent >= 100 && !!d.animeId && d.episodes.some((e) => Number(e) > 0))
  if (!to || ready.length === 0) return null
  const states = ready.map((d) => to.state(d))
  if (states.every((s) => s === 'saved')) return { label: `On this ${actions.word}`, to: '/saved' }
  if (states.some((s) => s === 'saving')) return { label: `Saving to this ${actions.word}`, to: '/saved' }
  const all = episodesIn(ready) > 1 ? ` all ${episodesIn(ready)}` : ''
  return { label: `Save${all} to this ${actions.word}`, run: () => to.save(ready.filter((d) => to.state(d) === 'none')) }
}

function ShowRows({
  show,
  confirmKey,
  open,
  onToggle,
  actions,
}: {
  show: Show
  confirmKey: string
  open: boolean
  onToggle: () => void
  actions: RowActions
}) {
  const name = show.title ?? `Anime ${show.animeId}`
  const episodes = episodesIn(show.items)
  const size = sizeOf(show.items)
  const allKept = show.items.every((d) => d.kept)
  const removable = show.items.filter((d) => !d.pinned)
  const select = actions.selecting
  const savedHere = actions.toDevice && show.items.every((d) => actions.toDevice!.state(d) === 'saved')
  const items = [
    deviceItem(show.items, actions),
    {
      label: allKept ? 'Stop keeping all' : 'Keep all',
      run: () => actions.keep(show.items.filter((d) => d.kept === allKept)),
    },
    removable.length > 0 && {
      label: `Remove ${episodeCount(episodesIn(removable))}`,
      danger: true,
      divider: true,
      run: () => actions.confirm(confirmKey),
    },
  ].filter((item): item is MoreItem => !!item)

  const playing = show.items.some((d) => d.pinned)
  const roomy = playing || !!savedHere || actions.confirming === confirmKey
  const watched = show.items.reduce(
    (n, d) => n + d.episodes.filter((e) => actions.look(show.animeId, e)?.watched).length,
    0,
  )

  return (
    <li className={cx(card, 'overflow-hidden')}>
      <div className={cx('flex items-center gap-3 p-3', roomy && 'max-sm:flex-wrap')}>
        {select ? (
          <CheckBox
            checked={removable.length > 0 && removable.every((d) => select.picked.has(d.key))}
            onChange={(on) => select.toggle(removable, on)}
            disabled={removable.length === 0}
            label={`Select every download of ${name}`}
          />
        ) : null}
        <Link to={`/anime/${show.animeId}`} aria-label={name} className="shrink-0">
          <Poster src={show.cover} />
        </Link>
        <button onClick={onToggle} aria-expanded={open} className="min-w-0 flex-1 text-left">
          <span className="line-clamp-6 font-semibold text-base-100 max-sm:text-sm sm:line-clamp-3">{name}</span>
          <span className="mt-0.5 block text-sm text-base-400 tabular-nums">
            {episodes} episodes · {bytes(size)}
            {watched > 0 && ` · ${watched} watched`}
          </span>
        </button>
        {!select && (
          <div className={roomy ? cx(rail, 'max-sm:order-1') : inlineRail}>
            {playing && <Badge tone="accent">Playing</Badge>}
            {savedHere && <Badge tone="success">On this {actions.word}</Badge>}
            <button
              onClick={() => actions.keep(show.items.filter((d) => d.kept === allKept))}
              aria-pressed={allKept}
              aria-label="Keep all"
              title={allKept ? 'All kept. Click to stop keeping them' : 'Keep every episode until you remove it'}
              className={cx(keepButton(allKept), 'max-sm:hidden')}
            >
              <KeepGlyph filled={allKept} />
            </button>
            {actions.confirming === confirmKey ? (
              <ConfirmDelete
                label={`Remove ${episodeCount(episodesIn(removable))} · ${bytes(sizeOf(removable))}`}
                actions={actions}
                onDelete={() => actions.remove(removable)}
              />
            ) : (
              <MoreMenu label={`More for ${name}`} title={name} detail={`${episodeCount(episodes)} · ${bytes(size)}`} className={menuClass} items={items} />
            )}
          </div>
        )}
        <button
          onClick={onToggle}
          aria-expanded={open}
          aria-label={`${open ? 'Hide' : 'Show'} downloads of ${name}`}
          className={iconButton}
        >
          <ChevronGlyph open={open} />
        </button>
      </div>
      {open && (
        <ul>
          {show.items.map((d) => (
            <DownloadRow key={d.key} d={d} actions={actions} nested groupKept={allKept} />
          ))}
        </ul>
      )}
    </li>
  )
}

const DISK_FULL_BELOW = 512 * 1024 * 1024

function DiskProblem({ d, host }: { d: Download; host: boolean }) {
  const full = d.freeBytes != null && d.freeBytes < DISK_FULL_BELOW
  return (
    <p className="flex flex-wrap items-center gap-x-2 text-[13px] text-red-300">
      <span className="min-w-0">
        {full
          ? `Disk full · ${host ? d.drive : 'the PC'} has ${bytes(d.freeBytes!)} free. It carries on once there's space.`
          : d.warning!.charAt(0).toUpperCase() + d.warning!.slice(1)}
      </span>
      {full && (
        <Link to="/downloads?on=pc&free=1" className="font-medium text-accent-300 hover:underline">
          Free space
        </Link>
      )}
    </p>
  )
}

function progressWords(d: EpisodeRow, held: boolean, mbps: number | undefined, position?: number): string {
  const pct = `${Math.round(d.percent)}%`
  if (d.checking) return `Checking the file · ${pct}`
  if (d.paused && d.readiedUntil) {
    const note = readiedNote(d.readiedUntil)
    return note.charAt(0).toUpperCase() + note.slice(1)
  }
  if (d.paused && held) return `${position === 1 ? 'Next up' : 'Waiting its turn'} · ${pct}`
  if (d.paused) return `Paused · ${pct}`
  if (d.after) return `Next in this pack, after episode ${d.after} · ${pct}`
  const left = mbps ? aboutLeft((d.totalBytes - d.bytesOnDisk) / ((mbps * 1_000_000) / 8)) : ''
  return ['Downloading', pct, left].filter(Boolean).join(' · ')
}

const CODECS: Record<string, string> = { H264: 'H.264' }

function codecLabel(d: EpisodeRow): string | undefined {
  if (!d.codec) return undefined
  const name = CODECS[d.codec] ?? d.codec
  return d.codec === 'H264' && d.bitDepth === 10 ? `${name} 10-bit` : name
}

function releaseFacts(d: EpisodeRow): string[] {
  return [d.resolution, d.group, codecLabel(d)].filter((f): f is string => !!f)
}

function DownloadRow({
  d,
  position,
  actions,
  nested = false,
  groupKept = false,
  sortable,
}: {
  d: EpisodeRow
  position?: number
  actions: RowActions
  nested?: boolean
  groupKept?: boolean
  sortable?: Sortable
}) {
  const facts = releaseFacts(d)
  const unfinished = d.percent < 100
  const chosen = actions.chosenFor(d)
  const retry = retryNote(d.queued)
  const unit = useSpeedUnit()
  const numbers = d.episodes.length > 0 && `${d.episodes.length > 1 ? 's' : ''} ${d.episode}`
  const held = actions.queueHeld(d)
  const waiting = !!d.paused && held
  const wide = useMediaQuery('(min-width: 40rem)')
  const inLine = d.queued && d.animeId && position != null ? { animeId: d.animeId, epKey: d.queued.epKey } : undefined
  const pauseTitle = waiting
    ? 'Pause this one. It keeps its place in line.'
    : !d.paused
      ? 'Pause this one. The next in line starts; "Pause all" stops everything.'
      : d.queued?.state === 'paused'
        ? 'Resume this one. It goes back in line, in its place.'
        : 'Resume this one'
  const select = !unfinished && !d.pinned ? actions.selecting : undefined
  const first = Number(d.episodes[0])
  const name = `${d.title ?? d.name}${numbers ? ` episode${numbers}` : ''}`
  const onPhone = !unfinished && actions.toDevice?.state(d) === 'saved'
  const onHost = useAccess().data?.host === true
  const one = d.episodes.length === 1 ? d.episodes[0] : undefined
  const look = actions.look(d.animeId, one)
  const play = d.animeId && first > 0 ? `/watch/${d.animeId}/${first}` : undefined
  const items = [
    !!play && { label: 'Play', to: play },
    onHost && d.bytesOnDisk > 0 && {
      label: 'Show in folder',
      run: () =>
        void api
          .post(`/api/downloads/${d.infoHash}/reveal`)
          .catch((e: Error) => toast(`Couldn't show ${name}: ${e.message}`, 'error')),
    },
    !d.pinned && !!d.animeId && d.episodes.length === 1 && first > 0 && {
      label: 'Change release',
      run: () => actions.changeRelease(d.animeId!, first, d.infoHash),
    },
    deviceItem([d], actions),
    spoilerItem(d.animeId, look),
    ...(inLine ? lineItems(inLine.animeId, inLine.epKey, position, actions, !wide) : []),
    { label: d.kept ? 'Stop keeping' : 'Keep', run: () => actions.keep([d]), divider: !!d.queued && position != null },
    !d.pinned && {
      label: unfinished ? 'Stop and remove' : 'Remove',
      danger: true,
      divider: true,
      run: () => actions.removeLater([d]),
    },
  ].filter((item): item is MoreItem => !!item)

  const roomy = unfinished || d.pinned || onPhone
  const choosing = !!actions.selecting && !unfinished
  const art = (to?: string) =>
    nested && !one ? null : (
      <RowArt animeId={d.animeId} epKey={one} look={look} cover={d.cover} nested={nested} big={unfinished} play={to} name={name} />
    )
  const seen = look?.watched ? 'Watched' : look && look.percent > 0 ? `${Math.max(1, Math.round(look.percent))}% watched` : ''
  const progress = unfinished && (
    <>
      <p className="mt-1 text-[13px] font-medium text-base-100 tabular-nums">
        {progressWords(d, held, d.paused ? undefined : d.mbps, position)}
      </p>
      <p className="text-[13px] text-base-400 tabular-nums">
        {[
          `${bytes(d.bytesOnDisk)} of ${bytes(d.totalBytes)}`,
          !d.paused && d.mbps ? speed(d.mbps, unit) : '',
          !d.paused && d.peers ? `${d.peers} ${d.peers === 1 ? 'peer' : 'peers'}` : '',
          ...facts,
        ]
          .filter(Boolean)
          .join(' · ')}
      </p>
    </>
  )
  const text = (
    <div className="min-w-0 flex-1">
      {!nested && <ShowName animeId={d.animeId}>{d.title ?? d.name}</ShowName>}
      {numbers ? (
        <EpisodeName label={`Episode${numbers}`} animeId={d.animeId} look={look} />
      ) : (
        nested && <p className="line-clamp-2 text-sm text-base-100">{d.name}</p>
      )}
      {facts.length === 0 && d.title && (numbers || !nested) && <p className="truncate text-xs text-base-500">{d.name}</p>}
      {chosen && (
        <p className="truncate text-[13px] text-accent-300" title={chosen.release}>
          Changing to: {chosen.release}
        </p>
      )}
      {retry && (
        <p className="text-[13px] [overflow-wrap:anywhere] text-amber-300">
          {retry} · {d.queued?.error}
        </p>
      )}
      {d.warning && unfinished && <DiskProblem d={d} host={actions.host} />}
      {unfinished ? (
        <div className="max-sm:hidden">{progress}</div>
      ) : (
        <p className="mt-0.5 text-[13px] text-base-400 tabular-nums">
          {seen && <span className={look?.watched ? 'text-emerald-300' : 'text-accent-300'}>{seen} · </span>}
          {[...facts, bytes(d.bytesOnDisk)].join(' · ')}
        </p>
      )}
    </div>
  )

  return (
    <li
      ref={sortable?.ref}
      style={sortable?.style}
      className={cx(
        'p-3',
        nested ? cx('border-t border-line last:rounded-b-card', sortable?.dragging ? 'bg-base-800' : 'bg-base-950/30') : card,
        sortable?.dragging && 'shadow-panel',
      )}
    >
      <div className={cx('flex gap-3', unfinished && !nested ? 'items-start max-sm:items-center' : 'items-center', roomy && 'max-sm:flex-wrap')}>
        {choosing ? (
          <span className="self-center">
            <CheckBox
              checked={!!select && select.picked.has(d.key)}
              onChange={(on) => select?.toggle([d], on)}
              disabled={!select}
              label={d.pinned ? `${name} is playing` : `Select ${name}`}
            />
          </span>
        ) : (
          sortable && <Handle sortable={sortable} position={position} />
        )}
        {nested && !unfinished && !choosing && play && !look?.hidden ? (
          <Link
            to={play}
            aria-label={`Play ${name}`}
            className="flex min-w-0 flex-1 items-center gap-3 rounded-lg outline-none focus-visible:ring-2 focus-visible:ring-accent-400"
          >
            {one && look && <EpisodeArt number={one} look={look} nested playable />}
            {text}
          </Link>
        ) : (
          <>
            {art(choosing ? undefined : play)}
            {text}
          </>
        )}
        {unfinished && <div className="-mt-2 basis-full sm:hidden">{progress}</div>}
        {!choosing && (
          <div className={roomy ? rail : inlineRail}>
            {d.pinned && <Badge tone="accent">Playing</Badge>}
            {onPhone && <Badge tone="success">On this {actions.word}</Badge>}

            {wide && inLine && unfinished && (
              <button
                onClick={() => actions.arrange(inLine.animeId, inLine.epKey, 'now')}
                aria-label="Download now"
                title="Download now, alongside whatever is already downloading"
                className={iconButton}
              >
                <FrontGlyph />
              </button>
            )}

            {unfinished && !d.checking && (
              <button
                onClick={() => actions.pauseResume(d, !d.paused || waiting)}
                disabled={actions.toggling(d)}
                aria-label={d.paused && !waiting ? 'Resume download' : 'Pause download'}
                title={pauseTitle}
                className={iconButton}
              >
                {d.paused && !waiting ? <PlayGlyph /> : <PauseGlyph />}
              </button>
            )}

            {!(nested && groupKept) && (
              <button
                onClick={() => actions.keep([d])}
                aria-pressed={d.kept}
                aria-label={`Keep ${d.title ?? d.name}`}
                title={
                  d.kept
                    ? `Kept until you remove ${d.episodes.length > 1 ? 'them' : 'it'}. Click to stop keeping ${
                        d.episodes.length > 1 ? `all ${d.episodes.length} episodes` : 'it'
                      }.`
                    : `Keep${d.episodes.length > 1 ? ` all ${d.episodes.length} episodes` : ''} until you remove ${
                        d.episodes.length > 1 ? 'them' : 'it'
                      }.`
                }
                className={keepButton(d.kept)}
              >
                <KeepGlyph filled={d.kept} />
              </button>
            )}

            <MoreMenu label={`More for ${name}`} title={numbers ? `${d.title ?? d.name} · Episode${numbers}` : d.title ?? d.name} detail={d.name} className={menuClass} items={items} />
          </div>
        )}
      </div>
      {unfinished && <ProgressBar value={d.percent} className="mt-2" label="Downloaded" />}
      {d.episodes.length > 1 && <PackEpisodes hash={d.infoHash} />}
    </li>
  )
}

function Group({
  label,
  meta,
  note,
  change,
  control,
}: {
  label: string
  meta?: string
  note?: string
  change?: string
  control?: ReactNode
}) {
  return (
    <li className="px-1 pt-3 first:pt-0">
      <div className={cx('flex justify-between gap-3', control ? 'items-center' : 'items-baseline')}>
        <h2 className="text-[13px] font-semibold text-base-300">{label}</h2>
        {(meta || control) && (
          <div className="flex min-w-0 items-center gap-2">
            {meta && <span className="text-xs text-base-500 tabular-nums">{meta}</span>}
            {control}
          </div>
        )}
      </div>
      {note && (
        <p className="text-[13px] text-base-400">
          {note}
          {change && (
            <Link to={change} className="tap relative ml-2 font-medium text-accent-300 hover:underline">
              Change
            </Link>
          )}
        </p>
      )}
    </li>
  )
}

function QueueRow({
  q,
  position,
  actions,
  nested = false,
  onNow,
  onRetry,
  onRemove,
  onChangeRelease,
  sortable,
}: {
  q: Queued
  position?: number
  actions: RowActions
  nested?: boolean
  onNow: () => void
  onRetry: () => void
  onRemove: () => void
  onChangeRelease: () => void
  sortable?: Sortable
}) {
  const key = `q-${q.animeId}-${q.epKey}`
  const got = q.torrent
  const wide = useMediaQuery('(min-width: 40rem)')
  const look = actions.look(q.animeId, q.epKey)
  const title = q.title ?? `Anime ${q.animeId}`
  const name = `${title} episode ${q.episode}`
  const failed = q.state === 'failed'
  const retry = retryNote(q)
  const confirming = !!got && actions.confirming === key
  const inLine = position != null && (q.state === 'pending' || q.state === 'paused')
  const askRemove = got ? () => actions.confirm(key) : onRemove
  const items = [
    ...(wide
      ? []
      : [
          { label: 'Change release', run: onChangeRelease },
          !failed && q.state !== 'active' && { label: 'Download now', run: onNow },
        ]),
    inLine && {
      label: q.state === 'paused' ? 'Resume' : 'Pause',
      run: () => actions.arrange(q.animeId, q.epKey, q.state === 'paused' ? 'resume' : 'pause'),
    },
    spoilerItem(q.animeId, look),
    ...(inLine ? lineItems(q.animeId, q.epKey, position, actions) : []),
    !wide && { label: 'Remove from queue', danger: true, divider: true, run: askRemove },
  ].filter((item): item is MoreItem => !!item)
  return (
    <li
      ref={sortable?.ref}
      style={sortable?.style}
      className={cx(
        'group p-3',
        nested ? cx('border-t border-line last:rounded-b-card', sortable?.dragging ? 'bg-base-800' : 'bg-base-950/30') : card,
        sortable?.dragging && 'shadow-panel',
      )}
    >
      <div className={cx('flex items-center gap-3', (failed || confirming) && 'max-sm:flex-wrap')}>
        {sortable && <Handle sortable={sortable} position={position} />}
        <RowArt animeId={q.animeId} epKey={q.epKey} look={look} cover={q.cover} nested={nested} name={name} />

        <div className="min-w-0 flex-1">
          {!nested && <ShowName animeId={q.animeId}>{title}</ShowName>}
          <EpisodeName label={`Episode ${q.episode}`} animeId={q.animeId} look={look} />
          {q.error && failed && <p className="text-[13px] [overflow-wrap:anywhere] text-red-300">{q.error}</p>}
          {retry && (
            <p className="text-[13px] [overflow-wrap:anywhere] text-amber-300">
              {retry} · {q.error}
            </p>
          )}
          {got ? (
            <p className="truncate text-xs text-base-500" title={got.name}>
              {got.name}
            </p>
          ) : q.release ? (
            <p className="truncate text-xs text-base-500" title={q.release}>
              Chosen: {q.release}
            </p>
          ) : q.state === 'active' ? (
            <p className="text-[13px] text-base-400">Finding a release…</p>
          ) : q.state === 'paused' ? (
            <p className="text-[13px] text-base-400">Paused</p>
          ) : (
            inLine && position === 1 && <p className="text-[13px] font-medium text-base-200">Next up</p>
          )}
          {got && (
            <p className="mt-0.5 text-[13px] text-base-400 tabular-nums">
              <span className="font-medium text-base-100">{Math.round(got.percent)}% · </span>
              {bytes(got.bytesOnDisk)} of {bytes(got.totalBytes)}
            </p>
          )}
        </div>

        <div className={failed || confirming ? rail : inlineRail}>
          {wide && (
            <button
              onClick={onChangeRelease}
              aria-label={`Change release for episode ${q.episode}`}
              title="Change release: pick the one to download instead of what the search finds"
              className={iconButton}
            >
              <SwapGlyph />
            </button>
          )}
          {failed ? (
            <button onClick={onRetry} aria-label="Try again" title="Try again" className={iconButton}>
              <RetryGlyph />
            </button>
          ) : (
            wide &&
            q.state !== 'active' && (
              <button
                onClick={onNow}
                aria-label="Download now"
                title="Download now, alongside whatever is already downloading"
                className={iconButton}
              >
                <FrontGlyph />
              </button>
            )
          )}
          {confirming ? (
            <ConfirmDelete
              label={`Delete ${bytes(got.bytesOnDisk)}`}
              actions={actions}
              onDelete={() => {
                onRemove()
                actions.remove([got as EpisodeRow])
              }}
            />
          ) : (
            wide && (
              <button
                onClick={askRemove}
                aria-label="Remove from queue"
                title={got ? 'Remove from the queue and delete what it got' : 'Remove from the queue'}
                className={deleteButton}
              >
                <CrossGlyph />
              </button>
            )
          )}
          {items.length > 0 && (
            <MoreMenu label={`More for ${name}`} title={`${title} · Episode ${q.episode}`} className={menuClass} items={items} />
          )}
        </div>
      </div>
      {got && <ProgressBar value={got.percent} className="mt-2" label="Downloaded" />}
    </li>
  )
}

function PcStorage({ host }: { host: boolean }) {
  const room = useDriveRoom()
  const { queue, items, sections } = useVisibleDownloads()
  const [params, setParams] = useSearchParams()
  const [freeing, setFreeingState] = useState(params.get('free') === '1')
  const setFreeing = (on: boolean) => {
    setFreeingState(on)
    if (!on && params.has('free')) {
      const next = new URLSearchParams(params)
      next.delete('free')
      setParams(next, { replace: true })
    }
  }
  const info = room.data as CacheRoom | undefined
  const used = sizeOf(items)
  const free = info?.freeBytes ?? null
  const total = info?.totalBytes ?? null
  const where = host && info?.drive ? `on ${info.drive}` : 'on the PC'
  const low = !!queue.data?.short || (free != null && (total ? free / total < LOW_SHARE : free < LOW_BYTES))
  const clearable = sizeOf(sections.finished.filter((d) => !d.kept && !d.pinned))
  const yoru = used > 0 ? `Yoru ${bytes(used)}` : 'Nothing from Yoru yet'
  const line =
    free == null
      ? `${yoru} ${where}`
      : low
        ? `Space is running low: ${bytes(free)} free ${where}.${clearable > 0 ? ` Clear watched episodes to free ${bytes(clearable)}.` : ''}`
        : `${yoru} · ${bytes(free)} free ${where}`
  return (
    <>
      <StorageCard
        used={used}
        other={total && free != null ? Math.max(0, total - used - free) : 0}
        free={free}
        total={total}
        line={line}
        low={low}
        onFree={sections.finished.length > 0 ? () => setFreeing(true) : undefined}
      />
      {freeing && (
        <BottomSheet title="Free up space" detail="On the PC" onClose={() => setFreeing(false)}>
          <PcFreeUpList onDone={() => setFreeing(false)} />
        </BottomSheet>
      )}
    </>
  )
}

function PcFreeUp() {
  const { sections } = useVisibleDownloads()
  if (sections.finished.length === 0) return null
  return (
    <PanelCard title="Free up space" className="max-lg:hidden">
      <PcFreeUpList />
    </PanelCard>
  )
}

function PcFreeUpList({ onDone }: { onDone?: () => void }) {
  const qc = useQueryClient()
  const { sections } = useVisibleDownloads()
  const removeLater = useRemoveLater()
  const [confirm, setConfirm] = useState<string | null>(null)
  const clearAll = useMutation({
    mutationFn: () => api.post('/api/downloads/clear?scope=all'),
    onSettled: () => {
      setConfirm(null)
      refreshDownloads(qc)
      onDone?.()
    },
  })
  const passing = sections.finished.filter((d) => !d.kept && !d.pinned)
  const unfinished = [...sections.active, ...sections.held].filter((d) => !d.kept && !d.pinned)
  const shows = new Map<string, { title: string; items: EpisodeRow[] }>()
  for (const d of sections.finished) {
    const key = d.animeId ? `a${d.animeId}` : d.infoHash
    const show = shows.get(key) ?? { title: d.title ?? d.name, items: [] }
    show.items.push(d)
    shows.set(key, show)
  }
  const biggest = [...shows.entries()].sort((a, b) => sizeOf(b[1].items) - sizeOf(a[1].items))

  const clearNotKept = () => {
    removeLater(passing)
    onDone?.()
  }

  return (
    <ul className="divide-y divide-line px-3">
      <FreeRow
        title="Not kept"
        detail={passing.length > 0 ? `${episodeCount(episodesIn(passing))} · ${bytes(sizeOf(passing))}` : 'Nothing to clear: the rest are kept'}
        action={
          confirm === 'passing' ? (
            <ConfirmInline
              size="sm"
              label={`Remove ${episodeCount(episodesIn(passing))}`}
              onConfirm={() => {
                setConfirm(null)
                clearNotKept()
              }}
              onCancel={() => setConfirm(null)}
            />
          ) : (
            <Button size="sm" disabled={passing.length === 0} onClick={() => setConfirm('passing')}>
              Clear
            </Button>
          )
        }
      />
      {unfinished.length > 0 && (
        <FreeRow
          title="Not kept, unfinished too"
          detail={`${episodeCount(episodesIn(unfinished) + episodesIn(passing))} · ${bytes(sizeOf(unfinished) + sizeOf(passing))} so far`}
          action={
            confirm === 'all' ? (
              <ConfirmInline
                size="sm"
                label="Clear all, unfinished too"
                pending={clearAll.isPending}
                onConfirm={() => clearAll.mutate()}
                onCancel={() => setConfirm(null)}
              />
            ) : (
              <Button size="sm" onClick={() => setConfirm('all')}>
                Clear
              </Button>
            )
          }
        />
      )}
      {biggest.map(([key, show]) => {
        const removable = show.items.filter((d) => !d.pinned)
        return (
          <FreeRow
            key={key}
            title={show.title}
            detail={`${episodeCount(episodesIn(show.items))} · ${bytes(sizeOf(show.items))}${show.items.some((d) => d.kept) ? ' · kept' : ''}`}
            action={
              confirm === key ? (
                <ConfirmInline
                  size="sm"
                  label={`Remove ${episodeCount(episodesIn(removable))}`}
                  onConfirm={() => {
                    setConfirm(null)
                    removeLater(removable)
                  }}
                  onCancel={() => setConfirm(null)}
                />
              ) : (
                <Button
                  size="sm"
                  disabled={removable.length === 0}
                  onClick={() => setConfirm(key)}
                  aria-label={`Remove ${show.title} from the PC`}
                >
                  Remove
                </Button>
              )
            }
          />
        )
      })}
    </ul>
  )
}

const BUDGETS = [5, 10, 20, 40, 80].map((gb) => String(gb * 1024 ** 3))

function PcSettings() {
  const prefs = usePrefs()
  const setPref = useSetPref()
  const { sections } = useVisibleDownloads()
  const effective = prefs.data?.effective
  const mode = effective?.['cache.autodelete'] || 'off'
  const budget = effective?.['cache.budget_bytes'] ?? ''
  const passing = sizeOf(sections.finished.filter((d) => !d.kept))
  const budgets = budget && !BUDGETS.includes(budget) ? [...BUDGETS, budget].sort((a, b) => Number(a) - Number(b)) : BUDGETS
  const set = (key: string, value: string) => setPref.mutate({ key, value })
  const deleteChoice = useAutoDeleteChoice(mode, (v) => set('cache.autodelete', v))
  return (
    <PanelCard title="Auto tidy on the PC">
      <div className="flex items-center justify-between gap-3">
        <span className="text-[13px] text-base-400">Auto-delete watched</span>
        {!deleteChoice.asking && (
          <ValueMenu
            aria-label="Auto-delete watched"
            value={mode}
            onChange={(v) => void deleteChoice.choose(v)}
            options={[
              { value: 'off', label: 'Off' },
              { value: 'now', label: 'Right away' },
              { value: 'keep2', label: 'After two more', note: 'Once two more are watched' },
            ]}
          />
        )}
      </div>
      <AutoDeleteAsk choice={deleteChoice} />
      <div className="space-y-1.5">
        <div className="flex items-center justify-between gap-3">
          <span className="text-[13px] text-base-400">Budget</span>
          <ValueMenu
            aria-label="Budget"
            value={budget}
            onChange={(v) => set('cache.budget_bytes', v)}
            options={budgets.map((b) => ({ value: b, label: bytes(Number(b)) }))}
          />
        </div>
        <span className={cx('block text-[13px] tabular-nums', budget && passing > Number(budget) ? 'text-amber-300' : 'text-base-400')}>
          {budget ? `${bytes(passing)} in use of ${bytes(Number(budget))}` : `${bytes(passing)} in use`}
        </span>
      </div>
      <Link to="/settings?tab=Storage" className="tap relative inline-block text-[13px] font-medium text-accent-300 hover:underline">
        More in Settings
      </Link>
    </PanelCard>
  )
}

interface LocalFile {
  id: number
  path: string
  size: number
  animeId?: number
  episode?: number
  parsedTitle?: string
  resolution?: string
  releaseGroup?: string
  confidence: number
  missing?: boolean
  showTitle?: string
}

interface SearchHit {
  id: number
  title: { romaji?: string; english?: string }
  coverImage?: { medium?: string }
  format?: string
  seasonYear?: number
  episodes?: number
}

function AssignFile({ file, onDone }: { file: LocalFile; onDone: () => void }) {
  const qc = useQueryClient()
  const [term, setTerm] = useState(file.parsedTitle ?? '')
  const q = useDebounced(term, 300)
  const [picked, setPicked] = useState<SearchHit | null>(null)
  const [episode, setEpisode] = useState(String(file.episode || 1))

  const results = useQuery({
    enabled: q.trim().length >= 3 && !picked,
    queryKey: ['search', q],
    queryFn: ({ signal }) =>
      api.get<{ results: SearchHit[] }>(`/api/search?q=${encodeURIComponent(q)}&limit=8`, signal),
    staleTime: 60_000,
  })

  const assign = useMutation({
    meta: { inline: true },
    mutationFn: () =>
      api.post('/api/local/assign', { id: file.id, animeId: picked!.id, episode: Number(episode) }),
    onSuccess: () => {
      for (const key of ['localFiles', 'local', 'episodes', 'anime']) void qc.invalidateQueries({ queryKey: [key] })
      onDone()
    },
  })

  const name = (h: SearchHit) => h.title.english || h.title.romaji || `Anime ${h.id}`

  return (
    <div className="mt-2 space-y-2 rounded-lg border border-base-850 bg-base-950/40 p-3">
      {picked ? (
        <div className="flex items-center gap-3">
          {picked.coverImage?.medium && (
            <img src={picked.coverImage.medium} alt="" className="h-12 w-8 rounded object-cover" />
          )}
          <p className="min-w-0 flex-1 truncate text-sm text-base-100">{name(picked)}</p>
          <button onClick={() => setPicked(null)} className="tap rounded px-1.5 text-xs text-base-400 hover:text-white pointer-coarse:min-h-11">
            Change
          </button>
        </div>
      ) : (
        <>
          <TextInput
            value={term}
            onChange={(e) => setTerm(e.target.value)}
            placeholder="Search for the show…"
            aria-label="Search for the show"
            autoFocus
            className="w-full"
          />
          {results.isPending && q.trim().length >= 3 && <Skeleton className="h-10 w-full" />}
          {results.data && results.data.results.length === 0 && (
            <p className="text-xs text-base-500">Nothing matched.</p>
          )}
          {results.data && results.data.results.length > 0 && (
            <ul className="max-h-56 space-y-0.5 overflow-y-auto scrollbar-thin">
              {results.data.results.map((h) => (
                <li key={h.id}>
                  <button
                    onClick={() => setPicked(h)}
                    className="flex w-full items-center gap-2.5 rounded-md px-2 py-1 text-left hover:bg-base-850 pointer-coarse:min-h-11"
                  >
                    {h.coverImage?.medium ? (
                      <img src={h.coverImage.medium} alt="" className="h-10 w-7 rounded object-cover" />
                    ) : (
                      <div className="h-10 w-7 rounded bg-base-850" />
                    )}
                    <span className="min-w-0 flex-1 truncate text-sm text-base-100">{name(h)}</span>
                    <span className="shrink-0 text-xs text-base-500">
                      {[h.format?.replace('_', ' '), h.seasonYear, h.episodes && `${h.episodes} ep`]
                        .filter(Boolean)
                        .join(' · ')}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </>
      )}

      <div className="flex items-center gap-2">
        <label className="flex items-center gap-1.5 text-xs text-base-400">
          Episode
          <TextInput
            type="number"
            min={1}
            value={episode}
            onChange={(e) => setEpisode(e.target.value)}
            aria-label="Episode number"
            className="w-20"
          />
        </label>
        <button
          onClick={() => assign.mutate()}
          disabled={!picked || Number(episode) < 1 || assign.isPending}
          className={buttonClass('primary', 'sm')}
        >
          {assign.isPending ? 'Saving…' : 'Save'}
        </button>
        {assign.isError && <span className="text-xs text-red-300">{(assign.error as Error).message}</span>}
      </div>
    </div>
  )
}

export function LocalFiles() {
  const [unmatchedOnly, setUnmatchedOnly] = useState(false)
  const [missingOnly, setMissingOnly] = useState(false)
  const [page, setPage] = useState(1)
  const setUnmatched = (v: boolean) => {
    setUnmatchedOnly(v)
    if (v) setMissingOnly(false)
    setPage(1)
  }
  const setMissing = (v: boolean) => {
    setMissingOnly(v)
    if (v) setUnmatchedOnly(false)
    setPage(1)
  }
  const qc = useQueryClient()
  const { data, isPending, isError, error, refetch } = useQuery({
    queryKey: ['localFiles', unmatchedOnly, missingOnly, page],
    queryFn: () =>
      api.get<Page<LocalFile>>(
        `/api/local/files?perPage=100&page=${page}${unmatchedOnly ? '&unmatched=true' : ''}${missingOnly ? '&missing=true' : ''}`,
      ),
  })
  const stats = useQuery({
    queryKey: ['local'],
    queryFn: () => api.get<{ stats: { missing: number } }>('/api/local'),
  })
  const missing = stats.data?.stats.missing ?? 0
  const forget = useMutation({
    mutationFn: () => api.post<{ forgotten: number }>('/api/local/forget'),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ['local'] })
      void qc.invalidateQueries({ queryKey: ['localFiles'] })
    },
  })
  const [assigning, setAssigning] = useState<number | null>(null)
  const [forgetting, setForgetting] = useState(false)
  useClampPage(data?.items.length === 0, page, data?.total, 100, setPage)

  if (isError && !data) return <ErrorState error={error} retry={() => refetch()} />

  return (
    <div className="space-y-4">
      <PageHeader
        title="Local files"
        meta={data && data.items.length > 0 ? `${data.total} files` : undefined}
        actions={
          <>
            {missing > 0 &&
              (forgetting ? (
                <ConfirmInline
                  label={`Forget ${missing}`}
                  note="Missing only lists them"
                  onConfirm={() => forget.mutate(undefined, { onSettled: () => setForgetting(false) })}
                  onCancel={() => setForgetting(false)}
                  pending={forget.isPending}
                />
              ) : (
                <Button
                  onClick={() => setForgetting(true)}
                  title="Files a scan no longer found. Forgetting drops their records; unplug a drive and they stay."
                >
                  Forget {missing} missing
                </Button>
              ))}
            <FilterToggle on={unmatchedOnly} onChange={setUnmatched}>
              Unmatched only
            </FilterToggle>
            {(missing > 0 || missingOnly) && (
              <FilterToggle on={missingOnly} onChange={setMissing}>
                Missing only
              </FilterToggle>
            )}
            <LinkButton to="/settings?tab=Library">Manage folders</LinkButton>
          </>
        }
      />

      {isPending ? (
        <Skeleton className="h-64 w-full" />
      ) : data.items.length === 0 ? (
        <Empty
          title={unmatchedOnly ? 'Every file is matched' : 'No files scanned'}
          hint={
            unmatchedOnly
              ? 'Nothing needs assigning by hand.'
              : 'Add a folder in settings and run a scan to play anime you already have.'
          }
          icon={<FolderIcon />}
          action={
            unmatchedOnly ? undefined : (
              <LinkButton to="/settings?tab=Library" variant="primary">
                Add a folder
              </LinkButton>
            )
          }
        />
      ) : (
        <>
          <ul className="surface divide-y divide-line overflow-hidden">
            {data.items.map((f) => (
              <li key={f.id} className="p-2.5">
                <div className="flex items-center gap-3">
                  <div className="min-w-0 flex-1">
                    <p className="flex items-center gap-2 text-sm text-base-100">
                      <span className="truncate">{f.path.split(/[\\/]/).pop()}</span>
                      {f.missing && <Badge tone="recap">Missing</Badge>}
                    </p>
                    <p className="mt-0.5 truncate text-xs text-base-500">
                      {f.showTitle && (
                        <span className="text-base-300">
                          {f.showTitle}
                          {f.episode ? ` · Episode ${f.episode}` : ''}
                          {' · '}
                        </span>
                      )}
                      {bytes(f.size)}
                      {f.resolution && ` · ${f.resolution}`}
                      {f.releaseGroup && ` · ${f.releaseGroup}`}
                    </p>
                  </div>
                  {f.animeId ? (
                    <Link
                      to={`/watch/${f.animeId}/${f.episode ?? 1}`}
                      className="inline-flex shrink-0 items-center rounded-md bg-base-800 px-2.5 py-1 text-xs text-base-100 hover:bg-base-700 pointer-coarse:min-h-11"
                    >
                      {playLabel(f.episode ?? '?', false)}
                    </Link>
                  ) : (
                    <Badge tone="filler">Unmatched</Badge>
                  )}
                  <button
                    onClick={() => setAssigning(assigning === f.id ? null : f.id)}
                    className="shrink-0 rounded-md px-2.5 py-1 text-xs text-base-300 transition-colors hover:bg-base-800 hover:text-white pointer-coarse:min-h-11"
                  >
                    {assigning === f.id ? 'Cancel' : f.animeId ? 'Reassign' : 'Assign'}
                  </button>
                </div>
                {assigning === f.id && (
                  <AssignFile file={f} onDone={() => setAssigning(null)} />
                )}
              </li>
            ))}
          </ul>
          <Pager page={page} hasMore={data.hasMore} onPage={setPage} />
        </>
      )}
    </div>
  )
}
