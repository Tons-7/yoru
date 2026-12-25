import type { DiscoverItem } from '../lib/api'
import { airedBy } from '../lib/cards'

const MAX_SLIDES = 5

export type Slide = { anime: DiscoverItem; rank: number }

export function heroSlides(items: DiscoverItem[] | undefined, now: number): Slide[] {
  const ranked = (items ?? []).map((anime, i) => ({ anime, rank: i + 1 })).filter(({ anime }) => anime.cover)
  const watching = ranked.find(
    ({ anime }) =>
      (anime.listStatus === 'CURRENT' || anime.listStatus === 'REPEATING') && (anime.progress ?? 0) > 0 && !caughtUp(anime, now),
  )
  return (watching ? [watching, ...ranked.filter((slide) => slide !== watching)] : ranked).slice(0, MAX_SLIDES)
}

export function caughtUp(anime: DiscoverItem, now: number) {
  const aired = airedBy(anime, now) ?? anime.episodes
  return (
    anime.listStatus === 'COMPLETED' ||
    anime.status === 'NOT_YET_RELEASED' ||
    (anime.status === 'RELEASING' && !aired) ||
    (!!aired && (anime.progress ?? 0) >= aired)
  )
}
