import { deviceActivity, IDLE, pcActivity, useDoneFlash, type Activity } from '../lib/activity'
import { sortDownloads, totalSpeed } from '../lib/downloads'
import { speed } from '../lib/format'
import { savedKey, useSaved } from '../lib/offline'
import { useProfile } from '../lib/profile'
import { useDownloadQueue, useDownloads, usePrefs, useSetPref, useSpeedUnit, useTrackers } from '../lib/queries'
import { useHiddenKeys } from '../lib/undo'

export function useAccount() {
  const accounts = useTrackers()
  const known = !!accounts.data
  const trackers = accounts.data?.trackers ?? []
  const signedIn = trackers.filter((t) => t.connected)
  const user = useProfile().data?.shown || signedIn.find((t) => t.user)?.user
  const unknownLine = accounts.isError ? "Couldn't check your accounts" : '\u00a0'
  const knownLine = signedIn.length > 0 ? signedIn.map((t) => t.name).join(' · ') : 'Connect AniList to sync your list'
  return {
    user,
    title: user ?? (!known ? 'Your account' : signedIn.length > 0 ? 'Signed in' : 'Not signed in'),
    line: known ? knownLine : unknownLine,
    attention: trackers.some((t) => t.reconnect),
  }
}

export function useTitleLanguage() {
  const prefs = usePrefs()
  const setPref = useSetPref()
  const saved = prefs.data?.effective['display.titles'] === 'romaji'
  const settling = setPref.isPending || (setPref.isSuccess && prefs.isFetching)
  const japanese = settling ? setPref.variables?.value === 'romaji' : saved
  const choose = (jp: boolean) => setPref.mutate({ key: 'display.titles', value: jp ? 'romaji' : 'english' })
  return { japanese, settling, choose }
}

export interface DownloadsLine {
  activity: Activity
  words: string
  idle: boolean
}

const idleOf = (a: Activity, done: boolean) => a.count === 0 && a.trouble === 0 && !done

function lineWords(
  moving: number,
  verb: string,
  rate: string,
  waiting: number,
  a: Activity,
  done: boolean,
  nothing: string,
  paused = false,
): string {
  const parts = [
    moving > 0 && `${moving} ${verb}`,
    moving > 0 && rate,
    waiting > 0 && `${waiting} waiting`,
    waiting > 0 && paused && 'paused',
    a.trouble > 0 && `${a.trouble} failed`,
  ].filter(Boolean)
  if (parts.length > 0) return parts.join(' · ')
  return done ? 'All done' : nothing
}

export function usePcLine(): DownloadsLine {
  const downloads = useDownloads()
  const queue = useDownloadQueue()
  const unit = useSpeedUnit()
  const hidden = useHiddenKeys()
  const s = sortDownloads(downloads.data?.items ?? [], queue.data?.items ?? [], hidden)
  const activity = pcActivity(s)
  const done = useDoneFlash(activity)
  const mbps = totalSpeed(s.active)
  const moving = s.active.length + s.searching.length
  const waiting = s.held.length + s.waitingQueue.length
  return {
    activity,
    words: lineWords(
      moving,
      'downloading',
      mbps > 0 ? speed(mbps, unit) : '',
      waiting,
      activity,
      done,
      'Nothing downloading',
      queue.data?.paused,
    ),
    idle: idleOf(activity, done),
  }
}

export function useDeviceLine(): DownloadsLine {
  const { jobs, status, saved } = useSaved()
  const unit = useSpeedUnit()
  const activity = deviceActivity(jobs, status, saved?.length ?? 0)
  const done = useDoneFlash(activity)
  const states = jobs.map((j) => status.get(savedKey(j.animeId, j.episode)))
  const rate = states.reduce((n, s) => n + (s?.phase === 'saving' ? (s.rate ?? 0) : 0), 0)
  const pace = rate > 0 ? speed((rate * 8) / 1_000_000, unit) : ''
  const moving = states.filter((s) => s?.phase === 'saving' || s?.phase === 'preparing').length
  return {
    activity,
    words: lineWords(moving, 'saving', pace, activity.count - moving, activity, done, 'Nothing being saved'),
    idle: idleOf(activity, done),
  }
}

export function useNoLine(): DownloadsLine {
  return { activity: IDLE, words: '', idle: true }
}
