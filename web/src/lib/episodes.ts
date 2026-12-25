import type { Episode } from './api'
import { inHand } from './libraryText'

export function isUnaired(episode: Episode, now: number) {
  return !!episode.airDate && episode.airDate * 1000 > now && !inHand(episode)
}

export function episodeTitle(episode: Pick<Episode, 'titleEn' | 'titleJa'>): string | undefined {
  return episode.titleEn || episode.titleJa || undefined
}

export function notOutNumbers(episodes: Episode[], now: number): ReadonlySet<number> {
  const out = new Set<number>()
  for (const e of episodes) {
    const here = e.watched || e.onDisk || e.local || e.found
    if (isUnaired(e, now) || (out.size > 0 && !e.airDate && !here)) out.add(e.number)
  }
  return out
}
