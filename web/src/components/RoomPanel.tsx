import {
  memo,
  useCallback,
  useEffect,
  useRef,
  useState,
  type CSSProperties,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
} from 'react'
import { copyText } from '../lib/downloads'
import { cx, motion } from '../lib/format'
import { focusOpener, useDismiss, useMediaQuery, useModalFocus, walkMenu, menuItems } from '../lib/hooks'
import { keyHint, keyScope } from '../lib/keymap'
import {
  focusComposer,
  isMine,
  memberState,
  memberStatus,
  NOT_REACHED,
  onlyEmoji,
  setDraft,
  setOverlay,
  setReplying,
  UNREACHABLE,
  useDraft,
  useOverlay,
  useReplying,
  type LineReact,
  type Room,
  type RoomLine,
  type RoomMember,
  type RoomPick,
  type RoomQuote,
} from '../lib/together'
import { toast } from '../lib/toast'
import { focusRing } from '../lib/ui'
import { Badge, Button, inputClass, Switch } from './ui'
import { ReplyIcon, RoomAvatar } from './Together'

const REACTIONS = ['👍', '👎', '😂', '😮', '😭', '🔥', '❤️', '👏']

const EMOJI = [
  '👍', '👎', '👌', '🤝', '👋', '🫡',
  '😂', '🤣', '😅', '🥲', '😭', '😢',
  '😮', '😱', '🤯', '😳', '🤔', '👀',
  '😍', '🥰', '❤️', '🥹', '💔', '💀',
  '😬', '🤨', '😡', '😴', '🙈', '🍿',
  '🔥', '💯', '👏', '🙌', '🙏', '🎉',
]

const orSay = (did: Promise<unknown>) =>
  void did.catch((e: unknown) => toast(e instanceof Error ? e.message : NOT_REACHED))

const names = (all: string[]) =>
  all.length <= 2 ? all.join(' and ') : `${all.slice(0, 2).join(', ')} and ${all.length - 2} more`

const connected = (members: RoomMember[]) => members.filter((m) => m.connected).length

export type HideIcon = 'x' | 'right' | 'down'

export interface RoomPanelProps {
  room: Room
  invite?: string
  canPick: boolean
  unshared?: boolean
  onPickRelease?: () => void
  onLeave: () => void
  onAskAgain?: () => Promise<unknown>
  onBrowse: () => void
  onPlayPick: (pick: RoomPick) => void
  onHide?: () => void
  hideIcon?: HideIcon
  title?: string
  label?: string
  now?: boolean
  footer?: ReactNode
  quiet?: boolean
  className?: string
  style?: CSSProperties
}

type Pop = '' | 'people' | 'invite' | 'menu' | 'settings' | 'leave'

export function RoomPanel({
  room,
  invite,
  canPick,
  unshared = false,
  onPickRelease,
  onLeave,
  onAskAgain,
  onBrowse,
  onPlayPick,
  onHide,
  hideIcon,
  title,
  label = 'Watch together',
  now = false,
  footer,
  quiet = false,
  className,
  style,
}: RoomPanelProps) {
  const [pop, setPop] = useState<Pop>('')
  const [copied, setCopied] = useState('')
  const [allPicks, setAllPicks] = useState(false)
  const [asking, setAsking] = useState(false)
  const sharesHere = useMediaQuery('(pointer: coarse)') && 'share' in navigator
  const overlay = useOverlay()
  const header = useDismiss<HTMLDivElement>(() => {
    focusOpener(header.current)
    setPop('')
  }, pop === 'people' || pop === 'invite' || pop === 'menu')
  const modal = pop === 'settings' || pop === 'leave'
  const dialog = useDismiss<HTMLDivElement>(() => setPop(''), modal)
  useModalFocus(dialog, modal)
  useEffect(() => {
    if (!copied) return
    const timer = window.setTimeout(() => setCopied(''), 2000)
    return () => window.clearTimeout(timer)
  }, [copied])
  const options = useRef<HTMLButtonElement>(null)
  const openModal = (p: 'settings' | 'leave') => {
    options.current?.focus({ preventScroll: true })
    setPop(p)
  }
  const menu = useRef<HTMLDivElement>(null)
  const byKey = useRef(false)
  useEffect(() => {
    if (pop === 'menu' && byKey.current) menuItems(menu.current)[0]?.focus()
  }, [pop])

  const view = room.view
  const box = cx('@container relative flex flex-col overflow-hidden bg-base-900', className)
  const notice = (text: string, action: string, askAgain?: () => Promise<unknown>) => (
    <section aria-label={label} className={cx(box, 'justify-center gap-3 p-4 text-sm text-base-300')} style={style}>
      <p role="status">{text}</p>
      <div className="flex flex-wrap gap-2">
        {askAgain && (
          <Button
            size="sm"
            variant="primary"
            disabled={asking}
            onClick={() => {
              setAsking(true)
              orSay(askAgain().finally(() => setAsking(false)))
            }}
          >
            {asking ? 'Asking…' : 'Ask again'}
          </Button>
        )}
        <Button size="sm" variant="secondary" onClick={onLeave} disabled={!!askAgain && asking}>
          {action}
        </Button>
      </div>
      {footer}
    </section>
  )
  if (room.status === 'pending') return notice('Waiting for the host to let you in…', 'Cancel')
  if (room.status === 'refused') return notice("The host didn't let you in this time.", 'Watch on my own', onAskAgain)
  if (room.status === 'ended') return notice("The room has ended, or its Yoru can't be reached.", 'Leave room')
  if (!view) return notice(room.unreachable ? UNREACHABLE : 'Connecting to the room…', 'Leave room')

  const host = !!room.me?.host
  const hostName = view.members.find((m) => m.host)?.name
  const away = room.status === 'connecting'
  const watching = connected(view.members)
  const sub = now
    ? [view.title, `Episode ${view.state.episode}`].filter(Boolean).join(' · ')
    : `${watching} watching · ${host ? 'you host' : hostName ? `${hostName} hosts` : 'no host'}`
  const playing = [title || view.title, `Episode ${view.state.episode}`, view.state.audio === 'dub' ? 'English dub' : 'Japanese audio']
    .filter(Boolean)
    .join(' · ')
  const open = (p: Pop) => (e: React.MouseEvent) => {
    byKey.current = e.detail === 0
    setPop((was) => (was === p ? '' : p))
  }
  const knocks = room.knocks
  const picks = view.picks ?? []
  const waiting = room.waitingFor.length > 0 && view.state.waiting
  const nextHost = view.members.find((m) => !m.host && m.connected)
  const pinned = away || unshared || knocks.length > 0 || waiting || picks.length > 0
  const shownPicks = allPicks ? picks : picks.slice(0, 2)

  return (
    <section aria-label={label} className={box} style={style}>
      <div ref={header} className="shrink-0">
        <div className="flex items-center gap-1 border-b border-line py-1.5 pr-1.5 pl-2">
          <button
            type="button"
            onClick={open('people')}
            aria-expanded={pop === 'people'}
            aria-haspopup="dialog"
            aria-label={`People in the room, ${watching} watching`}
            className="tap flex min-h-11 min-w-0 flex-1 items-center gap-2.5 rounded-lg px-1.5 text-left transition-colors hover:bg-base-850"
          >
            <Faces room={room} members={view.members} />
            <span className="min-w-0">
              <span className="block truncate text-sm font-semibold text-white">Watch together</span>
              <span className="block truncate text-xs text-base-400">{sub}</span>
            </span>
          </button>
          {invite && (
            <button
              type="button"
              onClick={open('invite')}
              aria-expanded={pop === 'invite'}
              aria-haspopup="dialog"
              title="Invite"
              className="tap flex min-h-11 min-w-11 shrink-0 items-center justify-center gap-1.5 rounded-lg px-2.5 text-sm text-base-200 transition-colors hover:bg-base-850 hover:text-white @max-[24rem]:px-0"
            >
              <InviteIcon />
              <span className="@max-[24rem]:sr-only">Invite</span>
            </button>
          )}
          <button
            ref={options}
            type="button"
            onClick={open('menu')}
            aria-expanded={pop === 'menu'}
            aria-haspopup="menu"
            aria-label="Room options"
            className="tap grid size-11 shrink-0 place-items-center rounded-lg text-base-300 transition-colors hover:bg-base-850 hover:text-white"
          >
            <MoreIcon />
          </button>
          {onHide && hideIcon && (
            <button
              type="button"
              onClick={onHide}
              aria-label="Hide chat"
              title={`Hide chat (${keyHint('chat')})`}
              className="tap grid size-11 shrink-0 place-items-center rounded-lg text-base-300 transition-colors hover:bg-base-850 hover:text-white"
            >
              <HideGlyph icon={hideIcon} />
            </button>
          )}
        </div>

        {pop === 'people' && (
          <div
            role="dialog"
            aria-label="People in the room"
            className="absolute inset-x-2 top-[3.75rem] z-20 max-h-[calc(100%-4.25rem)] animate-rise overflow-y-auto overscroll-contain rounded-xl bg-base-800 p-2 shadow-panel ring-1 ring-white/10 scrollbar-thin"
          >
            <div className="px-2 pt-1 pb-2">
              <p className="text-xs text-base-400">Now playing</p>
              <p className="text-sm text-base-100">{playing}</p>
            </div>
            {host && knocks.length > 0 && (
              <Group title={`Want to join (${knocks.length})`}>
                {knocks.map((k) => (
                  <li key={k.member} className="flex min-h-11 items-center gap-2.5 px-2">
                    <RoomAvatar name={k.name} />
                    <span className="min-w-0 flex-1 truncate text-sm text-base-100">{k.name}</span>
                    <Button size="sm" onClick={() => room.answerKnock(k.member, false)}>
                      Not now
                    </Button>
                    <Button size="sm" variant="primary" onClick={() => room.answerKnock(k.member, true)}>
                      Let in
                    </Button>
                  </li>
                ))}
              </Group>
            )}
            <People room={room} members={view.members} />
          </div>
        )}

        {pop === 'invite' && invite && (
          <div
            role="dialog"
            aria-label="Invite friends"
            className="absolute top-[3.75rem] right-2 z-20 w-[min(20rem,calc(100%-1rem))] animate-rise space-y-2 rounded-xl bg-base-800 p-3 shadow-panel ring-1 ring-white/10"
          >
            <p className="text-sm font-semibold text-white">Invite friends</p>
            <div className="flex items-center gap-2 rounded-lg bg-base-900 py-1.5 pr-1.5 pl-3">
              <span className="min-w-0 flex-1 truncate font-mono text-xs text-base-300" title={invite}>
                {invite.replace(/^https?:\/\//, '')}
              </span>
              <Button
                size="sm"
                variant={copied === invite || sharesHere ? 'secondary' : 'primary'}
                onClick={() => void copyText(invite).then((ok) => (ok ? setCopied(invite) : toast("Couldn't copy the link")))}
              >
                {copied === invite ? 'Copied' : 'Copy link'}
              </Button>
            </div>
            {sharesHere && (
              <Button
                variant="primary"
                className="w-full"
                onClick={() =>
                  void navigator.share({ title: 'Watch together on Yoru', url: invite }).catch((e: unknown) => {
                    if (!(e instanceof DOMException && e.name === 'AbortError')) toast("Couldn't open the share menu")
                  })
                }
              >
                Share link
              </Button>
            )}
            <p className="text-xs text-base-400">Anyone with this link can join from their own Yoru.</p>
          </div>
        )}

        {pop === 'menu' && (
          <div
            ref={menu}
            role="menu"
            aria-label="Room options"
            onKeyDown={walkMenu}
            className="absolute top-[3.75rem] right-2 z-20 max-h-[calc(100%-4.25rem)] w-64 max-w-[calc(100%-1rem)] animate-rise overflow-y-auto rounded-xl bg-base-800 p-1.5 shadow-panel ring-1 ring-white/10"
          >
            <MenuItem onClick={() => openModal('settings')}>{host ? 'Room settings…' : 'Settings…'}</MenuItem>
            <MenuItem
              hint={canPick ? 'Play any episode and everyone follows.' : 'Open an episode to suggest it.'}
              onClick={() => {
                setPop('')
                onBrowse()
              }}
            >
              {canPick ? 'Change what we watch' : 'Suggest something'}
            </MenuItem>
            {onHide && (
              <MenuItem
                onClick={() => {
                  setPop('')
                  onHide()
                }}
              >
                Hide chat
              </MenuItem>
            )}
            <div role="separator" className="mx-2 my-1 h-px bg-line" />
            <MenuItem
              danger
              onClick={() => {
                if (host) openModal('leave')
                else {
                  setPop('')
                  onLeave()
                }
              }}
            >
              {host ? 'Leave room…' : 'Leave room'}
            </MenuItem>
          </div>
        )}
      </div>

      {pinned && (
        <div data-grow="row" className="max-h-[45%] shrink-0 space-y-2 overflow-y-auto px-2.5 pt-2.5 scrollbar-thin">
          {away && (
            <p data-grow="row" role="status" className="rounded-lg bg-amber-500/10 px-3 py-2 text-sm text-amber-200">
              {room.unreachable && !host ? UNREACHABLE : 'Reconnecting to the room…'}
            </p>
          )}
          {unshared && (
            <div data-grow="row" role="status" className="flex flex-wrap items-center gap-2 rounded-lg bg-amber-500/10 px-3 py-2 text-sm text-amber-200">
              <span className="min-w-0 flex-1">This episode is a file of yours, so the room can't follow.</span>
              {onPickRelease && (
                <Button size="sm" onClick={onPickRelease}>
                  Choose a release
                </Button>
              )}
            </div>
          )}
          {knocks.length === 1 && (
            <Pinned>
              <RoomAvatar name={knocks[0].name} />
              <span className="min-w-0 flex-1 text-base-100">{knocks[0].name} wants to join</span>
              <span className="flex gap-2">
                <Button size="sm" onClick={() => room.answerKnock(knocks[0].member, false)}>
                  Not now
                </Button>
                <Button size="sm" variant="primary" onClick={() => room.answerKnock(knocks[0].member, true)}>
                  Let in
                </Button>
              </span>
            </Pinned>
          )}
          {knocks.length > 1 && (
            <Pinned>
              <span className="min-w-0 flex-1 text-base-100">{names(knocks.map((k) => k.name))} want to join</span>
              <span className="flex gap-2">
                <Button size="sm" onClick={() => setPop('people')}>
                  Choose
                </Button>
                <Button size="sm" variant="primary" onClick={() => knocks.forEach((k) => room.answerKnock(k.member, true))}>
                  Let all in
                </Button>
              </span>
            </Pinned>
          )}
          {waiting && (
            <div data-grow="row" role="status" className="flex flex-wrap items-center gap-2 rounded-lg bg-amber-500/10 px-3 py-2 text-sm text-amber-200">
              <span className="min-w-0 flex-1">Waiting for {names(room.waitingFor)} to load…</span>
              {host && (
                <Button size="sm" variant="secondary" onClick={() => orSay(room.act('start'))}>
                  Start anyway
                </Button>
              )}
            </div>
          )}
          {shownPicks.map((p) => (
            <Pinned key={p.id}>
              <RoomAvatar name={p.by} src={room.avatarOf(p.member)} />
              <span className="min-w-0 flex-1">
                <span className="block truncate text-base-100">
                  {p.title} · Episode {p.episode}
                </span>
                <span className="block text-xs text-base-400">Suggested by {p.member === room.me?.id ? 'you' : p.by}</span>
              </span>
              <span className="flex gap-2">
                {(host || p.member === room.me?.id) && (
                  <Button size="sm" onClick={() => orSay(room.act('unsuggest', { pick: p.id }))}>
                    {p.member === room.me?.id ? 'Take back' : 'Dismiss'}
                  </Button>
                )}
                {canPick && (
                  <Button size="sm" variant="primary" onClick={() => onPlayPick(p)}>
                    Play for everyone
                  </Button>
                )}
              </span>
            </Pinned>
          ))}
          {picks.length > 2 && (
            <button
              type="button"
              onClick={() => setAllPicks((v) => !v)}
              className="tap min-h-11 w-full rounded-lg text-sm text-accent-300 hover:bg-base-850"
            >
              {allPicks ? 'Fewer suggestions' : `${picks.length - 2} more ${picks.length - 2 === 1 ? 'suggestion' : 'suggestions'}`}
            </button>
          )}
        </div>
      )}

      <Feed room={room} quiet={quiet} />

      <Composer room={room} away={away} />
      {footer}

      {modal && (
        <div className="absolute inset-0 z-30 grid animate-fade-in place-items-center bg-base-950/75 p-3">
          <div
            ref={dialog}
            role="dialog"
            aria-modal="true"
            aria-label={pop === 'settings' ? 'Room settings' : 'Leave the room'}
            className="max-h-full w-full max-w-sm overflow-y-auto rounded-xl bg-base-800 p-4 shadow-panel ring-1 ring-white/10"
          >
            {pop === 'settings' ? (
              <>
                <div className="flex items-center justify-between gap-3">
                  <h3 className="text-sm font-semibold text-white">{host ? 'Room settings' : 'Settings'}</h3>
                  <Button size="sm" onClick={() => setPop('')}>
                    Done
                  </Button>
                </div>
                <div className="mt-2 divide-y divide-line">
                  {host && (
                    <>
                      <SettingRow
                        label="Ask before someone joins"
                        hint="You let each person in."
                        on={view.ask}
                        onChange={(on) => orSay(room.act('settings', { ask: on }))}
                      />
                      <SettingRow
                        label="Wait for everyone"
                        hint="Play holds while anyone is still loading."
                        on={view.wait}
                        onChange={(on) => orSay(room.act('settings', { wait: on }))}
                      />
                      <SettingRow
                        label="Anyone can change what's playing"
                        hint="Off: friends suggest, you decide."
                        on={!!view.anyone}
                        onChange={(on) => orSay(room.act('settings', { anyone: on }))}
                      />
                    </>
                  )}
                  <SettingRow
                    label="Messages on the video"
                    hint="Chat and reactions pop up over the picture, on this device."
                    on={overlay}
                    onChange={setOverlay}
                  />
                </div>
              </>
            ) : (
              <div className="space-y-3">
                <h3 className="text-sm font-semibold text-white">Leave the room?</h3>
                <p className="text-sm text-base-300">
                  {nextHost ? `${nextHost.name} hosts after you leave.` : 'The room ends when everyone leaves.'}
                </p>
                <div className="flex justify-end gap-2">
                  <Button onClick={() => setPop('')}>
                    Stay
                  </Button>
                  <Button variant="danger" onClick={onLeave}>
                    Leave
                  </Button>
                </div>
              </div>
            )}
          </div>
        </div>
      )}
    </section>
  )
}

function Faces({ room, members }: { room: Room; members: RoomMember[] }) {
  const here = members.filter((m) => m.connected)
  const shown = here.slice(0, here.length > 4 ? 3 : 4)
  const more = here.length - shown.length
  return (
    <span className="flex shrink-0 -space-x-2.5">
      {shown.map((m) => (
        <span key={m.id} className="rounded-full ring-2 ring-base-900">
          <RoomAvatar name={m.name} src={room.avatarOf(m.id)} />
        </span>
      ))}
      {more > 0 && (
        <span className="grid size-8 place-items-center rounded-full bg-base-700 text-xs font-semibold text-base-100 ring-2 ring-base-900">
          +{more}
        </span>
      )}
    </span>
  )
}

function People({ room, members }: { room: Room; members: RoomMember[] }) {
  const row = (m: RoomMember) => (
    <li key={m.id} className="flex min-h-11 items-center gap-2.5 px-2">
      <RoomAvatar name={m.name} src={room.avatarOf(m.id)} state={memberState(m)} />
      <span className="min-w-0 flex-1 truncate text-sm text-base-100">
        {m.name}
        {m.id === room.me?.id && <span className="text-base-500"> (you)</span>}
      </span>
      {m.host && <Badge tone="accent">Host</Badge>}
      <span
        data-status
        className={cx(
          'w-16 shrink-0 text-right text-xs',
          memberState(m) === 'away' ? 'text-base-500' : m.ready ? 'text-emerald-300' : 'text-amber-300',
        )}
      >
        {memberStatus(m)}
      </span>
    </li>
  )
  if (members.length <= 6) return <ul>{members.map(row)}</ul>
  const groups: Array<[string, RoomMember[]]> = [
    ['Watching', members.filter((m) => memberState(m) === 'ready')],
    ['Loading', members.filter((m) => memberState(m) === 'loading')],
    ['Away', members.filter((m) => memberState(m) === 'away')],
  ]
  return (
    <>
      {groups
        .filter(([, list]) => list.length > 0)
        .map(([title, list]) => (
          <Group key={title} title={`${title} (${list.length})`}>
            {list.map(row)}
          </Group>
        ))}
    </>
  )
}

function Group({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="pt-1">
      <p className="px-2 pt-1 pb-0.5 text-xs font-medium text-base-400">{title}</p>
      <ul>{children}</ul>
    </div>
  )
}

function Pinned({ children }: { children: ReactNode }) {
  return (
    <div data-grow="row" className="flex flex-wrap items-center gap-2.5 rounded-lg bg-accent-500/10 px-3 py-2 text-sm">
      {children}
    </div>
  )
}

function MenuItem({ children, hint, danger, onClick }: { children: ReactNode; hint?: string; danger?: boolean; onClick: () => void }) {
  return (
    <button
      type="button"
      role="menuitem"
      onClick={onClick}
      className={cx(
        'tap flex min-h-11 w-full flex-col justify-center rounded-lg px-3 py-1.5 text-left text-sm transition-colors hover:bg-base-750 focus-visible:bg-base-750 focus-visible:ring-2 focus-visible:ring-accent-400 focus-visible:outline-none focus-visible:ring-inset',
        danger ? 'text-red-300' : 'text-base-100',
      )}
    >
      {children}
      {hint && <span className="text-xs text-base-400">{hint}</span>}
    </button>
  )
}

function SettingRow({ label, hint, on, onChange }: { label: string; hint: string; on: boolean; onChange: (on: boolean) => void }) {
  return (
    <label className="flex min-h-14 cursor-pointer items-center justify-between gap-4 py-2.5">
      <span className="min-w-0">
        <span className="block text-sm text-base-100">{label}</span>
        <span className="block text-xs text-base-500">{hint}</span>
      </span>
      <Switch on={on} onChange={onChange} aria-label={label} />
    </label>
  )
}

function Feed({ room, quiet }: { room: Room; quiet: boolean }) {
  const feed = useRef<HTMLOListElement>(null)
  const atEnd = useRef(true)
  const handled = useRef(0)
  const handle = () => {
    handled.current = performance.now() + 300
  }
  const [leftAt, setLeftAt] = useState<number | null>(null)
  const newest = room.lines.at(-1)
  const last = newest?.id ?? 0
  const sentByMe = !!newest && newest.kind !== 'event' && isMine(room, newest)
  useEffect(() => {
    if (sentByMe) atEnd.current = true
    if (atEnd.current) feed.current?.scrollTo({ top: feed.current.scrollHeight })
  }, [last, sentByMe])
  useEffect(() => {
    if (atEnd.current) feed.current?.scrollTo({ top: feed.current.scrollHeight })
  }, [room.lines])
  useEffect(() => {
    let frame = 0
    const until = performance.now() + 320
    const follow = () => {
      const el = feed.current
      if (!el || !atEnd.current) return
      if (performance.now() > handled.current) el.scrollTop = el.scrollHeight
      if (performance.now() < until) frame = requestAnimationFrame(follow)
    }
    frame = requestAnimationFrame(follow)
    return () => cancelAnimationFrame(frame)
  }, [room.lines])
  const [picking, setPicking] = useState<number | null>(null)
  const pickLine = useCallback((line: RoomLine) => setPicking(line.id), [])
  const jump = useCallback((ref: number) => {
    const el = feed.current
    const to = el?.querySelector<HTMLElement>(`[data-message="${ref}"]`)
    if (!el || !to) return
    atEnd.current = false
    handle()
    const past = to.getBoundingClientRect().top - el.getBoundingClientRect().top
    el.scrollTo({ top: el.scrollTop + past - (el.clientHeight - to.clientHeight) / 2, behavior: motion() })
    const backgroundColor = 'color-mix(in srgb, var(--color-accent-500) 30%, transparent)'
    to.animate([{ backgroundColor }, { backgroundColor, offset: 0.4 }, {}], 1200)
  }, [])
  const here = new Set(room.lines.map((l) => l.ref))
  const picked = picking === null ? undefined : room.lines.find((l) => l.id === picking)
  const lastReactable = room.lines.findLast((l) => l.ref !== undefined)?.id
  const heard = room.lines.findLast((l) => l.kind === 'chat' && !isMine(room, l))
  const below = leftAt === null ? 0 : room.lines.filter((l) => l.id > leftAt && l.kind !== 'event' && !isMine(room, l)).length
  const sender = (l: RoomLine) => (l.kind === 'event' ? '' : (l.member ?? l.from ?? ''))
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <ol
        ref={feed}
        aria-label="Room messages"
        onKeyDown={(e) => {
          if (['ArrowUp', 'ArrowDown', 'PageUp', 'PageDown', 'Home', 'End', ' '].includes(e.key)) handle()
          if (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') return
          const from = e.target as HTMLElement
          if (!from.matches('[data-react-more]')) return
          const all = [...e.currentTarget.querySelectorAll<HTMLElement>('[data-react-more]')]
          const to = all[all.indexOf(from) + (e.key === 'ArrowUp' ? -1 : 1)]
          if (!to) return
          e.preventDefault()
          to.focus({ preventScroll: true })
          to.closest('li')?.scrollIntoView({ block: 'nearest' })
        }}
        onWheel={handle}
        onTouchMove={handle}
        onPointerDown={(e) => {
          if (e.target === e.currentTarget) handle()
        }}
        onScroll={(e) => {
          const el = e.currentTarget
          const end = el.scrollHeight - el.scrollTop - el.clientHeight < 24
          atEnd.current = end
          if (end && leftAt !== null) setLeftAt(null)
          if (!end && leftAt === null) setLeftAt(last)
        }}
        className="min-h-0 flex-1 space-y-1 overflow-y-auto overscroll-contain px-3 py-3 text-base scrollbar-thin"
      >
        {room.lines.length === 0 ? (
          <li className="grid h-full place-items-center py-6 text-center text-sm text-base-500">
            No messages yet. Pauses and jumps show up here too.
          </li>
        ) : (
          room.lines.map((l, i) => {
            const before = room.lines[i - 1]
            const cont = !!before && l.kind !== 'event' && !l.reply && sender(before) === sender(l)
            return (
              <Line
                key={l.id}
                line={l}
                mine={isMine(room, l)}
                src={room.avatarOf(l.member)}
                cont={cont}
                me={room.me?.id}
                onReact={room.reactTo}
                onPick={pickLine}
                onJump={l.reply && here.has(l.reply.id) ? jump : undefined}
                picking={picking === l.id}
                tabbable={l.id === lastReactable}
              />
            )
          })
        )}
      </ol>
      {picked && <ReactSheet line={picked} me={room.me?.id} onReact={(emoji) => room.reactTo(picked, emoji)} onClose={() => setPicking(null)} />}
      <div className="relative">
        {below > 0 && (
          <button
            type="button"
            onClick={(e) => {
              feed.current?.scrollTo({ top: feed.current.scrollHeight, behavior: motion() })
              if (e.detail === 0) [...(feed.current?.querySelectorAll<HTMLElement>('[data-react-more]') ?? [])].at(-1)?.focus({ preventScroll: true })
            }}
            className="press absolute bottom-2 left-1/2 min-h-9 -translate-x-1/2 animate-rise rounded-full bg-accent-500 px-3 text-xs font-semibold text-on-accent shadow-lg pointer-coarse:min-h-11"
          >
            {below} new {below === 1 ? 'message' : 'messages'} ↓
          </button>
        )}
      </div>
      {!quiet && (
        <p className="sr-only" aria-live="polite">
          {heard ? `${heard.from ?? 'Someone'}: ${heard.text}` : ''}
        </p>
      )}
    </div>
  )
}

const QUICK = ['👍', '😂', '❤️']
const HOLD_MS = 450

function useHold(onHold?: () => void) {
  const timer = useRef(0)
  const from = useRef<{ x: number; y: number } | null>(null)
  const held = useRef(false)
  if (!onHold) return undefined
  const stop = () => {
    window.clearTimeout(timer.current)
    from.current = null
  }
  return {
    onPointerDown: (e: ReactPointerEvent) => {
      held.current = false
      if (e.pointerType === 'mouse') return
      stop()
      from.current = { x: e.clientX, y: e.clientY }
      timer.current = window.setTimeout(() => {
        from.current = null
        held.current = true
        navigator.vibrate?.(10)
        onHold()
      }, HOLD_MS)
    },
    onPointerMove: (e: ReactPointerEvent) => {
      const at = from.current
      if (at && Math.hypot(e.clientX - at.x, e.clientY - at.y) > 10) stop()
    },
    onPointerUp: stop,
    onPointerCancel: stop,
    onClickCapture: (e: ReactMouseEvent) => {
      if (!held.current) return
      held.current = false
      e.preventDefault()
      e.stopPropagation()
    },
    onContextMenu: (e: ReactMouseEvent) => {
      if (window.getSelection()?.toString()) return
      e.preventDefault()
      onHold()
    },
  }
}

function answer(line: RoomLine) {
  if (line.ref === undefined) return
  setReplying({ id: line.ref, from: line.from ?? '', member: line.member ?? '', text: line.text })
  focusComposer()
}

function Quote({ quote, me, onJump }: { quote: RoomQuote; me?: string; onJump?: (ref: number) => void }) {
  const whose = quote.member === me ? 'You' : quote.from
  const said = (
    <>
      <ReplyIcon />
      <span className="max-w-[40%] shrink-0 truncate font-semibold">{whose}</span>
      <span className="min-w-0 truncate">{quote.text}</span>
    </>
  )
  const shape = 'flex h-6 max-w-full min-w-0 items-center gap-1.5 rounded text-left text-xs text-base-400'
  if (!onJump) return <span className={cx(shape, 'ml-12')}>{said}</span>
  return (
    <button
      type="button"
      onClick={() => onJump(quote.id)}
      aria-label={`Go to the message from ${whose}: ${quote.text}`}
      className={cx('tap ml-12 transition-colors hover:text-base-100', shape, focusRing)}
    >
      {said}
    </button>
  )
}

function Replying({
  me,
  dark = false,
  className,
  onDrop = focusComposer,
}: {
  me?: string
  dark?: boolean
  className?: string
  onDrop?: () => void
}) {
  const quote = useReplying()
  if (!quote) return null
  return (
    <div
      data-grow="row"
      role="status"
      className={cx(
        'flex min-h-11 items-center gap-2 rounded-lg pl-3 text-sm',
        dark ? 'bg-base-950/90 text-white ring-1 ring-white/15 backdrop-blur-md' : 'bg-base-850 text-base-100',
        className,
      )}
    >
      <ReplyIcon className="size-4 text-accent-300" />
      <span className="max-w-[50%] shrink-0 truncate">Replying to {quote.member === me ? 'yourself' : quote.from}</span>
      <span className={cx('min-w-0 flex-1 truncate', dark ? 'text-white/65' : 'text-base-400')}>{quote.text}</span>
      <button
        type="button"
        onClick={() => {
          setReplying(null)
          onDrop()
        }}
        aria-label="Don't reply"
        title="Don't reply"
        className={cx(
          'grid size-11 shrink-0 place-items-center rounded-lg transition-colors',
          dark ? 'text-white/70 hover:bg-white/10 hover:text-white' : 'text-base-300 hover:bg-base-800 hover:text-white',
          focusRing,
        )}
      >
        <HideGlyph icon="x" />
      </button>
    </div>
  )
}

const reactorNames = (r: LineReact, me?: string) => r.by.map((b) => (b.member === me ? 'you' : b.name)).join(', ')

function Pills({ reacts, me, onReact }: { reacts: LineReact[]; me?: string; onReact: (emoji: string) => void }) {
  return (
    <span data-grow="chips" className="mt-1 flex flex-wrap gap-1">
      {reacts.map((r) => {
        const mineToo = r.by.some((b) => b.member === me)
        const who = reactorNames(r, me)
        return (
          <button
            key={r.emoji}
            type="button"
            data-grow="chip"
            onClick={() => onReact(r.emoji)}
            aria-pressed={mineToo}
            aria-label={`${r.emoji} ${r.by.length}, from ${who}`}
            title={who}
            className={cx(
              'tap press relative flex h-7 items-center gap-1 rounded-full px-2 text-sm font-medium tabular-nums ring-1 transition-colors',
              mineToo ? 'bg-accent-500/20 text-accent-200 ring-accent-400/60 hover:bg-accent-500/30' : 'bg-base-850 text-base-300 ring-white/10 hover:bg-base-800',
            )}
          >
            <span className="text-base leading-none">{r.emoji}</span>
            <span key={r.by.length} data-grow="bump" className="inline-block">
              {r.by.length}
            </span>
          </button>
        )
      })}
    </span>
  )
}

function HoverBar({
  label,
  replyLabel,
  onReact,
  onPick,
  onReply,
  shown,
  tabbable,
}: {
  label: string
  replyLabel: string
  onReact: (emoji: string) => void
  onPick: () => void
  onReply: () => void
  shown: boolean
  tabbable: boolean
}) {
  return (
    <span
      className={cx(
        'absolute top-0.5 right-1 z-10 flex gap-0.5 rounded-lg bg-base-800 p-0.5 shadow-panel ring-1 ring-white/10 transition-opacity pointer-coarse:hidden',
        shown
          ? 'opacity-100'
          : 'pointer-events-none opacity-0 group-hover:pointer-events-auto group-hover:opacity-100 group-focus-within:pointer-events-auto group-focus-within:opacity-100',
      )}
    >
      {QUICK.map((e) => (
        <button
          key={e}
          type="button"
          tabIndex={-1}
          onClick={() => onReact(e)}
          aria-label={`Add ${e}`}
          className="grid size-8 place-items-center rounded-md text-lg transition-colors hover:bg-base-750"
        >
          {e}
        </button>
      ))}
      <button
        type="button"
        data-react-more
        tabIndex={tabbable ? 0 : -1}
        onClick={onPick}
        aria-label={label}
        aria-haspopup="dialog"
        className={cx('grid size-8 place-items-center rounded-md text-base-300 transition-colors hover:bg-base-750 hover:text-white', focusRing)}
      >
        <SmileIcon />
      </button>
      <button
        type="button"
        tabIndex={tabbable ? 0 : -1}
        onClick={onReply}
        aria-label={replyLabel}
        title="Reply"
        className={cx('grid size-8 place-items-center rounded-md text-base-300 transition-colors hover:bg-base-750 hover:text-white', focusRing)}
      >
        <ReplyIcon className="size-[1.125rem]" />
      </button>
    </span>
  )
}

const Line = memo(function Line({
  line,
  mine,
  src,
  cont,
  me,
  onReact,
  onPick,
  onJump,
  picking,
  tabbable,
}: {
  line: RoomLine
  mine: boolean
  src?: string
  cont: boolean
  me?: string
  onReact: (line: RoomLine, emoji: string) => void
  onPick: (line: RoomLine) => void
  onJump?: (ref: number) => void
  picking: boolean
  tabbable: boolean
}) {
  const reactable = line.ref !== undefined
  const react = (emoji: string) => onReact(line, emoji)
  const pick = () => onPick(line)
  const hold = useHold(reactable ? pick : undefined)
  if (line.kind === 'event')
    return (
      <li data-grow="row" className="py-1 text-center text-sm text-base-500">
        {line.text}
      </li>
    )
  const body =
    line.kind === 'react' || onlyEmoji(line.text) ? (
      <span className="block text-3xl leading-tight break-words">{line.text}</span>
    ) : (
      <span className="break-words text-base-100">{line.text}</span>
    )
  const pills = reactable && line.reacts?.length ? <Pills reacts={line.reacts} me={me} onReact={react} /> : null
  const said = line.text.length > 60 ? `${line.text.slice(0, 60)}…` : line.text
  const bar = reactable ? (
    <HoverBar
      label={`React to ${line.from ?? 'this message'}: ${said}`}
      replyLabel={`Reply to ${line.from ?? 'this message'}: ${said}`}
      onReact={react}
      onPick={pick}
      onReply={() => answer(line)}
      shown={picking}
      tabbable={tabbable}
    />
  ) : null
  const toMe = !mine && !!me && line.reply?.member === me
  const shell = cx(
    'group relative -mx-1.5 rounded-lg px-1.5',
    reactable && 'pointer-coarse:select-none [-webkit-touch-callout:none]',
    toMe
      ? 'bg-accent-500/10 shadow-[inset_3px_0_0_var(--color-accent-500)] hover:bg-accent-500/15'
      : picking
        ? 'bg-white/[0.06]'
        : reactable && 'hover:bg-white/[0.03]',
  )
  if (cont)
    return (
      <li data-grow="row" data-message={line.ref} className={cx(shell, 'pl-14')} {...hold}>
        <span className="block min-w-0">{body}</span>
        {pills}
        {bar}
      </li>
    )
  return (
    <li data-grow="row" data-message={line.ref} className={cx(shell, 'pt-2')} {...hold}>
      {line.reply && <Quote quote={line.reply} me={me} onJump={onJump} />}
      <span className="flex items-start gap-2.5">
        <RoomAvatar name={line.from ?? '?'} src={src} big />
        <span className="min-w-0 flex-1">
          <span className={cx('block text-sm font-semibold', mine ? 'text-accent-300' : 'text-base-300')}>{line.from}</span>
          {body}
          {pills}
        </span>
      </span>
      {bar}
    </li>
  )
})

function ReactSheet({
  line,
  me,
  onReact,
  onClose,
}: {
  line: RoomLine
  me?: string
  onReact: (emoji: string) => void
  onClose: () => void
}) {
  const ref = useDismiss<HTMLDivElement>(onClose)
  const first = useRef<HTMLButtonElement>(null)
  useEffect(() => {
    const back = document.activeElement instanceof HTMLElement && document.activeElement !== document.body ? document.activeElement : null
    first.current?.focus({ preventScroll: true })
    return () => {
      if (back?.isConnected && (!document.activeElement || document.activeElement === document.body)) back.focus({ preventScroll: true })
    }
  }, [])
  const mineToo = (e: string) => !!line.reacts?.some((r) => r.emoji === e && r.by.some((b) => b.member === me))
  const pick = (e: string, more: boolean) => {
    onReact(e)
    if (!more) onClose()
  }
  const emojiButton = (e: string, i: number, quick: boolean) => (
    <button
      key={e}
      ref={quick && i === 0 ? first : undefined}
      type="button"
      onClick={(ev) => pick(e, ev.shiftKey)}
      aria-pressed={mineToo(e)}
      aria-label={e}
      title={quick ? 'Hold Shift to add more' : undefined}
      className={cx(
        'grid h-11 min-w-0 place-items-center text-2xl transition-colors',
        quick ? 'rounded-full' : 'rounded-lg',
        mineToo(e) ? 'bg-accent-500/25 ring-1 ring-accent-400/60' : quick ? 'bg-base-850 hover:bg-base-750' : 'hover:bg-base-750',
        focusRing,
      )}
    >
      {e}
    </button>
  )
  return (
    <div
      ref={ref}
      role="dialog"
      aria-label={`React to ${line.from ?? 'this'}'s message`}
      className="absolute inset-x-2 bottom-2 z-20 max-h-[calc(100%-1rem)] animate-rise space-y-2 overflow-y-auto overscroll-contain rounded-xl bg-base-800 p-2 shadow-panel ring-1 ring-white/10 scrollbar-thin"
    >
      <p className="truncate px-1 text-sm text-base-400">
        <span className="font-semibold text-base-200">{line.from}</span> {line.text}
      </p>
      <div className="grid grid-cols-8 gap-1 pointer-coarse:@max-[25rem]:grid-cols-4" role="group" aria-label="Reactions">
        {REACTIONS.map((e, i) => emojiButton(e, i, true))}
      </div>
      <div
        className="grid max-h-[6.25rem] grid-cols-[repeat(auto-fill,minmax(2.75rem,1fr))] gap-1 overflow-y-auto overscroll-contain scrollbar-thin"
        role="group"
        aria-label="More emoji"
      >
        {EMOJI.filter((e) => !REACTIONS.includes(e)).map((e, i) => emojiButton(e, i, false))}
      </div>
      {!!line.reacts?.length && (
        <ul aria-label="Who reacted" className="space-y-1 border-t border-white/10 px-1 pt-2 text-sm text-base-300">
          {line.reacts.map((r) => (
            <li key={r.emoji} className="flex items-start gap-2">
              <span className="text-base leading-5">{r.emoji}</span>
              <span className="min-w-0 break-words">{reactorNames(r, me)}</span>
            </li>
          ))}
        </ul>
      )}
      <div className="flex flex-wrap justify-end gap-2">
        <Button
          size="sm"
          variant="primary"
          onClick={() => {
            onClose()
            answer(line)
          }}
        >
          Reply
        </Button>
        <Button
          size="sm"
          onClick={() => {
            void copyText(line.text).then((ok) => toast(ok ? 'Message copied' : "Couldn't copy that", ok ? 'info' : 'error'))
            onClose()
          }}
        >
          Copy text
        </Button>
        <Button size="sm" onClick={onClose}>
          Close
        </Button>
      </div>
    </div>
  )
}

function insertAt(box: HTMLInputElement | null, text: string, add: string, set: (next: string) => void) {
  const at = box?.selectionStart ?? text.length
  const end = box?.selectionEnd ?? at
  const next = text.slice(0, at) + add + text.slice(end)
  if (next.length > 500) return
  set(next)
  requestAnimationFrame(() => {
    if (!box) return
    if (window.matchMedia('(pointer: fine)').matches) box.focus()
    box.setSelectionRange(at + add.length, at + add.length)
  })
}

function EmojiButton({ onPick, disabled = false, dark = false }: { onPick: (emoji: string) => void; disabled?: boolean; dark?: boolean }) {
  const [open, setOpen] = useState(false)
  const ref = useDismiss<HTMLDivElement>(() => {
    focusOpener(ref.current)
    setOpen(false)
  }, open)
  return (
    <div ref={ref} className="contents">
      <button
        type="button"
        disabled={disabled}
        onClick={() => setOpen((o) => !o)}
        aria-label="Emoji"
        aria-expanded={open}
        aria-haspopup="dialog"
        className={cx(
          'tap grid size-10 shrink-0 place-items-center rounded-full transition-colors disabled:opacity-50 pointer-coarse:size-11',
          dark ? 'text-white/80 hover:bg-white/15 hover:text-white' : 'text-base-300 hover:bg-base-850 hover:text-white',
          open && (dark ? 'bg-white/15 text-white' : 'bg-base-850 text-white'),
        )}
      >
        <SmileIcon />
      </button>
      {open && (
        <div
          role="dialog"
          aria-label="Emoji"
          className="absolute bottom-full left-2 z-20 mb-2 grid max-h-[min(13rem,calc(100dvh-12rem))] w-[min(19.5rem,calc(100%-1rem))] animate-rise grid-cols-[repeat(auto-fill,minmax(2.75rem,1fr))] gap-1 overflow-y-auto overscroll-contain rounded-xl bg-base-800 p-1.5 shadow-panel ring-1 ring-white/10 scrollbar-thin [scrollbar-gutter:stable]"
        >
          {EMOJI.map((e) => (
            <button
              key={e}
              type="button"
              onClick={() => onPick(e)}
              aria-label={e}
              className="tap grid h-11 min-w-0 place-items-center rounded-lg text-2xl transition-colors hover:bg-base-750"
            >
              {e}
            </button>
          ))}
        </div>
      )}
    </div>
  )
}

function Composer({ room, away = false, reactions = true }: { room: Room; away?: boolean; reactions?: boolean }) {
  const text = useDraft()
  const replying = useReplying()
  const box = useRef<HTMLInputElement>(null)
  const say = () => {
    const t = text.trim()
    if (!t || away) return
    setDraft('')
    setReplying(null)
    void room.act('chat', { text: t, reply: replying?.id }).catch(() => {
      toast(NOT_REACHED)
      setReplying((now) => now ?? replying)
      setDraft((now) => {
        const both = now ? `${t} ${now}` : t
        return both.length <= 500 ? both : now
      })
    })
  }
  return (
    <div className="relative shrink-0 space-y-2 border-t border-line px-2.5 py-2.5">
      {reactions && (
        <div className="grid grid-cols-8 gap-1 pointer-coarse:@max-[25rem]:grid-cols-4" role="group" aria-label="Reactions">
          {REACTIONS.map((r) => (
            <button
              key={r}
              type="button"
              disabled={away}
              onClick={() => void room.act('react', { text: r }).catch(() => toast("That didn't reach the room."))}
              aria-label={`React ${r}`}
              className="tap press grid h-11 min-w-0 place-items-center rounded-full bg-base-850 text-2xl transition-colors hover:bg-base-800 disabled:opacity-50"
            >
              {r}
            </button>
          ))}
        </div>
      )}
      <Replying me={room.me?.id} />
      <form
        className="flex items-center gap-2"
        onSubmit={(e) => {
          e.preventDefault()
          say()
        }}
      >
        <EmojiButton disabled={away} onPick={(e) => insertAt(box.current, text, e, setDraft)} />
        <input
          ref={box}
          value={text}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key !== 'Escape' || !replying) return
            e.preventDefault()
            e.stopPropagation()
            setReplying(null)
          }}
          placeholder={away ? "You can send once you're back" : 'Message the room'}
          aria-label="Message"
          data-composer
          maxLength={500}
          className={cx(inputClass.replace('text-sm', 'text-base'), 'min-w-0 flex-1')}
        />
        <button
          type="submit"
          aria-label="Send"
          disabled={!text.trim() || away}
          className={cx(
            'press grid size-10 shrink-0 place-items-center rounded-full bg-accent-500 text-on-accent transition-colors hover:bg-accent-600 disabled:bg-base-800 disabled:text-base-500 pointer-coarse:size-11',
            focusRing,
          )}
        >
          <SendIcon className="size-[1.375rem] pointer-coarse:size-6" />
        </button>
      </form>
    </div>
  )
}

const svg = (d: string, w = 2) => (
  <svg viewBox="0 0 24 24" className="size-[1.125rem]" fill="none" stroke="currentColor" strokeWidth={w} strokeLinecap="round" strokeLinejoin="round" aria-hidden>
    <path d={d} />
  </svg>
)
const InviteIcon = () => svg('M9 11.5a3.5 3.5 0 1 0 0-7 3.5 3.5 0 0 0 0 7ZM3 20c0-3.3 2.7-5.5 6-5.5s6 2.2 6 5.5M19 8v6M16 11h6')
const SendIcon = ({ className = 'size-6' }: { className?: string }) => (
  <svg viewBox="0 0 24 24" className={cx('shrink-0', className)} fill="none" stroke="currentColor" strokeWidth={2.6} strokeLinecap="round" strokeLinejoin="round" aria-hidden>
    <path d="M12 20.75V3.5M4.25 11.25 12 3.5l7.75 7.75" />
  </svg>
)
const MoreIcon = () => (
  <svg viewBox="0 0 24 24" className="size-5" fill="currentColor" aria-hidden>
    <circle cx="5" cy="12" r="1.8" />
    <circle cx="12" cy="12" r="1.8" />
    <circle cx="19" cy="12" r="1.8" />
  </svg>
)
function HideGlyph({ icon }: { icon: HideIcon }) {
  return svg(icon === 'x' ? 'M6 6l12 12M18 6 6 18' : icon === 'right' ? 'M9 6l6 6-6 6' : 'M6 9l6 6 6-6', 2.2)
}

const SmileIcon = () => svg('M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18ZM8.5 14.5s1.2 1.8 3.5 1.8 3.5-1.8 3.5-1.8M9 9.5h.01M15 9.5h.01', 2)

export function ChatIcon() {
  return svg('M4 5h16v11H9l-5 4z')
}

export function RoomRow({
  room,
  unread,
  onOpen,
  label = 'Show chat',
  className,
}: {
  room: Room
  unread: number
  onOpen: () => void
  label?: string
  className?: string
}) {
  const view = room.view
  if (!view) return null
  const watching = connected(view.members)
  const latest = room.lines.findLast((l) => l.kind !== 'event')
  return (
    <section aria-label="Watch together" className={cx('rounded-xl bg-base-900', className)}>
      <button
        type="button"
        onClick={onOpen}
        aria-label={`${label}, ${watching} watching${unread ? `, ${unread} new` : ''}`}
        className="tap flex min-h-16 w-full items-center gap-3 rounded-xl px-3 py-2 text-left transition-colors hover:bg-base-850"
      >
        <Faces room={room} members={view.members} />
        <span className="min-w-0 flex-1">
          <span className="block truncate text-xs text-base-400">Watch together · {watching} watching</span>
          <span className="block truncate text-sm text-base-100">
            {room.knocks.length > 0 ? (
              `${names(room.knocks.map((k) => k.name))} ${room.knocks.length === 1 ? 'wants' : 'want'} to join`
            ) : latest ? (
              <>
                <span className="font-semibold text-base-300">{latest.from}</span> {latest.text}
              </>
            ) : (
              'No messages yet'
            )}
          </span>
        </span>
        {unread > 0 && (
          <span className="grid h-5 min-w-5 place-items-center rounded-full bg-accent-500 px-1.5 text-xs font-semibold text-on-accent">
            {unread > 9 ? '9+' : unread}
          </span>
        )}
        <span className="shrink-0 text-sm font-medium text-accent-300 max-sm:hidden">{label}</span>
      </button>
    </section>
  )
}

function useKeyboardHeight() {
  const [height, setHeight] = useState(0)
  useEffect(() => {
    const view = window.visualViewport
    if (!view) return
    const place = () => setHeight(Math.max(0, Math.round(window.innerHeight - view.height - view.offsetTop)))
    place()
    view.addEventListener('resize', place)
    view.addEventListener('scroll', place)
    return () => {
      view.removeEventListener('resize', place)
      view.removeEventListener('scroll', place)
    }
  }, [])
  return height
}

export function QuickSay({ room, onDone }: { room: Room; onDone: () => void }) {
  const [text, setText] = useState('')
  const replying = useReplying()
  const ref = useDismiss<HTMLFormElement>(onDone)
  const box = useRef<HTMLInputElement>(null)
  const [sending, setSending] = useState(false)
  const keyboard = useKeyboardHeight()
  useEffect(() => {
    const player = ref.current?.closest<HTMLElement>('[role="region"]')
    return () => {
      const lost = !document.activeElement || document.activeElement === document.body
      if (lost && keyScope() === 'player') player?.focus({ preventScroll: true })
    }
  }, [ref])
  const send = (kind: 'chat' | 'react', t: string, more = false) => {
    if (!t.trim() || sending) return
    const sent = room.act(kind, { text: t.trim(), ...(kind === 'chat' && { reply: replying?.id }) })
    if (kind === 'react') {
      void sent.catch(() => toast("That didn't reach the room."))
      if (more) box.current?.focus({ preventScroll: true })
      else onDone()
      return
    }
    setSending(true)
    sent.then(
      () => {
        setReplying((now) => (now === replying ? null : now))
        onDone()
      },
      () => {
        setSending(false)
        toast("That didn't reach the room.")
      },
    )
  }
  return (
    <form
      ref={ref}
      data-covers-subtitles
      onSubmit={(e) => {
        e.preventDefault()
        send('chat', text)
      }}
      style={{ bottom: `calc(${keyboard}px + max(0.75rem, env(safe-area-inset-bottom)))` }}
      className="pointer-events-auto absolute left-1/2 z-20 flex w-[min(46rem,calc(100%-2rem))] -translate-x-1/2 animate-rise items-center gap-1.5 rounded-full bg-base-950/90 p-1.5 ring-1 ring-white/15 backdrop-blur-md"
    >
      <Replying me={room.me?.id} dark className="absolute inset-x-4 bottom-full mb-2" onDrop={() => box.current?.focus({ preventScroll: true })} />
      {REACTIONS.map((r) => (
        <button
          key={r}
          type="button"
          onClick={(e) => send('react', r, e.shiftKey)}
          aria-label={`React ${r}`}
          title="Hold Shift to send more"
          className="tap grid size-11 shrink-0 place-items-center rounded-full bg-white/10 text-2xl transition-colors hover:bg-white/20 max-md:hidden [@media(max-height:32rem)]:hidden"
        >
          {r}
        </button>
      ))}
      <EmojiButton dark onPick={(e) => insertAt(box.current, text, e, setText)} />
      <input
        ref={box}
        value={text}
        onChange={(e) => setText(e.target.value)}
        placeholder="Say something…"
        aria-label="Say something to the room"
        maxLength={500}
        autoFocus
        className="h-11 min-w-0 flex-1 rounded-full bg-white/10 px-4 text-base text-white placeholder:text-white/50 focus:outline-none focus-visible:ring-2 focus-visible:ring-accent-400 sm:text-sm"
      />
      <button
        type="submit"
        aria-label="Send"
        disabled={!text.trim() || sending}
        className="tap grid size-11 shrink-0 place-items-center rounded-full bg-accent-500 text-on-accent transition-[background-color,opacity] hover:bg-accent-600 disabled:bg-white/15 disabled:text-white/60"
      >
        <SendIcon />
      </button>
      <button
        type="button"
        onClick={onDone}
        aria-label="Close"
        title="Close (Esc)"
        className="tap grid size-11 shrink-0 place-items-center rounded-full text-white/70 transition-colors hover:bg-white/10 hover:text-white"
      >
        <HideGlyph icon="x" />
      </button>
    </form>
  )
}
