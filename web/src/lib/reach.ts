const EVERY_MS = 3000
const QUICK_TRIES = 20
const SLOW_MS = 15_000
const HIDDEN_MS = 60_000
const PATIENCE_MS = 5000

let gone = false
let asking: Promise<boolean> | null = null
let next = 0
let tries = 0
const pause = () => (document.visibilityState === 'hidden' ? HIDDEN_MS : tries < QUICK_TRIES ? EVERY_MS : SLOW_MS)
const listeners = new Set<() => void>()

function set(value: boolean) {
  if (gone === value) return
  gone = value
  listeners.forEach((l) => l())
}

function ask(): Promise<boolean> {
  window.clearTimeout(next)
  asking ??= fetch('/api/health', { cache: 'no-store', signal: AbortSignal.timeout(PATIENCE_MS) })
    .then(
      (res) => res.status < 500,
      () => false,
    )
    .then((answered) => {
      asking = null
      tries = answered ? 0 : tries + 1
      if (!answered) next = window.setTimeout(() => void ask(), pause())
      set(!answered)
      return answered
    })
  return asking
}

export const reach = {
  subscribe: (listener: () => void) => {
    listeners.add(listener)
    return () => listeners.delete(listener)
  },
  gone: () => gone,
  check: () => (gone ? Promise.resolve(false) : ask()),
}

export async function onceBack() {
  await new Promise((r) => setTimeout(r, 2500))
  for (let i = 0; i < 120; i++) {
    if (await fetch('/api/access', { cache: 'no-store' }).then((r) => r.ok, () => false)) return
    await new Promise((r) => setTimeout(r, 1000))
  }
}

export async function reloadOnceBack() {
  await onceBack()
  window.location.reload()
}

export function watchReach(back: () => void) {
  const again = () => {
    if (gone && document.visibilityState === 'visible') void ask()
  }
  document.addEventListener('visibilitychange', again)
  window.addEventListener('online', again)
  window.addEventListener('offline', () => void reach.check())
  let was = gone
  reach.subscribe(() => {
    if (was && !gone) back()
    was = gone
  })
}
