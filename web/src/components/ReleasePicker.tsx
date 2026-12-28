import { useCallback, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { Link } from 'react-router-dom'
import { useQuery } from '@tanstack/react-query'
import { api, ApiError, query, type ReleaseCandidate } from '../lib/api'
import { bytes, cx } from '../lib/format'
import { Badge, Button, CloseButton, Skeleton, TextInput } from './ui'
import { useDismiss, useModalFocus } from '../lib/hooks'
import { useSmoothHeight } from '../lib/motion'
import { usePortalHome } from './keys'

interface Found {
  results: ReleaseCandidate[]
  queries: string[]
  problem?: string
  asked?: { found: number; dropped: number; problem?: string }
}

function nothingWords(asked: string, answer?: Found): { said: string; problem?: string } {
  if (!asked) return { said: "No release found under any of the show's titles.", problem: answer?.problem }
  const typed = answer?.asked
  if (typed?.problem) return { said: `Couldn't search for “${asked}”.`, problem: typed.problem }
  if (typed && typed.found > 0) {
    const what = typed.dropped > 0 ? 'episode' : 'show'
    return {
      said:
        typed.found === 1
          ? `Found 1 release for “${asked}”, but it doesn't fit this ${what}.`
          : `Found ${typed.found} releases for “${asked}”, but none fit this ${what}.`,
      problem: answer?.problem,
    }
  }
  return { said: `Nothing found for “${asked}”.`, problem: answer?.problem }
}

export function ReleasePicker({
  animeId,
  episode,
  audio,
  current,
  purpose,
  onPick,
  onClose,
  onAuto,
}: {
  animeId: number
  episode: number
  audio?: string
  current?: string
  purpose?: 'play' | 'download'
  onPick: (infoHash: string, title: string) => void
  onClose: () => void
  onAuto?: () => void
}) {
  const home = usePortalHome()
  const close = useCallback(() => onClose(), [onClose])
  const panel = useDismiss<HTMLDivElement>(close)
  useModalFocus(panel)

  const [typed, setTyped] = useState('')
  const [asked, setAsked] = useState('')
  const magnet = asked.startsWith('magnet:') ? asked : undefined
  const sources = useQuery({
    queryKey: ['sources', animeId, episode, audio, asked],
    queryFn: ({ signal }) => {
      const path = `/api/episode/sources${query({ id: animeId, episode, audio, q: magnet ? undefined : asked || undefined, magnet })}`
      return asked ? api.post<Found>(path, undefined, signal) : api.get<Found>(path, signal)
    },
    staleTime: 'static',
    gcTime: 0,
    retry: false,
  })

  const results = sources.data?.results ?? []
  const nothing = nothingWords(asked, sources.data)
  const searching = !sources.isFetching
    ? ''
    : magnet
      ? 'Reading the magnet link…'
      : asked
        ? 'Searching the sites…'
        : 'Searching the sites… This can take up to a minute.'
  const outcome = sources.isError
    ? sources.error.message
    : results.length === 0
      ? nothing.said
      : `${results.length} ${results.length === 1 ? 'release' : 'releases'} found`

  return createPortal(
    <div className="fixed inset-0 z-50 flex items-center justify-center p-4">
      <div className="absolute inset-0 animate-fade-in bg-black/70 backdrop-blur-sm" />
      <div
        ref={panel}
        role="dialog"
        aria-modal="true"
        aria-label="Choose a release"
        className="animate-fade-in relative flex max-h-[85dvh] w-full max-w-2xl flex-col rounded-xl border border-base-800 bg-base-900 shadow-2xl"
      >
        <div className="flex items-start justify-between gap-4 border-b border-base-850 p-4">
          <div>
            <h2 className="text-base font-semibold text-white">Choose a release</h2>
            <p className="mt-0.5 text-xs text-base-500">
              Episode {episode} · best first.{' '}
              {purpose === 'download'
                ? 'Picking one downloads it instead of the current release.'
                : 'Picking one plays it now and keeps it for this episode.'}
            </p>
            {onAuto && (
              <Button size="sm" onClick={onAuto} className="mt-2 sm:hidden">
                Back to automatic
              </Button>
            )}
          </div>
          <div className="flex shrink-0 items-center gap-2">
            {onAuto && (
              <Button size="sm" onClick={onAuto} className="max-sm:hidden">
                Back to automatic
              </Button>
            )}
            <CloseButton onClick={close} />
          </div>
        </div>

        <form
          className="flex gap-2 border-b border-base-850 px-4 py-2.5"
          onSubmit={(e) => {
            e.preventDefault()
            const next = typed.trim()
            if (next === asked) void sources.refetch()
            else setAsked(next)
          }}
        >
          <TextInput
            value={typed}
            onChange={(e) => setTyped(e.target.value)}
            placeholder="Search, or paste a magnet"
            aria-label="Search the sites, or paste a magnet link"
            className="min-w-0 flex-1"
          />
          <Button type="submit" size="sm" disabled={(!typed.trim() && !asked) || sources.isFetching}>
            {typed.trim().startsWith('magnet:') ? 'Add' : !typed.trim() && asked ? 'Show all' : 'Search'}
          </Button>
        </form>

        <div className="min-h-0 flex-1 overflow-y-auto p-2 scrollbar-thin">
          <p role="status" className={cx('text-sm text-base-400', searching && 'px-2 py-1')}>
            {searching || <span className="sr-only">{outcome}</span>}
          </p>
          {sources.isPending || (sources.isError && sources.isFetching) ? (
            <div className="space-y-2 p-2">
              {Array.from({ length: 5 }, (_, i) => (
                <Skeleton key={i} className="h-16 w-full" />
              ))}
            </div>
          ) : sources.isError ? (
            <div className="flex flex-wrap items-center gap-3 p-4">
              <p className="text-sm text-red-300">{sources.error.message}</p>
              {!(sources.error instanceof ApiError && sources.error.status === 400) && (
                <Button size="sm" onClick={() => void sources.refetch()}>
                  Try again
                </Button>
              )}
            </div>
          ) : results.length === 0 ? (
            <div className="flex flex-col items-center gap-3 p-6 text-center text-sm text-base-500">
              <p className="max-w-full wrap-break-word">{nothing.said}</p>
              {nothing.problem && (
                <p className="max-w-full wrap-break-word text-amber-300">Not every site answered: {nothing.problem}.</p>
              )}
              <div className="flex flex-wrap justify-center gap-2">
                <Button size="sm" onClick={() => void sources.refetch()} disabled={sources.isFetching}>
                  {sources.isFetching ? 'Searching…' : 'Search again'}
                </Button>
                {asked && (
                  <Button
                    size="sm"
                    onClick={() => {
                      setTyped('')
                      setAsked('')
                    }}
                  >
                    Back to the found releases
                  </Button>
                )}
              </div>
            </div>
          ) : (
            <ul className="space-y-1">
              {results.map((r) => (
                <Row
                  key={r.Torrent.infoHash}
                  candidate={r}
                  active={r.Torrent.infoHash === current}
                  activeLabel={purpose === 'download' ? 'Current' : 'Playing'}
                  onPick={() =>
                    purpose !== 'download' && r.Torrent.infoHash === current ? close() : onPick(r.Torrent.infoHash, r.Torrent.title)
                  }
                />
              ))}
            </ul>
          )}
          {results.some((r) => r.blocked === 'larger than the automatic size limit') && (
            <p className="px-2 pt-2 text-xs text-base-500">
              Some are over the automatic size limit; pick one here, or{' '}
              <Link to="/settings?tab=Downloads&q=largest" onClick={close} className="text-accent-300 hover:underline">
                change the limit
              </Link>
              .
            </p>
          )}
        </div>
      </div>
    </div>,
    home,
  )
}

function Row({
  candidate: r,
  active,
  activeLabel,
  onPick,
}: {
  candidate: ReleaseCandidate
  active: boolean
  activeLabel: string
  onPick: () => void
}) {
  const rel = r.Release
  const specs = [
    rel.Resolution,
    rel.Source,
    rel.Codec && `${rel.Codec}${rel.BitDepth === 10 ? ' 10-bit' : ''}`,
    rel.DualAudio && 'dual audio',
    rel.Batch && 'batch',
  ].filter(Boolean)

  const curated = r.SeaDexBest || r.SeaDexListed
  const notes = curated ? r.SeaDexNotes : undefined
  const compare = curated ? (r.SeaDexCompare ?? []) : []
  const longNotes = !!notes && (notes.length > 140 || notes.includes('\n'))

  return (
    <li
      className={cx(
        'rounded-lg border transition-colors',
        active ? 'border-accent-500/50 bg-accent-500/10' : 'border-base-850',
        r.blocked && 'opacity-60',
      )}
    >
      <button
        onClick={onPick}
        className={cx('block w-full rounded-lg px-3 py-2 text-left', !active && 'hover:bg-base-850')}
      >
        <p className="line-clamp-2 text-sm text-base-100">{r.Torrent.title}</p>
        <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-base-400">
          {rel.Group && <span className="text-base-200">{rel.Group}</span>}
          {specs.map((s) => (
            <span key={String(s)}>{s}</span>
          ))}
          <span>{bytes(r.Torrent.size)}</span>
          {!r.Torrent.seedersKnown ? (
            <span>peers unknown</span>
          ) : (
            <span className={cx(r.Torrent.seeders === 0 && 'text-red-300')}>
              {r.Torrent.seeders} {r.Torrent.seeders === 1 ? 'seeder' : 'seeders'}
            </span>
          )}
          {active && <Badge tone="accent">{activeLabel}</Badge>}
          {r.SeaDexBest && <Badge tone="accent">SeaDex</Badge>}
          {!r.SeaDexBest && r.SeaDexListed && <Badge>SeaDex alt</Badge>}
          {curated && r.SeaDexIncomplete && <Badge tone="filler">SeaDex incomplete</Badge>}
          {!r.playable && <Badge tone="filler">Software transcode</Badge>}
          {r.blocked && <Badge tone="recap">{r.blocked}</Badge>}
        </div>
      </button>
      {(r.reasons?.length ?? 0) > 0 && <Why reasons={r.reasons!} />}
      {(notes || compare.length > 0) && <CuratorNotes notes={notes} compare={compare} long={longNotes} />}
    </li>
  )
}

function Why({ reasons }: { reasons: string[] }) {
  const [open, setOpen] = useState(false)
  return (
    <div className="px-3 pb-2 text-xs text-base-400">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
        className="tap relative py-1 font-medium text-accent-300 hover:underline"
      >
        {open ? 'Hide why' : 'Why this rank'}
      </button>
      {open && (
        <ul data-grow="row" className="mt-1 list-disc space-y-0.5 pl-4">
          {reasons.map((reason) => (
            <li key={reason}>{reason}</li>
          ))}
        </ul>
      )}
    </div>
  )
}

function CuratorNotes({ notes, compare, long }: { notes?: string; compare: string[]; long: boolean }) {
  const [open, setOpen] = useState(false)
  const text = useRef<HTMLParagraphElement>(null)
  useSmoothHeight(text, open)
  return (
    <div className="space-y-1 px-3 pb-2 text-xs text-base-400">
      {notes && <p ref={text} className={cx('whitespace-pre-line', long && !open && 'line-clamp-2')}>{notes}</p>}
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
        {long && (
          <button aria-expanded={open} onClick={() => setOpen((o) => !o)} className="inline-flex items-center py-1 font-medium text-accent-300 hover:underline pointer-coarse:min-h-11">
            {open ? 'Fewer notes' : 'All notes'}
          </button>
        )}
        {compare.map((url, i) => (
          <a
            key={url}
            href={url}
            target="_blank"
            rel="noopener noreferrer"
            className="inline-flex items-center py-1 font-medium text-accent-300 hover:underline pointer-coarse:min-h-11"
          >
            {compare.length > 1 ? `Comparison ${i + 1}` : 'Comparison'}
          </a>
        ))}
      </div>
    </div>
  )
}
