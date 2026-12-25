import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { api, query } from '../lib/api'
import { bytes } from '../lib/format'
import { refreshDownloads, useAccess } from '../lib/queries'
import { Button, LinkButton } from './ui'

interface Room {
  full: boolean
  watched?: number
  bytes?: number
  freeBytes?: number
  drive?: string
}

export function NoRoomNote({ animeId }: { animeId: number }) {
  const qc = useQueryClient()
  const host = useAccess().data?.host
  const room = useQuery({
    queryKey: ['cache', 'full', animeId],
    queryFn: () => api.get<Room>(`/api/cache/full${query({ id: animeId })}`),
    refetchInterval: 30_000,
  })
  const clear = useMutation({
    meta: { inline: true },
    mutationFn: async () => {
      const { removed } = await api.post<{ removed: number }>('/api/cache/room', { animeId })
      if (!removed) throw new Error("Nothing could be removed. An episode may be open somewhere, or Yoru can't delete its files right now.")
    },
    onSettled: () => refreshDownloads(qc),
  })
  if (!room.data) return null
  const free = room.data.freeBytes
  if (!room.data.full && free == null) return null
  const watched = room.data.watched ?? 0
  const size = room.data.bytes ?? 0
  return (
    <div
      role="status"
      className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-amber-500/30 bg-amber-500/10 px-3 py-2.5 text-sm text-amber-100"
    >
      <p>
        {free == null
          ? "Storage is full, so the next episodes aren't loaded ahead."
          : `${host ? room.data.drive : 'The PC'} has only ${bytes(free)} free. When that runs out, episodes stop loading.`}
        {watched > 0 &&
          ` Removing ${watched === 1 ? 'the episode' : `the ${watched} episodes`} you've watched here frees ${bytes(size)}.`}
      </p>
      <span className="flex flex-wrap items-center gap-2">
        {watched > 0 && (
          <Button variant="primary" onClick={() => clear.mutate()} disabled={clear.isPending}>
            {clear.isPending ? 'Removing…' : watched === 1 ? 'Remove watched episode' : `Remove ${watched} watched`}
          </Button>
        )}
        {free == null ? (
          <LinkButton to="/settings?tab=Storage" variant="ghost">
            Storage limit
          </LinkButton>
        ) : (
          <LinkButton to="/downloads?on=pc&free=1" variant="ghost">
            Free space
          </LinkButton>
        )}
      </span>
      {clear.isError && <p className="w-full text-xs text-red-300">{clear.error.message}</p>}
    </div>
  )
}
