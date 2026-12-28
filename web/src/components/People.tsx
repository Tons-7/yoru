import { useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { Link, useNavigate } from 'react-router-dom'
import { ApiError, statusLabel } from '../lib/api'
import { cx, motion, personName } from '../lib/format'
import { useSmoothHeight, whenStill } from '../lib/motion'
import { initials, realImage } from '../lib/people'
import { Button, Empty, ErrorState, Skeleton } from './ui'

export function PeopleError({ error, retry }: { error: unknown; retry: () => void }) {
  const navigate = useNavigate()
  if (!(error instanceof ApiError) || error.status !== 404) return <ErrorState error={error} retry={retry} />
  const back = () => ((window.history.state as { idx?: number } | null)?.idx ? navigate(-1) : navigate('/'))
  return <Empty title={error.message} action={<Button onClick={back}>Go back</Button>} />
}

function usePicture(image?: string) {
  const [broken, setBroken] = useState<string>()
  const url = realImage(image)
  return { picture: url === broken ? undefined : url, onError: () => setBroken(url) }
}

export function PortraitCard({
  to,
  image,
  name,
  badge,
  under,
  lines = 2,
}: {
  to: string
  image?: string
  name: string
  badge?: ReactNode
  under?: ReactNode
  lines?: 2 | 3
}) {
  const { picture, onError } = usePicture(image)
  return (
    <div className="group/portrait min-w-0">
      <div className="relative">
        <Link to={to} tabIndex={-1} aria-hidden className="block overflow-hidden rounded-card bg-base-850 shadow-card">
          {picture ? (
            <img
              src={picture}
              alt=""
              loading="lazy"
              onError={onError}
              className="aspect-2/3 w-full object-cover transition-transform duration-300 group-hover/portrait:scale-105"
            />
          ) : (
            <div className="grid aspect-2/3 w-full place-items-center font-display text-2xl font-semibold text-base-600">
              {initials(personName(name))}
            </div>
          )}
        </Link>
        {badge && <span className="pointer-events-none absolute top-1.5 left-1.5">{badge}</span>}
      </div>
      <Link
        to={to}
        title={name}
        className={cx(
          'mt-2 text-[13px] leading-snug font-medium text-base-100 transition-colors hover:text-white',
          lines === 3 ? 'line-clamp-3' : 'line-clamp-2',
        )}
      >
        {name}
      </Link>
      {under}
    </div>
  )
}

export function Face({ image, name, className }: { image?: string; name: string; className: string }) {
  const { picture, onError } = usePicture(image)
  return picture ? (
    <img src={picture} alt="" loading="lazy" onError={onError} className={cx('shrink-0 rounded-full object-cover', className)} />
  ) : (
    <span className={cx('grid shrink-0 place-items-center rounded-full bg-base-800 text-xs font-semibold text-base-400', className)}>
      {initials(name)}
    </span>
  )
}

export function PersonRow({ id, name, image }: { id?: number; name: string; image?: string }) {
  const said = personName(name)
  const body = (
    <>
      <Face image={image} name={said} className="size-8" />
      <span className="min-w-0 flex-1 text-base text-base-100 sm:text-sm">{said}</span>
    </>
  )
  if (!id) return <div className="flex min-h-11 items-center gap-3 px-2">{body}</div>
  return (
    <Link
      to={`/person/${id}`}
      className="flex min-h-11 items-center gap-3 rounded-lg px-2 transition-colors hover:bg-base-800"
    >
      {body}
      <svg viewBox="0 0 24 24" className="size-4 shrink-0 text-base-500" aria-hidden>
        <path d="m9 5 7 7-7 7" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" />
      </svg>
    </Link>
  )
}

export function ListBadge({ status }: { status?: string }) {
  if (!status) return null
  return (
    <span className="rounded-md bg-base-950/85 px-1.5 py-0.5 text-xs font-semibold text-base-100 ring-1 ring-white/15 backdrop-blur-sm">
      {statusLabel(status)}
    </span>
  )
}

export function PortraitGrid({ children }: { children: ReactNode }) {
  return <div className="grid grid-cols-3 gap-x-3 gap-y-5 sm:grid-cols-[repeat(auto-fill,minmax(7.25rem,1fr))]">{children}</div>
}

export function PeopleSection<T>({
  title,
  items,
  cap = 30,
  children,
}: {
  title: string
  items: T[]
  cap?: number
  children: (items: T[]) => ReactNode
}) {
  const [all, setAll] = useState(false)
  const section = useRef<HTMLElement>(null)
  const toFirstNew = useRef(false)
  useLayoutEffect(() => {
    if (!all || !toFirstNew.current) return
    toFirstNew.current = false
    section.current?.children[1]?.children[cap]?.querySelector<HTMLElement>('a[href]:not([tabindex="-1"])')?.focus()
  }, [all, cap])
  const toggle = (byKey: boolean) => {
    toFirstNew.current = byKey && !all
    setAll(!all)
    if (all) section.current?.scrollIntoView({ block: 'start', behavior: motion() })
  }
  if (items.length === 0) return null
  return (
    <section ref={section} className="scroll-mt-24 space-y-3">
      <h2 className="flex items-baseline gap-2 section-title">
        {title}
        <span className="text-sm font-normal text-base-500">{items.length}</span>
      </h2>
      {children(all ? items : items.slice(0, cap))}
      {items.length > cap && (
        <button onClick={(e) => toggle(e.detail === 0)} aria-expanded={all} className="tap relative text-sm text-accent-300 hover:underline">
          {all ? 'Show fewer' : `Show all ${items.length}`}
        </button>
      )}
    </section>
  )
}

export function PeopleHeader({
  image,
  name,
  native,
  facts,
  about,
}: {
  image?: string
  name: string
  native?: string
  facts: string[]
  about?: string
}) {
  const { picture, onError } = usePicture(image)
  const [open, setOpen] = useState(false)
  const text = useRef<HTMLParagraphElement>(null)
  useSmoothHeight(text, open)
  const [clamped, setClamped] = useState(false)
  useLayoutEffect(() => {
    const el = text.current
    if (!el || open) return
    let shut = true
    const measure = () => whenStill(el, () => shut && setClamped(el.scrollHeight > el.clientHeight + 1))
    measure()
    const watcher = new ResizeObserver(measure)
    watcher.observe(el)
    return () => {
      shut = false
      watcher.disconnect()
    }
  }, [about, open])
  return (
    <header className="flex flex-col gap-5 sm:flex-row sm:items-start">
      <div className="w-36 shrink-0 overflow-hidden rounded-card bg-base-850 shadow-card sm:w-44">
        {picture ? (
          <img src={picture} alt="" onError={onError} className="aspect-2/3 w-full object-cover" />
        ) : (
          <div className="grid aspect-2/3 w-full place-items-center font-display text-4xl font-semibold text-base-600">
            {initials(personName(name))}
          </div>
        )}
      </div>
      <div className="min-w-0 flex-1">
        <h1 className="font-display text-3xl font-bold text-white sm:text-4xl">{personName(name)}</h1>
        {native && <p className="mt-1 text-base text-base-400">{native}</p>}
        {facts.length > 0 && <p className="mt-2 text-sm text-base-400">{facts.join(' · ')}</p>}
        {about && (
          <div className="mt-4 max-w-3xl">
            <p ref={text} className={cx('text-sm leading-relaxed whitespace-pre-line text-base-300', !open && 'line-clamp-4')}>
              {about.replace(/\n\s*\n+/g, '\n')}
            </p>
            {(open || clamped) && (
              <button onClick={() => setOpen((v) => !v)} aria-expanded={open} className="tap relative mt-1 text-sm text-accent-300 hover:underline">
                {open ? 'Show less' : 'Show more'}
              </button>
            )}
          </div>
        )}
      </div>
    </header>
  )
}

export function PeopleSkeleton() {
  return (
    <div className="space-y-8">
      <div className="flex flex-col gap-5 sm:flex-row">
        <Skeleton className="aspect-2/3 w-36 shrink-0 sm:w-44" />
        <div className="flex-1 space-y-3">
          <Skeleton className="h-9 w-64" />
          <Skeleton className="h-4 w-40" />
          <Skeleton className="h-16 w-full max-w-3xl" />
        </div>
      </div>
      <div className="max-h-[calc(100dvh-24rem)] overflow-hidden">
        <PortraitGrid>
          {Array.from({ length: 40 }, (_, i) => (
            <Skeleton key={i} className="aspect-2/3 w-full" />
          ))}
        </PortraitGrid>
      </div>
    </div>
  )
}
