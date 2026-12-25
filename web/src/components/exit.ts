import { useEffect, useRef, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { api } from '../lib/api'
import { sortDownloads } from '../lib/downloads'
import { useAccess, useDownloadQueue, useDownloads, type Download, type Queued } from '../lib/queries'
import { useHiddenKeys } from '../lib/undo'

export interface Watching {
  device: string
  title: string
  episode: number
}

export interface ExitStops {
  downloads: number
  left: number
  watching: Watching[]
  guests: number
  unknown?: boolean
}

interface Activity {
  watching: Watching[]
  guests?: number
}

function stopsOf(
  items: Download[] | undefined,
  queued: Queued[] | undefined,
  activity: Activity | undefined,
  hidden: ReadonlySet<string>,
): ExitStops {
  const { active, searching } = sortDownloads(items ?? [], queued ?? [], hidden)
  const torrents = new Set(active.map((d) => d.infoHash))
  return {
    downloads: active.length + searching.length,
    left: (items ?? [])
      .filter((d) => torrents.has(d.infoHash))
      .reduce((sum, d) => sum + Math.max(0, d.totalBytes - d.bytesOnDisk), 0),
    watching: activity?.watching ?? [],
    guests: activity?.guests ?? 0,
    unknown: items === undefined || queued === undefined || activity === undefined,
  }
}

const stopsSummary = (s: ExitStops) =>
  [
    s.downloads > 0 && `${s.downloads} downloading`,
    s.watching.length === 1 && `${s.watching[0].device} is watching`,
    s.watching.length > 1 && `${s.watching.length} devices watching`,
    s.guests > 0 && `${s.guests} ${s.guests === 1 ? 'person' : 'people'} in your room`,
  ]
    .filter(Boolean)
    .join(' · ')

export function useExitYoru() {
  const [exiting, setExiting] = useState(false)
  const [done, setDone] = useState(false)
  const [failed, setFailed] = useState('')
  const exit = () => {
    setFailed('')
    setExiting(true)
    api
      .post('/api/app/exit')
      .then(() => setDone(true))
      .catch((e: unknown) => {
        setExiting(false)
        setFailed(e instanceof Error ? e.message : "Couldn't exit Yoru")
      })
  }
  return { exit, exiting, done, failed }
}

export function useExitCheck(onAsk: (stops: ExitStops) => void) {
  const access = useAccess()
  const host = !!access.data?.host
  const downloads = useDownloads()
  const queue = useDownloadQueue()
  const hidden = useHiddenKeys()
  const activity = useQuery({
    queryKey: ['app-activity'],
    queryFn: () => api.get<Activity>('/api/app/activity'),
    enabled: host,
    staleTime: 0,
    refetchInterval: 5000,
  })
  const { exit, exiting, done, failed } = useExitYoru()
  const [checking, setChecking] = useState(false)
  const alive = useRef(true)
  useEffect(() => {
    alive.current = true
    return () => {
      alive.current = false
    }
  }, [])
  const summary = host ? stopsSummary(stopsOf(downloads.data?.items, queue.data?.items, activity.data, hidden)) : ''

  const choose = async () => {
    setChecking(true)
    const [d, q, a] = await Promise.all([downloads.refetch(), queue.refetch(), activity.refetch()])
    if (!alive.current) return
    setChecking(false)
    const stops = stopsOf(
      d.isError ? undefined : d.data?.items,
      q.isError ? undefined : q.data?.items,
      a.isError ? undefined : a.data,
      hidden,
    )
    if (stops.unknown || stopsSummary(stops)) return onAsk(stops)
    exit()
  }
  return { host, summary, choose, exiting, done, checking, failed }
}
