import { useEffect, useEffectEvent, useRef, useState, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { Link } from 'react-router-dom'
import { bytes, cx } from '../lib/format'
import { cellular } from '../player/network'
import { overlayButton as button } from '../lib/ui'
import { useMediaQuery, useModalFocus } from '../lib/hooks'
import { BottomSheet } from './BottomSheet'
import { usePortalHome } from './keys'
import { Switch } from './ui'

const primary = cx(button, 'bg-white font-semibold text-base-950 hover:bg-base-100')
const quiet = cx(button, 'text-base-300 hover:bg-base-800 hover:text-white')
const PASSING_MS = 8000

const where = () =>
  cellular() === null
    ? { title: "You're away from home", note: "This device doesn't say whether it's on mobile data." }
    : { title: "You're on mobile data", note: '' }

function useOnPhonePage(mini: boolean) {
  const wide = useMediaQuery('(min-width: 40rem)')
  const home = usePortalHome()
  return !wide && !mini && home === document.body
}

export function MobileDataCard({
  card,
  original,
  saver,
  mini,
  paused = false,
  onPlay,
  onCancel,
}: {
  card: 'ask' | 'wifi'
  paused?: boolean
  original?: number
  saver: number
  mini: boolean
  onPlay: (how: 'full' | 'saver', remember: boolean) => void
  onCancel: () => void
}) {
  const [remember, setRemember] = useState(false)
  const { title, note } = where()
  const saves = !original || saver < original * 0.8
  const asSheet = useOnPhonePage(mini)
  const body =
    card === 'ask' ? (
      <>
        <p className="mt-1 text-xs text-base-400">
          {original ? `The file is about ${bytes(original)}. ` : ''}
          {saves && `Data saver plays it at 480p, about ${bytes(saver)}. `}
          {note}
        </p>
        <div className="mt-3 flex flex-wrap items-center gap-2">
          <button onClick={() => onPlay('full', remember)} className={primary}>
            Play
          </button>
          {saves && (
            <button onClick={() => onPlay('saver', remember)} className={cx(button, 'bg-base-800 text-white hover:bg-base-700')}>
              Play with data saver
            </button>
          )}
          <button onClick={onCancel} className={quiet}>
            Cancel
          </button>
        </div>
        <div className="mt-3 flex min-h-11 items-center justify-between gap-2 text-xs text-base-300">
          Remember on this device
          <Switch on={remember} onChange={setRemember} aria-label="Remember on this device" />
        </div>
      </>
    ) : (
      <>
        <p className="mt-1 text-xs text-base-400">
          {paused && 'Paused. '}This device streams on Wi-Fi only. Change it under <Link to="/settings?tab=Devices" className="underline">Settings › Phones and TVs</Link>.
          {note && ` ${note}`}
        </p>
        <div className="mt-3 flex flex-wrap items-center gap-2">
          {saves && (
            <button onClick={() => onPlay('saver', false)} className={primary}>
              Play once with data saver
            </button>
          )}
          <button onClick={() => onPlay('full', false)} className={saves ? quiet : primary}>
            Play once anyway
          </button>
          <button onClick={onCancel} className={quiet}>
            Not now
          </button>
        </div>
      </>
    )
  if (asSheet) {
    return (
      <BottomSheet title={title} onClose={onCancel}>
        <div className="px-3">{body}</div>
      </BottomSheet>
    )
  }
  return (
    <CardInPlayer title={title} onCancel={onCancel}>
      {body}
    </CardInPlayer>
  )
}

function CardInPlayer({ title, onCancel, children }: { title: string; onCancel: () => void; children: ReactNode }) {
  const sheet = useRef<HTMLDivElement>(null)
  useModalFocus(sheet)
  return (
    <div className="absolute inset-0 z-20 grid place-items-center bg-black/70 p-4">
      <div
        ref={sheet}
        role="dialog"
        aria-modal="true"
        aria-label={title}
        onKeyDown={(e) => {
          if (e.key === 'Escape') onCancel()
        }}
        className="w-80 max-w-full animate-rise rounded-sheet bg-base-950/95 p-4 shadow-xl shadow-black/60 ring-1 ring-white/10">
        <p className="text-sm font-semibold text-base-100">{title}</p>
        {children}
      </div>
    </div>
  )
}

export function NetworkNote({
  text,
  action,
  mini,
  passing = false,
  onAction,
  onClose,
}: {
  text: string
  action: string
  mini: boolean
  passing?: boolean
  onAction: () => void
  onClose: () => void
}) {
  const underPlayer = useOnPhonePage(mini)
  const close = useEffectEvent(onClose)
  useEffect(() => {
    if (!passing) return
    const timer = window.setTimeout(() => close(), PASSING_MS)
    return () => window.clearTimeout(timer)
  }, [passing, text])
  const note = (
    <div
      role="status"
      className={cx(
        'left-1/2 flex w-max max-w-[calc(100%-2rem)] -translate-x-1/2 animate-rise flex-wrap items-center gap-2 rounded-xl bg-base-950/90 py-1.5 ring-1 ring-white/10 pr-1.5 pl-3 text-sm text-base-100 shadow-xl shadow-black/60 backdrop-blur-sm',
        underPlayer ? 'fixed bottom-[calc(4.5rem+env(safe-area-inset-bottom))] z-40' : 'absolute top-4 z-20 max-sm:top-16',
      )}>
      <span>{text}</span>
      <button onClick={onAction} className={cx(button, 'bg-white font-semibold text-base-950 hover:bg-base-100')}>
        {action}
      </button>
      <button onClick={onClose} aria-label="Close" className={quiet}>
        ✕
      </button>
    </div>
  )
  return underPlayer ? createPortal(note, document.body) : note
}
