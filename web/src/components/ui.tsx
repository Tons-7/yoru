import {
  useContext,
  useEffect,
  useId,
  useRef,
  useState,
  type ComponentProps,
  type CSSProperties,
  type InputHTMLAttributes,
  type KeyboardEvent,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
  type Ref,
} from 'react'
import { Link } from 'react-router-dom'
import { cx, motion, scoreText, scoreWord, sentence } from '../lib/format'
import { buttonClass, ControlHint, ControlLabel, type ButtonSize, type ButtonVariant } from '../lib/ui'

export function Button({
  variant = 'secondary',
  size = 'md',
  className,
  type = 'button',
  ...props
}: ComponentProps<'button'> & { variant?: ButtonVariant; size?: ButtonSize }) {
  return <button type={type} className={cx(buttonClass(variant, size), className)} {...props} />
}

export function LinkButton({
  to,
  variant = 'secondary',
  size = 'md',
  className,
  children,
  ...props
}: {
  to: string
  variant?: ButtonVariant
  size?: ButtonSize
  className?: string
  children: ReactNode
  title?: string
  style?: React.CSSProperties
  'aria-label'?: string
}) {
  return (
    <Link to={to} className={cx(buttonClass(variant, size), className)} {...props}>
      {children}
    </Link>
  )
}

export { ToggleChip as FilterToggle } from './Chips'

export function PageHeader({
  title,
  subtitle,
  meta,
  actions,
}: {
  title: string
  subtitle?: string
  meta?: ReactNode
  actions?: ReactNode
}) {
  return (
    <div className="flex flex-wrap items-end justify-between gap-3">
      <div className="min-w-0">
        <div className="flex flex-wrap items-baseline gap-x-3 gap-y-1">
          <h1 className="page-title">{title}</h1>
          {meta && <span className="text-sm text-base-500">{meta}</span>}
        </div>
        {subtitle && <p className="mt-1 text-sm text-base-400">{subtitle}</p>}
      </div>
      {actions && <div className="flex flex-wrap items-center gap-2">{actions}</div>}
    </div>
  )
}

export const inputClass =
  'h-10 rounded-xl bg-base-800 px-3 text-sm text-base-100 transition-[box-shadow] placeholder:text-base-500 focus:outline-hidden focus-visible:ring-2 focus-visible:ring-accent-400 disabled:opacity-50 pointer-coarse:h-12'


export function TextInput({ className, ...props }: InputHTMLAttributes<HTMLInputElement> & { ref?: Ref<HTMLInputElement> }) {
  const rowLabel = useContext(ControlLabel)
  const rowHint = useContext(ControlHint)
  return <input aria-label={rowLabel} aria-describedby={rowHint} className={cx(inputClass, className)} {...props} />
}

export function SearchInput({
  className,
  onClear,
  ...props
}: InputHTMLAttributes<HTMLInputElement> & { onClear?: () => void }) {
  const box = useRef<HTMLInputElement>(null)
  const filled = onClear && String(props.value ?? '') !== ''
  return (
    <div className={cx('relative', className)}>
      <svg
        viewBox="0 0 24 24"
        aria-hidden
        className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-base-500"
      >
        <circle cx="11" cy="11" r="6.5" fill="none" stroke="currentColor" strokeWidth="1.8" />
        <path d="m16 16 4.5 4.5" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />
      </svg>
      <input
        type="search"
        autoComplete="off"
        data-lpignore="true"
        data-1p-ignore="true"
        data-form-type="other"
        className={cx(inputClass, 'w-full py-2 pl-9 [&::-webkit-search-cancel-button]:hidden', onClear && 'pr-9')}
        {...props}
        ref={box}
        onKeyDown={(e) => {
          props.onKeyDown?.(e)
          if (e.key === 'Escape' && filled && !e.defaultPrevented) onClear()
        }}
      />
      {filled && (
        <button
          type="button"
          aria-label="Clear search"
          onClick={() => {
            onClear()
            box.current?.focus()
          }}
          className="tap absolute top-1/2 right-1.5 grid size-7 -translate-y-1/2 place-items-center rounded-full text-base-400 transition-colors hover:bg-base-700 hover:text-white"
        >
          <svg viewBox="0 0 20 20" aria-hidden className="size-3.5">
            <path d="M5 5l10 10M15 5L5 15" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />
          </svg>
        </button>
      )}
    </div>
  )
}

function aroundOf(el: HTMLElement | null) {
  const around: HTMLElement[] = []
  for (let at = el?.parentElement; at && at !== at.ownerDocument.body && at.id !== 'main'; at = at.parentElement) around.push(at)
  return around
}

function focusNear(around: HTMLElement[], onlyLost = false) {
  const near = around.find((el) => el.isConnected && !el.closest('[data-gone]'))
  const now = near?.ownerDocument.activeElement
  if (!near || near.contains(now ?? null) || (onlyLost && now && now !== near.ownerDocument.body)) return
  near
    .querySelector<HTMLElement>(':is(button:not([disabled]), a[href], [tabindex="0"]):not([data-gone], [data-gone] *)')
    ?.focus({ preventScroll: near !== around[0] })
}

export function ConfirmInline({
  label,
  onConfirm,
  onCancel,
  tone = 'danger',
  size = 'md',
  pending = false,
  note,
}: {
  label: ReactNode
  onConfirm: () => void
  onCancel: () => void
  tone?: 'danger' | 'accent'
  size?: ButtonSize
  pending?: boolean
  note?: ReactNode
}) {
  const id = useId()
  const box = useRef<HTMLSpanElement>(null)
  const confirmed = useRef<HTMLElement[]>([])
  useEffect(
    () => () => {
      const around = confirmed.current
      if (around.length > 0) requestAnimationFrame(() => focusNear(around, true))
    },
    [],
  )
  const cancel = () => {
    const around = aroundOf(box.current)
    confirmed.current = []
    onCancel()
    requestAnimationFrame(() => focusNear(around))
  }
  return (
    <span
      ref={box}
      className="contents"
      onKeyDown={(e) => {
        if (e.key !== 'Escape') return
        e.preventDefault()
        e.stopPropagation()
        if (!pending) cancel()
      }}
    >
      {note && (
        <span id={`${id}-note`} data-confirm-note className="text-xs text-base-400 empty:hidden max-sm:basis-full">
          {note}
        </span>
      )}
      <Button
        id={`${id}-confirm`}
        variant={tone === 'danger' ? 'danger' : 'primary'}
        size={size}
        onClick={() => {
          confirmed.current = aroundOf(box.current)
          onConfirm()
        }}
        disabled={pending}
      >
        {label}
      </Button>
      <Button
        variant="ghost"
        size={size}
        onClick={cancel}
        disabled={pending}
        aria-describedby={`${id}-note ${id}-confirm`}
        autoFocus
      >
        Cancel
      </Button>
    </span>
  )
}

export function Pager({
  page,
  hasMore,
  last,
  onPage,
}: {
  page: number
  hasMore: boolean
  last?: number
  onPage: (page: number) => void
}) {
  if (page <= 1 && !hasMore) return null
  const go = (n: number, byKey: boolean) => {
    onPage(n)
    window.scrollTo({ top: 0, behavior: motion() })
    const heading = byKey && document.querySelector<HTMLElement>('#main h1')
    if (!heading) return
    heading.tabIndex = -1
    heading.focus({ preventScroll: true })
  }
  return (
    <nav aria-label="Pages" className="flex items-center justify-center gap-3 pt-2">
      <Button disabled={page <= 1} onClick={(e) => go(page - 1, e.detail === 0)}>
        Previous
      </Button>
      <span className="text-sm text-base-400 tabular-nums">
        Page <span className="font-semibold text-white">{page}</span>
        {last !== undefined && ` of ${last.toLocaleString()}`}
      </span>
      <Button disabled={!hasMore} onClick={(e) => go(page + 1, e.detail === 0)}>
        Next
      </Button>
    </nav>
  )
}

export function Spinner({ className }: { className?: string }) {
  return (
    <div
      role="status"
      aria-label="Loading"
      className={cx(
        'size-5 animate-spin rounded-full border-2 border-base-600 border-t-accent-400',
        className,
      )}
    />
  )
}

export function Centered({ children }: { children: ReactNode }) {
  return <div className="flex min-h-64 items-center justify-center">{children}</div>
}

export function Empty({
  title,
  hint,
  icon,
  action,
  card = false,
}: {
  title: string
  hint?: ReactNode
  icon?: ReactNode
  action?: ReactNode
  card?: boolean
}) {
  if (card) {
    return (
      <section className="surface flex flex-col items-center px-6 py-8 text-center">
        <span className="mb-4 grid size-14 place-items-center rounded-2xl bg-base-800 text-base-300">
          {icon ?? <EmptyIcon />}
        </span>
        <p className="text-[17px] font-semibold text-base-100">{title}</p>
        {hint && <p className="mt-1 max-w-sm text-[15px] text-balance text-base-400">{hint}</p>}
        {action && <div className="mt-5 flex flex-wrap justify-center gap-2">{action}</div>}
      </section>
    )
  }
  return (
    <Centered>
      <div className="flex max-w-sm flex-col items-center px-4 text-center">
        <span className="mb-4 grid size-14 place-items-center rounded-2xl bg-base-900 text-base-400">
          {icon ?? <EmptyIcon />}
        </span>
        <p className="font-medium text-base-100">{title}</p>
        {hint && <p className="mt-1 text-sm text-balance text-base-400">{hint}</p>}
        {action && <div className="mt-4 flex flex-wrap justify-center gap-2">{action}</div>}
      </div>
    </Centered>
  )
}

function EmptyIcon() {
  return (
    <svg viewBox="0 0 24 24" className="size-6" aria-hidden>
      <path
        d="M4 7.5 12 3l8 4.5v9L12 21l-8-4.5v-9Z"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.6"
        strokeLinejoin="round"
      />
      <path d="M4 7.5 12 12l8-4.5M12 12v9" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinejoin="round" />
    </svg>
  )
}

export function ErrorState({ error, retry }: { error: unknown; retry?: () => void }) {
  const message = error instanceof Error ? error.message : 'Something went wrong'
  return (
    <Centered>
      <div role="alert" className="flex max-w-md flex-col items-center px-4 text-center">
        <span className="mb-4 grid size-14 place-items-center rounded-2xl bg-recap/10 text-red-300 ring-1 ring-recap/25">
          <svg viewBox="0 0 24 24" className="size-6" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden>
            <path d="M12 8v5m0 3.5v.01M10.3 3.9 2.6 17.5A2 2 0 0 0 4.3 20.5h15.4a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0Z" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
        </span>
        <p className="font-medium text-base-100">That didn't load</p>
        <p className="mt-1 max-w-full text-sm wrap-anywhere text-base-400">{sentence(message)}</p>
        {retry && (
          <Button className="mt-4" onClick={retry}>
            Try again
          </Button>
        )}
      </div>
    </Centered>
  )
}

interface SaveState {
  isPending: boolean
  isSuccess: boolean
  isError: boolean
  error: unknown
  submittedAt: number
}

export function SaveHint({ state }: { state: SaveState }) {
  const [faded, setFaded] = useState<number>()
  useEffect(() => {
    if (!state.isSuccess) return
    const t = window.setTimeout(() => setFaded(state.submittedAt), 2000)
    return () => window.clearTimeout(t)
  }, [state.isSuccess, state.submittedAt])
  const text = state.isPending
    ? 'Saving…'
    : state.isError
      ? sentence(state.error instanceof Error ? state.error.message : 'Not saved')
      : state.isSuccess && faded !== state.submittedAt
        ? 'Saved'
        : ''
  return (
    <span
      role="status"
      className={
        text ? cx('text-xs', state.isPending ? 'text-base-500' : state.isError ? 'text-red-300' : 'text-emerald-300') : 'sr-only'
      }
    >
      {text}
    </span>
  )
}

export function RefreshFailed({ retry }: { retry: () => void }) {
  return (
    <div role="status" className="flex flex-wrap items-center gap-2 text-[13px] text-base-400">
      <span>Couldn't refresh, showing what was loaded.</span>
      <Button size="sm" onClick={retry}>
        Try again
      </Button>
    </div>
  )
}

export function Skeleton({ className }: { className?: string }) {
  return (
    <div
      data-loading
      className={cx(
        'animate-shimmer rounded-lg bg-base-850 bg-[linear-gradient(90deg,transparent_25%,var(--color-base-800)_50%,transparent_75%)] bg-[length:200%_100%]',
        className,
      )}
    />
  )
}

function keepInStrip(el: HTMLElement | null) {
  const strip = el?.parentElement
  if (!el || !strip) return
  const left = el.getBoundingClientRect().left - strip.getBoundingClientRect().left + strip.scrollLeft
  if (left < strip.scrollLeft) strip.scrollLeft = left
  else if (left + el.offsetWidth > strip.scrollLeft + strip.clientWidth) strip.scrollLeft = left + el.offsetWidth - strip.clientWidth
}

export function Segmented<T extends string>({
  options,
  value,
  onChange,
  size = 'md',
  full = false,
  className,
  label,
}: {
  options: ReadonlyArray<{ value: T; label: string; count?: number }>
  value: T
  onChange: (value: T) => void
  size?: 'sm' | 'md'
  full?: boolean
  className?: string
  label?: string
}) {
  const rowLabel = useContext(ControlLabel)
  const rowHint = useContext(ControlHint)
  const name = label ?? rowLabel ?? undefined
  const step = (e: KeyboardEvent<HTMLDivElement>) => {
    const at = options.findIndex((o) => o.value === value)
    const next =
      e.key === 'ArrowRight' || e.key === 'ArrowDown'
        ? (at + 1) % options.length
        : e.key === 'ArrowLeft' || e.key === 'ArrowUp'
          ? (at - 1 + options.length) % options.length
          : e.key === 'Home'
            ? 0
            : e.key === 'End'
              ? options.length - 1
              : -1
    if (next < 0 || next === at) return
    e.preventDefault()
    onChange(options[next].value)
    const buttons = e.currentTarget.querySelectorAll<HTMLButtonElement>('[role="radio"]')
    buttons[next]?.focus()
  }
  return (
    <div
      role="radiogroup"
      aria-label={name}
      aria-describedby={rowHint}
      onKeyDown={step}
      className={cx(
        'max-w-full gap-0.5 overflow-x-auto rounded-xl bg-base-900 p-1 no-scrollbar',
        full ? 'flex w-full' : 'inline-flex',
        className,
      )}
    >
      {options.map((option) => {
        const active = option.value === value
        return (
          <button
            key={option.value}
            role="radio"
            aria-checked={active}
            tabIndex={active ? 0 : -1}
            ref={active ? keepInStrip : undefined}
            onClick={() => onChange(option.value)}
            className={cx(
              'shrink-0 rounded-lg font-medium whitespace-nowrap transition-colors pointer-coarse:min-h-11',
              full && 'flex-1',
              size === 'sm' ? 'h-7 px-2.5 text-xs' : 'h-8 px-3.5 text-sm',
              active
                ? 'bg-base-750 font-semibold text-white'
                : option.count === 0
                  ? 'text-base-500 hover:text-base-300'
                  : 'text-base-300 hover:text-white',
            )}
          >
            {option.label}
            {option.count !== undefined && (
              <span className={cx('ml-1.5 tabular-nums', active ? 'text-base-300' : 'text-base-500')}>
                {option.count}
              </span>
            )}
          </button>
        )
      })}
    </div>
  )
}

export function ProgressBar({ value, className, label }: { value: number; className?: string; label: string }) {
  return (
    <div
      role="progressbar"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={Math.round(Math.min(100, Math.max(0, value)))}
      className={cx('h-1 w-full overflow-hidden rounded-full bg-base-800', className)}
    >
      <div
        className="h-full rounded-full bg-accent-400 transition-[width] duration-300"
        style={{ width: `${Math.min(100, Math.max(0, value))}%` }}
      />
    </div>
  )
}

export function Badge({
  children,
  tone = 'neutral',
}: {
  children: ReactNode
  tone?: 'neutral' | 'filler' | 'recap' | 'accent' | 'success' | 'warning' | 'sky' | 'overlay' | 'overlay-success' | 'overlay-neutral'
}) {
  const tones = {
    neutral: 'bg-base-800 text-base-300',
    filler: 'bg-filler/15 text-amber-300',
    recap: 'bg-recap/15 text-red-300',
    accent: 'bg-accent-500/20 text-accent-300',
    success: 'bg-emerald-500/15 text-emerald-300',
    warning: 'bg-amber-500/15 text-amber-300',
    sky: 'bg-sky-400/15 text-sky-300',
    overlay: 'bg-base-950/85 text-base-100',
    'overlay-success': 'bg-base-950/85 text-emerald-300',
    'overlay-neutral': 'bg-base-950/85 text-base-200',
  }
  return (
    <span
      className={cx(
        'rounded-md px-1.5 py-0.5 text-xs leading-tight font-semibold whitespace-nowrap',
        tones[tone],
      )}
    >
      {children}
    </span>
  )
}

export function Select({
  value,
  onChange,
  children,
  className,
  'aria-label': label,
}: {
  value: string
  onChange: (value: string) => void
  children: ReactNode
  className?: string
  'aria-label'?: string
}) {
  const rowLabel = useContext(ControlLabel)
  return (
    <div className={cx('relative shrink-0', className)}>
      <select
        value={value}
        aria-label={label ?? rowLabel}
        onChange={(e) => onChange(e.target.value)}
        className="h-10 w-full appearance-none rounded-xl bg-base-800 pr-8 pl-3 text-sm text-base-100 transition-colors hover:bg-base-750 focus:outline-hidden focus-visible:ring-2 focus-visible:ring-accent-400 pointer-coarse:h-12"
      >
        {children}
      </select>
      <svg
        viewBox="0 0 20 20"
        aria-hidden
        className="pointer-events-none absolute top-1/2 right-2.5 size-3.5 -translate-y-1/2 text-base-400"
      >
        <path
          d="M6 8l4 4 4-4"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.75"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
      </svg>
    </div>
  )
}

export function SwitchTrack({ on }: { on: boolean }) {
  return (
    <span
      aria-hidden
      className={cx(
        'relative h-6 w-11 shrink-0 rounded-full transition-colors duration-120 pointer-coarse:h-8 pointer-coarse:w-[3.25rem]',
        on ? 'bg-accent-500' : 'bg-base-700',
      )}
    >
      <span
        className={cx(
          'absolute top-0.5 left-0.5 size-5 rounded-full shadow-sm transition-transform duration-120 pointer-coarse:size-7',
          on ? 'translate-x-5 bg-on-accent' : 'bg-white',
        )}
      />
    </span>
  )
}

export function Switch({
  on,
  onChange,
  disabled,
  busy = false,
  'aria-label': label,
}: {
  on: boolean
  onChange: (on: boolean) => void
  disabled?: boolean
  busy?: boolean
  'aria-label'?: string
}) {
  const rowLabel = useContext(ControlLabel)
  const rowHint = useContext(ControlHint)
  return (
    <button
      type="button"
      role="switch"
      aria-checked={on}
      aria-label={label ?? rowLabel}
      aria-describedby={label ? undefined : rowHint}
      disabled={disabled}
      aria-disabled={busy || undefined}
      onClick={() => !busy && onChange(!on)}
      className={cx(
        'tap relative h-6 w-11 shrink-0 rounded-full transition-colors duration-120 disabled:opacity-60 aria-disabled:opacity-60 pointer-coarse:h-8 pointer-coarse:w-[3.25rem]',
        'focus:outline-hidden focus-visible:ring-2 focus-visible:ring-white focus-visible:ring-offset-2 focus-visible:ring-offset-base-950',
        on ? 'bg-accent-500' : 'bg-base-700',
      )}
    >
      <span
        className={cx(
          'absolute top-0.5 left-0.5 size-5 rounded-full shadow-sm transition-transform duration-120 pointer-coarse:size-7',
          on ? 'translate-x-5 bg-on-accent' : 'bg-white',
        )}
      />
    </button>
  )
}

export function CloseButton({ onClick, label = 'Close' }: { onClick: () => void; label?: string }) {
  return (
    <button
      type="button"
      onClick={onClick}
      aria-label={label}
      className="tap relative grid size-9 shrink-0 place-items-center rounded-full text-base-400 transition-colors hover:bg-base-800 hover:text-base-100 pointer-coarse:size-11"
    >
      <svg viewBox="0 0 24 24" className="size-4" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" aria-hidden>
        <path d="m6 6 12 12M18 6 6 18" />
      </svg>
    </button>
  )
}

const STAR_PATH = 'm12 3 2.7 5.6 6.1.9-4.4 4.3 1 6.1L12 17l-5.4 2.9 1-6.1-4.4-4.3 6.1-.9L12 3Z'
const STAR_STEPS: Record<string, number> = { ArrowRight: 5, ArrowUp: 5, ArrowLeft: -5, ArrowDown: -5, PageUp: 10, PageDown: -10 }

function StarRow({ className, style }: { className: string; style?: CSSProperties }) {
  return (
    <span aria-hidden className={cx('pointer-events-none absolute inset-0 flex', className)} style={style}>
      {Array.from({ length: 10 }, (_, i) => (
        <svg key={i} viewBox="2 1.5 20 20" className="h-full min-w-0 flex-1">
          <path d={STAR_PATH} fill="currentColor" />
        </svg>
      ))}
    </span>
  )
}

export function StarRating({
  value,
  onChange,
  title,
  note,
  label = 'Your score',
  size = 'md',
  disabled = false,
  centered = false,
}: {
  value: number
  onChange: (score: number) => void
  title?: ReactNode
  note?: ReactNode
  label?: string
  size?: 'md' | 'lg' | 'xl'
  disabled?: boolean
  centered?: boolean
}) {
  const [shown, setShown] = useState<number | null>(null)
  const strip = useRef<HTMLDivElement>(null)
  const dragging = useRef<number | null>(null)
  const waiting = useRef<{ timer: number; score: number } | null>(null)
  const latest = useRef({ value, onChange })
  useEffect(() => {
    latest.current = { value, onChange }
  })
  useEffect(
    () => () => {
      const left = waiting.current
      if (!left) return
      window.clearTimeout(left.timer)
      if (left.score !== latest.current.value) latest.current.onChange(left.score)
    },
    [],
  )
  const at = shown ?? value
  const previewing = shown !== null && shown !== value

  const commit = (score: number) => {
    if (waiting.current) window.clearTimeout(waiting.current.timer)
    waiting.current = null
    setShown(null)
    if (score !== latest.current.value) latest.current.onChange(score)
  }
  const fromX = (x: number) => {
    const r = strip.current?.getBoundingClientRect()
    if (!r || r.width === 0) return at
    return Math.min(20, Math.max(1, Math.ceil(((x - r.left) / r.width) * 20))) * 5
  }
  const slideTo = (e: ReactPointerEvent, score: number) => {
    if (score !== at && e.pointerType !== 'mouse') navigator.vibrate?.(6)
    setShown(score)
  }
  const word = at > 0 ? scoreWord(at) : ''

  return (
    <div className={cx(disabled && 'opacity-60')}>
      <div className={cx('flex items-end gap-3', centered ? 'justify-center' : 'justify-between')}>
        {!centered && <div className="min-w-0">{title}</div>}
        {centered && at === 0 ? (
          <p
            data-star-hint
            aria-hidden
            className={cx('flex items-center text-base-300', size === 'xl' ? 'h-10 text-base' : size === 'lg' ? 'h-8 text-sm' : 'h-7 text-sm')}
          >
            <span className="pointer-coarse:hidden">Click a star, its left half for .5</span>
            <span className="hidden pointer-coarse:inline">Tap or slide across the stars</span>
          </p>
        ) : (
          <p
            className={cx(
              'flex shrink-0 items-end leading-none',
              centered && (size === 'xl' ? 'h-10' : size === 'lg' ? 'h-8' : 'h-7'),
              at === 0 && 'invisible',
            )}
            aria-hidden
          >
            <span>
              <span
                className={cx('font-bold text-amber-300 tabular-nums', size === 'lg' ? 'text-3xl' : size === 'xl' ? 'text-4xl' : 'text-2xl')}
              >
                {at > 0 ? scoreText(at) : '0'}
              </span>
              <span className={cx('font-medium text-base-400', size === 'xl' ? 'text-base' : 'text-sm')}>/10</span>
              {centered && word && (
                <span className={cx('ml-2.5 font-medium text-base-200', size === 'xl' ? 'text-lg' : 'text-base')}>{word}</span>
              )}
            </span>
          </p>
        )}
      </div>
      <div
        ref={strip}
        role="slider"
        tabIndex={disabled ? -1 : 0}
        aria-label={label}
        aria-valuemin={0}
        aria-valuemax={10}
        aria-valuenow={at / 10}
        aria-valuetext={at > 0 ? `${scoreText(at)} out of 10, ${word}` : 'Not rated'}
        aria-disabled={disabled || undefined}
        data-own-keys
        className={cx(
          'relative mt-1.5 w-full cursor-pointer touch-pan-y rounded-lg select-none [-webkit-tap-highlight-color:transparent]',
          size === 'lg' ? 'h-12' : size === 'xl' ? 'h-14' : 'h-11',
          'focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-400',
          disabled && 'pointer-events-none',
        )}
        onPointerDown={(e) => {
          if (disabled || e.button !== 0) return
          dragging.current = e.pointerId
          e.currentTarget.setPointerCapture(e.pointerId)
          slideTo(e, fromX(e.clientX))
        }}
        onPointerMove={(e) => {
          if (disabled) return
          if (dragging.current === e.pointerId || (dragging.current === null && e.pointerType === 'mouse')) slideTo(e, fromX(e.clientX))
        }}
        onPointerUp={(e) => {
          if (dragging.current !== e.pointerId) return
          dragging.current = null
          commit(fromX(e.clientX))
        }}
        onPointerCancel={() => {
          dragging.current = null
          setShown(null)
        }}
        onPointerLeave={(e) => {
          if (dragging.current === null && e.pointerType === 'mouse') setShown(null)
        }}
        onKeyDown={(e) => {
          if (disabled) return
          if (e.key === 'Enter') {
            if (shown !== null) commit(shown)
            return
          }
          const step = STAR_STEPS[e.key]
          const next = step !== undefined ? Math.min(100, Math.max(0, at + step)) : e.key === 'Home' ? 0 : e.key === 'End' ? 100 : null
          if (next === null) return
          e.preventDefault()
          setShown(next)
          if (waiting.current) window.clearTimeout(waiting.current.timer)
          waiting.current = { score: next, timer: window.setTimeout(() => commit(next), 800) }
        }}
        onBlur={() => {
          if (waiting.current) commit(waiting.current.score)
        }}
      >
        <StarRow className="text-white/15" />
        <StarRow
          className={previewing ? 'text-amber-200' : 'text-amber-400'}
          style={{ clipPath: `inset(0 ${100 - at}% 0 0)` }}
        />
      </div>
      <div
        className={cx(
          'flex items-center gap-3',
          centered && value === 0 && !note ? 'h-0 overflow-hidden' : 'mt-1 min-h-6',
          centered ? 'flex-wrap justify-center text-center' : 'justify-between',
          size === 'xl' ? 'text-sm' : size === 'lg' ? 'text-[13px]' : 'text-xs',
        )}
      >
        <p className="min-w-0 text-base-400">
          {!centered && (
            <span aria-hidden>
              {at > 0 ? (
                <span className="font-medium text-base-200">{word}</span>
              ) : (
                <>
                  <span className="pointer-coarse:hidden">Click a star, its left half for .5</span>
                  <span className="hidden pointer-coarse:inline">Tap or slide across the stars</span>
                </>
              )}
            </span>
          )}
          <span aria-live="polite">{note}</span>
        </p>
        {value > 0 && !disabled && (
          <button
            type="button"
            aria-label="Remove your score"
            onClick={() => {
              commit(0)
              strip.current?.focus()
            }}
            className="tap relative shrink-0 rounded px-1 text-base-400 hover:text-white focus-visible:outline-2 focus-visible:outline-accent-400"
          >
            Remove
          </button>
        )}
      </div>
    </div>
  )
}
