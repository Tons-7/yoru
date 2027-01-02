import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { copyText } from './downloads'
import { follow, jumpMeant } from './seekIntent'
import { readKey, writeKey } from './storage'
import { toast } from './toast'
import { getSleep, justAsked } from './watching'

export interface TogetherLink {
  base: string
  code: string
  key: string
  href: string
}

export function parseTogether(text: string): TogetherLink | null {
  const m = /(https?:\/\/[^\s/]+)\/together\/([a-z0-9]{6})\?k=([A-Za-z0-9_-]+)/.exec(text)
  return m ? { base: m[1], code: m[2], key: m[3], href: m[0] } : null
}

export interface RoomState {
  playing: boolean
  position: number
  at: number
  animeId: number
  episode: number
  infoHash?: string
  audio?: 'sub' | 'dub'
  waiting: boolean
}

export interface RoomPick {
  id: number
  member: string
  by: string
  animeId: number
  episode: number
  title: string
}

export interface RoomMember {
  id: string
  name: string
  host?: boolean
  ready: boolean
  connected: boolean
  browsing?: boolean
  avatar?: string
}

export interface RoomView {
  code: string
  title: string
  ask: boolean
  wait: boolean
  anyone?: boolean
  picks?: RoomPick[]
  said?: number
  state: RoomState
  members: RoomMember[]
}


export interface Reactor {
  member: string
  name: string
}

export interface LineReact {
  emoji: string
  by: Reactor[]
}

export interface RoomQuote {
  id: number
  from: string
  member: string
  text: string
}

export interface RoomLine {
  id: number
  kind: 'chat' | 'react' | 'event'
  from?: string
  member?: string
  text: string
  ref?: number
  reacts?: LineReact[]
  reply?: RoomQuote
}

const EMOJI = String.raw`(?:\p{RI}\p{RI}|[#*0-9]\uFE0F?\u20E3|(?![©®™])\p{ExtPict}(?:\uFE0F|\p{EMod})?[\u{E0020}-\u{E007F}]*(?:\u200D\p{ExtPict}(?:\uFE0F|\p{EMod})?)*)`
const ONLY_EMOJI = new RegExp(String.raw`^(?:${EMOJI}\s*){1,30}$`, 'u')

export const onlyEmoji = (text: string) => text.length <= 300 && ONLY_EMOJI.test(text)

function toggleReact(reacts: LineReact[], emoji: string, me: Reactor): LineReact[] {
  const r = reacts.find((x) => x.emoji === emoji)
  if (!r) return [...reacts, { emoji, by: [me] }]
  const by = r.by.some((b) => b.member === me.member) ? r.by.filter((b) => b.member !== me.member) : [...r.by, me]
  return by.length ? reacts.map((x) => (x === r ? { ...x, by } : x)) : reacts.filter((x) => x !== r)
}

export interface Seat {
  member: string
  token: string
  invite?: string
}

const api = (link: TogetherLink, path: string, init?: RequestInit) =>
  fetch(`${link.base}/api/together/${link.code}${path}${path.includes('?') ? '&' : '?'}k=${encodeURIComponent(link.key)}`, init)

async function answer<T>(res: Response): Promise<T> {
  const body = await res.json().catch(() => ({}))
  if (!res.ok) throw new Error((body as { error?: string }).error ?? `The room answered ${res.status}`)
  return body as T
}

export const roomInfo = async (link: TogetherLink) => answer<RoomView>(await api(link, ''))

export function focusComposer() {
  requestAnimationFrame(() => {
    const boxes = document.querySelectorAll<HTMLInputElement>('input[data-composer]')
    ;[...boxes].find((el) => !el.disabled && (el.checkVisibility?.() ?? el.getClientRects().length > 0))?.focus()
  })
}

export const NOT_REACHED = "That didn't reach the room."
export const UNREACHABLE = "Couldn't reach this room. Ask the host to send the link again."
const FIND_TRIES = 3
const FIND_GAP_MS = 2000

export async function findRoom(link: TogetherLink): Promise<RoomView> {
  for (let attempt = 1; ; attempt++) {
    try {
      return await roomInfo(link)
    } catch (err) {
      if (!(err instanceof TypeError)) throw err
      if (attempt >= FIND_TRIES) throw new Error(UNREACHABLE, { cause: err })
      await new Promise((r) => setTimeout(r, FIND_GAP_MS))
    }
  }
}

export async function joinRoom(link: TogetherLink, name: string, avatar?: string): Promise<Seat & { admitted: boolean }> {
  const sent = await api(link, '/join', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ name, avatar }),
  }).catch((err: unknown) => {
    throw err instanceof TypeError ? new Error(UNREACHABLE) : err
  })
  return answer(sent)
}

const seatKey = (link: TogetherLink) => `yoru.together.${link.code}`

const SEATS_KEY = 'yoru.together.seats'
const SEAT_KEPT_MS = 24 * 3_600_000

type KeptSeats = Record<string, { seat: Seat; at: number } | undefined>

function keptSeats(): KeptSeats {
  try {
    const all = (JSON.parse(readKey(SEATS_KEY) ?? '{}') ?? {}) as KeptSeats
    return Object.fromEntries(Object.entries(all).filter(([, kept]) => kept && Date.now() - kept.at < SEAT_KEPT_MS))
  } catch {
    return {}
  }
}

function tabSeat(link: TogetherLink): Seat | null {
  try {
    return JSON.parse(sessionStorage.getItem(seatKey(link)) ?? 'null') as Seat | null
  } catch {
    return null
  }
}

function setTabSeat(link: TogetherLink, seat: Seat | null) {
  try {
    if (seat) sessionStorage.setItem(seatKey(link), JSON.stringify(seat))
    else sessionStorage.removeItem(seatKey(link))
  } catch {}
}

export function savedSeat(link: TogetherLink): Seat | null {
  const here = tabSeat(link)
  if (here) return here
  const kept = keptSeats()[link.code]?.seat ?? null
  if (kept) setTabSeat(link, kept)
  return kept
}

export function saveSeat(link: TogetherLink, seat: Seat | null) {
  const mine = seat ?? tabSeat(link)
  setTabSeat(link, seat)
  const kept = keptSeats()
  if (seat) kept[link.code] = { seat, at: Date.now() }
  else if (kept[link.code]?.seat.member === mine?.member) delete kept[link.code]
  writeKey(SEATS_KEY, Object.keys(kept).length ? JSON.stringify(kept) : null)
}

export const leaveSeatToOtherTab = (link: TogetherLink) => setTabSeat(link, null)

const OVERLAY_KEY = 'yoru.together.overlay'

function overlayOn(): boolean {
  return readKey(OVERLAY_KEY) !== 'off'
}

const overlayHeard = new Set<() => void>()

export function setOverlay(on: boolean) {
  writeKey(OVERLAY_KEY, on ? 'on' : 'off')
  overlayHeard.forEach((tell) => tell())
}

const hearOverlay = (tell: () => void) => {
  overlayHeard.add(tell)
  return () => {
    overlayHeard.delete(tell)
  }
}

export function useOverlay(): boolean {
  return useSyncExternalStore(hearOverlay, overlayOn)
}

let draft = ''
const draftHeard = new Set<() => void>()

const hearDraft = (tell: () => void) => {
  draftHeard.add(tell)
  return () => {
    draftHeard.delete(tell)
  }
}

export function setDraft(next: string | ((was: string) => string)) {
  draft = typeof next === 'string' ? next : next(draft)
  draftHeard.forEach((tell) => tell())
}

export function useDraft(): string {
  return useSyncExternalStore(hearDraft, () => draft)
}

let replying: RoomQuote | null = null

export function setReplying(next: RoomQuote | null | ((was: RoomQuote | null) => RoomQuote | null)) {
  replying = typeof next === 'function' ? next(replying) : next
  draftHeard.forEach((tell) => tell())
}

export function useReplying(): RoomQuote | null {
  return useSyncExternalStore(hearDraft, () => replying)
}

export type RoomStatus = 'connecting' | 'pending' | 'in' | 'refused' | 'unseated' | 'ended'

interface Change {
  by: string
  title: string
  state: RoomState
}

const QUIET_MS = 35_000
const ACT_MS = 10_000
const SAY_AGAIN_MS = 2 * 60_000
const LOST_MS = 2 * 60_000
const GONE_MS = 30 * 60_000
const MISS_CAP_MS = 60_000
const CLOCK_SAMPLES = 12
const CLOCK_JUMP_MS = 1000
const CLOCK_SETTLE_MS = 4000
const DRIFT_JUMP = 3
const DRIFT_START = 0.6
const DRIFT_DONE = 0.15
const DRIFT_RATE = 0.03

interface ClockSample {
  offset: number
  skew: number
  ran: number
}

function clockOffset(samples: ClockSample[]): number {
  const last = samples[samples.length - 1]
  const since = samples.filter((s) => Math.abs(s.skew - last.skew) < CLOCK_JUMP_MS)
  const settled = last.ran - since[0].ran >= CLOCK_SETTLE_MS
  return Math.max(...(settled ? since : samples).map((s) => s.offset))
}

function changeLine(reason: unknown, c: Change): string | undefined {
  switch (reason) {
    case 'pause':
      return `${c.by} paused`
    case 'play':
      return `${c.by} played`
    case 'seek':
      return `${c.by} jumped`
    case 'episode':
      return `${c.by} switched to episode ${c.state.episode}`
    case 'show':
      return `${c.by} switched to ${c.title || 'another show'}, episode ${c.state.episode}`
    case 'audio':
      return `${c.by} switched everyone to ${c.state.audio === 'dub' ? 'the English dub' : 'Japanese audio'}`
  }
  return undefined
}

export function useRoom(link: TogetherLink | null, seat: Seat | null) {
  const [view, setView] = useState<RoomView | null>(null)
  const [status, setStatus] = useState<RoomStatus>('connecting')
  const [lines, setLines] = useState<RoomLine[]>([])
  const [knocks, setKnocks] = useState<Array<{ member: string; name: string }>>([])
  const [waitingFor, setWaitingFor] = useState<string[]>([])
  const [invite, setInvite] = useState<string>()
  const [unreachable, setUnreachable] = useState(false)
  const offset = useRef(0)
  const clock = useRef<ClockSample[]>([])
  const lineId = useRef(0)
  const push = useCallback((line: Omit<RoomLine, 'id'>) => {
    setLines((was) => [...was.slice(-199), { ...line, id: ++lineId.current }])
  }, [])

  const scope = link && seat ? `${link.code}:${seat.member}` : ''
  const [shownScope, setShownScope] = useState(scope)
  if (shownScope !== scope) {
    setShownScope(scope)
    setStatus('connecting')
    setView(null)
    setLines([])
    setKnocks([])
    setWaitingFor([])
    setInvite(undefined)
    setUnreachable(false)
  }
  useEffect(
    () => () => {
      setDraft('')
      setReplying(null)
    },
    [scope],
  )
  useEffect(() => setReplying((was) => (was && lines.some((l) => l.ref === was.id) ? was : null)), [lines])

  useEffect(() => {
    if (!link || !seat) return
    clock.current = []
    const url = `${link.base.replace(/^http/, 'ws')}/api/together/${link.code}/socket?k=${encodeURIComponent(link.key)}&m=${seat.member}&t=${encodeURIComponent(seat.token)}`
    let socket: WebSocket | null = null
    let stopped = false
    let retry: ReturnType<typeof setTimeout> | undefined
    let wait = 1000
    let heard = false
    let heardAt = Date.now()
    let silent = 0
    let missedAt = Date.now()
    let missing = 0
    let said: number | undefined
    const asked = new Set<string>()
    const found = () => {
      missedAt = Date.now()
      missing = 0
      setUnreachable(false)
    }
    const onMessage = (e: MessageEvent) => {
      heard = true
      heardAt = Date.now()
      silent = 0
      wait = 1000
      found()
      const event = JSON.parse(e.data as string) as Record<string, unknown>
      if (typeof event.now === 'number') {
        const wall = Date.now()
        const ran = performance.now()
        clock.current = [...clock.current.slice(-(CLOCK_SAMPLES - 1)), { offset: event.now - wall, skew: wall - ran, ran }]
        offset.current = clockOffset(clock.current)
      }
      switch (event.type) {
        case 'tick':
          if (socket?.readyState === WebSocket.OPEN) socket.send('1')
          break
        case 'pending':
          setStatus('pending')
          break
        case 'refused':
          setStatus('refused')
          saveSeat(link, null)
          stopped = true
          socket?.close()
          break
        case 'room': {
          const next = event as unknown as RoomView
          said ??= next.said
          setView(next)
          setWaitingFor(next.members.filter((m) => m.connected && !m.browsing && !m.ready).map((m) => m.name))
          setStatus('in')
          if (!next.ask || !next.members.some((m) => m.id === seat.member && m.host)) setKnocks((was) => (was.length ? [] : was))
          break
        }
        case 'state': {
          setView((was) => (was ? { ...was, state: event.state as RoomState } : was))
          setWaitingFor((event.waitingFor as string[] | undefined) ?? [])
          const text =
            typeof event.by === 'string'
              ? changeLine(event.reason, { by: event.by, title: typeof event.title === 'string' ? event.title : '', state: event.state as RoomState })
              : undefined
          if (text) push({ kind: 'event', text })
          break
        }
        case 'suggest': {
          const pick = event.pick as RoomPick
          push({ kind: 'event', text: `${pick.by} suggests ${pick.title}, episode ${pick.episode}` })
          break
        }
        case 'chat':
        case 'react':
          if (said !== undefined && typeof event.id === 'number') said = event.id
          push({
            kind: event.type,
            from: event.from as string,
            member: event.member as string | undefined,
            text: event.text as string,
            ref: typeof event.id === 'number' ? event.id : undefined,
            reacts: event.reacts as LineReact[] | undefined,
            reply: event.reply as RoomQuote | undefined,
          })
          break
        case 'reacts': {
          const ref = event.id
          const reacts = (event.reacts as LineReact[] | null) ?? []
          setLines((was) => was.map((l) => (l.ref === ref ? { ...l, reacts } : l)))
          break
        }
        case 'link': {
          const fresh = typeof event.link === 'string' ? event.link : ''
          if (!fresh) break
          setInvite(fresh)
          saveSeat(link, { ...seat, invite: fresh })
          push({ kind: 'event', text: 'The room has a new link. Send it to your friends again.' })
          toast('The room has a new link', 'info', {
            label: 'Copy',
            run: () => void copyText(fresh).then((ok) => toast(ok ? 'Link copied' : "Couldn't copy the link", ok ? 'info' : 'error')),
          })
          break
        }
        case 'knock': {
          const knock = { member: event.member as string, name: event.name as string }
          if (!asked.has(knock.member)) push({ kind: 'event', text: `${knock.name} wants to join` })
          asked.add(knock.member)
          setKnocks((was) => (was.some((k) => k.member === knock.member) ? was : [...was, knock]))
          break
        }
        case 'unknock':
          setKnocks((was) => was.filter((k) => k.member !== event.member))
          break
      }
    }
    const lost = () => {
      if (stopped) return
      if (!heard) silent++
      roomInfo(link)
        .then(() => {
          if (stopped) return
          found()
          if (silent >= 3) {
            setStatus('unseated')
            return
          }
          setStatus((s) => (s === 'in' ? 'connecting' : s))
          retry = setTimeout(connect, wait)
          wait = Math.min(wait * 2, 10000)
        })
        .catch((err: unknown) => {
          if (stopped) return
          const now = Date.now()
          missing += Math.min(now - missedAt, MISS_CAP_MS)
          missedAt = now
          if (err instanceof TypeError && missing < GONE_MS) {
            silent = 0
            if (missing > LOST_MS) setUnreachable(true)
            setStatus((s) => (s === 'in' ? 'connecting' : s))
            retry = setTimeout(connect, wait)
            wait = Math.min(wait * 2, 10000)
            return
          }
          setStatus((s) => (s === 'refused' ? s : 'ended'))
        })
    }
    const connect = () => {
      const ws = new WebSocket(said === undefined ? url : `${url}&said=${said}`)
      socket = ws
      heard = false
      heardAt = Date.now()
      ws.onmessage = onMessage
      ws.onclose = lost
    }
    connect()
    const watch = setInterval(() => {
      const ws = socket
      if (stopped || !ws || ws.readyState !== WebSocket.OPEN || Date.now() - heardAt < QUIET_MS) return
      ws.onclose = null
      ws.onmessage = null
      ws.close()
      lost()
    }, 5000)
    return () => {
      stopped = true
      clearTimeout(retry)
      clearInterval(watch)
      socket?.close()
    }
  }, [link, seat, push])

  const sending = useRef<Promise<unknown>>(Promise.resolve())
  const unsure = useRef(new Map<string, { key: string; at: number }>())
  const act = useCallback(
    (type: string, extra: Record<string, unknown> = {}): Promise<void> => {
      if (!link || !seat) return Promise.resolve()
      const text = type === 'chat' ? String(extra.text) : ''
      const before = unsure.current.get(text)
      const key = before && Date.now() - before.at < SAY_AGAIN_MS ? before.key : `${Date.now()}-${Math.random()}`
      const run = async () => {
        const sent = await api(link, '/act', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ member: seat.member, token: seat.token, type, ...extra, ...(text && { key }) }),
          signal: AbortSignal.timeout(ACT_MS),
        }).catch((err: unknown) => {
          throw new Error(NOT_REACHED, { cause: err })
        })
        await answer(sent)
      }
      const next = sending.current.then(run)
      sending.current = next.catch(() => {})
      if (text) {
        next.then(
          () => unsure.current.delete(text),
          () => unsure.current.set(text, { key, at: Date.now() }),
        )
      }
      return next
    },
    [link, seat],
  )

  const answerKnock = useCallback(
    (member: string, allow: boolean) => {
      const knock = knocks.find((k) => k.member === member)
      setKnocks((was) => was.filter((k) => k.member !== member))
      void act('admit', { admit: member, allow }).catch((err: unknown) => {
        toast(err instanceof Error && err.message ? err.message : NOT_REACHED)
        if (knock) setKnocks((was) => (was.some((k) => k.member === member) ? was : [...was, knock]))
      })
    },
    [act, knocks],
  )

  const me = view?.members.find((m) => m.id === seat?.member)
  const myName = me?.name ?? ''
  const reactTo = useCallback(
    (line: RoomLine, emoji: string) => {
      if (line.ref === undefined || !seat) return
      const ref = line.ref
      const flip = (l: RoomLine) =>
        l.ref === ref ? { ...l, reacts: toggleReact(l.reacts ?? [], emoji, { member: seat.member, name: myName }) } : l
      const mine = (l: RoomLine) => !!l.reacts?.some((x) => x.emoji === emoji && x.by.some((b) => b.member === seat.member))
      const had = mine(line)
      setLines((was) => was.map(flip))
      void act('reaction', { message: ref, text: emoji }).catch((err: unknown) => {
        setLines((was) => was.map((l) => (l.ref === ref && mine(l) !== had ? flip(l) : l)))
        toast(err instanceof Error && err.message ? err.message : NOT_REACHED)
      })
    },
    [act, seat, myName],
  )
  const avatarOf = (member?: string): string | undefined => {
    const m = member ? view?.members.find((o) => o.id === member) : undefined
    return link && m?.avatar
      ? `${link.base}/api/together/${link.code}/avatar/${m.id}?k=${encodeURIComponent(link.key)}&v=${m.avatar}`
      : undefined
  }
  return {
    view, status, unreachable, invite, lines, knocks, waitingFor, act, answerKnock, me, avatarOf, reactTo,
    position: () => {
      const st = view?.state
      if (!st) return 0
      return st.playing ? st.position + (Date.now() + offset.current - st.at) / 1000 : st.position
    },
  }
}

export type Room = ReturnType<typeof useRoom>

export const memberState = (m: RoomMember): 'ready' | 'loading' | 'away' =>
  !m.connected || m.browsing ? 'away' : m.ready ? 'ready' : 'loading'

export const memberStatus = (m: RoomMember): string => (!m.connected ? 'Away' : m.browsing ? 'Browsing' : m.ready ? 'Ready' : 'Loading')

const TOASTS = 3

export interface ToastLine extends RoomLine {
  count?: number
}

export function isMine(room: Room, l: { member?: string; from?: string }): boolean {
  return l.member ? l.member === room.me?.id : l.from === room.me?.name
}

export function useRoomToasts(room: Room, on: boolean): { lines: ToastLine[]; more: number } {
  const [shown, setShown] = useState<ToastLine[]>([])
  const [more, setMore] = useState(0)
  const current = useRef<ToastLine[]>([])
  const extra = useRef(0)
  const seen = useRef(room.lines.length ? room.lines[room.lines.length - 1].id : 0)
  const timers = useRef(new Map<number, number>())
  const moreTimer = useRef(0)
  useEffect(() => {
    const pending = timers.current
    return () => {
      pending.forEach((t) => window.clearTimeout(t))
      window.clearTimeout(moreTimer.current)
    }
  }, [])
  useEffect(() => {
    const fresh = room.lines.filter((l) => l.id > seen.current)
    if (fresh.length === 0) return
    seen.current = fresh[fresh.length - 1].id
    const worth = fresh.filter((l) => l.kind !== 'event' || /paused|jumped|switched|suggests|wants to join/.test(l.text))
    if (!on || worth.length === 0) return
    const put = (next: ToastLine[]) => {
      current.current = next
      setShown(next)
    }
    const expire = (line: ToastLine) => {
      window.clearTimeout(timers.current.get(line.id))
      timers.current.set(
        line.id,
        window.setTimeout(
          () => {
            timers.current.delete(line.id)
            put(current.current.filter((l) => l.id !== line.id))
          },
          line.kind === 'react' ? 2000 : 5000,
        ),
      )
    }
    let next = [...current.current]
    const touched: ToastLine[] = []
    for (const line of worth) {
      const same = line.kind === 'react' ? next.find((l) => l.kind === 'react' && l.text === line.text) : undefined
      if (same) {
        const bumped = { ...same, count: (same.count ?? 1) + 1 }
        next = next.map((l) => (l === same ? bumped : l))
        touched.push(bumped)
        continue
      }
      next.push(line)
      touched.push(line)
    }
    const dropped = next.slice(0, Math.max(0, next.length - TOASTS))
    for (const l of dropped) {
      window.clearTimeout(timers.current.get(l.id))
      timers.current.delete(l.id)
    }
    next = next.slice(-TOASTS)
    put(next)
    for (const line of touched) if (next.some((l) => l.id === line.id)) expire(line)
    const lost = dropped.filter((l) => l.kind === 'chat' && worth.includes(l)).length
    if (lost > 0) {
      extra.current += lost
      setMore(extra.current)
      window.clearTimeout(moreTimer.current)
      moreTimer.current = window.setTimeout(() => {
        extra.current = 0
        setMore(0)
      }, 5000)
    }
  }, [room.lines, on])
  return on ? { lines: shown, more } : { lines: [], more: 0 }
}

export function useUnread(room: Room, seeing: boolean): number {
  const last = room.lines.length ? room.lines[room.lines.length - 1].id : 0
  const [seen, setSeen] = useState(last)
  if (seeing && seen !== last) setSeen(last)
  if (seeing) return 0
  return room.knocks.length + room.lines.filter((l) => l.id > seen && l.kind === 'chat' && !isMine(room, l)).length
}

export type RoomPlace = 'page' | 'focus' | 'full'

const PLACE_DEFAULT: Record<RoomPlace, boolean> = { page: true, focus: true, full: false }

export function useChatShown(place: RoomPlace): [boolean, (on: boolean) => void] {
  const key = `yoru.together.chat.${place}`
  const [on, setOn] = useState(() => {
    const v = readKey(key)
    return v === null ? PLACE_DEFAULT[place] : v === 'on'
  })
  const set = useCallback(
    (next: boolean) => {
      writeKey(key, next ? 'on' : 'off')
      setOn(next)
    },
    [key],
  )
  return [on, set]
}

export function useFullscreenOn(): boolean {
  const [on, setOn] = useState(() => !!document.fullscreenElement)
  useEffect(() => {
    const changed = () => setOn(!!document.fullscreenElement)
    document.addEventListener('fullscreenchange', changed)
    return () => document.removeEventListener('fullscreenchange', changed)
  }, [])
  return on
}

const END_SLACK = 0.5

function pastTheEnd(video: HTMLVideoElement, at: number) {
  const end = video.duration
  if (!Number.isFinite(end) || end <= 0) return false
  return at >= end - END_SLACK || (video.ended && at >= end - DRIFT_JUMP)
}

const RESUME_MS = 1000

const hidden = (video: HTMLVideoElement) => video.ownerDocument.visibilityState === 'hidden'

const floating = (video: HTMLVideoElement & { webkitPresentationMode?: string }) =>
  document.pictureInPictureElement === video || video.webkitPresentationMode === 'picture-in-picture'

const pausedByPhone = (video: HTMLVideoElement) =>
  hidden(video) && window.matchMedia('(pointer: coarse)').matches && !floating(video) && !justAsked()

const roomPlays = new WeakMap<HTMLVideoElement, () => boolean>()

export const heldByRoom = (video: HTMLVideoElement) => roomPlays.get(video)?.() === false

const apart = new WeakSet<HTMLVideoElement>()

const rejoin = (e: Event) => apart.delete(e.currentTarget as HTMLVideoElement)

export function keepApart(video: HTMLVideoElement) {
  video.removeEventListener('play', rejoin, true)
  apart.add(video)
  return () => video.addEventListener('play', rejoin, { capture: true, once: true })
}

export function useTogetherSync(video: HTMLVideoElement | null, room: Room | null) {
  const roomRef = useRef(room)
  roomRef.current = room
  const ready = useRef<boolean | null>(null)
  const away = useRef(0)
  const missed = useRef(false)
  const playingRoom = () => !!roomRef.current?.view?.state.playing
  const sleptAlone = useRef(false)
  const asleep = () => {
    sleptAlone.current = getSleep().kind === 'fired' && (sleptAlone.current || !roomRef.current?.me?.host)
    return sleptAlone.current
  }
  const atRoom = (t: number) => Math.abs(t - (roomRef.current?.position() ?? t)) < 1

  const state = room?.view?.state
  useEffect(() => {
    const r = roomRef.current
    if (!video || !state || !r || apart.has(video)) return
    const at = r.position()
    if (pastTheEnd(video, at)) {
      video.playbackRate = 1
      if (!video.ended && video.currentTime < video.duration - END_SLACK) follow(video, video.duration)
      return
    }
    if (Math.abs(video.currentTime - at) > (state.playing ? 1 : 0.25)) follow(video, at)
    if (state.playing && video.paused && !asleep() && !(away.current === Infinity && hidden(video))) void video.play().catch(() => {})
    if (!state.playing && !video.paused) video.pause()
    if (!state.playing) video.playbackRate = 1
  }, [video, state])

  useEffect(() => {
    if (!room) {
      ready.current = null
      return
    }
    const send = (type: string, extra?: Record<string, unknown>) =>
      void roomRef.current?.act(type, extra).then(
        () => {
          missed.current = false
        },
        () => {
          if (!missed.current) toast(NOT_REACHED)
          missed.current = true
        },
      )
    const report = (on: boolean) => {
      if (ready.current === on) return
      ready.current = on
      void roomRef.current?.act('ready', { ready: on }).catch(() => {})
    }
    if (!video) {
      if (ready.current) report(false)
      return
    }
    const page = video.ownerDocument
    if (!hidden(video) && away.current === Infinity) away.current = 0
    const onPlay = () => {
      if (apart.has(video)) return
      if (performance.now() < away.current && !justAsked()) {
        if (!playingRoom()) video.pause()
        return
      }
      away.current = 0
      if (!playingRoom()) return send('play')
      const at = roomRef.current?.position() ?? video.currentTime
      if (!atRoom(video.currentTime) && !video.seeking && !pastTheEnd(video, at)) follow(video, at)
    }
    const onPause = () => {
      if (!playingRoom() || video.ended || asleep()) return
      if (pausedByPhone(video)) away.current = Infinity
      else if (!apart.has(video)) send('pause', { position: video.currentTime })
    }
    const onShown = () => {
      if (hidden(video) || away.current !== Infinity || apart.has(video)) return
      away.current = performance.now() + RESUME_MS
      const at = roomRef.current?.position() ?? 0
      if (!playingRoom() || pastTheEnd(video, at) || asleep()) return
      if (Math.abs(video.currentTime - at) > 1) follow(video, at)
      void video.play().catch(() => {})
    }
    let meant = false
    let snapping = false
    const onSeeking = () => {
      meant = jumpMeant(video)
    }
    const onSeeked = () => {
      const moved = !atRoom(video.currentTime)
      const alone = apart.has(video) || asleep()
      const mine = meant && !alone
      const snapped = snapping
      meant = false
      snapping = false
      if (moved && !mine && !alone && !snapped && !playingRoom()) {
        snapping = true
        follow(video, roomRef.current?.position() ?? video.currentTime)
        return
      }
      if (moved && mine) send('seek', { position: video.currentTime })
      ready.current = null
      if (video.readyState >= 3) report(true)
      else if (!(moved && mine)) report(false)
    }
    const onCanPlay = () => !video.seeking && report(true)
    const onWaiting = () => !video.seeking && report(false)
    const onEmptied = () => ready.current && report(false)
    video.addEventListener('play', onPlay)
    video.addEventListener('pause', onPause)
    video.addEventListener('seeking', onSeeking)
    video.addEventListener('seeked', onSeeked)
    video.addEventListener('canplay', onCanPlay)
    video.addEventListener('playing', onCanPlay)
    video.addEventListener('waiting', onWaiting)
    video.addEventListener('emptied', onEmptied)
    page.addEventListener('visibilitychange', onShown)
    roomPlays.set(video, playingRoom)
    if (video.readyState >= 3) report(true)
    else if (ready.current) report(false)
    return () => {
      video.removeEventListener('play', onPlay)
      video.removeEventListener('pause', onPause)
      video.removeEventListener('seeking', onSeeking)
      video.removeEventListener('seeked', onSeeked)
      video.removeEventListener('canplay', onCanPlay)
      video.removeEventListener('playing', onCanPlay)
      video.removeEventListener('waiting', onWaiting)
      video.removeEventListener('emptied', onEmptied)
      page.removeEventListener('visibilitychange', onShown)
      roomPlays.delete(video)
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [video, !!room])

  const roomSaysReady = room?.me?.ready
  useEffect(() => {
    if (!video || roomSaysReady !== false || ready.current !== true) return
    ready.current = null
    if (video.readyState >= 3 && !video.seeking) {
      ready.current = true
      void roomRef.current?.act('ready', { ready: true }).catch(() => {})
    }
  }, [video, roomSaysReady])

  useEffect(() => {
    if (!video || !room) return
    const id = window.setInterval(() => {
      const r = roomRef.current
      const st = r?.view?.state
      if (!r || !st?.playing || video.paused || video.seeking || pastTheEnd(video, r.position())) return
      const diff = video.currentTime - r.position()
      if (Math.abs(diff) > DRIFT_JUMP) follow(video, r.position())
      else if (Math.abs(diff) > DRIFT_START) video.playbackRate = diff > 0 ? 1 - DRIFT_RATE : 1 + DRIFT_RATE
      else if (Math.abs(diff) < DRIFT_DONE) video.playbackRate = 1
    }, 1000)
    return () => {
      window.clearInterval(id)
      video.playbackRate = 1
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [video, !!room])
}
