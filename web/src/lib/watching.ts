import { useEffect, useSyncExternalStore } from 'react'


export type Unattended = { animeId: number; episode: number }

let unattended: Unattended[] = []

let inputAt = -Infinity

export function noteInput() {
  inputAt = performance.now()
  if (unattended.length) unattended = []
}

export function useNoteInput() {
  useEffect(() => {
    const seen = (e: Event) => {
      if (e instanceof PointerEvent && e.type === 'pointermove' && e.pointerType !== 'mouse') return
      noteInput()
    }
    const events = ['keydown', 'pointerdown', 'pointermove', 'wheel'] as const
    for (const name of events) window.addEventListener(name, seen, { passive: true })
    return () => {
      for (const name of events) window.removeEventListener(name, seen)
    }
  }, [])
}

export const justAsked = () => performance.now() - inputAt < 300

export function noteAutoStart(e: Unattended) {
  unattended = [...unattended, e]
}

export function unattendedRun(): Unattended[] {
  return unattended
}

export type Sleep = { kind: 'off' } | { kind: 'at'; at: number; minutes: number } | { kind: 'episode' } | { kind: 'fired' }

let sleep: Sleep = { kind: 'off' }
let timer = 0
const listeners = new Set<() => void>()

export function setSleep(next: Sleep) {
  window.clearTimeout(timer)
  sleep = next
  if (next.kind === 'at') timer = window.setTimeout(() => setSleep({ kind: 'fired' }), Math.max(0, next.at - Date.now()))
  for (const l of listeners) l()
}

export function getSleep(): Sleep {
  return sleep
}

function subscribeSleep(l: () => void) {
  listeners.add(l)
  return () => listeners.delete(l)
}

export function useSleep(): Sleep {
  return useSyncExternalStore(subscribeSleep, () => sleep)
}
