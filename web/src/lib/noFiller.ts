import { useCallback, useSyncExternalStore } from 'react'
import { usePrefs } from './queries'
import { readKey, writeKey } from './storage'

const listeners = new Set<() => void>()
const keyFor = (animeId: number) => `yoru.episodes.nofiller.${animeId}`

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

function keep(animeId: number, value: string | null) {
  writeKey(keyFor(animeId), value)
  for (const listener of listeners) listener()
}

export const followSkipSetting = (animeId: number) => keep(animeId, null)

export function useNoFiller(animeId: number) {
  const own = useSyncExternalStore(subscribe, () => readKey(keyFor(animeId)))
  const prefs = usePrefs(animeId)
  const set = useCallback((next: boolean) => keep(animeId, next ? '1' : '0'), [animeId])
  return {
    on: own === null ? prefs.data?.effective['playback.skip_filler'] === 'true' : own === '1',
    known: own !== null || !prefs.isPending,
    set,
  }
}
