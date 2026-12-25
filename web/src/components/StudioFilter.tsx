import { useCallback, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { useQuery } from '@tanstack/react-query'
import { api, query } from '../lib/api'
import { cx } from '../lib/format'
import { buttonClass } from '../lib/ui'
import { TextInput } from './ui'
import { useAnchorBox, useDebounced, useDismiss, useModalFocus } from '../lib/hooks'

interface Studio {
  id: number
  name: string
}

export function StudioFilter({
  value,
  onChange,
}: {
  value?: Studio
  onChange: (studio?: Studio) => void
}) {
  const [open, setOpen] = useState(false)
  const [term, setTerm] = useState('')
  const search = useDebounced(term.trim(), 250)
  const close = useCallback(() => setOpen(false), [])
  const ref = useDismiss<HTMLDivElement>(close, open)
  const trigger = useRef<HTMLButtonElement>(null)
  const box = useAnchorBox(trigger, open)
  const menuRef = useRef<HTMLDivElement>(null)
  useModalFocus(menuRef, open)

  const found = useQuery({
    enabled: open && search.length >= 2,
    queryKey: ['studios', search],
    queryFn: ({ signal }) =>
      api.get<{ studios: Studio[] }>(`/api/studios${query({ q: search })}`, signal),
    staleTime: 60 * 60_000,
  })
  const studios = (search.length >= 2 && found.data?.studios) || []
  const hint =
    search.length < 2
      ? 'Type a name, e.g. MAPPA'
      : found.isPending
        ? 'Searching…'
        : found.isError
          ? "Studio search didn't answer."
          : studios.length === 0
            ? 'No studio by that name'
            : ''
  const pick = (studio?: Studio) => {
    onChange(studio)
    setOpen(false)
    setTerm('')
  }
  const onKey = (e: React.KeyboardEvent<HTMLElement>) => {
    const typing = e.target instanceof HTMLInputElement
    if (e.key === 'Enter' && typing) {
      e.preventDefault()
      if (search === term.trim() && studios[0]) pick(studios[0])
      return
    }
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return
    const options = [...e.currentTarget.querySelectorAll<HTMLElement>('[role="option"]')]
    if (options.length === 0) return
    e.preventDefault()
    const to = options.indexOf(document.activeElement as HTMLElement) + (e.key === 'ArrowDown' ? 1 : -1)
    if (to < 0) e.currentTarget.querySelector('input')?.focus()
    else options[Math.min(to, options.length - 1)].focus()
  }

  return (
    <div className="relative" ref={ref}>
      <button
        ref={trigger}
        type="button"
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-label={value ? `Studio: ${value.name}` : undefined}
        onClick={() => setOpen((v) => !v)}
        className={cx(
          'flex h-9 items-center gap-1.5 rounded-full px-3.5 text-sm font-medium transition-colors pointer-coarse:min-h-11',
          value
            ? 'bg-accent-500/15 text-accent-300 hover:bg-accent-500/25'
            : open
              ? 'bg-base-750 text-white'
              : 'bg-base-800 text-base-200 hover:bg-base-750 hover:text-white',
        )}
      >
        {value ? value.name : 'Studio'}
        <svg viewBox="0 0 24 24" className="size-3.5 opacity-60" aria-hidden>
          <path d="m6 9 6 6 6-6" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />
        </svg>
      </button>
      {open &&
        box &&
        createPortal(
          <div
            ref={menuRef}
            data-portal-menu
            onKeyDown={onKey}
            style={{
              top: Math.min(box.bottom + 6, window.innerHeight - 340),
              left: Math.max(8, Math.min(box.left, window.innerWidth - 264)),
            }}
            className="fixed z-50 w-64 animate-rise rounded-xl bg-base-750 p-2 shadow-panel"
          >
            <TextInput
              autoFocus
              value={term}
              onChange={(e) => setTerm(e.target.value)}
              placeholder="Search studios…"
              aria-label="Search studios"
              className="w-full"
            />
            {value && (
              <button
                type="button"
                onClick={() => pick()}
                className="mt-1 w-full rounded-lg px-2.5 py-1.5 text-left text-[13px] text-base-400 transition-colors hover:bg-base-700 hover:text-white pointer-coarse:min-h-11"
              >
                Clear studio
              </button>
            )}
            <div className="mt-1.5 flex items-center gap-3 px-2 text-xs">
              <p role="status" className={cx(hint && 'py-1.5', found.isError ? 'text-red-300' : 'text-base-400')}>
                {hint}
              </p>
              {search.length >= 2 && found.isError && (
                <button type="button" onClick={() => found.refetch()} className={buttonClass('secondary', 'sm')}>
                  Try again
                </button>
              )}
            </div>
            {studios.length > 0 && (
              <ul role="listbox" aria-label="Studios" className="max-h-64 overflow-y-auto scrollbar-thin">
                {studios.map((s) => (
                  <li key={s.id} role="presentation">
                    <button
                      type="button"
                      role="option"
                      aria-selected={s.id === value?.id}
                      onClick={() => pick(s)}
                      className="w-full rounded-lg px-2.5 py-1.5 text-left text-sm text-base-200 hover:bg-base-700 pointer-coarse:min-h-11"
                    >
                      {s.name}
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </div>,
          document.body,
        )}
    </div>
  )
}
