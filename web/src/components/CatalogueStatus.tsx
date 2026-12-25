import { useCallback, useSyncExternalStore } from 'react'
import { notifyManager, useQueryClient } from '@tanstack/react-query'
import { ApiError, catalogueSource } from '../lib/api'
import { cx } from '../lib/format'
import { freshness } from '../lib/freshness'
import { reach } from '../lib/reach'

const LABEL = { fresh: 'Up to date', updating: 'Updating', saved: 'Saved copy', down: 'AniList is down', gone: 'Not connected' }
const TEXT = {
  fresh: 'text-emerald-300',
  updating: 'text-accent-300',
  saved: 'text-amber-200',
  down: 'text-amber-200',
  gone: 'text-red-300',
}
const DOT = { fresh: 'bg-emerald-400', saved: 'bg-amber-400', down: 'bg-amber-400', gone: 'bg-red-400' }

const saysDown = (error: unknown) =>
  error instanceof ApiError && !!(error.body as { anilistDown?: boolean } | null | undefined)?.anilistDown

function useAnilistDown() {
  const cache = useQueryClient().getQueryCache()
  return useSyncExternalStore(
    useCallback((changed: () => void) => cache.subscribe(notifyManager.batchCalls(changed)), [cache]),
    () => cache.getAll().some((q) => q.state.status === 'error' && saysDown(q.state.error) && q.isActive()),
  )
}

export function CatalogueStatus({ label = true, quiet = false }: { label?: boolean; quiet?: boolean }) {
  const updating = useSyncExternalStore(freshness.subscribe, freshness.updating)
  const savedAt = useSyncExternalStore(catalogueSource.subscribe, catalogueSource.savedAt)
  const gone = useSyncExternalStore(reach.subscribe, reach.gone)
  const down = useAnilistDown()
  const state = gone ? 'gone' : savedAt != null ? 'saved' : down ? 'down' : updating ? 'updating' : 'fresh'
  return (
    <span
      role="img"
      aria-label={`Catalogue: ${LABEL[state]}`}
      data-catalogue={state}
      className={cx('flex h-9 shrink-0 items-center gap-1.5 px-1 text-xs font-medium whitespace-nowrap', TEXT[state])}
    >
      {state === 'updating' ? (
        <span className="size-3 animate-spin rounded-full border-2 border-accent-400/30 border-t-accent-400 motion-reduce:animate-none" />
      ) : (
        <span className={cx('m-0.5 size-2 rounded-full', DOT[state])} />
      )}
      {label ? (
        <span
          className={cx(
            'hidden overflow-hidden transition-[max-width,opacity] duration-400 xl:inline-block motion-reduce:transition-none',
            quiet ? 'max-w-0 opacity-0' : 'max-w-24 opacity-100',
          )}
        >
          {LABEL[state]}
        </span>
      ) : (
        state !== 'fresh' && <span aria-hidden>{LABEL[state]}</span>
      )}
    </span>
  )
}
