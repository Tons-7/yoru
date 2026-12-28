import { useCallback, useEffect, useEffectEvent, useRef, useState, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { ConfirmInline } from './ui'
import { RemoveNote } from './Rating'
import { LIST_STATUSES, type ListStatus } from '../lib/api'
import { useRemoveStatus, useSetStatus } from '../lib/queries'
import { cx } from '../lib/format'
import { toast } from '../lib/toast'
import { useAnchorBox, useDismiss, useModalFocus, walkMenu } from '../lib/hooks'

export function StatusMenu({
  animeId,
  title,
  current,
  compact,
  quiet,
  tile,
  onNotInterested,
}: {
  animeId: number
  title?: string
  current?: string | null
  compact?: boolean
  quiet?: boolean
  tile?: boolean
  onNotInterested?: () => void
}) {
  const [open, setOpen] = useState(false)
  const close = useCallback(() => setOpen(false), [])
  const ref = useDismiss<HTMLDivElement>(close, open, true)
  const trigger = useRef<HTMLButtonElement>(null)
  const menuRef = useRef<HTMLDivElement>(null)
  useModalFocus(menuRef, open)
  const setStatus = useSetStatus({ inline: true })
  const [confirmRewatch, setConfirmRewatch] = useState(false)
  const remove = useRemoveStatus()
  const [confirmRemove, setConfirmRemove] = useState(false)
  const error = setStatus.error ?? remove.error
  const done = () => {
    setConfirmRewatch(false)
    setConfirmRemove(false)
    setOpen(false)
  }
  const change = (status: ListStatus) => {
    remove.reset()
    setStatus.mutate({ animeId, status }, { onSuccess: done })
  }
  const takeOff = () => {
    setStatus.reset()
    remove.mutate(animeId, { onSuccess: done })
  }
  const failed = useEffectEvent((e: Error) => {
    if (!open) toast(`Couldn't change your list: ${e.message}`)
  })
  useEffect(() => {
    if (error) failed(error)
  }, [error])

  const active = LIST_STATUSES.find((s) => s.value === current)

  const box = useAnchorBox(trigger, open)
  const above = !!box && window.innerHeight - box.bottom < 430 && box.top > window.innerHeight - box.bottom
  const menu = box && {
    top: above ? undefined : Math.max(8, box.bottom + 6),
    bottom: above ? Math.max(8, window.innerHeight - box.top + 6) : undefined,
    maxHeight: above ? box.top - 14 : window.innerHeight - box.bottom - 14,
    left: Math.max(8, Math.min(box.right - 192, window.innerWidth - 200)),
  }

  return (
    <div className={cx('relative', tile && 'max-sm:flex')} ref={ref}>
      <button
        ref={trigger}
        type="button"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={`${active ? `Listed as ${active.label}` : 'Add to list'}${title ? `: ${title}` : ''}`}
        onClick={(e) => {
          e.preventDefault()
          e.stopPropagation()
          setOpen((v) => !v)
          setConfirmRewatch(false)
          setConfirmRemove(false)
          setStatus.reset()
          remove.reset()
        }}
        className={cx(
          'flex items-center gap-1.5 font-medium transition-colors focus:outline-hidden focus-visible:ring-2 focus-visible:ring-white',
          compact
            ? 'tap relative size-8 justify-center rounded-full'
            : 'press h-10 rounded-xl px-4 text-sm pointer-coarse:min-h-11',
          tile &&
            'justify-center max-sm:h-auto max-sm:min-h-16 max-sm:w-full max-sm:flex-col max-sm:gap-1 max-sm:px-1 max-sm:py-2 max-sm:text-xs [&_svg:first-child]:max-sm:size-5',
          compact
            ? active && !quiet
              ? 'bg-accent-500 text-on-accent shadow-md shadow-black/40 hover:bg-accent-600'
              : 'bg-base-950/75 text-white/90 hover:bg-base-950/90 hover:text-white'
            : 'bg-base-800 text-base-100 hover:bg-base-750',
        )}
      >
        <BookmarkIcon filled={!!active} />
        {!compact && <span>{active?.label ?? 'Add to list'}</span>}
        {!compact && (
          <svg viewBox="0 0 20 20" className={cx('size-3.5 text-base-400', tile && 'max-sm:hidden')} aria-hidden>
            <path d="M6 8l4 4 4-4" fill="none" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
        )}
      </button>

      {open && menu && createPortal(
        <div
          ref={menuRef}
          role="menu"
          aria-label="List status"
          onKeyDown={walkMenu}
          data-portal-menu
          style={{ top: menu.top, bottom: menu.bottom, left: menu.left, maxHeight: menu.maxHeight }}
          className="fixed z-50 w-48 origin-top-right animate-rise overflow-y-auto overscroll-contain rounded-xl bg-base-750 p-1 shadow-panel"
        >
          {LIST_STATUSES.map((status) => (
            <button
              key={status.value}
              role="menuitemradio"
              aria-checked={status.value === current}
              disabled={setStatus.isPending || remove.isPending}
              onClick={(e) => {
                e.preventDefault()
                e.stopPropagation()
                if (status.value === 'REPEATING' && current !== 'REPEATING') {
                  setConfirmRewatch(true)
                  return
                }
                setConfirmRewatch(false)
                change(status.value)
              }}
              className={cx(
                'flex min-h-10 w-full items-center justify-between rounded-lg px-2.5 text-left text-sm transition-colors pointer-coarse:min-h-11',
                status.value === current
                  ? 'text-accent-300'
                  : 'text-base-100 hover:bg-base-700',
              )}
            >
              {status.label}
              {status.value === current && <CheckIcon />}
            </button>
          ))}
          {confirmRewatch && (
            <Confirming>
              <ConfirmInline
                note="Progress and ticks reset"
                label={setStatus.isPending ? 'Starting…' : 'Rewatch'}
                tone="accent"
                size="sm"
                pending={setStatus.isPending}
                onConfirm={() => change('REPEATING')}
                onCancel={() => setConfirmRewatch(false)}
              />
            </Confirming>
          )}
          {current &&
            (confirmRemove ? (
              <Confirming>
                <ConfirmInline
                  note={<RemoveNote />}
                  label={remove.isPending ? 'Removing…' : 'Remove'}
                  size="sm"
                  pending={remove.isPending}
                  onConfirm={takeOff}
                  onCancel={() => setConfirmRemove(false)}
                />
              </Confirming>
            ) : (
              <button
                role="menuitem"
                onClick={(e) => {
                  e.preventDefault()
                  e.stopPropagation()
                  setConfirmRemove(true)
                }}
                className="mt-1 flex min-h-10 w-full items-center rounded-lg px-2.5 text-left text-sm text-red-300 transition-colors hover:bg-recap/15 pointer-coarse:min-h-11"
              >
                Remove from list
              </button>
            ))}
          {onNotInterested && !current && (
            <button
              role="menuitem"
              onClick={(e) => {
                e.preventDefault()
                e.stopPropagation()
                setOpen(false)
                onNotInterested()
              }}
              className="mt-1 flex min-h-10 w-full items-center rounded-lg border-t border-base-700 px-2.5 text-left text-sm text-base-300 transition-colors hover:bg-base-700 hover:text-white pointer-coarse:min-h-11"
            >
              Not interested
            </button>
          )}
          {error && (
            <div className="mt-1 border-t border-base-700 pt-1.5">
              <p role="alert" className="px-2.5 pb-1 text-xs text-red-300">{error.message}</p>
              <button
                role="menuitem"
                onClick={(e) => {
                  e.preventDefault()
                  e.stopPropagation()
                  if (setStatus.isError) change(setStatus.variables.status)
                  else takeOff()
                }}
                className="flex min-h-10 w-full items-center rounded-lg px-2.5 text-left text-sm text-base-100 transition-colors hover:bg-base-700 pointer-coarse:min-h-11"
              >
                Try again
              </button>
            </div>
          )}
        </div>,
        document.body,
      )}
    </div>
  )
}

function Confirming({ children }: { children: ReactNode }) {
  return (
    <div
      data-grow="row"
      onClick={(e) => e.stopPropagation()}
      className="mt-1 flex flex-wrap items-center gap-2 border-t border-base-700 px-2.5 py-2 **:data-confirm-note:basis-full"
    >
      {children}
    </div>
  )
}

function BookmarkIcon({ filled }: { filled: boolean }) {
  return (
    <svg viewBox="0 0 24 24" className="size-4 shrink-0" aria-hidden>
      <path
        d="M6 4.5A1.5 1.5 0 0 1 7.5 3h9A1.5 1.5 0 0 1 18 4.5v16l-6-4-6 4v-16Z"
        fill={filled ? 'currentColor' : 'none'}
        stroke="currentColor"
        strokeWidth="1.6"
        strokeLinejoin="round"
      />
    </svg>
  )
}

function CheckIcon() {
  return (
    <svg viewBox="0 0 24 24" className="size-4" aria-hidden>
      <path
        d="m5 13 4 4L19 7"
        fill="none"
        stroke="currentColor"
        strokeWidth="2"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  )
}
