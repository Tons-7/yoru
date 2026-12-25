import { useQuery } from '@tanstack/react-query'
import { api } from './api'
import { useAccess, usePrefs, useSetup } from './queries'
import type { AppStartup } from './setupGuide'

interface NewSetting {
  label: string
  since: string
  needs?: 'gpuVideo' | 'reachable' | 'startMenu'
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
  { label: 'Pair a device', since: '2026.10.28', needs: 'reachable' },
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
  { label: 'Graphics card upscaling', since: '2026.12.14', needs: 'gpuVideo' },
  { label: 'Convert to HDR', since: '2026.12.14', needs: 'gpuVideo' },
  { label: 'Ask for a score', since: '2026.12.16' },
  { label: 'Load its start near the end', since: '2026.12.16' },
  { label: 'Yoru in the Start menu', since: '2026.12.26', needs: 'startMenu' },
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
  const setup = useSetup()
  const access = useAccess()
  const updatedFrom = update.data?.updatedFrom
  const startup = useQuery({
    queryKey: ['app-startup'],
    queryFn: () => api.get<AppStartup>('/api/app/startup'),
    enabled: !!updatedFrom && !!access.data?.host,
  })
  const current = update.data?.current ?? ''
  const seenAt = prefs.data?.effective[SEEN_KEY]
  const from = updatedFrom && seenAt && newer(updatedFrom, seenAt) ? seenAt : updatedFrom
  const has = {
    gpuVideo: !!setup.data?.gpuVideo,
    reachable: !!access.data?.reachable && access.data.urls.length > 0,
    startMenu: !!startup.data?.startMenu,
  }
  const rows = from ? NEW_SETTINGS.filter((s) => newer(s.since, from) && (!s.needs || has[s.needs])) : []
  return { from, current, rows, unseen: rows.length > 0 && seenAt !== current && !!prefs.data }
}
