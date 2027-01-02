import { useState } from 'react'
import { cx } from '../lib/format'
import { useAccess } from '../lib/queries'
import { onlyEmoji, useRoomToasts, type Room, type ToastLine } from '../lib/together'
import { Button, TextInput } from './ui'

export const ReplyIcon = ({ className = 'size-3.5' }: { className?: string }) => (
  <svg viewBox="0 0 24 24" className={cx('shrink-0', className)} fill="none" stroke="currentColor" strokeWidth={2} strokeLinecap="round" strokeLinejoin="round" aria-hidden>
    <path d="M20 18v-2a4 4 0 0 0-4-4H4M9 17l-5-5 5-5" />
  </svg>
)

export function RoomAvatar({
  name,
  src,
  state,
  big = false,
}: {
  name: string
  src?: string
  state?: 'ready' | 'loading' | 'away'
  big?: boolean
}) {
  const [broken, setBroken] = useState('')
  return (
    <span
      aria-hidden
      className={cx(
        'relative grid shrink-0 place-items-center rounded-full bg-base-700 font-semibold text-base-100 uppercase',
        big ? 'size-10 text-sm' : 'size-8 text-xs',
      )}
    >
      {src && broken !== src ? (
        <img src={src} alt="" draggable={false} onError={() => setBroken(src)} className={cx('rounded-full object-cover', big ? 'size-10' : 'size-8')} />
      ) : (
        ([...name.trim()][0] ?? '?')
      )}
      {state && (
        <span
          className={cx(
            'absolute -right-0.5 -bottom-0.5 size-3 rounded-full ring-2 ring-base-900',
            state === 'away' ? 'bg-base-500' : state === 'ready' ? 'bg-emerald-400' : 'bg-amber-400',
          )}
        />
      )}
    </span>
  )
}

export function StrayCard({
  roomTitle,
  roomEpisode,
  title,
  episode,
  busy,
  error,
  onSuggest,
  onPlay,
  onBack,
  onLeave,
}: {
  roomTitle: string
  roomEpisode: number
  title: string
  episode: number
  busy: boolean
  error: string
  onSuggest: () => void
  onPlay?: () => void
  onBack: () => void
  onLeave: () => void
}) {
  return (
    <div className="grid aspect-video place-items-center bg-base-900 p-4 text-center sm:rounded-xl">
      <div className="max-w-md space-y-3">
        <h2 className="text-base font-semibold text-white">You're in a room</h2>
        <p className="text-sm text-base-300">
          The room is watching {roomTitle || 'something else'}, episode {roomEpisode}.
          {onPlay ? " You can change what's playing now." : " The host changes what's playing."}
        </p>
        <div className="flex flex-wrap justify-center gap-2">
          {onPlay ? (
            <Button variant="primary" onClick={onPlay}>
              Play for everyone
            </Button>
          ) : (
            <Button variant="primary" onClick={onSuggest} disabled={busy}>
              {busy ? 'Suggesting…' : `Suggest ${title ? 'this' : 'this episode'} to the room`}
            </Button>
          )}
          <Button variant="secondary" onClick={onBack}>
            Back to the room
          </Button>
        </div>
        <p className="text-xs text-base-500">
          {title ? `${title} · Episode ${episode}` : `Episode ${episode}`}
        </p>
        {error && <p className="text-xs text-red-300">{error}</p>}
        <Button size="sm" variant="ghost" onClick={onLeave} className="text-red-300 hover:text-red-200">
          Leave the room and watch this
        </Button>
      </div>
    </div>
  )
}

export function JoinCard({
  title,
  name: suggested,
  host = false,
  onJoin,
  onName,
  onCancel,
}: {
  title: string
  name: string
  host?: boolean
  onJoin: (name: string) => Promise<unknown>
  onName?: (name: string) => void
  onCancel?: () => void
}) {
  const [typed, setTyped] = useState<string | null>(null)
  const name = typed ?? suggested
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const fallback = host ? 'Host' : 'Friend'
  const renames = useAccess().data?.host === true
  const join = async () => {
    setBusy(true)
    setError('')
    try {
      await onJoin(name.trim() || fallback)
      if (name.trim()) onName?.(name.trim())
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e))
      setBusy(false)
    }
  }
  return (
    <section className="surface space-y-4 p-4" aria-label={host ? 'Open a room' : 'Join the room'}>
      <div>
        <h2 className="text-sm font-semibold text-white">Watch {title} together</h2>
        <p className="mt-0.5 text-xs text-base-400">
          {host
            ? 'Friends with their own Yoru join from a link, and everyone plays, pauses and jumps in step.'
            : 'You are joining a room. Everyone plays, pauses and jumps in step.'}
        </p>
      </div>
      <form
        className="space-y-1.5"
        onSubmit={(e) => {
          e.preventDefault()
          void join()
        }}
      >
        <label htmlFor="together-name" className="block text-xs font-medium text-base-300">
          Your name
        </label>
        <div className="flex flex-wrap items-center gap-2">
          <TextInput
            id="together-name"
            value={name}
            onChange={(e) => setTyped(e.target.value)}
            placeholder={fallback}
            maxLength={32}
            autoComplete="off"
            autoFocus
            className="min-w-0 flex-1 sm:max-w-xs"
          />
          <span className="flex gap-2">
            {onCancel && (
              <Button variant="ghost" onClick={onCancel} disabled={busy && !host}>
                Cancel
              </Button>
            )}
            <Button type="submit" variant="primary" disabled={busy}>
              {host ? (busy ? 'Opening…' : 'Open room') : busy ? 'Joining…' : 'Join'}
            </Button>
          </span>
        </div>
        <p className="text-xs text-base-500">
          {renames ? 'How everyone in the room sees you, and your name in Yoru.' : 'How everyone in the room sees you.'} Left empty,
          you're {fallback}.
        </p>
      </form>
      {error && <p className="text-sm text-red-300">{error}</p>}
    </section>
  )
}

export function RoomToast({ room, line, big = false }: { room: Room; line: ToastLine; big?: boolean }) {
  if (line.kind === 'react' && (line.count ?? 1) > 1) {
    return (
      <span
        data-grow="row"
        className={cx(
          'rounded-full bg-base-950/85 px-3 py-1 text-2xl leading-tight text-white ring-1 ring-white/10 backdrop-blur-sm',
          big && 'lg:px-4 lg:text-4xl',
        )}
      >
        {line.text}{' '}
        <span key={line.count} data-grow="bump" className={cx('inline-block text-sm font-semibold tabular-nums', big && 'lg:text-base')}>
          ×{line.count}
        </span>
      </span>
    )
  }
  if (line.kind === 'event') {
    return (
      <span
        data-grow="row"
        className={cx(
          'rounded-full bg-base-950/85 px-3 py-1 text-xs text-white/85 ring-1 ring-white/10 backdrop-blur-sm',
          big && 'lg:px-4 lg:py-1.5 lg:text-sm',
        )}
      >
        {line.text}
      </span>
    )
  }
  return (
    <span
      data-grow="row"
      className={cx(
        'flex max-w-full items-start gap-2 rounded-xl bg-base-950/90 py-1.5 pr-3 pl-1.5 text-left ring-1 ring-white/10 backdrop-blur-sm',
        big && 'lg:gap-2.5 lg:rounded-2xl lg:py-2 lg:pr-4 lg:pl-2',
      )}
    >
      <RoomAvatar name={line.from ?? '?'} src={room.avatarOf(line.member)} big={big} />
      <span className="min-w-0">
        {line.reply && (
          <span className={cx('flex items-center gap-1 text-xs text-white/65', big && 'lg:text-sm')}>
            <ReplyIcon />
            <span className="min-w-0 truncate">
              {line.reply.member === room.me?.id ? 'You' : line.reply.from}: {line.reply.text}
            </span>
          </span>
        )}
        <span className={cx('block truncate text-xs font-semibold text-accent-300', big && 'lg:text-sm')}>{line.from}</span>
        {line.kind === 'react' || onlyEmoji(line.text) ? (
          <span className={cx('line-clamp-4 text-2xl leading-tight break-words', big && 'lg:text-4xl')}>{line.text}</span>
        ) : (
          <span className={cx('line-clamp-4 text-sm leading-snug break-words text-white', big && 'lg:text-lg')}>{line.text}</span>
        )}
      </span>
    </span>
  )
}

export function TogetherToasts({ room, on, big = false }: { room: Room; on: boolean; big?: boolean }) {
  const { lines, more } = useRoomToasts(room, on)
  const waiting = !!room.view?.state.waiting && room.waitingFor.length > 0
  const waitingLine = `Waiting for ${room.waitingFor.length === 1 ? room.waitingFor[0] : `${room.waitingFor.length} people`}…`
  return (
    <>
      <p role="status" className="sr-only">
        {on && waiting ? waitingLine : ''}
      </p>
      <div
        aria-hidden
        className={cx(
          'pointer-events-none absolute top-16 right-3 z-10 flex w-72 max-w-[70%] flex-col items-end gap-1.5 sm:top-4 sm:right-4',
          big && 'lg:top-6 lg:right-6 lg:w-[26rem] lg:max-w-[40%] lg:gap-2',
        )}
      >
        {waiting && (
          <span data-grow="row" className={cx('rounded-full bg-base-950/75 px-3 py-1 text-xs text-amber-200 backdrop-blur-sm', big && 'lg:px-4 lg:py-1.5 lg:text-sm')}>
            {waitingLine}
          </span>
        )}
        {lines.map((line) => (
          <RoomToast key={line.id} room={room} line={line} big={big} />
        ))}
        <MoreToasts more={more} big={big} />
      </div>
    </>
  )
}

export function MoreToasts({ more, big = false }: { more: number; big?: boolean }) {
  if (more <= 0) return null
  return (
    <span data-grow="row" className={cx('rounded-full bg-base-950/75 px-3 py-1 text-xs text-white/80 backdrop-blur-sm', big && 'lg:px-4 lg:py-1.5 lg:text-sm')}>
      +{more} more in the chat
    </span>
  )
}
