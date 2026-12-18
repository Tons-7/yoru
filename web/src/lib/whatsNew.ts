import { useQuery } from '@tanstack/react-query'
import { api } from './api'
import { usePrefs } from './queries'

interface NewSetting {
  label: string
  since: string
}
const NEW_SETTINGS: NewSetting[] = [
  { label: 'Keyboard shortcuts', since: '2026.10.25' },
  { label: 'Install on this device', since: '2026.10.25' },
  { label: 'Subtitle look', since: '2026.10.25' },
  { label: 'Jimaku (Japanese subtitles)', since: '2026.10.25' },
  { label: 'Hardware decoding', since: '2026.10.25' },
  { label: 'Smooth banding', since: '2026.10.25' },
  { label: 'Soften flashing', since: '2026.10.25' },
  { label: 'On mobile data', since: '2026.10.25' },
  { label: 'Streaming quality', since: '2026.10.25' },
  { label: 'Pair a device', since: '2026.10.28' },
  { label: 'Rows on Home', since: '2026.10.29' },
  { label: 'Adult titles', since: '2026.10.29' },
  { label: 'Raise subtitles', since: '2026.10.30.1' },
  { label: 'Skip openings', since: '2026.10.30.2' },
  { label: 'Skip endings', since: '2026.10.30.2' },
  { label: 'Carry on into the next season', since: '2026.11.09' },
  { label: 'Smooth motion', since: '2026.11.09' },
  { label: 'Update automatically', since: '2026.11.12' },
  { label: 'Theme', since: '2026.12.02' },
  { label: 'Pure black background', since: '2026.12.02' },
  { label: 'Graphics card upscaling', since: '2026.12.14' },
  { label: 'Convert to HDR', since: '2026.12.14' },
  { label: 'Ask for a score', since: '2026.12.16' },
  { label: 'Load its start near the end', since: '2026.12.16' },
]

interface Change {
  what: string
  before: string
  now: string
  since: string
}
const CHANGES: Change[] = [
  { what: 'Download all', before: 'every episode not on disk', now: 'the unwatched ones', since: '2026.10.25' },
  {
    what: 'HEVC and 10-bit releases',
    before: 'converted for every device',
    now: 'played as they are wherever the device decodes them',
    since: '2026.10.25',
  },
  { what: 'Only my list, on Schedule and Recent', before: 'kept by each browser', now: 'the same on every device', since: '2026.10.30.1' },
  { what: 'Adult titles', before: 'left out of For you only', now: 'left out of For you, Schedule and Recent', since: '2026.10.30.1' },
  {
    what: 'Download ahead at a season finale',
    before: "went on to the next season's first episode",
    now: 'stops at the finale unless Carry on into the next season is on',
    since: '2026.11.09',
  },
  {
    what: 'Updates',
    before: 'downloaded and installed when you pressed Update',
    now: 'downloaded by themselves, installed when you press Restart to update',
    since: '2026.11.12',
  },
  { what: 'Your name', before: 'your AniList name unless you typed one', now: 'your AniList name, your MyAnimeList name or one you type', since: '2026.11.12' },
  { what: 'Colours', before: 'always violet', now: 'blurple, or the theme you pick', since: '2026.12.02' },
  { what: 'Your score', before: 'a number from 1 to 10', now: 'stars, with half points', since: '2026.12.16' },
  {
    what: "Loading the next episode's start",
    before: 'only with Auto next on',
    now: 'its own switch, Load its start near the end',
    since: '2026.12.16',
  },
  { what: 'A release you pick', before: 'played only once it finished downloading', now: 'plays right away, even while downloading', since: '2026.12.18' },
]

export function newer(a: string, b: string): boolean {
  const x = a.split('.').map(Number)
  const y = b.split('.').map(Number)
  for (let i = 0; i < Math.max(x.length, y.length); i++) {
    if ((x[i] ?? 0) !== (y[i] ?? 0)) return (x[i] ?? 0) > (y[i] ?? 0)
  }
  return false
}

export const SEEN_KEY = 'settings.new_seen'

export function useNewSettings() {
  const update = useQuery({
    queryKey: ['update-since'],
    queryFn: () => api.get<{ current: string; updatedFrom?: string }>('/api/update/since'),
    staleTime: 5 * 60_000,
  })
  const prefs = usePrefs()
  const from = update.data?.updatedFrom
  const current = update.data?.current ?? ''
  const rows = from ? NEW_SETTINGS.filter((s) => newer(s.since, from)) : []
  const changes = from ? CHANGES.filter((c) => newer(c.since, from)) : []
  const seen = prefs.data?.effective[SEEN_KEY] === current
  return { from, current, rows, changes, unseen: rows.length + changes.length > 0 && !seen && !!prefs.data }
}
