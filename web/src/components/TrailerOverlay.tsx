import { useEffect, useEffectEvent, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { useModalFocus } from '../lib/hooks'
import { currentVideo } from '../lib/miniplayer'
import { useRoomSession } from '../lib/roomSession'
import { buttonClass } from '../lib/ui'

export function TrailerOverlay({ videoId, otherId, onClose }: { videoId: string; otherId?: string; onClose: () => void }) {
  const [swapped, setSwapped] = useState(false)
  const showing = swapped && otherId ? otherId : videoId
  const close = useEffectEvent(() => onClose())
  const dialog = useRef<HTMLDivElement>(null)
  useModalFocus(dialog)
  const { inRoom } = useRoomSession()
  const playingAlone = useEffectEvent(() => {
    const video = currentVideo()
    return video && !video.paused && !video.ended && !inRoom ? video : null
  })
  useEffect(() => {
    const episode = playingAlone()
    episode?.pause()
    return () => {
      if (episode && currentVideo() === episode && episode.paused) void episode.play().catch(() => {})
    }
  }, [])
  useEffect(() => {
    let tabbed = false
    const onTab = (e: KeyboardEvent) => {
      tabbed = e.key === 'Tab'
    }
    const onPointer = () => {
      tabbed = false
    }
    const onBlur = () => {
      if (tabbed || document.activeElement?.tagName !== 'IFRAME') return
      window.setTimeout(() => dialog.current?.focus({ preventScroll: true }))
    }
    document.addEventListener('keydown', onTab)
    document.addEventListener('pointermove', onPointer)
    window.addEventListener('blur', onBlur)
    const root = document.documentElement
    const before = root.style.overflow
    root.style.overflow = 'hidden'
    return () => {
      root.style.overflow = before
      document.removeEventListener('keydown', onTab)
      document.removeEventListener('pointermove', onPointer)
      window.removeEventListener('blur', onBlur)
    }
  }, [])
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && close()
    document.addEventListener('keydown', onKey)
    const Watcher = (window as { CloseWatcher?: new () => { onclose: (() => void) | null; destroy: () => void } }).CloseWatcher
    const back = Watcher ? new Watcher() : null
    if (back) back.onclose = () => close()
    return () => {
      back?.destroy()
      document.removeEventListener('keydown', onKey)
    }
  }, [])

  return createPortal(
    <div
      ref={dialog}
      tabIndex={-1}
      role="dialog"
      aria-modal="true"
      aria-label="Trailer"
      className="fixed inset-0 z-50 flex animate-fade-in touch-none items-center outline-hidden justify-center bg-black/85 p-4 backdrop-blur-sm"
      onClick={onClose}
    >
      <button
        onClick={onClose}
        aria-label="Close trailer"
        className="fixed top-[calc(0.75rem+env(safe-area-inset-top))] right-[calc(0.75rem+env(safe-area-inset-right))] z-10 grid size-11 place-items-center rounded-full bg-base-900/90 text-lg text-base-100 ring-1 ring-white/15 hover:bg-base-800 hover:text-white"
      >
        ✕
      </button>
      <div
        className="relative w-full max-w-4xl"
        style={{ maxWidth: `min(56rem, calc((100dvh - ${otherId ? 6 : 2}rem) * 16 / 9))` }}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="aspect-video overflow-hidden rounded-xl bg-black shadow-2xl">
          <iframe
            key={showing}
            title="Trailer"
            src={`https://www.youtube-nocookie.com/embed/${showing}?autoplay=1&rel=0`}
            allow="autoplay; encrypted-media; fullscreen; picture-in-picture"
            allowFullScreen
            className="size-full"
          />
        </div>
        {otherId && (
          <div className="mt-3 flex justify-center">
            <button type="button" onClick={() => setSwapped((on) => !on)} className={buttonClass('secondary')}>
              Try the other trailer
            </button>
          </div>
        )}
      </div>
    </div>,
    document.body,
  )
}
