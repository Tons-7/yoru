import {
  Fragment,
  memo,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type HTMLAttributes,
  type ReactNode,
} from 'react'
import { keepPreviousData, replaceEqualDeep, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import {
  DndContext,
  KeyboardSensor,
  PointerSensor,
  closestCenter,
  useSensor,
  useSensors,
  type Announcements,
  type DragEndEvent,
} from '@dnd-kit/core'
import { SortableContext, arrayMove, sortableKeyboardCoordinates, useSortable, verticalListSortingStrategy } from '@dnd-kit/sortable'
import { CSS } from '@dnd-kit/utilities'
import { Link, useNavigate, useSearchParams } from 'react-router-dom'
import { api, ApiError, fetchAuthed, leavingPage, unloadingPage, type Page } from '../lib/api'
import {
  downloadLabel,
  engineWords,
  NETWORK_SETTING,
  PACES,
  readiedNote,
  retryNote,
  episodeSpan,
  rowKey,
  sharedTitle,
  sortDownloads,
  unanswered,
  waitsForEngine,
  wholePercent,
  type DownloadPart,
  type DownloadSections,
  type EpisodeRow,
} from '../lib/downloads'
import { bytes, cx, playLabel, relativeTime, speed } from '../lib/format'
import {
  refreshDownloads,
  refreshLocalFiles,
  useAccess,
  useDownloadEpisodes,
  useDownloadQueue,
  useDownloads,
  useDriveRoom,
  useReleaseHolds,
  useNow,
  usePrefs,
  useSetPref,
  useSpeedUnit,
  type Download,
  type Queued,
  type ReleaseHold,
  type BetterCopy,
} from '../lib/queries'
import { BetterCopyOffer } from '../components/BetterCopy'
import { useOffers } from '../components/betterOffers'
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
import { useCustomValue } from '../components/CustomValue'
import { cannotSave, saveEpisodes, savedKey, sendWatched, useSavedLists, useWatched } from '../lib/offline'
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
  SearchInput,
  Segmented,
  Skeleton,
  TextInput,
} from '../components/ui'
import { useFreeSheet } from '../lib/freeSheet'
import { useClampPage, useDebounced, useMediaQuery } from '../lib/hooks'
import { buttonClass } from '../lib/ui'
import { toast } from '../lib/toast'
import { AutoDeleteAsk } from '../components/AutoDeleteChoice'
import { BudgetAsk } from '../components/BudgetChoice'
import { useBudgetChoice } from '../lib/budgetChoice'
import { AUTO_DELETE_OPTIONS, useAutoDeleteChoice, useFocusBack } from '../lib/autoDelete'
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
import { useVisibleSaves } from '../lib/visibleSaves'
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

const POINTER_DRAG = { activationConstraint: { distance: 4 } }
const KEY_DRAG = { coordinateGetter: sortableKeyboardCoordinates }

const unchanged = (was: object, is: object) => replaceEqualDeep(was, is) === was

function useSteady<T extends Record<string, (...args: never[]) => void>>(verbs: T): T {
  const latest = useRef(verbs)
  useLayoutEffect(() => {
    latest.current = verbs
  })
  const [steady] = useState(
    () => Object.fromEntries(Object.keys(verbs).map((name) => [name, (...args: never[]) => latest.current[name](...args)])) as T,
  )
  return steady
}

const DRAG_HELP = { draggable: 'Press Space to pick it up, the arrow keys to move it, Space to put it down, or Escape to cancel.' }

function inDroppedOrder(line: DownloadSections['line'], order: string[]): DownloadSections['line'] {
  const rank = new Map(order.map((id, i) => [id, i]))
  const at = (x: DownloadSections['line'][number], i: number) => (x.q && rank.get(lineId(x.q))) ?? order.length + i
  return line
    .map((x, i) => ({ x, r: at(x, i) }))
    .toSorted((a, b) => a.r - b.r)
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

const pcKey = (hash: string) => `pc:${hash}`
const episodesIn = (ds: Download[]) => ds.reduce((n, d) => n + Math.max(d.episodes.length, 1), 0)
const sizeOf = (ds: Download[]) => ds.reduce((n, d) => n + d.bytesOnDisk, 0)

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

function leftWords(rows: EpisodeRow[], err: unknown): string {
  const why = err instanceof Error ? err.message : 'something went wrong'
  const left = episodesIn(rows)
  return left > 1 ? `${episodeCount(left)} are still there. ${why.charAt(0).toUpperCase()}${why.slice(1)}` : why
}

const removeOne = (d: EpisodeRow) =>
  api.del(d.part ? `/api/downloads/${d.infoHash}/files/${d.part.fileIndex}` : `/api/downloads/${d.infoHash}`)

async function removeEach(rows: EpisodeRow[]) {
  const failures: { d: EpisodeRow; err: unknown }[] = []
  const waiting = [...rows]
  const one = async (d: EpisodeRow) => {
    try {
      await removeOne(d)
    } catch (err) {
      if (!(err instanceof ApiError && err.status === 404)) failures.push({ d, err })
    }
  }
  const sent: Promise<void>[] = []
  const sendRest = () => {
    for (const d of waiting.splice(0)) sent.push(one(d))
  }
  const leaving = () => {
    unloadingPage()
    sendRest()
  }
  window.addEventListener('pagehide', leaving)
  try {
    if (leavingPage()) sendRest()
    for (let d = waiting.shift(); d; d = waiting.shift()) await one(d)
    await Promise.all(sent)
  } finally {
    window.removeEventListener('pagehide', leaving)
  }
  return failures
}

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
          const failures = await removeEach(left)
          if (failures.length === 0) return
          left = failures.map((f) => f.d)
          removal.keys = left.map(rowKey)
          removal.message = removedWords(left)
          throw new Error(leftWords(left, failures[0].err))
        } finally {
          await qc.invalidateQueries({ queryKey: ['download-queue'] })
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
  const here = useVisibleSaves()
  const word = useDeviceWord()
  const navigate = useNavigate()
  const [params, setParams] = useSearchParams()
  const { sections } = useVisibleDownloads()
  const host = access.data?.host === true
  const asked = phone ? 'phone' : params.get('on')
  const chosen = asked === 'phone' || asked === 'pc' ? asked : null
  const phoneCount = here.saved.length + here.jobs.length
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
  const wide = useMediaQuery('(min-width: 64rem)')
  return (
    <div className="flex flex-col gap-4 lg:grid lg:grid-cols-[minmax(0,1fr)_20rem] lg:items-start lg:gap-8">
      {!wide && <div className="empty:hidden">{top}</div>}
      <div className="min-w-0">{list}</div>
      <div className={wide ? 'sticky top-22 max-h-[calc(100dvh-6.5rem)] space-y-4 overflow-y-auto scrollbar-thin' : undefined}>
        {wide && <div className="empty:hidden">{top}</div>}
        <div className="space-y-4 empty:hidden">{rest}</div>
      </div>
    </div>
  )
}

type Reach = 'away' | 'back' | 'unpaired' | 'refused'

async function askPc(): Promise<Reach> {
  const res = await fetchAuthed('/api/access', { cache: 'no-store', signal: AbortSignal.timeout(4000) }).catch(() => null)
  if (res?.ok) return 'back'
  if (res?.status === 401) return 'unpaired'
  if (res?.status !== 403) return 'away'
  const body = (await res.json().catch(() => null)) as { approval?: string } | null
  return body?.approval ? 'unpaired' : 'refused'
}

const REACH: Record<Reach, string> = {
  away: "Can't reach the PC. Saved episodes still play.",
  back: 'Back online',
  unpaired: 'This device lost its access to Yoru. Saved episodes still play.',
  refused: "The PC answers, but doesn't let this device in. Saved episodes still play.",
}

function useReachable() {
  const [state, setState] = useState<Reach>('away')
  const [checking, setChecking] = useState(false)
  const back = state === 'back'
  const check = async () => {
    const next = await askPc()
    setState(next)
    if (next === 'back') void sendWatched()
  }
  useEffect(() => {
    if (back) {
      const again = () => void (document.visibilityState === 'visible' && check())
      document.addEventListener('visibilitychange', again)
      return () => document.removeEventListener('visibilitychange', again)
    }
    const first = window.setTimeout(() => void check(), 0)
    const id = window.setInterval(() => void check(), 15_000)
    return () => {
      window.clearTimeout(first)
      window.clearInterval(id)
    }
  }, [back])
  const retry = () => {
    setChecking(true)
    void check().finally(() => setChecking(false))
  }
  return { state, back, checking, retry }
}

function OfflineDownloads() {
  const [side, setSide] = useState<Side>('phone')
  const here = useVisibleSaves()
  const watched = useWatched()
  const word = useDeviceWord()
  const reach = useReachable()
  const unsent = Object.values(watched).filter((w) => w.dirty).length
  const asked = useSearchParams()[0].get('to') ?? ''
  const wanted = /^\/[\w-]/.test(asked) ? asked : '/'
  const action =
    reach.back || reach.state === 'unpaired' ? (
      <Button variant="primary" onClick={() => window.location.assign(wanted)}>
        {reach.back ? 'Open Yoru' : 'Ask for access'}
      </Button>
    ) : (
      <Button onClick={reach.retry} disabled={reach.checking}>
        {reach.checking ? 'Trying…' : 'Try again'}
      </Button>
    )

  return (
    <div className="mx-auto w-full max-w-[1120px] space-y-4 px-4 pt-[max(1.5rem,env(safe-area-inset-top))] pb-16 sm:px-6">
      <PageHeader title="Downloads" />
      <div className="surface flex min-h-10 flex-wrap items-center justify-between gap-x-3 gap-y-2 py-2 pr-2 pl-4">
        <div role="status" className="min-w-0 text-sm">
          <p className="text-base-100">{REACH[reach.state]}</p>
          {(reach.back || unsent > 0) && (
            <p className="text-[13px] text-base-400">
              {reach.back
                ? 'Everything else is back.'
                : reach.state === 'away'
                  ? 'What you watch is sent to Yoru once it answers.'
                  : 'What you watch is sent to Yoru once this device has access.'}
            </p>
          )}
        </div>
        {action}
      </div>
      <SideSwitch side={side} onChange={setSide} word={word} phoneCount={here.saved.length + here.jobs.length} />
      {side === 'pc' ? (
        <section className="surface flex flex-col items-center gap-4 px-6 py-8 text-center">
          <p className="max-w-sm text-[15px] text-balance text-base-300">
            {reach.back
              ? 'The PC is back. Open Yoru to see its list.'
              : reach.state === 'away'
                ? "The PC is off or out of reach. Its list comes back when it's on."
                : 'Its list comes back once this device has access.'}
          </p>
          {!reach.back && reach.state === 'away' && (
            <p className="max-w-sm text-[13px] text-balance text-base-400">
              If Yoru's address changed, scan the code again under Settings › Phones and TVs on the PC.
            </p>
          )}
          {action}
        </section>
      ) : (
        <Columns
          list={<DeviceList offline back={reach.back} />}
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
  if (mode === 'keep2') return 'Deleted once two more are watched, or when the budget is full'
  return 'Cleared when the budget is full'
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
  const [folds, setFolds] = useState<ReadonlyMap<string, boolean>>(new Map())
  const [drawn, setDrawn] = useState<Record<string, number>>({})
  const [sort, setSort] = useSort()
  const [text, setText] = useState('')
  const [selecting, setSelecting] = useState(false)
  const [picked, setPicked] = useState<ReadonlySet<string>>(new Set())
  const [confirmPicked, setConfirmPicked] = useState(false)

  const { downloads, queue, items: visible, sections } = useVisibleDownloads()
  const { data, isPending, isError, error, refetch } = downloads
  const access = useAccess()
  const here = useSavedLists()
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
      .toSorted()
      .join(),
  )
  const isRevealed = useRevealed()
  const offers = useOffers()
  const removeLater = useRemoveLater()
  const takeNow = useMutation({
    mutationFn: (h: ReleaseHold) => api.post(`/api/releases/waiting/${h.animeId}/${h.episode}`),
    onSettled: () => refreshDownloads(qc),
  })
  const prefs = usePrefs()
  const setPref = useSetPref()
  const clock = useNow()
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
    mutationFn: ({ q }: { q: Queued; next?: Queued }) =>
      api.del(`/api/download/all/${q.animeId}?episode=${encodeURIComponent(q.epKey)}`),
    onSuccess: (_, { q, next }) => {
      done()
      if (q.torrent) return
      toast(`Removed ${q.title ?? 'it'} episode ${q.episode} from the queue`, 'info', {
        label: 'Undo',
        run: () => void putBack(q, next).catch(() => {}),
      })
    },
    onSettled: (_data, _err, { q }) =>
      void qc.invalidateQueries({ queryKey: ['download-queue'] }).finally(() => leaving.current.delete(lineId(q))),
  })
  const leaving = useRef(new Set<string>())
  const leaveLine = (q: Queued) => {
    if (leaving.current.has(lineId(q))) return
    leaving.current.add(lineId(q))
    dequeue.mutate({ q, next: nextInLine(q) })
  }
  const putBack = async (q: Queued, next?: Queued) => {
    await (q.infoHash
      ? changeRelease.mutateAsync({
          animeId: q.animeId,
          episode: q.episode,
          infoHash: q.infoHash,
          title: q.release ?? '',
          inLine: q.state !== 'active',
        })
      : requeue.mutateAsync(q))
    if (next) {
      const target = { animeId: next.animeId, epKey: next.epKey }
      await arrange.mutateAsync({ animeId: q.animeId, epKey: q.epKey, action: 'before', target })
    }
    if (q.state === 'paused') await arrange.mutateAsync({ animeId: q.animeId, epKey: q.epKey, action: 'pause' })
  }
  const nextInLine = (q: Queued) => {
    const places = sections.line.flatMap((x) => (x.q ? [x.q] : []))
    const at = places.findIndex((x) => lineId(x) === lineId(q))
    return at < 0 ? undefined : places[at + 1]
  }

  const [picking, setPicking] = useState<{ animeId: number; episode: number; current?: string } | null>(null)
  const changeRelease = useMutation({
    mutationFn: (pick: { animeId: number; episode: number; infoHash: string; title: string; inLine?: boolean }) =>
      api.post('/api/download/release', pick),
    onSuccess: done,
  })

  const requeue = useMutation({
    mutationFn: (q: Queued) =>
      api.post('/api/download', { animeId: q.animeId, episode: q.episode }),
    onSuccess: done,
  })
  const retryAll = useMutation({
    mutationFn: async (qs: Queued[]) => {
      for (const animeId of new Set(qs.map((q) => q.animeId))) {
        await api.post('/api/download/episodes', {
          animeId,
          episodes: qs.filter((q) => q.animeId === animeId).map((q) => q.episode),
        })
      }
    },
    onSettled: done,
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
    useSensor(PointerSensor, POINTER_DRAG),
    useSensor(KeyboardSensor, KEY_DRAG),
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
      const failed = await removeEach(rows)
      if (failed.length === 0) return
      const left = failed.map((f) => f.d)
      throw Object.assign(new Error(leftWords(left, failed[0].err)), { rows: left })
    },
    onError: (err, rows) => {
      const left = (err as { rows?: EpisodeRow[] }).rows ?? rows
      toast(`Couldn't delete: ${err.message}`, 'error', {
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
  const removeRun = useMutation({
    mutationFn: async ({ animeId, rows }: { animeId: number; rows: LineRow[] }) => {
      const keys = rowQueued(rows).map((q) => `episode=${encodeURIComponent(q.epKey)}`)
      if (keys.length > 0) await api.del(`/api/download/all/${animeId}?${keys.join('&')}`)
    },
    onSuccess: (_, { rows }) => {
      const started = rowDownloads(rows)
      if (started.length > 0) remove.mutate(started)
    },
    onSettled: done,
  })

  const pauseResume = useMutation({
    mutationFn: async ({ d, paused }: { d: EpisodeRow; paused: boolean }) => {
      const verb = paused ? 'pause' : 'resume'
      if (!d.part) return api.post(`/api/downloads/${d.infoHash}/${verb}`)
      return api.post(`/api/downloads/${d.infoHash}/files/${d.part.fileIndex}/${verb}`)
    },
    onSettled: done,
  })
  const keep = useMutation({
    meta: { inline: true },
    mutationFn: ({ ds }: { ds: EpisodeRow[]; quiet?: boolean }) =>
      Promise.all(
        ds.map((d) =>
          api.post<{ infoHash: string; kept: boolean; fileIndex?: number }>(
            d.part
              ? `/api/downloads/${d.infoHash}/files/${d.part.fileIndex}/${d.kept ? 'unkeep' : 'keep'}`
              : `/api/downloads/${d.infoHash}/${d.kept ? 'unkeep' : 'keep'}`,
          ),
        ),
      ),
    onMutate: async ({ ds }) => {
      await qc.cancelQueries({ queryKey: ['downloads'] })
      for (const d of ds) setKept(qc, d.infoHash, !d.kept, d.part?.fileIndex)
    },
    onError: (err, { ds, quiet }) => {
      for (const d of ds) setKept(qc, d.infoHash, d.kept, d.part?.fileIndex)
      toast(`Couldn't change what is kept: ${err.message}`, 'error', {
        label: 'Try again',
        run: () => keep.mutate({ ds, quiet }),
      })
    },
    onSuccess: (res, { ds, quiet }) => {
      res.forEach((r) => setKept(qc, r.infoHash, r.kept, r.fileIndex))
      if (!quiet) sayKept(ds)
    },
    onSettled: done,
  })
  const sayKept = (ds: EpisodeRow[]) => {
    const one = ds.length === 1 ? ds[0] : null
    const what = one ? downloadLabel(one) : episodeCount(episodesIn(ds))
    const was = ds.some((d) => d.kept)
    const undo = {
      label: 'Undo',
      run: () => keep.mutate({ ds: ds.map((d) => ({ ...d, kept: !was })), quiet: true }),
    }
    if (was) {
      toast(`Stopped keeping ${what}. ${one ? 'It' : 'They'} can be deleted again to free space.`, 'info', undo)
      return
    }
    const stays = one ? 'It stays until you remove it.' : 'They stay until you remove them.'
    const goes = one ? 'It is still deleted once watched.' : 'They are still deleted once watched.'
    toast(`Kept ${what}. ${keptGo ? goes : stays}`, 'info', undo)
  }
  const keepNow = (ds: EpisodeRow[]) => {
    if (ds.length > 0) keep.mutate({ ds })
  }

  const reload = () => {
    void refetch()
    void queue.refetch()
  }

  const queued = queue.data?.items ?? []
  const holdItems = holds.data?.items ?? []

  const { active, ahead, loose, finished, searching, failed } = sections
  const line = dropped ? inDroppedOrder(sections.line, dropped) : sections.line
  const words = text.trim().toLowerCase()
  const shows = new Set(
    [...active, ...ahead, ...finished, ...searching, ...failed, ...line.map((x) => x.d ?? x.q)].map((x) => x.animeId),
  )
  const waiting = line.length
  const nextUp = line.find((x) => x.q?.state === 'pending' && (x.q.retryAt ?? 0) <= clock)?.q
  const lineIds = line.flatMap((x) => (x.q ? [lineId(x.q)] : []))
  const waitingRows = inRuns(
    line.map((x, i): LineRow => (x.d ? { d: x.d, entry: x.q, position: i + 1 } : { q: x.q, position: i + 1 })),
    'waiting',
  ).filter((r) => !words || rowMatches(r, words))
  const failedRows = inRuns(
    failed.map((q) => ({ q })),
    'failed',
  )
  const isFolded = (r: Run) => {
    const own = r.rows.map((x) => folds.get(foldKey(r.section, x)))
    return own.every((shut) => shut) || (own.length > LONG_RUN && !own.includes(false))
  }
  const toggleRun = (r: Run) => {
    const shut = isFolded(r)
    const here = new Set([...waitingRows, ...failedRows].flatMap((x) => ('run' in x ? x.rows.map((y) => foldKey(x.section, y)) : [])))
    const next = new Map([...folds].filter(([key]) => here.has(key)))
    for (const x of r.rows) next.set(foldKey(r.section, x), !shut)
    setFolds(next)
  }
  const drawnRows = (r: Run) => r.rows.slice(0, drawn[r.run] ?? RUN_STEP)
  const dropRuns = new Map<string, string[]>()
  const dropIds = waitingRows.flatMap((r) => {
    const ids = rowLineIds('run' in r ? (isFolded(r) ? r.rows : drawnRows(r)) : [r])
    if (!('run' in r) || !isFolded(r) || ids.length === 0) return ids
    dropRuns.set(r.run, ids)
    return [r.run]
  })
  const dropKey = dropIds.join('\n')
  const dropOrder = useMemo(() => (dropKey ? dropKey.split('\n') : []), [dropKey])
  const landing = (dragged: string, over: string) => {
    const onto = dropRuns.get(over) ?? [over]
    const after = lineIds.indexOf(onto[0]) > lineIds.indexOf(dragged)
    return { after, target: after ? onto[onto.length - 1] : onto[0] }
  }
  const said = (id: string, over = id) => {
    const { target } = landing(id, over)
    const q = line.find((x) => x.q && lineId(x.q) === id)?.q
    const place = line.findIndex((x) => x.q && lineId(x.q) === target) + 1
    return { name: q ? `${q.title ?? 'The show'} episode ${q.episode}` : 'The episode', place: `${ordinal(place)} in line` }
  }
  const announcements: Announcements = {
    onDragStart: ({ active: a }) => {
      const { name, place } = said(String(a.id))
      return `Picked up ${name}, ${place}.`
    },
    onDragOver: ({ active: a, over }) => {
      if (!over) return undefined
      const { name, place } = said(String(a.id), String(over.id))
      return `${name}, now ${place}.`
    },
    onDragEnd: ({ active: a, over }) => {
      const { name, place } = said(String(a.id), over ? String(over.id) : undefined)
      return `${name} put down, ${place}.`
    },
    onDragCancel: ({ active: a }) => {
      const { name, place } = said(String(a.id))
      return `${name} not moved, ${place}.`
    },
  }
  const moveInLine = (animeId: number, epKey: string, action: string) => {
    const fromAt = lineIds.indexOf(lineId({ animeId, epKey }))
    const toAt = { up: fromAt - 1, down: fromAt + 1, bottom: lineIds.length - 1 }[action]
    if (fromAt < 0 || toAt === undefined || toAt < 0 || toAt >= lineIds.length) {
      arrange.mutate({ animeId, epKey, action })
      return
    }
    const drop = ++drops.current
    setDropped(arrayMove(lineIds, fromAt, toAt))
    arrange.mutate({ animeId, epKey, action, drop })
  }
  const onDragEnd = ({ active: dragged, over }: DragEndEvent) => {
    if (!over || dragged.id === over.id) return
    const fromAt = lineIds.indexOf(String(dragged.id))
    const { after, target } = landing(String(dragged.id), String(over.id))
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
  const all: Row[] = [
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
    ...(failed.length > 0 ? [{ group: 'Failed', ...(failed.length > 1 && { retry: true as const }) }] : []),
    ...failedRows,
    ...(loose.length > 0
      ? [
          {
            group: 'Half downloads',
            meta: bytes(sizeOf(loose)),
            note: "They belong to no episode, so they can't be played. Remove them to free the space.",
          },
        ]
      : []),
    ...loose.map((d) => ({ d })),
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
  const rows = words ? searchRows(all, words) : all

  const choosable = finished.filter((d) => !d.pinned)
  const chosen = choosable.filter((d) => picked.has(d.key))
  const inView = words ? new Set(rows.flatMap((r) => ('d' in r ? [r.d.key] : 'show' in r ? r.show.items.map((d) => d.key) : []))) : null
  const outOfView = inView ? episodesIn(chosen.filter((d) => !inView.has(d.key))) : 0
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
    if (!confirmPicked && (episodesIn(chosen) > 5 || wholeShow || outOfView > 0)) return setConfirmPicked(true)
    removeLater(chosen)
    stopSelecting()
  }

  const verbs = useSteady<RowVerbs>({
    arrange: (animeId, epKey, action) =>
      action === 'now' ? now.mutate({ animeId, epKey }) : moveInLine(animeId, epKey, action),
    changeRelease: (animeId, episode, current) => setPicking({ animeId, episode, current }),
    retry: (q) => requeue.mutate(q),
    leaveLine,
    confirm: setConfirmRemove,
    keep: keepNow,
    remove: (rows) => remove.mutate(rows),
    removeLater,
    pauseResume: (d, paused = !d.paused) => pauseResume.mutate({ d, paused }),
    toggle,
    toggleShow,
    openBothParts: (animeId) => setOpenShows((open) => new Set([...open, `kept-${animeId}`, `passing-${animeId}`])),
    save: (ds) => {
      if (cannotSave()) navigate('/saved')
      else
        saveEpisodes(
          ds.flatMap((d) => d.episodes.map((e) => ({ animeId: d.animeId!, episode: Number(e) }))).filter((e) => e.episode > 0),
        )
    },
  })
  const actions: RowActions = {
    ...verbs,
    host,
    keptGo,
    word,
    lineLength: line.reduce((n, x, i) => (x.q || x.d?.queued ? i + 1 : n), 0),
    narrowed: !!words,
    picked: selecting ? picked : undefined,
    confirming: confirmRemove,
    removing: remove.isPending || removeRun.isPending,
    elsewhere,
  }
  const lookOf = (animeId: number | undefined, epKey: string | undefined): EpisodeLook | undefined => {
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
  }
  const videoLook = (d: EpisodeRow): EpisodeLook | undefined => {
    const all = d.episodes.map((e) => lookOf(d.animeId, e)).filter((l): l is EpisodeLook => !!l)
    const [first] = all
    if (!first) return undefined
    return {
      ...first,
      title: first.hidden ? undefined : sharedTitle(all.map((l) => l.title)),
      watched: all.every((l) => l.watched),
      percent: all.find((l) => l.percent > 0)?.percent ?? 0,
    }
  }
  const stopped = queuePaused || !!queue.data?.short || !!queue.data?.watching
  const deviceState = (d: Download): RowFacts['onDevice'] => {
    const keys = d.episodes.map((e) => savedKey(d.animeId ?? 0, Number(e)))
    if (keys.length > 0 && keys.every((k) => onDevice.has(k))) return 'saved'
    return keys.some((k) => savingHere.has(k)) ? 'saving' : 'none'
  }
  const factsOf = (d: EpisodeRow): RowFacts => ({
    look: d.oneVideo ? videoLook(d) : lookOf(d.animeId, d.episodes.length === 1 ? d.episodes[0] : undefined),
    start: d.oneVideo ? d.episodes.find((e) => !lookOf(d.animeId, e)?.watched) : undefined,
    watched: d.episodes.filter((e) => lookOf(d.animeId, e)?.watched).length,
    retry: retryNote(d.queued, stopped),
    held: d.episodes.length > 0 && d.episodes.every((e) => waitingKeys.has(`${d.animeId}-${e}`)),
    chosen: queued.find(
      (q) =>
        q.animeId === d.animeId &&
        d.episodes.includes(q.epKey) &&
        !!q.release &&
        q.state !== 'failed' &&
        q.infoHash?.toLowerCase() !== d.infoHash.toLowerCase(),
    )?.release,
    toggling: pauseResume.isPending && pauseResume.variables?.d.key === d.key,
    readied: d.paused && d.readiedUntil && !d.queued ? readiedNote(d.readiedUntil, d.bytesOnDisk, clock) : '',
    onDevice: elsewhere ? deviceState(d) : 'none',
  })
  const engine = data?.engine
  const notice = cx(card, 'flex items-center justify-between gap-3 px-4 py-3 text-sm text-base-200 max-sm:flex-wrap')

  const episodeRow = (r: LineRow, nested = false) => {
    if ('d' in r) {
      const { d, entry, position } = r
      const row = (sortable?: Sortable) => (
        <DownloadRow
          d={d}
          facts={factsOf(d)}
          position={position}
          next={!!entry && entry === nextUp}
          actions={actions}
          nested={nested}
          sortable={sortable}
        />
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
        next={q === nextUp}
        look={lookOf(q.animeId, q.epKey)}
        retry={retryNote(q, stopped)}
        actions={actions}
        nested={nested}
        sortable={sortable}
      />
    )
    return position != null ? (
      <LineSlot key={lineId(q)} id={lineId(q)}>
        {row}
      </LineSlot>
    ) : (
      <Fragment key={lineId(q)}>{row()}</Fragment>
    )
  }

  if (isError && !data) return <ErrorState error={error} retry={reload} />

  return (
    <div className="space-y-4">
      {((isError && data) || (queue.isError && (queue.data || rows.length > 0))) && <RefreshFailed retry={reload} />}

      {engine && (
        <div role="status" className={notice}>
          <p className="min-w-0">{engineWords(engine, queuePaused)}</p>
          {engine.adapter && host && (
            <LinkButton to={NETWORK_SETTING} size="sm" className="shrink-0">
              Network setting
            </LinkButton>
          )}
        </div>
      )}
      {!queuePaused && !engine && queue.data?.short && (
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
            Resume downloads
          </Button>
        </p>
      )}
      {!queuePaused && !engine && queue.data?.watching && sections.line.some((x) => x.q?.state === 'pending') && (
        <p role="status" className={notice}>
          Waiting until the episode being watched has downloaded, so it gets the whole connection.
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

      {(text !== '' || shows.size > 6) && (
        <SearchInput
          value={text}
          onChange={(e) => setText(e.target.value)}
          onClear={() => setText('')}
          placeholder="Search downloads"
          aria-label="Search downloads"
        />
      )}

      {isPending || queue.isPending ? (
        <Skeleton className="h-64 w-full" />
      ) : all.length === 0 && queue.isError && !queue.data ? (
        <ErrorState error={queue.error} retry={reload} />
      ) : words && rows.length === 0 ? (
        <Empty card title="No match in your downloads" action={<Button onClick={() => setText('')}>Show all</Button>} />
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
          accessibility={{ container: document.body, announcements, screenReaderInstructions: DRAG_HELP }}
        >
        <SortableContext items={dropOrder} strategy={verticalListSortingStrategy}>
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
                    r.pace ? (
                      <ValueMenu
                        aria-label="Downloads at once"
                        value={String(atOnce)}
                        onChange={(v) => setPref.mutate({ key: 'downloads.parallel', value: v })}
                        options={PACES}
                      />
                    ) : (
                      r.retry && (
                        <Button size="sm" onClick={() => retryAll.mutate(failed)} disabled={retryAll.isPending}>
                          {retryAll.isPending ? 'Trying…' : 'Try all again'}
                        </Button>
                      )
                    )
                  }
                />
              )
            if ('offer' in r)
              return (
                <li key={`offer-${r.offer.animeId}`} data-grow="row" className={cx(card, 'flex items-center gap-3 p-3')}>
                  <Poster src={r.offer.cover} />
                  <BetterCopyOffer offer={r.offer} className="min-w-0 flex-1" />
                </li>
              )
            if ('hold' in r)
              return (
                <HoldRow
                  key={`hold-${r.hold.animeId}-${r.hold.episode}`}
                  hold={r.hold}
                  look={lookOf(r.hold.animeId, String(r.hold.episode))}
                  pending={takeNow.isPending && takeNow.variables?.animeId === r.hold.animeId && takeNow.variables?.episode === r.hold.episode}
                  onNow={() => takeNow.mutate(r.hold)}
                />
              )
            if ('run' in r) {
              const open = !isFolded(r)
              return (
                <LineSlot key={r.run} id={r.run} still={open || !dropRuns.has(r.run)}>
                  {(sortable) => (
                    <RunCard
                      run={r}
                      open={open}
                      onToggle={() => toggleRun(r)}
                      onRemove={(rows) => removeRun.mutate({ animeId: r.animeId, rows })}
                      actions={actions}
                      sortable={sortable}
                    >
                      {open && drawnRows(r).map((x) => episodeRow(x, true))}
                      {r.rows.length > drawnRows(r).length && (
                        <li className="border-t border-line p-3 text-center">
                          <Button
                            size="sm"
                            onClick={() => setDrawn((was) => ({ ...was, [r.run]: drawnRows(r).length + RUN_STEP }))}
                          >
                            Show more
                          </Button>
                        </li>
                      )}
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
                  id={key}
                  show={r.show}
                  facts={r.show.items.map(factsOf)}
                  open={openShows.has(key)}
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
          notShown={outOfView}
          size={sizeOf(chosen)}
          from="the PC"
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
  | { group: string; meta?: string; note?: string; change?: string; pace?: true; retry?: true }
  | LineRow
  | Run
  | { show: Show; section: string }
  | { hold: ReleaseHold }
  | { offer: BetterCopy }

const LONG_RUN = 30
const RUN_STEP = 50

interface Run {
  run: string
  section: 'waiting' | 'failed'
  animeId: number
  title?: string
  cover?: string | null
  rows: LineRow[]
}

const rowShow = (r: LineRow) => ('d' in r ? r.d : r.q)

const rowQueued = (rows: LineRow[]) =>
  rows.flatMap((r) => {
    const q = 'q' in r ? r.q : r.entry
    return q ? [q] : []
  })

const rowDownloads = (rows: LineRow[]) =>
  rows.flatMap((r) => {
    const d = 'd' in r ? r.d : (r.q.torrent as EpisodeRow | undefined)
    return d ? [d] : []
  })

const rowLineIds = (rows: LineRow[]) => rowQueued(rows).map(lineId)

function rowNames(r: Row): (string | undefined)[] {
  if ('run' in r) return [r.title, ...r.rows.flatMap(rowNames)]
  if ('show' in r) return [r.show.title, ...r.show.items.map((d) => d.name)]
  if ('hold' in r) return [r.hold.title]
  if ('offer' in r) return [r.offer.title]
  if ('d' in r) return [r.d.title, r.d.name]
  if ('q' in r) return [r.q.title, r.q.release]
  return []
}

const rowMatches = (r: Row, words: string) => rowNames(r).some((name) => name?.toLowerCase().includes(words))

function searchRows(rows: Row[], words: string): Row[] {
  let above: Row[] = []
  return rows.flatMap((r): Row[] => {
    if ('tools' in r) above = [r]
    else if ('group' in r) above = [...above.filter((x) => 'tools' in x), { group: r.group }]
    else if (rowMatches(r, words)) {
      const found = [...above, r]
      above = []
      return found
    }
    return []
  })
}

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
  run: { run, section, animeId, title, cover, rows },
  open,
  onToggle,
  onRemove,
  actions,
  sortable,
  children,
}: {
  run: Run
  open: boolean
  onToggle: () => void
  onRemove: (rows: LineRow[]) => void
  actions: RowActions
  sortable?: Sortable
  children: ReactNode
}) {
  const name = title ?? `Anime ${animeId}`
  const removable = rows.filter((r) => !('d' in r && r.d.pinned))
  const got = sizeOf(rowDownloads(removable))
  const confirming = actions.confirming === run
  const from = rows[0].position
  const to = rows[rows.length - 1].position
  const place = !open && from != null && to != null ? ` · ${from} to ${to} in line` : ''
  return (
    <li ref={sortable?.ref} data-grow="row" style={sortable?.style} className={card}>
      <div className={cx('flex items-center gap-3 p-3', confirming && 'max-sm:flex-wrap')}>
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
        {removable.length > 0 && (
          <div className={confirming ? cx(rail, 'max-sm:order-1') : inlineRail}>
            {confirming ? (
              <ConfirmDelete
                label={`Remove ${episodeCount(removable.length)}${got > 0 ? ` · ${bytes(got)}` : ''}`}
                actions={actions}
                onDelete={() => {
                  actions.confirm(null)
                  onRemove(removable)
                }}
              />
            ) : (
              <MoreMenu
                label={`More for the ${section} episodes of ${name}`}
                title={name}
                detail={episodeCount(rows.length)}
                className={menuClass}
                items={[
                  {
                    label: `Remove ${episodeCount(removable.length)} from queue`,
                    danger: true,
                    run: () => actions.confirm(run),
                  },
                ]}
              />
            )}
          </div>
        )}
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
      {open && (
        <ul data-grow="row" aria-label={name}>
          {children}
        </ul>
      )}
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
  look,
  pending,
  onNow,
}: {
  hold: ReleaseHold
  look?: EpisodeLook
  pending: boolean
  onNow: () => void
}) {
  const now = useNow()
  const title = hold.title || `Anime ${hold.animeId}`
  const spoiler = spoilerItem(hold.animeId, look)
  return (
    <li data-grow="row" className={cx(card, 'p-3')}>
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
          <Button
            size="sm"
            onClick={onNow}
            disabled={pending}
            aria-label={`Download now: ${title} episode ${hold.episode}`}
            title="Take the best release there is"
          >
            Download now
          </Button>
          {spoiler && (
            <MoreMenu
              label={`More for ${title} episode ${hold.episode}`}
              title={`Episode ${hold.episode} · ${title}`}
              className={menuClass}
              items={[spoiler]}
            />
          )}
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

type RowVerbs = {
  changeRelease: (animeId: number, episode: number, current?: string) => void
  retry: (q: Queued) => void
  leaveLine: (q: Queued) => void
  confirm: (key: string | null) => void
  keep: (ds: EpisodeRow[]) => void
  remove: (rows: EpisodeRow[]) => void
  removeLater: (ds: EpisodeRow[]) => void
  pauseResume: (d: EpisodeRow, paused?: boolean) => void
  arrange: (animeId: number, epKey: string, action: 'now' | 'up' | 'down' | 'bottom' | 'pause' | 'resume') => void
  toggle: (ds: EpisodeRow[], on: boolean) => void
  toggleShow: (key: string) => void
  openBothParts: (animeId: number) => void
  save: (ds: Download[]) => void
}

interface RowActions extends RowVerbs {
  host: boolean
  keptGo: boolean
  word: 'phone' | 'device'
  picked?: ReadonlySet<string>
  confirming: string | null
  removing: boolean
  lineLength: number
  narrowed: boolean
  elsewhere: boolean
}

interface RowFacts {
  look?: EpisodeLook
  start?: string
  watched: number
  retry: string
  held: boolean
  chosen?: string
  toggling: boolean
  readied: string
  onDevice: 'none' | 'saving' | 'saved'
}

function lineItems(animeId: number, epKey: string, position: number | undefined, actions: RowActions, withNow = false): MoreItem[] {
  if (position == null) return []
  const last = position >= actions.lineLength
  return [
    ...(withNow ? [{ label: 'Download now', divider: true, run: () => actions.arrange(animeId, epKey, 'now') }] : []),
    ...(actions.narrowed
      ? []
      : [
          { label: 'Move up', disabled: position <= 1, divider: !withNow, run: () => actions.arrange(animeId, epKey, 'up') },
          { label: 'Move down', disabled: last, run: () => actions.arrange(animeId, epKey, 'down') },
        ]),
    {
      label: 'Move to bottom',
      disabled: last,
      divider: actions.narrowed && !withNow,
      run: () => actions.arrange(animeId, epKey, 'bottom'),
    },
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

function deviceItem(ds: Download[], on: RowFacts['onDevice'][], actions: RowActions): MoreItem | null {
  const canGo = (d: Download) => d.percent >= 100 && !!d.animeId && d.episodes.some((e) => Number(e) > 0)
  const ready = ds.filter(canGo)
  if (!actions.elsewhere || ready.length === 0) return null
  const states = on.filter((_, i) => canGo(ds[i]))
  const left = ready.filter((_, i) => states[i] === 'none')
  if (left.length === 0) return { label: `${states.includes('saving') ? 'Saving to' : 'On'} this ${actions.word}`, to: '/saved' }
  const count = episodesIn(left)
  const words = left.length === ready.length ? (count > 1 ? ` all ${count}` : '') : ` the other ${count > 1 ? episodeCount(count) : 'episode'}`
  return { label: `Save${words} to this ${actions.word}`, run: () => actions.save(left) }
}

const ShowRows = memo(function ShowRows({
  id,
  show,
  facts,
  open,
  actions,
}: {
  id: string
  show: Show
  facts: RowFacts[]
  open: boolean
  actions: RowActions
}) {
  const confirmKey = `show-${id}`
  const onToggle = () => actions.toggleShow(id)
  const name = show.title ?? `Anime ${show.animeId}`
  const episodes = episodesIn(show.items)
  const size = sizeOf(show.items)
  const allKept = show.items.every((d) => d.kept)
  const removable = show.items.filter((d) => !d.pinned)
  const picked = actions.picked
  const savedHere = facts.every((f) => f.onDevice === 'saved')
  const keepAll = () => {
    if (open) actions.openBothParts(show.animeId)
    actions.keep(show.items.filter((d) => d.kept === allKept))
  }
  const items = [
    deviceItem(
      show.items,
      facts.map((f) => f.onDevice),
      actions,
    ),
    {
      label: allKept ? 'Stop keeping all' : 'Keep all',
      run: keepAll,
    },
    removable.length > 0 && {
      label: `Remove ${episodeCount(episodesIn(removable))}`,
      danger: true,
      divider: true,
      run: () => actions.confirm(confirmKey),
    },
  ].filter((item): item is MoreItem => !!item)

  const playing = show.items.some((d) => d.pinned)
  const roomy = playing || savedHere || actions.confirming === confirmKey
  const watched = facts.reduce((n, f) => n + f.watched, 0)

  return (
    <li data-grow="row" className={cx(card, 'overflow-hidden')}>
      <div className={cx('flex items-center gap-3 p-3', roomy && 'max-sm:flex-wrap')}>
        {picked ? (
          <CheckBox
            checked={removable.length > 0 && removable.every((d) => picked.has(d.key))}
            mixed={removable.some((d) => picked.has(d.key))}
            onChange={(on) => actions.toggle(removable, on)}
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
        {!picked && (
          <div className={roomy ? cx(rail, 'max-sm:order-1') : inlineRail}>
            {playing && <Badge tone="accent">Playing</Badge>}
            {savedHere && <Badge tone="success">On this {actions.word}</Badge>}
            <button
              onClick={keepAll}
              aria-pressed={allKept}
              aria-label="Keep all"
              title={allKept ? 'All kept. Click to stop keeping them' : `Keep every episode until ${actions.keptGo ? 'watched' : 'you remove it'}`}
              className={cx(keepButton(allKept), 'max-sm:hidden')}
            >
              <KeepGlyph filled={allKept} />
            </button>
            {actions.confirming === confirmKey ? (
              <ConfirmDelete
                label={`Remove ${episodeCount(episodesIn(removable))} · ${bytes(sizeOf(removable))}`}
                actions={actions}
                onDelete={() => {
                  actions.confirm(null)
                  actions.removeLater(removable)
                }}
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
        <ul data-grow="row">
          {show.items.map((d, i) => (
            <DownloadRow key={d.key} d={d} facts={facts[i]} actions={actions} nested groupKept={allKept} />
          ))}
        </ul>
      )}
    </li>
  )
}, unchanged)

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

function progressWords(d: EpisodeRow, held: boolean, mbps: number | undefined, next: boolean, readied: string): string {
  const pct = `${wholePercent(d.percent)}%`
  if (waitsForEngine(d)) return `Waiting · ${pct}`
  if (d.checking) return `Checking the file · ${pct}`
  if (readied) return readied.charAt(0).toUpperCase() + readied.slice(1)
  if (d.paused && held) return `${next ? 'Next up' : 'Waiting its turn'} · ${pct}`
  if (d.paused) return `Paused · ${pct}`
  if (d.after) return `Next in this pack, after episode ${d.after} · ${pct}`
  if (unanswered(d)) return `Looking for people sharing this release · ${pct}`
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

const DownloadRow = memo(function DownloadRow({
  d,
  facts: { look, start, watched, retry, held, chosen, toggling, readied, onDevice },
  position,
  next = false,
  actions,
  nested = false,
  groupKept = false,
  sortable,
}: {
  d: EpisodeRow
  facts: RowFacts
  position?: number
  next?: boolean
  actions: RowActions
  nested?: boolean
  groupKept?: boolean
  sortable?: Sortable
}) {
  const facts = releaseFacts(d)
  const factsId = useId()
  const unfinished = d.percent < 100
  const unit = useSpeedUnit()
  const numbers =
    d.episodes.length > 0 && `${d.episodes.length > 1 ? 's' : ''} ${d.oneVideo ? episodeSpan(d.episodes) : d.episode}`
  const waiting = !!d.paused && held
  const loose = unfinished && !!d.paused && !d.pinned && !d.animeId && d.episodes.length === 0
  const wide = useMediaQuery('(min-width: 40rem)')
  const waits = waitsForEngine(d)
  const interrupted = waits && d.queued?.state === 'active'
  const inLine =
    d.queued && d.animeId && position != null && !interrupted ? { animeId: d.animeId, epKey: d.queued.epKey } : undefined
  const pauseTitle = waiting
    ? 'Pause this one. It keeps its place in line.'
    : !d.paused
      ? 'Pause this one. The next in line starts; "Pause all" stops everything.'
      : d.queued?.state === 'paused'
        ? 'Resume this one. It goes back in line, in its place.'
        : 'Resume this one'
  const first = Number(d.episodes[0])
  const name = `${d.title ?? d.name}${numbers ? ` episode${numbers}` : ''}`
  const onPhone = !unfinished && onDevice === 'saved'
  const onHost = useAccess().data?.host === true
  const one = d.episodes.length === 1 || d.oneVideo ? d.episodes[0] : undefined
  const play = d.animeId && first > 0 ? `/watch/${d.animeId}/${start ?? first}` : undefined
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
    deviceItem([d], [onDevice], actions),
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
  const choosing = !!actions.picked && !unfinished
  const art = (to?: string) =>
    nested && !one ? null : (
      <RowArt animeId={d.animeId} epKey={one} look={look} cover={d.cover} nested={nested} big={unfinished} play={to} name={name} />
    )
  const partly = look && look.percent > 0 ? `${Math.max(1, Math.round(look.percent))}% watched` : ''
  const some = d.oneVideo && watched > 0 ? `${watched} of ${d.episodes.length} watched` : ''
  const seen = look?.watched ? 'Watched' : some || partly
  const together = d.oneVideo ? `${d.episodes.length === 2 ? 'Both' : `All ${d.episodes.length}`} in one video` : ''
  const progress = unfinished && (
    <>
      <p className="mt-1 text-[13px] font-medium text-base-100 tabular-nums">
        {progressWords(d, held, d.paused ? undefined : d.mbps, next, readied)}
      </p>
      <p className="text-[13px] text-base-400 tabular-nums">
        {[
          `${bytes(d.bytesOnDisk)} of ${bytes(d.totalBytes)}`,
          !d.paused && d.mbps ? speed(d.mbps, unit) : '',
          !d.paused && d.peers ? `${d.peers} ${d.peers === 1 ? 'peer' : 'peers'}` : '',
          together,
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
      {facts.length === 0 && d.title && !look?.hidden && (numbers || !nested) && (
        <p className="line-clamp-3 text-xs [overflow-wrap:anywhere] text-base-500">{d.name}</p>
      )}
      {chosen && (
        <p className="line-clamp-3 text-[13px] [overflow-wrap:anywhere] text-accent-300" title={chosen}>
          Changing to: {chosen}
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
        <p id={factsId} className="mt-0.5 text-[13px] text-base-400 tabular-nums">
          {seen && <span className={look?.watched ? 'text-emerald-300' : 'text-accent-300'}>{seen} · </span>}
          {[together, ...facts, bytes(d.bytesOnDisk)].filter(Boolean).join(' · ')}
        </p>
      )}
    </div>
  )

  return (
    <li
      ref={sortable?.ref}
      data-grow="row"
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
              checked={!d.pinned && !!actions.picked?.has(d.key)}
              onChange={(on) => actions.toggle([d], on)}
              disabled={d.pinned}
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
            aria-describedby={factsId}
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
                aria-label={`Download now: ${name}`}
                title="Download now, alongside whatever is already downloading"
                className={iconButton}
              >
                <FrontGlyph />
              </button>
            )}

            {unfinished && !d.checking && (
              <button
                onClick={() => actions.pauseResume(d, !d.paused || waiting)}
                disabled={!!d.waiting || toggling}
                aria-label={`${d.paused && !waiting && !waits ? 'Resume download' : 'Pause download'}: ${name}`}
                title={d.waiting ? 'Works again once downloads carry on' : pauseTitle}
                className={cx(iconButton, d.waiting && 'opacity-40')}
              >
                {d.paused && !waiting && !waits ? <PlayGlyph /> : <PauseGlyph />}
              </button>
            )}

            {loose && (
              <Button size="sm" onClick={() => actions.removeLater([d])} aria-label={`Remove ${name}`}>
                Remove
              </Button>
            )}

            {!loose && !(nested && groupKept) && (
              <button
                onClick={() => actions.keep([d])}
                aria-pressed={d.kept}
                aria-label={`Keep ${name}`}
                title={
                  d.kept
                    ? `Kept ${actions.keptGo ? 'until watched' : `until you remove ${d.episodes.length > 1 ? 'them' : 'it'}`}. Click to stop keeping ${
                        d.episodes.length > 1 ? `all ${d.episodes.length} episodes` : 'it'
                      }.`
                    : `Keep${d.episodes.length > 1 ? ` all ${d.episodes.length} episodes` : ''} until ${
                        actions.keptGo ? 'watched' : `you remove ${d.episodes.length > 1 ? 'them' : 'it'}`
                      }.`
                }
                className={keepButton(d.kept)}
              >
                <KeepGlyph filled={d.kept} />
              </button>
            )}

            <MoreMenu
              label={`More for ${name}`}
              title={numbers ? `Episode${numbers} · ${d.title ?? d.name}` : d.title ?? d.name}
              detail={look?.hidden ? facts.join(' · ') || undefined : d.name}
              className={menuClass}
              items={items}
            />
          </div>
        )}
      </div>
      {unfinished && <ProgressBar value={d.percent} className="mt-2" label="Downloaded" />}
    </li>
  )
}, unchanged)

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
    <li data-grow="row" className="px-1 pt-3 first:pt-0">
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

const QueueRow = memo(function QueueRow({
  q,
  look,
  retry,
  position,
  next = false,
  actions,
  nested = false,
  sortable,
}: {
  q: Queued
  look?: EpisodeLook
  retry: string
  position?: number
  next?: boolean
  actions: RowActions
  nested?: boolean
  sortable?: Sortable
}) {
  const key = `q-${q.animeId}-${q.epKey}`
  const got = q.torrent
  const wide = useMediaQuery('(min-width: 40rem)')
  const title = q.title ?? `Anime ${q.animeId}`
  const name = `${title} episode ${q.episode}`
  const failed = q.state === 'failed'
  const picked = got
    ? look?.hidden
      ? releaseFacts(got as EpisodeRow).join(' · ')
      : got.name
    : q.release
      ? `Chosen: ${q.release}`
      : look?.hidden
        ? ''
        : q.found
  const confirming = !!got && actions.confirming === key
  const inLine = position != null && (q.state === 'pending' || q.state === 'paused')
  const onNow = () => actions.arrange(q.animeId, q.epKey, 'now')
  const onChangeRelease = () => actions.changeRelease(q.animeId, q.episode, q.infoHash)
  const askRemove = () => (got ? actions.confirm(key) : actions.leaveLine(q))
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
      data-grow="row"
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
          {q.state === 'paused' ? (
            <p className="text-[13px] text-base-400">Paused</p>
          ) : q.found ? (
            <p className="text-[13px] text-base-400">Found a release. Waiting for people sharing it.</p>
          ) : q.state === 'active' && !q.release ? (
            <p className="text-[13px] text-base-400">Finding a release…</p>
          ) : (
            inLine && next && <p className="text-[13px] font-medium text-base-200">Next up</p>
          )}
          {picked && (
            <p className="line-clamp-3 text-xs [overflow-wrap:anywhere] text-base-500" title={picked}>
              {picked}
            </p>
          )}
          {got && (
            <p className="mt-0.5 text-[13px] text-base-400 tabular-nums">
              <span className="font-medium text-base-100">{wholePercent(got.percent)}% · </span>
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
            <button onClick={() => actions.retry(q)} aria-label={`Try again: ${name}`} title="Try again" className={iconButton}>
              <RetryGlyph />
            </button>
          ) : (
            wide &&
            q.state !== 'active' && (
              <button
                onClick={onNow}
                aria-label={`Download now: ${name}`}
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
                actions.leaveLine(q)
                actions.remove([got as EpisodeRow])
              }}
            />
          ) : (
            wide && (
              <button
                onClick={askRemove}
                aria-label={`Remove from queue: ${name}`}
                title={got ? 'Remove from the queue and delete what it got' : 'Remove from the queue'}
                className={deleteButton}
              >
                <CrossGlyph />
              </button>
            )
          )}
          {items.length > 0 && (
            <MoreMenu label={`More for ${name}`} title={`Episode ${q.episode} · ${title}`} className={menuClass} items={items} />
          )}
        </div>
      </div>
      {got && <ProgressBar value={got.percent} className="mt-2" label="Downloaded" />}
    </li>
  )
}, unchanged)

function PcStorage({ host }: { host: boolean }) {
  const room = useDriveRoom()
  const { downloads, queue, items, sections } = useVisibleDownloads()
  const [freeing, setFreeing] = useFreeSheet()
  const info = room.data
  const used = sizeOf(items)
  const free = info?.away ? null : (info?.freeBytes ?? null)
  const total = info?.totalBytes ?? null
  const where = host && info?.drive ? `on ${info.drive}` : 'on the PC'
  const low = !!queue.data?.short || (free != null && (total ? free / total < LOW_SHARE : free < LOW_BYTES))
  const clearable = sizeOf(sections.finished.filter((d) => !d.kept && !d.pinned))
  const onDisk = downloads.data ? sizeOf(downloads.data.items) : null
  if (onDisk == null && free == null && !info?.away) return null
  const yoru = onDisk == null ? '' : used > 0 ? `Yoru ${bytes(used)}` : 'Nothing from Yoru yet'
  const space =
    free == null
      ? `${yoru} ${where}`
      : low
        ? `Space is running low: ${bytes(free)} free ${where}.${clearable > 0 ? ` Clear episodes you didn't keep to free ${bytes(clearable)}.` : ''}`
        : `${yoru ? `${yoru} · ` : ''}${bytes(free)} free ${where}`
  const line = info?.away
    ? host
      ? "The episodes drive isn't connected. Connect it to play and download again."
      : "The episodes drive isn't connected to the PC."
    : space
  return (
    <>
      <StorageCard
        used={used}
        other={total && free != null && onDisk != null ? Math.max(0, total - onDisk - free) : 0}
        free={free}
        total={total}
        line={line}
        low={low || !!info?.away}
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
    mutationFn: () => api.post<{ removed: number; freedBytes: number; failed?: number }>('/api/downloads/clear?scope=all'),
    onSuccess: ({ removed, freedBytes, failed = 0 }) => {
      if (failed === 0) {
        toast(removed === 0 ? 'Nothing was removed. What is left is kept or in use.' : `Freed ${bytes(freedBytes)}`, 'info')
        return
      }
      toast(`${failed} ${failed === 1 ? "download couldn't" : "downloads couldn't"} be removed. The rest are gone.`, 'error', {
        label: 'Try again',
        run: () => clearAll.mutate(),
      })
    },
    onSettled: () => {
      setConfirm(null)
      refreshDownloads(qc)
      onDone?.()
    },
  })
  const passing = sections.finished.filter((d) => !d.kept && !d.pinned)
  const failed = sections.failed.flatMap((q) => (q.torrent ? [q.torrent as EpisodeRow] : []))
  const started = [...sections.active, ...sections.held, ...sections.ahead, ...sections.loose, ...failed]
  const staying = new Set([...started, ...sections.finished].filter((d) => d.kept || d.pinned).map((d) => d.infoHash))
  const unfinished = started.filter((d) => !staying.has(d.infoHash))
  const whole = [...unfinished, ...passing.filter((d) => !staying.has(d.infoHash))]
  const shows = new Map<string, { title: string; items: EpisodeRow[] }>()
  for (const d of sections.finished) {
    const key = d.animeId ? `a${d.animeId}` : d.infoHash
    const show = shows.get(key) ?? { title: d.title ?? d.name, items: [] }
    show.items.push(d)
    shows.set(key, show)
  }
  const biggest = [...shows.entries()].toSorted((a, b) => sizeOf(b[1].items) - sizeOf(a[1].items))

  const nothingPassing =
    sections.finished.length === 0
      ? 'Nothing finished to clear'
      : sections.finished.some((d) => !d.kept)
        ? 'Nothing to clear while it plays'
        : 'Nothing to clear: the rest are kept'

  const clearNotKept = () => {
    removeLater(passing)
    onDone?.()
  }

  return (
    <ul className="divide-y divide-line px-3">
      <FreeRow
        title="Not kept"
        detail={passing.length > 0 ? `${episodeCount(episodesIn(passing))} · ${bytes(sizeOf(passing))}` : nothingPassing}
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
          detail={`${episodeCount(episodesIn(whole))} · ${bytes(sizeOf(whole))} so far`}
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

const BUDGETS = [5, 10, 20, 40, 80].map((gb) => ({ value: String(gb * 1024 ** 3), label: bytes(gb * 1024 ** 3) }))

function PcSettings() {
  const prefs = usePrefs()
  const setPref = useSetPref()
  const { sections } = useVisibleDownloads()
  const effective = prefs.data?.effective
  const mode = effective?.['cache.autodelete'] || 'off'
  const budget = effective?.['cache.budget_bytes'] ?? ''
  const room = useDriveRoom()
  const passing = room.data?.bytes ?? sizeOf(sections.finished.filter((d) => !d.kept))
  const set = (key: string, value: string) => setPref.mutate({ key, value })
  const budgetChoice = useBudgetChoice(budget, (v) => set('cache.budget_bytes', v))
  const custom = useCustomValue({
    value: budget,
    presets: BUDGETS,
    label: (v) => bytes(Number(v)),
    unit: 'GB',
    scale: 1024 ** 3,
    range: prefs.data?.ranges?.['cache.budget_bytes'],
    onChange: (v) => void budgetChoice.choose(v),
  })
  const deleteChoice = useAutoDeleteChoice(mode, (v) => set('cache.autodelete', v))
  const deleteSpot = useFocusBack(!!deleteChoice.asking)
  if (!prefs.data) {
    return (
      <PanelCard title="Auto tidy on the PC">
        {prefs.isError ? (
          <div className="flex flex-wrap items-center gap-2 text-[13px] text-base-400">
            <span>Couldn't load these settings.</span>
            <Button size="sm" onClick={() => void prefs.refetch()} disabled={prefs.isFetching}>
              {prefs.isFetching ? 'Trying…' : 'Try again'}
            </Button>
          </div>
        ) : (
          <Skeleton className="h-20 w-full" />
        )}
      </PanelCard>
    )
  }
  return (
    <PanelCard title="Auto tidy on the PC">
      <div ref={deleteSpot}>
        {deleteChoice.asking ? (
          <p className="text-sm text-base-100">Auto-delete watched</p>
        ) : (
          <ValueMenu
            row
            aria-label="Auto-delete watched"
            value={mode}
            onChange={(v) => void deleteChoice.choose(v)}
            options={AUTO_DELETE_OPTIONS}
          />
        )}
      </div>
      <AutoDeleteAsk choice={deleteChoice} />
      <div data-row className="space-y-2">
        <div data-control>
          <ValueMenu row aria-label="Budget" value={budget} onChange={custom.pick} options={custom.options} />
        </div>
        {budgetChoice.asking ? <BudgetAsk choice={budgetChoice} /> : custom.below}
        {Number(budget) > 0 && <ProgressBar value={(passing / Number(budget)) * 100} label="Budget in use" />}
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
  outranked?: boolean
}

interface FolderFiles {
  folder: string
  files: number
  first: number
  last: number
  left: number
}

interface SearchHit {
  id: number
  title: { romaji?: string; english?: string }
  coverImage?: { medium?: string }
  format?: string
  seasonYear?: number
  episodes?: number
}

const longEnough = (text: string) => new TextEncoder().encode(text.trim()).length >= 2

function AssignFile({ file, onDone }: { file: LocalFile; onDone: () => void }) {
  const qc = useQueryClient()
  const [term, setTerm] = useState(file.parsedTitle ?? '')
  const q = useDebounced(term, 300)
  const known = !!file.animeId
  const [picked, setPicked] = useState<SearchHit | null>(
    file.animeId ? { id: file.animeId, title: { romaji: file.showTitle, english: file.showTitle } } : null,
  )
  const [episode, setEpisode] = useState(file.episode ? String(file.episode) : known ? '' : '1')
  const romaji = usePrefs().data?.effective['display.titles'] === 'romaji'
  const searchable = longEnough(q)

  const results = useQuery({
    enabled: searchable && !picked,
    queryKey: ['search', q],
    queryFn: ({ signal }) =>
      api.get<{ results: SearchHit[] }>(`/api/search?q=${encodeURIComponent(q)}&limit=8`, signal),
    staleTime: 60_000,
  })

  const assign = useMutation({
    meta: { inline: true },
    mutationFn: (to: { animeId: number; episode: number }) => api.post('/api/local/assign', { id: file.id, ...to }),
    onSuccess: () => {
      refreshLocalFiles(qc)
      onDone()
    },
  })

  const number = useDebounced(episode, 300)
  const folder = useQuery({
    enabled: !!picked && Number(number) >= 1 && !file.missing,
    queryKey: ['localFolder', file.id, picked?.id, number],
    queryFn: ({ signal }) =>
      api.get<FolderFiles>(`/api/local/${file.id}/folder?anime=${picked!.id}&episode=${Number(number)}`, signal),
    placeholderData: keepPreviousData,
    staleTime: 0,
  })
  const assignFolder = useMutation({
    meta: { inline: true },
    mutationFn: (to: { animeId: number; episode: number }) => api.post<FolderFiles>(`/api/local/${file.id}/folder`, to),
    onSuccess: (done) => {
      if (picked) toast(`Matched ${done.files} files to ${name(picked)}`, 'info')
      refreshLocalFiles(qc)
      onDone()
    },
  })
  const saving = assign.isPending || assignFolder.isPending

  const name = ({ id, title }: SearchHit) =>
    (romaji ? title.romaji || title.english : title.english || title.romaji) || `Anime ${id}`

  return (
    <div className="mt-2 space-y-2 rounded-lg border border-base-850 bg-base-950/40 p-3">
      {picked ? (
        <div className="flex items-center gap-3">
          {picked.coverImage?.medium && (
            <img src={picked.coverImage.medium} alt="" className="h-12 w-8 rounded object-cover" />
          )}
          <p className="min-w-0 flex-1 truncate text-sm text-base-100">{name(picked)}</p>
          <button onClick={() => setPicked(null)} className="tap relative rounded px-1.5 text-xs text-base-400 hover:text-white pointer-coarse:min-h-11">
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
          {term.trim() !== '' && !longEnough(term) && <p className="text-xs text-base-500">Type at least 2 letters.</p>}
          {results.isPending && searchable && <Skeleton className="h-10 w-full" />}
          {results.isError && !results.data && (
            <p className="flex flex-wrap items-center gap-2 text-xs text-red-300">
              Couldn't search.
              <Button size="sm" onClick={() => void results.refetch()} disabled={results.isFetching}>
                {results.isFetching ? 'Trying…' : 'Try again'}
              </Button>
            </p>
          )}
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

      <div className="flex flex-wrap items-center gap-2">
        <label className="flex items-center gap-1.5 text-xs text-base-400">
          Episode
          <TextInput
            type="number"
            min={1}
            value={episode}
            onChange={(e) => setEpisode(e.target.value)}
            autoFocus={known}
            aria-label="Episode number"
            className="w-20"
          />
        </label>
        <button
          onClick={() => picked && assign.mutate({ animeId: picked.id, episode: Number(episode) })}
          disabled={!picked || Number(episode) < 1 || saving}
          className={buttonClass('primary', 'sm')}
        >
          {assign.isPending ? 'Saving…' : 'Save'}
        </button>
        {!!file.animeId && (
          <Button
            size="sm"
            variant="ghost"
            onClick={() => assign.mutate({ animeId: 0, episode: 0 })}
            disabled={saving}
          >
            Not this show
          </Button>
        )}
        {assign.isError && <span className="text-xs text-red-300">{assign.error.message}</span>}
      </div>
      {picked && folder.data && folder.data.files > 1 && (
        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-line pt-2">
          <p className="min-w-0 flex-1 basis-56 text-xs [overflow-wrap:anywhere] text-base-400">
            {folder.data.folder} has {folder.data.files} files like this one,{' '}
            {folder.data.first === folder.data.last
              ? `all episode ${folder.data.first}`
              : `episodes ${folder.data.first} to ${folder.data.last}`}
            .{folder.data.left > 0 && ` ${folder.data.left} more ${folder.data.left === 1 ? 'stays' : 'stay'} as before.`}
          </p>
          <Button
            size="sm"
            onClick={() => assignFolder.mutate({ animeId: picked.id, episode: Number(episode) })}
            disabled={saving || number !== episode || folder.isPlaceholderData}
          >
            {assignFolder.isPending ? 'Matching…' : 'Match the whole folder'}
          </Button>
          {assignFolder.isError && <span className="text-xs text-red-300">{assignFolder.error.message}</span>}
        </div>
      )}
    </div>
  )
}

export function LocalFiles() {
  const [params, setParams] = useSearchParams()
  const unmatchedOnly = params.get('unmatched') === '1'
  const missingOnly = !unmatchedOnly && params.get('missing') === '1'
  const page = Math.max(1, Math.floor(Number(params.get('page'))) || 1)
  const setPage = (next: number, replace = false) => {
    const to = new URLSearchParams(params)
    if (next > 1) to.set('page', String(next))
    else to.delete('page')
    setParams(to, { replace })
  }
  const setUnmatched = (v: boolean) => setParams(v ? { unmatched: '1' } : {}, { replace: true })
  const setMissing = (v: boolean) => setParams(v ? { missing: '1' } : {}, { replace: true })
  const qc = useQueryClient()
  const { data, isPending, isError, isPlaceholderData, error, refetch } = useQuery({
    queryKey: ['localFiles', unmatchedOnly, missingOnly, page],
    placeholderData: (before: Page<LocalFile> | undefined, from) =>
      from?.queryKey[1] === unmatchedOnly && from.queryKey[2] === missingOnly ? before : undefined,
    queryFn: () =>
      api.get<Page<LocalFile>>(
        `/api/local/files?perPage=100&page=${page}${unmatchedOnly ? '&unmatched=true' : ''}${missingOnly ? '&missing=true' : ''}`,
      ),
  })
  const stats = useQuery({
    queryKey: ['local'],
    queryFn: () => api.get<{ stats: { files: number; missing: number }; scanning?: boolean }>('/api/local'),
    refetchInterval: (q) => (q.state.data?.scanning ? 2000 : false),
  })
  const access = useAccess()
  const elsewhere = !!access.data && !access.data.host
  const missing = stats.data?.stats.missing ?? 0
  const scanning = !!stats.data?.scanning
  const wasScanning = useRef(scanning)
  useEffect(() => {
    if (wasScanning.current && !scanning) void qc.invalidateQueries({ queryKey: ['localFiles'] })
    wasScanning.current = scanning
  }, [scanning, qc])
  const nothing = (!unmatchedOnly && !missingOnly) || (!!stats.data && stats.data.stats.files + missing === 0)
  const forget = useMutation({
    mutationFn: () => api.post<{ forgotten: number }>('/api/local/forget'),
    onSuccess: () => {
      setMissing(false)
      void qc.invalidateQueries({ queryKey: ['local'] })
      void qc.invalidateQueries({ queryKey: ['localFiles'] })
    },
  })
  const [assigning, setAssigning] = useState<number | null>(null)
  const [forgetting, setForgetting] = useState(false)
  useClampPage(!isPlaceholderData && data?.items.length === 0, page, data?.total, 100, (to) => setPage(to, true))

  if (isError && !data) return <ErrorState error={error} retry={() => refetch()} />

  return (
    <div className="space-y-4">
      <PageHeader
        title="Local files"
        meta={data && data.items.length > 0 ? `${data.total} ${data.total === 1 ? 'file' : 'files'}` : undefined}
        actions={
          <>
            {missing > 0 &&
              (forgetting ? (
                <ConfirmInline
                  label={`Forget ${missing}`}
                  note="Takes them off this list, with any matches you set. No files are deleted."
                  onConfirm={() => forget.mutate(undefined, { onSettled: () => setForgetting(false) })}
                  onCancel={() => setForgetting(false)}
                  pending={forget.isPending}
                />
              ) : (
                <Button onClick={() => setForgetting(true)}>Forget {missing} missing</Button>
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

      {isError && data && <RefreshFailed retry={() => refetch()} />}

      {isPending || (data.items.length === 0 && (page > 1 || isPlaceholderData)) ? (
        <Skeleton className="h-64 w-full" />
      ) : data.items.length === 0 ? (
        nothing ? (
          <Empty
            title={scanning ? 'Scanning your folders' : 'No files scanned'}
            hint={
              scanning
                ? 'Files show up here once the scan is done.'
                : elsewhere
                  ? 'Folders are added on the computer Yoru runs on.'
                  : 'Add a folder in settings and run a scan to play anime you already have.'
            }
            icon={<FolderIcon />}
            action={
              scanning || elsewhere ? undefined : (
                <LinkButton to="/settings?tab=Library" variant="primary">
                  Add a folder
                </LinkButton>
              )
            }
          />
        ) : (
          <Empty
            title={unmatchedOnly ? 'Every file is matched' : 'No missing files'}
            hint={unmatchedOnly ? 'Nothing needs assigning by hand.' : 'The last scan found every file.'}
            icon={<FolderIcon />}
            action={<Button onClick={() => (unmatchedOnly ? setUnmatched(false) : setMissing(false))}>Show all files</Button>}
          />
        )
      ) : (
        <>
          <ul className="surface divide-y divide-line overflow-hidden">
            {data.items.map((f) => {
              const file = f.path.split(/[\\/]/).pop()
              const show = f.showTitle ?? `Anime ${f.animeId}`
              const open = assigning === f.id
              const change = open ? 'Cancel' : !f.animeId ? 'Assign' : f.episode ? 'Reassign' : 'Set the episode'
              return (
              <li key={f.id} className="p-2.5">
                <div className="flex items-center gap-3">
                  <div className="min-w-0 flex-1">
                    <p className="flex items-start gap-2 text-sm text-base-100">
                      <span className="line-clamp-3 [overflow-wrap:anywhere]">{file}</span>
                      {f.missing && <Badge tone="recap">Missing</Badge>}
                    </p>
                    <p className="mt-0.5 truncate text-xs text-base-500">
                      {f.showTitle && (
                        <span className="text-base-300">
                          {f.showTitle}
                          {f.episode ? ` · Episode ${f.episode}` : ' · no episode number'}
                          {' · '}
                        </span>
                      )}
                      {bytes(f.size)}
                      {f.resolution && ` · ${f.resolution}`}
                      {f.releaseGroup && ` · ${f.releaseGroup}`}
                    </p>
                    {f.outranked && (
                      <p className="mt-0.5 text-xs text-base-400">Play opens your other copy of this episode.</p>
                    )}
                  </div>
                  {f.animeId && !f.episode ? null : f.animeId ? (
                    <Link
                      to={`/watch/${f.animeId}/${f.episode}`}
                      aria-label={
                        f.missing ? `Find online: ${show} episode ${f.episode}` : `${playLabel(f.episode!, false)} of ${show}`
                      }
                      title={f.missing ? 'The file is gone, so this plays a release found online' : undefined}
                      className="inline-flex shrink-0 items-center rounded-md bg-base-800 px-2.5 py-1 text-xs text-base-100 hover:bg-base-700 pointer-coarse:min-h-11"
                    >
                      {f.missing ? 'Find online' : playLabel(f.episode!, false)}
                    </Link>
                  ) : (
                    <Badge tone="filler">Unmatched</Badge>
                  )}
                  <button
                    onClick={() => setAssigning(open ? null : f.id)}
                    aria-expanded={open}
                    aria-label={`${change}: ${file}`}
                    className={cx(
                      'shrink-0 rounded-md px-2.5 py-1 text-xs transition-colors hover:bg-base-800 pointer-coarse:min-h-11',
                      f.animeId && !f.episode && !open
                        ? 'text-amber-300 hover:text-amber-200'
                        : 'text-base-300 hover:text-white',
                    )}
                  >
                    {change}
                  </button>
                </div>
                {open && (
                  <div data-grow="row">
                    <AssignFile file={f} onDone={() => setAssigning(null)} />
                  </div>
                )}
              </li>
              )
            })}
          </ul>
          <Pager page={page} hasMore={data.hasMore} last={Math.max(page, Math.ceil(data.total / 100))} onPage={setPage} />
        </>
      )}
    </div>
  )
}
