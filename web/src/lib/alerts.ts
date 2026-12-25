import { useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { api, statusLabel, type AlertShow, type FollowState } from './api'
import { DESKTOP_NOTIFY_KEY, desktopNotifyWanted } from './notifications'
import { alertsNeedHttps, askToNotify, disablePush, enablePush, pushState, REFUSAL } from './push'
import { AIRED_RECHECK, alertKey, untilNextAiring, useSetNotify, type Notification } from './queries'
import { dismissToast, toast, type Toast, type ToastAction } from './toast'
import { removeWithUndo } from './undo'

const lastToast = new Map<number, number>()

export function whyNoAlerts(name: string, state: FollowState): string | undefined {
  if (state.on || (state.because !== 'dropped' && state.because !== 'completed')) return undefined
  return `${name} is marked ${statusLabel(state.because.toUpperCase())}, so it gets no alerts.`
}

export function useAlertSwitch(animeId: number, title: string, onChange?: (on: boolean) => void) {
  const set = useSetNotify(animeId)
  const say = (message: string, tone: Toast['tone'], action?: ToastAction) => {
    const before = lastToast.get(animeId)
    if (before) dismissToast(before)
    lastToast.set(animeId, toast(message, tone, action))
  }
  const change = (on: boolean, undo = true) => {
    onChange?.(on)
    set.mutateAsync(on).then(
      (state) => {
        if (state.on !== on) {
          onChange?.(state.on)
          return say(whyNoAlerts(title, state) ?? `Alerts for ${title} are still ${state.on ? 'on' : 'off'}.`, 'info')
        }
        if (!undo) return
        say(
          on ? `Alerts on for ${title}. You'll hear when something new is out.` : `Alerts off for ${title}.`,
          'info',
          { label: 'Undo', run: () => change(!on, false) },
        )
      },
      (e: Error) => {
        onChange?.(!on)
        say(`Couldn't ${on ? 'turn on' : 'turn off'} the alert for ${title}: ${e.message}`, 'error', {
          label: 'Try again',
          run: () => change(on, undo),
        })
      },
    )
  }
  return { change, pending: set.isPending, asked: set.isPending ? set.variables : undefined }
}

export function useAlertShows() {
  return useQuery({
    queryKey: ['alert-shows'],
    queryFn: () => api.get<{ enabled: boolean; shows: AlertShow[]; airingDue?: boolean }>('/api/alerts'),
    staleTime: 60_000,
    refetchInterval: (q) => {
      const data = q.state.data
      if (data?.airingDue) return AIRED_RECHECK
      return untilNextAiring((data?.shows ?? []).map((s) => s.nextAiringAt), q.state.dataUpdatedAt)
    },
  })
}

export type DeviceAlerts = 'on' | 'open-only' | 'off' | 'blocked' | 'home-screen'

export function useDeviceAlerts() {
  const qc = useQueryClient()
  const push = useQuery({ queryKey: ['push-state'], queryFn: pushState, staleTime: 0 })
  const [wanted, setWanted] = useState(desktopNotifyWanted)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')

  const set = async (next: boolean) => {
    setBusy(true)
    setError('')
    try {
      const refused = next ? await askToNotify() : null
      if (refused) {
        setError(REFUSAL[refused])
        return
      }
      try {
        localStorage.setItem(DESKTOP_NOTIFY_KEY, next ? '1' : '0')
      } catch {
        setError('This browser would not keep the choice')
      }
      setWanted(next)
      const can = push.data === 'on' || push.data === 'off'
      if (next && can) await enablePush()
      if (!next && can) await disablePush()
    } catch (e) {
      setError(next ? `Alerts show while Yoru is open, not with it closed: ${(e as Error).message}` : (e as Error).message)
    } finally {
      setBusy(false)
      void qc.invalidateQueries({ queryKey: ['push-state'] })
    }
  }

  let state: DeviceAlerts | undefined
  switch (push.data) {
    case undefined:
      break
    case 'install':
      state = 'home-screen'
      break
    case 'denied':
      state = 'blocked'
      break
    case 'on':
      state = 'on'
      break
    default:
      state = wanted && !alertsNeedHttps() ? 'open-only' : 'off'
  }
  return { state, push: push.data, busy, error, set }
}

export type FeedItem = Notification & { show?: string; cover?: string; film?: boolean }

export interface FeedRow {
  key: string
  lead: FeedItem
  ids: number[]
  unread: number[]
  latest: number[]
  fresh: number[]
}

function episodesOf(n: FeedItem): number[] {
  if (!n.episode) return []
  return Array.from({ length: Math.max(1, (n.payload?.through ?? 0) - n.episode + 1) }, (_, i) => n.episode + i)
}

export function rowsOf(items: FeedItem[]): FeedRow[] {
  const rows: FeedRow[] = []
  const shows = new Map<number, FeedRow>()
  for (const n of items) {
    const grouped = n.kind === 'release' && !!n.animeId
    const row = grouped ? shows.get(n.animeId) : undefined
    const episodes = episodesOf(n)
    if (row) {
      row.ids.push(n.id)
      if (!n.read) row.unread.push(n.id)
      if ((episodes.at(-1) ?? 0) > (row.latest.at(-1) ?? 0)) row.latest = episodes
      if (!n.read) row.fresh.push(...episodes)
      continue
    }
    const first = { key: `n-${n.id}`, lead: n, ids: [n.id], unread: n.read ? [] : [n.id], latest: episodes, fresh: n.read ? [] : [...episodes] }
    if (grouped) shows.set(n.animeId, first)
    rows.push(first)
  }
  return rows
}

const toldOf = ({ fresh, latest }: FeedRow) => (fresh.length > 0 ? fresh : latest.length > 0 ? latest : [1])

export const episodeToPlay = (row: FeedRow) => Math.min(...toldOf(row))

export const upToShown = (last?: number): string => (last ? `?through=${last}` : '')

export const onlyThese = (ids: number[]): string => `?id=${ids.join()}`

function episodeRuns(sorted: number[]): string {
  const runs: string[] = []
  for (let i = 0; i < sorted.length; ) {
    let j = i
    while (j + 1 < sorted.length && sorted[j + 1] === sorted[j] + 1) j++
    if (j > i + 1) runs.push(`${sorted[i]} to ${sorted[j]}`)
    else runs.push(...sorted.slice(i, j + 1).map(String))
    i = j + 1
  }
  if (runs.length > 4) return `${sorted.length} episodes`
  const last = runs.pop()
  return `Ep ${runs.length > 0 ? `${runs.join(', ')} and ${last}` : last}`
}

export function useRemoveAlerts() {
  const qc = useQueryClient()
  return ({ lead, ids }: FeedRow) =>
    removeWithUndo({
      keys: ids.map(alertKey),
      message: lead.show ? `Removed ${lead.show} from notifications` : 'Notification removed',
      failed: lead.show ? `Couldn't remove ${lead.show} from notifications` : "Couldn't remove the notification",
      run: () => api.del(`/api/notifications${onlyThese(ids)}`).then(() => qc.invalidateQueries({ queryKey: ['notifications'] })),
    })
}

export function feedTitle(row: FeedRow): string {
  const n = row.lead
  if (!n.show) return n.title
  if (n.kind === 'season') return `${n.show} is on AniList`
  if (n.kind === 'delay' && n.episode) return n.film ? `${n.show} · Delayed` : `${n.show} · Episode ${n.episode} delayed`
  if (n.kind !== 'release') return n.title
  if (n.film) return `${n.show} · The film is out`
  const told = [...new Set(toldOf(row))].toSorted((a, b) => a - b)
  return `${n.show} · ${episodeRuns(told)} ${told.length === 1 ? 'is' : 'are'} out`
}
