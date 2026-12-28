import { useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { useQueryClient } from '@tanstack/react-query'
import { api, TOKEN_KEY } from '../lib/api'
import { cx } from '../lib/format'
import { useDismiss, useModalFocus } from '../lib/hooks'
import { useAccess, type Notification } from '../lib/queries'
import { readKey, writeKey } from '../lib/storage'
import { buttonClass } from '../lib/ui'
import { useUpdateStatus } from '../lib/update'
import { midTask } from '../lib/version'
import { ReleaseNotes } from './ReleaseNotes'

const SEEN = 'yoru.whatsnew.seen'
const NEW_HERE = 'new'

function firstVisit() {
  try {
    return !Object.keys(localStorage).some((key) => key.startsWith('yoru.') && key !== TOKEN_KEY)
  } catch {
    return false
  }
}
if (firstVisit()) writeKey(SEEN, NEW_HERE)

async function readInBell(version: string) {
  const { items } = await api.get<{ items: Notification[] }>('/api/notifications')
  const same = items.find((n) => n.kind === 'update' && !n.read && n.payload?.updated && n.payload.version === version)
  if (same) await api.post(`/api/notifications/read?id=${same.id}`)
}

export function WhatsNew({ hold }: { hold: boolean }) {
  const qc = useQueryClient()
  const host = useAccess().data?.host === true
  const status = useUpdateStatus(true, !host).data
  const [seen, setSeen] = useState(() => readKey(SEEN))
  const notes = (status?.whatsNew ?? []).filter((n) => n.notes.trim())
  const current = status?.current ?? ''
  if (seen === NEW_HERE && current) setSeen(current)
  useEffect(() => {
    if (current && readKey(SEEN) === NEW_HERE) writeKey(SEEN, current)
  }, [current])
  useEffect(() => {
    const onStorage = (e: StorageEvent) => {
      if (e.key === SEEN) setSeen(e.newValue)
    }
    window.addEventListener('storage', onStorage)
    return () => window.removeEventListener('storage', onStorage)
  }, [])
  const due = !hold && !!status?.updatedFrom && notes.length > 0 && !!current && seen !== current && seen !== NEW_HERE
  const [free, setFree] = useState(false)
  if (!due && free) setFree(false)
  useEffect(() => {
    if (!due || free) return
    const look = () => {
      if (!midTask()) setFree(true)
    }
    const first = window.setTimeout(look, 0)
    const id = window.setInterval(look, 1000)
    return () => {
      window.clearTimeout(first)
      window.clearInterval(id)
    }
  }, [due, free])
  if (!due || !free || !status?.updatedFrom) return null
  const close = () => {
    writeKey(SEEN, current)
    setSeen(current)
    readInBell(current).then(
      () => qc.invalidateQueries({ queryKey: ['notifications'] }),
      () => {},
    )
  }
  return <Dialog version={current} from={status.updatedFrom} notes={notes} onClose={close} />
}

function Dialog({
  version,
  from,
  notes,
  onClose,
}: {
  version: string
  from: string
  notes: { version: string; notes: string; published?: string }[]
  onClose: () => void
}) {
  const layer = useDismiss<HTMLDivElement>(onClose)
  const panel = useRef<HTMLDivElement>(null)
  useModalFocus(panel)
  return createPortal(
    <div ref={layer} className="fixed inset-0 z-70 flex items-center justify-center sm:p-6">
      <div className="absolute inset-0 animate-fade-in bg-black/75 backdrop-blur-sm" />
      <div
        ref={panel}
        role="dialog"
        aria-modal="true"
        aria-labelledby="whatsnew-title"
        className="animate-rise relative flex h-full w-full flex-col overflow-hidden bg-base-900 shadow-2xl sm:h-auto sm:max-h-[85dvh] sm:max-w-2xl sm:rounded-sheet sm:ring-1 sm:ring-white/10"
      >
        <header className="relative shrink-0 overflow-hidden px-6 pt-[max(2rem,env(safe-area-inset-top))] pb-6 sm:pt-8">
          <div
            aria-hidden
            className="absolute inset-0 bg-[radial-gradient(120%_140%_at_0%_0%,var(--color-accent-500)_0%,transparent_60%)] opacity-35"
          />
          <p className="relative text-xs font-semibold tracking-widest text-accent-200 uppercase">What's new</p>
          <h2 id="whatsnew-title" className="relative mt-1 font-display text-3xl font-bold tracking-tight text-white sm:text-4xl">
            Yoru {version}
          </h2>
          <p className="relative mt-1.5 text-sm text-base-300">Updated from {from}</p>
        </header>
        <div
          tabIndex={0}
          role="group"
          aria-label="What's new"
          className="min-h-0 flex-1 space-y-7 overflow-y-auto overscroll-contain px-6 pb-6 focus-visible:ring-2 focus-visible:ring-accent-400 focus-visible:outline-hidden focus-visible:ring-inset"
        >
          {notes.map((n) => (
            <section key={n.version}>
              {notes.length > 1 && (
                <h3 className="mb-2 flex items-baseline gap-2 border-b border-line pb-2 text-base font-semibold text-white">
                  {n.version}
                  {n.published && <span className="text-xs font-normal text-base-500">{day(n.published)}</span>}
                </h3>
              )}
              <div className="text-[15px] [&_h4]:text-base [&_li]:text-[15px] [&_p]:text-[15px]">
                <ReleaseNotes text={n.notes} />
              </div>
            </section>
          ))}
        </div>
        <footer className="shrink-0 border-t border-line px-6 pt-4 pb-[max(1rem,env(safe-area-inset-bottom))]">
          <button type="button" onClick={onClose} className={cx(buttonClass('primary', 'lg'), 'w-full')}>
            Got it
          </button>
        </footer>
      </div>
    </div>,
    document.body,
  )
}

function day(iso: string) {
  const d = new Date(iso)
  return Number.isNaN(d.getTime()) ? '' : d.toLocaleDateString(undefined, { day: 'numeric', month: 'short', year: 'numeric' })
}
