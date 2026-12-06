import { useEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import { copyText } from '../lib/downloads'
import { cx } from '../lib/format'
import { useDismiss, walkMenu, menuItems } from '../lib/hooks'
import { isMine, memberState, memberStatus, setOverlay, useOverlay, type Room, type RoomLine, type RoomMember, type RoomPick } from '../lib/together'
import { toast } from '../lib/toast'
import { Badge, Button, Switch, TextInput } from './ui'
import { RoomAvatar } from './Together'

const REACTIONS = ['😂', '😮', '😭', '🔥', '❤️', '👏']

const EMOJI = [
  '😂', '🤣', '😅', '🥲', '😭', '😢',
  '😮', '😱', '🤯', '😳', '🤔', '👀',
  '😍', '🥰', '❤️', '😡', '😴', '💀',
  '🔥', '💯', '👏', '🙌', '🙏', '🎉',
]

const orSay = (did: Promise<unknown>) =>
  void did.catch((e: unknown) => toast(e instanceof Error ? e.message : "That didn't reach the room."))

const names = (all: string[]) =>
  all.length <= 2 ? all.join(' and ') : `${all.slice(0, 2).join(', ')} and ${all.length - 2} more`

export type HideIcon = 'x' | 'right' | 'down'

export interface RoomPanelProps {
  room: Room
  invite?: string
  canPick: boolean
  unshared?: boolean
  onPickRelease?: () => void
  onLeave: () => void
  onBrowse: () => void
  onPlayPick: (pick: RoomPick) => void
  onHide?: () => void
  hideIcon?: HideIcon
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
  onBrowse,
  onPlayPick,
  onHide,
  hideIcon,
  label = 'Watch together',
  now = false,
  footer,
  quiet = false,
  className,
  style,
}: RoomPanelProps) {
  const [pop, setPop] = useState<Pop>('')
  const [copied, setCopied] = useState(false)
  const [allPicks, setAllPicks] = useState(false)
  const overlay = useOverlay()
  const header = useDismiss<HTMLDivElement>(() => setPop(''), pop === 'people' || pop === 'invite' || pop === 'menu')
  const dialog = useDismiss<HTMLDivElement>(() => setPop(''), pop === 'settings' || pop === 'leave')
  const menu = useRef<HTMLDivElement>(null)
  const byKey = useRef(false)
  useEffect(() => {
    if (pop === 'menu' && byKey.current) menuItems(menu.current)[0]?.focus()
  }, [pop])

  const view = room.view
  const box = cx('@container relative flex flex-col overflow-hidden bg-base-900', className)
  const notice = (text: string, action: string) => (
    <section aria-label={label} className={cx(box, 'justify-center gap-3 p-4 text-sm text-base-300')} style={style}>
      <p>{text}</p>
      <Button size="sm" variant="secondary" className="self-start" onClick={onLeave}>
        {action}
      </Button>
      {footer}
    </section>
  )
  if (room.status === 'pending') return notice('Waiting for the host to let you in…', 'Cancel')
  if (room.status === 'refused') return notice("The host didn't let you in this time.", 'Watch on my own')
  if (room.status === 'ended') return notice("The room has ended, or its Yoru can't be reached.", 'Leave room')
  if (!view) return notice('Connecting to the room…', 'Leave room')

  const host = !!room.me?.host
  const hostName = view.members.find((m) => m.host)?.name
  const away = room.status === 'connecting'
  const sub = now
    ? [view.title, `Episode ${view.state.episode}`].filter(Boolean).join(' · ')
    : `${view.members.length} watching · ${host ? 'you host' : hostName ? `${hostName} hosts` : 'no host'}`
  const playing = [view.title, `Episode ${view.state.episode}`, view.state.audio === 'dub' ? 'English dub' : 'Japanese audio']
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
            aria-label={`People in the room, ${view.members.length} watching`}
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
              title="Hide chat"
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
                variant={copied ? 'secondary' : 'primary'}
                onClick={() => void copyText(invite).then((ok) => ok && setCopied(true))}
              >
                {copied ? 'Copied' : 'Copy link'}
              </Button>
            </div>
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
            <MenuItem onClick={() => setPop('settings')}>{host ? 'Room settings…' : 'Settings…'}</MenuItem>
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
                if (host) setPop('leave')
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
        <div className="max-h-[45%] shrink-0 space-y-2 overflow-y-auto px-2.5 pt-2.5 scrollbar-thin">
          {away && (
            <p role="status" className="rounded-lg bg-amber-500/10 px-3 py-2 text-sm text-amber-200">
              Reconnecting to the room…
            </p>
          )}
          {unshared && (
            <div role="status" className="flex flex-wrap items-center gap-2 rounded-lg bg-amber-500/10 px-3 py-2 text-sm text-amber-200">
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
            <div role="status" className="flex flex-wrap items-center gap-2 rounded-lg bg-amber-500/10 px-3 py-2 text-sm text-amber-200">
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
                  <Button size="sm" onClick={() => void room.act('unsuggest', { pick: p.id }).catch(() => {})}>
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

      {(pop === 'settings' || pop === 'leave') && (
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
                  <Button size="sm" onClick={() => setPop('')} autoFocus>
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
                  <Button onClick={() => setPop('')} autoFocus>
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
  const shown = members.slice(0, members.length > 4 ? 3 : 4)
  const more = members.length - shown.length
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
  return <div className="flex flex-wrap items-center gap-2.5 rounded-lg bg-accent-500/10 px-3 py-2 text-sm">{children}</div>
}

function MenuItem({ children, hint, danger, onClick }: { children: ReactNode; hint?: string; danger?: boolean; onClick: () => void }) {
  return (
    <button
      type="button"
      role="menuitem"
      onClick={onClick}
      className={cx(
        'tap flex min-h-11 w-full flex-col justify-center rounded-lg px-3 py-1.5 text-left text-sm transition-colors hover:bg-base-750 focus-visible:bg-base-750 focus-visible:outline-none',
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
  const [leftAt, setLeftAt] = useState<number | null>(null)
  const newest = room.lines.at(-1)
  const last = newest?.id ?? 0
  const sentByMe = !!newest && newest.kind !== 'event' && isMine(room, newest)
  useEffect(() => {
    if (atEnd.current || sentByMe) feed.current?.scrollTo({ top: feed.current.scrollHeight })
  }, [last, sentByMe])
  const heard = room.lines.findLast((l) => l.kind === 'chat' && !isMine(room, l))
  const below = leftAt === null ? 0 : room.lines.filter((l) => l.id > leftAt && l.kind !== 'event' && !isMine(room, l)).length
  const sender = (l: RoomLine) => (l.kind === 'event' ? '' : (l.member ?? l.from ?? ''))
  return (
    <div className="relative flex min-h-0 flex-1 flex-col">
      <ol
        ref={feed}
        aria-label="Room messages"
        onScroll={(e) => {
          const el = e.currentTarget
          const end = el.scrollHeight - el.scrollTop - el.clientHeight < 24
          atEnd.current = end
          if (end && leftAt !== null) setLeftAt(null)
          if (!end && leftAt === null) setLeftAt(last)
        }}
        className="min-h-0 flex-1 space-y-1 overflow-y-auto overscroll-contain px-3 py-3 text-sm scrollbar-thin"
      >
        {room.lines.length === 0 ? (
          <li className="grid h-full place-items-center py-6 text-center text-xs text-base-500">
            No messages yet. Pauses and jumps show up here too.
          </li>
        ) : (
          room.lines.map((l, i) => {
            const before = room.lines[i - 1]
            const cont = !!before && l.kind !== 'event' && sender(before) === sender(l)
            return <Line key={l.id} line={l} mine={isMine(room, l)} src={room.avatarOf(l.member)} cont={cont} />
          })
        )}
      </ol>
      {below > 0 && (
        <button
          type="button"
          onClick={() => feed.current?.scrollTo({ top: feed.current.scrollHeight, behavior: 'smooth' })}
          className="press absolute bottom-2 left-1/2 min-h-9 -translate-x-1/2 rounded-full bg-accent-500 px-3 text-xs font-semibold text-on-accent shadow-lg pointer-coarse:min-h-11"
        >
          {below} new {below === 1 ? 'message' : 'messages'} ↓
        </button>
      )}
      {!quiet && (
        <p className="sr-only" aria-live="polite">
          {heard ? `${heard.from ?? 'Someone'}: ${heard.text}` : ''}
        </p>
      )}
    </div>
  )
}

export function Line({ line, mine, src, cont = false }: { line: RoomLine; mine: boolean; src?: string; cont?: boolean }) {
  if (line.kind === 'event') return <li className="py-1 text-center text-xs text-base-500">{line.text}</li>
  const body =
    line.kind === 'react' ? (
      <span className="text-xl leading-none">{line.text}</span>
    ) : (
      <span className="break-words text-base-100">{line.text}</span>
    )
  if (cont) return <li className="pl-[2.625rem]">{body}</li>
  return (
    <li className="flex items-start gap-2.5 pt-1.5">
      <RoomAvatar name={line.from ?? '?'} src={src} />
      <span className="min-w-0">
        <span className={cx('block text-xs font-semibold', mine ? 'text-accent-300' : 'text-base-300')}>{line.from}</span>
        {body}
      </span>
    </li>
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
  const ref = useDismiss<HTMLDivElement>(() => setOpen(false), open)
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
          className="absolute bottom-full left-2 z-20 mb-2 grid animate-rise grid-cols-6 gap-1 rounded-xl bg-base-800 p-1.5 shadow-panel ring-1 ring-white/10"
        >
          {EMOJI.map((e) => (
            <button
              key={e}
              type="button"
              onClick={() => onPick(e)}
              aria-label={e}
              className="tap grid size-10 place-items-center rounded-lg text-xl transition-colors hover:bg-base-750 pointer-coarse:size-11"
            >
              {e}
            </button>
          ))}
        </div>
      )}
    </div>
  )
}

export function Composer({ room, away = false, reactions = true }: { room: Room; away?: boolean; reactions?: boolean }) {
  const [text, setText] = useState('')
  const box = useRef<HTMLInputElement>(null)
  const say = () => {
    const t = text.trim()
    if (!t || away) return
    setText('')
    void room.act('chat', { text: t }).catch(() => setText((now) => now || t))
  }
  return (
    <div className="relative shrink-0 space-y-2 border-t border-line px-2.5 py-2.5">
      {reactions && (
        <div className="flex gap-1" role="group" aria-label="Reactions">
          {REACTIONS.map((r) => (
            <button
              key={r}
              type="button"
              disabled={away}
              onClick={() => void room.act('react', { text: r }).catch(() => toast("That didn't reach the room."))}
              aria-label={`React ${r}`}
              className="tap grid size-9 place-items-center rounded-full bg-base-850 text-lg transition-colors hover:bg-base-800 disabled:opacity-50 pointer-coarse:size-11"
            >
              {r}
            </button>
          ))}
        </div>
      )}
      <form
        className="flex items-center gap-2"
        onSubmit={(e) => {
          e.preventDefault()
          say()
        }}
      >
        <EmojiButton disabled={away} onPick={(e) => insertAt(box.current, text, e, setText)} />
        <TextInput
          ref={box}
          value={text}
          onChange={(e) => setText(e.target.value)}
          placeholder={away ? "Messages send once you're back" : 'Message the room'}
          aria-label="Message"
          maxLength={500}
          disabled={away}
          className="min-w-0 flex-1"
        />
        <Button type="submit" variant="primary" aria-label="Send" disabled={!text.trim() || away} className="size-10 px-0 pointer-coarse:size-11">
          <SendIcon />
        </Button>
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
const SendIcon = () => svg('M5 12h14M13 6l6 6-6 6', 2.2)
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
  const latest = room.lines.findLast((l) => l.kind !== 'event')
  return (
    <section aria-label="Watch together" className={cx('rounded-xl bg-base-900', className)}>
      <button
        type="button"
        onClick={onOpen}
        aria-label={`${label}, ${view.members.length} watching${unread ? `, ${unread} new` : ''}`}
        className="tap flex min-h-16 w-full items-center gap-3 rounded-xl px-3 py-2 text-left transition-colors hover:bg-base-850"
      >
        <Faces room={room} members={view.members} />
        <span className="min-w-0 flex-1">
          <span className="block truncate text-xs text-base-400">Watch together · {view.members.length} watching</span>
          <span className="block truncate text-sm text-base-100">
            {latest ? (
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

export function QuickSay({ room, onDone }: { room: Room; onDone: () => void }) {
  const [text, setText] = useState('')
  const ref = useDismiss<HTMLFormElement>(onDone)
  const box = useRef<HTMLInputElement>(null)
  const [sending, setSending] = useState(false)
  const send = (kind: 'chat' | 'react', t: string) => {
    if (!t.trim() || sending) return
    const sent = room.act(kind, { text: t.trim() })
    if (kind === 'react') {
      void sent.catch(() => toast("That didn't reach the room."))
      onDone()
      return
    }
    setSending(true)
    sent.then(onDone, () => {
      setSending(false)
      toast("That didn't reach the room.")
    })
  }
  return (
    <form
      ref={ref}
      onSubmit={(e) => {
        e.preventDefault()
        send('chat', text)
      }}
      className="pointer-events-auto absolute bottom-24 left-1/2 z-20 flex w-[min(40rem,calc(100%-2rem))] -translate-x-1/2 animate-rise items-center gap-1.5 rounded-full bg-base-950/90 p-1.5 ring-1 ring-white/15 backdrop-blur-md"
    >
      {REACTIONS.map((r) => (
        <button
          key={r}
          type="button"
          onClick={() => send('react', r)}
          aria-label={`React ${r}`}
          className="tap grid size-11 shrink-0 place-items-center rounded-full bg-white/10 text-xl transition-colors hover:bg-white/20 max-sm:hidden [@media(max-height:32rem)]:hidden"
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
        className="tap grid size-11 shrink-0 place-items-center rounded-full bg-accent-500 text-on-accent disabled:opacity-50"
      >
        <SendIcon />
      </button>
    </form>
  )
}
