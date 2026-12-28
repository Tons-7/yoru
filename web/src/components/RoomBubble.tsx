import { useState } from 'react'
import { useMatch, useNavigate } from 'react-router-dom'
import { cx } from '../lib/format'
import { focusOpener, useDismiss } from '../lib/hooks'
import { useDockDrag, useMiniCorner, type Corner } from '../lib/miniplayer'
import { useRoomSession } from '../lib/roomSession'
import { useOverlay, useRoomToasts, useUnread } from '../lib/together'
import { RoomPanel } from './RoomPanel'
import { MoreToasts, RoomAvatar, RoomToast } from './Together'
import { Button } from './ui'

const PLACE: Record<Corner, string> = {
  tl: 'top-[calc(5rem+env(safe-area-inset-top))] left-4',
  tr: 'top-[calc(5rem+env(safe-area-inset-top))] right-4',
  bl: 'bottom-4 left-4 max-sm:bottom-[calc(4.5rem+env(safe-area-inset-bottom))]',
  br: 'right-4 bottom-32 max-sm:bottom-[calc(10.5rem+env(safe-area-inset-bottom))]',
}

const PAST_MINI: Record<Corner, string> = {
  tl: 'top-[calc(21.5rem+env(safe-area-inset-top))] left-4 max-sm:top-[calc(10rem+env(safe-area-inset-top))]',
  tr: 'top-[calc(21.5rem+env(safe-area-inset-top))] right-4 max-sm:top-[calc(10rem+env(safe-area-inset-top))]',
  bl: 'bottom-[18rem] left-4 max-sm:bottom-[calc(10.5rem+env(safe-area-inset-bottom))]',
  br: 'right-4 bottom-[23.5rem] max-sm:bottom-[calc(15.5rem+env(safe-area-inset-bottom))]',
}

const ROOM: Record<Corner, string> = {
  tl: 'max-h-[calc(100dvh-9rem-env(safe-area-inset-top))]',
  tr: 'max-h-[calc(100dvh-9rem-env(safe-area-inset-top))]',
  bl: 'max-h-[calc(100dvh-9rem)] max-sm:max-h-[calc(100dvh-9rem-env(safe-area-inset-top)-env(safe-area-inset-bottom))]',
  br: 'max-h-[calc(100dvh-12rem)] max-sm:max-h-[calc(100dvh-14.5rem-env(safe-area-inset-top)-env(safe-area-inset-bottom))]',
}

const ROOM_PAST_MINI: Record<Corner, string> = {
  tl: 'max-h-[calc(100dvh-25.5rem-env(safe-area-inset-top))] max-sm:max-h-[calc(100dvh-14rem-env(safe-area-inset-top))]',
  tr: 'max-h-[calc(100dvh-25.5rem-env(safe-area-inset-top))] max-sm:max-h-[calc(100dvh-14rem-env(safe-area-inset-top))]',
  bl: 'max-h-[calc(100dvh-22rem)] max-sm:max-h-[calc(100dvh-14.5rem-env(safe-area-inset-top)-env(safe-area-inset-bottom))]',
  br: 'max-h-[calc(100dvh-27.5rem)] max-sm:max-h-[calc(100dvh-19.5rem-env(safe-area-inset-top)-env(safe-area-inset-bottom))]',
}

export function RoomBubble({ hidden = false }: { hidden?: boolean }) {
  const { room, inRoom, seat, together, leave, invite, canPick } = useRoomSession()
  const live = inRoom || (!!seat && !!room.view && room.status === 'connecting')
  const match = useMatch('/watch/:animeId/:episode')
  const navigate = useNavigate()
  const miniCorner = useMiniCorner()
  const { corner, ref: dockRef, onPointerDownCapture, onClickCapture } = useDockDrag(live, 'yoru.together.corner', 'tl')
  const [open, setOpen] = useState(false)
  const overlay = useOverlay()
  const card = useDismiss<HTMLDivElement>(() => {
    focusOpener(card.current)
    setOpen(false)
  }, open && !hidden)

  const view = room.view
  const state = view?.state
  const onRoomPage =
    !!match && !!state && Number(match.params.animeId) === state.animeId && Number(match.params.episode) === state.episode
  const visible = live && !!view && !!state && !!together && !onRoomPage
  if (open && !visible) setOpen(false)
  const toasts = useRoomToasts(room, visible && !hidden && !open && overlay)
  const unread = useUnread(room, open || !visible)
  if (!visible || hidden) return null
  const asking = room.knocks.length > 0
  const messages = unread - room.knocks.length
  const mine = room.me?.id
  const others = view.members.filter((m) => m.id !== mine)
  const faces = (others.length ? others : view.members).slice(0, others.length > 2 ? 1 : 2)
  const more = Math.max(0, others.length - faces.length)

  const left = corner.endsWith('l')
  const top = corner.startsWith('t')
  const pastMini = miniCorner === corner
  const watching = inRoom ? `${view.members.filter((m) => m.connected).length} watching` : 'reconnecting'
  const openRoom = () => {
    setOpen(false)
    navigate(`/watch/${state.animeId}/${state.episode}?together=${encodeURIComponent(together.href)}`, { replace: !!match })
  }

  return (
    <div
      ref={dockRef}
      className={cx(
        'fixed z-40 flex animate-fade-in gap-2',
        left ? 'flex-row' : 'flex-row-reverse',
        top ? 'items-start' : 'items-end',
        (pastMini ? PAST_MINI : PLACE)[corner],
      )}
    >
      <div ref={card} className="relative shrink-0">
        <div onPointerDownCapture={onPointerDownCapture} onClickCapture={onClickCapture}>
          <button
            type="button"
            onClick={() => setOpen((o) => !o)}
            aria-expanded={open}
            aria-label={`Watch together room, ${watching}${asking ? ', someone wants to join' : ''}${messages > 0 ? `, ${messages} new ${messages === 1 ? 'message' : 'messages'}` : ''}`}
            title={`Watch together · ${watching}`}
            className="tap relative grid size-12 cursor-grab touch-none place-items-center rounded-full bg-base-850 shadow-xl ring-1 shadow-black/60 ring-white/15 select-none hover:bg-base-800 active:cursor-grabbing"
          >
            <span className={cx('flex -space-x-3', !inRoom && 'animate-pulse opacity-50')}>
              {faces.map((m) => (
                <span key={m.id} className="rounded-full ring-2 ring-base-850">
                  <RoomAvatar name={m.name} src={room.avatarOf(m.id)} />
                </span>
              ))}
              {more > 0 && (
                <span className="grid size-8 place-items-center rounded-full bg-base-700 text-xs font-semibold text-base-100 ring-2 ring-base-850">
                  +{more}
                </span>
              )}
            </span>
            {unread > 0 && (
              <span className="absolute -top-1 -right-1 grid h-5 min-w-5 place-items-center rounded-full bg-accent-500 px-1 text-[11px] font-semibold text-on-accent ring-2 ring-base-950">
                {unread > 9 ? '9+' : unread}
              </span>
            )}
          </button>
        </div>

        {open && (
          <div
            className={cx(
              'absolute z-10 h-[32rem] min-h-56 w-80 max-w-[calc(100vw-2rem)] animate-rise',
              (pastMini ? ROOM_PAST_MINI : ROOM)[corner],
              top ? 'top-full mt-2' : 'bottom-full mb-2',
              left ? 'left-0' : 'right-0',
            )}
          >
            <RoomPanel
              room={room}
              invite={invite}
              canPick={canPick}
              label="Watch together room"
              now
              onLeave={() => {
                setOpen(false)
                leave()
              }}
              onBrowse={() => {
                setOpen(false)
                navigate('/search')
              }}
              onPlayPick={(pick) => {
                setOpen(false)
                navigate(`/watch/${pick.animeId}/${pick.episode}`, { replace: !!match })
              }}
              footer={
                <div className="shrink-0 border-t border-line px-2.5 py-2.5">
                  <Button variant="primary" onClick={openRoom} className="w-full">
                    Back to the room
                  </Button>
                </div>
              }
              className="h-full rounded-xl shadow-2xl ring-1 shadow-black/60 ring-line"
            />
          </div>
        )}
      </div>

      {(toasts.lines.length > 0 || toasts.more > 0) && (
        <div aria-hidden className={cx('pointer-events-none flex w-72 max-w-[60vw] flex-col gap-1.5', left ? 'items-start' : 'items-end')}>
          {toasts.lines.map((line) => (
            <RoomToast key={line.id} room={room} line={line} />
          ))}
          <MoreToasts more={toasts.more} />
        </div>
      )}
    </div>
  )
}
