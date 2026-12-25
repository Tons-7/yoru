import type { QueryClient } from '@tanstack/react-query'

const DELAYS = [1500, 3000, 6000, 12_000, 20_000, 30_000, 45_000]
const REST_AFTER_GIVING_UP = 5 * 60_000

const BEHIND = '__behind'
const SAVED = '__saved'

const waiting = new Map<string, { tries: number; timer: ReturnType<typeof setTimeout> }>()
const resting = new Map<string, number>()
const listeners = new Set<() => void>()
const tell = () => listeners.forEach((l) => l())

const mark = (data: unknown, name: string) => {
  if (typeof data === 'object' && data !== null && !Array.isArray(data)) (data as Record<string, unknown>)[name] = true
}
const marked = (data: unknown, name: string) =>
  typeof data === 'object' && data !== null && (data as Record<string, unknown>)[name] === true

export const markRefreshing = (data: unknown) => mark(data, BEHIND)
export const markSaved = (data: unknown) => mark(data, SAVED)
const isBehind = (data: unknown) => marked(data, BEHIND)

let askSavedAgain = () => {}
export const catalogueAnswered = () => askSavedAgain()

export const freshness = {
  subscribe: (listener: () => void) => {
    listeners.add(listener)
    return () => listeners.delete(listener)
  },
  updating: () => waiting.size > 0,
}

export function watchRefreshes(client: QueryClient) {
  askSavedAgain = () =>
    void client.invalidateQueries({ predicate: (q) => marked(q.state.data, SAVED) }, { cancelRefetch: false })
  const settle = (hash: string) => {
    const was = waiting.get(hash)
    if (!was) return
    clearTimeout(was.timer)
    waiting.delete(hash)
    tell()
  }
  client.getQueryCache().subscribe((event) => {
    const query = event.query
    if (event.type === 'removed') {
      resting.delete(query.queryHash)
      return settle(query.queryHash)
    }
    if (event.type !== 'updated') return
    if (event.action.type === 'error' || event.action.type === 'pause') return settle(query.queryHash)
    if (event.action.type !== 'success' || event.action.manual) return
    if (!isBehind(query.state.data)) {
      resting.delete(query.queryHash)
      return settle(query.queryHash)
    }
    const until = resting.get(query.queryHash)
    if (until !== undefined && Date.now() < until) return settle(query.queryHash)
    resting.delete(query.queryHash)
    const was = waiting.get(query.queryHash)
    if (was) clearTimeout(was.timer)
    const tries = (was?.tries ?? 0) + 1
    const stop = () => {
      void client.invalidateQueries({ queryKey: query.queryKey, exact: true, refetchType: 'none' })
      settle(query.queryHash)
    }
    if (tries > DELAYS.length) {
      resting.set(query.queryHash, Date.now() + REST_AFTER_GIVING_UP)
      return stop()
    }
    const timer = setTimeout(() => {
      const observer = query.observers[0]
      if (!observer) return stop()
      const unanswered = () => {
        if (waiting.get(query.queryHash)?.timer === timer) stop()
      }
      void observer.refetch().then(unanswered, unanswered)
    }, DELAYS[tries - 1])
    waiting.set(query.queryHash, { tries, timer })
    if (!was) tell()
  })
}
