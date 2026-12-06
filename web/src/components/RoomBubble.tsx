import { useState } from 'react'
import { useMatch, useNavigate } from 'react-router-dom'
import { cx } from '../lib/format'
import { useDismiss } from '../lib/hooks'
import { useDockDrag, useMiniCorner, type Corner } from '../lib/miniplayer'
import { useRoomSession } from '../lib/roomSession'
import { useOverlay, useRoomToasts, useUnread } from '../lib/together'
import { RoomPanel } from './RoomPanel'
import { MoreToasts, RoomAvatar, RoomToast } from './Together'
import { Button } from './ui'

const PLACE: Record<Corner, string> = {
  tl: 'top-20 left-4',
  tr: 'top-20 right-4',
  bl: 'bottom-4 left-4 max-sm:bottom-[calc(4.5rem+env(safe-area-inset-bottom))]',
  br: 'right-4 bottom-32 max-sm:bottom-[calc(10.5rem+env(safe-area-inset-bottom))]',
}

const PAST_MINI: Record<Corner, string> = {
  tl: 'top-[21.5rem] left-4 max-sm:top-[10rem]',
  tr: 'top-[21.5rem] right-4 max-sm:top-[10rem]',
  bl: 'bottom-[18rem] left-4 max-sm:bottom-[calc(10.5rem+env(safe-area-inset-bottom))]',
  br: 'right-4 bottom-[23.5rem] max-sm:bottom-[calc(15.5rem+env(safe-area-inset-bottom))]',
}

export function RoomBubble({ hidden = false }: { hidden?: boolean }) {
  const { room, inRoom, together, leave, invite, canPick } = useRoomSession()
  const match = useMatch('/watch/:animeId/:episode')
  const navigate = useNavigate()
  const miniCorner = useMiniCorner()
  const { corner, ref: dockRef, onPointerDownCapture, onClickCapture } = useDockDrag(inRoom, 'yoru.together.corner', 'tl')
  const [open, setOpen] = useState(false)
  const overlay = useOverlay()
  const card = useDismiss<HTMLDivElement>(() => setOpen(false), open)

  const view = room.view
  const state = view?.state
  const onRoomPage =
    !!match && !!state && Number(match.params.animeId) === state.animeId && Number(match.params.episode) === state.episode
  const visible = inRoom && !!view && !!state && !!together && !onRoomPage
  const toasts = useRoomToasts(room, visible && !hidden && !open && overlay)
  const unread = useUnread(room, open || !visible)
  if (!visible || hidden) return null
  const mine = room.me?.id
  const others = view.members.filter((m) => m.id !== mine)
  const faces = (others.length ? others : view.members).slice(0, others.length > 2 ? 1 : 2)
  const more = Math.max(0, others.length - faces.length)

  const left = corner.endsWith('l')
  const top = corner.startsWith('t')
  const people = view.members
  const openRoom = () => {
    setOpen(false)
    navigate(`/watch/${state.animeId}/${state.episode}?together=${encodeURIComponent(together.href)}`)
  }

  return (
    <div
      ref={dockRef}
      className={cx(
        'fixed z-40 flex gap-2',
        left ? 'flex-row' : 'flex-row-reverse',
        top ? 'items-start' : 'items-end',
        (miniCorner === corner ? PAST_MINI : PLACE)[corner],
      )}
    >
      <div ref={card} className="relative shrink-0">
        <div onPointerDownCapture={onPointerDownCapture} onClickCapture={onClickCapture}>
          <button
            type="button"
            onClick={() => setOpen((o) => !o)}
            aria-expanded={open}
            aria-label={`Watch together room, ${people.length} watching${unread ? `, ${unread} new ${unread === 1 ? 'message' : 'messages'}` : ''}`}
            title={`Watch together · ${people.length} watching`}
            className="tap relative grid size-12 cursor-grab touch-none place-items-center rounded-full bg-base-850 shadow-xl ring-1 shadow-black/60 ring-white/15 select-none hover:bg-base-800 active:cursor-grabbing"
          >
            <span className="flex -space-x-3">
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
              'absolute z-10 h-[min(32rem,calc(100dvh-9rem))] w-80 max-w-[calc(100vw-2rem)] animate-rise',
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
                navigate(`/watch/${pick.animeId}/${pick.episode}?together=${encodeURIComponent(together.href)}`)
              }}
              footer={
                <div className="shrink-0 border-t border-line px-2.5 py-2.5">
                  <Button variant="primary" onClick={openRoom} className="w-full">
                    Open room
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
