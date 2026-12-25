import { useEffect, useState, useSyncExternalStore } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { api, catalogueSource } from '../lib/api'
import { relativeTime } from '../lib/format'
import { useNow } from '../lib/queries'
import { reach } from '../lib/reach'

const RECHECK_MS = 120_000

interface Recheck {
  live: boolean
  cause?: string
}

const CAUSES: Record<string, string> = {
  certificate: 'Check the Wi-Fi sign-in and the clock on the computer running Yoru.',
  dns: 'Check the internet connection of the computer running Yoru.',
}

export function SavedCopyNotice() {
  const savedAt = useSyncExternalStore(catalogueSource.subscribe, catalogueSource.savedAt)
  const gone = useSyncExternalStore(reach.subscribe, reach.gone)
  const qc = useQueryClient()
  const now = useNow(60_000)
  const [retrying, setRetrying] = useState(false)
  const [stillDown, setStillDown] = useState(false)
  const [cause, setCause] = useState('')
  const [shownFor, setShownFor] = useState(savedAt)
  if (shownFor !== savedAt) {
    setShownFor(savedAt)
    if (savedAt == null) {
      setStillDown(false)
      setCause('')
    }
  }
  const down = savedAt != null
  useEffect(() => {
    if (!down) return
    let last = Date.now()
    const check = () => {
      if (document.visibilityState !== 'visible') return
      last = Date.now()
      void api
        .post<Recheck>('/api/anilist/recheck')
        .then((answer) => {
          setCause(answer.cause ?? '')
          if (!answer.live) return
          catalogueSource.clear()
          void qc.invalidateQueries()
        })
        .catch(() => {})
    }
    const back = () => {
      if (Date.now() - last >= RECHECK_MS) check()
    }
    const id = window.setInterval(check, RECHECK_MS)
    document.addEventListener('visibilitychange', back)
    return () => {
      window.clearInterval(id)
      document.removeEventListener('visibilitychange', back)
    }
  }, [down, qc])
  if (savedAt == null || gone) return null

  return (
    <div
      className="mx-4 mb-2 flex items-center gap-3 rounded-xl bg-amber-500/10 px-3 py-2 text-xs text-amber-200 ring-1 ring-amber-400/25 sm:mx-6"
    >
      <span className="size-1.5 shrink-0 rounded-full bg-amber-400" />
      <p className="min-w-0 flex-1">
        <span role="status">AniList isn't answering, so this is Yoru's saved copy</span>
        <span className="text-amber-200/70"> from {relativeTime(savedAt, now)}</span>.{' '}
        {CAUSES[cause] ?? 'It updates by itself once AniList is back.'}
      </p>
      <button
        type="button"
        disabled={retrying}
        onClick={async () => {
          setRetrying(true)
          setStillDown(false)
          const answer = await api.post<Recheck>('/api/anilist/recheck').catch((): Recheck => ({ live: false }))
          setCause(answer.cause ?? '')
          if (answer.live) {
            catalogueSource.clear()
            await qc.invalidateQueries().catch(() => {})
          } else setStillDown(true)
          setRetrying(false)
        }}
        className="shrink-0 rounded-md px-3 py-1 font-medium pointer-coarse:min-h-11 text-amber-100 transition-colors hover:bg-amber-400/15 disabled:opacity-50"
      >
        {retrying ? 'Checking…' : stillDown ? 'Still down · Try again' : 'Try now'}
      </button>
    </div>
  )
}
