import { useQuery } from '@tanstack/react-query'
import { api, query } from './api'

const LOOK_EVERY = 5 * 60_000

export interface MissingEpisode {
  error?: string
  rawAvailable?: boolean
  rawTitle?: string
  notOut?: boolean
  unaired?: boolean
  code?: string
  ready?: boolean
}

export function useLookAgain(animeId: number, episode: number, audio: string | undefined, failedAt: number, on: boolean): MissingEpisode {
  const again = useQuery({
    enabled: on,
    queryKey: ['play-again', animeId, episode, audio, failedAt],
    queryFn: ({ signal }) =>
      api.get<MissingEpisode>(`/api/play/again${query({ id: animeId, episode, audio })}`, signal),
    initialData: {},
    initialDataUpdatedAt: failedAt,
    staleTime: (q) => (q.state.data?.ready ? Infinity : LOOK_EVERY),
    refetchInterval: (q) => (q.state.data?.ready ? false : LOOK_EVERY),
    retry: false,
    gcTime: 0,
  })
  return on ? again.data : {}
}
