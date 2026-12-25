import { useRef, useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { api } from './api'
import { refreshDownloads } from './queries'
import { toast } from './toast'

interface Asking {
  budget: string
  episodes: number
  bytes: number
}

const CLEANED_AFTER_MS = 12_000

export type BudgetChoice = ReturnType<typeof useBudgetChoice>

export function useBudgetChoice(current: string, apply: (budget: string) => void) {
  const qc = useQueryClient()
  const [asking, setAsking] = useState<Asking | null>(null)
  const [busy, setBusy] = useState(false)
  const latest = useRef(0)

  const choose = async (budget: string) => {
    const ask = ++latest.current
    setAsking(null)
    if (Number(budget) >= Number(current)) {
      setBusy(false)
      return apply(budget)
    }
    setBusy(true)
    try {
      const over = await api.get<{ episodes: number; bytes: number }>(`/api/cache/over?budget=${encodeURIComponent(budget)}`)
      if (ask !== latest.current) return
      if (over.episodes) setAsking({ budget, ...over })
      else apply(budget)
    } catch {
      if (ask === latest.current) toast("Couldn't check what that would delete, so nothing changed")
    } finally {
      if (ask === latest.current) setBusy(false)
    }
  }

  const accept = () => {
    if (!asking) return
    apply(asking.budget)
    setAsking(null)
    window.setTimeout(() => refreshDownloads(qc), CLEANED_AFTER_MS)
  }

  return { choose, asking, busy, accept, cancel: () => setAsking(null) }
}
