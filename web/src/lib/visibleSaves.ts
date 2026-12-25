import { savedKey, useSavedLists } from './offline'
import { useHiddenKeys } from './undo'

export const hideKey = (key: string) => `saved:${key}`

export function useVisibleSaves() {
  const { saved, jobs, loaded } = useSavedLists()
  const hidden = useHiddenKeys()
  return {
    loaded,
    saved: saved.filter((e) => !hidden.has(hideKey(e.key))),
    jobs: jobs.filter((j) => !hidden.has(hideKey(savedKey(j.animeId, j.episode)))),
  }
}
