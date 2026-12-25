import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link } from 'react-router-dom'
import { api } from '../lib/api'
import { personName } from '../lib/format'
import { initials, realImage } from '../lib/people'
import { usePrefs } from '../lib/queries'
import { Rail, RailFailed } from './Rail'
import { Badge, Skeleton } from './ui'

export interface Voice {
  id?: number
  name: string
  image?: string
  language: string
}

export interface Character {
  id: number
  name: string
  image?: string
  role?: string
  favorites: number
  voices?: Voice[]
}

function useCharacters(animeId: number | undefined) {
  return useQuery({
    enabled: !!animeId,
    queryKey: ['characters', animeId],
    queryFn: () => api.get<{ items: Character[] }>(`/api/anime/${animeId}/characters`),
    staleTime: 12 * 60 * 60_000,
  })
}

const MOST = 120
const opened = new Set<number>()

export function CharacterRail({
  animeId,
  limit = 24,
  title = 'Cast',
}: {
  animeId: number
  limit?: number
  title?: string
}) {
  const { data, isPending, isError, refetch } = useCharacters(animeId)
  const prefs = usePrefs(animeId)
  const [expanded, setExpanded] = useState(() => opened.has(animeId))

  const dubbed = prefs.data?.effective['audio.prefer'] === 'dub'
  const voiceOf = (c: Character) => {
    const voices = c.voices ?? []
    if (dubbed) return voices.find((v) => v.language === 'English') ?? voices[0]
    return voices[0]
  }

  const cast = data?.items ?? []
  const shown = cast.slice(0, expanded ? MOST : limit)
  const toggle = () => {
    if (expanded) opened.delete(animeId)
    else opened.add(animeId)
    setExpanded(!expanded)
  }

  if (isPending) {
    return (
      <Rail title={title}>
        {Array.from({ length: 16 }, (_, i) => (
          <div key={i} className="shrink-0">
            <Skeleton className="h-[174px] w-[116px] rounded-card" />
            <Skeleton className="mt-2 h-4 w-20" />
            <Skeleton className="mt-1 h-4 w-14 pointer-coarse:mb-6.5" />
          </div>
        ))}
      </Rail>
    )
  }
  if (isError && cast.length === 0) return <RailFailed title={title} retry={() => void refetch()} />
  if (cast.length === 0) return null

  return (
    <div className="pointer-coarse:mb-2">
    <Rail
      title={title}
      action={
        cast.length > limit && (
          <button
            type="button"
            onClick={toggle}
            aria-expanded={expanded}
            className="tap relative px-1 py-1 text-sm font-medium text-base-400 transition-colors hover:text-white"
          >
            {expanded ? 'Show fewer' : cast.length > MOST ? `Show ${MOST} of ${cast.length}` : `Show all ${cast.length}`}
          </button>
        )
      }
    >
      {shown.map((c) => {
        const voice = voiceOf(c)
        const name = personName(c.name)
        const voiceName = voice && personName(voice.name)
        const spoken = dubbed && voice && voice.language !== 'English' ? `${voiceName} · ${voice.language}` : voiceName
        return (
          <div key={c.id} className="group/cast w-[116px] shrink-0 snap-start">
            <div className="relative overflow-hidden rounded-card bg-base-850">
              <Link to={`/character/${c.id}`} tabIndex={-1} aria-hidden className="block">
                {realImage(c.image) ? (
                  <img
                    src={c.image}
                    alt=""
                    loading="lazy"
                    className="h-[174px] w-[116px] object-cover transition-transform duration-300 group-hover/cast:scale-105"
                  />
                ) : (
                  <div className="grid h-[174px] w-[116px] place-items-center font-display text-2xl font-semibold text-base-600">
                    {initials(name)}
                  </div>
                )}
              </Link>
              {c.role?.toUpperCase() === 'MAIN' && (
                <span className="pointer-events-none absolute top-1.5 left-1.5">
                  <Badge tone="overlay">Main</Badge>
                </span>
              )}
              {realImage(voice?.image) && voice?.id && (
                <Link
                  to={`/person/${voice.id}`}
                  tabIndex={-1}
                  aria-hidden
                  title={`${voiceName} · ${voice.language}`}
                  className="tap absolute right-1.5 bottom-1.5 rounded-full ring-2 ring-base-950/80 transition-transform hover:scale-110"
                >
                  <img src={voice.image} alt="" loading="lazy" className="size-9 rounded-full object-cover" />
                </Link>
              )}
            </div>
            <Link
              to={`/character/${c.id}`}
              className="mt-2 line-clamp-2 text-[13px] leading-snug font-medium text-base-100 transition-colors hover:text-white"
              title={name}
            >
              {name}
            </Link>
            {voice &&
              (voice.id ? (
                <Link
                  to={`/person/${voice.id}`}
                  aria-label={`${voiceName}, ${voice.language} voice`}
                  className="block text-[13px] leading-snug text-base-400 transition-colors hover:text-base-200 pointer-coarse:pb-6.5"
                  title={`${voiceName} · ${voice.language}`}
                >
                  <span className="line-clamp-2">{spoken}</span>
                </Link>
              ) : (
                <p className="line-clamp-2 text-[13px] leading-snug text-base-400" title={`${voiceName} · ${voice.language}`}>
                  {spoken}
                </p>
              ))}
          </div>
        )
      })}
    </Rail>
    </div>
  )
}
