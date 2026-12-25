import { useState } from 'react'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { api } from '../lib/api'
import { bytes, cx } from '../lib/format'
import { refreshDownloads, useAccess, useDriveRoom, type BetterCopy } from '../lib/queries'
import { removeWithUndo } from '../lib/undo'
import { offerKey } from './betterOffers'
import { Button, ConfirmInline } from './ui'

interface OfferProps {
  offer: BetterCopy
  showTitle?: boolean
  className?: string
}

export function BetterCopyOffer(props: OfferProps) {
  return <Offer key={props.offer.infoHash} {...props} />
}

function Offer({ offer, showTitle = true, className }: OfferProps) {
  const qc = useQueryClient()
  const [confirming, setConfirming] = useState(false)
  const settled = () => {
    void qc.invalidateQueries({ queryKey: ['better-copies'] })
    refreshDownloads(qc)
  }
  const replace = useMutation({
    mutationFn: () =>
      api.post(`/api/better-copies/${offer.animeId}/replace`, { infoHash: offer.infoHash, episodes: offer.episodes }),
    onSettled: settled,
  })
  const dismiss = () =>
    removeWithUndo({
      keys: [offerKey(offer)],
      message: `Won't offer that copy of ${offer.title} again`,
      failed: "Couldn't turn the offer down",
      run: async () => {
        await api.post(`/api/better-copies/${offer.animeId}/dismiss`, { infoHash: offer.infoHash })
        await qc.invalidateQueries({ queryKey: ['better-copies'] })
      },
    })
  const count = offer.episodes.length
  const episodes = count === 1 ? `episode ${offer.episodes[0]}` : `${count} episodes`
  const room = useDriveRoom().data
  const host = useAccess().data?.host === true
  const more = offer.keptSize > 0 ? offer.size - offer.keptSize + offer.size / count : 0
  const free = room?.freeBytes
  const wontFit = free != null && more > free

  return (
    <div className={cx('flex flex-wrap items-center gap-x-3 gap-y-2', className)}>
      <div className="min-w-0 flex-1 basis-64">
        {showTitle && <p className="truncate text-sm font-medium text-base-100">{offer.title}</p>}
        <p className="text-xs text-base-300">
          Better copy · {offer.release} · SeaDex's best · {episodes} · {bytes(offer.size)}
          {offer.keptSize > 0 && `, now ${bytes(offer.keptSize)}`}
        </p>
        <p className="text-xs [overflow-wrap:anywhere] text-base-500">Kept now: {offer.kept}</p>
      </div>
      <div className="flex flex-wrap items-center gap-2">
        {confirming ? (
          <ConfirmInline
            tone="accent"
            size="sm"
            label={replace.isPending ? 'Queuing…' : `Replace ${episodes}`}
            note={
              wontFit
                ? `Each kept copy goes once its replacement is complete. This needs about ${bytes(more)} more room, and ${host ? room?.drive || 'the drive' : 'the PC'} has ${bytes(free)} free.`
                : 'Each kept copy goes once its replacement is complete'
            }
            pending={replace.isPending}
            onConfirm={() => replace.mutate(undefined, { onSettled: () => setConfirming(false) })}
            onCancel={() => setConfirming(false)}
          />
        ) : (
          <>
            <Button size="sm" variant="primary" onClick={() => setConfirming(true)} disabled={replace.isSuccess}>
              Replace
            </Button>
            <Button size="sm" variant="ghost" onClick={dismiss}>
              Don't offer again
            </Button>
          </>
        )}
      </div>
    </div>
  )
}
