import { useEffect, useEffectEvent, useRef, useState } from 'react'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { api, statusLabel, type LibraryItem, type ListStatus } from '../lib/api'
import { cx } from '../lib/format'
import { useMediaQuery } from '../lib/hooks'
import {
  patchFirst,
  patchItem,
  progressPatch,
  refreshElsewhere,
  sendProgress,
  STATUS_ORDER,
  useRemoveFromLibrary,
} from '../lib/library'
import { airedOf } from '../lib/libraryText'
import { holdLibrary, rememberAlert, type ListChange } from '../lib/queries'
import { toast } from '../lib/toast'
import { PopSheet } from './PopSheet'
import { RemoveNote, ScoreSync } from './Rating'
import { ConfirmInline, inputClass, StarRating, Switch } from './ui'

export function QuickEdit({
  item,
  large = false,
  className,
}: {
  item: LibraryItem
  large?: boolean
  className?: string
}) {
  const [open, setOpen] = useState(false)
  const trigger = useRef<HTMLButtonElement>(null)
  const close = () => setOpen(false)

  return (
    <>
      <button
        ref={trigger}
        type="button"
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-label={`Edit ${item.title}`}
        onClick={() => setOpen((v) => !v)}
        className={cx(
          'tap press relative grid shrink-0 place-items-center rounded-full text-base-400 transition-colors hover:bg-base-800 hover:text-white aria-expanded:bg-base-800 aria-expanded:text-white',
          large ? 'size-11' : 'size-8',
          className,
        )}
      >
        <DotsGlyph />
      </button>
      <PopSheet open={open} onClose={close} title={item.title} anchor={trigger} width={360}>
        {open && <EditBody item={item} onClose={close} />}
      </PopSheet>
    </>
  )
}

function EditBody({ item, onClose }: { item: LibraryItem; onClose: () => void }) {
  const qc = useQueryClient()
  const changed = useRef(false)
  const onChanged = () => {
    changed.current = true
  }
  const work = useRef(new Set<Promise<unknown>>())
  const track = <T,>(p: Promise<T>): Promise<T> => {
    work.current.add(p)
    const done = () => {
      work.current.delete(p)
    }
    p.then(done, done)
    return p
  }
  const wide = useMediaQuery('(min-width: 40rem)')
  const remove = useRemoveFromLibrary()
  const [count, setCount] = useState(item.progress)
  const [typed, setTyped] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [confirmRewatch, setConfirmRewatch] = useState(false)
  const shown = useRef(item.progress)
  const sent = useRef(item.progress)
  const timer = useRef(0)
  const inFlight = useRef<Promise<unknown>>(Promise.resolve())
  const failures = useRef(0)
  const status = useRef(item.status)
  useEffect(() => {
    status.current = item.status
  }, [item.status])

  const total = item.episodes || null
  const [opened] = useState(() => Date.now() / 1000)
  const aired = airedOf(item, opened)
  const [start] = useState(item.progress)
  const ceiling = aired === null ? total : Math.max(Math.min(aired, total ?? aired), start)

  const flush = () => {
    window.clearTimeout(timer.current)
    const from = sent.current
    const to = shown.current
    if (from === to) return inFlight.current
    sent.current = to
    onChanged()
    const was = status.current
    patchFirst(qc, item.id, progressPatch({ ...item, progress: from, status: was }, to))
    const queuedAt = failures.current
    inFlight.current = inFlight.current
      .then(() => (failures.current === queuedAt ? track(sendProgress(item.id, from, to)) : undefined))
      .then(
        () => refreshElsewhere(qc),
        (e: Error) => {
          failures.current++
          sent.current = from
          shown.current = from
          setCount(from)
          status.current = was
          patchItem(qc, item.id, { progress: from, status: was })
          fail("Couldn't save episodes watched", e)
        },
      )
    return inFlight.current
  }
  const leave = useEffectEvent(() => {
    keepTyped()
    void Promise.allSettled([flush(), ...work.current]).then(() => {
      void qc.invalidateQueries({ queryKey: ['library'], predicate: (q) => changed.current || q.state.isInvalidated })
    })
  })
  const showing = useRef(true)
  useEffect(() => {
    showing.current = true
    const release = holdLibrary()
    return () => {
      showing.current = false
      release()
      leave()
    }
  }, [])
  const fail = (what: string, e: Error) => {
    if (showing.current) setError(`${what}: ${e.message}`)
    else toast(`${what} for ${item.title}: ${e.message}`)
  }

  const show = (to: number) => {
    const next = Math.max(0, Math.min(ceiling ?? Infinity, to))
    shown.current = next
    setCount(next)
    setError(null)
  }
  const step = (delta: number) => {
    show(shown.current + delta)
    window.clearTimeout(timer.current)
    timer.current = window.setTimeout(flush, 600)
  }
  const keepTyped = () => {
    setTyped(null)
    if (!typed) return
    show(Number(typed))
    void flush()
  }

  const setStatus = useMutation({
    meta: { inline: true },
    mutationFn: (next: ListStatus) =>
      track(flush().then(() => api.post<ListChange>('/api/status', { animeId: item.id, status: next }))),
    onMutate: (next) => {
      setError(null)
      onChanged()
      const before = { status: item.status, progress: shown.current }
      const sentBefore = sent.current
      const restart = next === 'REPEATING' && item.status !== 'REPEATING'
      if (!restart) void flush()
      patchFirst(qc, item.id, restart ? { status: next, progress: 0 } : { status: next })
      if (restart) {
        shown.current = sent.current = 0
        setCount(0)
      }
      return { before, restart, sentBefore }
    },
    onSuccess: (res) => {
      rememberAlert(qc, item.id, res.notify)
      refreshElsewhere(qc)
    },
    onError: (e, _next, ctx) => {
      if (ctx) {
        patchItem(qc, item.id, ctx.before)
        if (ctx.restart) {
          shown.current = ctx.before.progress
          sent.current = ctx.sentBefore
          setCount(ctx.before.progress)
          if (shown.current !== sent.current) void flush()
        }
      }
      fail("Couldn't change the status", e)
    },
  })

  const scoreTap = useRef(0)
  const setScore = useMutation({
    meta: { inline: true },
    mutationFn: (n: number) => track(api.post('/api/score', { animeId: item.id, score: n })),
    onMutate: (n) => {
      setError(null)
      onChanged()
      patchFirst(qc, item.id, item.status ? { score: n } : { score: n, status: 'PLANNING' })
      return { before: { score: item.score, status: item.status }, tap: ++scoreTap.current }
    },
    onSuccess: () => refreshElsewhere(qc),
    onError: (e, _n, ctx) => {
      if (ctx && ctx.tap === scoreTap.current) patchItem(qc, item.id, ctx.before)
      fail("Couldn't save your score", e)
    },
  })

  const setFavourite = useMutation({
    meta: { inline: true },
    mutationFn: (on: boolean) => track(api.post('/api/bookmarks', { animeId: item.id, favourite: on })),
    onMutate: (on) => {
      setError(null)
      onChanged()
      patchFirst(qc, item.id, { favourite: on })
    },
    onSuccess: () => {
      refreshElsewhere(qc)
      void qc.invalidateQueries({ queryKey: ['hidden'] })
    },
    onError: (e, on) => {
      patchItem(qc, item.id, { favourite: !on })
      fail("Couldn't change Favourite", e)
    },
  })

  const pickStatus = (next: ListStatus) => {
    if (next === item.status) return
    if (next === 'REPEATING') {
      setConfirmRewatch(true)
      return
    }
    setConfirmRewatch(false)
    setStatus.mutate(next)
  }

  const summary = [
    statusLabel(item.status) || 'Not in a list',
    total ? `${count} of ${total}` : count > 0 ? `${count} watched` : null,
  ]
    .filter(Boolean)
    .join(' · ')
  const atLast = !!total && count >= total
  const blocked = ceiling !== null && count >= ceiling && !atLast

  return (
    <div className="space-y-4 pb-1 sm:p-2">
      <div className="flex items-center gap-3">
        {item.cover ? (
          <img src={item.cover} alt="" className="aspect-2/3 w-12 shrink-0 rounded-md object-cover" />
        ) : (
          <div className="aspect-2/3 w-12 shrink-0 rounded-md bg-base-850" />
        )}
        <div className="min-w-0">
          {wide && <p className="line-clamp-2 text-[15px] font-semibold text-base-100">{item.title}</p>}
          <p className="text-[13px] text-base-400 tabular-nums">{summary}</p>
        </div>
      </div>

      <section aria-label="Episodes watched">
        <p className="mb-1.5 text-[13px] font-medium text-base-400">Episodes watched</p>
        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={() => step(-1)}
            disabled={count <= 0}
            aria-label="One episode fewer"
            className="press grid size-12 shrink-0 place-items-center rounded-xl bg-base-800 text-xl text-base-100 transition-colors hover:bg-base-700 disabled:opacity-40"
          >
            −
          </button>
          <label className="flex min-h-12 min-w-0 flex-1 cursor-text items-center justify-center gap-2 text-base font-semibold text-white tabular-nums">
            <input
              value={typed ?? count}
              onChange={(e) => setTyped(e.target.value.replace(/\D/g, '').slice(0, 5))}
              onFocus={(e) => e.currentTarget.select()}
              onBlur={keepTyped}
              onKeyDown={(e) => {
                if (e.key === 'Enter') e.currentTarget.blur()
                else if (e.key === 'Escape' && typed !== null) {
                  e.preventDefault()
                  e.stopPropagation()
                  setTyped(null)
                }
              }}
              disabled={ceiling === 0}
              inputMode="numeric"
              enterKeyHint="done"
              autoComplete="off"
              aria-label="Episodes watched"
              className={cx(inputClass.replace('text-sm', 'text-base'), 'h-12 w-18 text-center')}
            />
            {total ? `of ${total}` : aired !== null && `of ${aired} out`}
          </label>
          <span role="status" className="sr-only">
            {total ? `${count} of ${total}` : count}
          </span>
          <button
            type="button"
            onClick={() => step(1)}
            disabled={ceiling !== null && count >= ceiling}
            data-autofocus={(count <= 0 && ceiling !== 0) || undefined}
            aria-label="One episode more"
            className="press grid size-12 shrink-0 place-items-center rounded-xl bg-base-800 text-xl text-base-100 transition-colors hover:bg-base-700 disabled:opacity-40"
          >
            +
          </button>
        </div>
        {atLast && count > item.progress && item.status !== 'COMPLETED' && (
          <p className="mt-1.5 text-[13px] text-emerald-400">The last episode: this marks it Completed.</p>
        )}
        {blocked && <p className="mt-1.5 text-[13px] text-base-400">Episode {count + 1} isn't out yet.</p>}
      </section>

      <section aria-label="Status">
        <p className="mb-1.5 text-[13px] font-medium text-base-400">Status</p>
        <div className="flex flex-wrap gap-1.5">
          {STATUS_ORDER.map((s) => (
            <button
              key={s}
              type="button"
              aria-pressed={item.status === s}
              disabled={setStatus.isPending}
              onClick={() => pickStatus(s)}
              className={cx(
                'h-9 rounded-full px-3 text-sm font-medium transition-colors pointer-coarse:h-11',
                item.status === s ? 'bg-accent-500 text-on-accent' : 'bg-base-800 text-base-200 hover:bg-base-700',
              )}
            >
              {statusLabel(s)}
            </button>
          ))}
        </div>
        {confirmRewatch && (
          <div data-grow="row" className="mt-2 flex flex-wrap items-center gap-2">
            <ConfirmInline
              note="Progress and ticks reset"
              label="Rewatch"
              tone="accent"
              size="sm"
              pending={setStatus.isPending}
              onConfirm={() => {
                setConfirmRewatch(false)
                setStatus.mutate('REPEATING')
              }}
              onCancel={() => setConfirmRewatch(false)}
            />
          </div>
        )}
      </section>

      <section aria-label="Your score">
        <StarRating
          value={item.score}
          onChange={(n) => setScore.mutate(n)}
          title={<p className="text-[13px] font-medium text-base-400">Your score</p>}
          note={<ScoreSync score={item.score} saving={setScore.isPending} saved={setScore.isSuccess} />}
        />
      </section>

      <label className="flex min-h-11 cursor-pointer items-center justify-between gap-3 text-[15px] text-base-100">
        Favourite
        <Switch
          on={!!item.favourite}
          onChange={(on) => setFavourite.mutate(on)}
          busy={setFavourite.isPending}
          aria-label="Favourite"
        />
      </label>

      {error && (
        <p role="alert" className="text-[13px] text-red-300">
          {error}
        </p>
      )}

      <button
        type="button"
        onClick={() => {
          void flush()
          onClose()
          remove(item)
        }}
        className="press flex min-h-11 w-full flex-col items-start justify-center rounded-lg text-left text-[15px] font-medium text-red-300 transition-colors hover:text-red-200"
      >
        {item.status ? 'Remove from list' : 'Remove from favourites'}
        {item.status && (
          <span className="text-xs font-normal text-base-400 empty:hidden">
            <RemoveNote />
          </span>
        )}
      </button>
    </div>
  )
}

function DotsGlyph() {
  return (
    <svg viewBox="0 0 24 24" className="size-4" fill="currentColor" aria-hidden>
      <circle cx="5" cy="12" r="1.8" />
      <circle cx="12" cy="12" r="1.8" />
      <circle cx="19" cy="12" r="1.8" />
    </svg>
  )
}
