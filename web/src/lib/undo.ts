import { useSyncExternalStore } from 'react'
import { unloadingPage } from './api'
import { ACTION_TOAST_MS, dismissToast, toast } from './toast'

let hidden: ReadonlySet<string> = new Set()
const listeners = new Set<() => void>()

function setHidden(keys: string[], on: boolean) {
  const next = new Set(hidden)
  for (const key of keys) {
    if (on) next.add(key)
    else next.delete(key)
  }
  hidden = next
  listeners.forEach((l) => l())
}

export function useHiddenKeys(): ReadonlySet<string> {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l)
      return () => listeners.delete(l)
    },
    () => hidden,
  )
}

export interface Removal {
  keys: string[]
  message: string
  failed: string
  run: () => Promise<unknown>
  undone?: () => void
}

const pending = new Map<number, { removal: Removal; timer: number }>()

function takePending(toastId: number): Removal | undefined {
  const waiting = pending.get(toastId)
  if (!waiting) return undefined
  window.clearTimeout(waiting.timer)
  pending.delete(toastId)
  return waiting.removal
}

function onceSeen(run: () => void) {
  if (document.visibilityState === 'visible') return run()
  document.addEventListener('visibilitychange', () => onceSeen(run), { once: true })
}

function commit(removal: Removal, quiet = false) {
  const { keys, failed, run } = removal
  run().then(
    () => setHidden(keys, false),
    (err: unknown) => {
      setHidden(keys, false)
      if (quiet) return
      onceSeen(() =>
        toast(`${failed}: ${err instanceof Error ? err.message : 'something went wrong'}`, 'error', {
          label: 'Try again',
          run: () => removeWithUndo(removal),
        }),
      )
    },
  )
}

const flushPending = (unloading: boolean) => {
  if (unloading && pending.size > 0) unloadingPage()
  for (const toastId of [...pending.keys()]) {
    const removal = takePending(toastId)
    if (!removal) continue
    dismissToast(toastId)
    commit(removal, unloading)
  }
}
window.addEventListener('pagehide', () => flushPending(true))
document.addEventListener('visibilitychange', () => {
  if (document.visibilityState === 'hidden' && window.matchMedia('(pointer: coarse)').matches) flushPending(false)
})

const removeIn = (toastId: number) =>
  window.setTimeout(() => {
    dismissToast(toastId)
    finishRemoval(toastId)
  }, ACTION_TOAST_MS)

export function holdRemoval(toastId: number) {
  window.clearTimeout(pending.get(toastId)?.timer)
}

export function restartRemoval(toastId: number) {
  const waiting = pending.get(toastId)
  if (!waiting) return
  window.clearTimeout(waiting.timer)
  waiting.timer = removeIn(toastId)
}

export function finishRemoval(toastId: number) {
  const removal = takePending(toastId)
  if (removal) commit(removal)
}

export function cancelRemoval(key: string) {
  for (const [toastId, { removal }] of pending) {
    if (!removal.keys.includes(key)) continue
    takePending(toastId)
    dismissToast(toastId)
    setHidden(removal.keys, false)
  }
}

export const hiddenKey = (id: number) => `library:${id}`

export function removeWithUndo(removal: Removal) {
  const { keys, message } = removal
  setHidden(keys, true)
  const toastId = toast(message, 'info', {
    label: 'Undo',
    run: () => {
      if (!takePending(toastId)) return
      setHidden(keys, false)
      removal.undone?.()
    },
  })
  pending.set(toastId, { removal, timer: removeIn(toastId) })
}
