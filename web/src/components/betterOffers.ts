import { useBetterCopies, type BetterCopy } from '../lib/queries'
import { useHiddenKeys } from '../lib/undo'

export const offerKey = (offer: BetterCopy) => `better:${offer.animeId}:${offer.infoHash}`

export function useOffers(animeId?: number): BetterCopy[] {
  const { data } = useBetterCopies(animeId)
  const hidden = useHiddenKeys()
  return (data?.items ?? []).filter((offer) => !hidden.has(offerKey(offer)))
}
