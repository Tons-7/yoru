import { useSyncExternalStore } from 'react'
import { useSaved } from '../lib/offline'
import { reach } from '../lib/reach'
import { useDeviceWord } from '../lib/shelf'
import { LinkButton } from './ui'

function onNetwork(changed: () => void) {
  window.addEventListener('online', changed)
  window.addEventListener('offline', changed)
  return () => {
    window.removeEventListener('online', changed)
    window.removeEventListener('offline', changed)
  }
}

export function UnreachableNotice() {
  const gone = useSyncExternalStore(reach.subscribe, reach.gone)
  const online = useSyncExternalStore(onNetwork, () => navigator.onLine)
  const device = useDeviceWord()
  const { saved } = useSaved()
  if (!gone) return null
  return (
    <div
      role="status"
      className="mx-4 mb-2 flex items-center gap-3 rounded-xl bg-red-500/10 px-3 py-2 text-xs text-red-200 ring-1 ring-red-400/25 sm:mx-6"
    >
      <span className="size-1.5 shrink-0 rounded-full bg-red-400" />
      <p className="min-w-0 flex-1">
        {online
          ? "Can't reach Yoru. Is it running on your PC? This page carries on by itself once it answers."
          : `This ${device} is offline. Yoru carries on once it has a connection.`}
      </p>
      {saved && saved.length > 0 && (
        <LinkButton to="/saved" size="sm" className="shrink-0">
          Saved episodes
        </LinkButton>
      )}
    </div>
  )
}
