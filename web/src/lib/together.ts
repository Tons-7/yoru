import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { copyText } from './downloads'
import { jumpMeant } from './seekIntent'
import { readKey, writeKey } from './storage'
import { toast } from './toast'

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

export interface RoomLine {
  id: number
  kind: 'chat' | 'react' | 'event'
  from?: string
  member?: string
  text: string
  ref?: number
  reacts?: LineReact[]
}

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

export const UNREACHABLE = "Couldn't reach this room. Ask the host to send the link again."
const FIND_TRIES = 3
const FIND_GAP_MS = 2000

export async function findRoom(link: TogetherLink): Promise<RoomView> {
  for (let attempt = 1; ; attempt++) {
    try {
      return await roomInfo(link)
    } catch (err) {
      if (!(err instanceof TypeError)) throw err
      if (attempt >= FIND_TRIES) throw new Error(UNREACHABLE)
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

export function savedSeat(link: TogetherLink): Seat | null {
  try {
    return JSON.parse(sessionStorage.getItem(seatKey(link)) ?? 'null') as Seat | null
  } catch {
    return null
  }
}

export function saveSeat(link: TogetherLink, seat: Seat | null) {
  try {
    if (seat) sessionStorage.setItem(seatKey(link), JSON.stringify(seat))
    else sessionStorage.removeItem(seatKey(link))
  } catch {
    return
  }
}

const OVERLAY_KEY = 'yoru.together.overlay'

export function overlayOn(): boolean {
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

export type RoomStatus ='connecting' | 'pending' | 'in' | 'refused' | 'ended'

interface Change {
  by: string
  title: string
  state: RoomState
}

const QUIET_MS = 35_000
const ACT_MS = 10_000
const CLOCK_SAMPLES = 12
const DRIFT_JUMP = 3
const DRIFT_START = 0.6
const DRIFT_DONE = 0.15
const DRIFT_RATE = 0.03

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
  const offset = useRef(0)
  const clock = useRef<number[]>([])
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
  }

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
    const onMessage = (e: MessageEvent) => {
      heard = true
      heardAt = Date.now()
      silent = 0
      wait = 1000
      const event = JSON.parse(e.data as string) as Record<string, unknown>
      if (typeof event.now === 'number') {
        clock.current = [...clock.current.slice(-(CLOCK_SAMPLES - 1)), event.now - Date.now()]
        offset.current = Math.max(...clock.current)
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
          stopped = true
          socket?.close()
          break
        case 'room': {
          const next = event as unknown as RoomView
          setView(next)
          setWaitingFor(next.members.filter((m) => m.connected && !m.browsing && !m.ready).map((m) => m.name))
          setStatus('in')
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
          push({
            kind: event.type,
            from: event.from as string,
            member: event.member as string | undefined,
            text: event.text as string,
            ref: typeof event.id === 'number' ? event.id : undefined,
          })
          break
        case 'reacts': {
          const ref = event.id
          const reacts = (event.reacts as LineReact[] | null) ?? []
          setLines((was) => was.map((l) => (l.ref === ref && l.kind === 'chat' ? { ...l, reacts } : l)))
          break
        }
        case 'link': {
          const fresh = typeof event.link === 'string' ? event.link : ''
          if (!fresh) break
          push({ kind: 'event', text: 'The room has a new link. Send it to your friends again.' })
          toast('The room has a new link', 'info', {
            label: 'Copy',
            run: () => void copyText(fresh),
          })
          break
        }
        case 'knock':
          setKnocks((was) =>
            was.some((k) => k.member === event.member) ? was : [...was, { member: event.member as string, name: event.name as string }],
          )
          break
      }
    }
    const lost = () => {
      if (stopped) return
      if (!heard) silent++
      roomInfo(link)
        .then(() => {
          if (stopped) return
          if (silent >= 3) {
            setStatus('ended')
            return
          }
          setStatus((s) => (s === 'in' ? 'connecting' : s))
          retry = setTimeout(connect, wait)
          wait = Math.min(wait * 2, 10000)
        })
        .catch((err: unknown) => {
          if (stopped) return
          if (err instanceof TypeError) {
            setStatus((s) => (s === 'in' ? 'connecting' : s))
            retry = setTimeout(connect, wait)
            wait = Math.min(wait * 2, 10000)
            return
          }
          setStatus((s) => (s === 'refused' ? s : 'ended'))
        })
    }
    const connect = () => {
      const ws = new WebSocket(url)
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
  const act = useCallback(
    (type: string, extra: Record<string, unknown> = {}): Promise<void> => {
      if (!link || !seat) return Promise.resolve()
      const run = async () => {
        await answer(await api(link, '/act', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ member: seat.member, token: seat.token, type, ...extra }),
          signal: AbortSignal.timeout(ACT_MS),
        }))
      }
      const next = sending.current.then(run)
      sending.current = next.catch(() => {})
      return next
    },
    [link, seat],
  )

  const answerKnock = useCallback(
    (member: string, allow: boolean) => {
      const knock = knocks.find((k) => k.member === member)
      setKnocks((was) => was.filter((k) => k.member !== member))
      void act('admit', { admit: member, allow }).catch(() => {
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
        l.ref === ref && l.kind === 'chat' ? { ...l, reacts: toggleReact(l.reacts ?? [], emoji, { member: seat.member, name: myName }) } : l
      const mine = (l: RoomLine) => !!l.reacts?.some((x) => x.emoji === emoji && x.by.some((b) => b.member === seat.member))
      const had = mine(line)
      setLines((was) => was.map(flip))
      void act('reaction', { message: ref, text: emoji }).catch((err: unknown) => {
        setLines((was) => was.map((l) => (l.ref === ref && l.kind === 'chat' && mine(l) !== had ? flip(l) : l)))
        toast(err instanceof Error && err.message ? err.message : "That didn't reach the room.")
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
    view, status, lines, knocks, waitingFor, act, answerKnock, me, avatarOf, reactTo,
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
    const worth = fresh.filter((l) => l.kind !== 'event' || /paused|jumped|switched|suggests/.test(l.text))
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
  return room.lines.filter((l) => l.id > seen && l.kind === 'chat' && !isMine(room, l)).length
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

export function useTogetherSync(video: HTMLVideoElement | null, room: Room | null) {
  const roomRef = useRef(room)
  roomRef.current = room
  const ready = useRef<boolean | null>(null)
  const playingRoom = () => !!roomRef.current?.view?.state.playing
  const atRoom = (t: number) => Math.abs(t - (roomRef.current?.position() ?? t)) < 1

  const state = room?.view?.state
  useEffect(() => {
    const r = roomRef.current
    if (!video || !state || !r) return
    const at = r.position()
    if (pastTheEnd(video, at)) {
      video.playbackRate = 1
      if (!video.ended && video.currentTime < video.duration - END_SLACK) video.currentTime = video.duration
      return
    }
    if (Math.abs(video.currentTime - at) > (state.playing ? 1 : 0.25)) video.currentTime = at
    if (state.playing && video.paused) void video.play().catch(() => {})
    if (!state.playing && !video.paused) video.pause()
    if (!state.playing) video.playbackRate = 1
  }, [video, state])

  useEffect(() => {
    if (!room) {
      ready.current = null
      return
    }
    const send = (type: string, extra?: Record<string, unknown>) => void roomRef.current?.act(type, extra).catch(() => {})
    const report = (on: boolean) => {
      if (ready.current === on) return
      ready.current = on
      send('ready', { ready: on })
    }
    if (!video) {
      if (ready.current) report(false)
      return
    }
    const onPlay = () => !playingRoom() && send('play')
    const onPause = () => playingRoom() && !video.ended && send('pause', { position: video.currentTime })
    let meant = false
    let snapping = false
    const onSeeking = () => {
      meant = jumpMeant(video)
    }
    const onSeeked = () => {
      const moved = !atRoom(video.currentTime)
      const mine = meant
      const snapped = snapping
      meant = false
      snapping = false
      if (moved && !mine && !snapped && !playingRoom()) {
        snapping = true
        video.currentTime = roomRef.current?.position() ?? video.currentTime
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
      if (Math.abs(diff) > DRIFT_JUMP) video.currentTime = r.position()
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
