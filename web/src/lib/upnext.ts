import { useMemo } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import type { UpNextItem } from './api'
import { useUpNextEdit, useUpNextQuiet } from './queries'
import { toast } from './toast'

export function useRemoveUpNext() {
  const qc = useQueryClient()
  const { add, remove, move } = useUpNextEdit()
  const run = (animeId: number, title: string, episode?: number) => {
    const items = qc.getQueryData<{ items: UpNextItem[] }>(['upnext'])?.items ?? []
    const show = items.filter((it) => it.animeId === animeId)
    const gone = show.filter((it) => !episode || it.episode === episode).map((it) => it.episode)
    const place = [...new Set(items.map((it) => it.animeId))].indexOf(animeId)
    const putBack = async () => {
      for (const n of gone) await add.mutateAsync({ animeId, episode: n, title, cover: show[0]?.cover })
      if (place >= 0 && gone.length === show.length) await move.mutateAsync({ animeId, to: place })
    }
    remove.mutateAsync({ animeId, episode }).then(
      () =>
        toast(`Removed ${episode ? `episode ${episode} of ` : ''}${title} from Up next`, 'info', {
          label: 'Undo',
          run: () => void putBack().catch(() => {}),
        }),
      () => {},
    )
  }
  return { run, isPending: remove.isPending }
}

export function upNextSummary(items: UpNextItem[]): string {
  if (items.length === 0) return 'Empty'
  const count = items.length === 1 ? '1 episode' : `${items.length} episodes`
  const minutes = Math.round(items.reduce((sum, it) => sum + Math.max(0, (it.minutes ?? 0) - (it.position ?? 0) / 60), 0))
  if (minutes < 1) return count
  const h = Math.floor(minutes / 60)
  const m = minutes % 60
  const length = h ? (m ? `${h} h ${m} min` : `${h} h`) : `${m} min`
  return `${count} · about ${length}`
}

export function useInUpNext(animeId: number): Set<number> {
  const list = useUpNextQuiet()
  return useMemo(
    () => new Set((list.data?.items ?? []).filter((it) => it.animeId === animeId).map((it) => it.episode)),
    [list.data, animeId],
  )
}
