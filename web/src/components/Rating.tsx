import { useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { createPortal } from 'react-dom'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { api } from '../lib/api'
import { cx } from '../lib/format'
import { useDismiss, useMediaQuery, useModalFocus, useSwipeDown } from '../lib/hooks'
import { useFloating } from '../lib/miniplayer'
import { refreshListState, useSetPref, useTrackerNames, useTrackers } from '../lib/queries'
import { toast } from '../lib/toast'
import { StarRating } from './ui'

export function ScoreSync({
  score,
  saving,
  saved,
  failed,
  bare = false,
}: {
  score: number
  saving: boolean
  saved: boolean
  failed?: string
  bare?: boolean
}) {
  const trackers = useTrackers()
  const lead = bare ? '' : ' · '
  if (failed) return <span className="text-red-300">{lead}{failed}</span>
  if (saving) return <>{lead}Saving…</>
  const rounding =
    score % 10 === 0 ? [] : (trackers.data?.trackers ?? []).filter((t) => t.connected && !t.reconnect && t.scoreFormat === 'POINT_10').map((t) => t.name)
  if (rounding.length > 0) {
    return (
      <>
        {lead}
        {saved && <span className="text-emerald-300">Saved · </span>}
        {Math.round(score / 10)} on {rounding.join(' and ')}
      </>
    )
  }
  if (saved) return <span className="text-emerald-300">{lead}Saved</span>
  return null
}

export function RemoveNote() {
  const names = useTrackerNames()
  return names?.length ? `Also removes it from ${names.join(' and ')}` : null
}

function fullscreenHost(): Element {
  return document.fullscreenElement ?? document.body
}

function floatingBody(): HTMLElement | null {
  return (window as unknown as { documentPictureInPicture?: { window: Window | null } }).documentPictureInPicture?.window?.document.body ?? null
}

function onFullscreen(changed: () => void) {
  document.addEventListener('fullscreenchange', changed)
  return () => document.removeEventListener('fullscreenchange', changed)
}

export function RateDialog({
  animeId,
  title,
  cover,
  what,
  onClose,
}: {
  animeId: number
  title: string
  cover?: string
  what: string
  onClose: () => void
}) {
  const qc = useQueryClient()
  const [saved, setSaved] = useState(false)
  const [kept, setKept] = useState(0)
  const [quiet, setQuiet] = useState(false)
  const setPref = useSetPref()
  const open = useRef(true)
  useEffect(() => {
    open.current = true
    return () => {
      open.current = false
    }
  }, [])
  const panel = useDismiss<HTMLDivElement>(onClose)
  useModalFocus(panel)
  const full = useSyncExternalStore(onFullscreen, fullscreenHost)
  const floating = useFloating()
  const pip = floating ? floatingBody() : null
  const host = pip ?? full
  const rate = useMutation({
    meta: { inline: true },
    mutationFn: (value: number) => api.post('/api/score', { animeId, score: value }),
    onMutate: () => setSaved(false),
    onSuccess: (_, value) => {
      setSaved(true)
      setKept(value)
      refreshListState(qc)
    },
    onError: (e) => {
      if (!open.current) toast(`Couldn't save your score for ${title}: ${e.message}`)
    },
  })
  const shown = rate.isError || rate.variables === undefined ? kept : rate.variables
  const [art, setArt] = useState(true)
  const phone = useMediaQuery('(max-width: 39.99rem), (pointer: coarse) and (max-height: 30rem)') && !pip
  const short = useMediaQuery('(max-height: 30rem)')
  const swipe = useSwipeDown(onClose)
  const pictured = !!cover && art && !pip && !short

  return createPortal(
    <div data-rate-layer className={cx(host === full && host !== document.body ? 'absolute' : 'fixed', 'inset-0 z-60')}>
      <div data-portal-menu onClick={onClose} className="absolute inset-0 animate-fade-in bg-black/75 backdrop-blur-sm" aria-hidden />
      <div className="pointer-events-none absolute inset-0 overflow-y-auto overscroll-contain scrollbar-thin">
        <div className={cx('min-h-full', phone ? 'flex items-end' : cx('grid place-items-center', pip ? 'p-2' : 'p-4'))}>
          <div
            ref={panel}
            role="dialog"
            aria-modal="true"
            aria-labelledby="rate-title"
            style={phone && swipe.drop ? { transform: `translateY(${swipe.drop}px)` } : undefined}
            className={cx(
              'pointer-events-auto w-full bg-base-900 text-center shadow-2xl shadow-black/60 ring-1 ring-white/10',
              phone
                ? cx('mx-auto max-w-xl animate-sheet rounded-t-sheet px-5 pb-[max(1.25rem,env(safe-area-inset-bottom))]', !swipe.dragging && 'transition-transform duration-200')
                : cx('animate-rise rounded-sheet', pip ? 'max-w-md p-4' : 'max-w-md p-6 sm:max-w-xl sm:p-8'),
            )}
          >
            {phone && (
              <div aria-hidden data-sheet-handle onPointerDown={swipe.start} className="-mx-5 cursor-grab touch-none pt-2.5 pb-4">
                <div className="mx-auto h-1 w-10 rounded-full bg-base-600" />
              </div>
            )}
            {pictured && (
              <img
                src={cover}
                alt=""
                onError={() => setArt(false)}
                className="mx-auto h-36 w-24 rounded-xl object-cover shadow-xl shadow-black/50 ring-1 ring-white/10 sm:h-44 sm:w-[7.5rem]"
              />
            )}
            <p className={cx('text-sm font-medium text-base-400', pictured && 'mt-5')}>{what}</p>
            <h2
              id="rate-title"
              className={cx('mt-1 line-clamp-2 font-bold text-balance text-white', pip ? 'text-xl' : 'text-2xl sm:text-3xl')}
            >
              How was {title}?
            </h2>
            <div className={pip ? 'mt-3' : 'mt-5'}>
              <StarRating
                value={shown}
                onChange={(n) => rate.mutate(n)}
                size={pip ? 'lg' : 'xl'}
                centered
                note={
                  shown > 0 || rate.isPending || rate.isError ? (
                    <ScoreSync bare score={shown} saving={rate.isPending} saved={saved} failed={rate.isError ? rate.error.message : undefined} />
                  ) : undefined
                }
              />
            </div>
            <label
              className={cx(
                'mx-auto flex min-h-11 w-fit cursor-pointer items-center gap-2.5 text-sm text-base-300 hover:text-white',
                pip ? 'mt-1' : 'mt-3',
              )}
            >
              <input
                type="checkbox"
                checked={quiet}
                onChange={(e) => {
                  const on = e.target.checked
                  setQuiet(on)
                  setPref.mutate({ key: 'playback.ask_score', value: String(!on) })
                }}
                className="peer sr-only"
              />
              <span
                aria-hidden
                className="grid size-[18px] place-items-center rounded-[5px] border-2 border-base-500 text-transparent transition-colors peer-checked:border-accent-500 peer-checked:bg-accent-500 peer-checked:text-on-accent peer-focus-visible:ring-2 peer-focus-visible:ring-white"
              >
                <svg viewBox="0 0 24 24" className="size-3.5" fill="none" stroke="currentColor" strokeWidth="3.5" strokeLinecap="round" strokeLinejoin="round">
                  <path d="m5 12.5 4.5 4.5L19 7.5" />
                </svg>
              </span>
              Don't ask again
            </label>
            {quiet && <p className="text-xs text-base-400">Settings › Playback turns it back on.</p>}
            <button
              type="button"
              onClick={onClose}
              className={cx(
                'w-full rounded-xl px-4 text-base font-semibold transition-colors',
                pip ? 'mt-2 min-h-11' : 'mt-5 min-h-12',
                shown > 0 ? 'bg-white text-base-950 hover:bg-base-100' : 'bg-white/10 text-white hover:bg-white/20',
              )}
            >
              {shown > 0 ? 'Done' : 'Not now'}
            </button>
          </div>
        </div>
      </div>
    </div>,
    host,
  )
}
