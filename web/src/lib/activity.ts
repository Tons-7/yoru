import { useEffect, useState } from 'react'
import { sortDownloads, type DownloadSections } from './downloads'
import { savedKey, savedShare, useSaved, type Job, type SaveStatus } from './offline'
import { useDownloadQueue, useDownloads } from './queries'
import { useHiddenKeys } from './undo'

export interface Activity {
  count: number
  progress: number | null
  trouble: number
  finished: number
  still?: 'waiting' | 'paused'
}

export const IDLE: Activity = { count: 0, progress: null, trouble: 0, finished: 0 }

export function pcActivity(s: DownloadSections): Activity {
  const moving = [...s.active, ...s.held]
  const sized = moving.filter((d) => d.totalBytes > 0)
  const count = moving.length + s.searching.length + s.waitingQueue.length
  const still = count > 0 && s.active.length + s.searching.length === 0
  const paused = s.held.every((d) => !d.waiting && d.queued?.state !== 'pending') && s.waitingQueue.every((q) => q.state === 'paused')
  return {
    count,
    progress:
      sized.length > 0 ? sized.reduce((n, d) => n + Math.min(1, d.bytesOnDisk / d.totalBytes), 0) / count : still ? 0 : null,
    trouble: s.failed.length,
    finished: s.finished.length,
    still: still ? (paused ? 'paused' : 'waiting') : undefined,
  }
}

export function deviceActivity(jobs: Job[], status: Map<string, SaveStatus>, finished: number): Activity {
  const states = jobs.map((j) => status.get(savedKey(j.animeId, j.episode)))
  const going = states.filter((s) => s?.phase !== 'failed' && s?.phase !== 'paused')
  return {
    count: going.length,
    progress: going.length > 0 ? going.reduce((n, s) => n + savedShare(s), 0) / going.length : null,
    trouble: states.filter((s) => s?.phase === 'failed').length,
    finished,
  }
}

export function joinActivity(a: Activity, b: Activity): Activity {
  const count = a.count + b.count
  const weigh = (x: Activity) => (x.progress ?? 0) * x.count
  return {
    count,
    progress: a.progress == null && b.progress == null ? null : count > 0 ? (weigh(a) + weigh(b)) / count : null,
    trouble: a.trouble + b.trouble,
    finished: a.finished + b.finished,
    still: b.count === 0 ? a.still : a.count === 0 ? b.still : undefined,
  }
}

export function usePcActivity(): Activity {
  const downloads = useDownloads()
  const queue = useDownloadQueue()
  const hidden = useHiddenKeys()
  return pcActivity(sortDownloads(downloads.data?.items ?? [], queue.data?.items ?? [], hidden))
}

export function useDeviceActivity(): Activity {
  const { jobs, status, saved } = useSaved()
  return deviceActivity(jobs, status, saved?.length ?? 0)
}

export function activityWords(a: Activity, done: boolean): string {
  return [
    a.count > 0 && `${a.count} ${a.still ?? 'in progress'}`,
    a.trouble > 0 && `${a.trouble} failed`,
    a.count === 0 && a.trouble === 0 && done && 'all done',
  ]
    .filter(Boolean)
    .join(', ')
}

export function useDoneFlash({ count, trouble, finished }: Activity): boolean {
  const [run, setRun] = useState({ count, finished, base: finished, open: count > 0 })
  const [done, setDone] = useState(false)
  if (run.count !== count || run.finished !== finished) {
    const began = run.count === 0 && count > 0
    const base = began ? finished : Math.min(run.base, finished)
    const over = run.open && count === 0 && trouble === 0 && finished > base
    const removed = count === 0 && finished < run.finished
    setRun({ count, finished, base, open: began || (run.open && !over && !removed) })
    if (over) setDone(true)
    else if (count > 0 && done) setDone(false)
  }
  useEffect(() => {
    if (!done) return
    const t = window.setTimeout(() => setDone(false), 60_000)
    return () => window.clearTimeout(t)
  }, [done])
  return done
}
