import { useContext, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type ReactNode } from 'react'
import { Link, useLocation } from 'react-router-dom'
import { cx, motion } from '../lib/format'
import { useFold } from '../lib/motion'
import { reach } from '../lib/reach'
import { buttonClass } from '../lib/ui'
import { Skeleton } from './ui'
import { RailFold } from './homeLayout'

const places = new Map<string, number>()

function usePlace(track: React.RefObject<HTMLDivElement | null>, title: string) {
  const { pathname } = useLocation()
  const key = `${pathname} ${title}`
  useLayoutEffect(() => {
    const el = track.current
    if (!el) return
    const kept = places.get(key)
    const here = el.querySelector<HTMLElement>('[aria-current="page"]')
    if (kept !== undefined) {
      el.scrollTo({ left: kept, behavior: 'instant' })
    } else if (here) {
      const [box, at] = [el.getBoundingClientRect(), here.getBoundingClientRect()]
      el.scrollTo({ left: el.scrollLeft + at.left - box.left - (box.width - at.width) / 2, behavior: 'instant' })
    }
    const keep = () => {
      places.delete(key)
      places.set(key, el.scrollLeft)
      if (places.size > 100) places.delete(places.keys().next().value!)
    }
    el.addEventListener('scroll', keep, { passive: true })
    return () => el.removeEventListener('scroll', keep)
  }, [track, key])
}

function useScrollState(track: React.RefObject<HTMLDivElement | null>, bar: React.RefObject<HTMLDivElement | null>) {
  const [state, setState] = useState({
    scrollable: false,
    atStart: true,
    atEnd: false,
  })

  useEffect(() => {
    const el = track.current
    if (!el) return
    const measure = () => {
      const max = el.scrollWidth - el.clientWidth
      const next = {
        scrollable: max > 1,
        atStart: el.scrollLeft <= 1,
        atEnd: el.scrollLeft >= max - 1,
      }
      setState((prev) =>
        (Object.keys(next) as (keyof typeof next)[]).every((k) => prev[k] === next[k]) ? prev : next,
      )
      if (!bar.current) return
      const share = el.scrollWidth > 0 ? Math.max((el.clientWidth / el.scrollWidth) * 100, 8) : 100
      const progress = max > 1 ? el.scrollLeft / max : 0
      bar.current.style.width = `${share}%`
      bar.current.style.transform = `translateX(${(progress * (100 - share) * 100) / share}%)`
    }
    el.addEventListener('scroll', measure, { passive: true })

    const resize = new ResizeObserver(measure)
    resize.observe(el)
    const swap = new MutationObserver(measure)
    swap.observe(el, { childList: true, subtree: true })

    return () => {
      el.removeEventListener('scroll', measure)
      resize.disconnect()
      swap.disconnect()
    }
  }, [track, bar])

  return state
}

function RailHeading({ title, to }: { title: string; to?: string }) {
  return (
    <h2 className="section-title min-w-0">
      {to ? (
        <Link
          to={to}
          className="group/heading tap relative -my-2 flex min-h-11 items-center gap-1 transition-colors hover:text-base-200"
        >
          {title}
          <ChevronGlyph className="size-4 shrink-0 text-base-500 transition-colors group-hover/heading:text-base-300" />
        </Link>
      ) : (
        title
      )}
    </h2>
  )
}

export function Rail({
  title,
  to,
  meta,
  action,
  wideAction = false,
  folded = false,
  onUnfold,
  children,
}: {
  title: string
  to?: string
  meta?: ReactNode
  action?: ReactNode
  wideAction?: boolean
  folded?: boolean
  onUnfold?: () => void
  children: ReactNode
}) {
  const onFold = useContext(RailFold)
  const toggleFold = folded ? onUnfold : onFold
  const track = useRef<HTMLDivElement>(null)
  const bar = useRef<HTMLDivElement>(null)
  const { scrollable, atStart, atEnd } = useScrollState(track, bar)
  usePlace(track, title)

  const scrollBy = (direction: 1 | -1) => {
    const el = track.current
    if (!el) return
    el.scrollBy({ left: direction * Math.round(el.clientWidth * 0.8), behavior: motion() })
  }

  const [cards, setCards] = useState(children)
  if (!folded && cards !== children) setCards(children)
  useFold(track, !folded, 'flex', () => setCards(null))

  return (
    <section className="group/rail">
      <div className="mb-3 flex items-center justify-between gap-3 md:min-h-11">
        <div className="flex min-w-0 flex-wrap items-baseline gap-x-3 gap-y-0.5">
          <RailHeading title={title} to={to} />
          {meta && !folded && <span className="text-sm text-base-500 tabular-nums">{meta}</span>}
        </div>
        <div className="flex shrink-0 items-center gap-2">
          {!folded && action && <div className={cx('flex items-center', wideAction && 'max-sm:hidden')}>{action}</div>}
          {toggleFold && (
            <button
              type="button"
              onClick={toggleFold}
              aria-expanded={!folded}
              aria-label={`${folded ? 'Show' : 'Fold'} ${title}`}
              title={folded ? 'Show' : 'Fold'}
              className={FOLD}
            >
              <ChevronGlyph className={cx('size-5', folded ? 'rotate-90' : '-rotate-90')} />
            </button>
          )}
          {!folded && scrollable && (
            <div className="flex gap-1.5 max-md:pointer-coarse:hidden">
              <ArrowButton title={title} direction={-1} disabled={atStart} onClick={() => scrollBy(-1)} />
              <ArrowButton title={title} direction={1} disabled={atEnd} onClick={() => scrollBy(1)} />
            </div>
          )}
        </div>
      </div>
      {wideAction && action && !folded && <div className="-mt-1 mb-3 sm:hidden">{action}</div>}

      <div
        ref={track}
        data-rail-track
        className={cx('no-scrollbar -mx-1 flex snap-x snap-mandatory scroll-px-1 gap-3 overflow-x-auto motion-safe:scroll-smooth px-1 pb-1', folded && 'hidden')}
      >
        {folded ? cards : children}
      </div>

      {!folded && (
        <div className={cx('mt-1.5 h-0.5 overflow-hidden rounded-full bg-base-850 pointer-coarse:hidden', !scrollable && 'invisible')} aria-hidden>
          <div ref={bar} className="h-full rounded-full bg-base-700" />
        </div>
      )}
    </section>
  )
}

export type RailSize = 'poster' | 'wide' | 'still'

const WIDTHS: Record<RailSize, string> = {
  poster: 'w-[38vw] sm:w-40 md:w-44 lg:w-[11.5rem]',
  wide: 'w-[16.25rem] lg:w-[18.75rem]',
  still: 'w-[12.5rem] lg:w-[15rem]',
}

export function RailItem({ children, size = 'poster' }: { children: ReactNode; size?: RailSize }) {
  return <div className={cx('shrink-0 snap-start', WIDTHS[size])}>{children}</div>
}

export function RailFailed({ title, to, retry }: { title: string; to?: string; retry: () => void }) {
  if (useSyncExternalStore(reach.subscribe, reach.gone)) return null
  return (
    <section>
      <div className="mb-3">
        <RailHeading title={title} to={to} />
      </div>
      <p className="flex flex-wrap items-center gap-3 text-sm text-base-400">
        <span>Couldn't load this.</span>
        <button type="button" onClick={retry} className={buttonClass('secondary', 'sm')}>
          Try again
        </button>
      </p>
    </section>
  )
}

export function RailSkeleton({ title, to, size = 'poster' }: { title: string; to?: string; size?: RailSize }) {
  return (
    <section>
      <div className="mb-3">
        <RailHeading title={title} to={to} />
      </div>
      <div className="flex gap-3 overflow-hidden">
        {Array.from({ length: size === 'poster' ? 16 : 10 }, (_, i) => (
          <div key={i} className={cx('shrink-0', WIDTHS[size])}>
            <Skeleton className={cx('w-full', size === 'poster' ? 'aspect-2/3' : 'aspect-video rounded-card')} />
            <Skeleton className="mt-2 h-4 w-3/4" />
          </div>
        ))}
      </div>
    </section>
  )
}

const FOLD =
  'tap relative grid size-9 shrink-0 place-items-center rounded-full text-base-400 transition-colors hover:bg-base-800 hover:text-white focus-visible:outline-2 focus-visible:outline-accent-400 pointer-coarse:size-11'

function ArrowButton({
  title,
  direction,
  disabled,
  onClick,
}: {
  title: string
  direction: 1 | -1
  disabled: boolean
  onClick: () => void
}) {
  return (
    <button
      type="button"
      onClick={() => {
        if (!disabled) onClick()
      }}
      aria-disabled={disabled}
      aria-label={`Scroll ${title} ${direction === 1 ? 'right' : 'left'}`}
      className="grid size-11 place-items-center rounded-full bg-base-800 text-base-200 transition-colors hover:bg-base-750 hover:text-white aria-disabled:pointer-events-none aria-disabled:bg-base-900 aria-disabled:text-base-600"
    >
      <ChevronGlyph className={cx('size-5', direction === -1 && 'rotate-180')} />
    </button>
  )
}

function ChevronGlyph({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={className} aria-hidden>
      <path d="m9 5 7 7-7 7" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  )
}
