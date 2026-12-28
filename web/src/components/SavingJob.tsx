import { memo, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { api } from '../lib/api'
import { bytes, cx } from '../lib/format'
import { useFocusBack } from '../lib/hooks'
import {
  pauseSave,
  removeSaved,
  resumeSave,
  retrySave,
  saveEta,
  savedKey,
  savedShare,
  saveWords,
  useSavedTitle,
  type Job,
  type SaveStatus,
} from '../lib/offline'
import { CrossGlyph, iconButton, PauseGlyph, PlayGlyph } from './DownloadsBits'
import { Button, ProgressBar } from './ui'

function keptStatus(job: Job): SaveStatus | undefined {
  const reached = job.reached ?? { done: 0, total: 0, bytes: 0 }
  if (job.failed) return { ...reached, phase: 'failed', message: job.failed }
  if (job.paused) return { ...reached, phase: 'paused' }
  return undefined
}

export const SavingJob = memo(function SavingJob({
  job,
  status,
  place,
  compact = false,
}: {
  job: Job
  status?: SaveStatus
  place: number
  compact?: boolean
}) {
  const key = savedKey(job.animeId, job.episode)
  const show = useQuery({
    queryKey: ['anime', job.animeId],
    queryFn: () => api.get<{ title: string }>(`/api/anime/${job.animeId}`),
    staleTime: 5 * 60_000,
  })
  const savedTitle = useSavedTitle(job.animeId)
  const title = show.data?.title ?? job.title ?? savedTitle
  const live = status ?? keptStatus(job)
  const eta = saveEta(live)
  const [asking, setAsking] = useState(false)
  const opener = useFocusBack(asking)
  const phase = live?.phase
  const partly = phase === 'saving' || ((phase === 'stopped' || phase === 'paused') && !!live?.done)
  const share = partly ? savedShare(live) * 100 : phase === 'waiting' && live?.percent != null ? live.percent : null
  const which = [`Episode ${job.episode}`, job.quality === '720' && '720p'].filter(Boolean).join(' · ')
  const words = [saveWords(live, place), eta].filter(Boolean).join(' · ')
  const cancel = () => (live?.bytes || !status ? setAsking(true) : void removeSaved(key))

  return (
    <li className={cx('relative', compact ? 'py-2' : 'py-3')}>
      <div className="flex items-center gap-3">
        <div className="min-w-0 flex-1">
          <p className={cx('flex text-base-100', compact ? 'text-xs font-medium' : 'text-sm')}>
            {title && <span className="truncate">{title}</span>}
            <span className="shrink-0 whitespace-pre">{`${title ? ' · ' : ''}${which}`}</span>
          </p>
          <p
            className={cx(
              compact ? 'text-xs' : 'text-[13px]',
              phase === 'failed' ? 'text-red-300' : phase === 'stopped' || phase === 'paused' ? 'text-amber-300' : 'text-base-400',
            )}
          >
            {words}
          </p>
        </div>
        {!compact && !asking && (
          <div className="flex shrink-0 items-center gap-1">
            {phase === 'failed' ? (
              <Button size="sm" onClick={() => retrySave(key)}>
                Try again
              </Button>
            ) : (
              <button
                type="button"
                onClick={() => (phase === 'paused' ? resumeSave(key) : pauseSave(key))}
                aria-label={`${phase === 'paused' ? 'Resume' : 'Pause'} saving ${title ? `${title} ` : ''}episode ${job.episode}`}
                className={iconButton}
              >
                {phase === 'paused' ? <PlayGlyph /> : <PauseGlyph />}
              </button>
            )}
            <button
              ref={opener}
              type="button"
              onClick={cancel}
              aria-label={`${phase === 'failed' ? 'Remove' : 'Cancel saving'} ${title ? `${title} ` : ''}episode ${job.episode}`}
              className={iconButton}
            >
              <CrossGlyph />
            </button>
          </div>
        )}
      </div>
      {asking && (
        <div
          data-grow="row"
          onKeyDown={(e) => {
            if (e.key !== 'Escape') return
            e.preventDefault()
            e.stopPropagation()
            setAsking(false)
          }}
          className="mt-2 flex flex-wrap items-center justify-end gap-2"
        >
          <span className="text-[13px] text-base-300 max-sm:basis-full">
            Cancel and lose {live?.bytes ? bytes(live.bytes) : 'anything'} saved so far?
          </span>
          <Button size="sm" variant="ghost" onClick={() => setAsking(false)} autoFocus>
            Keep saving
          </Button>
          <Button size="sm" variant="danger" onClick={() => void removeSaved(key)}>
            Cancel save
          </Button>
        </div>
      )}
      {share != null && (
        <ProgressBar
          value={share}
          label={phase === 'waiting' ? 'Downloaded on the PC' : 'Saved'}
          className={compact ? 'mt-1.5' : 'mt-2'}
        />
      )}
    </li>
  )
})
