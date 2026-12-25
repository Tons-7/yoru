import { useEffect, useRef, useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { api } from './api'
import { refreshDownloads } from './queries'
import { toast } from './toast'

interface Asking {
  mode: string
  episodes: number
  bytes: number
}

export const AUTO_DELETE_OPTIONS = [
  { value: 'off', label: 'Off' },
  { value: 'now', label: 'Right after watching' },
  { value: 'keep2', label: 'Once two more are watched' },
]

export type AutoDeleteChoice = ReturnType<typeof useAutoDeleteChoice>

const removesMore = (from: string, to: string) => to !== 'off' && (from === 'off' || (from === 'keep2' && to === 'now'))

export function useAutoDeleteChoice(current: string, apply: (mode: string) => void) {
  const qc = useQueryClient()
  const [asking, setAsking] = useState<Asking | null>(null)
  const [busy, setBusy] = useState(false)
  const latest = useRef(0)

  const applyAndRefresh = (mode: string) => {
    apply(mode)
    window.setTimeout(() => refreshDownloads(qc), 1500)
  }

  const choose = async (mode: string) => {
    const ask = ++latest.current
    setAsking(null)
    if (!removesMore(current, mode)) {
      setBusy(false)
      return apply(mode)
    }
    setBusy(true)
    try {
      const found = await api.get<{ episodes: number; bytes: number }>(`/api/cache/watched?mode=${encodeURIComponent(mode)}`)
      if (ask !== latest.current) return
      if (!found.episodes) return applyAndRefresh(mode)
      setAsking({ mode, ...found })
    } catch {
      if (ask === latest.current) toast("Couldn't check what's already watched, so nothing changed")
    } finally {
      if (ask === latest.current) setBusy(false)
    }
  }

  const keep = async () => {
    if (!asking) return
    setBusy(true)
    try {
      const res = await api.post<{ kept: number; keptStay?: boolean }>('/api/cache/watched/keep', { mode: asking.mode })
      apply(asking.mode)
      setAsking(null)
      refreshDownloads(qc)
      if (res.keptStay) toast('Kept episodes stay too now', 'info')
    } catch (e) {
      toast(e instanceof Error ? e.message : "Couldn't keep them")
    } finally {
      setBusy(false)
    }
  }

  const remove = () => {
    if (!asking) return
    applyAndRefresh(asking.mode)
    setAsking(null)
  }

  return { choose, asking, busy, keep, remove, cancel: () => setAsking(null) }
}

export function useFocusBack(open: boolean) {
  const spot = useRef<HTMLDivElement>(null)
  const was = useRef(false)
  useEffect(() => {
    if (open) {
      was.current = true
      return
    }
    if (!was.current) return
    was.current = false
    const focused = document.activeElement
    if (focused && focused !== document.body && document.contains(focused)) return
    const root = spot.current
    const target = root?.querySelector<HTMLElement>('[aria-checked="true"], input:checked') ?? root?.querySelector<HTMLElement>('button, input')
    target?.focus()
  }, [open])
  return spot
}
